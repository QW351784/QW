//! The emoji panel's text tabs: kaomoji and symbols pasted with their exact spacing and
//! punctuation, the tab model and keyboard navigation between the four tabs.
//!
//! The GPUI view, the clipboard-history tab data and panel-mode mapping stay in the app; this
//! module keeps the pure tab rules and the built-in kaomoji/symbol tables. Ported from RustyFiles
//! `rf-app/src/emoji_panel/tabs.rs` (MIT).

#![forbid(unsafe_code)]

/// Which panel a global shortcut opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    /// The emoji panel (Win+.).
    Emoji,
    /// The clipboard history panel (Win+V).
    Clipboard,
}

/// What the panel's search field does in a tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelMode {
    /// Typed text searches the tab's choices.
    Search,
    /// Typed text does nothing; the tab is browsed with arrows.
    Browse,
    /// The clipboard history's own mode.
    Clipboard,
}

/// A key that moves between the tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavKey {
    /// Home: first tab.
    Home,
    /// End: last tab.
    End,
    /// Left arrow.
    Left,
    /// Right arrow.
    Right,
    /// Any other key: stay.
    Other,
}

/// One tab of the emoji panel, in strip order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    /// Emoji faces.
    Emoji,
    /// Text faces (kaomoji).
    Kaomoji,
    /// Punctuation, math, arrows, currencies, Greek and shapes.
    Symbols,
    /// Clipboard history.
    Clipboard,
}

impl Tab {
    /// All four tabs, in strip order.
    pub const ALL: [Self; 4] = [Self::Emoji, Self::Kaomoji, Self::Symbols, Self::Clipboard];

    /// The tab a global shortcut opens.
    #[must_use]
    pub fn shortcut(view: View) -> Self {
        match view {
            View::Emoji => Self::Emoji,
            View::Clipboard => Self::Clipboard,
        }
    }

    /// What typed text does in this tab.
    #[must_use]
    pub fn mode(self) -> PanelMode {
        match self {
            Self::Emoji => PanelMode::Search,
            Self::Clipboard => PanelMode::Clipboard,
            Self::Kaomoji | Self::Symbols => PanelMode::Browse,
        }
    }

    /// The tab reached from this one with `key`, wrapping around; `rtl` mirrors Left and Right.
    #[must_use]
    pub fn step(self, key: NavKey, rtl: bool) -> Self {
        let i = self as usize;
        match key {
            NavKey::Home => Self::Emoji,
            NavKey::End => Self::Clipboard,
            NavKey::Left | NavKey::Right if (key == NavKey::Left) != rtl => Self::ALL[(i + 3) % 4],
            NavKey::Left | NavKey::Right => Self::ALL[(i + 1) % 4],
            NavKey::Other => self,
        }
    }
}

/// Kaomoji groups: happy, love, sad, angry, surprised, animals.
pub const FACES: [&[&str]; 6] = [
    &[
        "(＾▽＾)",
        "(◕‿◕)",
        "(≧▽≦)",
        "(⌒‿⌒)",
        "(´｡• ᵕ •｡')",
        "(•‿•)",
        "ヽ(・∀・)ﾉ",
        "(⌒▽⌒)☆",
        "(*^ω^)",
        "(๑˃ᴗ˂)ﻭ",
        "٩(◕‿◕｡)۶",
        "＼(＾▽＾)／",
    ],
    &[
        "(♡‿♡)",
        "(´♡‿♡')",
        "(♥ω♥*)",
        "(っ˘з(˘⌣˘ )",
        "♡( ◡‿◡ )",
        "( ˘ ³˘)♥",
        "(づ｡◕‿‿◕｡)づ",
        "(｡♥‿♥｡)",
        "♡＾▽＾♡",
        "( ˶ᵔ ᵕ ᵔ˶ )",
    ],
    &[
        "(╥﹏╥)",
        "(T_T)",
        "(；ω；)",
        "(｡•́︿•̀｡)",
        "(ಥ﹏ಥ)",
        "(ノ_<。)",
        "(╯︵╰,)",
        "(つω'｡)",
        "(｡•́︵•̀｡)",
        "(；⌣̀_⌣́)",
    ],
    &[
        "(╯°□°)╯︵ ┻━┻",
        "┬─┬ ノ( ゜-゜ノ)",
        "(ಠ_ಠ)",
        "(¬_¬)",
        "(눈_눈)",
        "(＃￣ω￣)",
        "(ง •̀_•́)ง",
        "(＃＞＜)",
        "(╬ Ò﹏Ó)",
        "凸(￣ヘ￣)",
    ],
    &[
        r"¯\_(ツ)_/¯",
        "(⊙_⊙)",
        "(・_・ヾ",
        "(°ロ°) !",
        "(・・;)",
        "(ー_ーゞ",
        "(・・ ) ?",
        "(⊙.☉)7",
        "(＠_＠)",
        "(￣～￣;)",
    ],
    &[
        "(=^･ω･^=)",
        "ʕ•ᴥ•ʔ",
        "U・ᴥ・U",
        "(=^‥^=)",
        "(•ө•)",
        "(ᵔᴥᵔ)",
        "／(•ㅅ•)＼",
        "(=①ω①=)",
        "ʕっ•ᴥ•ʔっ",
        "ฅ^•ﻌ•^ฅ",
    ],
];

