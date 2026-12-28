//! Pure dock-gap geometry and drag pass-through state machine.
//! Transitional Win32 gap windows, hit testing and global mouse polling stay in the Windows application layer.

#![forbid(unsafe_code)]
#![allow(
    missing_docs,
    clippy::cast_sign_loss,
    clippy::cast_possible_truncation,
    reason = "ported upstream pure dock gap rules"
)]
#![allow(
    clippy::cast_possible_wrap,
    reason = "ported upstream dock logic preserves its original algorithms; API awaits Windows app wiring"
)]
use crate::dock_layout::{DockEdge, Rect, edge_axes, edge_axes_back};

/// The room between neighbouring islands of one dock, device px, screen coordinates. `glass`: each island's glass as it is drawn now,
/// in any order. Along the edge a gap is the room between two neighbours; across it, only what both of them cover (the lower island's
/// height), so that a gap beside a tall middle island does not reach over a window that stands above the low side island. Islands
/// that touch or overlap have no gap. Pure.
pub fn between(glass: &[Rect], edge: DockEdge) -> Vec<Rect> {
    let mut along: Vec<Rect> = glass.iter().map(|g| edge_axes(*g, edge)).collect();
    along.sort_by_key(|r| r.left);
    along
        .windows(2)
        .map(|pair| {
            Rect::new(
                pair[0].right,
                pair[0].top.max(pair[1].top),
                pair[1].left,
                pair[0].bottom.min(pair[1].bottom),
            )
        })
        .filter(|r| r.width() > 0 && r.height() > 0)
        .map(|r| edge_axes_back(r, edge))
        .collect()
}

/// The room between the islands and the edge the dock stands at, as one strip, device px, screen coordinates. Along the edge it runs
/// from the first island's glass to the last one's; across it, from where the glass ends to the edge of `area`, the area the islands
/// were placed in: the monitor while the dock has the screen's edge, the work area while Windows' taskbar is there, which the strip
/// then stops at. None when the glass reaches that edge or there is no island. Pure.
pub fn under(glass: &[Rect], area: Rect, edge: DockEdge) -> Option<Rect> {
    let along: Vec<Rect> = glass.iter().map(|g| edge_axes(*g, edge)).collect();
    let (first, last) = (
        along.iter().map(|r| r.left).min()?,
        along.iter().map(|r| r.right).max()?,
    );
    // (from the glass that ends furthest from the edge: the strip stands behind the islands, so it may lie under one that ends nearer)
    let top = along.iter().map(|r| r.bottom).min()?;
    let strip = Rect::new(first, top, last, edge_axes(area, edge).bottom);
    (strip.width() > 0 && strip.height() > 0).then(|| edge_axes_back(strip, edge))
}

/// One gap that is wanted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gap {
    /// The dock's (its monitor's) id.
    pub mon: u32,
    /// Which gap of that dock, counted along the edge from 0; the strip under the dock comes after them.
    pub slot: usize,
    pub rect: Rect,
    /// The dock's island window that is furthest back: the gap's window stands right behind it (0: there is none).
    pub behind: isize,
}

/// What the gaps do about a mouse button that is held (A DRAG GOES THROUGH, in the module's text).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    /// No button is down: the gaps take the pointer.
    Free,
    /// A button is down, first seen with the pointer in a gap: one more look, by which a press on the gap itself has told of itself.
    Wait,
    /// The button went down on a gap: the gaps keep the pointer until it is up, so that the release arrives here too.
    Ours,
    /// The button went down somewhere else (a drag that may come this way): the gaps let the pointer through.
    Through,
}

/// The next state for what a look finds: `down`, a mouse button is held; `pressed_here`, a gap was told of a press since the
/// buttons were last all up; `over_gap`, the pointer is in a gap. WHY THE WAIT: a look can come between a press on a gap and the
/// message that tells the gap of it, and letting the pointer through then would hand the release, and with it the right click, to
/// the desktop. A press with the pointer away from the gaps is nobody's here, and needs no wait. Pure.
pub fn hold_next(was: Hold, down: bool, pressed_here: bool, over_gap: bool) -> Hold {
    match was {
        _ if !down => Hold::Free,
        Hold::Through => Hold::Through,
        _ if pressed_here => Hold::Ours,
        Hold::Ours => Hold::Ours,
        Hold::Free if over_gap => Hold::Wait,
        Hold::Free | Hold::Wait => Hold::Through,
    }
}

