//! Pure input-language hint rules: switch detection, fade timing, sign placement, caret plausibility and accessibility-safe toolkit classification.
//! Win32 keyboard/caret/monitor queries and the caret helper thread stay in the Windows application layer.

#![forbid(unsafe_code)]
#![allow(
    missing_docs,
    clippy::float_cmp,
    clippy::cast_possible_truncation,
    reason = "ported upstream pure dock helpers"
)]
#![allow(
    clippy::unnecessary_wraps,
    reason = "ported upstream dock logic preserves its original algorithms; API awaits Windows app wiring"
)]
use crate::dock_layout::{Rect, px};

/// How long a window that has just got the keyboard is given before a change of its layout is a switch (see the module docs).
pub const SETTLE_MS: u64 = 400;
/// How long after a window got the keyboard its first change to the layout of the window before it is taken for a late pick-up of that
/// layout, not a switch (see the module docs).
pub const PICKUP_MS: u64 = 2_000;
/// How long the sign stays fully visible, then how long it takes to fade out.
pub const HOLD_MS: u64 = 900;
pub const FADE_MS: u64 = 250;

/// The sign's text size, its padding and its height, logical px; what one capital takes at that size (a guess that errs wide).
pub const TEXT: f32 = 13.0;
pub const PAD_X: f32 = 10.0;
pub const HEIGHT: f32 = 26.0;
const CHAR_W: f32 = 9.0;
/// The gap between the caret (or the pointer's arrow) and the sign, logical px.
pub const GAP: f32 = 6.0;
/// How far the sign stands to the right of and under the pointer's hot spot, logical px: clear of the arrow itself.
const POINTER_DX: f32 = 14.0;
const POINTER_DY: f32 = 20.0;

/// One look at the keyboard: the window that has it, the layout its thread types in, and whether the window in front is a passing one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reading {
    pub window: isize,
    pub layout: isize,
    pub passing: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Held {
    window: isize,
    layout: isize,
    since: u64,
    before: Option<isize>,
}

/// Tells a switch of the input language from a focus change (pure; the rules are the module docs').
#[derive(Clone, Debug, Default)]
pub struct SwitchWatch {
    last: Option<Held>,
    /// How many layouts the user had at the last reading (0 before the first).
    layouts: usize,
}

impl SwitchWatch {
    pub fn new() -> Self {
        Self::default()
    }

    /// A reading at `now_ms`, with `layouts` layouts installed (`None`: no window in front for the moment). The layout to show when the
    /// reading is a switch.
    pub fn see(&mut self, now_ms: u64, layouts: usize, reading: Option<Reading>) -> Option<isize> {
        let reading = reading.filter(|r| !r.passing && r.window != 0 && r.layout != 0);
        if layouts != self.layouts {
            // the first reading, or a layout added or removed: only learnt
            self.layouts = layouts;
            self.last = reading.map(|r| Held {
                window: r.window,
                layout: r.layout,
                since: now_ms,
                before: None,
            });
            return None;
        }
        let r = reading?;
        let Some(last) = self.last.as_mut().filter(|l| l.window == r.window) else {
            // another window has the keyboard: its language may differ, and that is not a switch
            let before = self.last.map(|l| l.layout).filter(|l| *l != r.layout);
            self.last = Some(Held {
                window: r.window,
                layout: r.layout,
                since: now_ms,
                before,
            });
            return None;
        };
        if last.layout == r.layout {
            return None;
        }
        let waited = now_ms.saturating_sub(last.since);
        let picked_up = last.before.take() == Some(r.layout) && waited < PICKUP_MS;
        last.layout = r.layout;
        (layouts >= 2 && waited >= SETTLE_MS && !picked_up).then_some(r.layout)
    }
}

/// How opaque the sign is `ms` after it was shown; `None` once it is gone. With animations off it stays fully visible and then goes
/// at once.
pub fn opacity_at(ms: u64, animate: bool) -> Option<f32> {
    if ms < HOLD_MS {
        return Some(1.0);
    }
    if !animate || ms >= HOLD_MS + FADE_MS {
        return None;
    }
    let t = (ms - HOLD_MS) as f32 / FADE_MS as f32;
    // (eased: it leaves slowly and goes quickly)
    Some(1.0 - t * t)
}

/// The sign's size for a language's short name, logical px.
pub fn size(code: &str) -> (f32, f32) {
    let n = code.chars().count().max(2) as f32;
    (n * CHAR_W + 2.0 * PAD_X, HEIGHT)
}

/// What the sign is placed by: the caret (device px, screen coordinates) or the pointer's hot spot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    Caret(Rect),
    Pointer(i32, i32),
}

