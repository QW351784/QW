//! The organizer rules file (`organizer.json` in the settings folder): versioned JSON, written
//! whole through a temporary file so a crash cannot leave half of it. A file that cannot be read
//! is never replaced by an empty list: it is renamed aside and the caller is told.
//! Ported from RustyFiles `rf-core/organize/store.rs` (MIT).

use std::collections::HashSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::rule::Rule;

/// The format this build writes. A file with a higher number was written by a newer build.
pub const VERSION: u32 = 1;

/// The whole rules file: format version, the master switch, the next id and the rules in order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RulesFile {
    /// The version this file was written with.
    pub version: u32,
    /// The master switch of the automatic runs (off until the user turns it on).
    pub auto_enabled: bool,
    /// The id the next new rule gets.
    pub next_id: u32,
    /// The rules, in the order they are tried: the first match wins.
    pub rules: Vec<Rule>,
}

impl Default for RulesFile {
    fn default() -> Self {
        Self {
            version: VERSION,
            auto_enabled: false,
            next_id: 1,
            rules: Vec::new(),
        }
    }
}

/// What reading the rules file found.
#[derive(Debug, Clone, PartialEq)]
pub enum LoadOutcome {
    /// There is no file yet.
    Missing,
    /// The file was read and repaired (ids made unique and below `next_id`).
    Loaded(RulesFile),
    /// The file is broken (or from a newer build): it was renamed to `moved_to` (None when the
    /// rename failed too) and nothing was loaded.
    Corrupt {
        /// Where the broken file was moved, when the rename worked.
        moved_to: Option<PathBuf>,
        /// Why the file was rejected.
        reason: String,
    },
    /// The file could not be read at all (locked, no access): left where it is.
    Unreadable {
        /// The error text.
        reason: String,
    },
}

/// Reads a small config file, retrying briefly on transient errors so a passing lock (an
/// antivirus or sync tool holding it open) is not mistaken for a broken file.
fn read_config(path: &Path) -> std::io::Result<String> {
    let mut last = None;
    for attempt in 0..3 {
        match std::fs::read(path).and_then(|bytes| {
            String::from_utf8(bytes).map_err(|e| std::io::Error::new(ErrorKind::InvalidData, e))
        }) {
            Ok(t) => return Ok(t),
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::InvalidData) => {
                return Err(e);
            }
            Err(e) => {
                last = Some(e);
                if attempt < 2 {
                    std::thread::sleep(std::time::Duration::from_millis(80));
                }
            }
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("read failed")))
}

impl RulesFile {
    /// Reads the rules file at `path`.
    pub fn load(path: &Path) -> LoadOutcome {
        let text = match read_config(path) {
            Ok(t) => t,
            Err(e) if e.kind() == ErrorKind::NotFound => return LoadOutcome::Missing,
            // not valid UTF-8 text: a broken file, not a locked one
            Err(e) if e.kind() == ErrorKind::InvalidData => return corrupt(path, e.to_string()),
            Err(e) => {
                return LoadOutcome::Unreadable {
                    reason: e.to_string(),
                };
            }
        };
        let text = text.trim_start_matches('\u{feff}');
        let value: serde_json::Value = match serde_json::from_str(text) {
            Ok(v) => v,
            Err(e) => return corrupt(path, e.to_string()),
        };
        // (serde would take a bare list for the struct's fields in order)
        if !value.is_object() {
            return corrupt(path, "the file is not a JSON object".into());
        }
        let version = value
            .get("version")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(1);
        if version > u64::from(VERSION) {
            return corrupt(
                path,
                format!("version {version}, this build reads up to {VERSION}"),
            );
        }
        match serde_json::from_value::<Self>(value) {
            Ok(mut f) => {
                f.version = VERSION;
                // ids must be unique and below next_id, whatever the file says
                let mut seen = HashSet::new();
                let mut next = f.next_id.max(1);
                for r in &mut f.rules {
                    if r.id == 0 || !seen.insert(r.id) {
                        r.id = next;
                        next += 1;
                        seen.insert(r.id);
                    }
                    next = next.max(r.id.saturating_add(1));
                }
                f.next_id = next;
                LoadOutcome::Loaded(f)
            }
            Err(e) => corrupt(path, e.to_string()),
        }
    }

