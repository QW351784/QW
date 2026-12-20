//! Folder sync / mirror jobs: compare two folders, plan the copies and deletions that make one
//! side match the other (or make both sides meet in [`SyncMode::TwoWay`]), run the plan with
//! progress and cancel, and resume an interrupted run from a journal.
//!
//! Comparison uses size and last-write time first ([`TIME_TOLERANCE_MS`] covers FAT/exFAT
//! timestamps); [`SyncOptions::check_content`] adds a SHA-256 pass over equal-size files.
//! Symbolic links and junctions are never followed, copied or deleted: a path that is a link on
//! the writing side fails its step instead of being written through. Copies go to a `.qwpart`
//! file next to the destination and are renamed into place only when complete, so a cancelled or
//! crashed run never leaves a half-written destination file and the next run continues from the
//! bytes already in the `.qwpart` file.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, UNIX_EPOCH};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::hash_verify::{Algorithm, hash_file};

/// Modified-time difference ignored when comparing two files (FAT and exFAT keep 2 second steps).
pub const TIME_TOLERANCE_MS: u64 = 2_000;

/// Suffix of the temporary file a copy writes before renaming it into place.
pub const PARTIAL_SUFFIX: &str = ".qwpart";

/// Copy chunk size.
const CHUNK: usize = 256 * 1024;

/// One of the two folders being synced.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Side {
    /// The left folder.
    Left,
    /// The right folder.
    Right,
}

impl Side {
    /// The other side.
    #[must_use]
    pub const fn other(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
}

/// What a sync does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SyncMode {
    /// Copy new and changed files left to right; files that exist only on the right stay.
    UpdateLeftToRight,
    /// Make the right folder match the left: also delete entries that exist only on the right.
    MirrorLeftToRight,
    /// Copy new and changed files right to left; files that exist only on the left stay.
    UpdateRightToLeft,
    /// Make the left folder match the right: also delete entries that exist only on the left.
    MirrorRightToLeft,
    /// The newer file wins in either direction; nothing is deleted and disagreements that cannot
    /// be decided by time (same time, different content or kind) are reported as conflicts.
    TwoWay,
}

impl SyncMode {
    /// For the one-way modes: the side copied from, the side written to, and whether
    /// destination-only entries are deleted. `None` for [`SyncMode::TwoWay`].
    pub const fn one_way(self) -> Option<(Side, Side, bool)> {
        match self {
            Self::UpdateLeftToRight => Some((Side::Left, Side::Right, false)),
            Self::MirrorLeftToRight => Some((Side::Left, Side::Right, true)),
            Self::UpdateRightToLeft => Some((Side::Right, Side::Left, false)),
            Self::MirrorRightToLeft => Some((Side::Right, Side::Left, true)),
            Self::TwoWay => None,
        }
    }
}

/// Size and last-write time of one entry as seen when the folders were scanned.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamp {
    /// Whether this is a folder.
    pub is_dir: bool,
    /// File size in bytes; 0 for folders.
    pub size: u64,
    /// Last-write time in milliseconds since the Unix epoch; 0 when unknown.
    pub modified_ms: u64,
}

/// How one relative path compares between the two folders.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PairState {
    /// Same kind, and for files the same size and (within tolerance) the same time.
    Equal,
    /// Only the left folder has it.
    LeftOnly,
    /// Only the right folder has it.
    RightOnly,
    /// A file on both sides; the left copy was modified later.
    LeftNewer,
    /// A file on both sides; the right copy was modified later.
    RightNewer,
    /// A file on both sides with the same (or unknown) time but a different size, or the same
    /// size with a different content when the content check found it.
    Differ,
    /// A folder on one side and a file with the same name on the other.
    TypeMismatch,
}

/// Options for [`build_plan`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncOptions {
    /// What the sync does.
    pub mode: SyncMode,
    /// Also compare equal-size files by SHA-256, not just by time (slower, catches edits that
    /// kept the size).
    pub check_content: bool,
}

impl SyncOptions {
    /// Options for `mode` with the content check off.
    pub const fn new(mode: SyncMode) -> Self {
        Self {
            mode,
            check_content: false,
        }
    }
}

/// One relative path, its state on both sides, and what the comparison found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncEntry {
    /// Relative path as shown to the user (the left folder's spelling, or the right's when only
    /// the right folder has it).
    pub rel: PathBuf,
    /// How the two sides compare.
    pub state: PairState,
    /// The left copy's stamp, when present.
    pub left: Option<Stamp>,
    /// The right copy's stamp, when present.
    pub right: Option<Stamp>,
}

/// One operation in a sync plan. Paths are relative to the plan's roots.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SyncStep {
    /// Create the folder `rel` on `side`. Does nothing when it already exists.
    MakeDir {
        /// Relative path of the folder.
        rel: PathBuf,
        /// Side where the folder is created.
        side: Side,
    },
    /// Copy a file from one side to the other.
    Copy {
        /// Relative path of the source file on the `from` side.
        source_rel: PathBuf,
        /// Relative path of the destination on the other side.
        dest_rel: PathBuf,
        /// Side the source file lives on; the destination is on the other side.
        from: Side,
        /// Source size when the plan was made (checked again before copying).
        size: u64,
        /// Source last-write time in milliseconds since the Unix epoch, written onto the copy.
        modified_ms: u64,
    },
    /// Delete the file or folder tree at `rel` on `side`. Missing paths are skipped.
    Remove {
        /// Relative path to delete.
        rel: PathBuf,
        /// Side where it is deleted.
        side: Side,
    },
}

impl SyncStep {
    /// The relative path this step acts on (the destination for a copy).
    pub fn rel(&self) -> &Path {
        match self {
            Self::MakeDir { rel, .. } | Self::Remove { rel, .. } => rel,
            Self::Copy { dest_rel, .. } => dest_rel,
        }
    }
}

/// Counts for a plan, taken when it was built.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanStats {
    /// Entries compared in total.
    pub entries: u64,
    /// Entries that already match.
    pub equal: u64,
    /// File copies planned.
    pub copy_files: u64,
    /// Bytes to copy (sum of the planned file sizes).
    pub copy_bytes: u64,
    /// Folders to create.
    pub make_dirs: u64,
    /// Files to delete.
    pub remove_files: u64,
    /// Folders (with everything inside) to delete.
    pub remove_dirs: u64,
    /// File bytes that will be deleted.
    pub remove_bytes: u64,
    /// Disagreements a two-way sync cannot decide (same time, different content or kind).
    pub conflicts: u64,
    /// Entries left alone because a parent folder is a conflict.
    pub blocked: u64,
}

/// A complete sync plan: the comparison, the steps in execution order, and the counts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncPlan {
    /// Left folder root.
    pub left: PathBuf,
    /// Right folder root.
    pub right: PathBuf,
    /// What the sync does.
    pub mode: SyncMode,
    /// Whether the content check was on when the plan was made.
    pub check_content: bool,
    /// The comparison result for every relative path.
    pub entries: Vec<SyncEntry>,
    /// Steps in execution order: removals, then folder creation, then copies.
    pub steps: Vec<SyncStep>,
    /// Counts for the plan.
    pub stats: PlanStats,
}

impl SyncPlan {
    /// Root folder of `side`.
    pub fn root(&self, side: Side) -> &Path {
        match side {
            Side::Left => &self.left,
            Side::Right => &self.right,
        }
    }

    /// Whether the plan has no steps (everything already matches, or only conflicts remain).
    pub fn is_noop(&self) -> bool {
        self.steps.is_empty()
    }
}

/// One folder's listing: case-insensitive relative path key (`a/b.txt`) to its actual spelling
/// and stamp.
struct Scanned {
    rel: PathBuf,
    stamp: Stamp,
}