impl Anchor {
    /// The point whose monitor the sign goes on.
    pub fn point(&self) -> (i32, i32) {
        match *self {
            Self::Caret(r) => (r.left, r.top + r.height() / 2),
            Self::Pointer(x, y) => (x, y),
        }
    }
}

/// The sign's rectangle (device px) for a sign of `size` logical px, inside the monitor's `work` area at `scale`. At a caret: under it,
/// starting at its left edge; above it when there is no room below. At the pointer: to the right of and under the arrow; to its left
/// or above it near the work area's edges.
pub fn place(anchor: Anchor, size: (f32, f32), scale: f32, work: Rect) -> Rect {
    let w = px(size.0, scale).clamp(1, work.width().max(1));
    let h = px(size.1, scale).clamp(1, work.height().max(1));
    let gap = px(GAP, scale);
    let (left, top) = match anchor {
        Anchor::Caret(c) => {
            let below = c.bottom + gap;
            (
                c.left - px(PAD_X / 2.0, scale),
                if below + h <= work.bottom {
                    below
                } else {
                    c.top - gap - h
                },
            )
        }
        Anchor::Pointer(x, y) => {
            let (right, under) = (x + px(POINTER_DX, scale), y + px(POINTER_DY, scale));
            (
                if right + w <= work.right {
                    right
                } else {
                    x - gap - w
                },
                if under + h <= work.bottom {
                    under
                } else {
                    y - gap - h
                },
            )
        }
    };
    let left = left.clamp(work.left, (work.right - w).max(work.left));
    let top = top.clamp(work.top, (work.bottom - h).max(work.top));
    Rect::from_xywh(left, top, w, h)
}

/// Whether a caret read from a program can be believed: it has a height (a program may keep an empty caret it does not use) and it lies
/// in its window (one left behind where a window used to be is not where the user types).
pub fn caret_believable(caret: Rect, window: Rect) -> bool {
    caret.height() > 0
        && caret.right >= caret.left
        && window.width() > 0
        && window.contains(caret.left, caret.top + caret.height() / 2)
}

