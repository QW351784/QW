//! The Photos layout: pictures in justified rows at their own shapes (none cropped), with a
//! header per group (by default a month).
//!
//! Ported from RustyFiles `rf-app/src/folder_view/photos.rs` (MIT). The GPUI list and thumbnail
//! lookup stay in the app; this module keeps the pure row justification, line layout, keyboard
//! vertical movement and selection-rectangle hit testing.

#![forbid(unsafe_code)]

use std::ops::Range;

/// One unit of list height, in pixels; also the gap between rows and pictures.
pub const UNIT: f32 = 4.;
/// Gap between pictures and between rows.
pub const GAP: f32 = 4.;
/// A group header takes nine units.
const HEADER_UNITS: usize = 9;
/// Width of a small tile for a non-picture (folder, document).
pub const OTHER_W: f32 = 76.;
/// Height of one line of non-picture tiles.
pub const OTHER_PITCH: f32 = 104.;

/// A row of pictures: items `start..end` of the aspect list at `height`.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// First item index in the row (inclusive).
    pub start: usize,
    /// One past the last item index in the row.
    pub end: usize,
    /// Height the pictures are scaled to.
    pub height: f32,
}

/// Picture shapes (width / height) into rows that fill `width`: each row's pictures are scaled
/// to one height so that they and the gaps are `width` wide, and a row takes the pictures that
/// bring that height closest to `target_h` (in ratio). The last row is not stretched.
pub fn justify_rows(aspects: &[f32], width: f32, target_h: f32, gap: f32) -> Vec<Row> {
    let n = aspects.len();
    let ratio = |i: usize| aspects[i].clamp(0.2, 6.0);
    let mut rows = Vec::new();
    if n == 0 || target_h <= 0. {
        return rows;
    }
    if width <= 0. {
        return (0..n)
            .map(|i| Row {
                start: i,
                end: i + 1,
                height: target_h,
            })
            .collect();
    }
    let mut start = 0;
    while start < n {
        let mut sum = 0.;
        let mut j = start;
        loop {
            sum += ratio(j);
            let count = (j - start + 1) as f32;
            let natural = sum * target_h + gap * (count - 1.);
            if natural >= width {
                let fitted = (width - gap * (count - 1.)).max(1.) / sum;
                if count > 1. {
                    let less = sum - ratio(j);
                    let looser = (width - gap * (count - 2.)).max(1.) / less;
                    if (looser / target_h).ln().abs() < (fitted / target_h).ln().abs() {
                        rows.push(Row {
                            start,
                            end: j,
                            height: looser,
                        });
                        start = j;
                        break;
                    }
                }
                rows.push(Row {
                    start,
                    end: j + 1,
                    height: fitted,
                });
                start = j + 1;
                break;
            }
            j += 1;
            if j == n {
                rows.push(Row {
                    start,
                    end: n,
                    height: target_h,
                });
                start = n;
                break;
            }
        }
    }
    rows
}

/// A group's visible item indices, under its header when it has one.
#[derive(Debug, PartialEq, Eq)]
pub struct Section {
    /// `(label, count)` when the group has a header.
    pub header: Option<(String, usize)>,
    /// Visible item indices in the group.
    pub items: Vec<usize>,
}

/// One row of a grouped list, as the folder view holds it before laying out Photos.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupRow {
    /// A group header with its label and item count.
    Header(String, usize),
    /// A visible item index.
    Item(usize),
}

/// Groups (as the grouped rows hold them, or the whole listing as one group) with their items.
pub fn sections(rows: &[GroupRow], count: usize) -> Vec<Section> {
    if rows.is_empty() {
        return vec![Section {
            header: None,
            items: (0..count).collect(),
        }];
    }
    let mut out: Vec<Section> = Vec::new();
    for r in rows {
        match r {
            GroupRow::Header(label, n) => out.push(Section {
                header: Some((label.clone(), *n)),
                items: Vec::new(),
            }),
            GroupRow::Item(vi) => match out.last_mut() {
                Some(s) => s.items.push(*vi),
                None => out.push(Section {
                    header: None,
                    items: vec![*vi],
                }),
            },
        }
    }
    out
}

