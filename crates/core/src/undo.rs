//! Undo (Ctrl+Z) and redo (Ctrl+Y) records for operations done in QW. The shell's own undo
//! stack is not scriptable, so we record what each operation did and run the inverse.
//!
//! Ported from RustyFiles `rf-app/src/undo.rs` (MIT). Status Center work, shell restore calls,
//! flatten/organizer records and the global mutex stay in the app; this module owns the pure
//! stack rules, including the pending window in which a Recycle Bin restore is running.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::desktop::drop::Transfer;

/// What one operation did, kept so it can be reversed or repeated.
#[derive(Debug, Clone)]
pub enum UndoOp {
    /// One item renamed.
    Renamed {
        /// Old path.
        from: PathBuf,
        /// New path.
        to: PathBuf,
    },
    /// Several items of `dir` renamed by one command, as (old, new) names.
    RenamedAll {
        /// Folder holding the renamed items.
        dir: PathBuf,
        /// (old name, new name) pairs in application order.
        pairs: Vec<(String, String)>,
    },
    /// One item created.
    Created {
        /// Path of the created item.
        path: PathBuf,
    },
    /// Several items made by one command (shortcuts of "Paste shortcut" or "Create shortcut").
    CreatedAll {
        /// Paths of the created items.
        paths: Vec<PathBuf>,
    },
    /// (source, result) pairs reported by the shell.
    Transferred {
        /// Copy or move.
        kind: Transfer,
        /// (source, destination) pairs.
        pairs: Vec<(PathBuf, PathBuf)>,
    },
    /// (original path, path inside the Recycle Bin) pairs.
    Recycled {
        /// (original path, Recycle Bin path) pairs.
        pairs: Vec<(PathBuf, PathBuf)>,
    },
}

/// Maximum number of undoable operations kept.
pub const MAX: usize = 50;

/// Which side of the stack a replay is taking from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Replay {
    /// Taking the newest undo record.
    Undo,
    /// Taking the newest redo record.
    Redo,
    /// A restore finished after a newer edit: its record must not come back as redo.
    Superseded,
}

/// Undo and redo stacks. One operation may be in flight; only a Recycle Bin restore keeps the
/// stack busy across worker turns, through [`Self::begin`] and [`Self::finish`].
#[derive(Default)]
pub struct History {
    undo: Vec<UndoOp>,
    redo: Vec<UndoOp>,
    pending: Option<Replay>,
}

impl History {
    /// An empty history.
    pub fn new() -> Self {
        Self::default()
    }

    fn push_undo(&mut self, op: UndoOp) {
        self.undo.push(op);
        if self.undo.len() > MAX {
            self.undo.remove(0);
        }
    }

    /// Records a new operation. It clears the redo stack. If a Recycle Bin restore is still
    /// running, it marks that restore superseded so its late finish cannot bring redo back.
    pub fn push(&mut self, op: UndoOp) {
        self.redo.clear();
        if matches!(self.pending, Some(Replay::Undo)) {
            self.pending = Some(Replay::Superseded);
        }
        self.push_undo(op);
    }

    /// Starts an undo or redo: pops the record, puts non-recycle records straight onto the
    /// opposite stack, and holds a Recycle Bin record until [`Self::finish`] reports which items
    /// actually moved. `None` when the stack is empty or another replay is still pending.
    pub fn begin(&mut self, action: Replay) -> Option<UndoOp> {
        if self.pending.is_some() {
            return None;
        }
        let op = match action {
            Replay::Undo => self.undo.pop()?,
            Replay::Redo => self.redo.pop()?,
            Replay::Superseded => return None,
        };
        if matches!(op, UndoOp::Recycled { .. }) {
            self.pending = Some(action);
        } else if matches!(action, Replay::Redo) {
            self.push_undo(op.clone());
        } else if !matches!(op, UndoOp::Created { .. } | UndoOp::CreatedAll { .. }) {
            self.redo.push(op.clone());
        }
        Some(op)
    }

    /// Finishes a pending Recycle Bin replay, publishing only the items that actually moved.
    /// The items new paths (`bin` path for undo, original path for redo) are recorded back on
    /// the opposite stack. Does nothing when the pending replay was superseded.
    pub fn finish(&mut self, pairs: Vec<(PathBuf, PathBuf)>) {
        let action = self.pending.take();
        if pairs.is_empty() {
            return;
        }
        let op = UndoOp::Recycled { pairs };
        match action {
            Some(Replay::Undo) => self.redo.push(op),
            Some(Replay::Redo) => self.push_undo(op),
            _ => {}
        }
    }

    /// What Ctrl+Z would undo now and what Ctrl+Y would redo (`None`: nothing).
    pub fn next_labels(&self) -> (Option<&'static str>, Option<&'static str>) {
        if self.pending.is_some() {
            return (None, None);
        }
        (self.undo.last().map(label), self.redo.last().map(label))
    }

