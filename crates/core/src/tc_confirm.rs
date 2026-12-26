//! Total Commander's questions of F5, F6 and F8: a dialog that says what is about to be copied,
//! moved or deleted, lists the items, and for a copy or a move holds the target folder in a box
//! that can be edited. OK (Enter) does it, Cancel (Esc) does not.
//!
//! Ported from RustyFiles `rf-app/src/tc_confirm.rs` (MIT). The dialog, text box and status-center
//! transfer calls stay in the app; the pure helpers for item names and the target box are here.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use crate::hyperdrive::is_cloud;

/// The names the dialog lists, one per item, in the order given: the last part of each path
/// (a drive's root shows whole). Works for Windows paths on any host.
#[must_use]
pub fn item_names(paths: &[PathBuf]) -> Vec<String> {
    paths.iter().map(|p| display_name(p)).collect()
}

fn display_name(p: &Path) -> String {
    let full = p.to_string_lossy();
    let trimmed = full.trim_end_matches(['\\', '/']);
    if trimmed.is_empty() {
        return full.into_owned();
    }
    let last = trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed);
    if last.is_empty() || last.ends_with(':') {
        full.into_owned()
    } else {
        last.to_string()
    }
}

/// What the target box holds, made into the folder to copy or move into: its edges trimmed and
/// quotes taken off. `None` when it is empty.
#[must_use]
pub fn target_from_text(text: &str) -> Option<PathBuf> {
    let t = text.trim().trim_matches('"').trim();
    (!t.is_empty()).then(|| PathBuf::from(t))
}

/// Whether a path names a place that is not a folder on a disk, which is not made when it is
/// missing (a cloud remote, shell id): only Windows' engine reaches those.
#[must_use]
pub fn is_shell_target(p: &Path) -> bool {
    is_cloud(p) || p.to_string_lossy().starts_with("::")
}

/// Whether a Windows drive path (`C:\...`), UNC path (`\\server\share...`) or Unix absolute path
/// is rooted, checked by text so it also works on Linux test hosts.
fn has_windows_root(s: &str) -> bool {
    if s.starts_with("\\\\") || s.starts_with("//") {
        return s.len() > 2;
    }
    let b = s.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')
}

/// Whether a typed target says where it is by itself: a whole path of a disk or a share, or a
/// shell place. A bare name is not a target.
#[must_use]
pub fn is_whole_target(p: &Path) -> bool {
    p.is_absolute() || has_windows_root(&p.to_string_lossy()) || is_shell_target(p)
}

#[cfg(test)]
mod tests {
    use super::{is_whole_target, item_names, target_from_text};
    use std::path::{Path, PathBuf};

    #[test]
    fn the_target_box_is_a_folder_with_its_edges_and_quotes_taken_off() {
        assert_eq!(
            target_from_text(r#"  "D:\Backup\new"  "#),
            Some(PathBuf::from(r"D:\Backup\new"))
        );
        assert_eq!(target_from_text(r"C:\x"), Some(PathBuf::from(r"C:\x")));
        assert_eq!(target_from_text("   "), None);
        assert_eq!(target_from_text(""), None);
        assert_eq!(target_from_text(r#"""""#), None);
    }

    #[test]
    fn a_bare_name_is_no_target() {
        assert!(is_whole_target(Path::new(r"D:\Backup\new")));
        assert!(is_whole_target(Path::new(r"\\server\share\x")));
        assert!(is_whole_target(Path::new(r"rclone:Work:Photos")));
        assert!(is_whole_target(Path::new(
            r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"
        )));
        assert!(!is_whole_target(Path::new("new folder")));
        assert!(!is_whole_target(Path::new(r"sub\folder")));
    }

    #[test]
    fn the_list_names_each_item_by_its_last_part() {
        let names = item_names(&[
            PathBuf::from(r"C:\a\report.txt"),
            PathBuf::from(r"C:\a\Photos"),
            PathBuf::from(r"C:\"),
            PathBuf::from(r"\\server\share\file.bin"),
        ]);
        assert_eq!(
            names,
            vec![
                "report.txt".to_string(),
                "Photos".to_string(),
                r"C:\".to_string(),
                "file.bin".to_string()
            ]
        );
    }
}