/// Builds a plan for syncing `left` and `right`. Both folders must exist. Any folder or file
/// under them that cannot be read fails the scan, so a permission problem never turns into
/// "missing on this side" (which mirror mode would otherwise delete on the other side).
///
/// Links are skipped; `.qwpart` files (partial copies) are ignored.
#[expect(
    clippy::too_many_lines,
    reason = "one pass over both folder listings: compare, plan, then count"
)]
pub fn build_plan(left: &Path, right: &Path, options: &SyncOptions) -> io::Result<SyncPlan> {
    let left_map = scan_folder(left)?;
    let right_map = scan_folder(right)?;
    let mut keys: BTreeSet<&str> = BTreeSet::new();
    keys.extend(left_map.keys().map(String::as_str));
    keys.extend(right_map.keys().map(String::as_str));

    let mut entries: Vec<SyncEntry> = Vec::with_capacity(keys.len());
    let mut removes: Vec<SyncStep> = Vec::new();
    let mut makes: Vec<SyncStep> = Vec::new();
    let mut copies: Vec<SyncStep> = Vec::new();
    let mut removed_left: BTreeSet<String> = BTreeSet::new();
    let mut removed_right: BTreeSet<String> = BTreeSet::new();
    let mut blocked_left: BTreeSet<String> = BTreeSet::new();
    let mut blocked_right: BTreeSet<String> = BTreeSet::new();
    let mut conflicts = 0u64;
    let mut blocked = 0u64;

    for key in keys {
        let (l, r) = (left_map.get(key), right_map.get(key));
        let (state, rel) = match (l, r) {
            (Some(l), Some(r)) => {
                let state = classify(
                    Some(&l.stamp),
                    Some(&r.stamp),
                    options,
                    Some(&left.join(&l.rel)),
                    Some(&right.join(&r.rel)),
                )?;
                (state, l.rel.clone())
            }
            (Some(l), None) => (PairState::LeftOnly, l.rel.clone()),
            (None, Some(r)) => (PairState::RightOnly, r.rel.clone()),
            (None, None) => continue,
        };
        entries.push(SyncEntry {
            rel,
            state,
            left: l.map(|s| s.stamp),
            right: r.map(|s| s.stamp),
        });

        if let Some((src_side, dst_side, mirror)) = options.mode.one_way() {
            let (s, d) = match src_side {
                Side::Left => (l, r),
                Side::Right => (r, l),
            };
            match (s, d) {
                (Some(s), None) => {
                    if s.stamp.is_dir {
                        makes.push(SyncStep::MakeDir {
                            rel: s.rel.clone(),
                            side: dst_side,
                        });
                    } else {
                        copies.push(copy_step(src_side, &s.rel, &s.rel, s.stamp));
                    }
                }
                (None, Some(d)) => {
                    if mirror {
                        let set = set_for(dst_side, &mut removed_left, &mut removed_right);
                        push_remove(&mut removes, set, dst_side, key, &d.rel, d.stamp.is_dir);
                    }
                }
                (Some(s), Some(d)) => match (s.stamp.is_dir, d.stamp.is_dir) {
                    (true, true) => {}
                    (true, false) => {
                        // A folder on the source, a file on the destination: delete the file,
                        // make the folder; the files inside follow as their own entries.
                        let set = set_for(dst_side, &mut removed_left, &mut removed_right);
                        push_remove(&mut removes, set, dst_side, key, &d.rel, false);
                        makes.push(SyncStep::MakeDir {
                            rel: s.rel.clone(),
                            side: dst_side,
                        });
                    }
                    (false, true) => {
                        // A file on the source, a folder on the destination: remove the folder
                        // tree, then copy the file into its place.
                        let set = set_for(dst_side, &mut removed_left, &mut removed_right);
                        push_remove(&mut removes, set, dst_side, key, &d.rel, true);
                        copies.push(copy_step(src_side, &s.rel, &d.rel, s.stamp));
                    }
                    (false, false) => {
                        if state != PairState::Equal {
                            copies.push(copy_step(src_side, &s.rel, &d.rel, s.stamp));
                        }
                    }
                },
                (None, None) => {}
            }
        } else {
            if covered(key, &blocked_left) || covered(key, &blocked_right) {
                blocked += 1;
                continue;
            }
            match state {
                PairState::Equal => {}
                PairState::LeftOnly => {
                    if let Some(l) = l {
                        if l.stamp.is_dir {
                            makes.push(SyncStep::MakeDir {
                                rel: l.rel.clone(),
                                side: Side::Right,
                            });
                        } else {
                            copies.push(copy_step(Side::Left, &l.rel, &l.rel, l.stamp));
                        }
                    }
                }
                PairState::RightOnly => {
                    if let Some(r) = r {
                        if r.stamp.is_dir {
                            makes.push(SyncStep::MakeDir {
                                rel: r.rel.clone(),
                                side: Side::Left,
                            });
                        } else {
                            copies.push(copy_step(Side::Right, &r.rel, &r.rel, r.stamp));
                        }
                    }
                }
                PairState::LeftNewer => {
                    if let (Some(l), Some(r)) = (l, r) {
                        copies.push(copy_step(Side::Left, &l.rel, &r.rel, l.stamp));
                    }
                }
                PairState::RightNewer => {
                    if let (Some(r), Some(l)) = (r, l) {
                        copies.push(copy_step(Side::Right, &r.rel, &l.rel, r.stamp));
                    }
                }
                PairState::Differ => conflicts += 1,
                PairState::TypeMismatch => {
                    conflicts += 1;
                    if l.is_some_and(|s| s.stamp.is_dir) {
                        blocked_left.insert(key.to_string());
                    }
                    if r.is_some_and(|s| s.stamp.is_dir) {
                        blocked_right.insert(key.to_string());
                    }
                }
            }
        }
    }

    removes.sort_by(|a, b| {
        let (ra, rb) = (a.rel(), b.rel());
        depth(rb).cmp(&depth(ra)).then_with(|| ra.cmp(rb))
    });
    makes.sort_by(|a, b| {
        let (ra, rb) = (a.rel(), b.rel());
        depth(ra).cmp(&depth(rb)).then_with(|| ra.cmp(rb))
    });
    copies.sort_by(|a, b| a.rel().cmp(b.rel()));

    let mut steps = Vec::with_capacity(removes.len() + makes.len() + copies.len());
    steps.extend(removes);
    steps.extend(makes);
    steps.extend(copies);

    let equal = entries
        .iter()
        .filter(|e| e.state == PairState::Equal)
        .count() as u64;
    let mut stats = PlanStats {
        entries: entries.len() as u64,
        equal,
        conflicts,
        blocked,
        ..PlanStats::default()
    };
    for step in &steps {
        match step {
            SyncStep::MakeDir { .. } => stats.make_dirs += 1,
            SyncStep::Copy { size, .. } => {
                stats.copy_files += 1;
                stats.copy_bytes += size;
            }
            SyncStep::Remove { rel, side } => {
                let map = match side {
                    Side::Left => &left_map,
                    Side::Right => &right_map,
                };
                let key = rel_key(rel);
                match map.get(&key) {
                    Some(scanned) if scanned.stamp.is_dir => {
                        stats.remove_dirs += 1;
                        let prefix = format!("{key}/");
                        for (k, e) in map {
                            if k.starts_with(&prefix) && !e.stamp.is_dir {
                                stats.remove_bytes += e.stamp.size;
                            }
                        }
                    }
                    Some(scanned) => {
                        stats.remove_files += 1;
                        stats.remove_bytes += scanned.stamp.size;
                    }
                    None => stats.remove_files += 1,
                }
            }
        }
    }

    Ok(SyncPlan {
        left: left.to_path_buf(),
        right: right.to_path_buf(),
        mode: options.mode,
        check_content: options.check_content,
        entries,
        steps,
        stats,
    })
}

/// Scanner for one root folder.
fn scan_folder(root: &Path) -> io::Result<BTreeMap<String, Scanned>> {
    let meta = fs::symlink_metadata(root)?;
    if !meta.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("not a folder: {}", root.display()),
        ));
    }
    let mut out = BTreeMap::new();
    let mut stack: Vec<(PathBuf, PathBuf)> = vec![(PathBuf::new(), root.to_path_buf())];
    while let Some((rel_dir, abs_dir)) = stack.pop() {
        for entry in fs::read_dir(&abs_dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let file_type = entry.file_type()?;
            if file_type.is_symlink() {
                // Never followed, never copied, never deleted.
                continue;
            }
            let rel = rel_dir.join(&name);
            if file_type.is_dir() {
                let meta = entry.metadata()?;
                let stamp = Stamp {
                    is_dir: true,
                    size: 0,
                    modified_ms: modified_millis(&meta),
                };
                out.insert(
                    rel_key(&rel),
                    Scanned {
                        rel: rel.clone(),
                        stamp,
                    },
                );
                stack.push((rel, entry.path()));
            } else if file_type.is_file() {
                if is_partial_name(&name) {
                    continue;
                }
                let meta = entry.metadata()?;
                let stamp = Stamp {
                    is_dir: false,
                    size: meta.len(),
                    modified_ms: modified_millis(&meta),
                };
                out.insert(rel_key(&rel), Scanned { rel, stamp });
            }
        }
    }
    Ok(out)
}

fn copy_step(from: Side, source_rel: &Path, dest_rel: &Path, stamp: Stamp) -> SyncStep {
    SyncStep::Copy {
        source_rel: source_rel.to_path_buf(),
        dest_rel: dest_rel.to_path_buf(),
        from,
        size: stamp.size,
        modified_ms: stamp.modified_ms,
    }
}

fn set_for<'a>(
    side: Side,
    left: &'a mut BTreeSet<String>,
    right: &'a mut BTreeSet<String>,
) -> &'a mut BTreeSet<String> {
    match side {
        Side::Left => left,
        Side::Right => right,
    }
}