    /// Whether the top undo record is a copy, move or recycle that made `path`.
    pub fn last_made(&self, path: &Path) -> bool {
        self.pending.is_none() && top_made(&self.undo, path)
    }

    /// Whether no replay is in flight.
    pub fn is_idle(&self) -> bool {
        self.pending.is_none()
    }

    /// Number of undo records still kept.
    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }

    /// Number of redo records still kept.
    pub fn redo_len(&self) -> usize {
        self.redo.len()
    }
}

/// A short name for what an operation did, for a menu entry that says what it would undo.
pub fn label(op: &UndoOp) -> &'static str {
    match op {
        UndoOp::Renamed { .. } | UndoOp::RenamedAll { .. } => "Rename",
        UndoOp::Created { .. } | UndoOp::CreatedAll { .. } => "Create",
        UndoOp::Transferred {
            kind: Transfer::Copy,
            ..
        } => "Copy",
        UndoOp::Transferred {
            kind: Transfer::Move,
            ..
        } => "Move",
        UndoOp::Recycled { .. } => "Delete",
    }
}

/// Whether the newest record of `stack` is a transfer or recycle whose result or Bin entry is
/// `path`.
pub fn top_made(stack: &[UndoOp], path: &Path) -> bool {
    match stack.last() {
        Some(UndoOp::Transferred { pairs, .. } | UndoOp::Recycled { pairs }) => {
            pairs.iter().any(|(_, made)| made == path)
        }
        _ => false,
    }
}

/// New names by which replayed transfers should land, keyed by current path. Only items whose
/// name changed get an entry.
pub type Names = BTreeMap<PathBuf, OsString>;

fn is_shell_name(path: &Path) -> bool {
    path.to_string_lossy().starts_with("::") || crate::remote::is_remote(path)
}

/// (where an item is, where it goes) pairs by the folder they go to, with the new name of each
/// item that does not go there under the one it has now. "Keep both" and "Copy as..." name the
/// arriving item, and a transfer told only the folder would leave that name on it.
pub fn by_folder(
    pairs: impl Iterator<Item = (PathBuf, PathBuf)>,
) -> BTreeMap<PathBuf, (Vec<PathBuf>, Names)> {
    let mut groups: BTreeMap<PathBuf, (Vec<PathBuf>, Names)> = BTreeMap::new();
    for (now, to) in pairs {
        let Some(parent) = to.parent() else {
            continue;
        };
        let (items, names) = groups.entry(parent.to_path_buf()).or_default();
        // A phone's paths end in an id, not in a name.
        if to.file_name() != now.file_name()
            && !is_shell_name(&now)
            && !is_shell_name(&to)
            && let Some(name) = to.file_name()
        {
            names.insert(now.clone(), name.to_os_string());
        }
        items.push(now);
    }
    groups
}

