//! State of the duplicates tab: the search result, which copies are ticked, the lines to draw
//! (a heading per group, then its files) and what removing the ticked files would free. Pure
//! data: the UI renders [`DupList::rows`] and calls [`DupList::toggle`] / [`DupList::set_group`];
//! removing runs through [`remove_ticked`], which re-checks every file first and delegates the
//! actual move (Recycle Bin) to the caller.

use std::path::{Path, PathBuf};

use crate::duplicates::{Outcome, default_ticks, ticked_waste, unchanged};

/// One line of the list: a group's heading or one of its files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DupRow {
    /// Heading of group `group`.
    Head {
        /// Index into [`DupList::outcome`]'s groups.
        group: usize,
    },
    /// One file of group `group`.
    File {
        /// Index into the groups.
        group: usize,
        /// Index into that group's files.
        file: usize,
    },
}

/// How much of a group is ticked, for a three-state checkbox on its heading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupTick {
    /// Nothing ticked.
    None,
    /// Some copies ticked, not all.
    Some,
    /// Every copy ticked.
    All,
}

/// A ticked file, as it will be handed to the recycle bin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TickedFile {
    /// Where the file is.
    pub path: PathBuf,
    /// Its size in bytes.
    pub size: u64,
    /// Last write time when the search read it (see [`unchanged`]).
    pub modified: u128,
}

/// Everything the duplicates tab shows, kept in step as boxes are ticked.
#[derive(Clone, Debug)]
pub struct DupList {
    outcome: Outcome,
    ticks: Vec<Vec<bool>>,
    rows: Vec<DupRow>,
}

impl DupList {
    /// Wraps a finished search; the newest copy of each group is kept, hard links stay unticked
    /// (see [`default_ticks`]).
    pub fn new(outcome: Outcome) -> Self {
        let ticks = default_ticks(&outcome);
        let mut rows = Vec::new();
        for (group, g) in outcome.groups.iter().enumerate() {
            rows.push(DupRow::Head { group });
            for file in 0..g.files.len() {
                rows.push(DupRow::File { group, file });
            }
        }
        Self {
            outcome,
            ticks,
            rows,
        }
    }

    /// The search result behind the list.
    pub fn outcome(&self) -> &Outcome {
        &self.outcome
    }

    /// Lines to draw, top to bottom.
    pub fn rows(&self) -> &[DupRow] {
        &self.rows
    }

    /// Number of duplicate groups.
    pub fn group_count(&self) -> usize {
        self.outcome.groups.len()
    }

    /// Whether the file is ticked. Out-of-range asks are `false`.
    pub fn is_checked(&self, group: usize, file: usize) -> bool {
        self.ticks
            .get(group)
            .and_then(|g| g.get(file))
            .copied()
            .unwrap_or(false)
    }

    /// Flips one file's box.
    pub fn toggle(&mut self, group: usize, file: usize) {
        if let Some(b) = self.ticks.get_mut(group).and_then(|g| g.get_mut(file)) {
            *b = !*b;
        }
    }

    /// Ticks or unticks every file of one group (the heading's checkbox).
    pub fn set_group(&mut self, group: usize, on: bool) {
        if let Some(g) = self.ticks.get_mut(group) {
            g.fill(on);
        }
    }

    /// The three-state state of a group's heading box.
    pub fn group_state(&self, group: usize) -> GroupTick {
        match self.ticks.get(group) {
            Some(g) if !g.is_empty() && g.iter().all(|&b| b) => GroupTick::All,
            Some(g) if g.iter().any(|&b| b) => GroupTick::Some,
            _ => GroupTick::None,
        }
    }

    /// What removing the ticked files would free (see [`ticked_waste`]).
    pub fn freed(&self) -> u64 {
        ticked_waste(&self.outcome, &self.ticks)
    }

    /// Which files are ticked, group by group (what [`ticked_waste`] and [`remove_ticked`] take).
    pub fn ticks(&self) -> &[Vec<bool>] {
        &self.ticks
    }

    /// The ticked files, groups in order, files in their list order.
    pub fn ticked(&self) -> Vec<TickedFile> {
        let mut out = Vec::new();
        for (group, g) in self.outcome.groups.iter().enumerate() {
            for (file, f) in g.files.iter().enumerate() {
                if self.is_checked(group, file) {
                    out.push(TickedFile {
                        path: f.path.clone(),
                        size: g.size,
                        modified: f.modified,
                    });
                }
            }
        }
        out
    }
}

/// What happened to one ticked file when it was removed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Removal {
    /// Taken away (moved to the Recycle Bin by the caller's remover).
    Removed,
    /// The file changed since the search read it; it was left alone.
    Changed,
    /// The file was already gone.
    Missing,
    /// The caller's remover said no (in use, access denied, ...).
    Failed,
}

/// One entry of [`remove_ticked`]'s report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemovalReport {
    /// The file the result is about.
    pub path: PathBuf,
    /// What happened to it.
    pub result: Removal,
}

