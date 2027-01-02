//! Program names for the search: the second name a classic app is found by, and the strict
//! bare-name test used before a Run-box lookup.
//!
//! Ported from RustyFiles `rf-app/src/run_names.rs` (MIT). The Win32 `runfind` lookup is
//! injected by the caller; this module keeps the validation, id parsing and the bounded memo
//! with its expiry.

#![forbid(unsafe_code)]

use crate::fast::Map as HashMap;
use std::path::PathBuf;

/// How long an answer is remembered (found or not).
pub const REMEMBER_MS: u64 = 300_000;
/// The most answers remembered; past this the memory is emptied.
pub const MOST: usize = 256;

/// A bare program name: 2 to 64 ASCII letters, digits, dots, dashes and underscores, beginning
/// with a letter or digit. No space, path, quote or wildcard.
///
/// This only ever compares names; nothing typed is run as a command line.
#[must_use]
pub fn is_bare_name(q: &str) -> bool {
    let n = q.chars().count();
    (2..=64).contains(&n)
        && q.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && q.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        && !q.ends_with('.')
}

/// The program's file name without its extension, lower case, from the AppsFolder id of a
/// classic app (`{GUID}\cmd.exe`, `C:\Program Files\App\app.exe`). `None` for a packaged app's
/// id and for anything that does not end in `.exe`.
#[must_use]
pub fn app_file_stem(id: &str) -> Option<String> {
    let file = id.rsplit(['\\', '/']).next()?;
    let lower = file.to_lowercase();
    let stem = lower.strip_suffix(".exe")?;
    (id.contains(['\\', '/']) && !stem.is_empty()).then(|| stem.to_string())
}

/// Short names an app is known by when its id does not say its program, lower case.
#[must_use]
pub fn known_names(id: &str) -> &'static [&'static str] {
    if id.eq_ignore_ascii_case("Microsoft.Windows.RemoteDesktop") {
        &["mstsc", "rdp"]
    } else {
        &[]
    }
}

/// The file name a bare name stands for, lower case: the name with any `.exe` suffix removed,
/// so `cmd` and `cmd.exe` mean the same program.
#[must_use]
pub fn stem_of(q: &str) -> String {
    let lower = q.to_ascii_lowercase();
    lower.strip_suffix(".exe").unwrap_or(&lower).to_string()
}

/// Bounded, time-expiring answer memory for bare-name lookups.
#[derive(Debug, Default)]
pub struct LookupMemo {
    entries: HashMap<String, (u64, Option<PathBuf>)>,
}

