//! Pure geometry and style rules for placing Windows notification banners above the dock.
//! WinEvent hooks and `SetWindowPos` stay in the Windows application layer.

#![forbid(unsafe_code)]
#![expect(
    missing_docs,
    clippy::float_cmp,
    reason = "ported upstream pure dock helpers"
)]

/// A window rectangle in physical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WinRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

const MAX_W: i32 = 700;
const MAX_H: i32 = 900;
const MAX_LIFT: i32 = 160;
const MIN_H: i32 = 48;
const WS_CHILD: u32 = 0x4000_0000;
const WS_EX_TOPMOST: u32 = 0x0000_0008;

/// How far a banner window at `win` is moved for a work area that ends at `work_bottom` on a screen that ends at `screen_bottom`:
/// down (more than 0) when it stands a little above the work area's bottom, up (less than 0) when it hangs below it; 0: it is left
/// alone.
pub fn lift_for(win: WinRect, work_bottom: i32, screen_bottom: i32) -> i32 {
    let (w, h) = (win.right - win.left, win.bottom - win.top);
    if work_bottom >= screen_bottom || w <= 0 || h < MIN_H || w > MAX_W || h > MAX_H {
        return 0;
    }
    let gap = work_bottom - win.bottom;
    if (1..=MAX_LIFT).contains(&gap) || (gap < 0 && win.top < work_bottom) {
        gap
    } else {
        0
    }
}

/// Whether a window at `win` reaches the top edge of a screen that starts at `screen_top`.
pub fn reaches_the_top(win: WinRect, screen_top: i32) -> bool {
    win.top <= screen_top
}

/// Whether a `ShellExperienceHost` `CoreWindow` has the window styles of a floating toast notification banner rather than an
/// interactive dialog.
pub fn is_toast_styles(style: u32, ex_style: u32) -> bool {
    (style & WS_CHILD) == 0 && (ex_style & WS_EX_TOPMOST) != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(l: i32, t: i32, rr: i32, b: i32) -> WinRect {
        WinRect {
            left: l,
            top: t,
            right: rr,
            bottom: b,
        }
    }

    #[test]
    fn a_banner_above_the_reserved_band_comes_down_to_it() {
        assert_eq!(lift_for(r(2164, 1184, 2560, 1336), 1392, 1440), 56);
        assert_eq!(
            lift_for(r(2164, 1240, 2560, 1392), 1392, 1440),
            0,
            "already in place"
        );
        assert_eq!(
            lift_for(r(2164, 1184, 2560, 1336), 1440, 1440),
            0,
            "no reserved band"
        );
        assert_eq!(
            lift_for(r(1900, 300, 2560, 1380), 1392, 1440),
            0,
            "notification centre is no banner"
        );
        assert_eq!(
            lift_for(r(2164, 600, 2560, 900), 1392, 1440),
            0,
            "far above"
        );
    }

    #[test]
    fn a_banner_that_hangs_below_the_work_area_comes_up_to_it() {
        assert_eq!(
            lift_for(r(2164, 1327, 2560, 1336), 1392, 1440),
            0,
            "9 px high: still opening"
        );
        assert_eq!(lift_for(r(2164, 1383, 2560, 1633), 1392, 1440), -241);
        assert_eq!(lift_for(r(2164, 1142, 2560, 1392), 1392, 1440), 0);
        assert_eq!(lift_for(r(2164, 1300, 2560, 1420), 1392, 1440), -28);
        assert_eq!(lift_for(r(2164, 1400, 2560, 1500), 1392, 1440), 0);
        assert_eq!(lift_for(r(2164, 1383, 2560, 1633), 1440, 1440), 0);
    }

    #[test]
    fn a_banner_on_the_screens_bottom_edge_comes_up_above_the_dock() {
        assert_eq!(lift_for(r(2065, 1440, 2560, 1440), 1356, 1440), 0);
        assert_eq!(lift_for(r(2065, 1387, 2560, 1440), 1356, 1440), 0);
        assert_eq!(lift_for(r(2065, 1227, 2560, 1440), 1356, 1440), -84);
        assert_eq!(lift_for(r(2065, 1143, 2560, 1356), 1356, 1440), 0);
    }

    #[test]
    fn a_window_that_reaches_the_screens_top_is_the_notification_centre_and_no_banner() {
        assert!(reaches_the_top(r(2110, 0, 2560, 1440), 0));
        assert!(!reaches_the_top(r(2065, 1227, 2560, 1440), 0));
        assert_eq!(lift_for(r(916, 0, 1366, 768), 720, 768), -48);
        assert!(reaches_the_top(r(916, 0, 1366, 768), 0));
        assert!(!reaches_the_top(r(970, 616, 1366, 768), 0));
        assert_eq!(lift_for(r(970, 616, 1366, 768), 720, 768), -48);
        assert!(reaches_the_top(r(916, -768, 1366, 0), -768));
        assert!(!reaches_the_top(r(970, -152, 1366, 0), -768));
    }

    #[test]
    fn only_topmost_top_level_core_windows_are_treated_as_toasts() {
        assert!(!is_toast_styles(0x9400_0000, 0x0020_0000));
        assert!(!is_toast_styles(0x5400_0000, 0x0028_0000));
        assert!(!is_toast_styles(0x9400_0000 | WS_CHILD, 0x0820_0088));
        assert!(is_toast_styles(0x9400_0000, 0x0820_0088));
        assert!(is_toast_styles(0x9400_0000, 0x0020_0008));
    }
}
