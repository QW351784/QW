//! QW is this session's shell, yet no guard runs: start the guard again.
//!
//! Ported from RustyFiles `rf-app/src/shell/lost_guard.rs` (MIT). Applying an update can end
//! every process running from the install folder, including the shell guard; the next plain user
//! start must notice that the session lost its guard and start it again before anything else.
//! Registry reads and starting the guard process stay in the app.

#![forbid(unsafe_code)]

/// Whether the guard is to be started: the shell switch is on, neither Explorer's desktop nor its
/// taskbar runs, and no guard watches the session.
#[must_use]
pub fn decide(switch_on: bool, explorer_up: bool, guard_running: bool) -> bool {
    switch_on && !explorer_up && !guard_running
}

/// Whether a start with `first_arg` is one that looks for a lost guard: one the user means, with
/// no switch or with a folder, never the background start a guard or Explorer makes. A
/// `--settings=` start is one too: it applies a waiting update as a plain start does.
#[must_use]
pub fn looks_at_start(first_arg: Option<&str>) -> bool {
    first_arg.is_none_or(|a| !a.starts_with("--") || a.starts_with("--settings="))
}

#[cfg(test)]
mod tests {
    use super::{decide, looks_at_start};

    #[test]
    fn a_settings_start_after_an_update_looks_for_the_guard_too() {
        assert!(looks_at_start(None));
        assert!(looks_at_start(Some(r"C:\Users")));
        assert!(looks_at_start(Some("--settings=dock/dock")));
        assert!(!looks_at_start(Some("--background")));
        assert!(!looks_at_start(Some("--pick")));
    }

    #[test]
    fn the_guard_is_started_again_only_when_the_session_lost_it() {
        assert!(
            decide(true, false, false),
            "shell mode, no Explorer, no guard"
        );
        assert!(!decide(true, false, true), "the guard runs");
        assert!(
            !decide(true, true, false),
            "the switch is only set for the next sign-in; Explorer is the shell"
        );
        assert!(!decide(false, false, false), "not shell mode");
    }
}
