//! Pure dock backdrop geometry and rendering: visibility decisions, band rectangles, wipe clips, morph frames and solid BGRA pixels.
//! DWM/HyperGlass windows, z-order APIs and right-click callback hosting stay in the Windows application layer.

#![forbid(unsafe_code)]
#![allow(
    dead_code,
    reason = "ported pure logic awaits Windows application wiring"
)]
#![allow(
    missing_docs,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::too_many_arguments,
    reason = "ported upstream pure dock backdrop rules"
)]
#![allow(
    clippy::cast_possible_wrap,
    clippy::field_reassign_with_default,
    clippy::fn_params_excessive_bools,
    clippy::similar_names,
    clippy::type_complexity,
    reason = "ported upstream dock logic preserves its original algorithms; API awaits Windows app wiring"
)]
use crate::dock_layout::{DockEdge, Rect};

/// Per-island glass effect adjustments (`clip_rect` window-local, `rim_edges` LTRB 0..=1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassEffects {
    /// Optional clip rectangle `[x, y, w, h]`.
    pub clip_rect: Option<[f32; 4]>,
    /// Rim intensity `[left, top, right, bottom]`.
    pub rim_edges: [f32; 4],
}

impl Default for GlassEffects {
    fn default() -> Self {
        Self {
            clip_rect: None,
            rim_edges: [1.0; 4],
        }
    }
}

/// Visual style of the backdrop behind the Dock when a window is maximised.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    /// Liquid HyperGlass bar stretching from the middle island's bordered capsule to fill the entire reserved band borderlessly.
    MergeBar,
    /// Borderless GPU frosted blur via `rf_win::glass` (with a layered fallback when glass is disabled or unavailable).
    Blur,
    /// Near-opaque seamless bar matching the theme with smooth hardware fade.
    Solid,
}

