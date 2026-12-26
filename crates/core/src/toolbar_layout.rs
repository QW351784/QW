//! The order of the command bar's buttons, the lines between them, and how each one is shown.
//!
//! WHAT CAN BE ARRANGED: the buttons of the bar's left group (create, clipboard, item commands,
//! "...", and in the Windows File Explorer look Sort and View too), and lines ("sep") anywhere
//! among them. The right group (filter, sort and view in the ordinary look, the preview pane)
//! keeps its place, as Explorer's does. The user's own commands follow the left group.
//!
//! HOW IT IS KEPT: a list of names in order, with "sep" for a line; an empty list is the default
//! order. A name the list does not have stands in its default place at the end; a name the look
//! does not use is skipped. A button's look is "name=icon", "name=text" or "name=both"; a button
//! not named there is drawn as it always was. Everything here is pure.
//!
//! Ported from RustyFiles `rf-app/src/toolbar_layout.rs` (MIT). GPUI drawing stays in the app.

#![forbid(unsafe_code)]

/// A line between two buttons, in the saved order.
pub const SEP: &str = "sep";

/// Where the bar's right side begins: the buttons after it in the order stand at the right,
/// before the right group. Every order has it once; by default at the end, with nothing after it.
pub const GAP: &str = "gap";

/// The left group in the ordinary look, as it always stood.
pub const DEFAULT: [&str; 36] = [
    "new",
    "newfolder",
    SEP,
    "cut",
    "copy",
    "paste",
    "rename",
    "share",
    "ferry",
    "rotateleft",
    "rotateright",
    "delete",
    "props",
    "edit",
    "terminal",
    "terminaladmin",
    "hidden",
    "extensions",
    "dual",
    "shelf",
    "refresh",
    "undo",
    "redo",
    "selectall",
    "selectnone",
    "invertsel",
    "selectsame",
    "compress",
    "extract",
    "viewdetails",
    "viewlist",
    "viewcards",
    "viewgrid",
    "viewphotos",
    "viewcolumns",
    "more",
];

/// The left group in the Windows File Explorer look (Sort and View stand in it there,
/// Properties at its end).
pub const DEFAULT_EXPLORER: [&str; 39] = [
    "new",
    "newfolder",
    SEP,
    "cut",
    "copy",
    "paste",
    "rename",
    "share",
    "ferry",
    "rotateleft",
    "rotateright",
    "delete",
    "edit",
    "terminal",
    "terminaladmin",
    "hidden",
    "extensions",
    "dual",
    "shelf",
    "refresh",
    "undo",
    "redo",
    "selectall",
    "selectnone",
    "invertsel",
    "selectsame",
    "compress",
    "extract",
    "viewdetails",
    "viewlist",
    "viewcards",
    "viewgrid",
    "viewphotos",
    "viewcolumns",
    SEP,
    "sort",
    "view",
    "more",
    "props",
];

fn default_of(explorer: bool) -> &'static [&'static str] {
    if explorer {
        &DEFAULT_EXPLORER
    } else {
        &DEFAULT
    }
}

/// The left group's order for this look: the saved names that the look has (each button once,
/// lines as saved), then the buttons the saved list does not name, in their default order. An
/// empty list is the default order with its lines.
pub fn order(saved: &[String], explorer: bool) -> Vec<String> {
    let default = default_of(explorer);
    if saved.is_empty() {
        return default
            .iter()
            .map(ToString::to_string)
            .chain(Some(GAP.to_string()))
            .collect();
    }
    let mut out: Vec<String> = Vec::new();
    for name in saved {
        let known = name == SEP || name == GAP || default.contains(&name.as_str());
        if known && (name == SEP || !out.contains(name)) {
            out.push(name.clone());
        }
    }
    // A button the saved list does not name goes to the left side, before the gap.
    let gap_at = out.iter().position(|o| o == GAP).unwrap_or(out.len());
    let missing: Vec<String> = default
        .iter()
        .filter(|n| **n != SEP && !out.iter().any(|o| o == *n))
        .map(ToString::to_string)
        .collect();
    out.splice(gap_at..gap_at, missing);
    if !out.iter().any(|o| o == GAP) {
        out.push(GAP.to_string());
    }
    out
}

/// The right group's buttons in the ordinary look and in the Windows File Explorer look (there
/// Sort and View stand in the left group).
const RIGHT: [&str; 4] = ["filter", "sort", "view", "preview"];
const RIGHT_EXPLORER: [&str; 2] = ["filter", "preview"];

