//! Duplicate files under a folder of a disk-usage tree: files with the same content, found
//! cheapest step first, each step running only on what the one before left:
//!
//! 1. the same size (taken from the tree, no disk access): a size only one file has rules it
//!    out, and most files stop here;
//! 2. the same first 64 KiB, by SHA-256 of one short read each; names of one file (hard links) are
//!    folded into one entry, since they free nothing when one name goes;
//! 3. the same whole content, by SHA-256 of the whole file, for starts that were not the end.
//!
//! Empty files and files under the minimum size are left out. Anything that isn't a regular file
//! (a link that replaced it, a folder) and anything that changed since the tree was made is
//! skipped and counted, never an error for the whole search.
//!
//! Ported from RustyFiles `crates/rf-win/src/duplicates.rs`
//! (<https://github.com/gelenmedya/rustyfiles>, MIT License, © RustyFiles contributors), rewritten
//! on `std` + `sha2` for `arke-core`: no Win32 calls. Hard links are recognised by device/inode
//! where the platform exposes them (Unix) and every path counts as its own file elsewhere.

use crate::fast::Map as HashMap;
use std::fs::{File, Metadata};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::thread;
use std::time::UNIX_EPOCH;

use parking_lot::Mutex;
use sha2::{Digest as _, Sha256};

use crate::disk_usage::DiskTree;

/// How much of each file the second step reads.
pub const HEAD: u64 = 64 * 1024;

/// Read size per step; also how often cancellation is checked.
const BUF: usize = 1 << 20;

/// Which step the search is in, for its progress line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Phase {
    /// Comparing the sizes in the tree.
    Sizes = 0,
    /// Reading the first 64 KiB of each file that shares its size.
    Starts = 1,
    /// Reading whole files whose starts are the same.
    Whole = 2,
    /// Finished.
    Done = 3,
}

/// Counters a search updates as it goes (atomics: reading them costs nothing).
#[derive(Debug, Default)]
pub struct Progress {
    phase: AtomicU8,
    /// Files read in the current phase.
    pub files_done: AtomicU64,
    /// Files the current phase has to read.
    pub files_total: AtomicU64,
    /// Bytes read in the current phase.
    pub bytes_done: AtomicU64,
    /// Bytes the current phase has to read.
    pub bytes_total: AtomicU64,
}

impl Progress {
    /// Which step the search is in.
    pub fn phase(&self) -> Phase {
        match self.phase.load(Ordering::Relaxed) {
            0 => Phase::Sizes,
            1 => Phase::Starts,
            2 => Phase::Whole,
            _ => Phase::Done,
        }
    }

    fn start(&self, phase: Phase, files: u64, bytes: u64) {
        self.files_done.store(0, Ordering::Relaxed);
        self.bytes_done.store(0, Ordering::Relaxed);
        self.files_total.store(files, Ordering::Relaxed);
        self.bytes_total.store(bytes, Ordering::Relaxed);
        self.phase.store(phase as u8, Ordering::Relaxed);
    }
}

/// One file of a group of identical files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dup {
    /// Where the file is.
    pub path: PathBuf,
    /// Last write time when it was read, in nanoseconds since the Unix epoch; a file that no
    /// longer has it has changed since ([`unchanged`]).
    pub modified: u128,
    /// Other names (hard links) of this very file found by the search; they are not copies and
    /// free nothing when one name goes.
    pub links: Vec<PathBuf>,
}

/// Files with the same content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    /// Size of every file in the group.
    pub size: u64,
    /// The files, sorted by path.
    pub files: Vec<Dup>,
}

impl Group {
    /// What removing all but one copy would free. A copy with other names (hard links) frees
    /// nothing when one name goes, as the others keep its content: such a copy is the one kept,
    /// and it is never counted.
    pub fn wasted(&self) -> u64 {
        let plain = self.files.iter().filter(|d| d.links.is_empty()).count() as u64;
        let keep = u64::from(plain as usize == self.files.len());
        self.size * plain.saturating_sub(keep)
    }
}

/// What a search found.
#[derive(Clone, Debug, Default)]
pub struct Outcome {
    /// Biggest waste first.
    pub groups: Vec<Group>,
    /// Files that could not be compared: unreadable, changed or gone.
    pub skipped: u32,
    /// The search was stopped early; `groups` is empty.
    pub cancelled: bool,
}