    /// Writes the file whole through a temporary sibling, then renames it into place.
    ///
    /// # Errors
    /// Any I/O error from creating the folder, writing the temporary file or renaming it.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        static LOCK: parking_lot::Mutex<u64> = parking_lot::Mutex::new(0);
        let n = {
            let mut n = LOCK.lock();
            *n += 1;
            *n
        };
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = path.with_extension(format!("json.{}.{n}.tmp", std::process::id()));
        // never replace the real file with an empty one if serialization fails
        let bytes = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(&tmp, bytes)?;
        std::fs::rename(&tmp, path).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
    }

    /// The rule with this id, when there is one.
    pub fn rule(&self, id: u32) -> Option<&Rule> {
        self.rules.iter().find(|r| r.id == id)
    }

    /// Adds a rule with a fresh id; returns the id.
    pub fn add(&mut self, mut rule: Rule) -> u32 {
        let id = self.next_id.max(
            self.rules
                .iter()
                .map(|r| r.id.saturating_add(1))
                .max()
                .unwrap_or(1),
        );
        self.next_id = id.saturating_add(1);
        rule.id = id;
        self.rules.push(rule);
        id
    }

    /// Replaces the rule with the same id, or adds it (with a new id) when `id` is 0.
    pub fn put(&mut self, rule: Rule) -> u32 {
        if rule.id != 0
            && let Some(slot) = self.rules.iter_mut().find(|r| r.id == rule.id)
        {
            let id = rule.id;
            *slot = rule;
            return id;
        }
        self.add(rule)
    }

    /// Removes the rule with this id (a removed id is never handed out again).
    pub fn remove(&mut self, id: u32) {
        self.rules.retain(|r| r.id != id);
    }

    /// Moves the rule one place up (-1) or down (+1): the order decides which rule wins.
    pub fn shift(&mut self, id: u32, by: i32) {
        let Some(i) = self.rules.iter().position(|r| r.id == id) else {
            return;
        };
        let Ok(i) = i64::try_from(i) else { return };
        let j = i + i64::from(by);
        if let Ok(j) = usize::try_from(j)
            && j < self.rules.len()
        {
            self.rules.swap(i as usize, j);
        }
    }

    /// Are there rules that run by themselves?
    pub fn has_auto(&self) -> bool {
        self.auto_enabled && self.rules.iter().any(|r| r.enabled && r.auto)
    }
}

