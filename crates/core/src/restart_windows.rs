//! The windows that were open when QW restarted itself, for an update or on "Restart QW": the
//! next start opens every one of them again, with its tabs, whatever "When QW starts" says.
//!
//! WHY a file of its own: the settings keep ONE window's tabs, the last session. Each window
//! wrote its own over the one before, so only one came back. That setting is about a start the
//! user makes; after a restart the user expects to be where they were. The file is used once:
//! the start that reads it removes it, and a file older than [`KEPT_MS`] is ignored.
//!
//! Ported from RustyFiles `rf-app/src/restart_windows.rs` (MIT). QW keeps its own session shape
//! here ([`SavedWindow`] with tabs, active index and placement) while the app turns its workspace
//! windows into these records and opens them again.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The file name under the app data folder.
pub const FILE: &str = "windows-after-restart.json";

/// A restart takes seconds, an update a minute or two. Older than this, the file is from a restart
/// that never came to its start, and the windows of another day must not open by themselves.
pub const KEPT_MS: u64 = 60 * 60 * 1000;

/// One window: its tabs, which tab was active, and where it stood.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedWindow {
    /// Session tabs in order (an empty path stands for Home).
    pub tabs: Vec<String>,
    /// Index of the active tab.
    pub active: usize,
    /// Window bounds as kept by the settings.
    pub bounds: Option<[f32; 5]>,
    /// Display name and scale/offset pair as kept by the settings.
    pub display: Option<(String, [f32; 2])>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    at_ms: i64,
    windows: Vec<SavedWindow>,
}

/// Writes down the open windows before a restart. No windows removes any older file so it cannot
/// speak for this restart.
pub fn write(path: &Path, windows: &[SavedWindow], at_ms: i64) -> std::io::Result<()> {
    if windows.is_empty() {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(
        path,
        serde_json::to_vec(&Saved {
            at_ms,
            windows: windows.to_vec(),
        })?,
    )
}

/// The windows in the file, which is removed first: windows that stop QW from starting must not
/// be tried at every start. Damaged, old or empty records open nothing.
#[must_use]
pub fn take(path: &Path, now_ms: i64) -> Vec<SavedWindow> {
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    if std::fs::remove_file(path).is_err() {
        return Vec::new();
    }
    let saved: Saved = serde_json::from_slice(&bytes).unwrap_or_default();
    if now_ms.abs_diff(saved.at_ms) > KEPT_MS {
        return Vec::new();
    }
    saved
        .windows
        .into_iter()
        .filter(|w| !w.tabs.is_empty())
        .collect()
}

/// The restart file under an app data folder.
#[must_use]
pub fn path_in(app_dir: &Path) -> PathBuf {
    app_dir.join(FILE)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(tabs: &[&str]) -> SavedWindow {
        SavedWindow {
            tabs: tabs.iter().map(|t| (*t).to_string()).collect(),
            active: tabs.len().saturating_sub(1),
            bounds: Some([-1200., 40.5, 900., 600., 1.]),
            display: Some(("a-display".into(), [80., 40.5])),
        }
    }

    #[test]
    fn every_window_comes_back_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = path_in(&dir.path().join("qwexplorer-absent"));
        let open = vec![window(&["C:\\Work", "D:\\Photos"]), window(&[""])];
        write(&path, &open, 1_000).unwrap();
        assert_eq!(
            take(&path, 61_000),
            open,
            "in their order, the one in front last"
        );
        assert!(!path.exists());
        assert!(
            take(&path, 61_000).is_empty(),
            "the start after that one opens as the setting says"
        );
    }

    #[test]
    fn an_old_or_damaged_file_opens_nothing_and_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        let path = path_in(dir.path());
        write(&path, &[window(&["C:\\"])], 0).unwrap();
        assert!(take(&path, i64::try_from(KEPT_MS + 1).unwrap()).is_empty());
        assert!(!path.exists());
        std::fs::write(&path, "{\"at_ms\": 5, \"windows\": [{\"tabs\": [\"C:\"]").unwrap();
        assert!(take(&path, 5).is_empty());
        assert!(!path.exists());
    }

    #[test]
    fn a_restart_with_no_window_open_leaves_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = path_in(dir.path());
        write(&path, &[], 1).unwrap();
        write(&path, &[window(&["C:\\"])], 1).unwrap();
        write(&path, &[], 2).unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn a_window_without_tabs_is_not_reopened() {
        let dir = tempfile::tempdir().unwrap();
        let path = path_in(dir.path());
        write(&path, &[window(&["C:\\"]), window(&[])], 100).unwrap();
        let got = take(&path, 200);
        assert_eq!(got, vec![window(&["C:\\"])]);
    }
}