/// What ticking (to remove) all but the newest file of each group would free, as the
/// duplicates tab starts: per group, per file (same order as [`Group::files`]), `true` = ticked.
/// The newest copy is kept; copies that are just another name of the same file (hard links) are
/// never ticked, as removing one frees nothing. Ties on the timestamp keep the first path.
pub fn default_ticks(outcome: &Outcome) -> Vec<Vec<bool>> {
    outcome
        .groups
        .iter()
        .map(|g| {
            let keep = g
                .files
                .iter()
                .enumerate()
                .max_by_key(|(i, f)| (f.modified, std::cmp::Reverse(*i)))
                .map_or(0, |(i, _)| i);
            g.files
                .iter()
                .enumerate()
                .map(|(i, f)| i != keep && f.links.is_empty())
                .collect()
        })
        .collect()
}

/// What removing the ticked files would free: each ticked copy counts once its size, except in
/// a group where everything is ticked, which leaves one copy (nothing to compare it to). Ticked
/// hard links free nothing; they are not counted.
pub fn ticked_waste(outcome: &Outcome, ticks: &[Vec<bool>]) -> u64 {
    let mut sum = 0u64;
    for (g, t) in outcome.groups.iter().zip(ticks) {
        if g.files.is_empty() {
            continue;
        }
        let all = g.files.iter().zip(t).all(|(_, &b)| b);
        let n = if all {
            (g.files.len() - 1) as u64
        } else {
            g.files
                .iter()
                .zip(t)
                .filter(|(f, b)| **b && f.links.is_empty())
                .count() as u64
        };
        sum = sum.saturating_add(g.size.saturating_mul(n));
    }
    sum
}

/// A file the tree lists, as the search starts with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    /// Where the file is.
    pub path: PathBuf,
    /// Its size in bytes.
    pub size: u64,
}

/// The files under `under` (a node of `tree`, or its root) whose size another of them has too,
/// grouped by size. Files of `min` bytes or more count (and never empty ones). Paths are made
/// only for those: a drive's million files cost one pass and a map of sizes.
pub fn size_groups(
    tree: &DiskTree,
    under: usize,
    min: u64,
    cancel: &AtomicBool,
) -> Vec<Vec<Candidate>> {
    let min = min.max(1);
    let mut files = Vec::new();
    let mut stack = vec![under];
    while let Some(d) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            return Vec::new();
        }
        if !tree.is_dir(d) {
            if tree.size(d) >= min {
                files.push(d);
            }
            continue;
        }
        for c in tree.children(d) {
            let c = c as usize;
            if tree.is_dir(c) {
                stack.push(c);
            } else if tree.size(c) >= min {
                files.push(c);
            }
        }
    }
    let items = files.into_iter().map(|f| (tree.path(f), tree.size(f)));
    group_sizes(items)
        .into_iter()
        .map(|g| {
            g.into_iter()
                .map(|(path, size)| Candidate { path, size })
                .collect()
        })
        .collect()
}

/// Items grouped by size, sizes that only one item has dropped.
fn group_sizes(items: impl Iterator<Item = (PathBuf, u64)>) -> Vec<Vec<(PathBuf, u64)>> {
    let mut by: HashMap<u64, Vec<(PathBuf, u64)>> = HashMap::default();
    for (p, s) in items {
        by.entry(s).or_default().push((p, s));
    }
    by.into_values().filter(|g| g.len() > 1).collect()
}

/// `group` split by `key`; keys that only one item has are dropped. Items keep their order
/// within a key.
fn split_by<T, K: std::hash::Hash + Eq>(group: Vec<T>, key: impl Fn(&T) -> K) -> Vec<Vec<T>> {
    let mut at: HashMap<K, usize> = HashMap::default();
    let mut out: Vec<Vec<T>> = Vec::new();
    for t in group {
        let i = *at.entry(key(&t)).or_insert_with(|| {
            out.push(Vec::new());
            out.len() - 1
        });
        out[i].push(t);
    }
    out.retain(|g| g.len() > 1);
    out
}

/// Who a file is on its volume: the same pair is the same file under another name (a hard link).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct FileId {
    volume: u64,
    index: u64,
}

#[cfg(unix)]
fn file_id(f: &File) -> Option<FileId> {
    use std::os::unix::fs::MetadataExt as _;
    let m = f.metadata().ok()?;
    Some(FileId {
        volume: m.dev(),
        index: m.ino(),
    })
}

