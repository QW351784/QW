//! Snip overlay pure decisions: where the toolbar and result notice go, what is dimmed and what is
//! left clear, size-label text, what the notice says and offers, how long it stays, and when an
//! unattended overlay ends.
//!
//! Ported from RustyFiles `rf-app/src/snip/plan.rs` (MIT). Monitor geometry comes from
//! [`crate::desktop::geom::Rect`]; screen capture, overlay windows, OCR and timers stay in the app.

#![forbid(unsafe_code)]
#![expect(
    clippy::cast_possible_truncation,
    reason = "device pixel coordinates and UI pixel sizes fit in i32"
)]

use std::path::PathBuf;

use crate::desktop::geom::Rect;

/// A monitor and its DPI scale, as the snip placement code needs it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Monitor {
    /// Monitor bounds in virtual-screen device pixels.
    pub rect: Rect,
    /// DPI scale (1.0 = 100%); non-finite or non-positive values are treated as 1.0.
    pub scale: f32,
}

/// The monitor containing `point`, else the nearest one by distance to its rectangle.
#[must_use]
pub fn nearest_monitor(point: (i32, i32), monitors: &[Monitor]) -> Option<usize> {
    if let Some(i) = monitors
        .iter()
        .position(|m| m.rect.contains(point.0, point.1))
    {
        return Some(i);
    }
    monitors
        .iter()
        .enumerate()
        .min_by_key(|(_, m)| {
            let r = m.rect;
            let dx = if point.0 < r.left {
                i64::from(r.left - point.0)
            } else if point.0 > r.right {
                i64::from(point.0 - r.right)
            } else {
                0
            };
            let dy = if point.1 < r.top {
                i64::from(r.top - point.1)
            } else if point.1 > r.bottom {
                i64::from(point.1 - r.bottom)
            } else {
                0
            };
            dx * dx + dy * dy
        })
        .map(|(i, _)| i)
}

/// The toolbar's size, logical px.
pub const TOOLBAR_W: f32 = 404.0;
/// The toolbar's height, logical px.
pub const TOOLBAR_H: f32 = 52.0;
/// The gap between the top of the monitor and the toolbar, logical px.
pub const TOOLBAR_TOP: f32 = 20.0;

/// The notice's width, logical px.
pub const NOTICE_W: f32 = 440.0;
/// The notice's height, logical px.
pub const NOTICE_H: f32 = 60.0;
/// The gap between the bottom of the work area and the notice, logical px.
pub const NOTICE_BOTTOM: f32 = 96.0;
/// How long the notice stays when nobody points at it, in milliseconds.
pub const NOTICE_MS: u64 = 6_000;

fn scale_of(m: &Monitor) -> f32 {
    if m.scale.is_finite() && m.scale > 0.0 {
        m.scale
    } else {
        1.0
    }
}

/// A rectangle of `logical` size centred on `across` (left to right) and `y` device px from the top.
fn centred(across: &Rect, y: i32, w: f32, h: f32, scale: f32) -> Rect {
    let (dw, dh) = ((w * scale).round() as i32, (h * scale).round() as i32);
    let left = across.left + (across.width() - dw) / 2;
    Rect::new(left, y, left + dw, y + dh)
}

/// The toolbar: centred at the top of the monitor.
#[must_use]
pub fn toolbar_rect(m: &Monitor) -> Rect {
    let s = scale_of(m);
    centred(
        &m.rect,
        m.rect.top + (TOOLBAR_TOP * s).round() as i32,
        TOOLBAR_W,
        TOOLBAR_H,
        s,
    )
}

/// The notice: centred above the bottom of the monitor's work area. A work area that is missing
/// or empty falls back to the monitor; an empty intersection falls back to the monitor too.
#[must_use]
pub fn notice_rect(m: &Monitor, work: &Rect) -> Rect {
    let s = scale_of(m);
    let area = if work.is_empty() {
        m.rect
    } else {
        work.intersect(&m.rect)
    };
    let area = if area.is_empty() { m.rect } else { area };
    let h = (NOTICE_H * s).round() as i32;
    let y = (area.bottom - (NOTICE_BOTTOM * s).round() as i32 - h).max(area.top);
    centred(&area, y, NOTICE_W, NOTICE_H, s)
}

