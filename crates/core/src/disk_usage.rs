//! Disk usage: where the space under a folder goes, kept as a compact tree so the UI can sort
//! by size, show percentages and lay the tree out as a treemap ([`crate::treemap`]).
//!
//! Ported from RustyFiles `crates/rf-win/src/diskusage.rs` and `crates/rf-app/src/disk_usage.rs`
//! (<https://github.com/gelenmedya/rustyfiles>, MIT License, © RustyFiles contributors), rewritten
//! on `std` only so it lives in the platform-independent core:
//! - structure-of-arrays tree instead of per-node structs: one flat name list, parent list, size
//!   list etc., so a million-entry folder costs a handful of allocations instead of a million;
//! - totals are summed bottom-up once at the end (parents always get a smaller id than their
//!   children), not on every insert;
//! - symlinks/junctions are neither followed nor counted (no double counting, no cycles);
//! - the walk runs on a background thread, reports live progress and stops when cancelled.
//!
//! Sizes come in two metrics: `Logical` (file length, what Explorer's "Size" shows) and
//! `Allocated` (disk clusters used, what "Size on disk" shows; equal to `Logical` on platforms
//! without clusters).

use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;

use parking_lot::Mutex;

/// Which size a view shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Metric {
    /// File length in bytes.
    #[default]
    Logical,
    /// Disk space actually taken (clusters / blocks).
    Allocated,
}

impl Metric {
    /// Size of a node in this metric.
    fn of(self, tree: &DiskTree, i: usize) -> u64 {
        match self {
            Self::Logical => tree.size(i),
            Self::Allocated => tree.allocated(i),
        }
    }
}

/// Live counters of a running [`DiskScan`].
#[derive(Debug, Default)]
pub struct Progress {
    files: AtomicU64,
    bytes: AtomicU64,
    dirs: AtomicU64,
}

impl Progress {
    /// Files and logical bytes seen so far.
    pub fn snapshot(&self) -> (u64, u64) {
        (
            self.files.load(Ordering::Relaxed),
            self.bytes.load(Ordering::Relaxed),
        )
    }

    /// Folders entered so far.
    pub fn dirs(&self) -> u64 {
        self.dirs.load(Ordering::Relaxed)
    }
}

/// A scanned folder tree in compact form. Node 0 is the scanned root; every other node's parent
/// has a smaller id.
#[derive(Debug, Default)]
pub struct DiskTree {
    root: PathBuf,
    names: Vec<String>,
    parents: Vec<Option<u32>>,
    is_dir: Vec<bool>,
    sizes: Vec<u64>,
    allocated: Vec<u64>,
    files: Vec<u32>,
    first_child: Vec<Option<u32>>,
    next_sibling: Vec<Option<u32>>,
    skipped: u32,
    cancelled: bool,
}

/// Blocks-to-bytes on unix; elsewhere there are no clusters to ask about, so report the length.
#[cfg(unix)]
fn allocated_bytes(meta: &Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt as _;
    meta.blocks().saturating_mul(512)
}

#[cfg(not(unix))]
fn allocated_bytes(meta: &Metadata) -> u64 {
    meta.len()
}

