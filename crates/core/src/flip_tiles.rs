//! Video tiles that follow the pointer: mapping the pointer's horizontal position over a tile to
//! a frame step from the first to the last of [`STEPS`] places.
//!
//! Ported from RustyFiles `rf-app/src/flip_tiles.rs` (MIT). GPUI hover entities, thumbnail worker
//! requests and image release stay in the app.

#![forbid(unsafe_code)]
#![expect(
    clippy::cast_possible_truncation,
    reason = "frame step is a small non-negative integer in 0..=120"
)]

use std::time::Duration;

/// The pointer rests this long before anything is opened, so crossing the grid costs nothing.
pub const REST: Duration = Duration::from_millis(140);
/// Places along a video's tile.
pub const STEPS: f32 = 120.0;
/// Height of the progress bar under the picture, logical px.
pub const BAR: f32 = 3.0;

/// Frame step for pointer `x` over a tile starting at `left` with `width`; 0 when not drawn yet.
#[must_use]
pub fn video_step(x: f32, left: f32, width: f32) -> i32 {
    if width <= 0.0 {
        return 0;
    }
    (((x - left) / width).clamp(0.0, 1.0) * STEPS).round() as i32
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{BAR, REST, STEPS, video_step};

    #[test]
    fn a_video_goes_from_edge_to_edge() {
        assert_eq!(video_step(100.0, 100.0, 200.0), 0);
        assert_eq!(video_step(200.0, 100.0, 200.0), (STEPS / 2.0) as i32);
        assert_eq!(video_step(900.0, 100.0, 200.0), STEPS as i32);
        assert_eq!(video_step(150.0, 0.0, 0.0), 0, "not drawn yet");
        assert_eq!(video_step(0.0, 100.0, 200.0), 0, "clamped at the left edge");
        assert_eq!(
            video_step(500.0, 100.0, 200.0),
            STEPS as i32,
            "clamped at the right edge"
        );
    }

    #[test]
    fn timing_and_bar_constants_are_stable() {
        assert_eq!(REST, Duration::from_millis(140));
        assert!((BAR - 3.0).abs() < 1e-6);
        assert!((STEPS - 120.0).abs() < 1e-6);
    }
}
