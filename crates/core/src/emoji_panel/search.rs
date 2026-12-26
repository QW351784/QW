//! Multi-language emoji search: exact sequence first, then folded name/keyword tiers.
//!
//! Ported from RustyFiles `rf-app/src/emoji_panel/search.rs` (MIT). The app builds one
//! [`Terms`] pair per row for the active language and English; this module owns the ranking.

#![forbid(unsafe_code)]

use super::{EmojiEntry, Words};
use crate::emoji::fold;

/// Folded display name and keywords of one row in one language.
#[derive(Debug, Clone)]
pub struct Terms {
    /// Folded display name.
    pub name: String,
    /// Folded keywords joined by spaces.
    pub keywords: String,
}

impl Terms {
    /// Folds a packed row's name and keywords for searching.
    pub fn new(words: Words<'_>) -> Self {
        Self {
            name: fold(words.name),
            keywords: fold(&words.keywords().collect::<Vec<_>>().join(" ")),
        }
    }

    fn tier(&self, word: &str) -> u8 {
        if self.name.split(' ').any(|w| w.starts_with(word)) {
            1
        } else if self.keywords.split(' ').any(|w| w.starts_with(word)) {
            2
        } else if self.name.contains(word) || self.keywords.contains(word) {
            3
        } else {
            4
        }
    }
}

/// Sort key of a search hit: lower is better. Fields mirror the source's `(tier, !phrase,
/// local_worse)` tuple.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct MatchRank {
    /// 0 exact name, 1..=3 progressively weaker tier, 4 no match.
    pub tier: u8,
    /// `true` when the query is not a prefix of either name.
    pub not_phrase: bool,
    /// `true` when the local-language tier is weaker than the best English/local tier.
    pub local_worse: bool,
}

/// Scores a row against `query` and its folded words. Exact name is rank 0; otherwise the best
/// English tier bounds the score, phrase prefix breaks ties, then the local-language tier.
pub fn rank(terms: &[Terms; 2], query: &str, words: &[&str]) -> Option<MatchRank> {
    let [local, en] = terms;
    if local.name == query || en.name == query {
        return Some(MatchRank {
            tier: 0,
            not_phrase: false,
            local_worse: local.name != query,
        });
    }
    let (mut tier, mut local_tier) = (1, 1);
    for &word in words {
        let here = local.tier(word);
        local_tier = local_tier.max(here);
        tier = tier.max(here.min(en.tier(word)));
        if tier == 4 {
            return None;
        }
    }
    let phrase = local.name.starts_with(query) || en.name.starts_with(query);
    Some(MatchRank {
        tier,
        not_phrase: !phrase,
        local_worse: local_tier > tier,
    })
}

/// Finds supported rows matching `input`. `terms` is aligned with `entries`, each `[local,
/// english]`. A literal emoji sequence wins as the only hit. Results are ordered by
/// [`MatchRank`], then family and row id, one best row per family.
pub fn find(entries: &[EmojiEntry], terms: &[[Terms; 2]], input: &str) -> Vec<usize> {
    let literal = input.trim().replace('\u{fe0f}', "");
    if let Some(id) = entries.iter().position(|e| {
        e.sequence
            .chars()
            .filter(|c| *c != '\u{fe0f}')
            .eq(literal.chars())
    }) {
        return if entries[id].supported {
            vec![id]
        } else {
            Vec::new()
        };
    }
    let query = fold(input);
    if query.is_empty() {
        return Vec::new();
    }
    let words: Vec<_> = query.split(' ').collect();
    let mut best: Vec<Option<(MatchRank, usize, usize)>> = vec![None; entries.len()];
    for (id, entry) in entries.iter().enumerate() {
        if !entry.supported {
            continue;
        }
        let Some(row_terms) = terms.get(id) else {
            continue;
        };
        let family = entry.family;
        // A short prefix such as "a" would otherwise turn hundreds of people into their light
        // variant. The list always puts the base first.
        if id != family && !row_terms.iter().any(|t| t.name == query) {
            let base_strong = terms
                .get(family)
                .is_some_and(|base| words.iter().any(|w| base.iter().any(|t| t.tier(w) <= 2)));
            if best
                .get(family)
                .is_some_and(|b| b.as_ref().is_some_and(|(_, _, choice)| *choice == family))
                || words.len() < 2
                || !base_strong
            {
                continue;
            }
        }
        if let Some(score) = rank(row_terms, &query, &words) {
            let hit = (score, family, id);
            if let Some(slot) = best.get_mut(family)
                && slot.is_none_or(|old| hit < old)
            {
                *slot = Some(hit);
            }
        }
    }
    let mut hits: Vec<_> = best.into_iter().flatten().collect();
    hits.sort_unstable();
    hits.into_iter().map(|(_, _, id)| id).collect()
}

#[cfg(test)]
mod tests {
    use super::{MatchRank, Terms, find, rank};
    use crate::emoji_panel::{EmojiEntry, Words};

    fn terms(name: &str, keywords: &str) -> Terms {
        Terms::new(Words { name, keywords })
    }

    fn row(sequence: &str, name: &str, keywords: &str) -> (EmojiEntry, [Terms; 2]) {
        (
            EmojiEntry {
                sequence: sequence.into(),
                version: 6,
                supported: true,
                group: 0,
                subgroup: 0,
                family: 0,
            },
            [terms(name, keywords), terms(name, keywords)],
        )
    }

    #[test]
    fn a_better_english_tier_wins_then_phrase_then_language() {
        let score = |local: &str, en: &str, kw: &str| {
            rank(&[terms(local, kw), terms(en, "")], "red", &["red"]).unwrap()
        };
        let ordered = [
            score("red", "", ""),
            score("red fox", "red", ""),
            score("red fox", "", ""),
            score("fox red", "", ""),
            score("", "fox red", ""),
            score("", "", "fox red"),
            score("tired", "", ""),
        ];
        assert!(ordered.windows(2).all(|w| w[0] < w[1]), "{ordered:?}");
    }

    #[test]
    fn literal_sequence_wins_and_hidden_rows_are_absent() {
        let (a, ta) = row("❤️", "red heart", "love");
        let (b, tb) = row("🔥", "fire", "hot");
        let mut c = row("❤️‍🔥", "heart on fire", "love hot").0;
        c.supported = false;
        let tc = [
            terms("heart on fire", "love hot"),
            terms("heart on fire", "love hot"),
        ];
        let entries = vec![a, b, c];
        let terms = vec![ta, tb, tc];
        assert_eq!(find(&entries, &terms, "❤"), vec![0]);
        assert_eq!(find(&entries, &terms, "red heart"), vec![0]);
        assert!(find(&entries, &terms, "❤️‍🔥").is_empty());
        assert!(find(&entries, &terms, "heart fire zzz").is_empty());
        assert!(find(&entries, &terms, "...").is_empty());
    }

    #[test]
    fn exact_name_beats_prefix_and_prefix_beats_contains() {
        assert!(
            MatchRank {
                tier: 0,
                not_phrase: false,
                local_worse: true
            } < MatchRank {
                tier: 1,
                not_phrase: false,
                local_worse: false
            }
        );
        assert!(
            MatchRank {
                tier: 1,
                not_phrase: false,
                local_worse: true
            } < MatchRank {
                tier: 1,
                not_phrase: true,
                local_worse: false
            }
        );
    }
}
