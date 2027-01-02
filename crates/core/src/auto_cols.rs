//! Automatic widths for the Details columns: a column nobody dragged is as wide as what it shows.
//!
//! Ported from RustyFiles `rf-app/src/folder_view/auto_cols.rs` (MIT). The GPUI text measurement
//! stays in the app; this module keeps the pure width arithmetic, which columns are automatic,
//! the stored-width application and the extension scan that feeds the Type column.

#![forbid(unsafe_code)]

use crate::fast::Set as HashSet;
use std::sync::Arc;

/// The stock width of the seven fixed columns (modified, created, type, size, tags, git, sync),
/// the values `ColumnPrefs::default()` stores.
pub const STOCK_W: [f32; 7] = [150., 150., 150., 100., 130., 120., 150.];
/// Minimum automatic widths in the Explorer look's Details layout.
pub const EXPLORER_MIN: [f32; 4] = [168., 168., 132., 90.];
/// Columns whose width is measured. Sync keeps its stored width.
const MEASURED: [bool; 7] = [true, true, true, true, true, true, false];
/// Cell and heading padding (`px_2` on both sides).
const PAD: f32 = 16.;
/// Air between a column's widest text and the next column.
pub const AIR: f32 = 14.;
/// A heading's sort arrow plus its gap.
const ARROW: f32 = 16.;
const NARROWEST: f32 = 56.;
const WIDEST: f32 = 300.;
/// How many entries the Type column inspects before it stops scanning.
pub const SCAN: usize = 20_000;
/// How many different extensions are kept for measuring.
pub const KINDS: usize = 48;

/// Width of an automatic column: its widest text or its heading, whichever needs more.
/// `air` is room towards the next column; a right-aligned column passes `0.`.
pub fn fit(content: f32, heading: f32, air: f32) -> f32 {
    ((content + air).max(heading + ARROW) + PAD)
        .ceil()
        .clamp(NARROWEST, WIDEST)
}

/// Whether the column at `ix` is automatic from its stored width.
pub fn automatic(ix: usize, stored: f32) -> bool {
    ix < STOCK_W.len() && MEASURED[ix] && stored.to_bits() == STOCK_W[ix].to_bits()
}

/// The width to store after the user drags a column to `width`: never the stock width itself,
/// because that value means "automatic".
pub fn kept(ix: usize, width: f32) -> u16 {
    let w = width.round();
    (if automatic(ix, w) { w + 1. } else { w }) as u16
}

/// Measured widths of the automatic columns for one listing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AutoCols {
    /// Measured width per fixed column (`None` keeps the stored width).
    pub w: [Option<f32>; 7],
    /// This folder has a tagged item, so the tag column has something to show.
    pub tags_any: bool,
}

impl AutoCols {
    /// The stored widths with every automatic column replaced by its measured width.
    pub fn apply(&self, mut stored: [f32; 13]) -> [f32; 13] {
        for ix in 0..STOCK_W.len() {
            if let (true, Some(w)) = (automatic(ix, stored[ix]), self.w[ix]) {
                stored[ix] = w;
            }
        }
        stored
    }
}

/// What kinds of items a listing has, as far as the Type column's width goes.
#[derive(Debug, Default, PartialEq)]
pub struct Kinds {
    /// At least one folder is present.
    pub dir: bool,
    /// The first [`KINDS`] different extensions (`""` for a file without one).
    pub exts: Vec<Arc<str>>,
    /// The longest extension seen after the first [`KINDS`], measured as well.
    pub longest_more: Option<Arc<str>>,
}