/// The monitor the toolbar goes to: the one under the pointer when the snip began, else the first.
#[must_use]
pub fn toolbar_monitor(pointer: Option<(i32, i32)>, monitors: &[Monitor]) -> usize {
    pointer
        .and_then(|p| nearest_monitor(p, monitors))
        .unwrap_or(0)
}

/// The monitor a finished snip's notice goes to: the one under the middle of the region.
#[must_use]
pub fn notice_monitor(region: &Rect, monitors: &[Monitor]) -> usize {
    let mid = (
        i32::midpoint(region.left, region.right),
        i32::midpoint(region.top, region.bottom),
    );
    nearest_monitor(mid, monitors).unwrap_or(0)
}

/// A rectangle in a window's logical px: (x, y, width, height).
pub type LRect = (f32, f32, f32, f32);

/// The hole (clear part) cut to a window `(0, 0, w, h)`, or `None` when none of it is inside.
#[must_use]
pub fn clip_to(hole: LRect, w: f32, h: f32) -> Option<LRect> {
    let (l, t) = (hole.0.max(0.0), hole.1.max(0.0));
    let (r, b) = ((hole.0 + hole.2).min(w), (hole.1 + hole.3).min(h));
    (r > l && b > t).then_some((l, t, r - l, b - t))
}

/// The dimmed parts of a window of `w` by `h` logical px with the clear `hole` in it: the whole
/// window when there is no hole (or it is outside), else the four strips around it, none empty
/// and none overlapping, so no pixel is darkened twice.
#[must_use]
pub fn dim_strips(w: f32, h: f32, hole: Option<LRect>) -> Vec<LRect> {
    let Some((hx, hy, hw, hh)) = hole.and_then(|r| clip_to(r, w, h)) else {
        return vec![(0.0, 0.0, w, h)];
    };
    let mut v = Vec::with_capacity(4);
    if hy > 0.0 {
        v.push((0.0, 0.0, w, hy));
    }
    if hy + hh < h {
        v.push((0.0, hy + hh, w, h - (hy + hh)));
    }
    if hx > 0.0 {
        v.push((0.0, hy, hx, hh));
    }
    if hx + hw < w {
        v.push((hx + hw, hy, w - (hx + hw), hh));
    }
    v
}

/// What the size label says: "1280 × 720".
#[must_use]
pub fn size_text(w: i32, h: i32) -> String {
    format!("{w} \u{d7} {h}")
}

/// The width of a label of `chars` characters, logical px (the label is sized from this).
#[must_use]
pub fn label_width(chars: usize) -> f32 {
    f32::from(u16::try_from(chars).unwrap_or(u16::MAX)) * 7.6 + 22.0
}

/// The label's height, logical px.
pub const LABEL_H: f32 = 26.0;

/// What became of one snip.
#[derive(Clone, Debug)]
pub struct Outcome {
    /// The picture's size in pixels; `None` when no picture could be made.
    pub size: Option<(u32, u32)>,
    /// Copying to the clipboard: `Ok(())` when it landed there.
    pub copied: Result<(), String>,
    /// The file the snip was saved to without asking (the setting), or why it was not.
    pub saved: Option<Result<PathBuf, String>>,
    /// The PNG is kept so that Save writes the same bytes without making them again.
    pub has_png: bool,
}

/// The first line of the notice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Headline {
    /// Copied to the clipboard.
    Copied,
    /// Copied to the clipboard and saved.
    CopiedAndSaved,
    /// Saved only (the clipboard failed, the file did not).
    SavedOnly,
    /// Could not be copied.
    NotCopied,
    /// The snip failed.
    Failed,
}

/// The headline for a snip outcome: picture failure dominates, then clipboard/save success.
#[must_use]
pub fn headline(o: &Outcome) -> Headline {
    let copied = o.copied.is_ok();
    let saved = matches!(o.saved, Some(Ok(_)));
    match (o.size.is_some(), copied, saved) {
        (false, ..) => Headline::Failed,
        (true, true, true) => Headline::CopiedAndSaved,
        (true, true, false) => Headline::Copied,
        (true, false, true) => Headline::SavedOnly,
        (true, false, false) => Headline::NotCopied,
    }
}

/// Whether the notice offers Save: there is a picture to write and it has not been written.
#[must_use]
pub fn offers_save(o: &Outcome) -> bool {
    o.has_png && !matches!(o.saved, Some(Ok(_)))
}

