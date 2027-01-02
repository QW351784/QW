//! Grouped Recycle Bin list: headings and rows, folded groups, and mapping list places to lines.
//!
//! Ported from RustyFiles `rf-app/src/recycle_groups.rs` (MIT). Selection, keyboard handling and
//! the rest of the page stay in the app; this module lays out the grouped list and keeps which
//! headings are folded across re-reads.

#![forbid(unsafe_code)]

use crate::fast::Set as HashSet;

/// How the Recycle Bin can be grouped. Its date is the deletion date, which stands where a
/// folder has the modified date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GroupBy {
    /// Not grouped.
    None,
    /// By file type.
    Type,
    /// By deletion date.
    Modified,
    /// By size.
    Size,
}

/// The groupings offered by the Recycle Bin, in menu order.
pub const KEYS: [GroupBy; 4] = [
    GroupBy::None,
    GroupBy::Type,
    GroupBy::Modified,
    GroupBy::Size,
];

/// One line of the grouped list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Line {
    /// Heading of group `n`.
    Heading(usize),
    /// The shown row at this place.
    Row(usize),
}

/// The Recycle Bin's groups and folded headings.
#[derive(Default)]
pub struct Groups {
    /// Each group's label and items in display order; empty means the list is not grouped.
    sections: Vec<(String, Vec<usize>)>,
    /// Labels of folded groups; they stay folded when the bin is read again.
    folded: HashSet<String>,
    lines: Vec<Line>,
}

impl Groups {
    /// Sets the groups and lays the list out, keeping folded labels.
    pub fn set(&mut self, groups: Vec<(String, Vec<usize>)>) {
        self.sections = groups;
        self.lay_out();
    }

    /// Clears the groups and forgets folded labels (another grouping has other headings).
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Whether the list is grouped.
    pub fn on(&self) -> bool {
        !self.sections.is_empty()
    }

    /// All lines, headings included.
    pub fn lines(&self) -> &[Line] {
        &self.lines
    }

    /// A heading's label, item count and folded state.
    pub fn heading(&self, n: usize) -> Option<(&str, usize, bool)> {
        self.sections
            .get(n)
            .map(|(label, items)| (label.as_str(), items.len(), self.folded.contains(label)))
    }

    /// The items of group `n`, folded or not.
    pub fn items(&self, n: usize) -> &[usize] {
        self.sections
            .get(n)
            .map_or(&[], |(_, items)| items.as_slice())
    }

    /// All items in all groups, the folded ones included.
    pub fn count(&self) -> usize {
        self.sections.iter().map(|(_, items)| items.len()).sum()
    }

    /// Folds or unfolds group `n` and lays the list out again.
    pub fn fold(&mut self, n: usize, fold: bool) {
        let Some((label, _)) = self.sections.get(n) else {
            return;
        };
        if fold {
            self.folded.insert(label.clone());
        } else {
            self.folded.remove(label);
        }
        self.lay_out();
    }

    /// Removes the headings and returns all items in group order, folded ones included.
    pub fn dissolve(&mut self) -> Vec<usize> {
        self.lines.clear();
        std::mem::take(&mut self.sections)
            .into_iter()
            .flat_map(|(_, items)| items)
            .collect()
    }

    /// The items that have a row of their own (the open groups).
    pub fn shown(&self) -> Vec<usize> {
        self.sections
            .iter()
            .filter(|(label, _)| !self.folded.contains(label))
            .flat_map(|(_, items)| items.iter().copied())
            .collect()
    }

    fn lay_out(&mut self) {
        self.lines.clear();
        let mut place = 0;
        for (n, (label, items)) in self.sections.iter().enumerate() {
            self.lines.push(Line::Heading(n));
            if !self.folded.contains(label) {
                self.lines
                    .extend((place..place + items.len()).map(Line::Row));
                place += items.len();
            }
        }
    }

    /// The line index of the row at `place`; headings above it push it down. Falls back to
    /// `place` when the row is not visible.
    pub fn line_of(&self, place: usize) -> usize {
        self.lines
            .iter()
            .position(|l| *l == Line::Row(place))
            .unwrap_or(place)
    }

    /// The places of rows met by a selection box. Headings are as tall as rows but never part of
    /// the selection.
    pub fn band(&self, top: f32, bottom: f32, row_h: f32) -> Vec<usize> {
        let all: Vec<usize> = (0..self.lines.len()).collect();
        let met = crate::recycle_bin::band_selection(&all, &HashSet::default(), top, bottom, row_h);
        let mut out: Vec<usize> = met
            .into_iter()
            .filter_map(|l| match self.lines.get(l) {
                Some(Line::Row(place)) => Some(*place),
                _ => None,
            })
            .collect();
        out.sort_unstable();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::{Groups, Line};

    fn three() -> Groups {
        let mut g = Groups::default();
        g.set(vec![
            ("PDF".into(), vec![4, 1]),
            ("ZIP".into(), vec![0]),
            ("TXT".into(), vec![3, 2]),
        ]);
        g
    }

    #[test]
    fn a_folded_group_keeps_its_heading_and_its_count_and_gives_up_its_rows() {
        let mut g = three();
        assert_eq!(g.shown(), [4, 1, 0, 3, 2]);
        assert_eq!(g.lines().len(), 8);
        g.fold(0, true);
        assert_eq!(g.shown(), [0, 3, 2]);
        assert_eq!(
            g.lines(),
            [
                Line::Heading(0),
                Line::Heading(1),
                Line::Row(0),
                Line::Heading(2),
                Line::Row(1),
                Line::Row(2)
            ]
        );
        assert_eq!(g.heading(0), Some(("PDF", 2, true)));
        assert_eq!(g.count(), 5);
        g.set(vec![("PDF".into(), vec![0]), ("ZIP".into(), vec![1])]);
        assert_eq!(g.shown(), [1]);
        assert_eq!(g.heading(0), Some(("PDF", 1, true)));
    }

    #[test]
    fn dissolving_removes_headings_and_returns_every_item() {
        let mut g = three();
        g.fold(1, true);
        assert_eq!(g.dissolve(), [4, 1, 0, 3, 2]);
        assert!(!g.on());
        assert!(g.lines().is_empty());
    }

    #[test]
    fn line_of_accounts_for_headings_and_folded_groups() {
        let mut g = three();
        assert_eq!(g.line_of(0), 1);
        assert_eq!(g.line_of(2), 4);
        g.fold(0, true);
        assert_eq!(g.line_of(0), 2, "two headings above it now");
        // Rows are 32 high: from the middle of the second heading into the third one.
        assert_eq!(g.band(40.0, 100.0, 32.0), [0]);
        assert!(g.band(0.0, 60.0, 32.0).is_empty());
    }

    #[test]
    fn unfolding_after_a_re_read_brings_the_rows_back() {
        let mut g = three();
        g.set(vec![("PDF".into(), vec![0]), ("ZIP".into(), vec![1])]);
        g.fold(0, true);
        assert_eq!(g.shown(), [1]);
        g.fold(0, false);
        assert_eq!(g.shown(), [0, 1]);
        g.fold(1, true);
        assert_eq!(g.dissolve(), [0, 1]);
        assert!(!g.on() && g.lines().is_empty());
    }
}
