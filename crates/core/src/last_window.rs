//! What happens when the last main window closes: the app ends, or stays in the notification area.
//!
//! Ported from RustyFiles `rf-app/src/last_window.rs` (MIT). The pure decision takes the window
//! and settings facts only; GPUI window teardown, working-set trim and saving stay in the app.

#![forbid(unsafe_code)]

/// What to do once no main window is open any more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// A main window (or the desktop preview's window) is open: nothing to do.
    Nothing,
    /// The app stays in the notification area: settings are saved, the process lives on.
    StayInBackground,
    /// The app ends (once running copies and moves are done).
    Quit,
}

/// The decision from facts only. The switcher preview is shown once and never keeps the process
/// in the notification area.
#[must_use]
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "mirrors independent window, launch and settings facts supplied by the app"
)]
pub fn next(
    main_window_open: bool,
    desktop_preview_open: bool,
    run_in_background: bool,
    quitting: bool,
    switcher_preview: bool,
) -> Next {
    if main_window_open || desktop_preview_open {
        Next::Nothing
    } else if run_in_background && !quitting && !switcher_preview {
        Next::StayInBackground
    } else {
        Next::Quit
    }
}

/// Whole megabytes from a byte count.
#[must_use]
pub fn mb(bytes: u64) -> u64 {
    bytes / (1024 * 1024)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_bytes_read_as_whole_megabytes() {
        assert_eq!(mb(0), 0);
        assert_eq!(mb(590 * 1024 * 1024 + 999), 590);
    }

    #[test]
    fn an_open_window_keeps_the_app_whatever_else_is_set() {
        for background in [false, true] {
            for quitting in [false, true] {
                assert_eq!(
                    next(true, false, background, quitting, false),
                    Next::Nothing
                );
                assert_eq!(
                    next(false, true, background, quitting, false),
                    Next::Nothing
                );
            }
        }
    }

    #[test]
    fn no_window_ends_the_app_unless_it_is_to_stay_in_the_notification_area() {
        assert_eq!(next(false, false, false, false, false), Next::Quit);
        assert_eq!(
            next(false, false, true, false, false),
            Next::StayInBackground
        );
        assert_eq!(
            next(false, false, true, true, false),
            Next::Quit,
            "the tray's quit is on its way"
        );
        assert_eq!(
            next(false, false, true, false, true),
            Next::Quit,
            "switcher preview is shown once and ends"
        );
    }
}
