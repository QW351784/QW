//! Dock slot spans and pointer hit testing along the island width.
//!
//! Ported from RustyFiles `rf-win/src/dock/hover.rs` (MIT). The gap value comes
//! from settings in the app and is passed explicitly here.

#![forbid(unsafe_code)]

/// Left/right padding inside the island, in logical pixels.
pub const DOCK_PADDING: f32 = 12.0;
/// Resting icon size, in logical pixels.
pub const ICON_REST: f32 = 44.0;
/// Width of a thin separator, in logical pixels.
pub const SEPARATOR_WIDTH: f32 = 1.0;
/// Default gap between dock items, in logical pixels.
pub const DEFAULT_ICON_GAP: f32 = 10.0;

/// What a dock slot holds: an icon or a thin separator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// An app or place icon.
    Icon,
    /// A thin separator.
    Separator,
}

/// `(x, width)` of every slot in logical pixels from the island's left edge.
pub fn slot_spans(slots: &[Slot], icon_sizes: &[f32], gap: f32) -> Vec<(f32, f32)> {
    let mut x = DOCK_PADDING;
    let mut icon = 0usize;
    let mut out = Vec::with_capacity(slots.len());
    for (i, s) in slots.iter().enumerate() {
        if i > 0 {
            x += gap;
        }
        let w = match s {
            Slot::Icon => {
                let w = icon_sizes.get(icon).copied().unwrap_or(ICON_REST);
                icon += 1;
                w
            }
            Slot::Separator => SEPARATOR_WIDTH,
        };
        out.push((x, w));
        x += w;
    }
    out
}

/// Which icon (counted among icons, not slots) is at `x`.
///
/// Gaps belong to the nearer icon; padding at both ends belongs to the first
/// and last icon; a separator belongs to nobody. `None` when there are no icons.
pub fn icon_at(x: f32, slots: &[Slot], icon_sizes: &[f32], gap: f32) -> Option<usize> {
    icon_at_spans(x, slots, &slot_spans(slots, icon_sizes, gap))
}

/// [`icon_at`] for precomputed slot spans `(x, width)`.
pub fn icon_at_spans(x: f32, slots: &[Slot], spans: &[(f32, f32)]) -> Option<usize> {
    let mut icon = 0usize;
    let mut icons: Vec<(usize, f32, f32)> = Vec::new();
    for (s, &(sx, sw)) in slots.iter().zip(spans) {
        if *s == Slot::Icon {
            icons.push((icon, sx, sx + sw));
            icon += 1;
        }
    }
    let first = icons.first()?;
    let last = icons.last()?;
    if x < first.1 {
        return Some(first.0);
    }
    if x >= last.2 {
        return Some(last.0);
    }
    for (k, &(i, l, r)) in icons.iter().enumerate() {
        if x >= l && x < r {
            return Some(i);
        }
        if let Some(&(j, nl, _)) = icons.get(k + 1)
            && x >= r
            && x < nl
        {
            let sep = spans
                .iter()
                .zip(slots)
                .any(|(&(sx, sw), s)| *s == Slot::Separator && x >= sx && x < sx + sw);
            if sep {
                return None;
            }
            return Some(if x - r < nl - x { i } else { j });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> (Vec<Slot>, Vec<f32>) {
        (
            vec![
                Slot::Icon,
                Slot::Icon,
                Slot::Icon,
                Slot::Separator,
                Slot::Icon,
                Slot::Icon,
            ],
            vec![44.0; 5],
        )
    }

    #[test]
    fn spans_follow_padding_gaps_and_sizes() {
        let (slots, sizes) = row();
        let s = slot_spans(&slots, &sizes, DEFAULT_ICON_GAP);
        assert_eq!(s[0], (12.0, 44.0));
        assert_eq!(s[1], (66.0, 44.0));
        assert_eq!(s[2], (120.0, 44.0));
        assert_eq!(s[3], (174.0, 1.0));
        assert_eq!(s[4], (185.0, 44.0));
        assert_eq!(s[5], (239.0, 44.0));
        assert_eq!(s[5].0 + s[5].1 + 12.0, 295.0);
        let g = slot_spans(&slots, &[44.0, 56.0, 44.0, 44.0, 44.0], DEFAULT_ICON_GAP);
        assert_eq!(g[2].0, 132.0);
    }

    #[test]
    fn hit_testing_picks_the_icon_under_the_pointer() {
        let (slots, sizes) = row();
        let at = |x| icon_at(x, &slots, &sizes, DEFAULT_ICON_GAP);
        assert_eq!(at(30.0), Some(0));
        assert_eq!(at(5.0), Some(0));
        assert_eq!(at(80.0), Some(1));
        assert_eq!(at(500.0), Some(4));
        assert_eq!(at(58.0), Some(0));
        assert_eq!(at(64.0), Some(1));
        assert_eq!(at(174.5), None);
        assert_eq!(at(167.0), Some(2));
        assert_eq!(at(183.0), Some(3));
        assert_eq!(icon_at(10.0, &[], &[], DEFAULT_ICON_GAP), None);
    }
}
