//! Pure parts of the emoji picker panel: font-coverage filtering, recent/tone preferences and the
//! multi-language search ranking.
//!
//! Ported from RustyFiles `rf-app/src/emoji_panel/{mod,coverage,history,search}.rs` (MIT). The
//! packed emoji data files, GPUI view, clipboard paste and Windows font probing stay in the app;
//! this module keeps the data shape and the rules that can be tested on any platform.

#![forbid(unsafe_code)]

pub mod coverage;
pub mod history;
pub mod search;

/// One emoji row: the exact sequence to draw/paste, its grouping and the version info needed by
/// font coverage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmojiEntry {
    /// Exact emoji sequence (including joiners and variation selectors).
    pub sequence: Box<str>,
    /// Emoji version in tenths (e.g. 140 for Emoji 14.0).
    pub version: u8,
    /// Whether the local emoji font can render it; filled by [`coverage::filter`].
    pub supported: bool,
    /// Top-level group number.
    pub group: u8,
    /// Subgroup number.
    pub subgroup: u8,
    /// Index of the base row for skin-tone variants and other family members.
    pub family: usize,
}

/// One language's display name and tab-separated keywords for a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Words<'a> {
    /// Display name.
    pub name: &'a str,
    /// Tab-separated keywords.
    pub keywords: &'a str,
}

impl<'a> Words<'a> {
    /// Parses one packed row: `name<TAB>keyword<TAB>keyword...`.
    pub fn parse(row: &'a str) -> Self {
        let (name, keywords) = row.split_once('\t').unwrap_or((row, ""));
        Self { name, keywords }
    }

    /// Iterates the non-empty keywords.
    pub fn keywords(&self) -> impl Iterator<Item = &'a str> {
        self.keywords.split_terminator('\t')
    }
}