/// Adds a removal unless an ancestor folder on the same side is already being removed.
fn push_remove(
    removes: &mut Vec<SyncStep>,
    removed_dirs: &mut BTreeSet<String>,
    side: Side,
    key: &str,
    rel: &Path,
    is_dir: bool,
) {
    if covered(key, removed_dirs) {
        return;
    }
    if is_dir {
        removed_dirs.insert(key.to_string());
    }
    removes.push(SyncStep::Remove {
        rel: rel.to_path_buf(),
        side,
    });
}

fn classify(
    left: Option<&Stamp>,
    right: Option<&Stamp>,
    options: &SyncOptions,
    left_path: Option<&Path>,
    right_path: Option<&Path>,
) -> io::Result<PairState> {
    match (left, right) {
        (None, None) => Ok(PairState::Equal),
        (Some(_), None) => Ok(PairState::LeftOnly),
        (None, Some(_)) => Ok(PairState::RightOnly),
        (Some(l), Some(r)) => {
            if l.is_dir != r.is_dir {
                return Ok(PairState::TypeMismatch);
            }
            if l.is_dir {
                return Ok(PairState::Equal);
            }
            let mut content_differed = false;
            if options.check_content
                && l.size == r.size
                && let (Some(lp), Some(rp)) = (left_path, right_path)
            {
                if same_content(lp, rp)? {
                    return Ok(PairState::Equal);
                }
                content_differed = true;
            }
            let times_known = l.modified_ms != 0 && r.modified_ms != 0;
            if times_known && l.modified_ms.abs_diff(r.modified_ms) > TIME_TOLERANCE_MS {
                return Ok(if l.modified_ms > r.modified_ms {
                    PairState::LeftNewer
                } else {
                    PairState::RightNewer
                });
            }
            Ok(if l.size == r.size && !content_differed {
                PairState::Equal
            } else {
                PairState::Differ
            })
        }
    }
}

fn same_content(left: &Path, right: &Path) -> io::Result<bool> {
    let a = hash_file(left, &[Algorithm::Sha256])?;
    let b = hash_file(right, &[Algorithm::Sha256])?;
    Ok(a.sha256 == b.sha256)
}

/// Lowercase relative path key with `/` separators, matching Windows' case-insensitive names on
/// every platform.
fn rel_key(rel: &Path) -> String {
    let mut key = String::new();
    for part in rel.components() {
        if !key.is_empty() {
            key.push('/');
        }
        key.push_str(&part.as_os_str().to_string_lossy().to_lowercase());
    }
    key
}

/// Whether one of the folders named by `dirs` (keys) is a proper ancestor of `key`.
fn covered(key: &str, dirs: &BTreeSet<String>) -> bool {
    let mut start = 0;
    while let Some(offset) = key[start..].find('/') {
        let end = start + offset;
        if dirs.contains(&key[..end]) {
            return true;
        }
        start = end + 1;
    }
    false
}

fn depth(rel: &Path) -> usize {
    rel.components().count()
}

fn modified_millis(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64)
}

fn is_partial_name(name: &OsStr) -> bool {
    name.to_string_lossy()
        .to_lowercase()
        .ends_with(PARTIAL_SUFFIX)
}

fn append_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path
        .file_name()
        .map_or_else(OsString::new, OsStr::to_os_string);
    name.push(suffix);
    path.with_file_name(name)
}

/// Saved state of a sync run: the plan and which steps already finished. Written next to the
/// synced folders (or wherever the caller keeps it) as JSON, atomically, after every step.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncJournal {
    /// The plan being run.
    pub plan: SyncPlan,
    /// One flag per plan step: `true` when the step is finished.
    pub done: Vec<bool>,
}

impl SyncJournal {
    /// A fresh journal with every step pending.
    pub fn new(plan: SyncPlan) -> Self {
        let done = vec![false; plan.steps.len()];
        Self { plan, done }
    }

    /// Reads a journal from disk.
    pub fn load(path: &Path) -> Result<Self, SyncJournalError> {
        let text = fs::read_to_string(path)?;
        let journal: Self = serde_json::from_str(&text)?;
        if journal.done.len() != journal.plan.steps.len() {
            return Err(SyncJournalError::Invalid(format!(
                "{} steps but {} done flags",
                journal.plan.steps.len(),
                journal.done.len()
            )));
        }
        Ok(journal)
    }

    /// Writes the journal atomically (`<name>.tmp` then rename).
    pub fn save(&self, path: &Path) -> Result<(), SyncJournalError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let tmp = append_suffix(path, ".tmp");
        fs::write(&tmp, serde_json::to_vec(self)?)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Whether every step is finished.
    pub fn is_complete(&self) -> bool {
        self.done.iter().all(|&d| d)
    }

    /// Steps still pending.
    pub fn remaining(&self) -> usize {
        self.done.iter().filter(|&&d| !d).count()
    }
}

/// Why a journal could not be read or written.
#[derive(Debug, Error)]
pub enum SyncJournalError {
    /// Reading or writing the file failed.
    #[error("sync journal: {0}")]
    Io(#[from] io::Error),
    /// The file is not valid journal JSON.
    #[error("sync journal: {0}")]
    Json(#[from] serde_json::Error),
    /// The journal does not match its plan.
    #[error("sync journal: {0}")]
    Invalid(String),
}

/// Live counters of a sync run.
#[derive(Debug)]
pub struct SyncProgress {
    steps_total: u64,
    bytes_total: u64,
    steps_done: AtomicU64,
    bytes_done: AtomicU64,
    current: Mutex<Option<PathBuf>>,
    cancelled: AtomicBool,
}

impl SyncProgress {
    /// Progress for a fresh run of `plan`.
    pub fn new(plan: &SyncPlan) -> Self {
        Self::for_journal(&SyncJournal::new(plan.clone()))
    }

    /// Progress seeded with the steps `journal` already finished, so a resumed run starts where
    /// the last one stopped.
    pub fn for_journal(journal: &SyncJournal) -> Self {
        let steps_total = journal.plan.steps.len() as u64;
        let mut bytes_total = 0u64;
        let mut steps_done = 0u64;
        let mut bytes_done = 0u64;
        for (i, step) in journal.plan.steps.iter().enumerate() {
            let finished = journal.done.get(i).copied().unwrap_or(false);
            if let SyncStep::Copy { size, .. } = step {
                bytes_total += size;
                if finished {
                    bytes_done += size;
                }
            }
            if finished {
                steps_done += 1;
            }
        }
        Self {
            steps_total,
            bytes_total,
            steps_done: AtomicU64::new(steps_done),
            bytes_done: AtomicU64::new(bytes_done),
            current: Mutex::new(None),
            cancelled: AtomicBool::new(false),
        }
    }

    /// Steps in the plan.
    pub fn steps_total(&self) -> u64 {
        self.steps_total
    }

    /// Steps finished (or failed) so far.
    pub fn steps_done(&self) -> u64 {
        self.steps_done.load(Ordering::Relaxed)
    }

    /// Bytes the planned copies total.
    pub fn bytes_total(&self) -> u64 {
        self.bytes_total
    }

    /// Bytes copied so far (including bytes found in a `.qwpart` file).
    pub fn bytes_done(&self) -> u64 {
        self.bytes_done.load(Ordering::Relaxed)
    }

    /// Whole percent 0..=100 (by bytes when there are copies, otherwise by steps).
    pub fn percent(&self) -> u8 {
        if self.bytes_total > 0 {
            let done = self.bytes_done().min(self.bytes_total);
            return (done.saturating_mul(100) / self.bytes_total).min(100) as u8;
        }
        if self.steps_total > 0 {
            let done = self.steps_done().min(self.steps_total);
            return (done.saturating_mul(100) / self.steps_total).min(100) as u8;
        }
        100
    }

    /// Whether cancel was requested.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    /// Path of the step being processed right now.
    pub fn current(&self) -> Option<PathBuf> {
        self.current.lock().clone()
    }

    fn set_current(&self, path: Option<PathBuf>) {
        *self.current.lock() = path;
    }
}

/// Why a single step did not run to completion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepFailure {
    /// Index of the step in the plan.
    pub index: usize,
    /// The step that failed.
    pub step: SyncStep,
    /// What went wrong.
    pub error: String,
}

/// What a run did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunReport {
    /// Files copied in this run.
    pub copied_files: u64,
    /// Bytes written in this run (resumed bytes of an earlier run are not counted).
    pub copied_bytes: u64,
    /// Files and folder trees removed in this run.
    pub removed_paths: u64,
    /// Folders created in this run.
    pub made_dirs: u64,
    /// Steps already finished before this run.
    pub skipped_done: u64,
    /// Whether the run stopped because cancel was requested.
    pub cancelled: bool,
    /// Steps that failed; the run continued with the rest.
    pub failures: Vec<StepFailure>,
    /// First error saving the journal, when there was one.
    pub journal_error: Option<String>,
}

