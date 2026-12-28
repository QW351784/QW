//! Pure window-reference validation, close-request policy and end-task process selection.
//! Win32 window queries, message posting and process termination stay in the Windows application layer.

#![forbid(unsafe_code)]
#![allow(
    dead_code,
    reason = "ported pure logic awaits Windows application wiring"
)]
#![allow(
    missing_docs,
    clippy::missing_trait_methods,
    reason = "ported upstream pure window operation rules"
)]

const WM_SYSCOMMAND: u32 = 0x0112;
const SC_CLOSE: isize = 0xF060;

/// A window as the dock saw it: its handle and the process it belonged to then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WinRef {
    pub hwnd: isize,
    pub pid: u32,
}

/// What [`WinRef`] checks and does, so that the decision can be tested without another program's windows.
pub trait WinApi {
    /// The process the window belongs to now; `None` when there is no such window.
    fn owner(&self, hwnd: isize) -> Option<u32>;
    fn visible(&self, hwnd: isize) -> bool;
    /// Posts the window the command its own close button gives (`WM_SYSCOMMAND` with `SC_CLOSE`). False when it could not be posted.
    fn post_close(&self, hwnd: isize) -> bool;
}

impl WinRef {
    /// The window now, or `None` when `hwnd` is no window.
    pub fn of_with(api: &dyn WinApi, hwnd: isize) -> Option<Self> {
        api.owner(hwnd).map(|pid| Self { hwnd, pid })
    }

    /// Whether the handle still names the window that was seen: it exists, belongs to the same process and is visible (a minimised
    /// window is visible).
    pub fn is_still_with(&self, api: &dyn WinApi) -> bool {
        api.owner(self.hwnd) == Some(self.pid) && api.visible(self.hwnd)
    }
}

/// Asks a window to close, the way its own close button does (`WM_SYSCOMMAND` with `SC_CLOSE`, posted: the program decides, may ask the
/// user about unsaved work, and a window that has disabled its close command, or has no close button, is not sent a request the
/// taskbar would not have sent either). Only when the handle is still the window that was seen (see the module's note). False when
/// nothing was posted.
pub fn close_window_with(api: &dyn WinApi, w: WinRef) -> bool {
    w.is_still_with(api) && api.post_close(w.hwnd)
}

/// What a window says about the process behind it, for "end task".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TaskOwner {
    /// The process the window belongs to.
    pub pid: u32,
    /// The window is a packaged app's frame (it belongs to the host of all such apps, not to the app).
    pub frame: bool,
    /// For a frame: the process of the app's own window inside it, when there is one (a suspended app's window is not there).
    pub inner: Option<u32>,
}

impl TaskOwner {
    /// The app's own process: the window's, and for a Store app's frame the process of the window inside it (never the host of all
    /// frames; `None` while there is nothing inside).
    pub fn app_pid(&self) -> Option<u32> {
        if self.frame {
            self.inner.filter(|&p| p != self.pid)
        } else {
            Some(self.pid)
        }
    }
}

