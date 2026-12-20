//! Colored tags for files and folders (the Files app's labels): a store of named colors and the
//! paths tagged with them, saved as JSON.
//!
//! The store is pure data so the UI only draws it and the search can ask it which files carry a
//! tag (`tag:name` in the search box, see [`query_tag`]). Paths are kept as strings normalised
//! for the platform (lower case and backslashes on Windows), so `C:\Work\a.txt` and
//! `c:\work\A.TXT` are the same entry there.
//!
//! Tags follow renames and moves of a path and its children ([`TagStore::rename_path`]) and go
//! away with the file ([`TagStore::forget`]).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// The default tag palette (name, `0xRRGGBB`): the seven colours of the Files app plus grey.
pub const DEFAULT_TAGS: [(&str, u32); 8] = [
    ("Red", 0xE7_48_56),
    ("Orange", 0xF7_63_0C),
    ("Yellow", 0xFF_B9_00),
    ("Green", 0x16_C6_0C),
    ("Blue", 0x00_78_D4),
    ("Purple", 0x87_64_B8),
    ("Pink", 0xC2_39_B3),
    ("Gray", 0x8A_8A_8A),
];

/// A named tag and its colour (`0xRRGGBB`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tag {
    /// Display name, unique in its store.
    pub name: String,
    /// Colour as `0xRRGGBB`.
    pub color: u32,
}

/// Why a tag operation was refused.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum TagError {
    /// The name is empty, has a colon, or is already taken.
    #[error("tag name is empty, contains a colon, or already exists: {0}")]
    BadName(String),
    /// No tag with that name.
    #[error("no such tag: {0}")]
    NotFound(String),
}

/// Why a store could not be read or written.
#[derive(Debug, Error)]
pub enum StoreError {
    /// Reading or writing the file failed.
    #[error("tag store: {0}")]
    Io(#[from] io::Error),
    /// The file is not valid tag JSON.
    #[error("tag store: {0}")]
    Json(#[from] serde_json::Error),
}

/// Named colours and the paths carrying them.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TagStore {
    tags: Vec<Tag>,
    /// Normalised path -> tag names, sorted for a stable file and stable listings.
    files: BTreeMap<String, BTreeSet<String>>,
}

impl TagStore {
    /// A store with the default palette ([`DEFAULT_TAGS`]).
    pub fn with_defaults() -> Self {
        let tags = DEFAULT_TAGS
            .iter()
            .map(|&(name, color)| Tag {
                name: name.to_string(),
                color,
            })
            .collect();
        Self {
            tags,
            files: BTreeMap::new(),
        }
    }

    /// All tags in the store, in display order.
    pub fn tags(&self) -> &[Tag] {
        &self.tags
    }

    /// The tag named `name`, if any.
    pub fn tag(&self, name: &str) -> Option<&Tag> {
        self.tags.iter().find(|t| t.name.eq_ignore_ascii_case(name))
    }

    /// Adds a tag with `color`. Names are unique (ignoring ASCII case) and can't be empty or
    /// contain a colon (the `tag:` search prefix).
    pub fn add_tag(&mut self, name: &str, color: u32) -> Result<(), TagError> {
        let name = name.trim();
        if name.is_empty() || name.contains(':') || self.tag(name).is_some() {
            return Err(TagError::BadName(name.to_string()));
        }
        self.tags.push(Tag {
            name: name.to_string(),
            color,
        });
        Ok(())
    }

    /// Changes a tag's colour.
    pub fn set_color(&mut self, name: &str, color: u32) -> Result<(), TagError> {
        let tag = self
            .tags
            .iter_mut()
            .find(|t| t.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| TagError::NotFound(name.to_string()))?;
        tag.color = color;
        Ok(())
    }

    /// Removes a tag and takes it off every file.
    pub fn remove_tag(&mut self, name: &str) -> Result<Tag, TagError> {
        let ix = self
            .tags
            .iter()
            .position(|t| t.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| TagError::NotFound(name.to_string()))?;
        let tag = self.tags.remove(ix);
        self.files.retain(|_, names| {
            names.remove(&tag.name);
            !names.is_empty()
        });
        Ok(tag)
    }