impl Style {
    fn surface_kind(self, use_glass: bool) -> SurfaceKind {
        match self {
            Self::MergeBar | Self::Blur if use_glass => SurfaceKind::Glass,
            _ => SurfaceKind::Layered,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SurfaceKind {
    Glass,
    Layered,
}

/// Desired backdrop strip on one monitor for one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spec {
    pub mon: u32,
    pub rect: Rect,
    pub edge: DockEdge,
    pub style: Style,
    pub dark: bool,
    /// Whether HyperGlass should be used for [`Style::MergeBar`] and [`Style::Blur`] (false when "Solid background" is on).
    pub use_glass: bool,
    /// Local shape `[x, y, w, h]` inside `rect` (device px).
    pub shape: [f32; 4],
    /// Corner radius in device px.
    pub radius_px: f32,
    /// Per-edge rim intensity `[left, top, right, bottom]` in `0.0..=1.0` for GPU glass backdrops.
    pub rim_edges: [f32; 4],
    /// Overall opacity `0.0..=1.0` (shader opacity for GPU glass backdrops, hardware layered alpha for [`Style::Solid`] and fallback).
    pub alpha: f32,
    /// Optional RustyFiles theme RGB `(fill_rgb, border_rgb)` for [`Style::Solid`] (None: default system dark/light gradient).
    pub solid_theme: Option<(u32, u32)>,
    /// Lowest Dock island HWND on this monitor, so the backdrop sits strictly behind all islands while remaining above maximised windows.
    pub behind_hwnd: isize,
}

/// Pure decision: whether the backdrop should be active on a monitor right now. Auto hide alone does not stop it. The bar stands
/// while the dock is up and goes while the dock is tucked away (issue 2508).
/// With `always` on ("Always one bar", issue 984), `maximized` is ignored so the bar stays merged even without a maximised window
/// while still hiding in full screen and while tucked.
/// With `hide_maximized` on the taskbar behaviour of TranslucentTB's dynamic modes is kept on the dock's band: the islands alone are
/// the translucent look over the desktop, and the full-width bar is there (opaque, the islands too) while a window is maximised,
/// whatever `always` says.
pub fn wanted(
    reserve: bool,
    fullscreen: bool,
    tucked: bool,
    maximized: bool,
    always: bool,
    hide_maximized: bool,
) -> bool {
    reserve
        && !fullscreen
        && !tucked
        && if hide_maximized {
            maximized
        } else {
            always || maximized
        }
}

/// Whether the one Dock ("Tek ada") stands: it is a look at rest, so it stands while the dock is up, whatever the work area or a
/// maximised window is, and hides only with the dock (a full-screen program, auto hide).
pub fn wanted_unified(fullscreen: bool, tucked: bool) -> bool {
    !fullscreen && !tucked
}

/// Smooth S-curve cubic ease-in-out (`0.0..=1.0` -> `0.0..=1.0`).
#[inline]
pub fn ease_in_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

/// A strip of the monitor's edge narrower than this is no room for a dock. As the Windows shell the work area of a dock that keeps no
/// room (auto-hide) is the monitor less one pixel (`shellhost::workarea`): the bar was then one pixel high, and the islands that leave
/// their glass to it stood over a maximised window with no background.
const LEAST_BAND: i32 = 8;

/// Pure geometry: screen rectangle (device px) of the reserved band on `monitor`.
pub fn band_rect(monitor: Rect, work: Rect, edge: DockEdge, fallback_thickness: i32) -> Rect {
    match edge {
        DockEdge::Bottom => {
            if work.bottom <= monitor.bottom - LEAST_BAND && work.bottom > monitor.top {
                Rect::new(monitor.left, work.bottom, monitor.right, monitor.bottom)
            } else {
                let t = fallback_thickness.clamp(1, monitor.height().max(1));
                Rect::new(
                    monitor.left,
                    monitor.bottom - t,
                    monitor.right,
                    monitor.bottom,
                )
            }
        }
        DockEdge::Top => {
            if work.top >= monitor.top + LEAST_BAND && work.top < monitor.bottom {
                Rect::new(monitor.left, monitor.top, monitor.right, work.top)
            } else {
                let t = fallback_thickness.clamp(1, monitor.height().max(1));
                Rect::new(monitor.left, monitor.top, monitor.right, monitor.top + t)
            }
        }
        DockEdge::Right => {
            if work.right <= monitor.right - LEAST_BAND && work.right > monitor.left {
                Rect::new(work.right, monitor.top, monitor.right, monitor.bottom)
            } else {
                let t = fallback_thickness.clamp(1, monitor.width().max(1));
                Rect::new(
                    monitor.right - t,
                    monitor.top,
                    monitor.right,
                    monitor.bottom,
                )
            }
        }
        DockEdge::Left => {
            if work.left >= monitor.left + LEAST_BAND && work.left < monitor.right {
                Rect::new(monitor.left, monitor.top, work.left, monitor.bottom)
            } else {
                let t = fallback_thickness.clamp(1, monitor.width().max(1));
                Rect::new(monitor.left, monitor.top, monitor.left + t, monitor.bottom)
            }
        }
    }
}

/// Bounding union of non-empty rectangles (screen coordinates).
pub fn union_rects(rects: &[Rect]) -> Option<Rect> {
    let mut iter = rects
        .iter()
        .copied()
        .filter(|r| r.width() > 0 && r.height() > 0);
    let first = iter.next()?;
    Some(iter.fold(first, |acc, r| {
        Rect::new(
            acc.left.min(r.left),
            acc.top.min(r.top),
            acc.right.max(r.right),
            acc.bottom.max(r.bottom),
        )
    }))
}

/// Pure progressive pixel-by-pixel clip rectangles `(left_clip, middle_clip, right_clip)` for [`Style::MergeBar`]:
/// as the expanding borderless glass bar (`bar_ltrb` in screen px) sweeps outward across the left and right islands, each island's own
/// glass is clipped away ONLY on the portion already covered by the bar — leaving the uncovered portion 100% intact until the bar wave
/// actually reaches it! Returns window-local `[x0, y0, x1, y1]` (or `None` when unclipped; `[0,0,0,0]` when completely covered).
pub fn progressive_wipe_clips(
    active: bool,
    bar_ltrb: [f32; 4],
    left_win: Option<Rect>,
    middle_win: Option<Rect>,
    right_win: Option<Rect>,
    edge: DockEdge,
) -> (Option<[f32; 4]>, Option<[f32; 4]>, Option<[f32; 4]>) {
    if !active {
        return (None, None, None);
    }
    // Middle island sits inside the starting rectangle of the bar: cleanly clipped once active
    let mid_clip = middle_win.map(|_| [0.0; 4]);

    let left_clip = left_win.and_then(|w| match edge {
        DockEdge::Bottom | DockEdge::Top => {
            let bar_l = bar_ltrb[0];
            if bar_l >= w.right as f32 {
                None
            } else if bar_l <= w.left as f32 {
                Some([0.0; 4])
            } else {
                Some([
                    0.0,
                    0.0,
                    (bar_l - w.left as f32).max(0.0),
                    w.height().max(0) as f32,
                ])
            }
        }
        DockEdge::Right | DockEdge::Left => {
            let bar_t = bar_ltrb[1];
            if bar_t >= w.bottom as f32 {
                None
            } else if bar_t <= w.top as f32 {
                Some([0.0; 4])
            } else {
                Some([
                    0.0,
                    0.0,
                    w.width().max(0) as f32,
                    (bar_t - w.top as f32).max(0.0),
                ])
            }
        }
    });

    let right_clip = right_win.and_then(|w| match edge {
        DockEdge::Bottom | DockEdge::Top => {
            let bar_r = bar_ltrb[2];
            if bar_r <= w.left as f32 {
                None
            } else if bar_r >= w.right as f32 {
                Some([0.0; 4])
            } else {
                Some([
                    (bar_r - w.left as f32).max(0.0),
                    0.0,
                    w.width().max(0) as f32,
                    w.height().max(0) as f32,
                ])
            }
        }
        DockEdge::Right | DockEdge::Left => {
            let bar_b = bar_ltrb[3];
            if bar_b <= w.top as f32 {
                None
            } else if bar_b >= w.bottom as f32 {
                Some([0.0; 4])
            } else {
                Some([
                    0.0,
                    (bar_b - w.top as f32).max(0.0),
                    w.width().max(0) as f32,
                    w.height().max(0) as f32,
                ])
            }
        }
    });

    (left_clip, mid_clip, right_clip)
}

/// Pure per-island [`GlassEffects`] `(left, middle, right)` for [`Style::MergePill`]:
/// * Hides the middle island's own glass once active (the identical rounded, bordered pill behind it stretches outward seamlessly).
/// * Smoothly dissolves the left and right islands' facing inner borders (`rim_edges`) as the stretching pill approaches so their
///   edges never clash or double-up.
/// * Progressively clips each side island's glass from its inner edge to its exact outer glass edge in lockstep with the pill's
///   rounded front, clearing it completely once the pill reaches the island's outer edge.
pub fn pill_wipe_effects(
    active: bool,
    bar_ltrb: [f32; 4],
    radius_px: f32,
    left: Option<(Rect, Rect)>,
    middle_win: Option<Rect>,
    right: Option<(Rect, Rect)>,
    edge: DockEdge,
) -> (GlassEffects, GlassEffects, GlassEffects) {
    if !active {
        return (
            GlassEffects::default(),
            GlassEffects::default(),
            GlassEffects::default(),
        );
    }

    let mut mid_fx = GlassEffects::default();
    mid_fx.clip_rect = middle_win.map(|_| [0.0; 4]);

    let fade_dist = (radius_px * 2.0).max(32.0);

    let mut left_fx = GlassEffects::default();
    if let Some((g, w)) = left {
        let (bar_edge, g_outer, g_inner, w_origin, inner_rim_idx) = match edge {
            DockEdge::Bottom | DockEdge::Top => (
                bar_ltrb[0],
                g.left as f32,
                g.right as f32,
                w.left as f32,
                2usize,
            ),
            DockEdge::Right | DockEdge::Left => (
                bar_ltrb[1],
                g.top as f32,
                g.bottom as f32,
                w.top as f32,
                3usize,
            ),
        };
        left_fx.rim_edges[inner_rim_idx] = ((bar_edge - g_inner) / fade_dist).clamp(0.0, 1.0);
        let span = (g_inner - g_outer).max(1.0);
        let u = ((bar_edge - g_outer) / span).clamp(0.0, 1.0);
        let cut = bar_edge + radius_px.max(0.0).min(span * 0.5) * u;
        left_fx.clip_rect = if bar_edge <= g_outer + 0.5 || cut <= g_outer {
            Some([0.0; 4])
        } else if cut >= g_inner {
            None
        } else {
            let extent = (cut - w_origin).max(0.0);
            Some(match edge {
                DockEdge::Bottom | DockEdge::Top => [0.0, 0.0, extent, w.height().max(0) as f32],
                DockEdge::Right | DockEdge::Left => [0.0, 0.0, w.width().max(0) as f32, extent],
            })
        };
    }

    let mut right_fx = GlassEffects::default();
    if let Some((g, w)) = right {
        let (bar_edge, g_inner, g_outer, w_origin, inner_rim_idx) = match edge {
            DockEdge::Bottom | DockEdge::Top => (
                bar_ltrb[2],
                g.left as f32,
                g.right as f32,
                w.left as f32,
                0usize,
            ),
            DockEdge::Right | DockEdge::Left => (
                bar_ltrb[3],
                g.top as f32,
                g.bottom as f32,
                w.top as f32,
                1usize,
            ),
        };
        right_fx.rim_edges[inner_rim_idx] = ((g_inner - bar_edge) / fade_dist).clamp(0.0, 1.0);
        let span = (g_outer - g_inner).max(1.0);
        let u = ((g_outer - bar_edge) / span).clamp(0.0, 1.0);
        let cut = bar_edge - radius_px.max(0.0).min(span * 0.5) * u;
        right_fx.clip_rect = if bar_edge >= g_outer - 0.5 || cut >= g_outer {
            Some([0.0; 4])
        } else if cut <= g_inner {
            None
        } else {
            let start = (cut - w_origin).max(0.0);
            Some(match edge {
                DockEdge::Bottom | DockEdge::Top => [
                    start,
                    0.0,
                    w.width().max(0) as f32,
                    w.height().max(0) as f32,
                ],
                DockEdge::Right | DockEdge::Left => [
                    0.0,
                    start,
                    w.width().max(0) as f32,
                    w.height().max(0) as f32,
                ],
            })
        };
    }

    (left_fx, mid_fx, right_fx)
}

/// Per-island `blur_under` weights `(left, middle, right)` in `0.0..=1.0` for [`Style::Blur`] (issue 1065).
///
/// The Blur backdrop expands outward from the middle island (and retracts back into it):
/// * `middle` sits over the bar from the start, so its weight tracks `alpha` (`0.0..=1.0`).
/// * `left` and `right` stay at `0.0` until `bar_ltrb` (screen device px) sweeps across their
///   along-edge glass span, blending smoothly `0.0 -> 1.0` proportional to `(overlap / span) * alpha`
///   (and unwinding symmetrically on retract).
pub fn blur_under_weights(
    bar_ltrb: [f32; 4],
    alpha: f32,
    left: Option<Rect>,
    right: Option<Rect>,
    edge: DockEdge,
) -> (f32, f32, f32) {
    let a = if alpha.is_finite() {
        alpha.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if a <= 0.0 {
        return (0.0, 0.0, 0.0);
    }
    let overlap_frac = |rect: Rect| -> f32 {
        let (bar_min, bar_max, isl_min, isl_max) = match edge {
            DockEdge::Bottom | DockEdge::Top => (
                bar_ltrb[0],
                bar_ltrb[2],
                rect.left as f32,
                rect.right as f32,
            ),
            DockEdge::Right | DockEdge::Left => (
                bar_ltrb[1],
                bar_ltrb[3],
                rect.top as f32,
                rect.bottom as f32,
            ),
        };
        let span = isl_max - isl_min;
        if !bar_min.is_finite() || !bar_max.is_finite() || span <= 0.0 {
            return 0.0;
        }
        let overlap = (bar_max.min(isl_max) - bar_min.max(isl_min)).max(0.0);
        (overlap / span).clamp(0.0, 1.0)
    };
    let lw = left.map_or(0.0, |r| overlap_frac(r) * a);
    let rw = right.map_or(0.0, |r| overlap_frac(r) * a);
    (lw, a, rw)
}

/// Pure morph geometry for one frame of [`Style::MergeBar`]:
/// returns `(screen_rect_as_f32 [left, top, right, bottom], corner_radius_px)` interpolated smoothly with an S-curve from `start`
/// (middle island's glass) to `end` (the full-width bar).
pub fn morph_rect(
    start: Rect,
    end: Rect,
    start_radius: f32,
    end_radius: f32,
    t: f32,
) -> ([f32; 4], f32) {
    let e = ease_in_out_cubic(t);
    let lerp = |a: f32, b: f32| a + (b - a) * e;
    let l = lerp(start.left as f32, end.left as f32);
    let top = lerp(start.top as f32, end.top as f32);
    let r = lerp(start.right as f32, end.right as f32);
    let b = lerp(start.bottom as f32, end.bottom as f32);
    let rad = lerp(start_radius, end_radius).max(0.0);
    ([l, top, r, b], rad)
}

#[inline]
fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let u = ((x - a) / (b - a)).clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

/// Pure full-band liquid stretch frame for [`Style::MergeBar`]:
/// starts at the middle island's exact rounded, bordered glass (`start`, `start_radius`, `rim_edges = [1; 4]`), stretches smoothly
/// outward until the rounded ends exit past the screen edges (`band`), expands vertically to the exact top and bottom pixels of
/// `band` (zero gaps), and smoothly dissolves all 4 borders and corner radius to `0.0` at `t = 1.0`.
pub fn merge_bar_frame(
    start: Rect,
    band: Rect,
    start_radius: f32,
    edge: DockEdge,
    t: f32,
) -> ([f32; 4], f32, [f32; 4]) {
    let t = t.clamp(0.0, 1.0);
    let r0 = start_radius.max(0.0);
    if t <= 0.0 {
        return (
            [
                start.left as f32,
                start.top as f32,
                start.right as f32,
                start.bottom as f32,
            ],
            r0,
            [1.0; 4],
        );
    }
    if t >= 1.0 {
        return (
            [
                band.left as f32,
                band.top as f32,
                band.right as f32,
                band.bottom as f32,
            ],
            0.0,
            [0.0; 4],
        );
    }
    let e = ease_in_out_cubic(t);
    let v_e = ease_in_out_cubic(((t - 0.12) / 0.80).clamp(0.0, 1.0));
    let lerp = |a: f32, b: f32, u: f32| a + (b - a) * u;
    let overshoot = r0.max(24.0) * 1.4;
    let exit_span = (overshoot + r0.max(1.0)).max(1.0);
    let cross_rim = 1.0 - smoothstep(0.25, 0.92, t);

    match edge {
        DockEdge::Bottom | DockEdge::Top => {
            let raw_l = lerp(start.left as f32, band.left as f32 - overshoot, e);
            let raw_r = lerp(start.right as f32, band.right as f32 + overshoot, e);
            let l = raw_l.clamp(band.left as f32, band.right as f32);
            let r = raw_r.clamp(band.left as f32, band.right as f32);
            let top = lerp(start.top as f32, band.top as f32, v_e)
                .clamp(band.top as f32, band.bottom as f32);
            let bottom = lerp(start.bottom as f32, band.bottom as f32, v_e)
                .clamp(band.top as f32, band.bottom as f32);

            let l_rem = ((raw_l - (band.left as f32 - overshoot)) / exit_span).clamp(0.0, 1.0);
            let r_rem = (((band.right as f32 + overshoot) - raw_r) / exit_span).clamp(0.0, 1.0);
            let radius = r0 * l_rem.max(r_rem);
            let rim = [
                smoothstep(0.0, 1.0, l_rem),
                cross_rim,
                smoothstep(0.0, 1.0, r_rem),
                cross_rim,
            ];
            ([l, top, r, bottom], radius, rim)
        }
        DockEdge::Right | DockEdge::Left => {
            let raw_t = lerp(start.top as f32, band.top as f32 - overshoot, e);
            let raw_b = lerp(start.bottom as f32, band.bottom as f32 + overshoot, e);
            let top = raw_t.clamp(band.top as f32, band.bottom as f32);
            let bottom = raw_b.clamp(band.top as f32, band.bottom as f32);
            let l = lerp(start.left as f32, band.left as f32, v_e)
                .clamp(band.left as f32, band.right as f32);
            let r = lerp(start.right as f32, band.right as f32, v_e)
                .clamp(band.left as f32, band.right as f32);

            let t_rem = ((raw_t - (band.top as f32 - overshoot)) / exit_span).clamp(0.0, 1.0);
            let b_rem = (((band.bottom as f32 + overshoot) - raw_b) / exit_span).clamp(0.0, 1.0);
            let radius = r0 * t_rem.max(b_rem);
            let rim = [
                cross_rim,
                smoothstep(0.0, 1.0, t_rem),
                cross_rim,
                smoothstep(0.0, 1.0, b_rem),
            ];
            ([l, top, r, bottom], radius, rim)
        }
    }
}

/// Pure unified-island frame for the "Tek ada" style: from the middle island's own pill out to `pill`, the bounding rectangle of the
/// three islands' glasses. Unlike [`merge_bar_frame`] nothing is dissolved: this is still an island (its rim all round, its corner
/// radius), only one wide enough to hold the three.
pub fn unified_frame(start: Rect, pill: Rect, radius: f32, t: f32) -> ([f32; 4], f32, [f32; 4]) {
    let r = radius.max(0.0);
    let (ltrb, rad) = morph_rect(start, pill, r, r, t.clamp(0.0, 1.0));
    (ltrb, rad, [1.0; 4])
}

/// Converts a screen-space `[left, top, right, bottom]` rectangle into window-local `[x, y, w, h]` relative to `win`.
pub fn to_local_shape(screen_ltrb: [f32; 4], win: Rect) -> [f32; 4] {
    let x = (screen_ltrb[0] - win.left as f32).max(0.0);
    let y = (screen_ltrb[1] - win.top as f32).max(0.0);
    let w = (screen_ltrb[2] - screen_ltrb[0]).max(0.0);
    let h = (screen_ltrb[3] - screen_ltrb[1]).max(0.0);
    [x, y, w, h]
}

#[inline]
fn premul_bgra(r: u8, g: u8, b: u8, a: u8) -> u32 {
    let af = u32::from(a);
    let pr = (u32::from(r) * af + 127) / 255;
    let pg = (u32::from(g) * af + 127) / 255;
    let pb = (u32::from(b) * af + 127) / 255;
    (af << 24) | (pr << 16) | (pg << 8) | pb
}

#[inline]
fn lerp_u8(a: u8, b: u8, num: usize, den: usize) -> u8 {
    if den == 0 {
        return a;
    }
    let a = i32::from(a);
    let b = i32::from(b);
    (a + ((b - a) * num as i32) / den as i32).clamp(0, 255) as u8
}

/// Pure pixel renderer for [`Style::Solid`] (painted once at full opacity; borderless seamless gradient from the inner edge out,
/// or RustyFiles theme fill with a 1 px hairline inner border when `solid_theme` is `Some((fill_rgb, border_rgb))`).
pub fn render_solid_pixels(width: usize, height: usize, edge: DockEdge, dark: bool) -> Vec<u32> {
    render_solid_pixels_themed(width, height, edge, dark, None)
}

pub fn render_solid_pixels_themed(
    width: usize,
    height: usize,
    edge: DockEdge,
    dark: bool,
    solid_theme: Option<(u32, u32)>,
) -> Vec<u32> {
    if width == 0 || height == 0 {
        return Vec::new();
    }
    if let Some((fill_rgb, border_rgb)) = solid_theme {
        let fill = premul_bgra(
            ((fill_rgb >> 16) & 0xFF) as u8,
            ((fill_rgb >> 8) & 0xFF) as u8,
            (fill_rgb & 0xFF) as u8,
            255,
        );
        let border = premul_bgra(
            ((border_rgb >> 16) & 0xFF) as u8,
            ((border_rgb >> 8) & 0xFF) as u8,
            (border_rgb & 0xFF) as u8,
            255,
        );
        let mut pixels = vec![fill; width * height];
        match edge {
            DockEdge::Bottom => pixels[0..width].fill(border),
            DockEdge::Top => {
                // (the hairline is the LAST row on the top edge: the band's inner edge, facing the desktop)
                let last = (height - 1) * width;
                pixels[last..last + width].fill(border);
            }
            DockEdge::Right => {
                for y in 0..height {
                    pixels[y * width] = border;
                }
            }
            DockEdge::Left => {
                let at = width.saturating_sub(1);
                for y in 0..height {
                    pixels[y * width + at] = border;
                }
            }
        }
        return pixels;
    }
    let (start, end) = if dark {
        ((18, 19, 24, 255), (14, 15, 19, 255))
    } else {
        ((243, 244, 247, 255), (236, 238, 242, 255))
    };
    let mut pixels = vec![0u32; width * height];
    match edge {
        DockEdge::Bottom => {
            let den = height.saturating_sub(1);
            for y in 0..height {
                let px = premul_bgra(
                    lerp_u8(start.0, end.0, y, den),
                    lerp_u8(start.1, end.1, y, den),
                    lerp_u8(start.2, end.2, y, den),
                    lerp_u8(start.3, end.3, y, den),
                );
                pixels[y * width..(y + 1) * width].fill(px);
            }
        }
        DockEdge::Top => {
            // (the inner edge is the band's last row here: the gradient runs outwards from it, as on the bottom)
            let den = height.saturating_sub(1);
            for y in 0..height {
                let t = den.saturating_sub(y);
                let px = premul_bgra(
                    lerp_u8(start.0, end.0, t, den),
                    lerp_u8(start.1, end.1, t, den),
                    lerp_u8(start.2, end.2, t, den),
                    lerp_u8(start.3, end.3, t, den),
                );
                pixels[y * width..(y + 1) * width].fill(px);
            }
        }
        DockEdge::Right => {
            let den = width.saturating_sub(1);
            let mut row_colors = vec![0u32; width];
            for (x, slot) in row_colors.iter_mut().enumerate() {
                *slot = premul_bgra(
                    lerp_u8(start.0, end.0, x, den),
                    lerp_u8(start.1, end.1, x, den),
                    lerp_u8(start.2, end.2, x, den),
                    lerp_u8(start.3, end.3, x, den),
                );
            }
            for y in 0..height {
                pixels[y * width..(y + 1) * width].copy_from_slice(&row_colors);
            }
        }
        DockEdge::Left => {
            // (the inner edge is the band's last column here, as the top edge's last row)
            let den = width.saturating_sub(1);
            for y in 0..height {
                for x in 0..width {
                    let t = den.saturating_sub(x);
                    pixels[y * width + x] = premul_bgra(
                        lerp_u8(start.0, end.0, t, den),
                        lerp_u8(start.1, end.1, t, den),
                        lerp_u8(start.2, end.2, t, den),
                        lerp_u8(start.3, end.3, t, den),
                    );
                }
            }
        }
    }
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;

    const MON: Rect = Rect::new(0, 0, 2560, 1440);

    #[test]
    fn wanted_requires_reserve_visible_and_maximized() {
        assert!(wanted(true, false, false, true, false, false));
        // the unified Dock needs no reserved band and no maximised window: it stands while the dock is up
        assert!(wanted_unified(false, false));
        assert!(!wanted_unified(true, false));
        assert!(!wanted_unified(false, true));
        assert!(!wanted_unified(true, true));
        assert!(!wanted(false, false, false, true, false, false));
        assert!(!wanted(true, true, false, true, false, false));
        assert!(!wanted(true, false, true, true, false, false));
        assert!(!wanted(true, false, false, false, false, false));
        // Always one bar stays merged while the dock is up with auto hide on. It goes only while tucked or in full screen.
        assert!(wanted(true, false, false, false, true, false));
        assert!(!wanted(false, false, false, false, true, false));
        assert!(!wanted(true, true, false, false, true, false));
        assert!(!wanted(true, false, true, false, true, false));
        // The islands alone without a maximised window while that switch is on. The bar with one. Still gone in full screen and
        // while tucked.
        assert!(!wanted(true, false, false, false, false, true));
        assert!(!wanted(true, false, false, false, true, true));
        assert!(wanted(true, false, false, true, false, true));
        assert!(wanted(true, false, false, true, true, true));
        assert!(!wanted(false, false, false, true, false, true));
        assert!(!wanted(true, true, false, true, true, true));
        assert!(!wanted(true, false, true, true, true, true));
    }

    #[test]
    fn progressive_wipe_clips_islands_pixel_by_pixel_as_bar_sweeps() {
        let lw = Rect::new(10, 1380, 310, 1440);
        let mw = Rect::new(900, 1380, 1660, 1440);
        let rw = Rect::new(2250, 1380, 2550, 1440);

        // Before bar reaches left or right: left & right completely unclipped
        let (lc, mc, rc) = progressive_wipe_clips(
            true,
            [500.0, 1380.0, 2000.0, 1440.0],
            Some(lw),
            Some(mw),
            Some(rw),
            DockEdge::Bottom,
        );
        assert_eq!(lc, None);
        assert_eq!(mc, Some([0.0; 4]));
        assert_eq!(rc, None);

        // Halfway through left (bar_l = 210 -> 200 px left of left_win remains visible) and right (bar_r = 2350 -> x0=100..300 remains visible)
        let (lc, _, rc) = progressive_wipe_clips(
            true,
            [210.0, 1380.0, 2350.0, 1440.0],
            Some(lw),
            Some(mw),
            Some(rw),
            DockEdge::Bottom,
        );
        assert_eq!(lc, Some([0.0, 0.0, 200.0, 60.0]));
        assert_eq!(rc, Some([100.0, 0.0, 300.0, 60.0]));

        // Fully covered: both clipped to empty
        let (lc, _, rc) = progressive_wipe_clips(
            true,
            [0.0, 1380.0, 2560.0, 1440.0],
            Some(lw),
            Some(mw),
            Some(rw),
            DockEdge::Bottom,
        );
        assert_eq!(lc, Some([0.0; 4]));
        assert_eq!(rc, Some([0.0; 4]));
    }

    #[test]
    fn a_themed_solid_bar_is_the_theme_fill_with_a_hairline_on_its_inner_edge() {
        let (fill, border) = (0x202020, 0x404040);
        let px = render_solid_pixels_themed(8, 4, DockEdge::Bottom, true, Some((fill, border)));
        assert!(
            px[..8]
                .iter()
                .all(|&p| p == premul_bgra(0x40, 0x40, 0x40, 255)),
            "the top row is the border"
        );
        assert!(
            px[8..]
                .iter()
                .all(|&p| p == premul_bgra(0x20, 0x20, 0x20, 255)),
            "the rest is the fill"
        );
        let px = render_solid_pixels_themed(8, 4, DockEdge::Right, true, Some((fill, border)));
        assert!(
            (0..4).all(|y| px[y * 8] == premul_bgra(0x40, 0x40, 0x40, 255)
                && px[y * 8 + 1] == premul_bgra(0x20, 0x20, 0x20, 255))
        );
        assert_eq!(
            render_solid_pixels_themed(8, 4, DockEdge::Bottom, true, None),
            render_solid_pixels(8, 4, DockEdge::Bottom, true)
        );
        // (issue 1996: the top edge's hairline is its last row — the band's inner edge, facing the desktop — and the left
        // edge's its last column, the mirrors of the bottom and right cases)
        let px = render_solid_pixels_themed(8, 4, DockEdge::Top, true, Some((fill, border)));
        assert!(
            px[24..]
                .iter()
                .all(|&p| p == premul_bgra(0x40, 0x40, 0x40, 255)),
            "top: the last row is the border"
        );
        assert!(
            px[..24]
                .iter()
                .all(|&p| p == premul_bgra(0x20, 0x20, 0x20, 255)),
            "top: the rest is the fill"
        );
        let px = render_solid_pixels_themed(8, 4, DockEdge::Left, true, Some((fill, border)));
        assert!(
            (0..4).all(|y| px[y * 8 + 7] == premul_bgra(0x40, 0x40, 0x40, 255)
                && px[y * 8 + 6] == premul_bgra(0x20, 0x20, 0x20, 255)),
            "left: the last column is the border"
        );
    }

    #[test]
    fn solid_pixels_are_valid_premultiplied_bgra() {
        for edge in [
            DockEdge::Bottom,
            DockEdge::Right,
            DockEdge::Left,
            DockEdge::Top,
        ] {
            for dark in [true, false] {
                let pixels = render_solid_pixels(16, 12, edge, dark);
                assert_eq!(pixels.len(), 16 * 12);
                let expected_start = if dark {
                    premul_bgra(18, 19, 24, 255)
                } else {
                    premul_bgra(243, 244, 247, 255)
                };
                match edge {
                    DockEdge::Bottom => assert!(pixels[..16].iter().all(|&p| p == expected_start)),
                    DockEdge::Right => assert!((0..12).all(|y| pixels[y * 16] == expected_start)),
                    // (the mirrored starts: the last row on the top edge, the last column on the left — issue 1996)
                    DockEdge::Top => assert!(
                        pixels[pixels.len() - 16..]
                            .iter()
                            .all(|&p| p == expected_start)
                    ),
                    DockEdge::Left => {
                        assert!((0..12).all(|y| pixels[y * 16 + 15] == expected_start));
                    }
                }
                for &p in &pixels {
                    let a = (p >> 24) & 0xff;
                    let r = (p >> 16) & 0xff;
                    let g = (p >> 8) & 0xff;
                    let b = p & 0xff;
                    assert!(r <= a && g <= a && b <= a);
                }
            }
        }
    }

    #[test]
    fn pill_wipe_dissolves_facing_inner_rims_and_clips_at_exact_outer_edges() {
        let lg = Rect::new(12, 1388, 312, 1436);
        let lw = Rect::new(8, 1384, 316, 1440);
        let mw = Rect::new(896, 1360, 1664, 1440);
        let rg = Rect::new(2248, 1388, 2548, 1436);
        let rw = Rect::new(2244, 1384, 2552, 1440);

        // Far from sides: middle clipped, sides keep full rims and no clip
        let (l, m, r) = pill_wipe_effects(
            true,
            [900.0, 1364.0, 1660.0, 1436.0],
            24.0,
            Some((lg, lw)),
            Some(mw),
            Some((rg, rw)),
            DockEdge::Bottom,
        );
        assert_eq!(m.clip_rect, Some([0.0; 4]));
        assert_eq!(l.rim_edges, [1.0; 4]);
        assert_eq!(l.clip_rect, None);
        assert_eq!(r.rim_edges, [1.0; 4]);
        assert_eq!(r.clip_rect, None);

        // Approaching halfway through fade distance (24 px before contact): facing inner rims fade to 0.5 while outer rims stay 1.0
        let (l, _, r) = pill_wipe_effects(
            true,
            [336.0, 1364.0, 2224.0, 1436.0],
            24.0,
            Some((lg, lw)),
            Some(mw),
            Some((rg, rw)),
            DockEdge::Bottom,
        );
        assert!((l.rim_edges[2] - 0.5).abs() < 0.01);
        assert_eq!(l.rim_edges[0], 1.0);
        assert!((r.rim_edges[0] - 0.5).abs() < 0.01);
        assert_eq!(r.rim_edges[2], 1.0);
        assert_eq!(l.clip_rect, None);
        assert_eq!(r.clip_rect, None);

        // Sweeping across sides: facing inner rims are 0.0 and progressive clip narrows each island
        let (l, _, r) = pill_wipe_effects(
            true,
            [162.0, 1364.0, 2398.0, 1436.0],
            24.0,
            Some((lg, lw)),
            Some(mw),
            Some((rg, rw)),
            DockEdge::Bottom,
        );
        assert_eq!(l.rim_edges[2], 0.0);
        assert_eq!(r.rim_edges[0], 0.0);
        assert!(
            l.clip_rect
                .is_some_and(|c| c[2] > 0.0 && c[2] < lw.width() as f32)
        );
        assert!(
            r.clip_rect
                .is_some_and(|c| c[0] > 0.0 && c[0] < rw.width() as f32)
        );

        // Settled at exact outer glass edges (even though lw.left < lg.left): both side islands completely wiped
        let (l, _, r) = pill_wipe_effects(
            true,
            [12.0, 1364.0, 2548.0, 1436.0],
            24.0,
            Some((lg, lw)),
            Some(mw),
            Some((rg, rw)),
            DockEdge::Bottom,
        );
        assert_eq!(l.clip_rect, Some([0.0; 4]));
        assert_eq!(r.clip_rect, Some([0.0; 4]));
    }

    #[test]
    fn merge_bar_frame_starts_as_bordered_middle_and_ends_gapless_borderless() {
        let band = Rect::new(0, 1360, 2560, 1440);
        let mid = Rect::new(900, 1364, 1660, 1436);

        // t = 0: exact middle island glass with full rounded corners and all 4 borders intact
        let (rect0, rad0, rim0) = merge_bar_frame(mid, band, 24.0, DockEdge::Bottom, 0.0);
        assert_eq!(rect0, [900.0, 1364.0, 1660.0, 1436.0]);
        assert!((rad0 - 24.0).abs() < 0.01);
        assert_eq!(rim0, [1.0; 4]);

        // Mid-sweep: left/right ends stay rounded with visible side rims while expanding outward
        let (rect_mid, rad_mid, rim_mid) = merge_bar_frame(mid, band, 24.0, DockEdge::Bottom, 0.5);
        assert!(rect_mid[0] < 900.0 && rect_mid[2] > 1660.0);
        assert!((rad_mid - 24.0).abs() < 0.01);
        assert_eq!(rim_mid[0], 1.0);
        assert_eq!(rim_mid[2], 1.0);
        assert!(rim_mid[1] > 0.0 && rim_mid[1] < 1.0);

        // t = 1: fills band edge-to-edge and pixel-0 to last-pixel with zero radius and zero borders
        let (rect1, rad1, rim1) = merge_bar_frame(mid, band, 24.0, DockEdge::Bottom, 1.0);
        assert_eq!(rect1, [0.0, 1360.0, 2560.0, 1440.0]);
        assert_eq!(rad1, 0.0);
        assert_eq!(rim1, [0.0; 4]);

        // Right-edge vertical dock symmetry
        let rband = Rect::new(2480, 0, 2560, 1440);
        let rmid = Rect::new(2484, 500, 2556, 940);
        let (rr1, rrad1, rrim1) = merge_bar_frame(rmid, rband, 24.0, DockEdge::Right, 1.0);
        assert_eq!(rr1, [2480.0, 0.0, 2560.0, 1440.0]);
        assert_eq!(rrad1, 0.0);
        assert_eq!(rrim1, [0.0; 4]);
    }

    #[test]
    fn unified_frame_starts_at_the_middle_island_and_ends_as_one_bordered_pill() {
        let mid = Rect::new(900, 1364, 1660, 1436);
        let pill = Rect::new(12, 1364, 2548, 1436);

        // t = 0: exactly the middle island, as it is drawn today
        let (rect0, rad0, rim0) = unified_frame(mid, pill, 24.0, 0.0);
        assert_eq!(rect0, [900.0, 1364.0, 1660.0, 1436.0]);
        assert!((rad0 - 24.0).abs() < 0.01);
        assert_eq!(rim0, [1.0; 4]);

        // halfway: one glass growing over the gaps, still an island: its radius and all four rims stay
        let (rect_mid, rad_mid, rim_mid) = unified_frame(mid, pill, 24.0, 0.5);
        assert!(rect_mid[0] < 900.0 && rect_mid[0] > 12.0);
        assert!(rect_mid[2] > 1660.0 && rect_mid[2] < 2548.0);
        assert_eq!(
            (rect_mid[1], rect_mid[3]),
            (1364.0, 1436.0),
            "its height never changes"
        );
        assert!((rad_mid - 24.0).abs() < 0.01);
        assert_eq!(rim_mid, [1.0; 4]);

        // t = 1: exactly the bounding rectangle of the three islands, still rounded and bordered
        let (rect1, rad1, rim1) = unified_frame(mid, pill, 24.0, 1.0);
        assert_eq!(rect1, [12.0, 1364.0, 2548.0, 1436.0]);
        assert_eq!(rad1, 24.0);
        assert_eq!(rim1, [1.0; 4]);
    }

    #[test]
    fn the_unified_pill_is_the_bounding_box_of_the_islands() {
        let l = Rect::new(10, 1392, 310, 1440);
        let m = Rect::new(900, 1368, 1660, 1440);
        let r = Rect::new(2250, 1392, 2550, 1440);
        // the tallest island sets the top, the outer edges the ends: nothing is squeezed or moved
        assert_eq!(
            union_rects(&[l, m, r]),
            Some(Rect::new(10, 1368, 2550, 1440))
        );
        assert_eq!(union_rects(&[l]), Some(l));
        assert_eq!(union_rects(&[]), None);
        // a zero-size rectangle (an island that is not drawn) adds nothing
        assert_eq!(
            union_rects(&[l, Rect::new(500, 1400, 500, 1440), r]),
            Some(Rect::new(10, 1392, 2550, 1440))
        );
        // a taller side island is followed too
        let tall = Rect::new(2250, 1368, 2550, 1440);
        assert_eq!(
            union_rects(&[l, m, tall]),
            Some(Rect::new(10, 1368, 2550, 1440))
        );
    }

    #[test]
    fn a_work_area_less_one_pixel_keeps_no_room_and_the_bar_has_its_own_height() {
        let one = |l, t, r, b| Rect::new(MON.left + l, MON.top + t, MON.right - r, MON.bottom - b);
        assert_eq!(
            band_rect(MON, one(0, 0, 0, 1), DockEdge::Bottom, 48),
            Rect::new(0, 1392, 2560, 1440)
        );
        assert_eq!(
            band_rect(MON, one(0, 1, 0, 0), DockEdge::Top, 48),
            Rect::new(0, 0, 2560, 48)
        );
        assert_eq!(
            band_rect(MON, one(0, 0, 1, 0), DockEdge::Right, 48),
            Rect::new(2512, 0, 2560, 1440)
        );
        assert_eq!(
            band_rect(MON, one(1, 0, 0, 0), DockEdge::Left, 48),
            Rect::new(0, 0, 48, 1440)
        );
        // room that is kept is taken as it is
        assert_eq!(
            band_rect(MON, one(0, 0, 0, 40), DockEdge::Bottom, 48),
            Rect::new(0, 1400, 2560, 1440)
        );
    }

    #[test]
    fn band_rect_handles_bottom_and_right_edges() {
        assert_eq!(
            band_rect(MON, Rect::new(0, 0, 2560, 1380), DockEdge::Bottom, 80),
            Rect::new(0, 1380, 2560, 1440)
        );
        assert_eq!(
            band_rect(MON, Rect::new(0, 0, 2480, 1440), DockEdge::Right, 60),
            Rect::new(2480, 0, 2560, 1440)
        );
    }

    #[test]
    fn blur_under_weights_tracks_alpha_for_middle_and_sweep_overlap_for_sides() {
        let lg = Rect::new(12, 1388, 312, 1436);
        let rg = Rect::new(2248, 1388, 2548, 1436);

        // alpha == 0: all weights stay 0 even under full coverage
        assert_eq!(
            blur_under_weights(
                [0.0, 1360.0, 2560.0, 1440.0],
                0.0,
                Some(lg),
                Some(rg),
                DockEdge::Bottom
            ),
            (0.0, 0.0, 0.0)
        );

        // Middle-only: bar has not reached either side island yet
        let (lw, mw, rw) = blur_under_weights(
            [900.0, 1364.0, 1660.0, 1436.0],
            0.75,
            Some(lg),
            Some(rg),
            DockEdge::Bottom,
        );
        assert_eq!(lw, 0.0);
        assert!((mw - 0.75).abs() < 1e-6);
        assert_eq!(rw, 0.0);

        // Partial overlap + partial alpha: left 50% covered (0.5 * 0.8 = 0.4), right 25% covered (0.25 * 0.8 = 0.2)
        let (lw, mw, rw) = blur_under_weights(
            [162.0, 1364.0, 2323.0, 1436.0],
            0.8,
            Some(lg),
            Some(rg),
            DockEdge::Bottom,
        );
        assert!((lw - 0.4).abs() < 1e-5);
        assert!((mw - 0.8).abs() < 1e-5);
        assert!((rw - 0.2).abs() < 1e-5);

        // Full coverage: all three reach alpha (and 1.0 at full alpha)
        assert_eq!(
            blur_under_weights(
                [0.0, 1360.0, 2560.0, 1440.0],
                1.0,
                Some(lg),
                Some(rg),
                DockEdge::Bottom
            ),
            (1.0, 1.0, 1.0)
        );
        let (lw, mw, rw) = blur_under_weights(
            [0.0, 1360.0, 2560.0, 1440.0],
            0.6,
            Some(lg),
            Some(rg),
            DockEdge::Bottom,
        );
        assert!((lw - 0.6).abs() < 1e-5);
        assert!((mw - 0.6).abs() < 1e-5);
        assert!((rw - 0.6).abs() < 1e-5);
    }

    #[test]
    fn blur_under_weights_supports_right_edge_and_monotonic_morph_sweep() {
        let band = Rect::new(2480, 0, 2560, 1440);
        let top_isl = Rect::new(2484, 20, 2556, 220);
        let mid_isl = Rect::new(2484, 520, 2556, 920);
        let bot_isl = Rect::new(2484, 1220, 2556, 1420);

        // Direct Right-edge overlap check: top 50% covered, bottom 75% covered, alpha = 0.5
        let (tw, mw, bw) = blur_under_weights(
            [2480.0, 120.0, 2560.0, 1370.0],
            0.5,
            Some(top_isl),
            Some(bot_isl),
            DockEdge::Right,
        );
        assert!((tw - 0.25).abs() < 1e-5);
        assert!((mw - 0.5).abs() < 1e-5);
        assert!((bw - 0.375).abs() < 1e-5);

        // Monotonic 0..=100 sweep using morph_rect & smoothstep
        let mut prev = (0.0f32, 0.0f32, 0.0f32);
        for step in 0..=100 {
            let t = step as f32 / 100.0;
            let (bar, _) = morph_rect(mid_isl, band, 24.0, 0.0, t);
            let alpha = smoothstep(0.0, 0.35, t);
            let cur = blur_under_weights(bar, alpha, Some(top_isl), Some(bot_isl), DockEdge::Right);
            assert!(cur.0 >= prev.0 - 1e-6 && cur.0 <= cur.1 + 1e-6 && cur.0 <= 1.0);
            assert!(cur.1 >= prev.1 - 1e-6 && cur.1 <= 1.0);
            assert!(cur.2 >= prev.2 - 1e-6 && cur.2 <= cur.1 + 1e-6 && cur.2 <= 1.0);
            if step == 0 {
                assert_eq!(cur, (0.0, 0.0, 0.0));
            }
            if step == 100 {
                assert_eq!(cur, (1.0, 1.0, 1.0));
            }
            prev = cur;
        }
    }

    #[test]
    fn blur_under_weights_handles_missing_and_degenerate_inputs() {
        let bar = [0.0, 1360.0, 2560.0, 1440.0];
        let lg = Rect::new(12, 1388, 312, 1436);
        let rg = Rect::new(2248, 1388, 2548, 1436);

        // Missing side islands
        assert_eq!(
            blur_under_weights(bar, 0.5, None, None, DockEdge::Bottom),
            (0.0, 0.5, 0.0)
        );

        // Empty and inverted side rects
        let empty = Rect::new(100, 1380, 100, 1440);
        let inverted = Rect::new(300, 1380, 100, 1440);
        assert_eq!(
            blur_under_weights(bar, 1.0, Some(empty), Some(inverted), DockEdge::Bottom),
            (0.0, 1.0, 0.0)
        );

        // Zero-width and inverted bar
        assert_eq!(
            blur_under_weights(
                [100.0, 1360.0, 100.0, 1440.0],
                1.0,
                Some(lg),
                Some(rg),
                DockEdge::Bottom
            ),
            (0.0, 1.0, 0.0)
        );
        assert_eq!(
            blur_under_weights(
                [300.0, 1360.0, 50.0, 1440.0],
                1.0,
                Some(lg),
                Some(rg),
                DockEdge::Bottom
            ),
            (0.0, 1.0, 0.0)
        );

        // Out-of-range and non-finite alpha
        assert_eq!(
            blur_under_weights(bar, -0.5, Some(lg), Some(rg), DockEdge::Bottom),
            (0.0, 0.0, 0.0)
        );
        assert_eq!(
            blur_under_weights(bar, 2.5, Some(lg), Some(rg), DockEdge::Bottom),
            (1.0, 1.0, 1.0)
        );
        assert_eq!(
            blur_under_weights(bar, f32::NAN, Some(lg), Some(rg), DockEdge::Bottom),
            (0.0, 0.0, 0.0)
        );
        assert_eq!(
            blur_under_weights(bar, f32::INFINITY, Some(lg), Some(rg), DockEdge::Bottom),
            (0.0, 0.0, 0.0)
        );
        assert_eq!(
            blur_under_weights(bar, f32::NEG_INFINITY, Some(lg), Some(rg), DockEdge::Bottom),
            (0.0, 0.0, 0.0)
        );

        // Non-finite bar_ltrb coordinates
        assert_eq!(
            blur_under_weights(
                [f32::NAN, 1360.0, 2560.0, 1440.0],
                0.8,
                Some(lg),
                Some(rg),
                DockEdge::Bottom
            ),
            (0.0, 0.8, 0.0)
        );
        assert_eq!(
            blur_under_weights(
                [0.0, 1360.0, f32::INFINITY, 1440.0],
                0.8,
                Some(lg),
                Some(rg),
                DockEdge::Bottom
            ),
            (0.0, 0.8, 0.0)
        );
        assert_eq!(
            blur_under_weights(
                [2480.0, f32::NEG_INFINITY, 2560.0, 1440.0],
                0.8,
                Some(lg),
                Some(rg),
                DockEdge::Right
            ),
            (0.0, 0.8, 0.0)
        );
    }
}
