//! Whether a program's window lies over a part of the screen: the pure geometry and shell-window classification rules.
//! Window enumeration (`EnumWindows`, DWM frame bounds, cloaking) stays in the Windows application layer.

#![forbid(unsafe_code)]
#![expect(
    missing_docs,
    clippy::float_cmp,
    reason = "ported upstream pure dock helpers"
)]

use crate::dock_layout::Rect;

/// Whether two rectangles share any area.
pub fn meets(a: Rect, b: Rect) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

/// The classes of the desktop's own windows, which cover the whole screen and are never "a window over the dock".
pub fn is_desktop_class(class: &str) -> bool {
    matches!(
        class,
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rectangles_meet_only_when_they_share_area() {
        let dock = Rect {
            left: 0,
            top: 1380,
            right: 2560,
            bottom: 1440,
        };
        assert!(
            meets(
                Rect {
                    left: 100,
                    top: 100,
                    right: 900,
                    bottom: 1400
                },
                dock
            ),
            "a window reaching into the dock's band"
        );
        assert!(
            !meets(
                Rect {
                    left: 100,
                    top: 100,
                    right: 900,
                    bottom: 1380
                },
                dock
            ),
            "a window ending at its top edge"
        );
        assert!(
            !meets(
                Rect {
                    left: 2560,
                    top: 1300,
                    right: 3000,
                    bottom: 1440
                },
                dock
            ),
            "a window on the next monitor"
        );
        assert!(is_desktop_class("WorkerW") && !is_desktop_class("Chrome_WidgetWin_1"));
    }
}
