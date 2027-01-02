//! Shortcut editor logic (Settings → Keyboard shortcuts): keys recorded from a press, how they
//! are shown, and which commands clash.
//!
//! Capturing itself uses a keystroke interceptor in the app, so the pressed keys never reach
//! their current action. Escape cancels. A binding is stored in `settings.toml` → `[keybindings]`
//! and every shortcut is bound anew at once: a custom shortcut replaces the command's built-in
//! ones, Delete/Backspace alone clears a command's shortcut (`none:<action>`), and a reset brings
//! the built-in keys back. This module keeps only the pure parts, parameterised over layout
//! lookup and command lists. Ported from RustyFiles `rf-app/src/keymap_editor.rs` (MIT).

#![forbid(unsafe_code)]

use crate::fast::Map as HashMap;

/// Prefix of the entry that takes a command's shortcut away. Any entry for a command drops its
/// built-in keys; this one binds no key.
pub const CLEARED: &str = "none:";

const MODIFIER_KEYS: [&str; 6] = ["control", "shift", "alt", "platform", "function", ""];

/// The modifier flags of one key press, as the platform reports them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors the platform's modifier flags one to one"
)]
pub struct Modifiers {
    /// Control.
    pub control: bool,
    /// Shift.
    pub shift: bool,
    /// Alt.
    pub alt: bool,
    /// The platform key (Windows / Super).
    pub platform: bool,
}

/// `ctrl-shift-k` from a key press, or `None` for a modifier-only press.
#[must_use]
pub fn keys_of(key: &str, modifiers: Modifiers) -> Option<String> {
    if MODIFIER_KEYS.contains(&key) {
        return None;
    }
    let mut s = String::new();
    if modifiers.control {
        s.push_str("ctrl-");
    }
    if modifiers.alt {
        s.push_str("alt-");
    }
    if modifiers.shift {
        s.push_str("shift-");
    }
    if modifiers.platform {
        s.push_str("win-");
    }
    s.push_str(key);
    Some(s)
}

/// The entry that clears `action`'s shortcut (Delete or Backspace while recording).
#[must_use]
pub fn cleared_key(action: &str) -> String {
    format!("{CLEARED}{action}")
}

/// Whether `keys` is a cleared-shortcut entry.
#[must_use]
pub fn is_cleared(keys: &str) -> bool {
    keys.starts_with(CLEARED)
}

/// `ctrl-shift-k` → `Ctrl+Shift+K` (as shown in the UI); a cleared entry shows as `—`.
#[must_use]
pub fn pretty(keys: &str) -> String {
    if is_cleared(keys) {
        return "—".into();
    }
    // "ctrl--" means Ctrl + minus: keep the trailing '-' as the key
    if let Some(mods) = keys.strip_suffix("--") {
        let head = pretty(mods);
        return if head.is_empty() {
            "-".into()
        } else {
            format!("{head}+-")
        };
    }
    keys.split('-')
        .map(|p| match p {
            "ctrl" => "Ctrl".to_string(),
            "alt" => "Alt".to_string(),
            "shift" => "Shift".to_string(),
            "win" => "Win".to_string(),
            k if k.chars().count() == 1 => k.to_uppercase(),
            k => {
                let mut c = k.chars();
                c.next().map_or_else(String::new, |f| {
                    f.to_uppercase().collect::<String>() + c.as_str()
                })
            }
        })
        .collect::<Vec<_>>()
        .join("+")
}

/// A shortcut as compared between commands: `Ctrl+Shift+K` and `ctrl-shift-k` are the same, as
/// are the arrows and `Del` of the built-in list and the names the platform gives those keys.
#[must_use]
pub fn canon(shown: &str) -> String {
    shown
        .to_lowercase()
        .split('+')
        .map(|k| match k.trim() {
            "←" => "left",
            "→" => "right",
            "↑" => "up",
            "↓" => "down",
            "del" => "delete",
            k => k,
        })
        .collect::<Vec<_>>()
        .join("+")
}

/// The character a US layout makes of Shift + a digit (`0` → `)`, `1` → `!`, `2` → `@`, …), as
/// the platform reports it without the Shift flag.
#[must_use]
pub fn shifted_digit_us(digit: u8) -> Option<String> {
    [")", "!", "@", "#", "$", "%", "^", "&", "*", "("]
        .get(usize::from(digit))
        .map(|s| (*s).to_owned())
}