pub fn passing_style(ex_style: u32) -> bool {
    const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
    const WS_EX_TOPMOST: u32 = 0x0000_0008;
    ex_style & WS_EX_TOOLWINDOW != 0 && ex_style & WS_EX_TOPMOST != 0
}
/// Whether a window is of a toolkit that a caret request can switch into accessibility mode: Chromium (Chrome, Edge, Electron
/// programs such as VS Code, Teams, Discord: the frame or the web content's window), Firefox and Thunderbird (`MozillaWindowClass`),
/// Qt (`Qt5QWindowIcon`, `Qt6110QWindowIcon`) and Java's AWT and Swing (`SunAwtFrame`).
pub fn wakes_accessibility(class: &str) -> bool {
    class.starts_with("Chrome_WidgetWin_")
        || class == "Chrome_RenderWidgetHostHWND"
        || class.starts_with("Mozilla")
        || (class.starts_with("Qt") && class.contains("QWindow"))
        || class.starts_with("SunAwt")
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENG: isize = 0x0409_0409;
    const RUS: isize = 0x0419_0419;
    const UKR: isize = 0x0422_0422;

    fn at(window: isize, layout: isize) -> Option<Reading> {
        Some(Reading {
            window,
            layout,
            passing: false,
        })
    }

    #[test]
    fn the_first_reading_only_learns_so_nothing_flashes_at_the_start() {
        let mut w = SwitchWatch::new();
        assert_eq!(w.see(0, 2, at(1, RUS)), None);
        assert_eq!(w.see(5_000, 2, at(1, RUS)), None, "nothing changed");
        assert_eq!(
            w.see(5_100, 2, at(1, ENG)),
            Some(ENG),
            "the first real switch shows"
        );
    }

    #[test]
    fn a_switch_in_the_same_window_shows_the_new_layout() {
        let mut w = SwitchWatch::new();
        w.see(0, 3, at(7, ENG));
        assert_eq!(w.see(1_000, 3, at(7, RUS)), Some(RUS));
        assert_eq!(
            w.see(1_100, 3, at(7, RUS)),
            None,
            "shown once, not at every reading"
        );
        assert_eq!(
            w.see(1_200, 3, at(7, UKR)),
            Some(UKR),
            "the next switch at once"
        );
    }

    #[test]
    fn the_keyboard_going_to_a_window_in_another_language_is_not_a_switch() {
        let mut w = SwitchWatch::new();
        w.see(0, 2, at(1, ENG));
        assert_eq!(w.see(1_000, 2, at(2, RUS)), None, "a focus change");
        assert_eq!(w.see(1_100, 2, at(1, ENG)), None, "and back");
    }

    #[test]
    fn a_new_window_taking_up_the_layout_a_moment_late_is_still_the_focus_change() {
        let mut w = SwitchWatch::new();
        w.see(0, 2, at(1, RUS));
        // the keyboard goes to window 2, whose thread takes up RUS only when its activation reaches it
        assert_eq!(w.see(1_000, 2, at(2, ENG)), None);
        assert_eq!(w.see(1_000 + SETTLE_MS - 1, 2, at(2, RUS)), None);
        // after the settling time a change is the user's
        assert_eq!(w.see(1_000 + SETTLE_MS + 500, 2, at(2, ENG)), Some(ENG));
    }

    #[test]
    fn a_pick_up_after_600_ms_shows_nothing() {
        let mut w = SwitchWatch::new();
        w.see(0, 2, at(1, RUS));
        // a busy program gets the keyboard and takes up RUS only 600 ms later
        assert_eq!(w.see(1_000, 2, at(2, ENG)), None);
        assert_eq!(
            w.see(1_600, 2, at(2, RUS)),
            None,
            "the layout of the window before: a late pick-up"
        );
        // the next change is the user's, however soon
        assert_eq!(w.see(1_700, 2, at(2, ENG)), Some(ENG));
    }

    #[test]
    fn only_the_first_change_to_the_layout_before_counts_as_a_pick_up_and_only_for_a_while() {
        let mut w = SwitchWatch::new();
        w.see(0, 3, at(1, RUS));
        w.see(1_000, 3, at(2, ENG));
        assert_eq!(
            w.see(1_600, 3, at(2, UKR)),
            Some(UKR),
            "another layout than the window before had: a switch"
        );
        assert_eq!(
            w.see(1_800, 3, at(2, RUS)),
            Some(RUS),
            "the pick-up is only ever the first change"
        );
        // a window whose layout first changes after the pick-up time: a switch, to any layout
        w.see(5_000, 3, at(3, ENG));
        assert_eq!(w.see(5_000 + PICKUP_MS, 3, at(3, RUS)), Some(RUS));
    }

    #[test]
    fn a_passing_window_or_none_in_front_does_not_break_the_comparison() {
        let mut w = SwitchWatch::new();
        w.see(0, 2, at(1, ENG));
        // Windows' language flyout in front for a moment, then nothing in front, then the window the user types in again
        assert_eq!(
            w.see(
                1_000,
                2,
                Some(Reading {
                    window: 9,
                    layout: RUS,
                    passing: true
                })
            ),
            None
        );
        assert_eq!(w.see(1_100, 2, None), None);
        assert_eq!(w.see(1_200, 2, at(1, RUS)), Some(RUS));
    }

    #[test]
    fn a_layout_added_or_removed_is_learnt_and_one_layout_shows_nothing() {
        let mut w = SwitchWatch::new();
        w.see(0, 1, at(1, ENG));
        assert_eq!(
            w.see(1_000, 2, at(1, RUS)),
            None,
            "the second layout was just added"
        );
        assert_eq!(w.see(2_000, 2, at(1, ENG)), Some(ENG));
        assert_eq!(w.see(3_000, 1, at(1, RUS)), None, "a layout was removed");
        assert_eq!(
            w.see(4_000, 1, at(1, ENG)),
            None,
            "with one layout there is nothing to tell"
        );
    }

    #[test]
    fn the_sign_holds_then_fades_and_goes_at_once_without_animations() {
        assert_eq!(opacity_at(0, true), Some(1.0));
        assert_eq!(opacity_at(HOLD_MS - 1, true), Some(1.0));
        let mid = opacity_at(HOLD_MS + FADE_MS / 2, true).unwrap();
        assert!(mid > 0.0 && mid < 1.0, "{mid}");
        assert!(
            opacity_at(HOLD_MS + FADE_MS - 10, true).unwrap() < mid,
            "it keeps fading"
        );
        assert_eq!(opacity_at(HOLD_MS + FADE_MS, true), None);
        assert_eq!(opacity_at(HOLD_MS - 1, false), Some(1.0));
        assert_eq!(opacity_at(HOLD_MS, false), None);
    }

    #[test]
    fn the_sign_is_as_wide_as_its_name_and_never_narrower_than_two_letters() {
        assert_eq!(size("ENG"), size("RUS"));
        assert!(size("ENG").0 > size("EN").0);
        assert_eq!(size("E"), size("EN"));
        assert_eq!(size("ENG").1, HEIGHT);
    }

    /// A 1920x1080 monitor at 150 % with a 72 px taskbar.
    fn work() -> Rect {
        Rect::new(0, 0, 1920, 1008)
    }

    #[test]
    fn at_a_caret_the_sign_stands_under_it_or_above_it_near_the_bottom() {
        let caret = Rect::from_xywh(400, 300, 2, 30);
        let r = place(Anchor::Caret(caret), (47.0, HEIGHT), 1.5, work());
        assert_eq!((r.width(), r.height()), (71, 39));
        assert_eq!(r.top, 330 + 9, "under the caret with the gap");
        assert_eq!(
            r.left,
            400 - 8,
            "from the caret's left edge, less half the padding: the letters start at the caret"
        );
        let low = Rect::from_xywh(400, 980, 2, 24);
        let r = place(Anchor::Caret(low), (47.0, HEIGHT), 1.5, work());
        assert_eq!(
            r.bottom,
            980 - 9,
            "above the caret when there is no room below"
        );
    }

    #[test]
    fn the_sign_stays_inside_the_work_area() {
        let r = place(
            Anchor::Caret(Rect::from_xywh(1915, 10, 2, 20)),
            (47.0, HEIGHT),
            1.0,
            work(),
        );
        assert_eq!(r.right, 1920);
        let r = place(
            Anchor::Caret(Rect::from_xywh(-50, 10, 2, 20)),
            (47.0, HEIGHT),
            1.0,
            work(),
        );
        assert_eq!(r.left, 0);
        let r = place(
            Anchor::Pointer(5, 5),
            (47.0, HEIGHT),
            1.0,
            Rect::new(0, 0, 30, 20),
        );
        assert!(
            Rect::new(0, 0, 30, 20).covers(&r),
            "a work area smaller than the sign: the sign is cut to it"
        );
    }

    #[test]
    fn at_the_pointer_the_sign_keeps_clear_of_the_arrow() {
        let r = place(Anchor::Pointer(800, 500), (47.0, HEIGHT), 1.0, work());
        assert_eq!((r.left, r.top), (814, 520));
        let r = place(Anchor::Pointer(1910, 1000), (47.0, HEIGHT), 1.0, work());
        assert_eq!(
            r.right,
            1910 - 6,
            "to the left of the pointer at the right edge"
        );
        assert_eq!(r.bottom, 1000 - 6, "above it at the bottom");
    }

    #[test]
    fn an_empty_caret_or_one_outside_its_window_is_not_believed() {
        let win = Rect::new(100, 100, 900, 700);
        assert!(caret_believable(Rect::from_xywh(300, 300, 1, 18), win));
        assert!(
            caret_believable(Rect::from_xywh(300, 300, 0, 18), win),
            "a caret may be zero wide"
        );
        assert!(
            !caret_believable(Rect::from_xywh(300, 300, 1, 0), win),
            "no height"
        );
        assert!(
            !caret_believable(Rect::from_xywh(0, 0, 1, 18), win),
            "outside its window"
        );
        assert!(
            !caret_believable(Rect::from_xywh(300, 300, 1, 18), Rect::new(0, 0, 0, 0)),
            "a window with no size"
        );
    }

    #[test]
    fn toolkits_that_wake_accessibility_are_known_by_their_class() {
        assert!(
            wakes_accessibility("Chrome_WidgetWin_1"),
            "Chrome, Edge, an Electron program's frame"
        );
        assert!(wakes_accessibility("Chrome_WidgetWin_0"));
        assert!(
            wakes_accessibility("Chrome_RenderWidgetHostHWND"),
            "the web content's own window"
        );
        assert!(
            wakes_accessibility("MozillaWindowClass"),
            "Firefox, Thunderbird"
        );
        assert!(wakes_accessibility("Qt5QWindowIcon"));
        assert!(wakes_accessibility("Qt6110QWindowIcon"));
        assert!(wakes_accessibility("SunAwtFrame"), "a Java program");
        assert!(!wakes_accessibility("Notepad"));
        assert!(!wakes_accessibility("Chrome_Something"));
        assert!(!wakes_accessibility("QtSomething"));
        assert!(!wakes_accessibility(""));
    }

    #[test]
    fn only_an_always_on_top_tool_window_is_passing() {
        const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
        const WS_EX_TOPMOST: u32 = 0x0000_0008;
        const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
        const WS_EX_APPWINDOW: u32 = 0x0004_0000;
        assert!(passing_style(WS_EX_TOOLWINDOW | WS_EX_TOPMOST));
        assert!(passing_style(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE
        ));
        assert!(
            !passing_style(WS_EX_TOOLWINDOW),
            "a tool window that is not on top"
        );
        assert!(
            !passing_style(WS_EX_TOPMOST | WS_EX_APPWINDOW),
            "an always-on-top program window"
        );
        assert!(!passing_style(0));
    }
}