/// What became of Copy text (OCR on this PC, then clipboard).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextRead {
    /// Reading is in progress.
    Reading,
    /// On the clipboard; the first line is shown.
    Copied {
        /// First recognized text line.
        first_line: String,
    },
    /// The engine found no text in the picture.
    Empty,
    /// Windows has no OCR language here.
    NoLanguage,
    /// OCR failed.
    Failed,
}

/// Whether the notice offers Copy text: there is a picture, and its text has not been read yet
/// (or reading failed and may be tried again).
#[must_use]
pub fn offers_text(o: &Outcome, text: Option<&TextRead>) -> bool {
    o.has_png && text.is_none_or(|t| *t == TextRead::Failed)
}

/// Whether the notice goes away now. It stays while the pointer is on it and while a save is going on.
#[must_use]
pub fn notice_expired(elapsed_ms: u64, hovered: bool, saving: bool) -> bool {
    !hovered && !saving && elapsed_ms >= NOTICE_MS
}

/// An overlay still up after this long is taken away, in milliseconds.
pub const SESSION_MAX_MS: u64 = 120_000;
/// How long the picture may take before the call is treated as stuck, in milliseconds.
pub const CAPTURE_MAX_MS: u64 = 10_000;
/// How long after the overlay appears the foreground window is not judged yet, in milliseconds.
pub const FOREGROUND_GRACE_MS: u64 = 400;

/// Why an overlay that nobody closed is closed anyway.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndReason {
    /// Another program came to the front (Alt+Tab, a call, a lock screen, a pop-up).
    ForegroundChanged,
    /// A monitor was plugged, unplugged or moved.
    DisplaysChanged,
    /// [`SESSION_MAX_MS`] elapsed.
    TimedOut,
}

/// What the running overlay is watched against. Pure: the caller reads the system and feeds values in.
#[derive(Clone, Copy, Debug)]
pub struct SessionWatch {
    /// The window that was in front when the overlay appeared.
    foreground: isize,
    /// True while the tracked foreground window belongs to QW itself.
    baseline_ours: bool,
    /// The screen's shape then.
    screen: [i32; 5],
}

impl SessionWatch {
    /// Starts watching with an external foreground baseline and screen signature.
    #[must_use]
    pub fn new(foreground: isize, screen: [i32; 5]) -> Self {
        Self::new_with_ours(foreground, false, screen)
    }

    /// Starts watching when the initial foreground may belong to QW itself.
    #[must_use]
    pub fn new_with_ours(foreground: isize, ours: bool, screen: [i32; 5]) -> Self {
        Self {
            foreground,
            baseline_ours: ours,
            screen,
        }
    }

    /// Feeds a sample while not dragging; see [`Self::check_drag`].
    #[must_use]
    pub fn check(
        &mut self,
        elapsed_ms: u64,
        foreground_now: isize,
        ours: bool,
        screen_now: [i32; 5],
    ) -> Option<EndReason> {
        self.check_drag(elapsed_ms, foreground_now, ours, false, screen_now)
    }

    /// Feeds one sample: screen change first, then timeout, then foreground handoff. `foreground_now`
    /// 0 means no foreground window at this instant and is ignored; `ours` ignores QW's own windows;
    /// `dragging` adopts foreground handoffs while the user is actively selecting.
    #[must_use]
    pub fn check_drag(
        &mut self,
        elapsed_ms: u64,
        foreground_now: isize,
        ours: bool,
        dragging: bool,
        screen_now: [i32; 5],
    ) -> Option<EndReason> {
        if screen_now != self.screen {
            return Some(EndReason::DisplaysChanged);
        }
        if elapsed_ms >= SESSION_MAX_MS {
            return Some(EndReason::TimedOut);
        }
        if foreground_now == 0 || ours {
            return None;
        }
        if elapsed_ms < FOREGROUND_GRACE_MS || self.baseline_ours || dragging {
            self.foreground = foreground_now;
            self.baseline_ours = false;
            return None;
        }
        (foreground_now != self.foreground).then_some(EndReason::ForegroundChanged)
    }
}

/// Whether a `--snip` process has nothing left to do and ends: nothing is being captured, nothing
/// is being copied or saved, no overlay is up and no notice is showing.
#[must_use]
pub fn nothing_left(capturing: bool, working: usize, session: bool, notice: bool) -> bool {
    !capturing && working == 0 && !session && !notice
}

