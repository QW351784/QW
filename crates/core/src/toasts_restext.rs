//! Notification text references (`ms-resource:` / `@{...}`) and the specs used
//! to resolve them through the package's resources.
//!
//! Ported from RustyFiles `rf-win/src/toasts/restext.rs` (MIT). The Win32
//! indirect-string loader stays in the app and is passed as a callback.

#![forbid(unsafe_code)]

use crate::fast::Map as HashMap;

use parking_lot::Mutex;

/// How many resolved answers are kept.
const KEEP: usize = 256;
static ANSWERS: Mutex<Option<HashMap<String, Option<String>>>> = Mutex::new(None);

/// Whether `text` is a package resource reference and not literal words.
pub fn is_reference(text: &str) -> bool {
    let t = text.trim_start();
    t.starts_with("@{")
        || t.get(..12)
            .is_some_and(|p| p.eq_ignore_ascii_case("ms-resource:"))
}

/// What to ask the shell for a reference, most likely first; empty when it cannot be asked.
pub fn specs(text: &str, package_full: &str) -> Vec<String> {
    let t = text.trim();
    if t.starts_with("@{") {
        return vec![t.to_string()];
    }
    let Some(rest) = t.get(12..).filter(|_| is_reference(t)) else {
        return Vec::new();
    };
    if package_full.is_empty() || rest.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    if !rest.starts_with("//")
        && let Some(name) = package_full.split('_').next().filter(|n| !n.is_empty())
    {
        out.push(format!(
            "@{{{package_full}?ms-resource://{name}/Resources/{}}}",
            rest.trim_start_matches('/')
        ));
    }
    out.push(format!("@{{{package_full}?ms-resource:{rest}}}"));
    out
}

/// Resolves a notification text: literal words pass through; a reference is
/// looked up through `load` using the first spec that gives a non-empty,
/// non-reference answer. Results are cached by package and text.
pub fn real(
    text: String,
    package_full: &str,
    load: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    if !is_reference(&text) {
        return Some(text);
    }
    let key = format!("{package_full}|{}", text.trim());
    let cached = {
        let guard = ANSWERS.lock();
        guard.as_ref().and_then(|m| m.get(&key)).cloned()
    };
    if let Some(hit) = cached {
        return hit;
    }
    let answer = specs(&text, package_full)
        .iter()
        .filter_map(|s| load(s))
        .find(|s| !s.trim().is_empty() && !is_reference(s));
    {
        let mut guard = ANSWERS.lock();
        let map = guard.get_or_insert_with(HashMap::default);
        if map.len() >= KEEP {
            map.clear();
        }
        map.insert(key, answer.clone());
        drop(guard);
    }
    answer
}

#[cfg(test)]
mod tests {
    use super::{is_reference, real, specs};

    #[test]
    fn words_are_not_a_reference() {
        assert!(!is_reference("Timer done"));
        assert!(!is_reference("10m"));
        assert!(!is_reference(""));
        assert!(!is_reference("see ms-resource:Foo"));
        assert!(is_reference("ms-resource:TimerDoneText"));
        assert!(is_reference("MS-Resource:AppName"));
        assert!(is_reference(
            "@{Microsoft.Foo_1.0.0.0_x64__abc?ms-resource://Microsoft.Foo/Resources/Name}"
        ));
    }

    #[test]
    fn the_long_form_is_asked_first() {
        let full = "Microsoft.WindowsAlarms_1.1.197.0_x64__8wekyb3d8bbwe";
        assert_eq!(
            specs("ms-resource:TimerDoneText", full),
            [
                "@{Microsoft.WindowsAlarms_1.1.197.0_x64__8wekyb3d8bbwe?ms-resource://Microsoft.WindowsAlarms/Resources/TimerDoneText}",
                "@{Microsoft.WindowsAlarms_1.1.197.0_x64__8wekyb3d8bbwe?ms-resource:TimerDoneText}",
            ]
        );
        assert_eq!(
            specs(
                "ms-resource://Microsoft.Foo/Bar/Name",
                "Microsoft.Foo_1_x64__a"
            ),
            ["@{Microsoft.Foo_1_x64__a?ms-resource://Microsoft.Foo/Bar/Name}"]
        );
        assert_eq!(specs("@{a?b}", ""), ["@{a?b}"]);
        assert!(specs("ms-resource:TimerDoneText", "").is_empty());
        assert!(specs("ms-resource:", full).is_empty());
        assert!(specs("Timer done", full).is_empty());
    }

    #[test]
    fn words_come_back_as_they_are_and_a_reference_without_a_package_is_left_out() {
        let none = |_: &str| None;
        assert_eq!(
            real("Timer done".to_string(), "", &none),
            Some("Timer done".to_string())
        );
        assert_eq!(
            real("ms-resource:TimerDoneText".to_string(), "", &none),
            None
        );
        let load = |spec: &str| {
            spec.contains("Resources/TimerDoneText")
                .then(|| "Timer done".to_string())
        };
        let full = "Microsoft.WindowsAlarms_1.1.197.0_x64__8wekyb3d8bbwe";
        assert_eq!(
            real("ms-resource:TimerDoneText".to_string(), full, &load),
            Some("Timer done".to_string())
        );
    }
}
