//! "New › Folders from a list": one folder name per line, edges trimmed, blank lines skipped,
//! case-insensitive duplicates made once. One bad line rejects the whole list so nothing is
//! created from a list with a mistake in it.
//!
//! Ported from RustyFiles `rf-app/src/new_folders.rs` (MIT), using QW's Windows name validation.

#![forbid(unsafe_code)]

use crate::bulk_rename::{RenameError, validate};

/// Why a text list of folder names cannot be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListError {
    /// A line is not a valid folder name; carries the line and the validation error.
    Bad(String, RenameError),
    /// No non-empty line was given.
    Empty,
}

/// Folder names a text stands for: one per line, line edges trimmed, empty lines skipped, and a
/// name given twice (Windows names ignore case) made once with its first spelling kept.
///
/// The first line that is not a valid name stops the whole list.
pub fn names_from_text(text: &str) -> Result<Vec<String>, ListError> {
    let mut names: Vec<String> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for line in text.lines() {
        let name = line.trim();
        if name.is_empty() {
            continue;
        }
        validate(name).map_err(|e| ListError::Bad(name.to_string(), e))?;
        if seen.insert(name.to_lowercase()) {
            names.push(name.to_string());
        }
    }
    if names.is_empty() {
        Err(ListError::Empty)
    } else {
        Ok(names)
    }
}

#[cfg(test)]
mod tests {
    use super::{ListError, names_from_text};
    use crate::bulk_rename::RenameError;

    #[test]
    fn each_line_is_a_name_with_its_spaces_and_without_its_edges() {
        assert_eq!(
            names_from_text("Photos 2026\n  Tax papers  \r\n\n\nReceipts\n"),
            Ok(vec![
                "Photos 2026".into(),
                "Tax papers".into(),
                "Receipts".into()
            ])
        );
        assert_eq!(names_from_text("one"), Ok(vec!["one".into()]));
    }

    #[test]
    fn a_name_given_twice_is_made_once() {
        assert_eq!(
            names_from_text("Music\nmusic\nMUSIC\nVideos"),
            Ok(vec!["Music".into(), "Videos".into()])
        );
    }

    #[test]
    fn a_list_with_a_bad_name_makes_nothing() {
        assert_eq!(
            names_from_text("fine\na/b\nalso fine"),
            Err(ListError::Bad("a/b".into(), RenameError::InvalidChars))
        );
        assert_eq!(
            names_from_text("CON"),
            Err(ListError::Bad("CON".into(), RenameError::Reserved))
        );
        assert_eq!(
            names_from_text("dots..."),
            Err(ListError::Bad(
                "dots...".into(),
                RenameError::TrailingDotSpace
            ))
        );
    }

    #[test]
    fn a_list_without_a_name_is_empty() {
        assert_eq!(names_from_text(""), Err(ListError::Empty));
        assert_eq!(names_from_text("  \n\t\n"), Err(ListError::Empty));
    }
}