/// The processes "end task" ends for these windows (pure). Each once; a frame counts as the app inside it and never as the host;
/// never this process, never the shell's (Explorer's windows belong to the process that is the desktop and the taskbar), never the
/// system's two (0 and 4).
pub fn end_targets(owners: &[TaskOwner], own: u32, shell: Option<u32>) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::new();
    for o in owners {
        if let Some(pid) = o
            .app_pid()
            .filter(|&p| p > 4 && p != own && Some(p) != shell && !out.contains(&p))
        {
            out.push(pid);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Windows that exist only in the test: (handle, process, visible).
    struct Fake {
        windows: Vec<(isize, u32, bool)>,
        posted: RefCell<Vec<isize>>,
    }

    impl WinApi for Fake {
        fn owner(&self, hwnd: isize) -> Option<u32> {
            self.windows.iter().find(|w| w.0 == hwnd).map(|w| w.1)
        }
        fn visible(&self, hwnd: isize) -> bool {
            self.windows.iter().any(|w| w.0 == hwnd && w.2)
        }
        fn post_close(&self, hwnd: isize) -> bool {
            self.posted.borrow_mut().push(hwnd);
            true
        }
    }

    fn fake(windows: Vec<(isize, u32, bool)>) -> Fake {
        Fake {
            windows,
            posted: RefCell::new(Vec::new()),
        }
    }

    #[test]
    fn end_task_ends_the_apps_own_processes_and_never_the_shell_the_host_or_itself() {
        let own = 500;
        let shell = Some(600);
        let plain = |pid| TaskOwner {
            pid,
            frame: false,
            inner: None,
        };
        // two windows of one process, one of another: each process once, in the windows' order
        assert_eq!(
            end_targets(&[plain(10), plain(10), plain(11)], own, shell),
            [10, 11]
        );
        // Explorer's folder windows belong to the shell's process; the dock's own process is never a target; nor are 0 and 4
        assert_eq!(
            end_targets(
                &[plain(600), plain(500), plain(0), plain(4), plain(12)],
                own,
                shell
            ),
            [12]
        );
        assert_eq!(
            end_targets(&[plain(600)], own, None),
            [600],
            "with no shell window there is nothing to protect"
        );
        // a Store app: the app inside the frame, never the host of all frames
        let frame = |inner| TaskOwner {
            pid: 77,
            frame: true,
            inner,
        };
        assert_eq!(end_targets(&[frame(Some(90))], own, shell), [90]);
        assert!(
            end_targets(&[frame(None)], own, shell).is_empty(),
            "a suspended app has no window inside: nothing is ended"
        );
        assert!(
            end_targets(&[frame(Some(77))], own, shell).is_empty(),
            "the host named as its own inside is still the host"
        );
        assert_eq!(
            end_targets(&[frame(Some(90)), frame(Some(91)), plain(77)], own, shell),
            [90, 91, 77],
            "the host itself only when a plain window of it is asked for"
        );
        assert!(end_targets(&[], own, shell).is_empty());
    }

    #[test]
    fn a_window_that_is_still_the_one_seen_is_asked_to_close() {
        let api = fake(vec![(10, 500, true)]);
        let w = WinRef::of_with(&api, 10).unwrap();
        assert_eq!(w, WinRef { hwnd: 10, pid: 500 });
        assert!(close_window_with(&api, w));
        assert_eq!(*api.posted.borrow(), vec![10]);
    }

    #[test]
    fn a_handle_that_another_program_has_taken_over_is_never_sent_a_close() {
        // the menu saw window 10 of process 500; the window went and Windows gave the number to a window of process 900
        let seen = WinRef { hwnd: 10, pid: 500 };
        let api = fake(vec![(10, 900, true)]);
        assert!(!seen.is_still_with(&api));
        assert!(!close_window_with(&api, seen));
        assert!(
            api.posted.borrow().is_empty(),
            "nothing is posted to a window that is not the one that was seen"
        );
    }

    #[test]
    fn a_window_that_is_gone_or_hidden_is_not_sent_a_close_either() {
        let seen = WinRef { hwnd: 10, pid: 500 };
        let gone = fake(vec![]);
        assert!(!close_window_with(&gone, seen));
        let hidden = fake(vec![(10, 500, false)]);
        assert!(!close_window_with(&hidden, seen));
        assert!(gone.posted.borrow().is_empty() && hidden.posted.borrow().is_empty());
    }

    #[test]
    fn the_request_is_the_command_of_the_close_button_not_a_bare_close_message() {
        // WM_SYSCOMMAND / SC_CLOSE is what the title bar's button and the taskbar send; a window that disabled its close command
        // refuses it, which a posted WM_CLOSE would not
        assert_eq!(SC_CLOSE, 0xF060);
        assert_eq!(WM_SYSCOMMAND, 0x0112);
    }
}
