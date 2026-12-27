//! Pure Mandarin sort-name eligibility rules for the Start index.
//! Dynamic ICU transliteration (`icu.dll` / `icuin.dll`) stays in the Windows application layer.

#![forbid(unsafe_code)]
#![expect(missing_docs, reason = "ported upstream pure dock rules")]

/// Whether a character is a Han ideograph (including compatibility and supplementary blocks).
pub fn is_han(c: char) -> bool {
    matches!(
        c as u32,
        0x3007 | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff | 0x20000..=0x2fa1f | 0x30000..=0x323af
    )
}

/// Trim a display name and return whether it should get a Mandarin sort name.
pub fn wants_sort_name(name: &str) -> bool {
    let name = name.trim();
    name.chars().next().is_some_and(is_han)
}

/// Whether a converted ICU key is usable as a sort key: non-empty, starting with an ASCII letter.
pub fn valid_sort_key(key: &str) -> bool {
    key.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_names_starting_with_a_han_character_want_a_sort_name() {
        assert!(wants_sort_name("小米互联服务"));
        assert!(wants_sort_name("  微信"));
        assert!(!wants_sort_name("WeChat"));
        assert!(!wants_sort_name("  "));
        assert!(wants_sort_name("〇〇"));
        assert!(!wants_sort_name("1Password"));
    }

    #[test]
    fn han_ranges_cover_bmp_compatibility_and_supplementary() {
        for c in ['一', '㐀', '豈', '𠀀', '𰀀', '\u{3007}'] {
            assert!(is_han(c), "{c:?} U+{:04X}", c as u32);
        }
        for c in ['A', '1', 'あ', '한', ' ', 'Ω'] {
            assert!(!is_han(c), "{c:?}");
        }
    }

    #[test]
    fn sort_keys_must_start_with_an_ascii_letter() {
        assert!(valid_sort_key("xiao mi"));
        assert!(valid_sort_key("Z"));
        assert!(!valid_sort_key(""));
        assert!(!valid_sort_key(" 1"));
        assert!(!valid_sort_key(" x"));
        assert!(!valid_sort_key("小"));
    }
}
