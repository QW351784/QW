//! Select box pure model: search folding/filtering, disabled-choice skipping for the initial
//! highlight and keyboard navigation, and popup anchor jitter detection.
//!
//! Ported from RustyFiles `rf-app/src/select_box.rs` (MIT). GPUI rendering, popup windows,
//! scrolling, liquid glass and running the chosen action stay in the app.

#![forbid(unsafe_code)]

/// More options than this: a search box on top.
pub const SEARCH_FROM: usize = 10;

/// One selectable row the model needs to know about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// The shown label, also used for search filtering.
    pub label: String,
    /// Whether this row is the current value.
    pub selected: bool,
    /// Disabled rows are dimmed, unclickable and skipped by keyboard navigation.
    pub disabled: bool,
}

impl Choice {
    /// A row with a label, selected flag and disabled flag.
    #[must_use]
    pub fn new(label: impl Into<String>, selected: bool, disabled: bool) -> Self {
        Self {
            label: label.into(),
            selected,
            disabled,
        }
    }
}

/// A rectangle in logical pixels for anchor movement checks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RectF {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub width: f32,
    /// Height.
    pub height: f32,
}

/// A point in logical pixels for anchor movement checks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointF {
    /// Horizontal coordinate.
    pub x: f32,
    /// Vertical coordinate.
    pub y: f32,
}

/// Turkish-insensitive search key: case, dotted/dotless i and common accents don't matter.
#[must_use]
pub fn fold(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'ı' | 'í' | 'ì' | 'î' | 'ï' => 'i',
            'ç' | 'ć' | 'č' => 'c',
            'ğ' => 'g',
            'ö' | 'ó' | 'ò' | 'ô' | 'õ' | 'ø' => 'o',
            'ş' | 'ś' | 'š' => 's',
            'ü' | 'ú' | 'ù' | 'û' => 'u',
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'ñ' | 'ń' => 'n',
            'ž' | 'ź' | 'ż' => 'z',
            other => other,
        })
        .filter(|c| *c != '\u{307}') // the dot left over from lowercasing "İ"
        .collect()
}

/// Indices of `labels` matching `query`: prefix matches first, then the rest that contain it.
#[must_use]
pub fn filter(labels: &[String], query: &str) -> Vec<usize> {
    let q = fold(query.trim());
    if q.is_empty() {
        return (0..labels.len()).collect();
    }
    let (mut starts, mut contains) = (Vec::new(), Vec::new());
    for (i, l) in labels.iter().enumerate() {
        let f = fold(l);
        if f.starts_with(&q) {
            starts.push(i);
        } else if f.contains(&q) {
            contains.push(i);
        }
    }
    starts.extend(contains);
    starts
}

/// Position of the first enabled row in `shown`, or 0 when none is enabled.
#[must_use]
pub fn first_enabled_index(shown: &[usize], choices: &[Choice]) -> usize {
    shown
        .iter()
        .position(|&ix| !choices[ix].disabled)
        .unwrap_or(0)
}

/// Initial highlight: the selected enabled row, else the first enabled row.
#[must_use]
pub fn initial_hl(shown: &[usize], choices: &[Choice]) -> usize {
    shown
        .iter()
        .position(|&ix| choices[ix].selected && !choices[ix].disabled)
        .unwrap_or_else(|| first_enabled_index(shown, choices))
}

/// Next enabled row from `from` in direction `dir` (wrapping around), skipping disabled rows.
#[must_use]
pub fn next_enabled(shown: &[usize], choices: &[Choice], from: usize, dir: isize) -> Option<usize> {
    let n = shown.len();
    if n == 0 || dir == 0 {
        return None;
    }
    let step = if dir > 0 { 1 } else { n - 1 };
    let mut pos = from.min(n - 1);
    for _ in 0..n {
        pos = (pos + step) % n;
        if !choices[shown[pos]].disabled {
            return Some(pos);
        }
    }
    None
}

/// Nearest enabled row to `target`: forward searching down then from the top, backward searching
/// up then from the bottom.
#[must_use]
pub fn nearest_enabled(
    shown: &[usize],
    choices: &[Choice],
    target: usize,
    forward: bool,
) -> Option<usize> {
    let n = shown.len();
    if n == 0 {
        return None;
    }
    let target = target.min(n - 1);
    if forward {
        (target..n)
            .chain((0..target).rev())
            .find(|&pos| !choices[shown[pos]].disabled)
    } else {
        (0..=target)
            .rev()
            .chain((target + 1)..n)
            .find(|&pos| !choices[shown[pos]].disabled)
    }
}