/// A shortcut with Shift and a digit, in the form the keyboard gives it: `ctrl+shift+2` is
/// `ctrl+@` on a US layout (Shift+digit is reported as the character the layout makes of it,
/// without Shift), and that is how a recorded shortcut is written. So the built-in
/// `Ctrl+Shift+2` and a custom `ctrl-@` are the same keys there. `shifted` gives the layout's
/// character for a digit; forms the binder leaves alone (a letter or digit, or a sign of the
/// zoom keys) are returned unchanged.
#[must_use]
pub fn typed_form(canon: &str, shifted: &dyn Fn(u8) -> Option<String>) -> String {
    let parts: Vec<&str> = canon.split('+').collect();
    let (Some(last), true) = (parts.last(), parts.contains(&"shift")) else {
        return canon.to_string();
    };
    let Some(digit) = (last.len() == 1)
        .then(|| last.as_bytes()[0])
        .filter(u8::is_ascii_digit)
    else {
        return canon.to_string();
    };
    match shifted(digit - b'0') {
        Some(ch)
            if !ch.chars().any(char::is_alphanumeric)
                && !matches!(ch.as_str(), "+" | "-" | "=") =>
        {
            let mods: Vec<&str> = parts[..parts.len() - 1]
                .iter()
                .copied()
                .filter(|p| *p != "shift")
                .collect();
            if mods.is_empty() {
                ch
            } else {
                format!("{}+{ch}", mods.join("+"))
            }
        }
        _ => canon.to_string(),
    }
}

/// The keys of a command as people may type them to find it, beside the way the list shows
/// them: [`canon`], and for a recorded `Ctrl+@` the `ctrl+shift+2` that was pressed (US layout).
#[must_use]
pub fn typed_names(shown: &str) -> String {
    typed_names_on(shown, &shifted_digit_us)
}

/// [`typed_names`] with an explicit layout lookup for Shift + digit.
#[must_use]
pub fn typed_names_on(shown: &str, shifted: &dyn Fn(u8) -> Option<String>) -> String {
    let keys = canon(shown);
    let (mods, last) = keys
        .rsplit_once('+')
        .map_or(("", keys.as_str()), |(mods, last)| (mods, last));
    // only a sign can come from a digit; the layout is not asked about the other keys
    if last.chars().count() != 1 || last.chars().any(char::is_alphanumeric) {
        return keys;
    }
    let mods = if mods.is_empty() {
        String::new()
    } else {
        format!("{mods}+")
    };
    match (0..=9)
        .map(|d| format!("{mods}shift+{d}"))
        .find(|pressed| typed_form(pressed, shifted) == keys)
    {
        Some(pressed) => format!("{keys} {pressed}"),
        None => keys,
    }
}

/// One command row: (label, built-in keys as shown, action name).
pub type ShortcutEntry = (&'static str, &'static str, String);

/// Commands whose keys another command has too: action name → the other command's label.
///
/// `entries` is `(label, built-in keys as shown, action name)`; a custom shortcut replaces the
/// built-in one in the comparison. `unlisted` lists commands the settings list has no rows for
/// whose built-in keys are still taken over by a custom shortcut; a command moved by hand frees
/// its built-in keys, and one cleared has no keys at all. `shifted` is the layout lookup for
/// Shift + digit (see [`typed_form`]).
pub fn conflicts(
    entries: &[ShortcutEntry],
    custom: &dyn Fn(&str) -> Option<String>,
    unlisted: &[ShortcutEntry],
    shifted: &dyn Fn(u8) -> Option<String>,
) -> HashMap<String, &'static str> {
    let mut all = entries.to_vec();
    let extra = unlisted
        .iter()
        .filter(|(_, _, action)| !custom(action).is_some_and(|k| is_cleared(&k)));
    all.extend(extra.cloned());
    conflicts_on(&all, custom, shifted)
}

/// [`conflicts`] over an already merged entry list.
pub fn conflicts_on(
    entries: &[ShortcutEntry],
    custom: &dyn Fn(&str) -> Option<String>,
    shifted: &dyn Fn(u8) -> Option<String>,
) -> HashMap<String, &'static str> {
    let keys: Vec<Option<String>> = entries
        .iter()
        .map(|(_, built_in, action)| match custom(action) {
            // no keys at all: two of these are not the same shortcut
            Some(k) if is_cleared(&k) => None,
            Some(k) => Some(typed_form(&canon(&pretty(&k)), shifted)),
            None if built_in.is_empty() => None,
            None => Some(typed_form(&canon(built_in), shifted)),
        })
        .collect();
    let mut out = HashMap::default();
    for (i, k) in keys.iter().enumerate() {
        let Some(k) = k else { continue };
        // only shortcuts the user set are reported: the built-in list may share a key between
        // commands that apply in different places
        if let Some(j) = (0..keys.len()).find(|&j| {
            entries[j].2 != entries[i].2
                && keys[j].as_ref() == Some(k)
                && (custom(&entries[i].2).is_some() || custom(&entries[j].2).is_some())
        }) {
            out.insert(entries[i].2.clone(), entries[j].0);
        }
    }
    out
}

