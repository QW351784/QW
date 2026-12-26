//! The preview of an organizer run: every step is one row with a checkbox, and nothing moves
//! before Apply. This module owns the pure checkbox/cursor state and the keyboard-to-action map;
//! the GPUI list, the dialog close and the run starter stay in the app. Ported from RustyFiles
//! `rf-app/src/organizer/preview.rs` (MIT).

#![forbid(unsafe_code)]

/// A key the preview dialog handles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewKey {
    /// Escape: close the dialog.
    Escape,
    /// Enter: apply the checked steps.
    Enter,
    /// Down arrow: next row.
    Down,
    /// Up arrow: previous row.
    Up,
    /// Page Down: ten rows forward.
    PageDown,
    /// Page Up: ten rows back.
    PageUp,
    /// Space: toggle the row under the keyboard cursor.
    Space,
    /// Anything else: leave for the focused control.
    Other,
}

/// What a key asks the preview dialog to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewAction {
    /// Close the dialog without changing anything.
    Close,
    /// Apply the checked steps (ignored by the caller when none is checked).
    Apply,
    /// Move the keyboard cursor by this many rows (clamped).
    MoveCursor(isize),
    /// Toggle the checkbox under the keyboard cursor.
    ToggleCursor,
    /// Leave the key to the focused control.
    Ignore,
}

/// Maps a preview-dialog key to its action.
pub fn key_action(key: PreviewKey) -> PreviewAction {
    match key {
        PreviewKey::Escape => PreviewAction::Close,
        PreviewKey::Enter => PreviewAction::Apply,
        PreviewKey::Down => PreviewAction::MoveCursor(1),
        PreviewKey::Up => PreviewAction::MoveCursor(-1),
        PreviewKey::PageDown => PreviewAction::MoveCursor(10),
        PreviewKey::PageUp => PreviewAction::MoveCursor(-10),
        PreviewKey::Space => PreviewAction::ToggleCursor,
        PreviewKey::Other => PreviewAction::Ignore,
    }
}

/// Which steps of a planned run are checked, and where the keyboard cursor is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    checked: Vec<bool>,
    cursor: usize,
}

impl Preview {
    /// A preview over `step_count` steps, all checked and the cursor on the first row.
    pub fn new(step_count: usize) -> Self {
        Self {
            checked: vec![true; step_count],
            cursor: 0,
        }
    }

    /// How many step rows there are.
    pub fn len(&self) -> usize {
        self.checked.len()
    }

    /// Whether the plan has no steps.
    pub fn is_empty(&self) -> bool {
        self.checked.is_empty()
    }

    /// How many steps are checked.
    pub fn selected(&self) -> usize {
        self.checked.iter().filter(|c| **c).count()
    }

    /// Whether step `i` is checked (`false` when out of range).
    pub fn is_checked(&self, i: usize) -> bool {
        self.checked.get(i).copied().unwrap_or(false)
    }

    /// Toggles step `i`; returns whether it existed.
    pub fn toggle(&mut self, i: usize) -> bool {
        if let Some(c) = self.checked.get_mut(i) {
            *c = !*c;
            true
        } else {
            false
        }
    }

    /// Checks (`true`) or unchecks every step; returns whether anything changed.
    pub fn set_all(&mut self, on: bool) -> bool {
        let changed = self.checked.iter().any(|c| *c != on);
        self.checked.fill(on);
        changed
    }

    /// The row the keyboard cursor is on.
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Moves the keyboard cursor `by` rows, clamped to the list; returns the new cursor. An empty
    /// list keeps it at 0.
    pub fn move_cursor(&mut self, by: isize) -> usize {
        if self.checked.is_empty() {
            self.cursor = 0;
        } else {
            let last = self.checked.len().cast_signed() - 1;
            self.cursor = (self.cursor.cast_signed() + by)
                .clamp(0, last)
                .cast_unsigned();
        }
        self.cursor
    }

    /// Toggles the row under the keyboard cursor; returns whether it changed (false on an empty
    /// list).
    pub fn toggle_cursor(&mut self) -> bool {
        self.toggle(self.cursor)
    }

