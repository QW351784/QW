//! Items cut to the clipboard (Ctrl+X), remembered until pasted or until the clipboard changes.
//!
//! Ported from RustyFiles `rf-app/src/cut_marks.rs` (MIT). The Windows clipboard sequence number
//! and clipboard clearing stay in the app; this module keeps the cut set and the rule that the
//! clipboard must still hold exactly those files as a move.

#![forbid(unsafe_code)]

use crate::fast::Set as HashSet;
use std::path::{Path, PathBuf};

use crate::desktop::drop::Transfer;

struct Marks {
    paths: HashSet<PathBuf>,
    /// Clipboard sequence number once our cut is on the clipboard; `None` until written.
    seq: Option<u32>,
}

/// The pending cut marks, or `None` when nothing is cut.
#[derive(Default)]
pub struct CutMarks {
    marks: Option<Marks>,
}

impl CutMarks {
    /// Starts a cut of `paths`, or clears the marks for `None` (a copy ends an earlier cut).
    pub fn cutting(&mut self, paths: Option<&[PathBuf]>) {
        self.marks = paths.map(|p| Marks {
            paths: p.iter().cloned().collect(),
            seq: None,
        });
    }

    /// Records the clipboard sequence number now that our cut is on the clipboard.
    pub fn written(&mut self, paths: &[PathBuf], sequence: u32) {
        if let Some(marks) = self.marks.as_mut()
            && marks.seq.is_none()
            && paths.iter().all(|p| marks.paths.contains(p))
        {
            marks.seq = Some(sequence);
        }
    }

    /// Whether there is a cut to draw; drops it when the clipboard changed since it was written.
    pub fn any(&mut self, current_sequence: u32) -> bool {
        if let Some(marks) = self.marks.as_ref()
            && let Some(seq) = marks.seq
            && seq != current_sequence
        {
            self.marks = None;
        }
        self.marks.is_some()
    }

    /// Whether `path` is cut. Call after [`Self::any`] so a stale cut has already been dropped.
    pub fn is_cut(&self, path: &Path) -> bool {
        self.marks.as_ref().is_some_and(|m| m.paths.contains(path))
    }

    /// Esc cancels a pending cut: the marks go. Returns the cut paths when there was one, so the
    /// app can clear the clipboard if it still holds exactly that cut. A clipboard changed since
    /// holds something else and is left alone, in which case `None` is returned.
    pub fn cancel(&mut self, current_sequence: u32) -> Option<Vec<PathBuf>> {
        if let Some(marks) = self.marks.as_ref()
            && let Some(seq) = marks.seq
            && seq != current_sequence
        {
            self.marks = None;
        }
        self.marks
            .take()
            .map(|marks| marks.paths.into_iter().collect())
    }

    /// A paste moved `paths`. The marks go; returns whether the app should empty the clipboard
    /// if it still holds exactly this cut. A copy does nothing.
    pub fn pasted(&mut self, kind: Transfer, paths: &[PathBuf]) -> bool {
        if kind != Transfer::Move {
            return false;
        }
        self.forget(paths);
        true
    }

    /// Drops the marks only when `paths` intersect the remembered cut.
    pub fn forget(&mut self, paths: &[PathBuf]) {
        if self
            .marks
            .as_ref()
            .is_some_and(|marks| paths.iter().any(|p| marks.paths.contains(p)))
        {
            self.marks = None;
        }
    }

    /// Whether the clipboard still holds exactly `paths` as a move (order does not matter).
    pub fn is_our_cut(clip: &[PathBuf], kind: Transfer, paths: &[PathBuf]) -> bool {
        kind == Transfer::Move
            && clip.len() == paths.len()
            && clip.iter().all(|p| paths.contains(p))
    }
}

#[cfg(test)]
mod tests {
    use super::CutMarks;
    use crate::desktop::drop::Transfer;
    use std::path::{Path, PathBuf};

    #[test]
    fn only_the_same_files_to_be_moved_are_our_cut() {
        let paths = vec![
            PathBuf::from(r"C:\a\one.txt"),
            PathBuf::from(r"C:\a\two.txt"),
        ];
        assert!(CutMarks::is_our_cut(&paths, Transfer::Move, &paths));
        assert!(CutMarks::is_our_cut(
            &paths.iter().rev().cloned().collect::<Vec<_>>(),
            Transfer::Move,
            &paths
        ));
        assert!(!CutMarks::is_our_cut(&paths, Transfer::Copy, &paths));
        assert!(!CutMarks::is_our_cut(&paths[..1], Transfer::Move, &paths));
        assert!(!CutMarks::is_our_cut(
            &[
                PathBuf::from(r"C:\a\one.txt"),
                PathBuf::from(r"C:\b\three.txt")
            ],
            Transfer::Move,
            &paths
        ));
    }

    #[test]
    fn marks_last_until_the_clipboard_changes_or_the_cut_is_pasted() {
        let paths = vec![PathBuf::from("a.txt"), PathBuf::from("b.txt")];
        let mut m = CutMarks::default();
        m.cutting(Some(&paths));
        assert!(m.any(7));
        assert!(m.is_cut(Path::new("a.txt")));
        m.written(&paths, 7);
        assert!(m.any(7));
        assert!(!m.any(8), "another clipboard content ends the cut");
        assert!(!m.is_cut(Path::new("a.txt")));
    }

    #[test]
    fn cancel_returns_paths_only_for_a_current_cut_and_paste_forgets() {
        let paths = vec![PathBuf::from("a.txt")];
        let mut m = CutMarks::default();
        m.cutting(Some(&paths));
        m.written(&paths, 5);
        assert_eq!(m.cancel(6), None);
        m.cutting(Some(&paths));
        m.written(&paths, 5);
        assert_eq!(m.cancel(5), Some(paths.clone()));
        assert!(!m.any(5));

        m.cutting(Some(&paths));
        assert!(!m.pasted(Transfer::Copy, &paths));
        assert!(m.any(5));
        assert!(m.pasted(Transfer::Move, &paths));
        assert!(!m.any(5));
    }
}
