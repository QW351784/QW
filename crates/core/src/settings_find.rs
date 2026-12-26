//! Timing and opacity of the pulse that marks a setting's row after a search result is clicked.
//!
//! Ported from RustyFiles `rf-app/src/settings_find.rs` (MIT).

#![forbid(unsafe_code)]

use std::time::Duration;

/// How many times the picked row pulses.
pub const FIND_PULSES: u32 = 3;
/// Duration of one pulse, in milliseconds.
pub const FIND_PULSE_MS: u64 = 650;
/// How long the row stays steadily marked when animations are off.
pub const FIND_STEADY_MS: u64 = 1500;
/// Peak accent tint of the row.
pub const FIND_PEAK: f32 = 0.30;

/// How long the mark lasts: all pulses plus a small tail, or one steady mark when animations are off.
pub fn find_mark_for(animated: bool) -> Duration {
    Duration::from_millis(if animated {
        FIND_PULSE_MS * u64::from(FIND_PULSES) + 50
    } else {
        FIND_STEADY_MS
    })
}

/// Accent-wash strength at `t` (0..1) of the whole run: [`FIND_PULSES`] `sin²` waves, smooth at
/// both ends, zero before the start and from the end on.
pub fn pulse_opacity(t: f32) -> f32 {
    if !(0.0..1.0).contains(&t) {
        return 0.0;
    }
    let phase = (t * FIND_PULSES as f32).fract();
    FIND_PEAK * (std::f32::consts::PI * phase).sin().powi(2)
}

#[cfg(test)]
mod tests {
    use super::{FIND_PEAK, FIND_PULSES, pulse_opacity};

    #[test]
    fn the_wash_is_off_at_both_ends_and_peaks_three_times() {
        assert!((pulse_opacity(0.0)).abs() < f32::EPSILON);
        assert!((pulse_opacity(-0.1)).abs() < f32::EPSILON);
        assert!((pulse_opacity(1.0)).abs() < f32::EPSILON);
        assert!((pulse_opacity(7.0)).abs() < f32::EPSILON);
        for k in 0..FIND_PULSES {
            let top = (k as f32 + 0.5) / FIND_PULSES as f32;
            assert!((pulse_opacity(top) - FIND_PEAK).abs() < 1e-4, "pulse {k}");
            let bottom = (k as f32 + 1.0) / FIND_PULSES as f32;
            assert!(pulse_opacity(bottom - 1e-4) < 0.001, "between pulses {k}");
        }
        let samples: Vec<f32> = (0..300).map(|i| pulse_opacity(i as f32 / 300.0)).collect();
        let peaks = samples
            .windows(3)
            .filter(|w| w[1] > w[0] && w[1] >= w[2] && w[1] > FIND_PEAK * 0.9)
            .count();
        assert_eq!(peaks, FIND_PULSES as usize);
        assert!(samples.iter().all(|o| (0.0..=FIND_PEAK + 1e-6).contains(o)));
    }

    #[test]
    fn the_fade_is_smooth() {
        let mut last = pulse_opacity(0.0);
        for i in 1..=1000 {
            let o = pulse_opacity(i as f32 / 1000.0);
            assert!((o - last).abs() < 0.01, "a jump at {i}: {last} -> {o}");
            last = o;
        }
    }

    #[test]
    fn the_mark_lasts_for_the_pulses_or_one_steady_moment() {
        let animated = super::find_mark_for(true);
        assert!(animated >= std::time::Duration::from_millis(650 * 3));
        assert!(animated <= std::time::Duration::from_millis(2100));
        assert_eq!(
            super::find_mark_for(false),
            std::time::Duration::from_millis(1500)
        );
    }
}
