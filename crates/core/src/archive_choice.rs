//! Extraction preflight choices: what each button in an archive name-collision prompt means, what
//! happens without a window, whether the answer leaves entries out (so an archive with skipped
//! members is not sent to the Recycle Bin), and how the conflict list is summarized.
//!
//! Ported from RustyFiles `rf-app/src/archive_collision.rs` (MIT). GPUI prompt rendering and the
//! archive extractor stay in the app.

#![forbid(unsafe_code)]

/// How many name conflicts the prompt lists before summarizing the rest.
pub const SHOWN: usize = 5;

/// What the user chose for every collision in the archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CollisionChoice {
    /// Extract all of them; a later duplicate gets a number. When a file meets a folder at the
    /// same name, the folder keeps the bare name and the file gets the number.
    #[default]
    KeepBoth,
    /// Extract only the first entry of each collision.
    KeepFirst,
    /// Extract only the last entry of each collision.
    KeepLast,
}

/// The button pressed in the conflict prompt: 0 keep both, 1 first, 2 last. Anything else
/// cancels.
#[must_use]
pub fn choice(index: usize) -> Option<CollisionChoice> {
    match index {
        0 => Some(CollisionChoice::KeepBoth),
        1 => Some(CollisionChoice::KeepFirst),
        2 => Some(CollisionChoice::KeepLast),
        _ => None,
    }
}

/// Extraction cannot show the prompt when no main window is open: keep both and let extraction
/// proceed (never a silent cancel).
#[must_use]
pub fn choice_when_no_window() -> Option<CollisionChoice> {
    Some(CollisionChoice::KeepBoth)
}

/// Whether the collision answer left archive members out. Like a skipped existing-file clash,
/// this keeps the archive out of the Recycle Bin: left-out entries exist only in the archive.
#[must_use]
pub fn choice_leaves_entries_out(answer: Option<CollisionChoice>) -> bool {
    answer != Some(CollisionChoice::KeepBoth)
}

/// Multi-line summary of the colliding name groups: each group joined with a two-way arrow, at
/// most [`SHOWN`] groups followed by `… +N` when more remain.
#[must_use]
pub fn conflict_summary(conflicts: &[Vec<String>]) -> String {
    let mut lines: Vec<String> = conflicts
        .iter()
        .take(SHOWN)
        .map(|c| c.join("  ↔  "))
        .collect();
    if conflicts.len() > SHOWN {
        lines.push(format!("… +{}", conflicts.len() - SHOWN));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_buttons_map_to_the_extraction_choices_and_escape_cancels() {
        assert_eq!(choice(0), Some(CollisionChoice::KeepBoth));
        assert_eq!(choice(1), Some(CollisionChoice::KeepFirst));
        assert_eq!(choice(2), Some(CollisionChoice::KeepLast));
        assert_eq!(choice(3), None);
    }

    #[test]
    fn no_window_keeps_both_instead_of_cancelling_the_extraction() {
        assert_eq!(choice_when_no_window(), Some(CollisionChoice::KeepBoth));
    }

    #[test]
    fn only_keep_both_leaves_nothing_out_for_the_recycle_decision() {
        assert!(!choice_leaves_entries_out(Some(CollisionChoice::KeepBoth)));
        assert!(choice_leaves_entries_out(Some(CollisionChoice::KeepFirst)));
        assert!(choice_leaves_entries_out(Some(CollisionChoice::KeepLast)));
        assert!(
            choice_leaves_entries_out(None),
            "a cancelled answer wrote nothing"
        );
    }

    #[test]
    fn the_summary_lists_five_conflicts_and_summarizes_the_rest() {
        let one = vec![vec![
            "icons/appimage.ico".into(),
            "icons/Appimage.ico".into(),
        ]];
        assert_eq!(
            conflict_summary(&one),
            "icons/appimage.ico  ↔  icons/Appimage.ico"
        );
        let many: Vec<Vec<String>> = (0..7)
            .map(|i| vec![format!("a{i}"), format!("A{i}")])
            .collect();
        let s = conflict_summary(&many);
        assert_eq!(s.lines().count(), 6);
        assert_eq!(s.lines().last(), Some("… +2"));
        assert_eq!(conflict_summary(&[]), "");
    }
}