impl RunReport {
    /// No failures, not cancelled and the journal was saved.
    pub fn is_clean(&self) -> bool {
        self.failures.is_empty() && !self.cancelled && self.journal_error.is_none()
    }
}

enum StepResult {
    Done { bytes: u64, changed: bool },
    Cancelled,
}

enum CopyResult {
    Done(u64),
    Cancelled,
}

/// Runs the unfinished steps of `journal` in order, saving the journal after each finished
/// step when `journal_path` is given. Failures are recorded and the run continues with the next
/// step; cancel stops at the next check and leaves the unfinished copy's `.qwpart` file for the
/// next run. `progress` should come from [`SyncProgress::for_journal`] (or [`SyncProgress::new`]).
pub fn execute_journal(
    journal: &mut SyncJournal,
    journal_path: Option<&Path>,
    progress: &SyncProgress,
    cancel: &AtomicBool,
) -> RunReport {
    let mut report = RunReport::default();
    let total = journal.plan.steps.len();
    journal.done.resize(total, false);
    persist(journal, journal_path, &mut report);
    for i in 0..total {
        if cancel.load(Ordering::Relaxed) || progress.is_cancelled() {
            report.cancelled = true;
            break;
        }
        if journal.done[i] {
            report.skipped_done += 1;
            continue;
        }
        let step = journal.plan.steps[i].clone();
        progress.set_current(Some(step.rel().to_path_buf()));
        match run_step(&journal.plan, &step, progress, cancel) {
            Ok(StepResult::Done { bytes, changed }) => {
                journal.done[i] = true;
                match &step {
                    SyncStep::Copy { .. } => {
                        report.copied_files += 1;
                        report.copied_bytes += bytes;
                    }
                    SyncStep::MakeDir { .. } => {
                        if changed {
                            report.made_dirs += 1;
                        }
                    }
                    SyncStep::Remove { .. } => {
                        if changed {
                            report.removed_paths += 1;
                        }
                    }
                }
                progress.steps_done.fetch_add(1, Ordering::Relaxed);
                persist(journal, journal_path, &mut report);
            }
            Ok(StepResult::Cancelled) => {
                report.cancelled = true;
                break;
            }
            Err(e) => {
                report.failures.push(StepFailure {
                    index: i,
                    step,
                    error: e.to_string(),
                });
                progress.steps_done.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    progress.set_current(None);
    persist(journal, journal_path, &mut report);
    report
}

/// Runs a plan once without a journal (no resume between runs).
pub fn execute(plan: &SyncPlan, progress: &SyncProgress, cancel: &AtomicBool) -> RunReport {
    let mut journal = SyncJournal::new(plan.clone());
    execute_journal(&mut journal, None, progress, cancel)
}

fn persist(journal: &SyncJournal, path: Option<&Path>, report: &mut RunReport) {
    let Some(path) = path else {
        return;
    };
    if let Err(e) = journal.save(path) {
        report.journal_error = Some(e.to_string());
    }
}

fn run_step(
    plan: &SyncPlan,
    step: &SyncStep,
    progress: &SyncProgress,
    cancel: &AtomicBool,
) -> io::Result<StepResult> {
    if cancel.load(Ordering::Relaxed) || progress.is_cancelled() {
        return Ok(StepResult::Cancelled);
    }
    match step {
        SyncStep::MakeDir { rel, side } => make_dir(&plan.root(*side).join(rel)),
        SyncStep::Remove { rel, side } => remove_path(&plan.root(*side).join(rel)),
        SyncStep::Copy {
            source_rel,
            dest_rel,
            from,
            size,
            modified_ms,
        } => {
            let source = plan.root(*from).join(source_rel);
            let dest = plan.root(from.other()).join(dest_rel);
            match copy_one(&source, &dest, *size, *modified_ms, progress, cancel)? {
                CopyResult::Done(bytes) => Ok(StepResult::Done {
                    bytes,
                    changed: true,
                }),
                CopyResult::Cancelled => Ok(StepResult::Cancelled),
            }
        }
    }
}

fn make_dir(path: &Path) -> io::Result<StepResult> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("refusing to write through a link: {}", path.display()),
        )),
        Ok(meta) if meta.is_dir() => Ok(StepResult::Done {
            bytes: 0,
            changed: false,
        }),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("a file is in the way: {}", path.display()),
        )),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            fs::create_dir_all(path)?;
            Ok(StepResult::Done {
                bytes: 0,
                changed: true,
            })
        }
        Err(e) => Err(e),
    }
}

fn remove_path(path: &Path) -> io::Result<StepResult> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(StepResult::Done {
            bytes: 0,
            changed: false,
        }),
        Err(e) => Err(e),
        Ok(meta) if meta.file_type().is_symlink() => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("refusing to remove a link: {}", path.display()),
        )),
        Ok(meta) if meta.is_dir() => {
            fs::remove_dir_all(path)?;
            Ok(StepResult::Done {
                bytes: 0,
                changed: true,
            })
        }
        Ok(meta) => {
            clear_readonly(path, &meta)?;
            fs::remove_file(path)?;
            Ok(StepResult::Done {
                bytes: 0,
                changed: true,
            })
        }
    }
}

/// Windows refuses to replace or delete read-only files; clear the bit first. Elsewhere a
/// read-only file can be deleted when its folder is writable, so there is nothing to do.
#[cfg(windows)]
fn clear_readonly(path: &Path, meta: &fs::Metadata) -> io::Result<()> {
    if !meta.is_file() || !meta.permissions().readonly() {
        return Ok(());
    }
    let mut perms = meta.permissions();
    #[expect(
        clippy::permissions_set_readonly_false,
        reason = "a read-only destination file would otherwise block the copy or delete"
    )]
    perms.set_readonly(false);
    fs::set_permissions(path, perms)
}

#[cfg(not(windows))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "keeps the signature of the Windows version, which can fail"
)]
fn clear_readonly(_path: &Path, _meta: &fs::Metadata) -> io::Result<()> {
    Ok(())
}

fn clear_dest_readonly(dest: &Path) -> io::Result<()> {
    match fs::symlink_metadata(dest) {
        Ok(meta) => clear_readonly(dest, &meta),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn verify_source(path: &Path, size: u64, modified_ms: u64) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("not a regular file: {}", path.display()),
        ));
    }
    if meta.len() != size {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "source size changed since the plan was made: {}",
                path.display()
            ),
        ));
    }
    if modified_ms != 0 && modified_millis(&meta) != modified_ms {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("source changed since the plan was made: {}", path.display()),
        ));
    }
    Ok(())
}

/// Copies `source` to `dest` through `<dest>.qwpart`, continuing from bytes already in that
/// partial file. Returns how many bytes this call wrote.
fn copy_one(
    source: &Path,
    dest: &Path,
    size: u64,
    modified_ms: u64,
    progress: &SyncProgress,
    cancel: &AtomicBool,
) -> io::Result<CopyResult> {
    if cancel.load(Ordering::Relaxed) || progress.is_cancelled() {
        return Ok(CopyResult::Cancelled);
    }
    verify_source(source, size, modified_ms)?;
    match fs::symlink_metadata(dest) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("refusing to overwrite a link: {}", dest.display()),
            ));
        }
        Ok(meta) if meta.is_dir() => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("a folder is in the way: {}", dest.display()),
            ));
        }
        _ => {}
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let partial = append_suffix(dest, PARTIAL_SUFFIX);
    let mut offset = match fs::symlink_metadata(&partial) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("refusing to write through a link: {}", partial.display()),
            ));
        }
        Ok(meta) if meta.is_dir() => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("a folder is in the way: {}", partial.display()),
            ));
        }
        Ok(meta) => meta.len(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => 0,
        Err(e) => return Err(e),
    };
    if offset > size {
        offset = 0;
    }
    let mut src = File::open(source)?;
    let mut out = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&partial)?;
    out.set_len(offset)?;
    let mut done = offset;
    if offset > 0 {
        progress.bytes_done.fetch_add(offset, Ordering::Relaxed);
    }
    if offset < size {
        src.seek(SeekFrom::Start(offset))?;
        out.seek(SeekFrom::Start(offset))?;
        let mut buf = vec![0u8; CHUNK];
        while done < size {
            if cancel.load(Ordering::Relaxed) || progress.is_cancelled() {
                out.flush()?;
                return Ok(CopyResult::Cancelled);
            }
            let left = size - done;
            let want = usize::try_from(left).map_or(CHUNK, |n| n.min(CHUNK));
            let n = src.read(&mut buf[..want])?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    format!("source ended early: {}", source.display()),
                ));
            }
            out.write_all(&buf[..n])?;
            done += n as u64;
            progress.bytes_done.fetch_add(n as u64, Ordering::Relaxed);
        }
    }
    out.flush()?;
    if modified_ms != 0 {
        out.set_modified(UNIX_EPOCH + Duration::from_millis(modified_ms))?;
    }
    drop(out);
    clear_dest_readonly(dest)?;
    fs::rename(&partial, dest)?;
    Ok(CopyResult::Done(done - offset))
}

