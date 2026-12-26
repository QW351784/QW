//! Input method text in the file list: typing Chinese, Japanese or Korean characters jumps to the
//! matching file, as in File Explorer.
//!
//! Ported from RustyFiles `rf-app/src/folder_view/list_ime.rs` (MIT). The GPUI input-handler
//! layer, candidate box and keyboard-layout lookup stay in the app; this module owns the pure
//! composition state and the rules that decide whether the keyboard uses an IME and whether a
//! committed text belongs to it (so an ordinary key is not counted twice).

#![forbid(unsafe_code)]

/// The text an input method is composing in the list.
#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub struct Composition {
    /// Letters being composed, shown in the small box over the list.
    pub text: String,
    /// It began while a name was being typed: the chosen text goes on with that search however
    /// long the choosing took.
    pub goes_on: bool,
}

impl Composition {
    /// Whether a composition is in progress.
    pub fn is_open(&self) -> bool {
        !self.text.is_empty()
    }

    /// Starts or updates a composition with the `text` being composed. `goes_on` is used only
    /// when a new composition starts; an update keeps the earlier decision.
    pub fn mark(&mut self, text: &str, goes_on: bool) {
        if !self.is_open() {
            self.goes_on = goes_on;
        }
        self.text = text.to_string();
    }

    /// Takes the finished composition: returns whether text was being composed and whether it
    /// should continue the earlier type-ahead. Leaves the composition empty.
    pub fn take(&mut self) -> (bool, bool) {
        let was_open = self.is_open();
        let goes_on = self.goes_on;
        *self = Self::default();
        (was_open, goes_on)
    }
}

/// Whether the keyboard layout is one of a language written with an input method: Chinese,
/// Japanese or Korean. `id`: the layout's name as Windows gives it, eight hexadecimal digits
/// that end in the language ("00000804").
pub fn writes_with_input_method(id: &str) -> bool {
    let language = id
        .get(id.len().saturating_sub(4)..)
        .and_then(|l| u16::from_str_radix(l, 16).ok());
    // The low ten bits are the language without its country.
    id.len() == 8 && matches!(language.map(|l| l & 0x3ff), Some(0x04 | 0x11 | 0x12))
}

/// Whether a committed text is the input method's. Windows also makes a character of every key
/// the list has handled already, and that one comes the same way: taken too, every letter would
/// count twice. A text that was being composed is the input method's, and so is one in the
/// characters only an input method writes ("【" and "，" come without composing).
pub fn from_input_method(composing: bool, text: &str) -> bool {
    let wide = |c: char| {
        matches!(
            c,
            '\u{1100}'..='\u{11FF}'
                | '\u{2E80}'..='\u{A4CF}'
                | '\u{AC00}'..='\u{D7FF}'
                | '\u{F900}'..='\u{FAFF}'
                | '\u{FE30}'..='\u{FE4F}'
                | '\u{FF00}'..='\u{FFEF}'
                | '\u{20000}'..='\u{3FFFF}'
        )
    };
    !text.is_empty() && !text.chars().any(char::is_control) && (composing || text.chars().any(wide))
}

#[cfg(test)]
mod tests {
    use super::{Composition, from_input_method, writes_with_input_method};

    #[test]
    fn only_the_keyboards_of_languages_written_with_an_input_method_turn_it_on() {
        for id in [
            "00000804", "00000404", "00000C04", "E0200804", "00000411", "00000412",
        ] {
            assert!(writes_with_input_method(id), "{id}");
        }
        // US, Turkish Q, Polish, German; what GPUI says when Windows gives no name; other systems' names
        for id in [
            "00000409",
            "0000041F",
            "00000415",
            "00000407",
            "unknown",
            "",
            "com.apple.keylayout.US",
            "拼音",
        ] {
            assert!(!writes_with_input_method(id), "{id}");
        }
    }

    #[test]
    fn a_key_the_list_has_handled_does_not_count_again() {
        for typed in ["p", "P", "ş", "é", " ", "\r", "\u{8}", ""] {
            assert!(!from_input_method(false, typed), "{typed:?}");
        }
    }

    #[test]
    fn what_an_input_method_writes_is_taken() {
        for chosen in ["苹果", "りんご", "사과", "【", "，"] {
            assert!(from_input_method(false, chosen), "{chosen}");
        }
        assert!(
            from_input_method(true, "ping"),
            "Enter leaves the letters as they are"
        );
        assert!(!from_input_method(true, ""), "Escape: nothing was chosen");
    }

    #[test]
    fn composition_keeps_its_goes_on_choice_until_taken() {
        let mut c = Composition::default();
        assert!(!c.is_open());
        c.mark("pin", true);
        assert!(c.is_open() && c.goes_on && c.text == "pin");
        c.mark("ping", false);
        assert_eq!(c.text, "ping");
        assert!(c.goes_on, "an update keeps the earlier decision");
        assert_eq!(c.take(), (true, true));
        assert!(!c.is_open() && c.text.is_empty());
        c.mark("你", false);
        assert_eq!(c.take(), (true, false));
    }
}
