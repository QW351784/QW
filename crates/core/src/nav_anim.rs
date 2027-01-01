//! WinUI-style content transition curves and navigation classification for folder views.
//!
//! Models Windows 11 WinUI 3 navigation motion (`cubic-bezier(0.1, 0.9, 0.2, 1.0)` fast-out
//! slow-in decelerate):
//! - In `Auto` mode:
//!   - Entering a subfolder or stepping Forward slides briefly from right to left.
//!   - Going Back, Up, or clicking a parent breadcrumb slides briefly from left to right.
//!   - Opening a new tab, switching tabs, or jumping to an unrelated location (sidebar, Home,
//!     drive) slides gently from bottom to top.
//! - Users can also pick any of the four fixed slide directions.
//!
//! Ported from RustyFiles `rf-app/src/nav_anim.rs` (MIT), adapted to QW's [`crate::history::Location`]
//! (folder or page) and a local animation preference enum. Pure math and classification only;
//! rendering applies the returned offset and opacity to the scrollable content region while
//! keeping column headers and scrollbars fixed in place.

#![forbid(unsafe_code)]

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::history::Location;

/// Slide direction for a folder content transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavTransition {
    /// Slide gently upward from below (default `Auto` entrance: new tab, tab switch, sidebar jump, Home, unrelated folder).
    BottomToTop,
    /// Slide gently downward from above.
    TopToBottom,
    /// Slide from right to left (default `Auto` drill-in: entering a subfolder or history Forward).
    RightToLeft,
    /// Slide from left to right (default `Auto` return: history Back, Up, or parent breadcrumb).
    LeftToRight,
}

impl NavTransition {
    /// Total animation duration in milliseconds.
    #[must_use]
    pub const fn duration_ms(self) -> u64 {
        match self {
            Self::BottomToTop | Self::TopToBottom => 220,
            Self::RightToLeft | Self::LeftToRight => 200,
        }
    }

    /// Whether this transition moves horizontally (skipped inside Columns view where columns pan horizontally).
    #[must_use]
    pub const fn is_horizontal(self) -> bool {
        matches!(self, Self::RightToLeft | Self::LeftToRight)
    }

    /// Maps a contextual transition onto the user's configured [`FolderAnimPref`].
    #[must_use]
    pub const fn apply_pref(self, pref: FolderAnimPref) -> Option<Self> {
        match pref {
            FolderAnimPref::Off => None,
            FolderAnimPref::Auto => Some(self),
            FolderAnimPref::BottomToTop => Some(Self::BottomToTop),
            FolderAnimPref::TopToBottom => Some(Self::TopToBottom),
            FolderAnimPref::RightToLeft => Some(Self::RightToLeft),
            FolderAnimPref::LeftToRight => Some(Self::LeftToRight),
        }
    }
}

/// The user's folder content-transition setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FolderAnimPref {
    /// No content animation.
    Off,
    /// Pick the direction from how the location changed.
    #[default]
    Auto,
    /// Always slide up from below.
    BottomToTop,
    /// Always slide down from above.
    TopToBottom,
    /// Always slide from right to left.
    RightToLeft,
    /// Always slide from left to right.
    LeftToRight,
}

/// Visual offset (logical px) and opacity (`0.0..=1.0`) for one frame of a content transition.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NavFrame {
    /// Horizontal offset in logical pixels.
    pub dx: f32,
    /// Vertical offset in logical pixels.
    pub dy: f32,
    /// Opacity in `0.0..=1.0`.
    pub opacity: f32,
}

const SLIDE_X_PX: f32 = 28.0;
const SLIDE_Y_PX: f32 = 24.0;
/// Opacity finishes in the first 45% of the transition so labels read crisply while the slide glides to rest.
const FADE_PORTION: f32 = 0.45;

/// Evaluates WinUI 3's standard decelerate curve `cubic-bezier(0.1, 0.9, 0.2, 1.0)` for `t` in `0.0..=1.0`.
#[must_use]
pub fn winui_decelerate(t: f32) -> f32 {
    const X1: f32 = 0.1;
    const Y1: f32 = 0.9;
    const X2: f32 = 0.2;
    const Y2: f32 = 1.0;
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }

    // Solve B_x(u) = t with Newton-Raphson (monotonically increasing on [0, 1], converges in <= 6 steps).
    let mut u = t;
    for _ in 0..6 {
        let inv = 1.0 - u;
        let x = 3.0 * inv * inv * u * X1 + 3.0 * inv * u * u * X2 + u * u * u;
        let dx = 3.0 * inv * inv * X1 + 6.0 * inv * u * (X2 - X1) + 3.0 * u * u * (1.0 - X2);
        if dx.abs() < 1e-6 {
            break;
        }
        u = (u - (x - t) / dx).clamp(0.0, 1.0);
    }
    let inv = 1.0 - u;
    (3.0 * inv * inv * u * Y1 + 3.0 * inv * u * u * Y2 + u * u * u).clamp(0.0, 1.0)
}

