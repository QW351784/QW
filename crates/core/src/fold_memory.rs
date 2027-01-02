//! Folded group memory: remembers which groups of a grouped list were folded in recently left
//! folders, so a Back or an Up finds them folded again. One memory per tab, like scroll memory.
//!
//! Ported from RustyFiles `rf-app/src/folder_view/fold_memory.rs` (MIT); the grouping identity
//! is generic so this crate does not depend on the UI layer's grouping enum.

#![forbid(unsafe_code)]

use crate::fast::Set as HashSet;
use std::path::{Path, PathBuf};

/// How many folders are remembered; the oldest goes first.
pub const KEPT: usize = 64;

/// The folded groups of the folders left lately, newest last.
pub struct FoldMemory<K> {
    entries: Vec<(PathBuf, K, HashSet<String>)>,
}

impl<K> Default for FoldMemory<K> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
        }
    }
}

impl<K: Copy + PartialEq> FoldMemory<K> {
    /// The folder `path`, grouped by `group`, is being left with `folded` groups folded.
    /// With none folded, what was kept for it is forgotten: it is all open again.
    pub fn keep(&mut self, path: &Path, group: K, folded: &HashSet<String>) {
        self.entries.retain(|(p, ..)| p != path);
        if folded.is_empty() {
            return;
        }
        self.entries
            .push((path.to_path_buf(), group, folded.clone()));
        if self.entries.len() > KEPT {
            self.entries.remove(0);
        }
    }

    /// The groups that were folded in `path`, with the grouping they belong to.
    pub fn of(&self, path: &Path) -> Option<(K, HashSet<String>)> {
        self.entries
            .iter()
            .find(|(p, ..)| p == path)
            .map(|(_, group, folded)| (*group, folded.clone()))
    }

    /// How many folders are remembered now.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no folder is remembered.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::{FoldMemory, KEPT};
    use crate::fast::Set as HashSet;
    use std::path::{Path, PathBuf};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum GroupBy {
        Modified,
        Type,
    }

    fn folded(labels: &[&str]) -> HashSet<String> {
        labels.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn the_folded_groups_of_a_folder_come_back_with_their_grouping() {
        let mut m = FoldMemory::default();
        let dir = Path::new(r"C:\a");
        m.keep(
            dir,
            GroupBy::Modified,
            &folded(&["Last week", "Earlier this month"]),
        );
        assert_eq!(
            m.of(dir),
            Some((
                GroupBy::Modified,
                folded(&["Last week", "Earlier this month"])
            ))
        );
        assert_eq!(m.of(Path::new(r"C:\b")), None);
    }

    #[test]
    fn a_folder_left_all_open_is_forgotten() {
        let mut m = FoldMemory::default();
        let dir = Path::new(r"C:\a");
        m.keep(dir, GroupBy::Modified, &folded(&["Today"]));
        m.keep(dir, GroupBy::Modified, &HashSet::default());
        assert_eq!(m.of(dir), None);
        assert!(m.is_empty());
    }

    #[test]
    fn leaving_a_folder_again_replaces_what_was_kept_and_the_oldest_folder_goes_first() {
        let mut m = FoldMemory::default();
        let dir = Path::new(r"C:\a");
        m.keep(dir, GroupBy::Modified, &folded(&["Today"]));
        m.keep(dir, GroupBy::Type, &folded(&["Yesterday"]));
        assert_eq!(m.of(dir), Some((GroupBy::Type, folded(&["Yesterday"]))));
        for i in 0..KEPT {
            m.keep(
                &PathBuf::from(format!(r"C:\f{i}")),
                GroupBy::Modified,
                &folded(&["Today"]),
            );
        }
        assert_eq!(m.of(dir), None);
        assert_eq!(m.len(), KEPT);
        assert!(m.of(Path::new(r"C:\f0")).is_some());
    }
}