#[cfg(not(unix))]
fn file_id(_: &File) -> Option<FileId> {
    None
}

fn modified_stamp(meta: &Metadata) -> u128 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos())
}

/// A file after its first read: who it is on its volume, and the hash of its start.
#[derive(Debug, Clone)]
struct Read1 {
    path: PathBuf,
    size: u64,
    modified: u128,
    id: Option<FileId>,
    head: [u8; 32],
}

/// Hard links of one file made one entry: the first name met stays, the others become its
/// `links`.
fn merge_links(group: Vec<Read1>) -> Vec<(Read1, Vec<PathBuf>)> {
    let mut out: Vec<(Read1, Vec<PathBuf>)> = Vec::with_capacity(group.len());
    let mut by_id: HashMap<FileId, usize> =
        HashMap::with_capacity_and_hasher(group.len(), Default::default());
    for r in group {
        if let Some(id) = r.id {
            if let Some(&i) = by_id.get(&id) {
                out[i].1.push(r.path);
            } else {
                by_id.insert(id, out.len());
                out.push((r, Vec::new()));
            }
        } else {
            out.push((r, Vec::new()));
        }
    }
    out
}

/// Groups by waste, biggest first; then by size and the first path, so that the order is the
/// same every time.
fn order(groups: &mut [Group]) {
    for g in groups.iter_mut() {
        g.files.sort_by(|a, b| a.path.cmp(&b.path));
    }
    groups.sort_by(|a, b| {
        b.wasted()
            .cmp(&a.wasted())
            .then(b.size.cmp(&a.size))
            .then_with(|| a.files[0].path.cmp(&b.files[0].path))
    });
}

/// Whether `path` is still the file a search read: a regular file of the same size and last
/// write time. Asked right before the copies are put in the Recycle Bin.
pub fn unchanged(path: &Path, size: u64, modified: u128) -> bool {
    std::fs::symlink_metadata(path)
        .is_ok_and(|m| m.file_type().is_file() && m.len() == size && modified_stamp(&m) == modified)
}

/// Hashes up to `limit` bytes of `f` from where it stands. `None`: cancelled, a read failed, or
/// the file ended early (it changed).
fn hash(f: &mut File, limit: u64, cancel: &AtomicBool, progress: &Progress) -> Option<[u8; 32]> {
    let mut h = Sha256::new();
    let mut buf = vec![0u8; BUF.min(limit as usize).max(1)];
    let mut left = limit;
    while left > 0 {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let want = buf.len().min(left as usize);
        let n = f.read(&mut buf[..want]).ok()?;
        if n == 0 {
            return None;
        }
        h.update(&buf[..n]);
        left -= n as u64;
        progress.bytes_done.fetch_add(n as u64, Ordering::Relaxed);
    }
    Some(h.finalize().into())
}

/// The first read of a candidate: rules out what changed or isn't a regular file any more, then
/// who the file is and the hash of its start.
fn read_start(c: &Candidate, cancel: &AtomicBool, progress: &Progress) -> Option<Read1> {
    let meta = std::fs::symlink_metadata(&c.path).ok()?;
    if !meta.file_type().is_file() || meta.len() != c.size {
        return None;
    }
    let modified = modified_stamp(&meta);
    let mut f = File::open(&c.path).ok()?;
    let id = file_id(&f);
    let head = hash(&mut f, c.size.min(HEAD), cancel, progress)?;
    Some(Read1 {
        path: c.path.clone(),
        size: c.size,
        modified,
        id,
        head,
    })
}

/// The whole-content hash of a file whose start was read. The file must still be the one read
/// then.
fn read_whole(r: &Read1, cancel: &AtomicBool, progress: &Progress) -> Option<[u8; 32]> {
    let mut f = File::open(&r.path).ok()?;
    if matches!((r.id, file_id(&f)), (Some(before), Some(now)) if before != now) {
        return None;
    }
    if f.metadata().ok()?.len() != r.size {
        return None;
    }
    hash(&mut f, r.size, cancel, progress)
}