/// Reads Escape's state at a steady rate and reports each press once. An Escape already down when
/// the overlay appears does not count: it has to be seen up first.
#[derive(Clone, Copy, Debug, Default)]
pub struct EscWatch {
    seen_up: bool,
    was_down: bool,
}

impl EscWatch {
    /// Feeds the current key-down state; returns `true` exactly once per fresh press.
    pub fn feed(&mut self, down: bool) -> bool {
        let pressed = down && self.seen_up && !self.was_down;
        if !down {
            self.seen_up = true;
        }
        self.was_down = down;
        pressed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mon(l: i32, t: i32, r: i32, b: i32, scale: f32) -> Monitor {
        Monitor {
            rect: Rect::new(l, t, r, b),
            scale,
        }
    }

    #[test]
    fn the_toolbar_is_centred_at_the_top_in_device_pixels() {
        let r = toolbar_rect(&mon(0, 0, 1920, 1080, 1.0));
        assert_eq!((r.width(), r.height()), (404, 52));
        assert_eq!(r.left, (1920 - 404) / 2);
        assert_eq!(r.top, 20);
        // 150 %: everything is 1.5 times larger in device pixels, and the gap too.
        let r = toolbar_rect(&mon(-2560, -400, 0, 1040, 1.5));
        assert_eq!((r.width(), r.height()), (606, 78));
        assert_eq!(r.top, -400 + 30);
        assert_eq!(r.left, -2560 + (2560 - 606) / 2);
        assert!(r.right <= 0 && r.left >= -2560);
    }

    #[test]
    fn the_notice_sits_above_the_bottom_of_the_work_area_and_inside_the_monitor() {
        let m = mon(0, 0, 1920, 1080, 1.0);
        let work = Rect::new(0, 0, 1920, 1040);
        let r = notice_rect(&m, &work);
        assert_eq!((r.width(), r.height()), (440, 60));
        assert_eq!(r.bottom, 1040 - 96);
        assert_eq!(r.left, (1920 - 440) / 2);
        assert_eq!(notice_rect(&m, &Rect::default()).bottom, 1080 - 96);
        assert_eq!(
            notice_rect(&m, &Rect::new(5000, 0, 6000, 500)).bottom,
            1080 - 96
        );
        let tiny = mon(0, 0, 800, 120, 1.0);
        assert!(notice_rect(&tiny, &tiny.rect).top >= 0);
    }

    #[test]
    fn a_nonsense_scale_is_one() {
        let r = toolbar_rect(&mon(0, 0, 1000, 500, 0.0));
        assert_eq!(r.width(), 404);
        let r = toolbar_rect(&mon(0, 0, 1000, 500, f32::NAN));
        assert_eq!(r.width(), 404);
    }

    #[test]
    fn the_toolbar_goes_to_the_monitor_under_the_pointer_and_the_notice_to_the_one_with_the_region()
    {
        let ms = [mon(0, 0, 1920, 1080, 1.0), mon(-1440, -560, 0, 2000, 1.5)];
        assert_eq!(toolbar_monitor(Some((100, 100)), &ms), 0);
        assert_eq!(toolbar_monitor(Some((-100, 100)), &ms), 1);
        assert_eq!(toolbar_monitor(None, &ms), 0);
        assert_eq!(
            toolbar_monitor(Some((500, 1500)), &ms),
            0,
            "a gap between monitors is the nearest one's"
        );
        assert_eq!(notice_monitor(&Rect::new(-1000, 0, -800, 100), &ms), 1);
        assert_eq!(notice_monitor(&Rect::new(10, 10, 110, 60), &ms), 0);
        assert_eq!(notice_monitor(&Rect::new(-90, -110, 400, 200), &ms), 0);
        assert_eq!(toolbar_monitor(Some((0, 0)), &[]), 0);
    }

    #[test]
    fn with_no_hole_everything_is_dimmed() {
        assert_eq!(dim_strips(100.0, 50.0, None), vec![(0.0, 0.0, 100.0, 50.0)]);
        assert_eq!(
            dim_strips(100.0, 50.0, Some((200.0, 10.0, 30.0, 30.0))),
            vec![(0.0, 0.0, 100.0, 50.0)]
        );
    }

    fn assert_partition(w: f32, h: f32, hole: LRect) {
        let strips = dim_strips(w, h, Some(hole));
        let clipped = clip_to(hole, w, h);
        let area = |r: &LRect| r.2 * r.3;
        let total: f32 = strips.iter().map(area).sum::<f32>() + clipped.map_or(0.0, |c| area(&c));
        assert!(
            (total - w * h).abs() < 0.01,
            "{strips:?} + {clipped:?} do not make {w}x{h}"
        );
        for (i, a) in strips.iter().enumerate() {
            assert!(a.2 > 0.0 && a.3 > 0.0, "empty strip {a:?}");
            for b in &strips[i + 1..] {
                let (ox, oy) = (
                    (a.0 + a.2).min(b.0 + b.2) - a.0.max(b.0),
                    (a.1 + a.3).min(b.1 + b.3) - a.1.max(b.1),
                );
                assert!(ox <= 0.0 || oy <= 0.0, "{a:?} overlaps {b:?}");
            }
        }
    }

    #[test]
    fn the_four_strips_and_the_hole_make_the_window_exactly() {
        assert_partition(200.0, 100.0, (50.0, 20.0, 80.0, 40.0));
        assert_partition(200.0, 100.0, (0.0, 0.0, 80.0, 40.0));
        assert_partition(200.0, 100.0, (120.0, 60.0, 80.0, 40.0));
        assert_partition(200.0, 100.0, (0.0, 0.0, 200.0, 100.0));
        assert!(
            dim_strips(200.0, 100.0, Some((0.0, 0.0, 200.0, 100.0))).is_empty(),
            "a clear window needs no dim"
        );
        assert_partition(200.0, 100.0, (-40.0, -10.0, 100.0, 50.0));
        let clipped = clip_to((-40.0, -10.0, 100.0, 50.0), 200.0, 100.0);
        assert!(
            matches!(clipped, Some((x, y, w, h)) if x.abs() < 1e-6 && y.abs() < 1e-6 && (w - 60.0).abs() < 1e-6 && (h - 40.0).abs() < 1e-6)
        );
        assert_partition(200.0, 100.0, (150.0, 80.0, 500.0, 500.0));
    }

    #[test]
    fn the_size_label_reads_width_times_height() {
        assert_eq!(size_text(1280, 720), "1280 \u{d7} 720");
        assert!(
            label_width(size_text(1280, 720).chars().count())
                > label_width(size_text(9, 9).chars().count())
        );
    }

    fn outcome(size: bool, copied: bool, saved: Option<bool>, png: bool) -> Outcome {
        Outcome {
            size: size.then_some((10, 10)),
            copied: if copied { Ok(()) } else { Err("busy".into()) },
            saved: saved.map(|ok| {
                if ok {
                    Ok(PathBuf::from("x.png"))
                } else {
                    Err("disk full".into())
                }
            }),
            has_png: png,
        }
    }

    #[test]
    fn the_notice_says_what_became_of_the_snip() {
        assert_eq!(headline(&outcome(true, true, None, true)), Headline::Copied);
        assert_eq!(
            headline(&outcome(true, true, Some(true), true)),
            Headline::CopiedAndSaved
        );
        assert_eq!(
            headline(&outcome(true, true, Some(false), true)),
            Headline::Copied
        );
        assert_eq!(
            headline(&outcome(true, false, Some(true), true)),
            Headline::SavedOnly
        );
        assert_eq!(
            headline(&outcome(true, false, None, true)),
            Headline::NotCopied
        );
        assert_eq!(
            headline(&outcome(false, false, None, false)),
            Headline::Failed
        );
    }

    #[test]
    fn save_is_offered_only_while_there_is_a_picture_not_yet_written() {
        assert!(offers_save(&outcome(true, true, None, true)));
        assert!(offers_save(&outcome(true, false, None, true)));
        assert!(offers_save(&outcome(true, true, Some(false), true)));
        assert!(!offers_save(&outcome(true, true, Some(true), true)));
        assert!(!offers_save(&outcome(false, false, None, false)));
    }

    #[test]
    fn copy_text_is_offered_once_while_there_is_a_picture_and_again_after_a_failure() {
        let o = outcome(true, true, None, true);
        assert!(offers_text(&o, None));
        assert!(!offers_text(&o, Some(&TextRead::Reading)));
        assert!(!offers_text(
            &o,
            Some(&TextRead::Copied {
                first_line: "x".into()
            })
        ));
        assert!(!offers_text(&o, Some(&TextRead::Empty)));
        assert!(!offers_text(&o, Some(&TextRead::NoLanguage)));
        assert!(offers_text(&o, Some(&TextRead::Failed)));
        assert!(!offers_text(&outcome(false, false, None, false), None));
    }

    #[test]
    fn the_notice_stays_while_pointed_at_or_saving_and_goes_after_its_time() {
        assert!(!notice_expired(NOTICE_MS - 1, false, false));
        assert!(notice_expired(NOTICE_MS, false, false));
        assert!(!notice_expired(NOTICE_MS * 10, true, false));
        assert!(!notice_expired(NOTICE_MS * 10, false, true));
    }

    #[test]
    fn an_overlay_nobody_closed_goes_when_another_program_comes_to_the_front_or_the_screen_changes_or_it_is_too_old()
     {
        let screen = [0, 0, 2560, 1440, 1];
        let mut w = SessionWatch::new(0x1000, screen);
        assert_eq!(w.check(60_000, 0x1000, false, screen), None);
        assert_eq!(
            w.check(60_000, 0x2000, false, screen),
            Some(EndReason::ForegroundChanged)
        );
        assert_eq!(w.check(60_000, 0, false, screen), None);
        assert_eq!(w.check(60_000, 0x3000, true, screen), None);
        assert_eq!(
            w.check(1_000, 0x1000, false, [0, 0, 4480, 1440, 2]),
            Some(EndReason::DisplaysChanged)
        );
        assert_eq!(w.check(SESSION_MAX_MS - 1, 0x1000, false, screen), None);
        assert_eq!(
            w.check(SESSION_MAX_MS, 0x1000, false, screen),
            Some(EndReason::TimedOut)
        );
    }

    #[test]
    fn the_foreground_is_not_judged_while_it_is_still_settling() {
        let screen = [0, 0, 1920, 1080, 1];
        let mut w = SessionWatch::new(0x10, screen);
        assert_eq!(w.check(50, 0x20, false, screen), None);
        assert_eq!(w.check(FOREGROUND_GRACE_MS - 1, 0x20, false, screen), None);
        assert_eq!(w.check(FOREGROUND_GRACE_MS, 0x20, false, screen), None);
        assert_eq!(
            w.check(FOREGROUND_GRACE_MS + 10, 0x10, false, screen),
            Some(EndReason::ForegroundChanged)
        );
        let mut w = SessionWatch::new(0x10, screen);
        assert_eq!(
            w.check(10, 0x10, false, [0, 0, 1280, 720, 1]),
            Some(EndReason::DisplaysChanged)
        );
    }

    #[test]
    fn closing_our_panel_or_dragging_does_not_cancel_on_foreground_handoff() {
        let screen = [0, 0, 1920, 1080, 1];
        let mut w = SessionWatch::new_with_ours(0x10, true, screen);
        assert_eq!(
            w.check_drag(FOREGROUND_GRACE_MS + 100, 0x20, false, false, screen),
            None
        );
        assert_eq!(
            w.check_drag(FOREGROUND_GRACE_MS + 200, 0x20, false, false, screen),
            None
        );
        assert_eq!(
            w.check_drag(FOREGROUND_GRACE_MS + 300, 0x30, false, false, screen),
            Some(EndReason::ForegroundChanged)
        );
        let mut d = SessionWatch::new(0x10, screen);
        assert_eq!(
            d.check_drag(FOREGROUND_GRACE_MS + 50, 0x20, false, true, screen),
            None
        );
        assert_eq!(
            d.check_drag(FOREGROUND_GRACE_MS + 100, 0x20, false, false, screen),
            None
        );
    }

    #[test]
    fn a_snip_process_does_not_end_under_work_that_is_still_going() {
        assert!(nothing_left(false, 0, false, false));
        assert!(!nothing_left(true, 0, false, false));
        assert!(!nothing_left(false, 1, false, false));
        assert!(!nothing_left(false, 0, true, false));
        assert!(!nothing_left(false, 0, false, true));
    }

    #[test]
    fn escape_counts_once_per_press_and_never_for_a_key_already_down() {
        let mut e = EscWatch::default();
        assert!(!e.feed(true));
        assert!(!e.feed(true));
        assert!(!e.feed(false));
        assert!(e.feed(true));
        assert!(!e.feed(true));
        assert!(!e.feed(false));
        assert!(e.feed(true));
        let mut idle = EscWatch::default();
        assert!(!idle.feed(false) && !idle.feed(false));
    }
}