/// Whether a dropdown trigger or its parent window moved enough (> 1 logical px) that an anchored
/// popup would detach. Sub-pixel jitter is ignored.
#[must_use]
pub fn anchor_moved(
    open_field: RectF,
    now_field: RectF,
    open_origin: PointF,
    now_origin: PointF,
) -> bool {
    (open_field.x - now_field.x).abs() > 1.0
        || (open_field.y - now_field.y).abs() > 1.0
        || (open_field.width - now_field.width).abs() > 1.0
        || (open_field.height - now_field.height).abs() > 1.0
        || (open_origin.x - now_origin.x).abs() > 1.0
        || (open_origin.y - now_origin.y).abs() > 1.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_ignores_case_and_turkish_letters() {
        assert_eq!(fold("İngilizce"), "ingilizce");
        assert_eq!(fold("Türkçe"), "turkce");
        assert_eq!(fold("Français"), "francais");
        let labels: Vec<String> = ["English", "Türkçe", "Deutsch", "Português (Brasil)"]
            .into_iter()
            .map(Into::into)
            .collect();
        assert_eq!(filter(&labels, "tur"), vec![1]);
        assert_eq!(filter(&labels, "SC"), vec![2]); // contains
        assert_eq!(filter(&labels, "p"), vec![3]);
        assert_eq!(filter(&labels, ""), vec![0, 1, 2, 3]);
        assert_eq!(filter(&labels, "e"), vec![0, 1, 2, 3]); // "English" starts, the rest contain
    }

    #[test]
    fn disabled_choices_are_skipped_by_initial_highlight_and_navigation() {
        let choice = |label: &'static str, selected: bool, disabled: bool| {
            Choice::new(label, selected, disabled)
        };

        let choices = vec![
            choice("Off", false, true),
            choice("MergeBar", false, false),
            choice("Blur", true, false),
            choice("Solid", false, false),
        ];
        let shown = vec![0, 1, 2, 3];

        assert_eq!(first_enabled_index(&shown, &choices), 1);
        assert_eq!(initial_hl(&shown, &choices), 2);

        // Selected item that is disabled falls back to the first enabled item.
        let disabled_selected = vec![
            choice("Off", true, true),
            choice("MergeBar", false, false),
            choice("Blur", false, false),
            choice("Solid", false, false),
        ];
        assert_eq!(initial_hl(&shown, &disabled_selected), 1);

        // Circular stepping wraps over the disabled first choice in both directions.
        assert_eq!(next_enabled(&shown, &choices, 1, 1), Some(2));
        assert_eq!(next_enabled(&shown, &choices, 3, 1), Some(1));
        assert_eq!(next_enabled(&shown, &choices, 1, -1), Some(3));
        assert_eq!(next_enabled(&shown, &choices, 2, -1), Some(1));

        // Home/End and PageUp/PageDown skip disabled edges and fall back to the opposite direction.
        assert_eq!(nearest_enabled(&shown, &choices, 0, true), Some(1));
        assert_eq!(nearest_enabled(&shown, &choices, 3, false), Some(3));
        let disabled_edges = vec![
            choice("Off", false, true),
            choice("MergeBar", false, false),
            choice("Blur", false, false),
            choice("Solid", false, true),
        ];
        assert_eq!(nearest_enabled(&shown, &disabled_edges, 0, true), Some(1));
        assert_eq!(nearest_enabled(&shown, &disabled_edges, 0, false), Some(1));
        assert_eq!(nearest_enabled(&shown, &disabled_edges, 3, false), Some(2));
        assert_eq!(nearest_enabled(&shown, &disabled_edges, 9, true), Some(2));

        // All-disabled and empty fallback.
        let all_disabled = vec![choice("Off", true, true), choice("Solid", false, true)];
        let two = vec![0, 1];
        assert_eq!(first_enabled_index(&two, &all_disabled), 0);
        assert_eq!(initial_hl(&two, &all_disabled), 0);
        assert_eq!(next_enabled(&two, &all_disabled, 0, 1), None);
        assert_eq!(next_enabled(&two, &all_disabled, 0, -1), None);
        assert_eq!(nearest_enabled(&two, &all_disabled, 0, true), None);
        assert_eq!(nearest_enabled(&two, &all_disabled, 1, false), None);
        assert_eq!(first_enabled_index(&[], &choices), 0);
        assert_eq!(initial_hl(&[], &choices), 0);
        assert_eq!(next_enabled(&[], &choices, 0, 1), None);
        assert_eq!(nearest_enabled(&[], &choices, 0, true), None);
    }

    #[test]
    fn anchor_moved_ignores_subpixel_jitter_and_catches_scroll_or_move() {
        let field = RectF {
            x: 600.,
            y: 220.,
            width: 180.,
            height: 32.,
        };
        let origin = PointF { x: 100., y: 80. };
        assert!(!anchor_moved(field, field, origin, origin));
        // Sub-pixel rounding never dismisses a freshly opened popup.
        assert!(!anchor_moved(
            field,
            RectF {
                x: 600.5,
                y: 220.75,
                width: 180.5,
                height: 32.25,
            },
            origin,
            PointF { x: 100.5, y: 80.5 },
        ));
        // Scrolling the parent page moves the trigger vertically.
        assert!(anchor_moved(
            field,
            RectF { y: 160., ..field },
            origin,
            origin,
        ));
        // Resizing the trigger or moving the parent window also detaches the popup.
        assert!(anchor_moved(
            field,
            RectF {
                width: 200.,
                ..field
            },
            origin,
            origin,
        ));
        assert!(anchor_moved(
            field,
            field,
            origin,
            PointF { x: 100., y: 120. }
        ));
    }

    #[test]
    fn the_search_threshold_and_choice_constructor_are_stable() {
        assert_eq!(SEARCH_FROM, 10);
        let c = Choice::new("Solid", false, true);
        assert_eq!(c.label, "Solid");
        assert!(!c.selected && c.disabled);
    }
}