/// Maps `f` over `items` on up to `threads` threads, keeping the order of the results.
fn par_map<T: Sync, R: Send>(items: &[T], threads: usize, f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let threads = threads.max(1).min(items.len().max(1));
    if threads <= 1 {
        return items.iter().map(f).collect();
    }
    let chunk = items.len().div_ceil(threads);
    let f = &f;
    let mut out: Vec<R> = Vec::with_capacity(items.len());
    thread::scope(|s| {
        let handles: Vec<_> = items
            .chunks(chunk)
            .map(|part| s.spawn(move || part.iter().map(f).collect::<Vec<R>>()))
            .collect();
        for h in handles {
            if let Ok(part) = h.join() {
                out.extend(part);
            }
        }
    });
    out
}

/// Steps 2 and 3 over the size groups (see the module comment). Blocking; `threads` readers.
pub fn find(
    groups: Vec<Vec<Candidate>>,
    threads: usize,
    cancel: &AtomicBool,
    progress: &Progress,
) -> Outcome {
    let skipped = AtomicU32::new(0);
    let all: Vec<Candidate> = groups.into_iter().flatten().collect();
    progress.start(
        Phase::Starts,
        all.len() as u64,
        all.iter().map(|c| c.size.min(HEAD)).sum(),
    );
    // step 2: the starts, every file once
    let read: Vec<Read1> = par_map(&all, threads, |c| {
        let r = read_start(c, cancel, progress);
        progress.files_done.fetch_add(1, Ordering::Relaxed);
        if r.is_none() && !cancel.load(Ordering::Relaxed) {
            skipped.fetch_add(1, Ordering::Relaxed);
        }
        r
    })
    .into_iter()
    .flatten()
    .collect();
    if cancel.load(Ordering::Relaxed) {
        return Outcome {
            cancelled: true,
            ..Outcome::default()
        };
    }
    // the same size and start, hard links of one file made one (a file whose start differs
    // from the others' is out)
    let mut pending: Vec<Vec<(Read1, Vec<PathBuf>)>> = Vec::new();
    for g in split_by(read, |r| (r.size, r.head)) {
        let g = merge_links(g);
        if g.len() > 1 {
            pending.push(g);
        }
    }
    let (done, whole): (Vec<_>, Vec<_>) = pending.into_iter().partition(|g| g[0].0.size <= HEAD);
    let mut out: Vec<Group> = done.into_iter().map(to_group).collect();
    // step 3: whole files, where the start was not all of them
    let todo: Vec<&(Read1, Vec<PathBuf>)> = whole.iter().flatten().collect();
    progress.start(
        Phase::Whole,
        todo.len() as u64,
        todo.iter().map(|(r, _)| r.size).sum(),
    );
    let hashed: Vec<(PathBuf, Option<[u8; 32]>)> = par_map(&todo, threads, |(r, _)| {
        let h = read_whole(r, cancel, progress);
        progress.files_done.fetch_add(1, Ordering::Relaxed);
        if h.is_none() && !cancel.load(Ordering::Relaxed) {
            skipped.fetch_add(1, Ordering::Relaxed);
        }
        (r.path.clone(), h)
    });
    if cancel.load(Ordering::Relaxed) {
        return Outcome {
            cancelled: true,
            ..Outcome::default()
        };
    }
    let hashed: HashMap<PathBuf, [u8; 32]> = hashed
        .into_iter()
        .filter_map(|(p, h)| h.map(|h| (p, h)))
        .collect();
    for g in whole {
        let known: Vec<_> = g
            .into_iter()
            .filter_map(|e| hashed.get(&e.0.path).map(|h| (*h, e)))
            .collect();
        out.extend(
            split_by(known, |(h, _)| *h)
                .into_iter()
                .map(|g| to_group(g.into_iter().map(|(_, e)| e).collect())),
        );
    }
    order(&mut out);
    progress.phase.store(Phase::Done as u8, Ordering::Relaxed);
    Outcome {
        groups: out,
        skipped: skipped.into_inner(),
        cancelled: false,
    }
}

fn to_group(g: Vec<(Read1, Vec<PathBuf>)>) -> Group {
    Group {
        size: g[0].0.size,
        files: g
            .into_iter()
            .map(|(r, links)| Dup {
                path: r.path,
                modified: r.modified,
                links,
            })
            .collect(),
    }
}

/// How many files a search reads at once when the caller has no preference: up to four.
pub fn default_readers() -> usize {
    thread::available_parallelism().map_or(2, |n| n.get().min(4))
}