/// Whether a command has no shortcut now: `own` (the user's entry for it) is the cleared one, or
/// there is no entry and the command has no built-in shortcut (`built_in_empty`).
#[must_use]
pub fn has_no_keys(own: Option<&str>, built_in_empty: bool) -> bool {
    match own {
        Some(keys) => is_cleared(keys),
        None => built_in_empty,
    }
}

/// Whether Delete, pressed while recording, gives the command its built-in Del back instead of
/// taking the shortcut away: only for a command whose built-in key is Del, and only once it was
/// changed or cleared (`own`). On an unchanged command Delete still clears.
#[must_use]
pub fn del_comes_back(own: bool, built_in_is_del: bool) -> bool {
    own && built_in_is_del
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries() -> Vec<ShortcutEntry> {
        vec![
            ("Yeni sekme", "Ctrl+T", "NewTab".to_string()),
            ("Geri", "Alt+←", "GoBack".to_string()),
            ("Rafı göster/gizle", "", "ToggleShelf".to_string()),
        ]
    }

    #[test]
    fn a_cleared_shortcut_shows_as_a_dash_and_binds_nothing() {
        let keys = cleared_key("EditFiles");
        assert_eq!(pretty(&keys), "—");
        assert!(is_cleared(&keys));
        assert!(!is_cleared("f4"));
    }

    #[test]
    fn pretty_keys() {
        assert_eq!(pretty("ctrl-shift-k"), "Ctrl+Shift+K");
        assert_eq!(pretty("alt-f4"), "Alt+F4");
        assert_eq!(pretty("ctrl-pageup"), "Ctrl+Pageup");
        assert_eq!(pretty("ctrl--"), "Ctrl+-");
    }

    #[test]
    fn keys_of_writes_the_gpui_shortcut_and_ignores_modifier_keys() {
        assert_eq!(
            keys_of(
                "k",
                Modifiers {
                    control: true,
                    shift: true,
                    ..Modifiers::default()
                }
            )
            .as_deref(),
            Some("ctrl-shift-k")
        );
        assert_eq!(
            keys_of(
                "left",
                Modifiers {
                    alt: true,
                    ..Modifiers::default()
                }
            )
            .as_deref(),
            Some("alt-left")
        );
        assert_eq!(
            keys_of(
                "n",
                Modifiers {
                    control: true,
                    platform: true,
                    ..Modifiers::default()
                }
            )
            .as_deref(),
            Some("ctrl-win-n")
        );
        for key in MODIFIER_KEYS {
            assert_eq!(keys_of(key, Modifiers::default()), None, "{key:?}");
        }
    }

    #[test]
    fn a_custom_shortcut_on_another_commands_keys_is_reported() {
        let entries = entries();
        let none = |_: &str| None;
        assert!(conflicts_on(&entries, &none, &shifted_digit_us).is_empty());
        let shelf = |a: &str| (a == "ToggleShelf").then(|| "ctrl-t".to_string());
        let c = conflicts_on(&entries, &shelf, &shifted_digit_us);
        assert_eq!(c.get("ToggleShelf"), Some(&"Yeni sekme"));
        assert_eq!(c.get("NewTab"), Some(&"Rafı göster/gizle"));
        assert_eq!(c.len(), 2);
        let back = |a: &str| (a == "ToggleShelf").then(|| "alt-left".to_string());
        assert_eq!(
            conflicts_on(&entries, &back, &shifted_digit_us).get("GoBack"),
            Some(&"Rafı göster/gizle")
        );
        let moved = |a: &str| match a {
            "NewTab" => Some("ctrl-alt-n".to_string()),
            "ToggleShelf" => Some("ctrl-t".to_string()),
            _ => None,
        };
        assert!(conflicts_on(&entries, &moved, &shifted_digit_us).is_empty());
    }

    #[test]
    fn commands_without_a_shortcut_do_not_clash() {
        let entries = [
            ("Yeni sekme", "Ctrl+T", "NewTab".to_string()),
            ("Yeni pencere", "Ctrl+N", "NewWindow".to_string()),
        ];
        let cleared = |a: &str| Some(cleared_key(a));
        assert!(conflicts_on(&entries, &cleared, &shifted_digit_us).is_empty());
    }

    #[test]
    fn del_can_be_given_back_to_the_command_that_has_it() {
        assert!(del_comes_back(true, true));
        assert!(
            !del_comes_back(false, true),
            "unchanged: Delete takes it away"
        );
        assert!(!del_comes_back(true, false));
    }

    #[test]
    fn a_command_has_no_keys_when_cleared_or_without_a_built_in_shortcut() {
        assert!(has_no_keys(Some(&cleared_key("NewTab")), false));
        assert!(!has_no_keys(None, false), "its built-in Ctrl+T");
        assert!(!has_no_keys(Some("f9"), false));
        assert!(has_no_keys(None, true));
    }

    #[test]
    fn a_recorded_shift_digit_is_the_same_keys_as_the_built_in_shortcut_written_with_shift() {
        let us = shifted_digit_us;
        assert_eq!(typed_form("ctrl+shift+2", &us), "ctrl+@");
        assert_eq!(typed_form("ctrl+@", &us), "ctrl+@");
        assert_eq!(
            typed_form("ctrl+2", &us),
            "ctrl+2",
            "no Shift: the digit itself"
        );
        assert_eq!(typed_form("ctrl+shift+k", &us), "ctrl+shift+k");
        // Turkish Q: Shift+4 is "+", the zoom key: left as written, as it is left unbound
        let tr = |d: u8| (d == 4).then(|| "+".to_string());
        assert_eq!(typed_form("ctrl+shift+4", &tr), "ctrl+shift+4");
        let entries = [
            ("Kart görünümü", "Ctrl+Shift+2", "ViewGrid".to_string()),
            ("Oturumu kaydet", "", "SaveSession".to_string()),
        ];
        let recorded = |a: &str| (a == "SaveSession").then(|| "ctrl-@".to_string());
        let c = conflicts_on(&entries, &recorded, &us);
        assert_eq!(c.get("SaveSession"), Some(&"Kart görünümü"));
        assert_eq!(c.get("ViewGrid"), Some(&"Oturumu kaydet"));
    }

    #[test]
    fn two_commands_recorded_on_the_same_keys_are_both_reported() {
        let entries = [
            ("Sekmeyi kapat", "Ctrl+W", "CloseTab".to_string()),
            ("Diğer sekmeleri kapat", "", "CloseOtherTabs".to_string()),
            ("Tüm sekmeleri kapat", "", "CloseAllTabs".to_string()),
        ];
        let custom =
            |a: &str| matches!(a, "CloseOtherTabs" | "CloseAllTabs").then(|| "f8".to_string());
        let c = conflicts_on(&entries, &custom, &shifted_digit_us);
        assert!(
            c.contains_key("CloseOtherTabs") && c.contains_key("CloseAllTabs"),
            "{c:?}"
        );
        assert!(!c.contains_key("CloseTab"));
    }

    #[test]
    fn a_recorded_shift_digit_is_found_by_the_keys_pressed() {
        let us = shifted_digit_us;
        assert_eq!(typed_names_on("Ctrl+@", &us), "ctrl+@ ctrl+shift+2");
        assert_eq!(
            typed_names_on("Ctrl+Alt+@", &us),
            "ctrl+alt+@ ctrl+alt+shift+2"
        );
        for keys in [
            "Ctrl+2",
            "Ctrl+Shift+K",
            "Ctrl+,",
            "Ctrl+-",
            "Alt+←",
            "—",
            "",
        ] {
            assert_eq!(typed_names_on(keys, &us), canon(keys));
        }
        assert_eq!(typed_names("Ctrl+@"), "ctrl+@ ctrl+shift+2");
    }

    #[test]
    fn a_custom_shortcut_on_an_unlisted_commands_keys_is_reported() {
        let entries = vec![("Yeni sekme", "Ctrl+T", "NewTab".to_string())];
        let unlisted = vec![
            ("Komut paleti", "F1", "ToggleCommandPalette".to_string()),
            ("Yinele", "Ctrl+Y", "Redo".to_string()),
        ];
        assert!(conflicts(&entries, &|_: &str| None, &unlisted, &shifted_digit_us).is_empty());
        let f1 = |a: &str| (a == "NewTab").then(|| "f1".to_string());
        let c = conflicts(&entries, &f1, &unlisted, &shifted_digit_us);
        assert_eq!(c.get("NewTab"), Some(&"Komut paleti"));
        assert_eq!(c.get("ToggleCommandPalette"), Some(&"Yeni sekme"));
        // the palette moved by hand in settings.toml: its built-in keys are free
        let moved = |a: &str| match a {
            "NewTab" => Some("f1".to_string()),
            "ToggleCommandPalette" => Some("ctrl-alt-k".to_string()),
            _ => None,
        };
        assert!(conflicts(&entries, &moved, &unlisted, &shifted_digit_us).is_empty());
        // and a shortcut taken away by hand frees them too
        let gone = |a: &str| match a {
            "NewTab" => Some("f1".to_string()),
            "ToggleCommandPalette" => Some(cleared_key(a)),
            _ => None,
        };
        assert!(conflicts(&entries, &gone, &unlisted, &shifted_digit_us).is_empty());
    }
}