impl DiskTree {
    /// Walks `root` and everything below it. Cancelling stops at the next directory entry; the
    /// partial tree is still returned and reports [`Self::is_cancelled`].
    pub fn build(root: &Path, cancel: &AtomicBool, progress: &Progress) -> Self {
        let mut tree = Self {
            root: root.to_path_buf(),
            ..Self::default()
        };
        let root_name = root.file_name().map_or_else(
            || root.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        tree.push_node(root_name, None, true, 0, 0, 0);
        tree.next_sibling.push(None);

        let mut stack: Vec<(u32, PathBuf)> = vec![(0, root.to_path_buf())];
        while let Some((dir_id, dir_path)) = stack.pop() {
            if cancel.load(Ordering::Relaxed) {
                tree.cancelled = true;
                break;
            }
            let rd = match std::fs::read_dir(&dir_path) {
                Ok(rd) => rd,
                Err(_) => {
                    if dir_id != 0 {
                        tree.skipped = tree.skipped.saturating_add(1);
                    }
                    continue;
                }
            };
            for entry in rd {
                if cancel.load(Ordering::Relaxed) {
                    tree.cancelled = true;
                    break;
                }
                let Ok(entry) = entry else {
                    tree.skipped = tree.skipped.saturating_add(1);
                    continue;
                };
                let Ok(ft) = entry.file_type() else {
                    tree.skipped = tree.skipped.saturating_add(1);
                    continue;
                };
                if ft.is_symlink() {
                    continue;
                }
                let Ok(meta) = entry.metadata() else {
                    tree.skipped = tree.skipped.saturating_add(1);
                    continue;
                };
                let name = entry.file_name().to_string_lossy().into_owned();
                let id = u32::try_from(tree.names.len()).unwrap_or(u32::MAX);
                if id == u32::MAX {
                    tree.skipped = tree.skipped.saturating_add(1);
                    continue;
                }
                let parent = dir_id as usize;
                let next = tree.first_child[parent];
                if ft.is_dir() {
                    tree.push_node(name, Some(dir_id), true, 0, 0, 0);
                    tree.next_sibling.push(next);
                    let child = tree.names.len() - 1;
                    tree.first_child[parent] = Some(child as u32);
                    progress.dirs.fetch_add(1, Ordering::Relaxed);
                    stack.push((id, entry.path()));
                } else {
                    let len = meta.len();
                    tree.push_node(name, Some(dir_id), false, len, allocated_bytes(&meta), 1);
                    tree.next_sibling.push(next);
                    let child = tree.names.len() - 1;
                    tree.first_child[parent] = Some(child as u32);
                    progress.files.fetch_add(1, Ordering::Relaxed);
                    progress.bytes.fetch_add(len, Ordering::Relaxed);
                }
            }
        }

        // Children always have a larger id than their parent, so one reverse pass folds every
        // subtree total into its parent (files carry their own size; folders start at zero).
        for i in (1..tree.names.len()).rev() {
            if let Some(p) = tree.parents[i] {
                let p = p as usize;
                tree.sizes[p] = tree.sizes[p].saturating_add(tree.sizes[i]);
                tree.allocated[p] = tree.allocated[p].saturating_add(tree.allocated[i]);
                tree.files[p] = tree.files[p].saturating_add(tree.files[i]);
            }
        }
        tree
    }

    fn push_node(
        &mut self,
        name: String,
        parent: Option<u32>,
        is_dir: bool,
        size: u64,
        allocated: u64,
        files: u32,
    ) {
        self.names.push(name);
        self.parents.push(parent);
        self.is_dir.push(is_dir);
        self.sizes.push(size);
        self.allocated.push(allocated);
        self.files.push(files);
        self.first_child.push(None);
    }

    /// The folder this tree was built from.
    pub fn root_path(&self) -> &Path {
        &self.root
    }

    /// Number of nodes, including the root.
    pub fn len(&self) -> usize {
        self.names.len()
    }

    /// Whether the tree has no nodes (only a default-constructed value).
    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// Whether the scan was stopped early; sizes are then an undercount.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled
    }

    /// Entries (folders or files) that could not be read or counted.
    pub fn skipped(&self) -> u32 {
        self.skipped
    }

    /// Display name of node `i`.
    pub fn name(&self, i: usize) -> &str {
        &self.names[i]
    }

    /// Whether node `i` is a folder.
    pub fn is_dir(&self, i: usize) -> bool {
        self.is_dir[i]
    }

    /// Parent of node `i`; `None` for the root.
    pub fn parent(&self, i: usize) -> Option<usize> {
        self.parents[i].map(|p| p as usize)
    }

    /// Logical size in bytes (subtree total for folders).
    pub fn size(&self, i: usize) -> u64 {
        self.sizes[i]
    }

    /// Allocated size in bytes (subtree total for folders).
    pub fn allocated(&self, i: usize) -> u64 {
        self.allocated[i]
    }

    /// Size of node `i` in the given metric.
    pub fn weight(&self, i: usize, metric: Metric) -> u64 {
        metric.of(self, i)
    }

    /// Number of files below node `i` (1 for a file).
    pub fn files(&self, i: usize) -> u32 {
        self.files[i]
    }

    /// Direct children of node `i`, in reverse listing order.
    pub fn children(&self, i: usize) -> ChildIter<'_> {
        ChildIter {
            tree: self,
            next: self.first_child[i],
        }
    }

    /// Direct children of node `i`, largest first in `metric`. Zero-weight children are left
    /// out (they take no room in a treemap).
    pub fn sorted_children(&self, i: usize, metric: Metric) -> Vec<u32> {
        let mut kids: Vec<u32> = self
            .children(i)
            .filter(|&c| metric.of(self, c as usize) > 0)
            .collect();
        kids.sort_unstable_by(|&a, &b| {
            metric
                .of(self, b as usize)
                .cmp(&metric.of(self, a as usize))
                .then_with(|| self.names[a as usize].cmp(&self.names[b as usize]))
        });
        kids
    }

    /// Full path of node `i`.
    pub fn path(&self, i: usize) -> PathBuf {
        let mut names = Vec::new();
        let mut cur = Some(i);
        while let Some(c) = cur {
            names.push(self.names[c].as_str());
            cur = self.parents[c].map(|p| p as usize);
        }
        let mut path = self.root.clone();
        for name in names.iter().rev().skip(1) {
            path.push(name);
        }
        path
    }

    /// Finds the node for `path` (which must be the root or below it), matching names exactly.
    pub fn find(&self, path: &Path) -> Option<usize> {
        let rel = path.strip_prefix(&self.root).ok()?;
        let mut cur = 0usize;
        for comp in rel.components() {
            let Some(want) = comp.as_os_str().to_str() else {
                return None;
            };
            let mut it = self.children(cur);
            if let Some(c) = it.find(|&c| self.names[c as usize] == want) {
                cur = c as usize;
                continue;
            }
            return None;
        }
        Some(cur)
    }
}

