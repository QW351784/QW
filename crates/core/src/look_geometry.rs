//! Size and position rules for the picture preview window (DirectLook): pure calculations in
//! logical pixels. Ported from RustyFiles `rf-app/src/look/geometry.rs` (MIT).

#![forbid(unsafe_code)]

/// A logical-pixel rectangle in work-area coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub w: f32,
    /// Height.
    pub h: f32,
}

/// Snap threshold: a window closer than this share of the work area to an edge sticks to it.
const SNAP: f32 = 0.10;
/// Nearer to one edge than to the other by more than this many pixels: at that edge.
const SIDE: f32 = 24.0;

fn round1(v: f32) -> f32 {
    (v * 10.0).round() / 10.0
}

/// The size the content asks for, kept in aspect ratio and fitted into `ratio` of the work area
/// (never enlarged).
#[must_use]
pub fn fit(preferred: (f32, f32), work: Rect, ratio: f32) -> (f32, f32) {
    let (w, h) = (preferred.0.max(1.0), preferred.1.max(1.0));
    let s = (work.w * ratio / w).min(work.h * ratio / h).min(1.0);
    (round1(w * s), round1(h * s))
}

/// First open: centred in the work area.
#[must_use]
pub fn first_rect(size: (f32, f32), work: Rect) -> Rect {
    clamp(
        Rect {
            x: work.x + (work.w - size.0) / 2.0,
            y: work.y + (work.h - size.1) / 2.0,
            w: size.0,
            h: size.1,
        },
        work,
    )
}

/// While the window goes to a new size: the old centre is kept; when the old window is near an
/// edge (and clearly nearer to it than to the opposite edge) it sticks to that edge; the result
/// is clamped into the work area.
///
/// The "nearer than the opposite edge" rule keeps a centred tall picture (fitted to 80% of the
/// screen, leaving gaps of 10% above and below) from snapping to the top edge on the next file.
#[must_use]
pub fn relocate(old: Rect, new_size: (f32, f32), work: Rect) -> Rect {
    let (w, h) = new_size;
    let (cx, cy) = (old.x + old.w / 2.0, old.y + old.h / 2.0);
    let mut r = Rect {
        x: cx - w / 2.0,
        y: cy - h / 2.0,
        w,
        h,
    };
    let (sx, sy) = (work.w * SNAP, work.h * SNAP);
    let (left, right) = (old.x - work.x, work.x + work.w - (old.x + old.w));
    let (top, bottom) = (old.y - work.y, work.y + work.h - (old.y + old.h));
    if left < sx && left + SIDE < right {
        r.x = work.x;
    } else if right < sx && right + SIDE < left {
        r.x = work.x + work.w - w;
    }
    if top < sy && top + SIDE < bottom {
        r.y = work.y;
    } else if bottom < sy && bottom + SIDE < top {
        r.y = work.y + work.h - h;
    }
    clamp(r, work)
}

/// The outer size a window needs for a client area of `client`, given its outer rectangle
/// `old_outer` and its client size `old_client`: the invisible resize frame around the client
/// area stays as it is (clamped to 0–64 px per axis).
#[must_use]
pub fn outer_for_client(client: (f32, f32), old_outer: Rect, old_client: (f32, f32)) -> (f32, f32) {
    let frame = (
        (old_outer.w - old_client.0).clamp(0.0, 64.0),
        (old_outer.h - old_client.1).clamp(0.0, 64.0),
    );
    (client.0 + frame.0, client.1 + frame.1)
}

fn clamp(mut r: Rect, work: Rect) -> Rect {
    r.x = r.x.min(work.x + work.w - r.w).max(work.x);
    r.y = r.y.min(work.y + work.h - r.h).max(work.y);
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }

    #[test]
    fn the_next_picture_gets_its_client_size_and_the_frame_stays() {
        let old = Rect {
            x: 100.0,
            y: 100.0,
            w: 2064.0,
            h: 307.0,
        };
        assert_eq!(
            outer_for_client((1000.0, 700.0), old, (2048.0, 299.0)),
            (1016.0, 708.0)
        );
        assert_eq!(
            outer_for_client((1000.0, 700.0), old, (2100.0, 320.0)),
            (1000.0, 700.0)
        );
    }

    #[test]
    fn fits_to_80_percent() {
        assert_eq!(
            fit((3840., 2160.), rect(0., 0., 1920., 1040.), 0.8),
            (1479.1, 832.0)
        );
    }

    #[test]
    fn small_stays_small() {
        assert_eq!(
            fit((400., 300.), rect(0., 0., 1920., 1040.), 0.8),
            (400., 300.)
        );
    }

    #[test]
    fn centered_first() {
        assert_eq!(
            first_rect((800., 600.), rect(0., 0., 1920., 1040.)),
            rect(560., 220., 800., 600.)
        );
    }

    #[test]
    fn keeps_center() {
        assert_eq!(
            relocate(
                rect(500., 200., 800., 600.),
                (400., 300.),
                rect(0., 0., 1920., 1040.)
            ),
            rect(700., 350., 400., 300.)
        );
    }

    #[test]
    fn snaps_to_right_edge() {
        let r = relocate(
            rect(1100., 200., 800., 600.),
            (1000., 600.),
            rect(0., 0., 1920., 1040.),
        );
        assert_eq!(r.x + r.w, 1920.);
    }

    #[test]
    fn a_centred_tall_window_stays_centred() {
        let work = rect(0., 0., 1920., 1040.);
        let r = relocate(rect(700., 102., 520., 834.), (700., 834.), work);
        assert_eq!(r, rect(610., 102., 700., 834.));
    }

    #[test]
    fn a_window_put_at_the_top_stays_there() {
        let r = relocate(
            rect(500., 30., 800., 600.),
            (400., 300.),
            rect(0., 0., 1920., 1040.),
        );
        assert_eq!(r.y, 0.);
    }

    #[test]
    fn clamps_inside() {
        let r = relocate(
            rect(1800., 900., 100., 100.),
            (900., 700.),
            rect(0., 0., 1920., 1040.),
        );
        assert!(r.x >= 0. && r.y >= 0. && r.x + r.w <= 1920. && r.y + r.h <= 1040.);
    }
}