/// The right group's order: the saved names this look has, each once, then the ones the saved
/// list does not name in their default order.
pub fn right_order(saved: &[String], explorer: bool) -> Vec<String> {
    let all: &[&str] = if explorer { &RIGHT_EXPLORER } else { &RIGHT };
    let mut out: Vec<String> = Vec::new();
    for name in saved {
        if all.contains(&name.as_str()) && !out.contains(name) {
            out.push(name.clone());
        }
    }
    for n in all {
        if !out.iter().any(|o| o == n) {
            out.push(n.to_string());
        }
    }
    out
}

/// The order after the entry at `ix` moved one place up (towards the start) or down. Out of
/// range: unchanged.
pub fn moved(order: &[String], ix: usize, up: bool) -> Vec<String> {
    let mut v = order.to_vec();
    let other = if up { ix.checked_sub(1) } else { Some(ix + 1) };
    if let Some(j) = other.filter(|&j| j < v.len() && ix < v.len()) {
        v.swap(ix, j);
    }
    v
}

/// The order with a line added at the end (the user moves it where they want it).
pub fn with_line(order: &[String]) -> Vec<String> {
    let mut v = order.to_vec();
    v.push(SEP.to_string());
    v
}

/// The order without the entry at `ix` (a line the user takes away).
pub fn without(order: &[String], ix: usize) -> Vec<String> {
    let mut v = order.to_vec();
    if ix < v.len() {
        v.remove(ix);
    }
    v
}

/// What is drawn, in order, from what each entry gives (`None` for a line): no line at either
/// end and never two together, so a line next to a hidden button does not stand alone.
pub fn tidy<T>(items: Vec<Option<T>>) -> Vec<Option<T>> {
    let mut out: Vec<Option<T>> = Vec::with_capacity(items.len());
    for it in items {
        if it.is_none() && out.last().is_none_or(|l: &Option<T>| l.is_none()) {
            continue;
        }
        out.push(it);
    }
    while out.last().is_some_and(Option::is_none) {
        out.pop();
    }
    out
}

/// Whether the View button menu leaves out the switch `key` because that item is already pinned
/// as a button of the command bar: "hidden", "extensions", "dual" and "shelf" stand on the bar
/// through `toolbar_extra`, and offering them in the menu too shows the same option twice. With
/// the bar hidden nothing is pinned on it, so the menu keeps every switch.
pub fn view_item_pinned(show_toolbar: bool, toolbar_extra: &[String], key: &str) -> bool {
    show_toolbar && toolbar_extra.iter().any(|k| k == key)
}

/// How a button is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// As it always was (most are a picture; New and, in a wide window of the Explorer look,
    /// Sort and View have their word too).
    Auto,
    /// Picture only.
    Icon,
    /// Word only.
    Text,
    /// Picture and word.
    Both,
}

impl Look {
    fn word(self) -> Option<&'static str> {
        match self {
            Self::Auto => None,
            Self::Icon => Some("icon"),
            Self::Text => Some("text"),
            Self::Both => Some("both"),
        }
    }

    /// Whether the picture is drawn.
    pub fn icon(self) -> bool {
        self != Self::Text
    }

    /// Whether the word is drawn, given whether the button had it before (`auto_word`).
    pub fn word_shown(self, auto_word: bool) -> bool {
        match self {
            Self::Auto => auto_word,
            Self::Icon => false,
            Self::Text | Self::Both => true,
        }
    }
}

/// The look saved for button `name`.
pub fn look_of(saved: &[String], name: &str) -> Look {
    saved
        .iter()
        .filter_map(|e| e.split_once('='))
        .find(|(n, _)| *n == name)
        .map_or(Look::Auto, |(_, l)| match l {
            "icon" => Look::Icon,
            "text" => Look::Text,
            "both" => Look::Both,
            _ => Look::Auto,
        })
}

/// The saved looks with button `name` set to `look` (Auto takes it out).
pub fn with_look(saved: &[String], name: &str, look: Look) -> Vec<String> {
    let mut v: Vec<String> = saved
        .iter()
        .filter(|e| e.split_once('=').is_none_or(|(n, _)| n != name))
        .cloned()
        .collect();
    if let Some(w) = look.word() {
        v.push(format!("{name}={w}"));
    }
    v
}

/// The command bar's icon size setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconSize {
    /// Small icons.
    Small,
    /// Medium icons, as they always were.
    Medium,
    /// Large icons.
    Large,
}