/// Renames the broken file to `<name>.bozuk-<ms>`; the user can mend and put it back.
fn corrupt(path: &Path, reason: String) -> LoadOutcome {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let mut name = path
        .file_name()
        .map_or_else(std::ffi::OsString::new, std::ffi::OsStr::to_os_string);
    name.push(format!(".bozuk-{ms}"));
    let aside = path.with_file_name(name);
    let moved_to = std::fs::rename(path, &aside).ok().map(|()| aside);
    LoadOutcome::Corrupt { moved_to, reason }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organize::rule::{Action, Cmp, Condition, FileKind, Join, NameOp, TimeField};

    fn sample() -> Rule {
        Rule {
            name: "İndirilenler: resimler".into(),
            folder: PathBuf::from(r"C:\Users\Ali\Downloads"),
            subfolders: true,
            join: Join::Any,
            conditions: vec![
                Condition::Name {
                    op: NameOp::Wildcard,
                    text: "IMG_*.jp?".into(),
                },
                Condition::Extension {
                    list: vec!["jpg".into(), "png".into()],
                },
                Condition::Kind {
                    kinds: vec![FileKind::Image, FileKind::Video],
                },
                Condition::Size {
                    cmp: Cmp::Greater,
                    bytes: 5 << 20,
                },
                Condition::Age {
                    field: TimeField::Created,
                    cmp: Cmp::Less,
                    days: 14,
                },
            ],
            action: Action::MoveToTemplate {
                template: r"C:\Users\Ali\Pictures\{year}\{month}".into(),
            },
            auto: true,
            ..Rule::default()
        }
    }

    fn names_in(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn a_file_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("organizer.json");
        assert_eq!(RulesFile::load(&path), LoadOutcome::Missing);
        let mut f = RulesFile {
            auto_enabled: true,
            ..RulesFile::default()
        };
        let a = f.add(sample());
        let mut second = sample();
        second.name = "ikinci".into();
        second.action = Action::Recycle;
        let b = f.add(second);
        let mut third = sample();
        third.action = Action::Rename {
            template: "{year}-{name}.{ext}".into(),
        };
        third.enabled = false;
        f.add(third);
        let mut fourth = sample();
        fourth.action = Action::MoveTo {
            folder: PathBuf::from(r"D:\Arşiv"),
        };
        f.add(fourth);
        assert_eq!((a, b), (1, 2));
        f.save(&path).unwrap();
        let LoadOutcome::Loaded(back) = RulesFile::load(&path) else {
            panic!("not loaded")
        };
        assert_eq!(back, f);
        // the format is plain JSON with a version
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("\"version\": 1") && text.contains("\"auto_enabled\": true"),
            "{text}"
        );
        // no temporary file stays behind
        assert_eq!(names_in(dir.path()), ["organizer.json"]);
    }

    #[test]
    fn a_broken_file_is_moved_aside_and_reported() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("organizer.json");
        std::fs::write(&path, "{ \"rules\": [ {oops").unwrap();
        let LoadOutcome::Corrupt { moved_to, reason } = RulesFile::load(&path) else {
            panic!("not corrupt")
        };
        assert!(!reason.is_empty());
        let aside = moved_to.expect("renamed");
        assert!(
            aside
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("organizer.json.bozuk-")
        );
        assert!(!path.exists());
        assert_eq!(
            std::fs::read_to_string(&aside).unwrap(),
            "{ \"rules\": [ {oops"
        );
        // the next load sees no file: the broken one is not read again, not overwritten
        assert_eq!(RulesFile::load(&path), LoadOutcome::Missing);
    }

    #[test]
    fn wrong_shapes_are_corrupt_too() {
        let dir = tempfile::tempdir().unwrap();
        for (i, text) in [
            "[]",
            "42",
            "{\"rules\": 5}",
            "{\"rules\": [{\"action\": {\"type\": \"explode\"}}]}",
            "\u{0}\u{1}",
        ]
        .iter()
        .enumerate()
        {
            let path = dir.path().join(format!("o{i}.json"));
            std::fs::write(&path, text).unwrap();
            assert!(
                matches!(
                    RulesFile::load(&path),
                    LoadOutcome::Corrupt {
                        moved_to: Some(_),
                        ..
                    }
                ),
                "{text}"
            );
            assert!(!path.exists(), "{text}");
        }
        // not even text
        let path = dir.path().join("bin.json");
        std::fs::write(&path, [0xff, 0xfe, 0xfd, 0x80]).unwrap();
        assert!(matches!(
            RulesFile::load(&path),
            LoadOutcome::Corrupt { .. }
        ));
    }

    #[test]
    fn a_newer_version_is_kept_aside_not_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("organizer.json");
        std::fs::write(&path, "{\"version\": 99, \"rules\": []}").unwrap();
        let LoadOutcome::Corrupt { moved_to, reason } = RulesFile::load(&path) else {
            panic!()
        };
        assert!(reason.contains("99"));
        assert!(moved_to.unwrap().exists());
    }

    #[test]
    fn missing_fields_take_their_defaults_and_ids_are_repaired() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("organizer.json");
        std::fs::write(
            &path,
            "\u{feff}{\"version\": 1, \"rules\": [{\"id\": 5, \"name\": \"a\", \"folder\": \"C:\\\\x\"}, {\"id\": 5, \"name\": \"b\"}, {\"name\": \"c\"}]}",
        )
        .unwrap();
        let LoadOutcome::Loaded(f) = RulesFile::load(&path) else {
            panic!()
        };
        assert!(!f.auto_enabled, "off unless the file says so");
        let ids: Vec<u32> = f.rules.iter().map(|r| r.id).collect();
        assert_eq!(ids, [5, 6, 7]);
        assert_eq!(f.next_id, 8);
        assert!(
            f.rules
                .iter()
                .all(|r| r.enabled && !r.auto && !r.subfolders)
        );
    }

    #[test]
    fn editing_the_list() {
        let mut f = RulesFile::default();
        let a = f.add(Rule {
            name: "a".into(),
            ..Rule::default()
        });
        let b = f.add(Rule {
            name: "b".into(),
            ..Rule::default()
        });
        let c = f.put(Rule {
            name: "c".into(),
            ..Rule::default()
        });
        assert_eq!([a, b, c], [1, 2, 3]);
        assert_eq!(
            f.put(Rule {
                id: b,
                name: "B".into(),
                ..Rule::default()
            }),
            b
        );
        assert_eq!(f.rule(b).unwrap().name, "B");
        f.shift(c, -1);
        assert_eq!(f.rules.iter().map(|r| r.id).collect::<Vec<_>>(), [1, 3, 2]);
        f.shift(1, -1);
        f.shift(2, 1);
        assert_eq!(f.rules.iter().map(|r| r.id).collect::<Vec<_>>(), [1, 3, 2]);
        f.remove(3);
        // a removed id is not handed out again
        let d = f.add(Rule::default());
        assert_eq!(d, 4);
        assert!(!f.has_auto());
        f.auto_enabled = true;
        assert!(!f.has_auto());
        f.rules[0].auto = true;
        assert!(f.has_auto());
        f.rules[0].enabled = false;
        assert!(!f.has_auto());
    }
}