/// A background sync job.
pub struct SyncJob {
    cancel: Arc<AtomicBool>,
    progress: Arc<SyncProgress>,
    result: Arc<Mutex<Option<RunReport>>>,
    done: Arc<AtomicBool>,
}

impl SyncJob {
    /// Starts running `plan` on a background thread. When `journal_path` names an existing
    /// journal whose plan equals `plan`, that journal is resumed; otherwise a fresh journal is
    /// started and written there.
    pub fn start(plan: SyncPlan, journal_path: Option<PathBuf>) -> Self {
        let journal = match &journal_path {
            Some(path) => match SyncJournal::load(path) {
                Ok(saved) if saved.plan == plan => saved,
                _ => SyncJournal::new(plan),
            },
            None => SyncJournal::new(plan),
        };
        let progress = Arc::new(SyncProgress::for_journal(&journal));
        let cancel = Arc::new(AtomicBool::new(false));
        let result: Arc<Mutex<Option<RunReport>>> = Arc::default();
        let done = Arc::new(AtomicBool::new(false));
        let job = Self {
            cancel: Arc::clone(&cancel),
            progress: Arc::clone(&progress),
            result: Arc::clone(&result),
            done: Arc::clone(&done),
        };
        let _ = thread::Builder::new()
            .name("arke-sync".into())
            .spawn(move || {
                let mut journal = journal;
                let report =
                    execute_journal(&mut journal, journal_path.as_deref(), &progress, &cancel);
                *result.lock() = Some(report);
                done.store(true, Ordering::Release);
            });
        job
    }

    /// Live counters of the job.
    pub fn progress(&self) -> &SyncProgress {
        &self.progress
    }

    /// Whether the job has finished (or been cancelled and unwound).
    pub fn is_done(&self) -> bool {
        self.done.load(Ordering::Acquire)
    }

    /// The report once the job has finished (taken: later calls return `None`).
    pub fn take(&self) -> Option<RunReport> {
        if !self.is_done() {
            return None;
        }
        self.result.lock().take()
    }

    /// Stops the job at the next chunk or step boundary; unfinished copies keep their
    /// `.qwpart` file so a later run can resume.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.progress.cancelled.store(true, Ordering::Relaxed);
    }
}

impl Drop for SyncJob {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn setup() -> (TempDir, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let left = tmp.path().join("left");
        let right = tmp.path().join("right");
        fs::create_dir_all(&left).expect("left");
        fs::create_dir_all(&right).expect("right");
        (tmp, left, right)
    }