impl LookupMemo {
    /// An empty memo.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of remembered names.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether nothing is remembered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Resolves `q` through `look` unless a remembered answer is younger than [`REMEMBER_MS`].
    /// Returns `None` for anything that is not a bare program name without consulting `look`.
    pub fn resolve(
        &mut self,
        q: &str,
        now_ms: u64,
        look: impl FnOnce(&str) -> Option<PathBuf>,
    ) -> Option<PathBuf> {
        let q = q.trim();
        if !is_bare_name(q) {
            return None;
        }
        let key = q.to_ascii_lowercase();
        if let Some((at, found)) = self.entries.get(&key)
            && now_ms.saturating_sub(*at) < REMEMBER_MS
        {
            return found.clone();
        }
        let found = look(q);
        if self.entries.len() >= MOST {
            self.entries.clear();
        }
        self.entries.insert(key, (now_ms, found.clone()));
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_bare_name_is_a_name() {
        for yes in [
            "cmd",
            "dxdiag",
            "services.msc",
            "appwiz.cpl",
            "python3.11",
            "wt",
            "7z",
            "my-tool_2",
        ] {
            assert!(is_bare_name(yes), "{yes}");
        }
        for no in [
            "",
            "c",
            "cmd /c del x",
            "cmd.exe /k",
            r"C:\Windows\cmd.exe",
            "..\\cmd",
            "tools/x",
            "\"cmd\"",
            "cmd|more",
            "a b",
            "*.exe",
            "cmd.",
            ".cmd",
            "çmd",
            &"x".repeat(65),
            "http://x",
            "a&b",
            "%comspec%",
        ] {
            assert!(!is_bare_name(no), "{no:?}");
        }
    }

    #[test]
    fn the_program_of_a_classic_app_is_read_from_its_id() {
        assert_eq!(
            app_file_stem(r"{D65231B0-B2F1-4857-A4CE-A8E7C6EA7D27}\cmd.exe").as_deref(),
            Some("cmd")
        );
        assert_eq!(
            app_file_stem(
                r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\PowerShell.exe"
            )
            .as_deref(),
            Some("powershell")
        );
        assert_eq!(
            app_file_stem(r"C:\Program Files\Mozilla Firefox\firefox.exe").as_deref(),
            Some("firefox")
        );
        assert_eq!(
            app_file_stem("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"),
            None
        );
        assert_eq!(app_file_stem(r"{GUID}\readme.txt"), None);
        assert_eq!(app_file_stem("cmd.exe"), None);
        assert_eq!(app_file_stem(r"{GUID}\.exe"), None);
    }

    #[test]
    fn a_name_with_and_without_exe_is_one_program() {
        assert_eq!(stem_of("CMD"), "cmd");
        assert_eq!(stem_of("cmd.exe"), "cmd");
        assert_eq!(stem_of("services.msc"), "services.msc");
        assert_eq!(
            known_names("microsoft.windows.remotedesktop"),
            ["mstsc", "rdp"]
        );
        assert!(known_names("Other.App").is_empty());
    }

    #[test]
    fn what_is_no_name_is_never_looked_for() {
        let mut memo = LookupMemo::new();
        let calls = std::cell::Cell::new(0);
        let look = |_name: &str| {
            calls.set(calls.get() + 1);
            Some(PathBuf::from("C:/x.exe"))
        };
        assert_eq!(memo.resolve(r"C:\Windows\System32\cmd.exe", 0, look), None);
        assert_eq!(memo.resolve("cmd /c echo", 0, look), None);
        assert_eq!(memo.resolve("", 0, look), None);
        assert_eq!(calls.get(), 0);
        assert!(memo.is_empty());
    }

    #[test]
    fn an_answer_is_remembered_for_five_minutes_and_the_memory_stays_bounded() {
        let mut memo = LookupMemo::new();
        let calls = std::cell::Cell::new(0);
        let look = |name: &str| {
            calls.set(calls.get() + 1);
            Some(PathBuf::from(format!("C:/Windows/{name}.exe")))
        };
        let first = memo.resolve("cmd", 1_000, look);
        assert_eq!(
            first.as_deref(),
            Some(std::path::Path::new("C:/Windows/cmd.exe"))
        );
        assert_eq!(memo.resolve("CMD", 2_000, look), first);
        assert_eq!(memo.resolve("cmd", 1_000 + REMEMBER_MS - 1, look), first);
        assert_eq!(calls.get(), 1, "still remembered");
        assert!(memo.resolve("cmd", 1_000 + REMEMBER_MS, look).is_some());
        assert_eq!(calls.get(), 2, "expired answer is looked up again");
        assert_eq!(memo.len(), 1);
        for i in 0..MOST {
            let _ = memo.resolve(&format!("tool{i:03}"), 10_000, look);
        }
        assert!(memo.len() <= MOST);
        // an empty answer is remembered too, so the disk is not asked at every keystroke
        let mut miss = LookupMemo::new();
        let miss_calls = std::cell::Cell::new(0);
        let missing = |_name: &str| {
            miss_calls.set(miss_calls.get() + 1);
            None
        };
        assert_eq!(miss.resolve("no-such-program", 5, missing), None);
        assert_eq!(miss.resolve("no-such-program", 6, missing), None);
        assert_eq!(miss_calls.get(), 1);
    }
}
