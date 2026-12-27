//! Pure geometry and click-state rules for the screen's bottom corners as
//! click targets (bottom-left Start, bottom-right Show desktop).
//!
//! Ported from RustyFiles `rf-win/src/dock/corners.rs` (MIT). The invisible
//! layered corner windows, window procedure, mouse capture and message
//! forwarding stay in the app.

#![forbid(unsafe_code)]

use crate::dock_layout::{DockEdge, Rect, edge_axes, edge_axes_back, px};

/// A side of the corner's square, logical px.
pub const ZONE: f32 = 6.0;

/// Which corner of the monitor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corner {
    /// Bottom left; on a left or top Dock the end of its edge where Start stands.
    Start,
    /// Bottom right; on a left or top Dock the other end of its edge.
    Desktop,
}

/// Corners are ours only while the Dock has hidden Windows' taskbar (else
/// the taskbar has its own) and no full-screen program is on that monitor.
#[must_use]
pub fn wanted(taskbar_hidden: bool, fullscreen: bool) -> bool {
    taskbar_hidden && !fullscreen
}

/// The corner's square on `monitor` (device px, screen coordinates).
///
/// `scale` is the monitor's DPI scale, not the Dock's size. The corners lie
/// at the two ends of the Dock's edge. A Dock on the right edge keeps the
/// bottom two corners.
#[must_use]
pub fn zone(monitor: Rect, scale: f32, corner: Corner, edge: DockEdge) -> Rect {
    let s = px(ZONE, scale).max(2);
    let edge = if edge == DockEdge::Right {
        DockEdge::Bottom
    } else {
        edge
    };
    let m = edge_axes(monitor, edge);
    let x = match corner {
        Corner::Start => m.left,
        Corner::Desktop => m.right - s,
    };
    edge_axes_back(Rect::from_xywh(x, m.bottom - s, s, s), edge)
}

/// The room between the "Show desktop" strip and the screen's corner: from
/// the end of the right island's glass, which the strip fills, to the
/// monitor's edge, and from the glass's top to the edge the dock stands at.
///
/// `None` when the glass reaches the edge.
#[must_use]
pub fn beside_strip(glass: Rect, monitor: Rect, edge: DockEdge) -> Option<Rect> {
    let (glass, monitor) = (edge_axes(glass, edge), edge_axes(monitor, edge));
    let room = Rect::new(glass.right, glass.top, monitor.right, monitor.bottom);
    (room.width() > 0 && room.height() > 0).then(|| edge_axes_back(room, edge))
}

/// The corners of one monitor that are wanted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Want {
    /// The dock's (its monitor's) id.
    pub mon: u32,
    /// The monitor's screen rectangle.
    pub monitor: Rect,
    /// The monitor's DPI scale.
    pub scale: f32,
    /// The edge the Dock stands at.
    pub edge: DockEdge,
    /// The room beside the "Show desktop" strip ([`beside_strip`]), which
    /// then is the bottom-right corner in place of the small square.
    pub strip: Option<Rect>,
}

/// What the pointer did on a corner's window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pointer {
    /// Left button went down on the square.
    Down,
    /// Left button went up on the square.
    Up,
    /// Pointer left the square (`WM_MOUSELEAVE`).
    Left,
    /// Pointer moved over the square with the left button up.
    Hover,
}