/// A search running in the background. Dropping it (closing the tab, a new search) stops it.
pub struct DupScan {
    cancel: Arc<AtomicBool>,
    progress: Arc<Progress>,
    result: Arc<Mutex<Option<Outcome>>>,
    done: Arc<AtomicBool>,
}

impl DupScan {
    /// Searches the files under node `under` of `tree` that are at least `min` bytes.
    pub fn start(tree: Arc<DiskTree>, under: usize, min: u64) -> Self {
        let scan = Self {
            cancel: Arc::default(),
            progress: Arc::default(),
            result: Arc::default(),
            done: Arc::default(),
        };
        let (cancel, progress, result, done) = (
            Arc::clone(&scan.cancel),
            Arc::clone(&scan.progress),
            Arc::clone(&scan.result),
            Arc::clone(&scan.done),
        );
        let _ = thread::Builder::new()
            .name("arke-duplicates".into())
            .spawn(move || {
                let groups = size_groups(&tree, under, min, &cancel);
                drop(tree);
                let out = if cancel.load(Ordering::Relaxed) {
                    Outcome {
                        cancelled: true,
                        ..Outcome::default()
                    }
                } else {
                    find(groups, default_readers(), &cancel, &progress)
                };
                *result.lock() = Some(out);
                done.store(true, Ordering::Release);
            });
        scan
    }

    /// Live counters of the search.
    pub fn progress(&self) -> &Progress {
        &self.progress
    }

    /// Whether the search has finished (or been cancelled and unwound).
    pub fn is_done(&self) -> bool {
        self.done.load(Ordering::Acquire)
    }

    /// The outcome once the search has finished (taken: later calls return `None`).
    pub fn take(&self) -> Option<Outcome> {
        if !self.is_done() {
            return None;
        }
        self.result.lock().take()
    }

    /// Stops the search at its next read.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Drop for DupScan {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{Duration, Instant};

    use crate::disk_usage::Progress as WalkProgress;

    fn search(dir: &Path, min: u64) -> Outcome {
        let tree = DiskTree::build(dir, &AtomicBool::new(false), &WalkProgress::default());
        let groups = size_groups(&tree, 0, min, &AtomicBool::new(false));
        find(groups, 2, &AtomicBool::new(false), &Progress::default())
    }

    fn names(g: &Group) -> Vec<String> {
        let mut v: Vec<String> = g
            .files
            .iter()
            .map(|d| d.path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn sizes_only_one_file_has_are_dropped() {
        let items: Vec<(PathBuf, u64)> =
            [("a", 5), ("b", 7), ("c", 5), ("d", 9), ("e", 9), ("f", 9)]
                .into_iter()
                .map(|(n, s)| (PathBuf::from(n), s))
                .collect();
        let g = group_sizes(items.into_iter());
        let mut lens: Vec<usize> = g.iter().map(Vec::len).collect();
        lens.sort_unstable();
        assert_eq!(lens, vec![2, 3]);
    }

    #[test]
    fn a_split_keeps_order_and_drops_lone_keys() {
        assert_eq!(
            split_by(vec![1, 2, 3, 4, 5, 6], |n| n % 4),
            vec![vec![1, 5], vec![2, 6]]
        );
    }

    #[test]
    fn the_biggest_waste_comes_first() {
        let d = |p: &str| Dup {
            path: p.into(),
            modified: 0,
            links: Vec::new(),
        };
        let mut g = vec![
            Group {
                size: 10,
                files: vec![d("b"), d("a")],
            },
            Group {
                size: 4,
                files: vec![d("x"), d("y"), d("z"), d("w")],
            },
            Group {
                size: 100,
                files: vec![d("m"), d("n")],
            },
        ];
        order(&mut g);
        assert_eq!(
            g.iter().map(Group::wasted).collect::<Vec<_>>(),
            vec![100, 12, 10]
        );
        assert_eq!(g[2].files[0].path, PathBuf::from("a"));
    }

    #[test]
    fn same_start_but_different_end_is_not_a_duplicate() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path();
        let head = vec![b'a'; 1000];
        let mut one = head.clone();
        one.extend_from_slice(b"one");
        let mut two = head;
        two.extend_from_slice(b"two");
        fs::write(root.join("one.bin"), &one).expect("write");
        fs::write(root.join("two.bin"), &two).expect("write");
        fs::write(root.join("copy.bin"), &one).expect("write");
        fs::write(root.join("tiny1.txt"), b"hi").expect("write");
        fs::write(root.join("tiny2.txt"), b"hi").expect("write");
        fs::write(root.join("uniq.txt"), b"unique").expect("write");

        let out = search(root, 1);
        assert!(!out.cancelled);
        assert_eq!(out.groups.len(), 2);
        let big = out
            .groups
            .iter()
            .find(|g| g.size == 1003)
            .expect("big group");
        assert_eq!(names(big), ["copy.bin", "one.bin"]);
        assert_eq!(big.wasted(), 1003);
        let small = out
            .groups
            .iter()
            .find(|g| g.size == 2)
            .expect("small group");
        assert_eq!(names(small), ["tiny1.txt", "tiny2.txt"]);
    }

    #[test]
    fn files_below_the_minimum_are_left_out() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path();
        fs::write(root.join("a.txt"), b"same").expect("write");
        fs::write(root.join("b.txt"), b"same").expect("write");
        let out = search(root, 10);
        assert!(out.groups.is_empty());
        assert_eq!(out.skipped, 0);
    }