    /// Renames a tag, keeping it on every file.
    pub fn rename_tag(&mut self, old: &str, new: &str) -> Result<(), TagError> {
        let new = new.trim();
        if new.is_empty() || new.contains(':') {
            return Err(TagError::BadName(new.to_string()));
        }
        let current = self
            .tag(old)
            .ok_or_else(|| TagError::NotFound(old.to_string()))?
            .name
            .clone();
        if current.eq_ignore_ascii_case(new) {
            return Ok(());
        }
        if self.tag(new).is_some() {
            return Err(TagError::BadName(new.to_string()));
        }
        if let Some(tag) = self.tags.iter_mut().find(|t| t.name == current) {
            tag.name = new.to_string();
        }
        for names in self.files.values_mut() {
            if names.remove(&current) {
                names.insert(new.to_string());
            }
        }
        Ok(())
    }

    /// Puts `tag` on `path`. The tag must exist.
    pub fn assign(&mut self, path: &Path, tag: &str) -> Result<(), TagError> {
        let name = self
            .tag(tag)
            .ok_or_else(|| TagError::NotFound(tag.to_string()))?
            .name
            .clone();
        self.files.entry(key(path)).or_default().insert(name);
        Ok(())
    }

    /// Takes `tag` off `path`; returns whether it was on it.
    pub fn unassign(&mut self, path: &Path, tag: &str) -> bool {
        let k = key(path);
        let changed = self
            .files
            .get_mut(&k)
            .is_some_and(|names| names.remove(tag));
        if self.files.get(&k).is_some_and(BTreeSet::is_empty) {
            self.files.remove(&k);
        }
        changed
    }

    /// Puts `tag` on every path in `paths`; returns how many paths didn't have it yet.
    pub fn assign_many(&mut self, paths: &[PathBuf], tag: &str) -> Result<usize, TagError> {
        let name = self
            .tag(tag)
            .ok_or_else(|| TagError::NotFound(tag.to_string()))?
            .name
            .clone();
        let mut added = 0;
        for path in paths {
            if self
                .files
                .entry(key(path))
                .or_default()
                .insert(name.clone())
            {
                added += 1;
            }
        }
        Ok(added)
    }

    /// Takes `tag` off every path in `paths`; returns how many paths had it.
    pub fn unassign_many(&mut self, paths: &[PathBuf], tag: &str) -> usize {
        let mut removed = 0;
        for path in paths {
            if self.unassign(path, tag) {
                removed += 1;
            }
        }
        removed
    }

    /// The paths of `paths` that carry `tag`, in the order given.
    pub fn filter_by_tag(&self, paths: &[PathBuf], tag: &str) -> Vec<PathBuf> {
        paths
            .iter()
            .filter(|p| self.has_tag(p, tag))
            .cloned()
            .collect()
    }

    /// Tags on `path`, sorted by name.
    pub fn tags_of(&self, path: &Path) -> Vec<&str> {
        self.files
            .get(&key(path))
            .map_or_else(Vec::new, |names| names.iter().map(String::as_str).collect())
    }

    /// Whether `path` carries `tag`.
    pub fn has_tag(&self, path: &Path, tag: &str) -> bool {
        self.files
            .get(&key(path))
            .is_some_and(|names| names.iter().any(|n| n.eq_ignore_ascii_case(tag)))
    }

    /// Paths carrying `tag`, in path order.
    pub fn files_with_tag(&self, tag: &str) -> Vec<PathBuf> {
        self.files
            .iter()
            .filter(|(_, names)| names.iter().any(|n| n.eq_ignore_ascii_case(tag)))
            .map(|(p, _)| PathBuf::from(p))
            .collect()
    }

    /// Paths carrying every tag in `tags`.
    pub fn files_with_all(&self, tags: &[&str]) -> Vec<PathBuf> {
        self.files
            .iter()
            .filter(|(_, names)| {
                tags.iter()
                    .all(|t| names.iter().any(|n| n.eq_ignore_ascii_case(t)))
            })
            .map(|(p, _)| PathBuf::from(p))
            .collect()
    }

    /// How many paths carry at least one tag.
    pub fn tagged_count(&self) -> usize {
        self.files.len()
    }

    /// Every tag with the number of paths carrying it, in display order.
    pub fn tag_counts(&self) -> Vec<(&Tag, usize)> {
        self.tags
            .iter()
            .map(|t| {
                let n = self
                    .files
                    .values()
                    .filter(|names| names.contains(&t.name))
                    .count();
                (t, n)
            })
            .collect()
    }

