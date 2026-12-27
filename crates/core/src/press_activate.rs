//! Pure decision for Explorer-style "hold activation of a background window
//! until a press on an item turns out not to be a drag".
//!
//! Ported from RustyFiles `rf-win/src/press_activate.rs` (MIT). Window
//! procedure subclassing and `SetForegroundWindow` stay in the app.

#![forbid(unsafe_code)]

/// `HTCLIENT`: the hit test says the pointer is in the client area.
pub const HTCLIENT: u32 = 1;
/// `WM_LBUTTONDOWN` message id.
pub const WM_LBUTTONDOWN: u32 = 0x0201;
/// `WM_RBUTTONDOWN` message id.
pub const WM_RBUTTONDOWN: u32 = 0x0204;

/// What happens to a press, decided from `WM_MOUSEACTIVATE`'s hit-test code
/// and mouse message: only a left press in the client area is held back.
#[must_use]
pub fn holds_activation(hit: u32, mouse_msg: u32) -> bool {
    hit == HTCLIENT && mouse_msg == WM_LBUTTONDOWN
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_left_press_in_the_client_area_is_held() {
        assert!(holds_activation(HTCLIENT, WM_LBUTTONDOWN));
        // the title bar (HTCAPTION), a frame edge (HTLEFT), a right press
        assert!(!holds_activation(2, WM_LBUTTONDOWN));
        assert!(!holds_activation(10, WM_LBUTTONDOWN));
        assert!(!holds_activation(HTCLIENT, WM_RBUTTONDOWN));
    }
}