/// Iterator over a node's direct children.
pub struct ChildIter<'a> {
    tree: &'a DiskTree,
    next: Option<u32>,
}

impl Iterator for ChildIter<'_> {
    type Item = u32;

    fn next(&mut self) -> Option<u32> {
        let cur = self.next?;
        self.next = self.tree.next_sibling[cur as usize];
        Some(cur)
    }
}

/// A running disk-usage scan. Dropping (or calling [`cancel`](Self::cancel)) stops the walk.
pub struct DiskScan {
    cancel: Arc<AtomicBool>,
    progress: Arc<Progress>,
    result: Arc<Mutex<Option<DiskTree>>>,
    done: Arc<AtomicBool>,
}

impl DiskScan {
    /// Starts walking `root` on a background thread. Progress is available right away, the tree
    /// once [`take`](Self::take) returns it.
    pub fn start(root: PathBuf) -> Self {
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(Progress::default());
        let result: Arc<Mutex<Option<DiskTree>>> = Arc::new(Mutex::new(None));
        let done = Arc::new(AtomicBool::new(false));
        let (c, p, r, d) = (
            Arc::clone(&cancel),
            Arc::clone(&progress),
            Arc::clone(&result),
            Arc::clone(&done),
        );
        let _ = thread::Builder::new()
            .name("arke-disk-usage".into())
            .spawn(move || {
                let tree = DiskTree::build(&root, &c, &p);
                *r.lock() = Some(tree);
                d.store(true, Ordering::Release);
            });
        Self {
            cancel,
            progress,
            result,
            done,
        }
    }

    /// Files and logical bytes seen so far.
    pub fn progress(&self) -> (u64, u64) {
        self.progress.snapshot()
    }

    /// Folders entered so far.
    pub fn dirs(&self) -> u64 {
        self.progress.dirs()
    }

    /// Whether the walk has finished (or been cancelled and unwound).
    pub fn is_done(&self) -> bool {
        self.done.load(Ordering::Acquire)
    }

    /// Takes the finished tree, once; `None` while the scan is still running.
    pub fn take(&self) -> Option<DiskTree> {
        if !self.is_done() {
            return None;
        }
        self.result.lock().take()
    }

    /// Asks the walk to stop at the next entry; the partial tree still arrives.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Drop for DiskScan {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn write(dir: &Path, name: &str, len: usize) {
        std::fs::write(dir.join(name), vec![0u8; len]).expect("write test file");
    }

    #[test]
    fn totals_children_and_paths() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path();
        std::fs::create_dir(root.join("big")).expect("mkdir");
        std::fs::create_dir(root.join("empty")).expect("mkdir");
        std::fs::create_dir(root.join("big/nested")).expect("mkdir");
        write(root, "top.txt", 10);
        write(&root.join("big"), "a.bin", 100);
        write(&root.join("big"), "b.bin", 50);
        write(&root.join("big/nested"), "c.bin", 7);

        let cancel = AtomicBool::new(false);
        let progress = Progress::default();
        let tree = DiskTree::build(root, &cancel, &progress);

        assert_eq!(tree.len(), 8); // root, 3 dirs, 4 files
        assert!(!tree.is_cancelled());
        assert_eq!(tree.size(0), 167);
        assert_eq!(tree.files(0), 4);
        assert!(tree.allocated(0) >= tree.size(0) || cfg!(not(unix)));
        assert_eq!(progress.snapshot(), (4, 167));

        let big = tree.find(&root.join("big")).expect("big");
        assert_eq!(tree.path(big), root.join("big"));
        assert_eq!(tree.size(big), 157);
        assert_eq!(tree.files(big), 3);

        let sorted = tree.sorted_children(0, Metric::Logical);
        let names: Vec<&str> = sorted.iter().map(|&c| tree.name(c as usize)).collect();
        assert_eq!(names, ["big", "top.txt"]); // "empty" has zero weight and is left out
        let nested = tree.find(&root.join("big/nested")).expect("nested");
        assert_eq!(tree.parent(nested), Some(big));
        assert_eq!(tree.path(nested), root.join("big/nested"));
        assert_eq!(tree.sorted_children(0, Metric::Allocated)[0], sorted[0]);
        assert!(tree.find(&root.join("missing")).is_none());
    }

    #[test]
    fn missing_root_is_an_empty_tree() {
        let tree = DiskTree::build(
            Path::new("/definitely/not/here"),
            &AtomicBool::new(false),
            &Progress::default(),
        );
        assert_eq!(tree.len(), 1);
        assert_eq!(tree.size(0), 0);
        assert!(tree.children(0).next().is_none());
    }

    #[test]
    fn scan_runs_in_background_and_hands_over_once() {
        let tmp = tempfile::tempdir().expect("tempdir");
        write(tmp.path(), "x", 42);
        let scan = DiskScan::start(tmp.path().to_path_buf());
        let deadline = Instant::now() + Duration::from_secs(5);
        while !scan.is_done() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(scan.is_done());
        let tree = scan.take().expect("tree");
        assert_eq!(tree.size(0), 42);
        assert!(scan.take().is_none());
    }
}
