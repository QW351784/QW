//! Key-event vocabulary for the window switcher: mapping toolkit key names to the chord's keys
//! and building an injected key-down input.
//!
//! Ported from RustyFiles `rf-app/src/shell/switcher/keys.rs` (MIT). The real global chord comes
//! from a keyboard hook and stays in the app/platform layer.

#![forbid(unsafe_code)]

/// A key as the switcher chord understands it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// Tab.
    Tab,
    /// Back quote / grave accent (the "same app" key).
    Grave,
    /// Left arrow.
    Left,
    /// Right arrow.
    Right,
    /// Up arrow.
    Up,
    /// Down arrow.
    Down,
    /// Enter.
    Enter,
    /// Escape.
    Escape,
    /// Close the current window (`W` or Delete).
    Close,
    /// Alt modifier key.
    Alt,
    /// Any other key.
    Other,
}

/// One key input event for the switcher.
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors a keyboard event's modifier and injection flags"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyInput {
    /// Which key.
    pub key: Key,
    /// True for key-down, false for key-up.
    pub down: bool,
    /// Shift modifier.
    pub shift: bool,
    /// Alt modifier.
    pub alt: bool,
    /// Whether the event was injected by QW itself.
    pub injected: bool,
}

/// The chord's key for the toolkits's key name. The "same app" key is the back quote; on layouts
/// where that key types something else the toolkit names it differently and it is just another key.
#[must_use]
pub fn key_of(name: &str) -> Key {
    match name {
        "tab" => Key::Tab,
        "`" => Key::Grave,
        "left" => Key::Left,
        "right" => Key::Right,
        "up" => Key::Up,
        "down" => Key::Down,
        "enter" => Key::Enter,
        "escape" => Key::Escape,
        "w" | "delete" => Key::Close,
        "alt" => Key::Alt,
        _ => Key::Other,
    }
}

/// A key press in the switcher's window.
#[must_use]
pub fn key_down(name: &str, shift: bool, alt: bool) -> KeyInput {
    KeyInput {
        key: key_of(name),
        down: true,
        shift,
        alt,
        injected: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_names_gpui_gives_map_to_the_chords_keys() {
        assert_eq!(key_of("tab"), Key::Tab);
        assert_eq!(key_of("escape"), Key::Escape);
        assert_eq!(key_of("enter"), Key::Enter);
        assert_eq!(key_of("`"), Key::Grave);
        for (n, k) in [
            ("left", Key::Left),
            ("right", Key::Right),
            ("up", Key::Up),
            ("down", Key::Down),
        ] {
            assert_eq!(key_of(n), k);
        }
        assert_eq!((key_of("w"), key_of("delete")), (Key::Close, Key::Close));
        assert_eq!(key_of("a"), Key::Other);
        assert_eq!(key_of(""), Key::Other);
    }

    #[test]
    fn a_press_carries_the_modifiers() {
        let k = key_down("tab", true, true);
        assert!(k.down && k.shift && k.alt && !k.injected);
        assert_eq!(k.key, Key::Tab);
    }
}