    /// Indices of the checked steps, in order.
    pub fn chosen_indices(&self) -> Vec<usize> {
        self.checked
            .iter()
            .enumerate()
            .filter(|(_, c)| **c)
            .map(|(i, _)| i)
            .collect()
    }

    /// The checked steps, in order. Indices past the end of `steps` are ignored.
    pub fn chosen<'a, T>(&self, steps: &'a [T]) -> Vec<&'a T> {
        steps
            .iter()
            .zip(&self.checked)
            .filter(|(_, on)| **on)
            .map(|(step, _)| step)
            .collect()
    }

    /// Whether Apply has anything to do.
    pub fn can_apply(&self) -> bool {
        self.checked.iter().any(|c| *c)
    }
}

#[cfg(test)]
mod tests {
    use super::{Preview, PreviewAction, PreviewKey, key_action};

    #[test]
    fn every_step_starts_checked_and_selected_count_follows_toggles() {
        let mut p = Preview::new(3);
        assert_eq!(p.len(), 3);
        assert!(!p.is_empty());
        assert_eq!(p.selected(), 3);
        assert!(p.can_apply());
        assert!(p.toggle(1));
        assert!(!p.is_checked(1));
        assert_eq!(p.selected(), 2);
        assert!(!p.toggle(9));
        assert!(!p.is_checked(9));
        assert_eq!(p.selected(), 2);
    }

    #[test]
    fn select_all_and_none_cover_every_row() {
        let mut p = Preview::new(3);
        assert!(p.set_all(false));
        assert_eq!(p.selected(), 0);
        assert!(!p.can_apply());
        assert!(!p.set_all(false));
        assert!(p.set_all(true));
        assert_eq!(p.chosen_indices(), vec![0, 1, 2]);
    }

    #[test]
    fn the_cursor_clamps_and_space_toggles_its_row() {
        let mut p = Preview::new(4);
        assert_eq!(p.cursor(), 0);
        assert_eq!(p.move_cursor(10), 3);
        assert_eq!(p.cursor(), 3);
        assert_eq!(p.move_cursor(-10), 0);
        assert_eq!(p.move_cursor(2), 2);
        assert!(p.toggle_cursor());
        assert!(!p.is_checked(2));
        assert_eq!(p.selected(), 3);
    }

    #[test]
    fn an_empty_plan_keeps_the_cursor_safe_and_cannot_apply() {
        let mut p = Preview::new(0);
        assert!(p.is_empty());
        assert!(!p.can_apply());
        assert_eq!(p.move_cursor(1), 0);
        assert!(!p.toggle_cursor());
        assert!(p.chosen_indices().is_empty());
    }

    #[test]
    fn chosen_returns_only_checked_steps_in_order() {
        let mut p = Preview::new(3);
        p.toggle(0);
        p.toggle(2);
        let steps = ["a", "b", "c"];
        assert_eq!(p.chosen(&steps), vec![&"b"]);
        assert_eq!(p.chosen_indices(), vec![1]);
        let shorter = ["only"];
        assert!(p.chosen(&shorter).is_empty());
    }

    #[test]
    fn keyboard_keys_map_to_dialog_actions() {
        assert_eq!(key_action(PreviewKey::Escape), PreviewAction::Close);
        assert_eq!(key_action(PreviewKey::Enter), PreviewAction::Apply);
        assert_eq!(key_action(PreviewKey::Down), PreviewAction::MoveCursor(1));
        assert_eq!(key_action(PreviewKey::Up), PreviewAction::MoveCursor(-1));
        assert_eq!(
            key_action(PreviewKey::PageDown),
            PreviewAction::MoveCursor(10)
        );
        assert_eq!(
            key_action(PreviewKey::PageUp),
            PreviewAction::MoveCursor(-10)
        );
        assert_eq!(key_action(PreviewKey::Space), PreviewAction::ToggleCursor);
        assert_eq!(key_action(PreviewKey::Other), PreviewAction::Ignore);
    }
}