    /// The path and everything below it changed name (`from` -> `to`), or moved between folders.
    pub fn rename_path(&mut self, from: &Path, to: &Path) {
        let from_key = key(from);
        let to_key = key(to);
        if from_key == to_key {
            return;
        }
        let moved: Vec<String> = self
            .files
            .keys()
            .filter(|k| is_under(k, &from_key))
            .cloned()
            .collect();
        for old in moved {
            let Some(names) = self.files.remove(&old) else {
                continue;
            };
            let rest = &old[from_key.len()..];
            let new = format!("{to_key}{rest}");
            self.files.entry(new).or_default().extend(names);
        }
    }

    /// `path` (and everything below it, when it is a folder) is gone: drop its tags.
    pub fn forget(&mut self, path: &Path) {
        let k = key(path);
        self.files.retain(|p, _| !is_under(p, &k));
    }

    /// Drops every path that is no longer on disk. Returns how many were dropped.
    pub fn prune_missing(&mut self) -> usize {
        let before = self.files.len();
        self.files.retain(|p, _| Path::new(p).exists());
        before - self.files.len()
    }

    /// Reads a store from `path`; a missing file is an empty store with the default palette.
    pub fn load(path: &Path) -> Result<Self, StoreError> {
        match fs::read(path) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::with_defaults()),
            Err(e) => Err(e.into()),
        }
    }

    /// Saves the store to `path` as JSON. Written beside the file and renamed into place, so a
    /// crash or a full disk never leaves half a store behind.
    pub fn save(&self, path: &Path) -> Result<(), StoreError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_vec_pretty(self)?;
        let mut tmp = path.as_os_str().to_os_string();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        fs::write(&tmp, json)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }
}

/// The tag name in a `tag:name` search token, if that is what `token` is.
pub fn query_tag(token: &str) -> Option<&str> {
    let name = token.strip_prefix("tag:").or_else(|| {
        let lower = token.get(..4)?;
        lower.eq_ignore_ascii_case("tag:").then(|| &token[4..])
    })?;
    let name = name.trim();
    (!name.is_empty()).then_some(name)
}

/// Path as the store keys it: lower case and backslashes on Windows, as typed elsewhere.
fn key(path: &Path) -> String {
    let s = path.to_string_lossy();
    if cfg!(windows) {
        s.replace('/', "\\").to_lowercase()
    } else {
        s.into_owned()
    }
}