    #[test]
    fn background_search_reports_and_hands_over_once() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path();
        fs::write(root.join("a.bin"), vec![7u8; 4096]).expect("write");
        fs::write(root.join("b.bin"), vec![7u8; 4096]).expect("write");
        let tree = Arc::new(DiskTree::build(
            root,
            &AtomicBool::new(false),
            &WalkProgress::default(),
        ));
        let scan = DupScan::start(tree, 0, 1);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !scan.is_done() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(scan.is_done());
        let out = scan.take().expect("outcome");
        assert_eq!(out.groups.len(), 1);
        assert_eq!(out.groups[0].files.len(), 2);
        assert_eq!(scan.progress().phase(), Phase::Done);
        assert!(scan.take().is_none());
    }

    #[test]
    fn unchanged_spots_a_modified_file() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let p = tmp.path().join("f.bin");
        fs::write(&p, b"one").expect("write");
        let meta = fs::metadata(&p).expect("meta");
        let stamp = modified_stamp(&meta);
        assert!(unchanged(&p, 3, stamp));
        assert!(!unchanged(&p, 4, stamp));
        fs::write(&p, b"three").expect("write");
        assert!(!unchanged(&p, 3, stamp));
    }

    #[test]
    fn default_ticks_keep_the_newest_and_total_waste() {
        let g = |size: u64, files: Vec<Dup>| Group { size, files };
        let d = |p: &str, modified: u128, links: Vec<PathBuf>| Dup {
            path: p.into(),
            modified,
            links,
        };
        let out = Outcome {
            groups: vec![
                g(
                    100,
                    vec![d("a", 1, vec![]), d("b", 3, vec![]), d("c", 2, vec![])],
                ),
                g(10, vec![d("x", 5, vec!["y2".into()]), d("y", 3, vec![])]),
            ],
            skipped: 0,
            cancelled: false,
        };
        let ticks = default_ticks(&out);
        assert_eq!(ticks[0], [true, false, true]); // newest "b" kept
        assert_eq!(ticks[1], [false, true]); // newest (linked) kept; the plain copy goes
        assert_eq!(out.groups[0].wasted(), 200);
        assert_eq!(out.groups[1].wasted(), 10);
        assert_eq!(ticked_waste(&out, &ticks), 210);
        // ticking everything leaves one copy per group
        let all = vec![vec![true; 3], vec![true; 2]];
        assert_eq!(ticked_waste(&out, &all), 100 * 2 + 10);
    }

    #[cfg(unix)]
    #[test]
    fn hard_links_are_one_entry_and_free_nothing() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path();
        fs::write(root.join("orig.bin"), vec![3u8; 2048]).expect("write");
        fs::hard_link(root.join("orig.bin"), root.join("alias.bin")).expect("link");
        fs::write(root.join("other.bin"), vec![3u8; 2048]).expect("write");
        let out = search(root, 1);
        assert_eq!(out.groups.len(), 1);
        let g = &out.groups[0];
        assert_eq!(g.files.len(), 2);
        let with_link = g
            .files
            .iter()
            .find(|d| !d.links.is_empty())
            .expect("linked");
        assert_eq!(with_link.links.len(), 1);
        // one plain copy left over the kept linked file, so exactly one copy's worth is wasted
        assert_eq!(g.wasted(), 2048);
    }
}
