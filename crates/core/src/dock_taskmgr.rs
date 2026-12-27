//! Pure logic for starting Windows Task Manager from the dock: path choice
//! and the one-start-at-a-time gate.
//!
//! Ported from RustyFiles `rf-win/src/dock/taskmgr.rs` (MIT). Known-folder
//! lookup, shell launch and Windows error translation stay in the app.

#![forbid(unsafe_code)]

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Program name in the Windows system folder.
pub const PROGRAM: &str = "taskmgr.exe";
/// How long a start may hold the gate before it is treated as lost.
pub const MAX_BUSY_MS: u64 = 300_000;
/// Cooldown after a start returns before another click starts it again.
pub const COOLDOWN_MS: u64 = 2_000;

fn is_windows_absolute(path: &Path) -> bool {
    let Some(s) = path.to_str() else { return false };
    let b = s.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'))
        || s.starts_with(r"\\")
}

/// Resolves the system folder from a known-folder answer and `%SystemRoot%`.
///
/// Relative or missing answers fall back to `C:\Windows\System32`.
pub fn system_dir_from(known: Option<PathBuf>, system_root: Option<OsString>) -> PathBuf {
    known.filter(|p| is_windows_absolute(p)).unwrap_or_else(|| {
        let root = system_root
            .map(PathBuf::from)
            .filter(|p| is_windows_absolute(p))
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        root.join("System32")
    })
}

/// Full path of the Task Manager executable in `system_dir`.
pub fn launch_in(system_dir: &Path) -> PathBuf {
    system_dir.join(PROGRAM)
}

/// Lets one Task Manager start through at a time and not again for a moment after.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StartGate {
    busy_since: Option<u64>,
    quiet_until: u64,
}

impl StartGate {
    /// A gate that is open (const, so it can sit in a `static`).
    pub const fn new() -> Self {
        Self {
            busy_since: None,
            quiet_until: 0,
        }
    }

    /// A click at `now`: true when Task Manager is to be started.
    pub fn begin(&mut self, now: u64) -> bool {
        if let Some(since) = self.busy_since
            && now.saturating_sub(since) < MAX_BUSY_MS
        {
            return false;
        }
        if now < self.quiet_until {
            return false;
        }
        self.busy_since = Some(now);
        true
    }

    /// The start call returned at `now`: stays shut through the cooldown.
    pub fn finished(&mut self, now: u64) {
        self.busy_since = None;
        self.quiet_until = now + COOLDOWN_MS;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_right_click_starts_it_and_a_second_while_it_starts_does_not() {
        let mut g = StartGate::default();
        assert!(g.begin(1_000));
        assert!(!g.begin(1_050));
        assert!(!g.begin(1_900));
    }

    #[test]
    fn after_it_started_the_gate_stays_shut_for_the_cooldown_and_then_opens() {
        let mut g = StartGate::default();
        assert!(g.begin(0));
        g.finished(300);
        assert!(!g.begin(301));
        assert!(!g.begin(300 + COOLDOWN_MS - 1));
        assert!(g.begin(300 + COOLDOWN_MS));
    }

    #[test]
    fn a_start_that_never_came_back_does_not_shut_the_door_for_good() {
        let mut g = StartGate::default();
        assert!(g.begin(0));
        assert!(!g.begin(MAX_BUSY_MS - 1));
        assert!(g.begin(MAX_BUSY_MS));
    }

    #[test]
    fn a_start_waiting_for_the_user_at_an_elevation_prompt_keeps_the_door_shut() {
        let mut g = StartGate::default();
        assert!(g.begin(0));
        assert!(!g.begin(60_000));
        assert!(!g.begin(120_000));
        g.finished(125_000);
        assert!(!g.begin(125_001));
        assert!(g.begin(125_000 + COOLDOWN_MS));
    }

    #[test]
    fn a_failed_start_also_waits_out_the_cooldown() {
        let mut g = StartGate::default();
        assert!(g.begin(10));
        g.finished(20);
        assert!(!g.begin(21));
        assert!(g.begin(20 + COOLDOWN_MS));
    }

    #[test]
    fn it_asks_the_shell_to_open_the_program_by_its_full_path_and_asks_for_nothing_else() {
        let sys = Path::new(r"C:\Windows\System32");
        assert_eq!(launch_in(sys), sys.join(PROGRAM));
        assert_eq!(
            launch_in(sys).file_name().and_then(|n| n.to_str()),
            Some(PROGRAM)
        );
        let known = PathBuf::from(r"D:\Win\System32");
        assert_eq!(system_dir_from(Some(known.clone()), None), known);
        assert_eq!(
            system_dir_from(None, Some(r"E:\WINNT".into())),
            PathBuf::from(r"E:\WINNT").join("System32")
        );
        assert_eq!(
            system_dir_from(None, None),
            PathBuf::from(r"C:\Windows").join("System32")
        );
        assert_eq!(
            system_dir_from(Some("System32".into()), Some(r"..\x".into())),
            PathBuf::from(r"C:\Windows").join("System32")
        );
        let unc = PathBuf::from(r"\\server\share\Windows\System32");
        assert_eq!(system_dir_from(Some(unc.clone()), None), unc);
    }
}