    fn write(path: &Path, data: &[u8]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("parent");
        }
        fs::write(path, data).expect("write");
    }

    fn set_mtime(path: &Path, secs: u64) {
        let file = OpenOptions::new()
            .write(true)
            .open(path)
            .expect("open for mtime");
        file.set_modified(UNIX_EPOCH + Duration::from_secs(secs))
            .expect("set mtime");
    }

    fn run(plan: &SyncPlan) -> RunReport {
        execute(plan, &SyncProgress::new(plan), &AtomicBool::new(false))
    }

    fn copy_steps(plan: &SyncPlan) -> Vec<(PathBuf, PathBuf, Side)> {
        plan.steps
            .iter()
            .filter_map(|s| match s {
                SyncStep::Copy {
                    source_rel,
                    dest_rel,
                    from,
                    ..
                } => Some((source_rel.clone(), dest_rel.clone(), *from)),
                _ => None,
            })
            .collect()
    }

    fn remove_steps(plan: &SyncPlan) -> Vec<(PathBuf, Side)> {
        plan.steps
            .iter()
            .filter_map(|s| match s {
                SyncStep::Remove { rel, side } => Some((rel.clone(), *side)),
                _ => None,
            })
            .collect()
    }

    fn make_steps(plan: &SyncPlan) -> Vec<(PathBuf, Side)> {
        plan.steps
            .iter()
            .filter_map(|s| match s {
                SyncStep::MakeDir { rel, side } => Some((rel.clone(), *side)),
                _ => None,
            })
            .collect()
    }

    fn state_of<'a>(plan: &'a SyncPlan, rel: &str) -> &'a PairState {
        &plan
            .entries
            .iter()
            .find(|e| e.rel == Path::new(rel))
            .expect("entry")
            .state
    }

    #[test]
    fn equal_folders_need_no_steps() {
        let (_tmp, left, right) = setup();
        write(&left.join("a.txt"), b"same");
        write(&right.join("a.txt"), b"same");
        set_mtime(&left.join("a.txt"), 1_000);
        set_mtime(&right.join("a.txt"), 1_000);

        let plan = build_plan(
            &left,
            &right,
            &SyncOptions::new(SyncMode::UpdateLeftToRight),
        )
        .expect("plan");
        assert!(plan.is_noop());
        assert_eq!(plan.entries.len(), 1);
        assert_eq!(plan.entries[0].state, PairState::Equal);
        assert_eq!(plan.stats.entries, 1);
        assert_eq!(plan.stats.equal, 1);
        assert_eq!(plan.stats.copy_files, 0);
    }

    #[test]
    fn update_left_to_right_copies_new_and_overwrites_changed() {
        let (_tmp, left, right) = setup();
        write(&left.join("new.txt"), b"hello");
        write(&left.join("changed.txt"), b"L");
        write(&left.join("same.txt"), b"s");
        write(&right.join("changed.txt"), b"R---");
        write(&right.join("same.txt"), b"s");
        write(&right.join("extra.txt"), b"keep");
        set_mtime(&left.join("new.txt"), 1_000);
        set_mtime(&left.join("changed.txt"), 2_000);
        set_mtime(&left.join("same.txt"), 1_000);
        set_mtime(&right.join("changed.txt"), 1_000);
        set_mtime(&right.join("same.txt"), 1_000);
        set_mtime(&right.join("extra.txt"), 1_000);

        let plan = build_plan(
            &left,
            &right,
            &SyncOptions::new(SyncMode::UpdateLeftToRight),
        )
        .expect("plan");
        assert_eq!(*state_of(&plan, "new.txt"), PairState::LeftOnly);
        assert_eq!(*state_of(&plan, "changed.txt"), PairState::LeftNewer);
        assert_eq!(*state_of(&plan, "same.txt"), PairState::Equal);
        assert_eq!(*state_of(&plan, "extra.txt"), PairState::RightOnly);
        assert_eq!(
            copy_steps(&plan),
            vec![
                (
                    PathBuf::from("changed.txt"),
                    PathBuf::from("changed.txt"),
                    Side::Left
                ),
                (
                    PathBuf::from("new.txt"),
                    PathBuf::from("new.txt"),
                    Side::Left
                ),
            ]
        );
        assert_eq!(plan.stats.copy_files, 2);
        assert_eq!(plan.stats.copy_bytes, 6);

        let progress = SyncProgress::new(&plan);
        let report = execute(&plan, &progress, &AtomicBool::new(false));
        assert!(report.is_clean());
        assert_eq!(report.copied_files, 2);
        assert_eq!(report.copied_bytes, 6);
        assert_eq!(fs::read(right.join("new.txt")).expect("new"), b"hello");
        assert_eq!(fs::read(right.join("changed.txt")).expect("changed"), b"L");
        assert_eq!(fs::read(right.join("extra.txt")).expect("extra"), b"keep");
        assert_eq!(progress.steps_done(), 2);
        assert_eq!(progress.steps_total(), 2);
        assert_eq!(progress.bytes_done(), 6);
        assert_eq!(progress.bytes_total(), 6);
        assert_eq!(progress.percent(), 100);
        assert!(progress.current().is_none());

        let new_meta = fs::metadata(right.join("new.txt")).expect("new meta");
        assert_eq!(modified_millis(&new_meta), 1_000_000);
        let changed_meta = fs::metadata(right.join("changed.txt")).expect("changed meta");
        assert_eq!(modified_millis(&changed_meta), 2_000_000);

        let again = build_plan(
            &left,
            &right,
            &SyncOptions::new(SyncMode::UpdateLeftToRight),
        )
        .expect("replan");
        assert!(again.is_noop());
        assert_eq!(*state_of(&again, "extra.txt"), PairState::RightOnly);
        assert_eq!(again.stats.equal, 3);
    }

    #[test]
    fn mirror_removes_extra_files_and_folder_trees() {
        let (_tmp, left, right) = setup();
        write(&left.join("keep/a.txt"), b"A");
        write(&left.join("keep/b.txt"), b"B");
        fs::create_dir_all(left.join("empty")).expect("empty dir");
        set_mtime(&left.join("keep/a.txt"), 2_000);
        set_mtime(&left.join("keep/b.txt"), 2_000);

        write(&right.join("keep/a.txt"), b"A");
        write(&right.join("keep/old.txt"), b"OLD");
        write(&right.join("keep/sub/deep.bin"), b"DEEPDATA");
        write(&right.join("gone/x.txt"), b"X");
        write(&right.join("junk.txt"), b"JUNK");
        set_mtime(&right.join("keep/a.txt"), 2_000);
        set_mtime(&right.join("keep/old.txt"), 2_000);
        set_mtime(&right.join("keep/sub/deep.bin"), 2_000);
        set_mtime(&right.join("gone/x.txt"), 2_000);
        set_mtime(&right.join("junk.txt"), 2_000);

        let plan = build_plan(
            &left,
            &right,
            &SyncOptions::new(SyncMode::MirrorLeftToRight),
        )
        .expect("plan");
        assert_eq!(
            copy_steps(&plan),
            vec![(
                PathBuf::from("keep/b.txt"),
                PathBuf::from("keep/b.txt"),
                Side::Left
            )]
        );
        assert_eq!(
            make_steps(&plan),
            vec![(PathBuf::from("empty"), Side::Right)]
        );
        let mut removed = remove_steps(&plan);
        removed.sort();
        assert_eq!(
            removed,
            vec![
                (PathBuf::from("gone"), Side::Right),
                (PathBuf::from("junk.txt"), Side::Right),
                (PathBuf::from("keep/old.txt"), Side::Right),
                (PathBuf::from("keep/sub"), Side::Right),
            ]
        );
        // the pruned children of removed folders get no step of their own
        assert!(
            !removed
                .iter()
                .any(|(rel, _)| rel == Path::new("keep/sub/deep.bin"))
        );
        assert!(
            !removed
                .iter()
                .any(|(rel, _)| rel == Path::new("gone/x.txt"))
        );
        assert_eq!(plan.stats.entries, 10);
        assert_eq!(plan.stats.equal, 2);
        assert_eq!(plan.stats.copy_files, 1);
        assert_eq!(plan.stats.copy_bytes, 1);
        assert_eq!(plan.stats.make_dirs, 1);
        assert_eq!(plan.stats.remove_files, 2);
        assert_eq!(plan.stats.remove_dirs, 2);
        // old.txt (3) + junk.txt (4) + deep.bin (8) + x.txt (1)
        assert_eq!(plan.stats.remove_bytes, 16);

        let report = run(&plan);
        assert!(report.is_clean());
        assert_eq!(report.copied_files, 1);
        assert_eq!(report.copied_bytes, 1);
        assert_eq!(report.made_dirs, 1);
        assert_eq!(report.removed_paths, 4);
        assert!(right.join("keep/a.txt").is_file());
        assert_eq!(fs::read(right.join("keep/b.txt")).expect("b"), b"B");
        assert!(!right.join("keep/old.txt").exists());
        assert!(!right.join("keep/sub").exists());
        assert!(!right.join("gone").exists());
        assert!(!right.join("junk.txt").exists());
        assert!(right.join("empty").is_dir());

        let again = build_plan(
            &left,
            &right,
            &SyncOptions::new(SyncMode::MirrorLeftToRight),
        )
        .expect("replan");
        assert!(again.is_noop());
        assert_eq!(again.stats.conflicts, 0);
    }

    #[test]
    fn right_to_left_and_its_mirror() {
        let (_tmp, left, right) = setup();
        write(&left.join("a.txt"), b"A");
        write(&right.join("b.txt"), b"B");
        set_mtime(&left.join("a.txt"), 1_000);
        set_mtime(&right.join("b.txt"), 1_000);

        let plan = build_plan(
            &left,
            &right,
            &SyncOptions::new(SyncMode::UpdateRightToLeft),
        )
        .expect("plan");
        assert_eq!(
            copy_steps(&plan),
            vec![(PathBuf::from("b.txt"), PathBuf::from("b.txt"), Side::Right)]
        );
        let report = run(&plan);
        assert!(report.is_clean());
        assert_eq!(report.copied_files, 1);
        assert_eq!(fs::read(left.join("b.txt")).expect("b"), b"B");
        assert!(left.join("a.txt").exists());
        assert!(right.join("b.txt").exists());

        let mirror = build_plan(
            &left,
            &right,
            &SyncOptions::new(SyncMode::MirrorRightToLeft),
        )
        .expect("mirror");
        assert_eq!(
            remove_steps(&mirror),
            vec![(PathBuf::from("a.txt"), Side::Left)]
        );
        let report = run(&mirror);
        assert!(report.is_clean());
        assert_eq!(report.removed_paths, 1);
        assert!(!left.join("a.txt").exists());
        assert_eq!(fs::read(left.join("b.txt")).expect("b"), b"B");
    }

    #[test]
    fn type_mismatch_is_replaced_in_one_way_syncs() {
        let (_tmp, left, right) = setup();
        write(&left.join("x/in.txt"), b"IN");
        write(&left.join("y"), b"FILE");
        write(&right.join("x"), b"BLOCKER");
        write(&right.join("y/stale.txt"), b"STALE");

        let plan = build_plan(
            &left,
            &right,
            &SyncOptions::new(SyncMode::UpdateLeftToRight),
        )
        .expect("plan");
        assert_eq!(*state_of(&plan, "x"), PairState::TypeMismatch);
        assert_eq!(*state_of(&plan, "y"), PairState::TypeMismatch);
        let mut removed = remove_steps(&plan);
        removed.sort();
        assert_eq!(
            removed,
            vec![
                (PathBuf::from("x"), Side::Right),
                (PathBuf::from("y"), Side::Right),
            ]
        );
        assert_eq!(make_steps(&plan), vec![(PathBuf::from("x"), Side::Right)]);
        assert_eq!(
            copy_steps(&plan),
            vec![
                (
                    PathBuf::from("x/in.txt"),
                    PathBuf::from("x/in.txt"),
                    Side::Left
                ),
                (PathBuf::from("y"), PathBuf::from("y"), Side::Left),
            ]
        );
        assert_eq!(plan.stats.remove_files, 1);
        assert_eq!(plan.stats.remove_dirs, 1);
        assert_eq!(plan.stats.remove_bytes, 12);
        assert_eq!(plan.stats.copy_files, 2);
        assert_eq!(plan.stats.copy_bytes, 6);

        let report = run(&plan);
        assert!(report.is_clean());
        assert_eq!(report.failures.len(), 0);
        assert!(right.join("x").is_dir());
        assert_eq!(fs::read(right.join("x/in.txt")).expect("in"), b"IN");
        assert!(right.join("y").is_file());
        assert_eq!(fs::read(right.join("y")).expect("y"), b"FILE");
        assert!(!right.join("y/stale.txt").exists());

        let again = build_plan(
            &left,
            &right,
            &SyncOptions::new(SyncMode::UpdateLeftToRight),
        )
        .expect("replan");
        assert!(again.is_noop());
    }

    #[test]
    fn two_way_copies_the_newer_side_and_reports_conflicts() {
        let (_tmp, left, right) = setup();
        write(&left.join("left_only.txt"), b"L");
        write(&left.join("newer_left.txt"), b"NEW-L");
        write(&left.join("newer_right.txt"), b"OLD-L");
        write(&left.join("same_time.txt"), b"abc");
        write(&left.join("kind/child.txt"), b"CHILD");
        write(&right.join("right_only.txt"), b"R");
        write(&right.join("newer_left.txt"), b"OLD-R");
        write(&right.join("newer_right.txt"), b"NEW-R");
        write(&right.join("same_time.txt"), b"abcd");
        write(&right.join("kind"), b"I AM A FILE");
        set_mtime(&left.join("left_only.txt"), 5_000);
        set_mtime(&left.join("newer_left.txt"), 3_000);
        set_mtime(&left.join("newer_right.txt"), 1_000);
        set_mtime(&left.join("same_time.txt"), 1_000);
        set_mtime(&left.join("kind/child.txt"), 5_000);
        set_mtime(&right.join("right_only.txt"), 5_000);
        set_mtime(&right.join("newer_left.txt"), 2_000);
        set_mtime(&right.join("newer_right.txt"), 3_000);
        set_mtime(&right.join("same_time.txt"), 1_000);
        set_mtime(&right.join("kind"), 1_000);

        let plan = build_plan(&left, &right, &SyncOptions::new(SyncMode::TwoWay)).expect("plan");
        assert_eq!(*state_of(&plan, "left_only.txt"), PairState::LeftOnly);
        assert_eq!(*state_of(&plan, "right_only.txt"), PairState::RightOnly);
        assert_eq!(*state_of(&plan, "newer_left.txt"), PairState::LeftNewer);
        assert_eq!(*state_of(&plan, "newer_right.txt"), PairState::RightNewer);
        assert_eq!(*state_of(&plan, "same_time.txt"), PairState::Differ);
        assert_eq!(*state_of(&plan, "kind"), PairState::TypeMismatch);
        assert_eq!(*state_of(&plan, "kind/child.txt"), PairState::LeftOnly);
        assert_eq!(
            copy_steps(&plan),
            vec![
                (
                    PathBuf::from("left_only.txt"),
                    PathBuf::from("left_only.txt"),
                    Side::Left
                ),
                (
                    PathBuf::from("newer_left.txt"),
                    PathBuf::from("newer_left.txt"),
                    Side::Left
                ),
                (
                    PathBuf::from("newer_right.txt"),
                    PathBuf::from("newer_right.txt"),
                    Side::Right
                ),
                (
                    PathBuf::from("right_only.txt"),
                    PathBuf::from("right_only.txt"),
                    Side::Right
                ),
            ]
        );
        assert_eq!(plan.stats.conflicts, 2);
        assert_eq!(plan.stats.blocked, 1);
        assert_eq!(plan.stats.copy_files, 4);
        assert!(
            !plan
                .steps
                .iter()
                .any(|s| s.rel() == Path::new("kind/child.txt"))
        );

        let report = run(&plan);
        assert!(report.is_clean());
        assert_eq!(report.copied_files, 4);
        assert_eq!(fs::read(right.join("left_only.txt")).expect("l"), b"L");
        assert_eq!(fs::read(left.join("right_only.txt")).expect("r"), b"R");
        assert_eq!(
            fs::read(right.join("newer_left.txt")).expect("nl"),
            b"NEW-L"
        );
        assert_eq!(
            fs::read(left.join("newer_right.txt")).expect("nr"),
            b"NEW-R"
        );
        // conflicts are left untouched on both sides
        assert_eq!(fs::read(right.join("same_time.txt")).expect("st"), b"abcd");
        assert_eq!(fs::read(left.join("same_time.txt")).expect("st"), b"abc");
        assert!(right.join("kind").is_file());
        assert!(!right.join("kind/child.txt").exists());
        assert_eq!(
            fs::read(left.join("kind/child.txt")).expect("child"),
            b"CHILD"
        );
    }

    #[test]
    fn content_check_catches_same_size_same_time_edits() {
        let (_tmp, left, right) = setup();
        write(&left.join("a.bin"), &[1, 2, 3, 4]);
        write(&right.join("a.bin"), &[1, 2, 3, 5]);
        set_mtime(&left.join("a.bin"), 1_000);
        set_mtime(&right.join("a.bin"), 1_000);
        write(&left.join("b.bin"), b"same");
        write(&right.join("b.bin"), b"same");
        set_mtime(&left.join("b.bin"), 1_000);
        set_mtime(&right.join("b.bin"), 5_000);

        let plain = build_plan(
            &left,
            &right,
            &SyncOptions::new(SyncMode::UpdateLeftToRight),
        )
        .expect("plain");
        assert_eq!(*state_of(&plain, "a.bin"), PairState::Equal);
        assert_eq!(*state_of(&plain, "b.bin"), PairState::RightNewer);

        let content = SyncOptions {
            mode: SyncMode::UpdateLeftToRight,
            check_content: true,
        };
        let thorough = build_plan(&left, &right, &content).expect("thorough");
        assert_eq!(*state_of(&thorough, "a.bin"), PairState::Differ);
        assert_eq!(*state_of(&thorough, "b.bin"), PairState::Equal);
        assert_eq!(
            copy_steps(&thorough),
            vec![(PathBuf::from("a.bin"), PathBuf::from("a.bin"), Side::Left)]
        );
        let report = run(&thorough);
        assert!(report.is_clean());
        assert_eq!(fs::read(right.join("a.bin")).expect("a"), vec![1, 2, 3, 4]);

        // put the same-size edit back; a two-way sync must call it a conflict, not pick a side
        write(&right.join("a.bin"), &[1, 2, 3, 5]);
        set_mtime(&left.join("a.bin"), 1_000);
        set_mtime(&right.join("a.bin"), 1_000);
        let two_way = SyncOptions {
            mode: SyncMode::TwoWay,
            check_content: true,
        };
        let conflict_plan = build_plan(&left, &right, &two_way).expect("two way");
        assert_eq!(*state_of(&conflict_plan, "a.bin"), PairState::Differ);
        assert_eq!(conflict_plan.stats.conflicts, 1);
        assert!(conflict_plan.is_noop());
    }

    #[test]
    fn time_tolerance_matches_fat_timestamps() {
        let (_tmp, left, right) = setup();
        write(&left.join("f.bin"), b"abc");
        write(&right.join("f.bin"), b"abc");
        let mode = SyncOptions::new(SyncMode::UpdateLeftToRight);

        set_mtime(&left.join("f.bin"), 1_000);
        set_mtime(&right.join("f.bin"), 1_001);
        assert!(build_plan(&left, &right, &mode).expect("plan").is_noop());

        set_mtime(&right.join("f.bin"), 1_002);
        assert!(build_plan(&left, &right, &mode).expect("plan").is_noop());

        set_mtime(&right.join("f.bin"), 1_003);
        let plan = build_plan(&left, &right, &mode).expect("plan");
        assert_eq!(plan.entries[0].state, PairState::RightNewer);
        assert_eq!(plan.steps.len(), 1);
    }

    #[test]
    fn empty_folders_are_replicated_and_mirror_removes_extra_ones() {
        let (_tmp, left, right) = setup();
        fs::create_dir_all(left.join("d1")).expect("d1");
        fs::create_dir_all(left.join("d2/d3")).expect("d2/d3");
        fs::create_dir_all(right.join("r1")).expect("r1");

        let update = build_plan(
            &left,
            &right,
            &SyncOptions::new(SyncMode::UpdateLeftToRight),
        )
        .expect("plan");
        assert_eq!(
            make_steps(&update),
            vec![
                (PathBuf::from("d1"), Side::Right),
                (PathBuf::from("d2"), Side::Right),
                (PathBuf::from("d2/d3"), Side::Right),
            ]
        );
        let report = run(&update);
        assert!(report.is_clean());
        assert_eq!(report.made_dirs, 3);
        assert!(right.join("d1").is_dir());
        assert!(right.join("d2/d3").is_dir());
        assert!(right.join("r1").is_dir());

        assert!(
            build_plan(
                &left,
                &right,
                &SyncOptions::new(SyncMode::UpdateLeftToRight)
            )
            .expect("replan")
            .is_noop()
        );
        let mirror = build_plan(
            &left,
            &right,
            &SyncOptions::new(SyncMode::MirrorLeftToRight),
        )
        .expect("mirror");
        assert_eq!(
            mirror.steps,
            vec![SyncStep::Remove {
                rel: PathBuf::from("r1"),
                side: Side::Right
            }]
        );
    }

    #[test]
    fn case_differences_match_and_overwrite_the_existing_name() {
        let (_tmp, left, right) = setup();
        write(&left.join("Readme.txt"), b"hello");
        write(&right.join("readme.txt"), b"hello");
        set_mtime(&left.join("Readme.txt"), 1_000);
        set_mtime(&right.join("readme.txt"), 1_000);

        let mode = SyncOptions::new(SyncMode::UpdateLeftToRight);
        let plan = build_plan(&left, &right, &mode).expect("plan");
        assert!(plan.is_noop());
        assert_eq!(plan.entries[0].state, PairState::Equal);
        assert_eq!(plan.entries[0].rel, PathBuf::from("Readme.txt"));

        write(&right.join("readme.txt"), b"HELLO!");
        set_mtime(&left.join("Readme.txt"), 1_000);
        set_mtime(&right.join("readme.txt"), 1_000);
        let plan = build_plan(&left, &right, &mode).expect("plan");
        assert_eq!(plan.entries[0].state, PairState::Differ);
        assert_eq!(
            copy_steps(&plan),
            vec![(
                PathBuf::from("Readme.txt"),
                PathBuf::from("readme.txt"),
                Side::Left
            )]
        );
        let report = run(&plan);
        assert!(report.is_clean());
        assert_eq!(fs::read(right.join("readme.txt")).expect("dest"), b"hello");
        assert!(!right.join("Readme.txt").exists());
    }

    #[test]
    fn resumes_a_partial_copy_from_qwpart() {
        let (_tmp, left, right) = setup();
        let data: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        write(&left.join("big.bin"), &data);
        set_mtime(&left.join("big.bin"), 7_000);

        let plan = build_plan(
            &left,
            &right,
            &SyncOptions::new(SyncMode::UpdateLeftToRight),
        )
        .expect("plan");
        assert_eq!(plan.steps.len(), 1);
        assert_eq!(plan.stats.copy_bytes, 300_000);

        // a previous run stopped after 100 000 bytes
        let partial = right.join("big.bin.qwpart");
        write(&partial, &data[..100_000]);
        let mut journal = SyncJournal::new(plan);
        let progress = SyncProgress::for_journal(&journal);
        let report = execute_journal(&mut journal, None, &progress, &AtomicBool::new(false));

        assert!(report.is_clean());
        assert_eq!(report.copied_files, 1);
        assert_eq!(report.copied_bytes, 200_000);
        assert!(!partial.exists());
        assert_eq!(fs::read(right.join("big.bin")).expect("big"), data);
        let meta = fs::metadata(right.join("big.bin")).expect("meta");
        assert_eq!(modified_millis(&meta), 7_000_000);
        assert!(journal.is_complete());
        assert_eq!(progress.steps_done(), 1);
        assert_eq!(progress.steps_total(), 1);
        assert_eq!(progress.bytes_done(), 300_000);
        assert_eq!(progress.bytes_total(), 300_000);
        assert_eq!(progress.percent(), 100);
    }

    #[test]
    fn journal_skips_finished_steps_and_rejects_bad_lengths() {
        let (tmp, left, right) = setup();
        write(&left.join("a.txt"), b"A");
        write(&left.join("b.txt"), b"B");
        set_mtime(&left.join("a.txt"), 1_000);
        set_mtime(&left.join("b.txt"), 1_000);
        let plan = build_plan(
            &left,
            &right,
            &SyncOptions::new(SyncMode::UpdateLeftToRight),
        )
        .expect("plan");
        assert_eq!(plan.steps.len(), 2);

        let mut journal = SyncJournal::new(plan);
        journal.done[0] = true;
        // pretend step 0 already ran: its destination holds a distinctive "manual" copy
        write(&right.join("a.txt"), b"manual");
        let path = tmp.path().join("state/journal.json");
        journal.save(&path).expect("save");
        let mut loaded = SyncJournal::load(&path).expect("load");
        assert_eq!(loaded.remaining(), 1);

        let progress = SyncProgress::for_journal(&loaded);
        assert_eq!(progress.steps_done(), 1);
        assert_eq!(progress.bytes_done(), 1);
        let report = execute_journal(&mut loaded, Some(&path), &progress, &AtomicBool::new(false));
        assert!(report.is_clean());
        assert_eq!(report.skipped_done, 1);
        assert_eq!(report.copied_files, 1);
        assert_eq!(fs::read(right.join("a.txt")).expect("a"), b"manual");
        assert_eq!(fs::read(right.join("b.txt")).expect("b"), b"B");

        let final_journal = SyncJournal::load(&path).expect("reload");
        assert!(final_journal.is_complete());
        assert_eq!(final_journal.remaining(), 0);
        assert_eq!(progress.percent(), 100);

        let mut bad = final_journal;
        bad.done.pop();
        fs::write(&path, serde_json::to_vec(&bad).expect("json")).expect("write");
        match SyncJournal::load(&path) {
            Err(SyncJournalError::Invalid(_)) => {}
            other => panic!("expected Invalid, got {other:?}"),
        }
    }

    #[test]
    fn cancel_before_start_leaves_every_step_pending() {
        let (_tmp, left, right) = setup();
        write(&left.join("a.txt"), b"A");
        let plan = build_plan(
            &left,
            &right,
            &SyncOptions::new(SyncMode::UpdateLeftToRight),
        )
        .expect("plan");
        let mut journal = SyncJournal::new(plan);
        let progress = SyncProgress::for_journal(&journal);
        let report = execute_journal(&mut journal, None, &progress, &AtomicBool::new(true));
        assert!(report.cancelled);
        assert!(!report.is_clean());
        assert_eq!(report.copied_files, 0);
        assert!(!journal.is_complete());
        assert!(!right.join("a.txt").exists());
        assert!(!right.join("a.txt.qwpart").exists());
    }

    #[test]
    fn a_source_changed_after_the_plan_fails_its_copy() {
        let (_tmp, left, right) = setup();
        write(&left.join("a.txt"), b"one");
        write(&left.join("b.txt"), b"same");
        let plan = build_plan(
            &left,
            &right,
            &SyncOptions::new(SyncMode::UpdateLeftToRight),
        )
        .expect("plan");
        assert_eq!(plan.steps.len(), 2);

        write(&left.join("a.txt"), b"one-longer");
        set_mtime(&left.join("b.txt"), 1_700_000_000);
        let mut journal = SyncJournal::new(plan);
        let progress = SyncProgress::for_journal(&journal);
        let report = execute_journal(&mut journal, None, &progress, &AtomicBool::new(false));
        assert_eq!(report.failures.len(), 2);
        assert_eq!(report.copied_files, 0);
        assert!(report.failures.iter().all(|f| f.error.contains("changed")));
        assert_eq!(report.failures[0].index, 0);
        assert_eq!(report.failures[1].index, 1);
        assert!(!right.join("a.txt").exists());
        assert!(!right.join("b.txt").exists());
        assert!(!journal.is_complete());
        // the failed steps stay pending, so a fresh plan can retry them
        assert_eq!(journal.remaining(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_destination_is_never_written_through() {
        let (_tmp, left, right) = setup();
        write(&left.join("a.txt"), b"new");
        write(&right.join("target.txt"), b"old");
        std::os::unix::fs::symlink(right.join("target.txt"), right.join("a.txt")).expect("symlink");

        let plan = build_plan(
            &left,
            &right,
            &SyncOptions::new(SyncMode::UpdateLeftToRight),
        )
        .expect("plan");
        // the link is not part of the right listing, so a.txt looks left-only
        assert_eq!(*state_of(&plan, "a.txt"), PairState::LeftOnly);
        assert_eq!(copy_steps(&plan).len(), 1);

        let report = run(&plan);
        assert_eq!(report.failures.len(), 1);
        assert!(report.failures[0].error.contains("link"));
        assert_eq!(fs::read(right.join("target.txt")).expect("target"), b"old");
        assert!(
            fs::symlink_metadata(right.join("a.txt"))
                .expect("meta")
                .file_type()
                .is_symlink()
        );
    }

    #[test]
    fn background_job_runs_and_restarts_when_the_plan_changes() {
        let (tmp, left, right) = setup();
        write(&left.join("a.txt"), b"A");
        write(&left.join("b.txt"), b"B");
        set_mtime(&left.join("a.txt"), 1_000);
        set_mtime(&left.join("b.txt"), 1_000);
        let plan = build_plan(
            &left,
            &right,
            &SyncOptions::new(SyncMode::UpdateLeftToRight),
        )
        .expect("plan");
        let journal_path = tmp.path().join("sync-state.json");

        let job = SyncJob::start(plan, Some(journal_path.clone()));
        for _ in 0..500 {
            if job.is_done() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(job.is_done(), "job did not finish");
        let report = job.take().expect("report");
        assert!(report.is_clean());
        assert_eq!(report.copied_files, 2);
        assert!(job.take().is_none());
        assert_eq!(job.progress().percent(), 100);
        assert_eq!(fs::read(right.join("a.txt")).expect("a"), b"A");
        assert_eq!(fs::read(right.join("b.txt")).expect("b"), b"B");
        let saved = SyncJournal::load(&journal_path).expect("saved journal");
        assert!(saved.is_complete());

        // a new file makes a different plan: the old journal must not be reused
        write(&left.join("c.txt"), b"C");
        set_mtime(&left.join("c.txt"), 1_000);
        let plan2 = build_plan(
            &left,
            &right,
            &SyncOptions::new(SyncMode::UpdateLeftToRight),
        )
        .expect("plan2");
        assert_ne!(saved.plan, plan2);
        let job2 = SyncJob::start(plan2.clone(), Some(journal_path.clone()));
        for _ in 0..500 {
            if job2.is_done() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let report2 = job2.take().expect("report2");
        assert!(report2.is_clean());
        assert_eq!(report2.copied_files, 1);
        assert_eq!(fs::read(right.join("c.txt")).expect("c"), b"C");
        let saved2 = SyncJournal::load(&journal_path).expect("saved journal 2");
        assert_eq!(saved2.plan, plan2);
        assert!(saved2.is_complete());
    }
}