/// The drawable content of one list line.
#[derive(Debug, PartialEq)]
pub enum LineKind {
    /// A group header: label and item count.
    Header(String, usize),
    /// Each picture's `(visible index, x, width)`, drawn at `height`.
    Pics {
        /// Pictures on this line.
        items: Vec<(usize, f32, f32)>,
        /// Picture height.
        height: f32,
    },
    /// Each small tile's `(visible index, x)`.
    Others {
        /// Non-picture tiles on this line.
        items: Vec<(usize, f32)>,
    },
}

/// One line in the Photos unit list.
#[derive(Debug, PartialEq)]
pub struct Line {
    /// What the line draws.
    pub kind: LineKind,
    /// First list unit covered by the line.
    pub first: usize,
    /// How many units the line spans.
    pub units: usize,
}

/// The Photos layout of one listing at one width.
#[derive(Debug)]
pub struct Layout {
    /// Lines in display order.
    pub lines: Vec<Line>,
    /// Total height in list units.
    pub total: usize,
    /// Visible indices in draw order (pictures then others, group by group).
    pub order: Vec<usize>,
    /// Position of each visible index in `order`.
    pub pos_of: Vec<usize>,
    /// Line index of each visible index.
    pub line_of: Vec<usize>,
}

/// Lays `sections` out for a view `width` wide. `is_pic` marks pictures; `aspect` gives a
/// picture's shape (a square until its thumbnail is known); `target_h` is the row height target.
pub fn layout(
    sections: &[Section],
    count: usize,
    is_pic: impl Fn(usize) -> bool,
    aspect: impl Fn(usize) -> f32,
    width: f32,
    target_h: f32,
) -> Layout {
    let mut lines: Vec<Line> = Vec::new();
    let mut total = 0;
    let mut order = Vec::with_capacity(count);
    let mut push = |kind: LineKind, units: usize, lines: &mut Vec<Line>| {
        lines.push(Line {
            kind,
            first: total,
            units,
        });
        total += units;
    };
    for s in sections {
        if let Some((label, n)) = &s.header {
            push(
                LineKind::Header(label.clone(), *n),
                HEADER_UNITS,
                &mut lines,
            );
        }
        let pics: Vec<usize> = s.items.iter().copied().filter(|&vi| is_pic(vi)).collect();
        let others: Vec<usize> = s.items.iter().copied().filter(|&vi| !is_pic(vi)).collect();
        let aspects: Vec<f32> = pics.iter().map(|&vi| aspect(vi)).collect();
        for row in justify_rows(&aspects, width, target_h, GAP) {
            let units = (((row.height + GAP) / UNIT).round() as usize).max(3);
            let height = units as f32 * UNIT - GAP;
            let mut x = 0.;
            let items = (row.start..row.end)
                .map(|i| {
                    let w = aspects[i].clamp(0.2, 6.0) * row.height;
                    let it = (pics[i], x, w);
                    x += w + GAP;
                    it
                })
                .collect();
            order.extend(pics[row.start..row.end].iter().copied());
            push(LineKind::Pics { items, height }, units, &mut lines);
        }
        let per_row = (((width + GAP) / (OTHER_W + GAP)).floor() as usize).max(1);
        for chunk in others.chunks(per_row) {
            let items = chunk
                .iter()
                .enumerate()
                .map(|(k, &vi)| (vi, k as f32 * (OTHER_W + GAP)))
                .collect();
            order.extend(chunk.iter().copied());
            push(
                LineKind::Others { items },
                (OTHER_PITCH / UNIT) as usize,
                &mut lines,
            );
        }
    }
    let mut pos_of = vec![usize::MAX; count];
    for (pos, &vi) in order.iter().enumerate() {
        if let Some(p) = pos_of.get_mut(vi) {
            *p = pos;
        }
    }
    let mut line_of = vec![usize::MAX; count];
    for (li, l) in lines.iter().enumerate() {
        for vi in line_items(&l.kind) {
            if let Some(p) = line_of.get_mut(vi) {
                *p = li;
            }
        }
    }
    Layout {
        lines,
        total,
        order,
        pos_of,
        line_of,
    }
}

fn line_spans(kind: &LineKind) -> Option<Vec<(usize, f32, f32)>> {
    match kind {
        LineKind::Header(..) => None,
        LineKind::Pics { items, .. } => Some(items.clone()),
        LineKind::Others { items } => Some(items.iter().map(|&(v, x)| (v, x, OTHER_W)).collect()),
    }
}