/// Scans `(is_dir, extension)` pairs into the extension set the Type column measures.
pub fn kinds<'a>(entries: impl Iterator<Item = (bool, &'a Arc<str>)>) -> Kinds {
    let mut k = Kinds::default();
    let mut seen: HashSet<&str> = HashSet::default();
    for (dir, ext) in entries {
        if dir {
            k.dir = true;
        } else if seen.len() >= KINDS {
            if k.longest_more
                .as_ref()
                .is_none_or(|l| ext.chars().count() > l.chars().count())
            {
                k.longest_more = Some(Arc::clone(ext));
            }
        } else if seen.insert(&**ext) {
            k.exts.push(Arc::clone(ext));
        }
    }
    k
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{
        AIR, ARROW, AutoCols, KINDS, Kinds, NARROWEST, PAD, STOCK_W, WIDEST, automatic, fit, kept,
        kinds,
    };

    #[test]
    fn a_column_is_as_wide_as_its_text_or_its_heading() {
        assert_eq!(fit(105., 96., AIR), 105. + AIR + PAD);
        assert_eq!(fit(40., 90., AIR), 90. + ARROW + PAD);
        assert_eq!(fit(62., 34., 0.), 62. + PAD);
        assert_eq!(fit(0., 0., AIR), NARROWEST);
        assert_eq!(fit(900., 40., AIR), WIDEST);
        assert!((fit(100.2, 0., AIR) - (100.2f32 + AIR + PAD).ceil()).abs() < f32::EPSILON);
    }

    #[test]
    fn a_dragged_column_keeps_its_width_and_only_the_stock_width_is_automatic() {
        let auto = AutoCols {
            w: [
                Some(135.),
                Some(135.),
                Some(112.),
                Some(98.),
                Some(90.),
                Some(110.),
                Some(77.),
            ],
            tags_any: true,
        };
        let mut stored = [
            150., 150., 150., 100., 130., 120., 150., 240., 130., 140., 90., 106., 90.,
        ];
        assert_eq!(
            auto.apply(stored),
            [
                135., 135., 112., 98., 90., 110., 150., 240., 130., 140., 90., 106., 90.
            ]
        );
        stored[2] = 220.;
        assert_eq!(auto.apply(stored)[2], 220.);
        assert_eq!(auto.apply(stored)[0], 135.);
        assert_eq!(AutoCols::default().apply(stored), stored);
    }

    #[test]
    fn a_drag_that_ends_on_the_stock_width_is_still_a_width_of_the_users() {
        assert_eq!(kept(0, 150.), 151);
        assert_eq!(kept(3, 99.6), 101);
        assert_eq!(kept(0, 180.4), 180);
        assert_eq!(kept(6, 150.), 150);
        assert_eq!(kept(7, 240.), 240);
        assert!(
            automatic(2, 150.) && !automatic(2, 151.) && !automatic(6, 150.) && !automatic(9, 140.)
        );
        assert_eq!(STOCK_W[6], 150.);
    }

    #[test]
    fn the_kinds_of_a_listing() {
        let e = |s: &str| -> Arc<str> { Arc::from(s) };
        let items = [
            (true, e("")),
            (false, e("rs")),
            (false, e("rs")),
            (false, e("")),
            (false, e("toml")),
            (true, e("d")),
        ];
        let k = kinds(items.iter().map(|(d, x)| (*d, x)));
        assert!(k.dir);
        assert_eq!(
            k.exts.iter().map(|x| &**x).collect::<Vec<_>>(),
            ["rs", "", "toml"]
        );
        assert_eq!(k.longest_more, None);
        assert_eq!(kinds(std::iter::empty()), Kinds::default());
    }

    #[test]
    fn past_the_measured_extensions_the_longest_is_kept() {
        let many: Vec<(bool, Arc<str>)> = (0..KINDS + 3)
            .map(|i| {
                (
                    false,
                    Arc::from(format!(
                        "e{i}{}",
                        if i == KINDS + 1 { "-long-one" } else { "" }
                    )),
                )
            })
            .collect();
        let k = kinds(many.iter().map(|(d, x)| (*d, x)));
        assert_eq!(k.exts.len(), KINDS);
        assert_eq!(
            k.longest_more.as_deref(),
            Some(&*format!("e{}-long-one", KINDS + 1))
        );
        assert!(!k.dir);
    }
}