/// Computes `(dx, dy, opacity)` for normalized linear progress `t` in `0.0..=1.0`.
#[must_use]
pub fn frame(kind: NavTransition, t: f32) -> NavFrame {
    let t = t.clamp(0.0, 1.0);
    let rest = 1.0 - winui_decelerate(t);
    let fade_t = (t / FADE_PORTION).clamp(0.0, 1.0);
    let opacity = 1.0 - (1.0 - fade_t) * (1.0 - fade_t);
    let (dx, dy) = match kind {
        NavTransition::BottomToTop => (0.0, SLIDE_Y_PX * rest),
        NavTransition::TopToBottom => (0.0, -SLIDE_Y_PX * rest),
        NavTransition::RightToLeft => (SLIDE_X_PX * rest, 0.0),
        NavTransition::LeftToRight => (-SLIDE_X_PX * rest, 0.0),
    };
    NavFrame { dx, dy, opacity }
}

/// Windows path ancestry check, splitting on both separators so it works on any host: whether
/// `ancestor` is a strict parent/ancestor of `descendant`, ignoring case.
fn is_strict_ancestor(ancestor: &Path, descendant: &Path) -> bool {
    let parts = |p: &Path| -> Vec<String> {
        p.to_string_lossy()
            .split(['\\', '/'])
            .filter(|s| !s.is_empty())
            .map(str::to_lowercase)
            .collect()
    };
    let a = parts(ancestor);
    let d = parts(descendant);
    !a.is_empty() && d.len() > a.len() && d[..a.len()] == a[..]
}