pub fn screen_point(lparam: isize, rect: Rect) -> (i32, i32) {
    let x = i32::from((lparam & 0xFFFF) as u16 as i16);
    let y = i32::from(((lparam >> 16) & 0xFFFF) as u16 as i16);
    (rect.left + x, rect.top + y)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dock_layout::{MARGIN_BOTTOM, MIDDLE_HEIGHT, SIDE_HEIGHT, Widths, islands_with, px};

    const FULL_HD: Rect = Rect::new(0, 0, 1920, 1080);

    #[test]
    fn a_gap_lies_between_two_neighbours_and_is_as_high_as_the_lower_one() {
        let left = Rect::new(12, 1028, 342, 1076);
        let middle = Rect::new(660, 1004, 1260, 1076);
        let right = Rect::new(1628, 1028, 1908, 1076);
        let gaps = between(&[left, middle, right], DockEdge::Bottom);
        assert_eq!(
            gaps,
            [
                Rect::new(342, 1028, 660, 1076),
                Rect::new(1260, 1028, 1628, 1076)
            ]
        );
        // the order the islands are given in does not matter
        assert_eq!(between(&[right, left, middle], DockEdge::Bottom), gaps);
    }

    #[test]
    fn a_tall_side_island_that_is_lowered_makes_its_gap_as_low() {
        // side islands as tall as the dock, while the dock is thin: their glass is drawn 24 px lower
        let left = Rect::new(12, 1028, 342, 1076);
        let middle = Rect::new(660, 1004, 1260, 1076);
        assert_eq!(
            between(&[left, middle], DockEdge::Bottom),
            [Rect::new(342, 1028, 660, 1076)]
        );
        let full = Rect::new(12, 1004, 342, 1076);
        assert_eq!(
            between(&[full, middle], DockEdge::Bottom),
            [Rect::new(342, 1004, 660, 1076)]
        );
    }

    #[test]
    fn islands_that_touch_or_stand_alone_have_no_gap() {
        let a = Rect::new(0, 1000, 500, 1076);
        assert!(between(&[], DockEdge::Bottom).is_empty());
        assert!(between(&[a], DockEdge::Bottom).is_empty());
        assert!(
            between(&[a, Rect::new(500, 1000, 900, 1076)], DockEdge::Bottom).is_empty(),
            "touching"
        );
        assert!(
            between(&[a, Rect::new(480, 1000, 900, 1076)], DockEdge::Bottom).is_empty(),
            "overlapping"
        );
        assert!(
            between(&[a, Rect::new(600, 900, 900, 1000)], DockEdge::Bottom).is_empty(),
            "nothing both cover"
        );
    }

    #[test]
    fn on_the_right_edge_the_gaps_lie_between_the_islands_from_top_to_bottom() {
        let top = Rect::new(1868, 12, 1916, 300);
        let middle = Rect::new(1844, 400, 1916, 700);
        let bottom = Rect::new(1868, 800, 1916, 1068);
        assert_eq!(
            between(&[top, middle, bottom], DockEdge::Right),
            [
                Rect::new(1868, 300, 1916, 400),
                Rect::new(1868, 700, 1916, 800)
            ]
        );
    }

    #[test]
    fn the_gaps_of_a_real_layout_touch_the_islands_and_cover_none_of_them() {
        let widths = Widths {
            left: 330.0,
            middle: 600.0,
            right: 280.0,
        };
        for unit in [0.85, 1.0, 1.25, 1.5, 2.0] {
            for side in [SIDE_HEIGHT, MIDDLE_HEIGHT] {
                let i = islands_with(FULL_HD, unit, widths, side);
                let gaps = between(&[i.left, i.middle, i.right], DockEdge::Bottom);
                assert_eq!(gaps.len(), 2, "{unit} {side}");
                assert_eq!(
                    (gaps[0].left, gaps[0].right),
                    (i.left.right, i.middle.left),
                    "{unit} {side}"
                );
                assert_eq!(
                    (gaps[1].left, gaps[1].right),
                    (i.middle.right, i.right.left),
                    "{unit} {side}"
                );
                for g in &gaps {
                    assert_eq!(
                        (g.top, g.bottom),
                        (
                            i.left.top.max(i.middle.top),
                            i.left.bottom.min(i.middle.bottom)
                        ),
                        "{unit} {side}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_strip_under_the_dock_runs_from_the_first_glass_to_the_last_and_down_to_the_edge() {
        let left = Rect::new(12, 1028, 342, 1076);
        let middle = Rect::new(660, 1004, 1260, 1076);
        let right = Rect::new(1628, 1028, 1908, 1076);
        assert_eq!(
            under(&[left, middle, right], FULL_HD, DockEdge::Bottom),
            Some(Rect::new(12, 1076, 1908, 1080))
        );
        assert_eq!(
            under(&[right, left, middle], FULL_HD, DockEdge::Bottom),
            Some(Rect::new(12, 1076, 1908, 1080)),
            "in any order"
        );
        // one island alone has its strip too
        assert_eq!(
            under(&[middle], FULL_HD, DockEdge::Bottom),
            Some(Rect::new(660, 1076, 1260, 1080))
        );
        // on the right edge the strip stands between the glass and the screen's right edge
        let (top, mid, bottom) = (
            Rect::new(1868, 12, 1916, 300),
            Rect::new(1844, 400, 1916, 700),
            Rect::new(1868, 800, 1916, 1068),
        );
        assert_eq!(
            under(&[top, mid, bottom], FULL_HD, DockEdge::Right),
            Some(Rect::new(1916, 12, 1920, 1068))
        );
        // (issue 1996: on the left edge the strip stands between the glass and the screen's left edge, and the gaps between the islands)
        let (a, b, c) = (
            Rect::new(4, 12, 52, 300),
            Rect::new(4, 400, 76, 700),
            Rect::new(4, 800, 52, 1068),
        );
        assert_eq!(
            between(&[a, b, c], DockEdge::Left),
            [Rect::new(4, 300, 52, 400), Rect::new(4, 700, 52, 800)]
        );
        assert_eq!(
            under(&[a, b, c], FULL_HD, DockEdge::Left),
            Some(Rect::new(0, 12, 4, 1068))
        );
        // (and on the top edge the strip stands between the glass and the screen's top edge)
        let (l, m, r) = (
            Rect::new(12, 4, 342, 52),
            Rect::new(660, 4, 1260, 76),
            Rect::new(1628, 4, 1908, 52),
        );
        assert_eq!(
            between(&[l, m, r], DockEdge::Top),
            [Rect::new(342, 4, 660, 52), Rect::new(1260, 4, 1628, 52)]
        );
        assert_eq!(
            under(&[l, m, r], FULL_HD, DockEdge::Top),
            Some(Rect::new(12, 0, 1908, 4))
        );
    }

    #[test]
    fn the_strip_stops_at_the_taskbar_and_is_not_there_without_room() {
        // Windows' taskbar is there: the islands were placed in the work area and float above it
        let work = Rect::new(0, 0, 1920, 1032);
        let (left, middle) = (
            Rect::new(12, 980, 342, 1028),
            Rect::new(660, 956, 1260, 1028),
        );
        assert_eq!(
            under(&[left, middle], work, DockEdge::Bottom),
            Some(Rect::new(12, 1028, 1260, 1032))
        );
        assert_eq!(under(&[], FULL_HD, DockEdge::Bottom), None);
        assert_eq!(
            under(&[Rect::new(12, 1032, 342, 1080)], FULL_HD, DockEdge::Bottom),
            None,
            "the glass reaches the edge"
        );
        assert_eq!(
            under(&[Rect::new(12, 1040, 342, 1088)], FULL_HD, DockEdge::Bottom),
            None,
            "the glass is past the edge"
        );
    }

    #[test]
    fn the_strip_of_a_real_layout_closes_the_room_under_the_islands_and_the_gaps() {
        let widths = Widths {
            left: 330.0,
            middle: 600.0,
            right: 280.0,
        };
        for unit in [0.85, 1.0, 1.25, 1.5, 2.0] {
            for side in [SIDE_HEIGHT, MIDDLE_HEIGHT] {
                let i = islands_with(FULL_HD, unit, widths, side);
                let glass = [i.left, i.middle, i.right];
                let strip = under(&glass, FULL_HD, DockEdge::Bottom).expect("a strip");
                assert_eq!(
                    strip,
                    Rect::new(i.left.left, i.middle.bottom, i.right.right, FULL_HD.bottom),
                    "{unit} {side}"
                );
                assert_eq!(strip.height(), px(MARGIN_BOTTOM, unit), "{unit} {side}");
                for g in between(&glass, DockEdge::Bottom) {
                    assert_eq!(
                        g.bottom, strip.top,
                        "nothing is left open between a gap and the strip: {unit} {side}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_button_held_from_elsewhere_lets_the_pointer_through_and_one_pressed_on_a_gap_does_not() {
        use Hold::*;
        // a drag that began elsewhere: through at the first look, for as long as the button is held, and taken again after
        assert_eq!(hold_next(Free, true, false, false), Through);
        assert_eq!(hold_next(Through, true, false, true), Through);
        assert_eq!(hold_next(Through, false, false, true), Free);
        // a press on a gap that the gap has told of: the gaps stay, whatever the pointer does, until the button is up
        assert_eq!(hold_next(Free, true, true, true), Ours);
        assert_eq!(hold_next(Ours, true, true, false), Ours);
        assert_eq!(hold_next(Ours, false, false, false), Free);
        // a look that comes before the gap was told: it waits one look, and the press is known by the next
        assert_eq!(hold_next(Free, true, false, true), Wait);
        assert_eq!(hold_next(Wait, true, true, true), Ours);
        // ... and a drag that reached a gap before the first look is let through at the second
        assert_eq!(hold_next(Wait, true, false, true), Through);
        assert_eq!(hold_next(Wait, false, false, true), Free);
        // nothing held: nothing changes
        assert_eq!(hold_next(Free, false, false, true), Free);
    }

    #[test]
    fn a_click_is_told_in_screen_coordinates() {
        let rect = Rect::new(342, 1028, 660, 1076);
        let lparam = |x: i16, y: i16| ((y as u16 as isize) << 16) | (x as u16 as isize);
        assert_eq!(screen_point(lparam(0, 0), rect), (342, 1028));
        assert_eq!(screen_point(lparam(100, 20), rect), (442, 1048));
        // a monitor left of and above the primary one
        assert_eq!(
            screen_point(lparam(5, 7), Rect::new(-2000, -300, -1800, -252)),
            (-1995, -293)
        );
        // (a pointer that is captured can be told outside the window: the halves are signed)
        assert_eq!(screen_point(lparam(-3, -2), rect), (339, 1026));
    }
}