fn line_items(kind: &LineKind) -> Vec<usize> {
    line_spans(kind).map_or_else(Vec::new, |spans| spans.into_iter().map(|s| s.0).collect())
}

impl Layout {
    /// The line that holds list unit `u`.
    pub fn line_at(&self, u: usize) -> usize {
        self.lines
            .partition_point(|l| l.first + l.units <= u)
            .min(self.lines.len().saturating_sub(1))
    }

    /// The header the list shows at its unit `u` (the group the top of the view is in), for the
    /// floating group label.
    pub fn header_at(&self, u: usize) -> Option<&str> {
        let at = self.line_at(u);
        self.lines
            .get(..=at)?
            .iter()
            .rev()
            .find_map(|l| match &l.kind {
                LineKind::Header(label, _) => Some(label.as_str()),
                _ => None,
            })
    }

    /// The item under the item `vi` (`down`) or above it: the one of the next line of items
    /// whose middle is nearest to its own middle, across headers. `vi` itself when there is no
    /// such line.
    pub fn vertical(&self, vi: usize, down: bool) -> usize {
        let Some(&li) = self.line_of.get(vi).filter(|&&l| l != usize::MAX) else {
            return vi;
        };
        let Some(spans) = line_spans(&self.lines[li].kind) else {
            return vi;
        };
        let Some(&(_, x, w)) = spans.iter().find(|s| s.0 == vi) else {
            return vi;
        };
        let mid = x + w / 2.;
        let mut at = li.cast_signed();
        loop {
            at += if down { 1 } else { -1 };
            let Some(line) = usize::try_from(at).ok().and_then(|a| self.lines.get(a)) else {
                return vi;
            };
            let Some(cands) = line_spans(&line.kind) else {
                continue;
            };
            return cands
                .iter()
                .min_by(|a, b| {
                    (a.1 + a.2 / 2. - mid)
                        .abs()
                        .total_cmp(&(b.1 + b.2 / 2. - mid).abs())
                })
                .map_or(vi, |c| c.0);
        }
    }

