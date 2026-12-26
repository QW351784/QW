//! The conversion dialogs' own defaults: "Make these settings the default" under a dialog's rows
//! keeps what was chosen in them, for that format. The next dialog of that format opens with
//! those rows, and a plain click on the format converts with them too.
//!
//! Ported from RustyFiles `rf-app/src/convert_defaults.rs` (MIT). The rows are kept by their
//! place (`Vec<usize>`) under the dialog's key; a dialog whose row count changed since does not
//! get stale values. Settings storage, the prompt widgets and the check box stay in the app.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;

/// The kept row choices of the conversion dialogs, keyed by family and format.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConvertDefaults {
    kept: BTreeMap<String, Vec<usize>>,
}

impl ConvertDefaults {
    /// An empty defaults store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The kept rows of `key`, when there are `n` of them. A dialog whose rows changed since
    /// does not get stale ones.
    #[must_use]
    pub fn rows(&self, key: &str, n: usize) -> Option<Vec<usize>> {
        self.kept.get(key).filter(|v| v.len() == n).cloned()
    }

    /// Whether `key` has kept rows that still match a dialog with `n` rows (the reset button is
    /// shown only when it does).
    #[must_use]
    pub fn has(&self, key: &str, n: usize) -> bool {
        self.kept.get(key).is_some_and(|v| v.len() == n)
    }

    /// Puts the kept rows of `key` into a dialog's cells as it opens; `true` when it did.
    pub fn apply(&self, key: &str, cells: &mut [usize]) -> bool {
        let Some(v) = self.rows(key, cells.len()) else {
            return false;
        };
        cells.copy_from_slice(&v);
        true
    }

    /// Keeps a dialog's rows as the defaults of `key`.
    pub fn save(&mut self, key: &str, cells: &[usize]) {
        self.kept.insert(key.to_string(), cells.to_vec());
    }

    /// Forgets the kept rows of `key`, reporting whether any were there.
    pub fn forget(&mut self, key: &str) -> bool {
        self.kept.remove(key).is_some()
    }

    /// The reset side button: forgets the kept rows of `key` and puts the dialog's cells back
    /// as they were when it opened. Returns whether something was kept and removed.
    pub fn reset(&mut self, key: &str, first: &[usize], cells: &mut [usize]) -> bool {
        for (cell, value) in cells.iter_mut().zip(first) {
            *cell = *value;
        }
        self.forget(key)
    }

    /// Every kept key, for saving the map to settings.
    #[must_use]
    pub fn entries(&self) -> &BTreeMap<String, Vec<usize>> {
        &self.kept
    }
}

#[cfg(test)]
mod tests {
    use super::ConvertDefaults;

    #[test]
    fn saved_rows_are_applied_to_a_dialog_of_the_same_size() {
        let mut d = ConvertDefaults::new();
        assert!(!d.apply("image/jpeg", &mut [0, 0, 0]));
        d.save("image/jpeg", &[2, 1]);
        let mut cells = [0, 0];
        assert!(d.apply("image/jpeg", &mut cells));
        assert_eq!(cells, [2, 1]);
        assert!(d.rows("image/jpeg", 2).is_some());
        assert_eq!(
            d.rows("image/jpeg", 3),
            None,
            "a longer dialog does not get stale rows"
        );
        assert!(!d.apply("image/jpeg", &mut [0, 0, 0]));
        assert_eq!(d.rows("image/png", 2), None);
    }

    #[test]
    fn a_dialog_whose_rows_changed_hides_the_reset_button() {
        let mut d = ConvertDefaults::new();
        assert!(!d.has("audio/mp3", 2));
        d.save("audio/mp3", &[1, 0]);
        assert!(d.has("audio/mp3", 2));
        assert!(!d.has("audio/mp3", 3));
    }

    #[test]
    fn reset_restores_the_first_rows_and_forgets_the_key() {
        let mut d = ConvertDefaults::new();
        let first = [0, 2, 1];
        let mut cells = first;
        d.save("video/mp4", &[1, 0, 2]);
        d.apply("video/mp4", &mut cells);
        assert_eq!(cells, [1, 0, 2]);
        assert!(d.reset("video/mp4", &first, &mut cells));
        assert_eq!(cells, first);
        assert!(!d.has("video/mp4", 3));
        assert!(
            !d.reset("video/mp4", &first, &mut cells),
            "nothing left to reset"
        );
    }

    #[test]
    fn saving_again_replaces_the_previous_rows_and_forget_reports_absence() {
        let mut d = ConvertDefaults::new();
        d.save("image/webp", &[0, 1]);
        d.save("image/webp", &[1, 1]);
        assert_eq!(d.rows("image/webp", 2), Some(vec![1, 1]));
        assert!(d.forget("image/webp"));
        assert!(!d.forget("image/webp"));
        assert!(d.entries().is_empty());
    }
}
