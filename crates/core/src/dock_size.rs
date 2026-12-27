//! The dock's size: one factor that scales the whole dock (island heights, paddings, corner
//! radius, icon cells and icons, magnification, tray strip, gaps and reserved band). Every
//! length elsewhere is a number of dock units; [`unit`] converts a unit to device pixels by
//! multiplying the monitor DPI scale by this factor. Panels above the dock are separate
//! windows and keep the monitor DPI scale; they follow only by anchor position.
//!
//! Ported from RustyFiles `rf-win/src/dock/size.rs` (MIT).

/// The four sizes the setting offers. `Medium` is the dock as it always was.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DockSize {
    /// 0.85 times the default size.
    Small,
    /// 1.0 times the default size (the original dock).
    #[default]
    Medium,
    /// 1.2 times the default size.
    Large,
    /// 1.4 times the default size.
    XLarge,
}

impl DockSize {
    /// All four sizes in ascending order.
    pub const ALL: [Self; 4] = [Self::Small, Self::Medium, Self::Large, Self::XLarge];

    /// The factor that multiplies every length of the dock.
    pub const fn factor(self) -> f32 {
        match self {
            Self::Small => 0.85,
            Self::Medium => 1.0,
            Self::Large => 1.2,
            Self::XLarge => 1.4,
        }
    }

    /// Maps a stored or configured factor back to the nearest offered size, choosing the
    /// default for nonsense values.
    pub fn from_factor(factor: f32) -> Self {
        let factor = sane(factor);
        Self::ALL
            .into_iter()
            .min_by(|a, b| {
                (a.factor() - factor)
                    .abs()
                    .total_cmp(&(b.factor() - factor).abs())
            })
            .unwrap_or(Self::Medium)
    }
}

/// The factor a caller may have been handed by something that is not a [`DockSize`] (a stale
/// global, a test): anything that is not a sensible positive number reads as the default, and
/// the rest is kept between half and three times the default so a wrong value cannot make the
/// dock vanish or fill the screen.
pub fn sane(factor: f32) -> f32 {
    if factor.is_finite() && factor > 0.0 {
        factor.clamp(0.5, 3.0)
    } else {
        1.0
    }
}

/// Device pixels per dock unit: the monitor's DPI scale times the dock's size factor. A
/// broken DPI scale reads as 1.
pub fn unit(dpi_scale: f32, factor: f32) -> f32 {
    let dpi = if dpi_scale.is_finite() && dpi_scale > 0.0 {
        dpi_scale
    } else {
        1.0
    };
    dpi * sane(factor)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZES: [(DockSize, f32); 4] = [
        (DockSize::Small, 0.85),
        (DockSize::Medium, 1.0),
        (DockSize::Large, 1.2),
        (DockSize::XLarge, 1.4),
    ];

    #[test]
    fn the_four_sizes_and_the_default() {
        for (size, factor) in SIZES {
            assert_eq!(size.factor(), factor);
        }
        assert_eq!(DockSize::default(), DockSize::Medium);
        assert_eq!(DockSize::ALL.map(DockSize::factor), [0.85, 1.0, 1.2, 1.4]);
    }

    #[test]
    fn the_default_size_leaves_the_monitors_scale_exactly_as_it_is() {
        for dpi in [1.0f32, 1.25, 1.5, 1.75, 2.0, 3.0] {
            assert_eq!(unit(dpi, DockSize::Medium.factor()), dpi);
        }
    }

    #[test]
    fn nonsense_reads_as_the_default() {
        assert_eq!(sane(f32::NAN), 1.0);
        assert_eq!(sane(0.0), 1.0);
        assert_eq!(sane(-2.0), 1.0);
        assert_eq!(sane(f32::INFINITY), 1.0);
        assert_eq!(sane(0.1), 0.5);
        assert_eq!(sane(9.0), 3.0);
        assert_eq!(unit(0.0, 1.2), 1.2);
        assert_eq!(unit(f32::NAN, 1.0), 1.0);
        assert_eq!(unit(2.0, f32::NAN), 2.0);
    }

    #[test]
    fn stored_factors_round_to_the_nearest_size() {
        assert_eq!(DockSize::from_factor(0.86), DockSize::Small);
        assert_eq!(DockSize::from_factor(1.0), DockSize::Medium);
        assert_eq!(DockSize::from_factor(1.19), DockSize::Large);
        assert_eq!(DockSize::from_factor(1.4), DockSize::XLarge);
        assert_eq!(DockSize::from_factor(f32::NAN), DockSize::Medium);
    }

    #[test]
    fn every_unit_scales_the_dpi_and_clamped_factor_together() {
        for (size, factor) in SIZES {
            for dpi in [1.0f32, 1.25, 1.5, 2.0] {
                let expected = dpi * factor;
                assert!((unit(dpi, size.factor()) - expected).abs() < 1e-6);
            }
        }
        // out-of-range factors are clamped before multiplying, so the dock stays visible
        assert_eq!(unit(2.0, 9.0), 6.0);
        assert_eq!(unit(2.0, 0.1), 1.0);
    }
}
