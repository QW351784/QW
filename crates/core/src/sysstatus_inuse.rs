//! Pure naming and collection rules for programs currently using the
//! microphone or camera.
//!
//! Ported from RustyFiles `rf-win/src/sysstatus/inuse.rs` (MIT). Reading the
//! registry consent store and querying running processes stay in the app.

#![forbid(unsafe_code)]

use std::hash::BuildHasher;

/// Programs currently using each capability, by short name, in listed order.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct InUse {
    /// Programs using the microphone.
    pub microphone: Vec<String>,
    /// Programs using the camera.
    pub camera: Vec<String>,
}

impl InUse {
    /// Whether any capability is in use.
    pub fn any(&self) -> bool {
        !self.microphone.is_empty() || !self.camera.is_empty()
    }
}

/// One consent-store entry flattened by the app's registry reader.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UseEntry {
    /// Registry key under the capability: a package name or a classic program path with `#`.
    pub key: String,
    /// Whether this is a packaged-app entry rather than a classic program entry.
    pub packaged: bool,
    /// `LastUsedTimeStart`.
    pub start: u64,
    /// `LastUsedTimeStop`.
    pub stop: u64,
}

/// A program's short name from its consent-store key.
///
/// A classic program's key is its path with `#` for separators
/// (`C:#Program Files#App#app.exe`: `app`); a packaged one's is its package
/// family name (`Microsoft.WindowsCamera_8wekyb3d8bbwe`: `WindowsCamera`).
pub fn app_name(key: &str, packaged: bool) -> String {
    if packaged {
        let family = key.split('_').next().unwrap_or(key);
        return family.rsplit('.').next().unwrap_or(family).to_string();
    }
    let file = key.rsplit('#').next().unwrap_or(key);
    let stem = if file.len() > 4 && file.to_ascii_lowercase().ends_with(".exe") {
        &file[..file.len() - 4]
    } else {
        file
    };
    stem.to_string()
}

/// In use now: it began and has not stopped.
pub fn is_in_use(start: u64, stop: u64) -> bool {
    start != 0 && stop == 0
}

/// Lower-case file name of a classic program's consent-store key.
pub fn key_file_name(key: &str) -> String {
    key.rsplit('#').next().unwrap_or(key).to_lowercase()
}

/// Collects the entries that are in use now.
///
/// Packaged entries count whenever started and not stopped. Classic entries
/// count only when their process file name is in `running` (guarding against
/// stale records left by crashed or killed programs). Duplicate names are
/// dropped while preserving order.
pub fn collect<S: BuildHasher>(
    entries: &[UseEntry],
    running: &std::collections::HashSet<String, S>,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for e in entries {
        if !is_in_use(e.start, e.stop) {
            continue;
        }
        let name = if e.packaged {
            app_name(&e.key, true)
        } else if running.contains(&key_file_name(&e.key)) {
            app_name(&e.key, false)
        } else {
            continue;
        };
        if !name.trim().is_empty() && !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fast::Set as HashSet;

    #[test]
    fn a_program_is_named_by_its_file_or_its_package() {
        assert_eq!(
            app_name(
                r"C:#Program Files#Google#Chrome#Application#chrome.exe",
                false
            ),
            "chrome"
        );
        assert_eq!(
            app_name(
                "C:#Users#o#AppData#Local#Discord#app-1.0.9#Discord.EXE",
                false
            ),
            "Discord"
        );
        assert_eq!(app_name("tool", false), "tool");
        assert_eq!(app_name(".exe", false), ".exe");
        assert_eq!(
            app_name("Microsoft.WindowsCamera_8wekyb3d8bbwe", true),
            "WindowsCamera"
        );
        assert_eq!(app_name("MSTeams_8wekyb3d8bbwe", true), "MSTeams");
        assert_eq!(
            app_name("5319275A.WhatsAppDesktop_cv1g1gvanyjgm", true),
            "WhatsAppDesktop"
        );
    }

    #[test]
    fn a_classic_programs_key_gives_its_file_name() {
        assert_eq!(
            key_file_name(r"C:#Users#me#AppData#Local#Discord#app-1.0.9#Discord.exe"),
            "discord.exe"
        );
    }

    #[test]
    fn in_use_is_begun_and_not_stopped() {
        assert!(is_in_use(133_000_000_000_000_000, 0));
        assert!(!is_in_use(133_000_000_000_000_000, 133_000_000_100_000_000));
        assert!(!is_in_use(0, 0));
        assert!(!InUse::default().any());
        assert!(
            InUse {
                microphone: vec!["chrome".into()],
                camera: Vec::new()
            }
            .any()
        );
    }

    #[test]
    fn stale_classic_records_need_the_process_and_packages_count_directly() {
        let entries = vec![
            UseEntry {
                key: "Microsoft.WindowsCamera_8wekyb3d8bbwe".into(),
                packaged: true,
                start: 10,
                stop: 0,
            },
            UseEntry {
                key: r"C:#Apps#Discord.exe".into(),
                packaged: false,
                start: 10,
                stop: 0,
            },
            UseEntry {
                key: r"C:#Apps#Gone.exe".into(),
                packaged: false,
                start: 10,
                stop: 0,
            },
            UseEntry {
                key: r"C:#Apps#Stopped.exe".into(),
                packaged: false,
                start: 10,
                stop: 20,
            },
        ];
        let running: HashSet<String> = ["discord.exe".to_string()].into_iter().collect();
        assert_eq!(collect(&entries, &running), ["WindowsCamera", "Discord"]);
    }
}