/// Removes the ticked files of `outcome`. Each file is looked at once more right before:
/// something that changed since the search (or is already gone) is left alone and reported;
/// only unchanged files go to `remove`, which does the actual move (the Recycle Bin in the app)
/// and returns whether it worked. Returns one report per ticked file, in list order.
pub fn remove_ticked(
    outcome: &Outcome,
    ticks: &[Vec<bool>],
    mut remove: impl FnMut(&Path) -> bool,
) -> Vec<RemovalReport> {
    let mut out = Vec::new();
    for (group, g) in outcome.groups.iter().enumerate() {
        let Some(t) = ticks.get(group) else {
            continue;
        };
        for (file, f) in g.files.iter().enumerate() {
            if !t.get(file).copied().unwrap_or(false) {
                continue;
            }
            let result = if !f.path.exists() {
                Removal::Missing
            } else if !unchanged(&f.path, g.size, f.modified) {
                Removal::Changed
            } else if remove(&f.path) {
                Removal::Removed
            } else {
                Removal::Failed
            };
            out.push(RemovalReport {
                path: f.path.clone(),
                result,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::duplicates::{Dup, Group};
    use std::fs;
    use std::time::UNIX_EPOCH;

    fn stamp(path: &Path) -> u128 {
        fs::metadata(path)
            .expect("meta")
            .modified()
            .expect("mtime")
            .duration_since(UNIX_EPOCH)
            .expect("stamp")
            .as_nanos()
    }

    fn dup(path: &Path) -> Dup {
        Dup {
            path: path.to_path_buf(),
            modified: stamp(path),
            links: Vec::new(),
        }
    }

    /// Two groups on disk: {a, b} (size 4) and {c, d} (size 2); `b` is newer than `a`, `d` newer
    /// than `c`.
    fn setup() -> (tempfile::TempDir, Outcome) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path();
        for (name, body) in [
            ("a.bin", &b"AAAA"[..]),
            ("b.bin", &b"AAAA"[..]),
            ("c.bin", &b"CC"[..]),
            ("d.bin", &b"CC"[..]),
        ] {
            fs::write(root.join(name), body).expect("write");
        }
        // `b` and `d` are the newest copies whatever the file system's timestamp resolution
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        for name in ["b.bin", "d.bin"] {
            fs::File::options()
                .write(true)
                .open(root.join(name))
                .expect("open")
                .set_modified(later)
                .expect("set mtime");
        }
        let ga = Group {
            size: 4,
            files: vec![dup(&root.join("a.bin")), dup(&root.join("b.bin"))],
        };
        let gc = Group {
            size: 2,
            files: vec![dup(&root.join("c.bin")), dup(&root.join("d.bin"))],
        };
        (
            tmp,
            Outcome {
                groups: vec![ga, gc],
                skipped: 0,
                cancelled: false,
            },
        )
    }

    #[test]
    fn list_rows_default_ticks_and_toggling() {
        let (_tmp, out) = setup();
        let mut list = DupList::new(out);
        assert_eq!(list.group_count(), 2);
        assert_eq!(list.rows().len(), 6);
        assert_eq!(list.rows()[0], DupRow::Head { group: 0 });
        assert_eq!(list.rows()[1], DupRow::File { group: 0, file: 0 });
        // newest copy of each group kept: a.bin and c.bin ticked
        assert!(list.is_checked(0, 0));
        assert!(!list.is_checked(0, 1));
        assert!(list.is_checked(1, 0));
        assert_eq!(list.freed(), 6);
        assert_eq!(list.group_state(0), GroupTick::Some);
        assert_eq!(list.ticked().len(), 2);

        list.toggle(0, 1);
        assert_eq!(list.group_state(0), GroupTick::All);
        // one copy always stays, so ticking the last one frees nothing more
        assert_eq!(list.freed(), 6);

        list.set_group(0, false);
        assert_eq!(list.group_state(0), GroupTick::None);
        assert_eq!(list.freed(), 2);

        list.toggle(0, 99); // out of range: no effect
        assert!(!list.is_checked(0, 99));
    }

    #[test]
    fn remove_ticked_checks_each_file_first() {
        let (tmp, out) = setup();
        let root = tmp.path();
        let list = DupList::new(out);
        // c.bin changed after the search: leave it alone
        fs::write(root.join("c.bin"), b"CC!").expect("change");
        let outcome = list.outcome().clone();
        let removed = std::cell::RefCell::new(Vec::new());
        let report = remove_ticked(&outcome, list.ticks(), |p| {
            let ok = fs::remove_file(p).is_ok();
            if ok {
                removed.borrow_mut().push(p.to_path_buf());
            }
            ok
        });
        assert_eq!(report.len(), 2);
        assert_eq!(report[0].path, root.join("a.bin"));
        assert_eq!(report[0].result, Removal::Removed);
        assert_eq!(report[1].path, root.join("c.bin"));
        assert_eq!(report[1].result, Removal::Changed);
        assert!(!root.join("a.bin").exists());
        assert!(root.join("c.bin").exists());
        assert_eq!(removed.borrow().len(), 1);
    }

    #[test]
    fn removal_reports_missing_and_failed() {
        let (tmp, out) = setup();
        let root = tmp.path();
        fs::remove_file(root.join("a.bin")).expect("remove");
        let ticks = vec![vec![true, false], vec![true, false]];
        let report = remove_ticked(&out, &ticks, |_| false);
        assert_eq!(report[0].result, Removal::Missing);
        assert_eq!(report[1].result, Removal::Failed);
    }
}