/// The bar's pictures, px: small, medium (as they always were) and large.
pub fn icon_px(size: IconSize) -> f32 {
    match size {
        IconSize::Small => 14.0,
        IconSize::Medium => 16.0,
        IconSize::Large => 20.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn pinned_view_items_are_left_out_and_unpinned_ones_stay() {
        let all = ["hidden", "extensions", "dual", "shelf"];
        for key in all {
            assert!(
                !view_item_pinned(true, &s(&[]), key),
                "{key} unpinned: in the menu"
            );
            assert!(
                view_item_pinned(true, &s(&[key]), key),
                "{key} pinned: left out of the menu"
            );
        }
        let pinned = s(&["hidden", "extensions", "dual", "shelf"]);
        assert!(all.iter().all(|k| view_item_pinned(true, &pinned, k)));
        assert!(!view_item_pinned(true, &pinned, "preview"));
        assert!(!view_item_pinned(false, &pinned, "hidden"));
    }

    #[test]
    fn the_right_group_keeps_its_saved_order_and_gets_the_missing_buttons() {
        assert_eq!(
            right_order(&[], false),
            s(&["filter", "sort", "view", "preview"])
        );
        assert_eq!(
            right_order(&s(&["preview", "filter"]), false),
            s(&["preview", "filter", "sort", "view"])
        );
        assert_eq!(
            right_order(&s(&["sort", "preview"]), true),
            s(&["preview", "filter"])
        );
        assert_eq!(
            right_order(&s(&["filter", "preview", "filter"]), false),
            s(&["filter", "preview", "sort", "view"])
        );
    }

    #[test]
    fn an_empty_list_is_the_default_order_and_a_saved_one_keeps_every_button_once() {
        let with_gap = |d: &[&str]| {
            d.iter()
                .chain(Some(&GAP))
                .map(ToString::to_string)
                .collect::<Vec<_>>()
        };
        assert_eq!(order(&[], false), with_gap(&DEFAULT));
        assert_eq!(order(&[], true), with_gap(&DEFAULT_EXPLORER));
        let o = order(
            &s(&["delete", "sep", "cut", "cut", "nonsense", "sort"]),
            false,
        );
        assert_eq!(
            &o[..3],
            &s(&["delete", "sep", "cut"])[..],
            "saved part, each button once, unknown names and Sort (not in this look) out"
        );
        for name in DEFAULT.iter().filter(|n| **n != SEP) {
            assert_eq!(o.iter().filter(|x| x == name).count(), 1, "{name} once");
        }
        assert!(order(&s(&["sort"]), true).starts_with(&s(&["sort"])));
    }

    #[test]
    fn the_gap_is_there_once_and_new_buttons_stay_left_of_it() {
        let o = order(&s(&["cut", "gap", "dual", "shelf", "gap"]), false);
        assert_eq!(o.iter().filter(|x| *x == GAP).count(), 1);
        let gap = o.iter().position(|x| x == GAP).unwrap();
        assert_eq!(&o[gap + 1..], &s(&["dual", "shelf"])[..]);
        assert!(o[..gap].iter().any(|x| x == "copy"));
    }

    #[test]
    fn entries_move_one_place_and_lines_come_and_go() {
        let o = s(&["a", "b", "c"]);
        assert_eq!(moved(&o, 1, true), s(&["b", "a", "c"]));
        assert_eq!(moved(&o, 1, false), s(&["a", "c", "b"]));
        assert_eq!(moved(&o, 0, true), o);
        assert_eq!(moved(&o, 2, false), o);
        assert_eq!(moved(&o, 3, false), o);
        assert_eq!(with_line(&o), s(&["a", "b", "c", "sep"]));
        assert_eq!(without(&s(&["a", "sep", "b"]), 1), s(&["a", "b"]));
    }

    #[test]
    fn lines_never_stand_at_the_ends_or_together() {
        let got = tidy(vec![None, Some(1), None, None, Some(2), None]);
        assert_eq!(got, vec![Some(1), None, Some(2)]);
        assert_eq!(tidy::<u8>(vec![None, None]), Vec::<Option<u8>>::new());
    }

    #[test]
    fn a_buttons_look_is_saved_by_its_name() {
        let saved = with_look(&[], "cut", Look::Both);
        assert_eq!(look_of(&saved, "cut"), Look::Both);
        assert_eq!(look_of(&saved, "copy"), Look::Auto);
        let saved = with_look(&saved, "cut", Look::Text);
        assert_eq!(saved, s(&["cut=text"]));
        assert_eq!(with_look(&saved, "cut", Look::Auto), Vec::<String>::new());
        assert!(!Look::Text.icon() && Look::Text.word_shown(false));
        assert!(Look::Auto.word_shown(true) && !Look::Icon.word_shown(true));
    }

    #[test]
    fn icon_sizes_are_the_three_steps() {
        assert_eq!(icon_px(IconSize::Small), 14.0);
        assert_eq!(icon_px(IconSize::Medium), 16.0);
        assert_eq!(icon_px(IconSize::Large), 20.0);
    }
}