    /// The items a rectangle (`y` in list units' pixels, `x` from the row's left edge) touches,
    /// for the selection box.
    pub fn hit(&self, y: Range<f32>, x: Range<f32>) -> Vec<usize> {
        let (u0, u1) = (
            (y.start.max(0.) / UNIT) as usize,
            (y.end.max(0.) / UNIT) as usize,
        );
        if self.lines.is_empty() || u0 >= self.total {
            return Vec::new();
        }
        let mut out = Vec::new();
        for line in &self.lines[self.line_at(u0)..=self.line_at(u1.min(self.total - 1))] {
            let Some(spans) = line_spans(&line.kind) else {
                continue;
            };
            out.extend(
                spans
                    .into_iter()
                    .filter(|&(_, sx, sw)| sx <= x.end && sx + sw >= x.start)
                    .map(|s| s.0),
            );
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::{GroupRow, Layout, LineKind, Row, Section, UNIT, justify_rows, layout, sections};

    fn row_width(aspects: &[f32], r: &Row, gap: f32) -> f32 {
        aspects[r.start..r.end]
            .iter()
            .map(|a| a * r.height)
            .sum::<f32>()
            + gap * (r.end - r.start - 1) as f32
    }

    #[test]
    fn rows_fill_the_width() {
        let aspects: Vec<f32> = (0..40)
            .map(|i| [1.5, 0.67, 1.0, 1.78, 0.75][i % 5])
            .collect();
        let rows = justify_rows(&aspects, 1000., 200., 4.);
        assert!(rows.len() > 3);
        for r in &rows[..rows.len() - 1] {
            assert!((row_width(&aspects, r, 4.) - 1000.).abs() < 1.);
        }
        assert_eq!(rows[0].start, 0);
        assert!(rows.windows(2).all(|w| w[0].end == w[1].start));
        assert_eq!(rows.last().map(|r| r.end), Some(aspects.len()));
    }

    #[test]
    fn last_row_keeps_the_target_height() {
        let rows = justify_rows(&[1.5, 1.5, 1.5, 1.5, 1.5], 1000., 200., 4.);
        let last = rows.last().expect("one row");
        assert_eq!(last.height, 200.);
        assert!(row_width(&[1.5; 5], last, 4.) < 1000.);
    }

    #[test]
    fn a_panorama_has_a_row_of_its_own() {
        let aspects = [1.5, 1.5, 6.0, 1.5, 1.5];
        let rows = justify_rows(&aspects, 1000., 200., 4.);
        let pano = rows
            .iter()
            .find(|r| r.start <= 2 && 2 < r.end)
            .expect("panorama row");
        assert_eq!((pano.start, pano.end), (2, 3));
        assert!((row_width(&aspects, pano, 4.) - 1000.).abs() < 1.);
    }

    #[test]
    fn nothing_makes_no_rows() {
        assert!(justify_rows(&[], 1000., 200., 4.).is_empty());
    }

    #[test]
    fn a_single_picture_is_the_last_row() {
        let rows = justify_rows(&[1.5], 1000., 200., 4.);
        assert_eq!(
            rows,
            vec![Row {
                start: 0,
                end: 1,
                height: 200.
            }]
        );
    }

    #[test]
    fn no_width_is_a_row_each() {
        assert_eq!(justify_rows(&[1.0, 2.0], 0., 100., 4.).len(), 2);
    }

    #[test]
    fn grouped_rows_become_sections() {
        let rows = vec![
            GroupRow::Header("A".into(), 3),
            GroupRow::Item(0),
            GroupRow::Item(1),
            GroupRow::Item(2),
            GroupRow::Header("B".into(), 3),
            GroupRow::Item(3),
            GroupRow::Item(4),
            GroupRow::Item(5),
        ];
        let secs = sections(&rows, 6);
        assert_eq!(secs.len(), 2);
        assert_eq!(secs[0].header.as_ref().map(|h| h.1), Some(3));
        assert_eq!(secs[1].items, vec![3, 4, 5]);
        let flat = sections(&[], 3);
        assert_eq!(flat.len(), 1);
        assert_eq!(flat[0].items, vec![0, 1, 2]);
    }

    fn sample() -> (Vec<Section>, Layout) {
        let secs = vec![
            Section {
                header: Some(("A".into(), 3)),
                items: vec![0, 1, 2],
            },
            Section {
                header: Some(("B".into(), 3)),
                items: vec![3, 4, 5],
            },
        ];
        let l = layout(&secs, 6, |vi| vi != 2 && vi != 5, |_| 1.5, 1000., 200.);
        (secs, l)
    }

    #[test]
    fn pictures_come_before_the_others_inside_a_group() {
        let (_, l) = sample();
        assert_eq!(l.order, vec![0, 1, 2, 3, 4, 5]);
        let (secs, _) = sample();
        let l = layout(&secs, 6, |vi| vi != 0 && vi != 3, |_| 1.5, 1000., 200.);
        assert_eq!(l.order, vec![1, 2, 0, 4, 5, 3]);
        assert_eq!(l.pos_of[0], 2);
    }

    #[test]
    fn lines_follow_each_other_without_a_gap() {
        let (_, l) = sample();
        let mut at = 0;
        for line in &l.lines {
            assert_eq!(line.first, at);
            at += line.units;
        }
        assert_eq!(l.total, at);
        assert!(matches!(l.lines[0].kind, LineKind::Header(..)));
        assert_eq!(l.line_at(0), 0);
        assert_eq!(l.line_at(l.total - 1), l.lines.len() - 1);
    }

    #[test]
    fn up_and_down_cross_headers() {
        let (_, l) = sample();
        assert_eq!(l.vertical(0, true), 2);
        assert_eq!(l.vertical(2, true), 3);
        assert_eq!(l.vertical(3, false), 2);
        assert_eq!(l.vertical(0, false), 0);
        assert_eq!(l.vertical(5, true), 5);
    }

    #[test]
    fn header_label_follows_the_top_of_the_view() {
        let (_, l) = sample();
        assert_eq!(l.header_at(0), Some("A"));
        assert_eq!(l.header_at(l.total - 1), Some("B"));
    }

    #[test]
    fn a_rectangle_picks_what_it_touches() {
        let (_, l) = sample();
        let hit = l.hit(0.0..(l.total as f32 * UNIT), 0.0..1.0);
        assert!(hit.contains(&0) && hit.contains(&2) && hit.contains(&3));
        assert!(!hit.contains(&1));
    }
}
