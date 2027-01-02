//! Font coverage: an emoji is shown only when the local emoji font maps every non-joiner
//! character of its sequence and its release is not newer than the newest fully mapped release.
//!
//! Ported from RustyFiles `rf-app/src/emoji_panel/coverage.rs` (MIT).

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::hash::BuildHasher;

use super::EmojiEntry;

// Joiners and presentation selectors control shaping without needing a glyph.
fn characters(sequence: &str) -> impl Iterator<Item = char> + '_ {
    sequence
        .chars()
        .filter(|&c| !matches!(c, '\u{200d}' | '\u{fe0f}'))
}

/// The newest release whose sampled single-codepoint entries are all mapped.
fn cutoff(samples: impl Iterator<Item = (u8, bool)>) -> u8 {
    let mut versions = BTreeMap::new();
    for (version, mapped) in samples {
        *versions.entry(version).or_insert(true) &= mapped;
    }
    versions
        .into_iter()
        .rev()
        .find(|&(_, complete)| complete)
        .map_or(0, |(v, _)| v)
}

/// Marks each entry supported when no newer font gap and no missing component blocks it.
/// Flags are always left out: Segoe UI Emoji has the regional indicator letters but no flag
/// ligatures, so a flag would otherwise show as two letters.
pub fn filter<S: BuildHasher>(
    entries: &mut [EmojiEntry],
    mapped: &std::collections::HashSet<char, S>,
) {
    let limit = cutoff(entries.iter().filter_map(|entry| {
        let mut chars = characters(&entry.sequence);
        let first = chars.next()?;
        chars
            .next()
            .is_none()
            .then(|| (entry.version, mapped.contains(&first)))
    }));
    for entry in entries {
        let flag = entry
            .sequence
            .starts_with(|c| ('\u{1f1e6}'..='\u{1f1ff}').contains(&c));
        entry.supported = !flag
            && entry.version <= limit
            && characters(&entry.sequence).all(|c| mapped.contains(&c));
    }
}

#[cfg(test)]
mod tests {
    use super::{EmojiEntry, cutoff, filter};

    fn entry(sequence: &str, version: u8) -> EmojiEntry {
        EmojiEntry {
            sequence: sequence.into(),
            version,
            supported: true,
            group: 0,
            subgroup: 0,
            family: 0,
        }
    }

    #[test]
    fn newest_complete_release_wins_even_when_the_list_is_out_of_order() {
        let samples = [
            (150, true),
            (6, false),
            (140, true),
            (150, false),
            (140, true),
        ];
        assert_eq!(cutoff(samples.into_iter()), 140);
        assert_eq!(cutoff(samples.into_iter().rev()), 140);
        assert_eq!(cutoff([(6, false)].into_iter()), 0);
    }

    #[test]
    fn a_sequence_needs_both_its_release_and_its_components() {
        let mut entries = [
            ("❤️", 6),
            ("🔥", 6),
            ("❤️‍🔥", 131),
            ("🫠", 140),
            ("👋", 6),
            ("👋🏻", 10),
            ("😀", 10),
            ("🇹🇷", 6),
        ]
        .map(|(sequence, version)| entry(sequence, version));
        let mut mapped: crate::fast::Set<char> = "❤🔥👋😀🇹".chars().collect();
        filter(&mut entries, &mapped);
        assert_eq!(
            entries.each_ref().map(|e| e.supported),
            [true, true, false, false, true, false, true, false]
        );
        mapped.extend("🫠🏻🇷".chars());
        filter(&mut entries, &mapped);
        assert!(
            entries
                .iter()
                .all(|e| e.supported == (&*e.sequence != "🇹🇷"))
        );
    }
}