/// Symbol groups: punctuation, math, arrows, currencies, Greek letters, shapes.
pub const SYMBOLS: [&str; 6] = [
    "…·•‣⁃—–―‘’“”«»‹›„‟‚′″¡¿§¶†‡※©®™°",
    "±×÷−≈≠≤≥∞√∑∏∫∂∆∇∈∉∅∩∪⊂⊃∧∨¬∀∃∴∵∝≡",
    "←↑→↓↔↕↖↗↘↙⇐⇑⇒⇓⇔⇕↩↪↺↻↰↱↲↳➜➝➞➟➠➤➥➦",
    // ₿ is Bitcoin; Ӿ (U+04FE) is the sign nano.org uses for Nano (XNO).
    "₺€£¥$¢₹₽₩₴₫₪฿₱₦₡₲₵₸₿Ӿ¤ƒ₭₮₨₼₾₢",
    "αβγδεζηθικλμνξοπρστυφχψωΓΔΘΛΞΠΣΩ",
    "●○◐◑◉◎■□▪▫▲△▼▽◆◇◀▶★☆♥♡♠♣♦✓✔✗✘♪♫♬",
];

/// The built-in choices of a text tab, grouped: six kaomoji groups or six symbol groups (one
/// character each).
pub fn text_groups(faces: bool) -> Vec<Vec<String>> {
    if faces {
        FACES
            .iter()
            .map(|group| group.iter().map(|s| (*s).to_string()).collect())
            .collect()
    } else {
        SYMBOLS
            .iter()
            .map(|group| group.chars().map(String::from).collect())
            .collect()
    }
}

/// The built-in choices of a text tab, flattened in strip order.
pub fn text_items(faces: bool) -> Vec<String> {
    text_groups(faces).into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use crate::fast::Set as HashSet;

    use super::{NavKey, PanelMode, Tab, View, text_groups, text_items};

    #[test]
    fn tabs_wrap_and_mirror() {
        for tab in Tab::ALL {
            assert_eq!(
                tab.step(NavKey::Right, false).step(NavKey::Right, true),
                tab
            );
        }
        assert_eq!(Tab::Emoji.step(NavKey::Left, false), Tab::Clipboard);
        assert_eq!(Tab::Clipboard.step(NavKey::Right, false), Tab::Emoji);
        assert_eq!(Tab::Kaomoji.step(NavKey::Home, false), Tab::Emoji);
        assert_eq!(Tab::Kaomoji.step(NavKey::End, true), Tab::Clipboard);
        assert_eq!(Tab::Symbols.step(NavKey::Other, false), Tab::Symbols);
    }

    #[test]
    fn shortcuts_and_modes_follow_the_tab() {
        assert_eq!(Tab::shortcut(View::Emoji), Tab::Emoji);
        assert_eq!(Tab::shortcut(View::Clipboard), Tab::Clipboard);
        assert_eq!(Tab::Emoji.mode(), PanelMode::Search);
        assert_eq!(Tab::Clipboard.mode(), PanelMode::Clipboard);
        assert_eq!(Tab::Kaomoji.mode(), PanelMode::Browse);
        assert_eq!(Tab::Symbols.mode(), PanelMode::Browse);
    }

    #[test]
    fn literal_text_keeps_every_choice_unique_and_grouped() {
        assert_eq!(text_items(true).len(), 62);
        assert_eq!(text_items(false).len(), 189);
        for faces in [false, true] {
            let groups = text_groups(faces);
            let items = text_items(faces);
            assert_eq!(groups.len(), 6);
            assert!(groups.iter().all(|g| !g.is_empty()));
            assert_eq!(groups.iter().map(Vec::len).sum::<usize>(), items.len());
            assert_eq!(
                items.iter().collect::<HashSet<_>>().len(),
                items.len(),
                "no duplicate choice"
            );
            assert_eq!(items.concat(), items.join(""));
        }
        // sample literal text survives exactly
        assert!(text_items(true).iter().any(|s| s == r"¯\_(ツ)_/¯"));
        assert!(text_items(true).iter().any(|s| s == "(╯°□°)╯︵ ┻━┻"));
        assert!(text_items(false).iter().any(|s| s == "₺"));
        assert!(text_items(false).iter().any(|s| s == "Ӿ"));
    }
}
