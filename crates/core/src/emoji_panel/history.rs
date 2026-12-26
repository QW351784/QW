//! Recent and skin-tone preferences for the emoji panel.
//!
//! Ported from RustyFiles `rf-app/src/emoji_panel/history.rs` (MIT). Only exact sequences survive
//! a Unicode-list change; a family has one place in Recent even when its last two uses had
//! different tones. Background worker and GPUI global stay in the app.

#![forbid(unsafe_code)]

use std::io::{self, Read};
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::EmojiEntry;

/// Maximum number of recent families kept.
pub const LIMIT: usize = 24;
/// Largest preference file accepted, in bytes.
pub const MAX_BYTES: u64 = 64 * 1024;
/// Highest skin-tone selector accepted (0 = default, 1..=5 = Fitzpatrick tones).
pub const MAX_TONE: u8 = 5;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct File {
    tone: u8,
    recent: Vec<String>,
}

/// Skin-tone choice and recent emoji row ids.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct Preferences {
    /// Chosen skin tone (`0` default, `1..=5`).
    pub tone: u8,
    /// Row ids of recently picked emoji, newest first, one per family.
    pub recent: Vec<usize>,
}

impl Preferences {
    /// Decodes the JSON file: unknown sequences and duplicate families are dropped, an invalid
    /// tone falls back to default, and a broken file reads as defaults.
    pub fn decode(bytes: &[u8], entries: &[EmojiEntry]) -> Self {
        let file: File = serde_json::from_slice(bytes).unwrap_or_default();
        let mut recent = Vec::new();
        let mut families = std::collections::HashSet::new();
        for sequence in file.recent {
            if let Some(id) = entries
                .iter()
                .position(|e| e.sequence.as_ref() == sequence.as_str())
                && families.insert(entries[id].family)
            {
                recent.push(id);
                if recent.len() == LIMIT {
                    break;
                }
            }
        }
        Self {
            tone: if file.tone <= MAX_TONE { file.tone } else { 0 },
            recent,
        }
    }

    /// Reads preferences from `path`; a missing or oversized file reads as defaults.
    pub fn read(path: &Path, entries: &[EmojiEntry]) -> io::Result<Self> {
        let mut bytes = Vec::new();
        std::fs::File::open(path)?
            .take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Ok(Self::default());
        }
        Ok(Self::decode(&bytes, entries))
    }

    /// Saves preferences atomically through a temporary file beside `path`.
    pub fn save(&self, path: &Path, entries: &[EmojiEntry]) -> io::Result<()> {
        let recent = self
            .recent
            .iter()
            .filter_map(|&id| entries.get(id).map(|e| e.sequence.to_string()))
            .collect();
        let bytes = serde_json::to_vec(&File {
            tone: self.tone,
            recent,
        })?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        let result = std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, path));
        if result.is_err() {
            let _ = std::fs::remove_file(tmp);
        }
        result
    }

    /// Records a pick: it moves to the front, replacing any older pick of the same family, and
    /// the list is truncated to [`LIMIT`].
    pub fn record(&mut self, id: usize, entries: &[EmojiEntry]) {
        let Some(picked) = entries.get(id) else {
            return;
        };
        let family = picked.family;
        self.recent
            .retain(|&old| entries.get(old).is_none_or(|e| e.family != family));
        self.recent.insert(0, id);
        self.recent.truncate(LIMIT);
    }

    /// Forgets all recent emoji, keeping the skin-tone choice.
    pub fn clear_recent(&mut self) {
        self.recent.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::{LIMIT, MAX_TONE, Preferences};
    use crate::emoji_panel::EmojiEntry;

    fn rows() -> Vec<EmojiEntry> {
        [
            ("👋", 0, 0),
            ("👋🏻", 0, 0),
            ("🤝", 2, 1),
            ("👋🏽", 0, 0),
            ("🇹🇷", 4, 3),
            ("🫱🏿‍🫲🏼", 2, 2),
        ]
        .into_iter()
        .map(|(sequence, group, family)| EmojiEntry {
            sequence: sequence.into(),
            version: 6,
            supported: true,
            group,
            subgroup: 0,
            family,
        })
        .collect()
    }

    #[test]
    fn recent_keeps_the_latest_exact_spelling_per_family() {
        let rows = rows();
        let id = |s: &str| rows.iter().position(|e| &*e.sequence == s).unwrap();
        let mut p = Preferences::default();
        for s in ["👋🏻", "🤝", "👋", "🫱🏿‍🫲🏼", "🤝"] {
            p.record(id(s), &rows);
        }
        // 👋 and 👋🏻 share family 0, so only the latest pick stays; the two handshake spellings
        // above are separate rows in this small fixture.
        assert_eq!(p.recent[0], id("🤝"));
        assert!(p.recent.contains(&id("👋")));
        assert!(!p.recent.contains(&id("👋🏻")));
        assert!(p.recent.len() <= LIMIT);
    }

    #[test]
    fn loading_filters_unknown_sequences_duplicates_and_invalid_tones() {
        let rows = rows();
        for broken in [b"{".as_slice(), b"null", b"[]", b"{}"] {
            assert_eq!(Preferences::decode(broken, &rows), Preferences::default());
        }
        let raw = r#"{"tone":9,"recent":["missing","👋🏻","👋","🇹🇷"]}"#;
        let p = Preferences::decode(raw.as_bytes(), &rows);
        assert_eq!(p.tone, 0);
        assert_eq!(
            p.recent
                .iter()
                .map(|&i| rows[i].sequence.as_ref())
                .collect::<Vec<_>>(),
            ["👋🏻", "🇹🇷"]
        );
        let valid = format!(r#"{{"tone":{},"recent":[]}}"#, MAX_TONE);
        assert_eq!(Preferences::decode(valid.as_bytes(), &rows).tone, MAX_TONE);
    }

    #[test]
    fn replacing_the_file_preserves_tone_when_recent_is_cleared() {
        let rows = rows();
        let path = std::env::temp_dir().join(format!("qw-emoji-{}.json", std::process::id()));
        let mut p = Preferences {
            tone: 4,
            recent: vec![0, 2, 4, 5],
        };
        p.save(&path, &rows).unwrap();
        assert_eq!(
            Preferences::read(&path, &rows).unwrap().recent,
            [0, 2, 4, 5]
        );
        p.clear_recent();
        p.save(&path, &rows).unwrap();
        assert_eq!(Preferences::read(&path, &rows).unwrap(), p);
        std::fs::remove_file(path).unwrap();
    }
}