/// Chooses the contextual WinUI transition direction when navigating from `from` to `to`.
/// Returns `None` when staying at the same location.
#[must_use]
pub fn classify_navigation(from: &Location, to: &Location) -> Option<NavTransition> {
    if from == to {
        return None;
    }
    match (from, to) {
        (Location::Folder(f), Location::Folder(t)) => {
            if is_strict_ancestor(f, t) {
                Some(NavTransition::RightToLeft)
            } else if is_strict_ancestor(t, f) {
                Some(NavTransition::LeftToRight)
            } else {
                Some(NavTransition::BottomToTop)
            }
        }
        _ => Some(NavTransition::BottomToTop),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::NavPage;
    use std::path::PathBuf;

    #[test]
    fn winui_curve_is_monotonic_snappy_and_bounded() {
        assert!(winui_decelerate(0.0).abs() < 1e-6);
        assert!((winui_decelerate(1.0) - 1.0).abs() < 1e-6);
        assert!(winui_decelerate(-0.5).abs() < 1e-6);
        assert!((winui_decelerate(1.5) - 1.0).abs() < 1e-6);
        let mut prev = 0.0;
        for i in 1..=20 {
            let t = i as f32 / 20.0;
            let y = winui_decelerate(t);
            assert!(
                y >= prev && y <= 1.0,
                "non-monotonic at t={t}: {y} < {prev}"
            );
            prev = y;
        }
        // WinUI 3 decelerate settles most of its travel quickly (cubic-bezier(0.1, 0.9, 0.2, 1.0)).
        assert!(
            winui_decelerate(0.25) > 0.78,
            "got {}",
            winui_decelerate(0.25)
        );
    }

    #[test]
    fn frames_start_offset_reach_full_opacity_early_and_settle_cleanly() {
        let rtl = frame(NavTransition::RightToLeft, 0.0);
        assert!(
            (rtl.dx - SLIDE_X_PX).abs() < 1e-4 && rtl.dy.abs() < 1e-4 && rtl.opacity.abs() < 1e-4
        );

        let ltr = frame(NavTransition::LeftToRight, 0.0);
        assert!(
            (ltr.dx + SLIDE_X_PX).abs() < 1e-4 && ltr.dy.abs() < 1e-4 && ltr.opacity.abs() < 1e-4
        );

        let btt = frame(NavTransition::BottomToTop, 0.0);
        assert!(
            btt.dx.abs() < 1e-4 && (btt.dy - SLIDE_Y_PX).abs() < 1e-4 && btt.opacity.abs() < 1e-4
        );

        let ttb = frame(NavTransition::TopToBottom, 0.0);
        assert!(
            ttb.dx.abs() < 1e-4 && (ttb.dy + SLIDE_Y_PX).abs() < 1e-4 && ttb.opacity.abs() < 1e-4
        );

        let mid = frame(NavTransition::RightToLeft, 0.5);
        assert!(
            (mid.opacity - 1.0).abs() < 1e-6,
            "text reaches full opacity before slide finishes"
        );
        assert!(mid.dx > 0.0 && mid.dx < SLIDE_X_PX * 0.2);

        for kind in [
            NavTransition::BottomToTop,
            NavTransition::TopToBottom,
            NavTransition::RightToLeft,
            NavTransition::LeftToRight,
        ] {
            let end = frame(kind, 1.0);
            assert!(
                end.dx.abs() < 1e-6 && end.dy.abs() < 1e-6 && (end.opacity - 1.0).abs() < 1e-6,
                "{kind:?}: {end:?}"
            );
        }
    }

    #[test]
    fn apply_pref_honors_off_auto_and_all_four_fixed_directions() {
        for raw in [
            NavTransition::BottomToTop,
            NavTransition::TopToBottom,
            NavTransition::RightToLeft,
            NavTransition::LeftToRight,
        ] {
            assert_eq!(raw.apply_pref(FolderAnimPref::Off), None);
            assert_eq!(raw.apply_pref(FolderAnimPref::Auto), Some(raw));
            assert_eq!(
                raw.apply_pref(FolderAnimPref::BottomToTop),
                Some(NavTransition::BottomToTop)
            );
            assert_eq!(
                raw.apply_pref(FolderAnimPref::TopToBottom),
                Some(NavTransition::TopToBottom)
            );
            assert_eq!(
                raw.apply_pref(FolderAnimPref::RightToLeft),
                Some(NavTransition::RightToLeft)
            );
            assert_eq!(
                raw.apply_pref(FolderAnimPref::LeftToRight),
                Some(NavTransition::LeftToRight)
            );
        }
        assert!(!NavTransition::BottomToTop.is_horizontal());
        assert!(!NavTransition::TopToBottom.is_horizontal());
        assert!(NavTransition::RightToLeft.is_horizontal());
        assert!(NavTransition::LeftToRight.is_horizontal());
        assert_eq!(NavTransition::BottomToTop.duration_ms(), 220);
        assert_eq!(NavTransition::RightToLeft.duration_ms(), 200);
        assert_eq!(FolderAnimPref::default(), FolderAnimPref::Auto);
    }

    #[test]
    fn navigation_classification_distinguishes_drill_in_up_jump_and_pages() {
        let users = Location::Folder(PathBuf::from(r"C:\Users"));
        let me = Location::Folder(PathBuf::from(r"C:\users\veeno"));
        let dl = Location::Folder(PathBuf::from(r"C:\Users\veeno\Downloads"));
        let other = Location::Folder(PathBuf::from(r"D:\Games"));
        let home = Location::Page(NavPage::Home);

        assert_eq!(
            classify_navigation(&me, &me),
            None,
            "same folder: no animation"
        );
        assert_eq!(
            classify_navigation(&users, &me),
            Some(NavTransition::RightToLeft),
            "entering subfolder (case-insensitive)"
        );
        assert_eq!(
            classify_navigation(&users, &dl),
            Some(NavTransition::RightToLeft),
            "deep drill-in"
        );
        assert_eq!(
            classify_navigation(&dl, &users),
            Some(NavTransition::LeftToRight),
            "going up to parent/ancestor"
        );
        assert_eq!(
            classify_navigation(&dl, &other),
            Some(NavTransition::BottomToTop),
            "unrelated drive/sidebar jump"
        );
        assert_eq!(
            classify_navigation(&home, &me),
            Some(NavTransition::BottomToTop)
        );
        assert_eq!(
            classify_navigation(&me, &home),
            Some(NavTransition::BottomToTop)
        );
        assert_eq!(
            classify_navigation(&home, &home),
            None,
            "same page: no animation"
        );
    }
}
