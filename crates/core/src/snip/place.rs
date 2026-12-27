//! Pure Win32 overlay rules for the snip cover windows: style constants, the never-activate
//! reply to `WM_MOUSEACTIVATE`, and the rectangle guard that keeps a placed window at its
//! monitor rectangle when the toolkit tries to resize or move it. Window procedures and Win32
//! calls stay in the app.
//!
//! Ported from RustyFiles `rf-win/src/snip/place.rs` (MIT).

use crate::desktop::geom::Rect;

/// `WS_POPUP`: a captionless pop-up window.
const WS_POPUP: u32 = 0x8000_0000;
/// `WS_CLIPSIBLINGS`: do not paint over sibling windows.
const WS_CLIPSIBLINGS: u32 = 0x0400_0000;
/// `WS_CLIPCHILDREN`: do not paint over child windows.
const WS_CLIPCHILDREN: u32 = 0x0200_0000;
/// `WS_EX_TOOLWINDOW`: no taskbar button and absent from Alt+Tab.
const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
/// `WS_EX_NOACTIVATE`: clicking the window does not activate it.
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
/// `WS_EX_APPWINDOW`: forces a taskbar button; removed from overlays.
const WS_EX_APPWINDOW: u32 = 0x0004_0000;
/// `WM_MOUSEACTIVATE`: sent when a click would activate a window.
const WM_MOUSEACTIVATE: u32 = 0x0021;
/// `MA_NOACTIVATE`: deliver the click without activating the window.
const MA_NOACTIVATE: isize = 3;

/// The style of an overlay: a plain pop-up, no caption and no sizing frame.
pub const OVERLAY_STYLE: u32 = WS_POPUP | WS_CLIPSIBLINGS | WS_CLIPCHILDREN;

/// The extended style after turning a window into a snip overlay: a tool window (no taskbar
/// button, not in Alt+Tab), without the app-window bit, and never activated by clicks.
pub fn overlay_ex_style(ex: u32) -> u32 {
    (ex | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) & !WS_EX_APPWINDOW
}

/// The reply a snip window gives to a message itself before the toolkit sees it:
/// `MA_NOACTIVATE` for `WM_MOUSEACTIVATE`, `None` for every other message.
pub fn no_activate_reply(msg: u32) -> Option<isize> {
    (msg == WM_MOUSEACTIVATE).then_some(MA_NOACTIVATE)
}

/// What a size or position about to be applied becomes: `None` when the window has no place
/// yet or the change does not touch the rectangle; otherwise the window's own placed
/// rectangle, whatever was asked. `moves` and `sizes` say whether the change attempts to
/// move or resize the window.
pub fn guarded_rect(want: Option<Rect>, moves: bool, sizes: bool, asked: Rect) -> Option<Rect> {
    let want = want?;
    ((moves || sizes) && asked != want).then_some(want)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_overlay_is_a_plain_pop_up_and_a_tool_window_that_is_never_activated() {
        let ex = overlay_ex_style(WS_EX_APPWINDOW);
        assert_eq!(
            ex & WS_EX_TOOLWINDOW,
            WS_EX_TOOLWINDOW,
            "no taskbar button, not in Alt+Tab"
        );
        assert_eq!(ex & WS_EX_APPWINDOW, 0);
        assert_eq!(
            ex & WS_EX_NOACTIVATE,
            WS_EX_NOACTIVATE,
            "a click must not raise it over its own toolbar"
        );
        // and the style of a window that has other bits keeps them
        assert_eq!(overlay_ex_style(0x20) & 0x20, 0x20);
        assert_eq!(OVERLAY_STYLE & WS_POPUP, WS_POPUP);
        assert_eq!(OVERLAY_STYLE, WS_POPUP | WS_CLIPSIBLINGS | WS_CLIPCHILDREN);
    }

    #[test]
    fn a_click_never_activates_a_window_of_the_snip_whatever_the_toolkit_answers() {
        // WM_MOUSEACTIVATE is answered MA_NOACTIVATE (3): the click is delivered, the window is not activated
        assert_eq!(no_activate_reply(WM_MOUSEACTIVATE), Some(3));
        assert_eq!(no_activate_reply(0x0021), Some(3));
        // every other message is the toolkit's
        for msg in [
            0x0000, 0x0006, // WM_ACTIVATE
            0x0007, 0x0201, // WM_LBUTTONDOWN
            0x0046, // WM_WINDOWPOSCHANGING
        ] {
            assert_eq!(no_activate_reply(msg), None, "{msg:#x}");
        }
    }

    #[test]
    fn the_guard_holds_the_rectangle_it_was_placed_at() {
        let want = Some(Rect::new(-1440, -560, 0, 2000));
        // the toolkit resizes it to a different rectangle: held
        assert_eq!(
            guarded_rect(want, true, true, Rect::new(-1448, -564, 8, 2007)),
            want
        );
        // a change that keeps the rectangle (a z-order change alone, or the same rectangle): left alone
        assert_eq!(
            guarded_rect(want, false, false, Rect::new(0, 0, 10, 10)),
            None
        );
        assert_eq!(
            guarded_rect(want, true, true, Rect::new(-1440, -560, 0, 2000)),
            None
        );
        // before the first placement the guard does nothing
        assert_eq!(
            guarded_rect(None, true, true, Rect::new(0, 0, 10, 10)),
            None
        );
    }
}