/// Whether `path_key` is `base` itself or lies below it (at a path separator, so `C:\Work2` is
/// not under `C:\Work`).
fn is_under(path_key: &str, base: &str) -> bool {
    path_key == base
        || path_key
            .strip_prefix(base)
            .is_some_and(|rest| rest.starts_with(['/', '\\']))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_assignments() {
        let mut store = TagStore::with_defaults();
        assert_eq!(store.tags().len(), DEFAULT_TAGS.len());
        assert!(store.add_tag("Red", 0x111111).is_err());
        assert!(store.add_tag("", 0x111111).is_err());
        assert!(store.add_tag("a:b", 0x111111).is_err());
        store.add_tag("Urgent", 0x123456).expect("add");

        let p = Path::new("/tmp/work/report.pdf");
        store.assign(p, "urgent").expect("assign");
        store.assign(p, "Blue").expect("assign");
        assert!(store.assign(p, "Nope").is_err());
        assert!(store.has_tag(p, "Blue"));
        assert_eq!(store.tags_of(p), ["Blue", "Urgent"]);
        assert_eq!(store.files_with_tag("blue"), [p]);
        assert_eq!(store.files_with_all(&["Blue", "Urgent"]), [p]);
        assert!(store.files_with_all(&["Blue", "Red"]).is_empty());
        assert!(store.unassign(p, "Blue"));
        assert!(!store.unassign(p, "Blue"));
        assert_eq!(store.tagged_count(), 1);
    }

    #[test]
    fn removing_and_renaming_a_tag_follows_files() {
        let mut store = TagStore::with_defaults();
        let p = Path::new("/tmp/a.txt");
        store.assign(p, "Red").expect("assign");
        store.rename_tag("Red", "Hot").expect("rename");
        assert!(!store.has_tag(p, "Red"));
        assert!(store.has_tag(p, "Hot"));
        assert!(store.rename_tag("Hot", "Blue").is_err());
        let removed = store.remove_tag("Hot").expect("remove");
        assert_eq!(removed.name, "Hot");
        assert!(store.tags_of(p).is_empty());
        assert_eq!(store.tagged_count(), 0);
    }

    #[test]
    fn paths_follow_renames_and_disappear_with_forget() {
        let mut store = TagStore::with_defaults();
        let dir = Path::new("/tmp/proj");
        let child = dir.join("src/main.rs");
        let sibling = Path::new("/tmp/proj2/x.txt");
        store.assign(&child, "Green").expect("assign");
        store.assign(dir, "Blue").expect("assign");
        store.assign(sibling, "Blue").expect("assign");

        store.rename_path(dir, Path::new("/tmp/app"));
        assert!(store.has_tag(Path::new("/tmp/app/src/main.rs"), "Green"));
        assert!(store.has_tag(Path::new("/tmp/app"), "Blue"));
        assert!(store.has_tag(sibling, "Blue"));
        assert!(store.tags_of(&child).is_empty());

        store.forget(Path::new("/tmp/app"));
        assert_eq!(store.tagged_count(), 1);
        assert!(store.tags_of(&child).is_empty());
        assert!(store.has_tag(sibling, "Blue"));
    }

    #[test]
    fn tag_counts_lists_every_tag_in_order() {
        let mut store = TagStore::with_defaults();
        store.assign(Path::new("/a"), "Red").expect("assign");
        store.assign(Path::new("/b"), "Red").expect("assign");
        store.assign(Path::new("/a"), "Blue").expect("assign");
        let counts: Vec<(&str, usize)> = store
            .tag_counts()
            .into_iter()
            .map(|(t, n)| (t.name.as_str(), n))
            .collect();
        assert_eq!(counts[0], ("Red", 2));
        assert_eq!(counts[1], ("Orange", 0));
        assert_eq!(counts[4], ("Blue", 1));
        assert_eq!(counts.len(), DEFAULT_TAGS.len());
    }

    #[test]
    fn batch_assignment_and_filtering() {
        let mut store = TagStore::with_defaults();
        let paths = vec![
            PathBuf::from("/a"),
            PathBuf::from("/b"),
            PathBuf::from("/c"),
        ];
        assert!(store.assign_many(&paths, "Nope").is_err());
        assert_eq!(store.assign_many(&paths, "Red").expect("assign"), 3);
        assert_eq!(store.assign_many(&paths, "red").expect("again"), 0);
        assert_eq!(store.unassign_many(&paths[..2], "Red"), 2);
        assert_eq!(store.filter_by_tag(&paths, "Red"), [PathBuf::from("/c")]);
        assert_eq!(store.unassign_many(&paths, "Red"), 1);
        assert!(store.filter_by_tag(&paths, "Red").is_empty());
        assert_eq!(store.tagged_count(), 0);
    }

    #[test]
    fn json_round_trip_and_missing_file() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let file = tmp.path().join("nested/tags.json");
        assert_eq!(
            TagStore::load(&file)
                .expect("missing is empty")
                .tags()
                .len(),
            DEFAULT_TAGS.len()
        );
        let mut store = TagStore::with_defaults();
        store.add_tag("Urgent", 0xFF0000).expect("add");
        store
            .assign(Path::new("/x/y.txt"), "Urgent")
            .expect("assign");
        store.set_color("Urgent", 0x00FF00).expect("color");
        store.save(&file).expect("save");
        let back = TagStore::load(&file).expect("load");
        assert_eq!(back.tag("urgent").map(|t| t.color), Some(0x00FF00));
        assert_eq!(back.tags_of(Path::new("/x/y.txt")), ["Urgent"]);
        assert!(!tmp.path().join("nested/tags.json.tmp").exists());
    }

    #[test]
    fn query_tag_syntax() {
        assert_eq!(query_tag("tag:Red"), Some("Red"));
        assert_eq!(query_tag("TAG: work "), Some("work"));
        assert_eq!(query_tag("tag:"), None);
        assert_eq!(query_tag("tags:Red"), None);
        assert_eq!(query_tag("Red"), None);
    }
}
