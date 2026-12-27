//! Pure dock-island window styling, message replies and placement memory.
//! Win32 window creation, subclassing, z-order queries and DWM attributes stay in the Windows application layer.

#![forbid(unsafe_code)]
#![expect(missing_docs, reason = "ported upstream pure dock island helpers")]

use crate::dock_layout::Rect;
use parking_lot::Mutex;

const WS_EX_APPWINDOW: u32 = 0x0004_0000;
const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
const WM_MOUSEACTIVATE: u32 = 0x0021;
const WM_NCCALCSIZE: u32 = 0x0083;

/// The extended style an island has: a tool window (no taskbar button, not in Alt+Tab) that a click never activates.
pub const ISLAND_EX_ADD: u32 = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;

/// The extended style after the change: the island bits on, the "give me a taskbar button" bit off.
pub fn island_ex_style(ex: u32) -> u32 {
    (ex | ISLAND_EX_ADD) & !WS_EX_APPWINDOW
}

/// The reply an island gives to a message itself, before its window's own procedure sees it.
pub fn island_reply(msg: u32) -> Option<isize> {
    (msg == WM_MOUSEACTIVATE).then_some(3)
}

/// The reply of a window with no frame to "how big is your client area" (`WM_NCCALCSIZE`): 0, all window is client area.
pub fn frameless_reply(msg: u32, frameless: bool) -> Option<isize> {
    (frameless && msg == WM_NCCALCSIZE).then_some(0)
}

static PLACED: Mutex<Vec<(isize, Rect)>> = Mutex::new(Vec::new());

/// Remembers `client` as where `hwnd`'s client area goes.
pub fn remember(hwnd: isize, client: Rect) {
    let mut list = PLACED.lock();
    match list.iter_mut().find(|(h, _)| *h == hwnd) {
        Some(slot) => slot.1 = client,
        None => list.push((hwnd, client)),
    }
}

/// Where the dock last placed `hwnd`'s client area, `None` for an unknown window.
pub fn remembered(hwnd: isize) -> Option<Rect> {
    PLACED
        .lock()
        .iter()
        .find(|(h, _)| *h == hwnd)
        .map(|(_, r)| *r)
}

/// Forgets a window whose handle may later be reused.
pub fn forget(hwnd: isize) {
    PLACED.lock().retain(|(h, _)| *h != hwnd);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn island_style_adds_tool_window_and_no_activate_and_drops_app_window() {
        let ex = WS_EX_APPWINDOW | 0x0000_0008 | 0x0020_0000;
        let new = island_ex_style(ex);
        assert_ne!(new & WS_EX_TOOLWINDOW, 0);
        assert_ne!(new & WS_EX_NOACTIVATE, 0);
        assert_eq!(new & WS_EX_APPWINDOW, 0, "no taskbar button");
        assert_ne!(new & 0x0000_0008, 0, "unrelated bits stay");
        assert_ne!(new & 0x0020_0000, 0, "unrelated bits stay");
        assert_eq!(island_ex_style(new), new, "idempotent");
    }

    #[test]
    fn a_click_never_activates_an_island_and_nothing_else_is_answered_early() {
        assert_eq!(island_reply(WM_MOUSEACTIVATE), Some(3));
        assert_eq!(island_reply(0x0200), None);
        assert_eq!(island_reply(0x0201), None);
        assert_eq!(island_reply(0), None);
    }

    #[test]
    fn only_a_frameless_window_answers_for_its_frame_and_only_that_message() {
        assert_eq!(frameless_reply(WM_NCCALCSIZE, true), Some(0));
        assert_eq!(frameless_reply(WM_NCCALCSIZE, false), None);
        assert_eq!(frameless_reply(WM_MOUSEACTIVATE, true), None);
        assert_eq!(frameless_reply(0x0005, true), None);
    }

    #[test]
    fn placement_is_remembered_per_window_and_forgotten_on_destroy() {
        let a = Rect::from_xywh(10, 20, 300, 48);
        let b = Rect::from_xywh(0, 0, 100, 30);
        remember(101, a);
        remember(202, b);
        remember(101, b);
        assert_eq!(remembered(101), Some(b));
        assert_eq!(remembered(202), Some(b));
        forget(101);
        assert_eq!(remembered(101), None);
        assert_eq!(remembered(202), Some(b));
        forget(202);
    }
}