/// The press state after one pointer event: `(pressed, click)`.
///
/// A window that is never active cannot capture the mouse beyond itself, so
/// a release elsewhere never comes here: the press is dropped when the
/// pointer leaves, and again by a move with the button up, so a later drag
/// that ends in the corner is no click.
#[must_use]
pub fn after(pressed: bool, what: Pointer) -> (bool, bool) {
    match what {
        Pointer::Down => (true, false),
        Pointer::Up => (false, pressed),
        Pointer::Left | Pointer::Hover => (false, false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dock_layout::{SIDE_HEIGHT, Widths, islands_with};

    const FULL_HD: Rect = Rect::new(0, 0, 1920, 1080);

    #[test]
    fn corners_only_with_the_taskbar_hidden_and_nothing_full_screen() {
        assert!(wanted(true, false));
        assert!(!wanted(true, true));
        assert!(!wanted(false, false));
        assert!(!wanted(false, true));
    }

    #[test]
    fn each_square_lies_flush_in_its_corner() {
        assert_eq!(
            zone(FULL_HD, 1.0, Corner::Start, DockEdge::Bottom),
            Rect::new(0, 1074, 6, 1080)
        );
        assert_eq!(
            zone(FULL_HD, 1.0, Corner::Desktop, DockEdge::Bottom),
            Rect::new(1914, 1074, 1920, 1080)
        );
        assert_eq!(
            zone(FULL_HD, 1.0, Corner::Start, DockEdge::Left),
            Rect::new(0, 0, 6, 6)
        );
        assert_eq!(
            zone(FULL_HD, 1.0, Corner::Desktop, DockEdge::Left),
            Rect::new(0, 1074, 6, 1080)
        );
        assert_eq!(
            zone(FULL_HD, 1.0, Corner::Start, DockEdge::Top),
            Rect::new(0, 0, 6, 6)
        );
        assert_eq!(
            zone(FULL_HD, 1.0, Corner::Desktop, DockEdge::Top),
            Rect::new(1914, 0, 1920, 6)
        );
        assert_eq!(
            zone(FULL_HD, 1.0, Corner::Start, DockEdge::Right),
            Rect::new(0, 1074, 6, 1080)
        );
        assert_eq!(
            zone(FULL_HD, 1.5, Corner::Start, DockEdge::Bottom),
            Rect::new(0, 1071, 9, 1080)
        );
        assert_eq!(
            zone(FULL_HD, 1.5, Corner::Desktop, DockEdge::Bottom),
            Rect::new(1911, 1071, 1920, 1080)
        );
        let m = Rect::new(-2560, -360, 0, 1080);
        assert_eq!(
            zone(m, 2.0, Corner::Start, DockEdge::Bottom),
            Rect::new(-2560, 1068, -2548, 1080)
        );
        assert_eq!(
            zone(m, 2.0, Corner::Desktop, DockEdge::Bottom),
            Rect::new(-12, 1068, 0, 1080)
        );
        assert_eq!(
            zone(FULL_HD, 0.1, Corner::Start, DockEdge::Bottom).width(),
            2
        );
        assert!(zone(FULL_HD, 1.0, Corner::Start, DockEdge::Bottom).contains(0, 1079));
        assert!(zone(FULL_HD, 1.0, Corner::Desktop, DockEdge::Bottom).contains(1919, 1079));
    }

    #[test]
    fn the_squares_stay_clear_of_the_side_islands_at_every_dock_size() {
        let widths = Widths {
            left: 330.0,
            middle: 600.0,
            right: 280.0,
        };
        for dpi_scale in [1.0, 1.25, 1.5, 2.0] {
            for size in [0.75, 1.0, 1.5] {
                let islands = islands_with(FULL_HD, dpi_scale * size, widths, SIDE_HEIGHT);
                assert!(
                    zone(FULL_HD, dpi_scale, Corner::Start, DockEdge::Bottom).right
                        <= islands.left.left,
                    "{dpi_scale} {size}"
                );
                assert!(
                    zone(FULL_HD, dpi_scale, Corner::Desktop, DockEdge::Bottom).left
                        >= islands.right.right,
                    "{dpi_scale} {size}"
                );
            }
        }
    }

    #[test]
    fn the_room_beside_the_show_desktop_strip_reaches_the_screens_corner() {
        let widths = Widths {
            left: 330.0,
            middle: 600.0,
            right: 280.0,
        };
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let glass = islands_with(FULL_HD, scale, widths, SIDE_HEIGHT).right;
            let room = beside_strip(glass, FULL_HD, DockEdge::Bottom).unwrap();
            assert_eq!(
                room,
                Rect::new(glass.right, glass.top, 1920, 1080),
                "{scale}"
            );
            let square = zone(FULL_HD, scale, Corner::Desktop, DockEdge::Bottom);
            assert!(
                room.contains(square.left, square.top) && room.contains(1919, 1079),
                "{scale}"
            );
        }
        let down_the_side = Rect::new(1876, 700, 1916, 1068);
        assert_eq!(
            beside_strip(down_the_side, FULL_HD, DockEdge::Right),
            Some(Rect::new(1876, 1068, 1920, 1080))
        );
        assert_eq!(
            beside_strip(Rect::new(1600, 1036, 1920, 1080), FULL_HD, DockEdge::Bottom),
            None
        );
    }

    fn clicks(what: &[Pointer]) -> bool {
        what.iter()
            .fold((false, false), |(pressed, _), &w| after(pressed, w))
            .1
    }

    #[test]
    fn a_click_is_a_press_and_a_release_on_the_square() {
        use Pointer::{Down, Hover, Left, Up};
        assert!(clicks(&[Down, Up]));
        assert!(clicks(&[Hover, Down, Up]));
        assert!(!clicks(&[Up]));
        assert!(!clicks(&[Down, Left, Up]));
        assert!(!clicks(&[Down, Hover, Up]));
        assert!(!clicks(&[Down, Up, Up]));
    }
}