/// The renames that take a batch back.
pub fn reversed(pairs: &[(String, String)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(old, new)| (new.clone(), old.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{
        History, Names, Path, PathBuf, Replay, Transfer, UndoOp, by_folder, reversed, top_made,
    };

    fn recycled(name: &str, bin: &str) -> (PathBuf, PathBuf) {
        (name.into(), bin.into())
    }

    #[test]
    fn a_second_undo_uses_the_new_bin_entry_and_only_items_actually_moved() {
        let mut h = History::default();
        let a = recycled("one", "$RA");
        let b = recycled("two", "$RB");
        let c = recycled("one", "$RC");
        h.push(UndoOp::Recycled {
            pairs: vec![a.clone(), b],
        });
        h.begin(Replay::Undo).unwrap();
        assert!(h.begin(Replay::Redo).is_none());
        // The second path was occupied. The shell cannot tell us where it went.
        h.finish(vec![a.clone()]);
        let Some(UndoOp::Recycled { pairs }) = h.begin(Replay::Redo) else {
            panic!()
        };
        assert_eq!(pairs, vec![a]);
        assert!(h.begin(Replay::Undo).is_none());
        h.finish(vec![c.clone()]);
        let Some(UndoOp::Recycled { pairs }) = h.begin(Replay::Undo) else {
            panic!()
        };
        assert_eq!(pairs, vec![c]);
        h.finish(Vec::new());
        assert!(
            h.begin(Replay::Redo).is_none(),
            "a failed restore cannot delete a replacement"
        );
    }

    #[test]
    fn a_failed_redelete_does_not_undo_a_consumed_bin_entry() {
        let mut h = History::default();
        let a = recycled("one", "$RA");
        h.push(UndoOp::Recycled {
            pairs: vec![a.clone()],
        });
        h.begin(Replay::Undo).unwrap();
        h.finish(vec![a]);
        h.begin(Replay::Redo).unwrap();
        h.finish(Vec::new());
        assert!(h.begin(Replay::Undo).is_none());
        assert!(h.is_idle());
    }

    #[test]
    fn a_new_edit_during_restore_still_clears_redo() {
        let mut h = History::default();
        let a = recycled("one", "$RA");
        h.push(UndoOp::Recycled {
            pairs: vec![a.clone()],
        });
        h.begin(Replay::Undo).unwrap();
        h.push(UndoOp::Created {
            path: "another".into(),
        });
        h.finish(vec![a]);
        assert!(h.begin(Replay::Redo).is_none());
        assert!(matches!(
            h.begin(Replay::Undo),
            Some(UndoOp::Created { .. })
        ));
    }

    #[test]
    fn an_undo_of_a_created_item_is_not_offered_for_redo() {
        let mut h = History::default();
        h.push(UndoOp::Created { path: "a".into() });
        assert!(matches!(
            h.begin(Replay::Undo),
            Some(UndoOp::Created { .. })
        ));
        assert_eq!(h.redo_len(), 0);
        assert!(h.begin(Replay::Redo).is_none());
    }

    #[test]
    fn a_moved_item_goes_back_under_its_own_name() {
        let p = |s: &str| PathBuf::from(s);
        let pairs = [
            ("a/photo.jpg", "b/photo (2).jpg"),
            ("a/kept.jpg", "b/kept.jpg"),
            ("c/note.txt", "b/note as asked.txt"),
            ("::{phone}/id1", "b/IMG.jpg"),
        ];
        let groups = by_folder(pairs.iter().map(|(was, is)| (p(is), p(was))));
        let (items, names): &(Vec<PathBuf>, Names) = &groups[&p("a")];
        assert_eq!(*items, vec![p("b/photo (2).jpg"), p("b/kept.jpg")]);
        assert_eq!(names.len(), 1, "only an item whose name changed gets one");
        assert_eq!(names[&p("b/photo (2).jpg")].to_string_lossy(), "photo.jpg");
        assert_eq!(
            groups[&p("c")].1[&p("b/note as asked.txt")].to_string_lossy(),
            "note.txt"
        );
        assert!(
            groups[&p("::{phone}")].1.is_empty(),
            "a phone's id is not a name"
        );
        // And Redo takes it to the name it was given there.
        let again = by_folder(pairs.iter().map(|(was, is)| (p(was), p(is))));
        assert_eq!(
            again[&p("b")].1[&p("a/photo.jpg")].to_string_lossy(),
            "photo (2).jpg"
        );
        assert_eq!(again[&p("b")].1.len(), 2);
    }

    #[test]
    fn the_undo_button_of_a_card_needs_its_own_record_on_top_of_the_stack() {
        let made = PathBuf::from(r"C:\rf-test-card\made.bin");
        let copy = UndoOp::Transferred {
            kind: Transfer::Copy,
            pairs: vec![(PathBuf::from(r"C:\rf-test-card\src.bin"), made.clone())],
        };
        let bin = UndoOp::Recycled {
            pairs: vec![(
                PathBuf::from(r"C:\rf-test-card\gone.bin"),
                PathBuf::from(r"C:\$Recycle.Bin\S-1\$R123.bin"),
            )],
        };
        assert!(!top_made(&[], &made), "an empty stack");
        assert!(top_made(std::slice::from_ref(&copy), &made));
        assert!(!top_made(
            std::slice::from_ref(&copy),
            Path::new(r"C:\rf-test-card\src.bin")
        ));
        assert!(top_made(
            std::slice::from_ref(&bin),
            Path::new(r"C:\$Recycle.Bin\S-1\$R123.bin")
        ));
        assert!(!top_made(
            &[
                copy.clone(),
                UndoOp::Created {
                    path: PathBuf::from(r"C:\rf-test-card\other")
                }
            ],
            &made
        ));
        assert!(top_made(&[bin, copy], &made));
        let mut h = History::default();
        h.push(UndoOp::Transferred {
            kind: Transfer::Copy,
            pairs: vec![(PathBuf::from("s"), made.clone())],
        });
        assert!(h.last_made(&made));
    }

    #[test]
    fn a_batch_undo_reverses_every_pair_and_labels_the_top() {
        let pairs = vec![
            ("a.txt".to_string(), "b.txt".to_string()),
            ("c.txt".to_string(), "d.txt".to_string()),
        ];
        assert_eq!(
            reversed(&pairs),
            vec![
                ("b.txt".to_string(), "a.txt".to_string()),
                ("d.txt".to_string(), "c.txt".to_string())
            ]
        );
        let mut h = History::default();
        h.push(UndoOp::RenamedAll {
            dir: "dir".into(),
            pairs,
        });
        assert_eq!(h.next_labels(), (Some("Rename"), None));
        h.begin(Replay::Undo).unwrap();
        assert_eq!(h.next_labels(), (None, Some("Rename")));
    }
}
