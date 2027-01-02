//! A phone's folder (a Windows portable-device shell folder) read again without starting over.
//!
//! WHY: in a phone's folder with its pictures shown, deleting one photo read the whole folder
//! again from nothing: the list went empty, every item came back over USB, and every picture was
//! asked of the phone again. Now:
//!
//! * a new reading is put against the items on screen by parsing name (the phone's object id, which
//!   stays the same while the object is there) with [`merge_shell_listing`]: unchanged items keep
//!   their places, changed ones are replaced where they are, gone ones leave, new ones come after
//!   the old in the order the shell gave; several asks within [`MERGE_WAIT`] are one reading;
//! * the last listing of each shell folder is kept in memory ([`ListingCache`]), so coming back to
//!   a phone's folder shows its last listing at once while it is read again.
//!
//! The background reading, the list swap and the picture cache stay in the app. Ported from
//! RustyFiles `rf-app/src/folder_view/shell_merge.rs` (MIT).

#![forbid(unsafe_code)]

use crate::fast::{Map as HashMap, Set as HashSet};
use std::hash::BuildHasher;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::entry::{Entry, EntryKind};

/// How long the asks to read a phone's folder again are gathered before one reading (a burst of
/// operations is one).
pub const MERGE_WAIT: Duration = Duration::from_millis(400);

/// How many shell folders' last listings are kept in memory for coming back to them.
pub const KEPT_FOLDERS: usize = 24;

/// One item of a shell folder listing, as Windows' shell namespace gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellChild {
    /// Display name.
    pub name: String,
    /// Parsing name: unique for the lifetime of the item (a phone's object id).
    pub parsing: String,
    /// Whether it is a folder.
    pub is_folder: bool,
    /// Its path on a real filesystem, when it has one (a drive root, a mapped network share).
    pub fs_path: Option<PathBuf>,
    /// Size in bytes, when the shell knows it.
    pub size: Option<u64>,
    /// Last write time in milliseconds since the Unix epoch.
    pub modified_ms: Option<i64>,
    /// Creation time in milliseconds since the Unix epoch.
    pub created_ms: Option<i64>,
}

/// The last listing of shell folders read in this process, by parsing name, most recent last.
/// The app holds one of these next to the folder view (the original module used a process-wide
/// mutex; a value kept with the view is easier to test and does not leak between sessions).
#[derive(Debug, Default, Clone)]
pub struct ListingCache {
    entries: Vec<(String, Arc<Vec<ShellChild>>)>,
}

impl ListingCache {
    /// An empty cache.
    pub fn new() -> Self {
        Self::default()
    }

    /// Keeps `items` as the last listing of the shell folder `parsing` (the oldest one goes beyond
    /// [`KEPT_FOLDERS`]). The parsing name is compared without regard to ASCII case.
    pub fn remember(&mut self, parsing: &str, items: &[ShellChild]) {
        self.entries
            .retain(|(p, _)| !p.eq_ignore_ascii_case(parsing));
        self.entries
            .push((parsing.to_string(), Arc::new(items.to_vec())));
        let over = self.entries.len().saturating_sub(KEPT_FOLDERS);
        self.entries.drain(..over);
    }

    /// The last listing of the shell folder `parsing`, when it was read in this process.
    pub fn kept(&self, parsing: &str) -> Option<Arc<Vec<ShellChild>>> {
        self.entries
            .iter()
            .rev()
            .find(|(p, _)| p.eq_ignore_ascii_case(parsing))
            .map(|(_, l)| Arc::clone(l))
    }
}

/// The list entry of a shell item, as the listing makes it. Negative millisecond times (before
/// 1970) are clamped to the epoch; a missing time leaves the field empty.
pub fn entry_of(c: &ShellChild) -> Entry {
    let kind = if c.is_folder {
        EntryKind::Dir
    } else {
        EntryKind::File
    };
    let mut e = Entry::new(
        c.name.clone(),
        kind,
        c.size.unwrap_or(0),
        time_of(c.modified_ms),
        0,
    );
    e.created = time_of(c.created_ms);
    e
}

/// Milliseconds since the Unix epoch as a `SystemTime`; `None` when absent or negative.
fn time_of(ms: Option<i64>) -> Option<SystemTime> {
    let ms = u64::try_from(ms?).ok()?;
    UNIX_EPOCH.checked_add(Duration::from_millis(ms))
}

/// Whether a shell item is still the same item as far as the list shows it (its name, size, times,
/// kind and filesystem path).
fn same_item(a: &ShellChild, b: &ShellChild) -> bool {
    a.name == b.name
        && a.size == b.size
        && a.modified_ms == b.modified_ms
        && a.created_ms == b.created_ms
        && a.is_folder == b.is_folder
        && a.fs_path == b.fs_path
}

/// What a new reading of a shell folder changes in the list: the items in their new order, and for
/// each one the index of the old item it is (`Some`, kept as it was) or `None` (new or changed:
/// made again). Counted for the log.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Merge {
    /// Items of the merged list, in the order they are shown.
    pub items: Vec<ShellChild>,
    /// For each item in `items`: its index in the old list when it was kept unchanged.
    pub from_old: Vec<Option<usize>>,
    /// New items that were not in the old list.
    pub added: usize,
    /// Old items the new reading no longer has.
    pub removed: usize,
    /// Items still present whose listing fields changed.
    pub changed: usize,
    /// Items taken over unchanged, entry and all.
    pub kept: usize,
}

impl Merge {
    /// Nothing changed: the list stays as it is.
    pub fn is_same(&self) -> bool {
        self.added == 0 && self.removed == 0 && self.changed == 0
    }
}

/// Puts a new reading `found` of a shell folder against the items shown, `old`, by parsing name.
/// The old items keep their places; the gone ones leave; new ones come after them, in the order
/// the shell gave. An item found twice (a shell that repeats one) is taken once. Pure.
pub fn merge_shell_listing(old: &[ShellChild], found: Vec<ShellChild>) -> Merge {
    let mut fresh: HashMap<&str, usize> =
        HashMap::with_capacity_and_hasher(found.len(), Default::default());
    for (i, c) in found.iter().enumerate() {
        fresh.entry(c.parsing.as_str()).or_insert(i);
    }
    let mut m = Merge::default();
    let mut taken: HashSet<usize> =
        HashSet::with_capacity_and_hasher(found.len(), Default::default());
    for (oi, o) in old.iter().enumerate() {
        match fresh.get(o.parsing.as_str()) {
            Some(&ni) if taken.insert(ni) => {
                let n = &found[ni];
                if same_item(o, n) {
                    m.items.push(o.clone());
                    m.from_old.push(Some(oi));
                    m.kept += 1;
                } else {
                    m.items.push(n.clone());
                    m.from_old.push(None);
                    m.changed += 1;
                }
            }
            _ => m.removed += 1,
        }
    }
    let mut seen: HashSet<&str> = old.iter().map(|o| o.parsing.as_str()).collect();
    for c in &found {
        if seen.insert(c.parsing.as_str()) {
            m.items.push(c.clone());
            m.from_old.push(None);
            m.added += 1;
        }
    }
    m
}

/// The items left when our own delete removed the items named by `parsings`: a parsing name of an
/// item or its filesystem path. Returns the indices kept and whether anything was removed (when
/// nothing matched, the list does not know what it shows and the caller should read again).
pub fn without_shell_items<S: BuildHasher>(
    items: &[ShellChild],
    parsings: &std::collections::HashSet<String, S>,
) -> (Vec<usize>, bool) {
    let keep: Vec<usize> = items
        .iter()
        .enumerate()
        .filter(|(_, c)| {
            let gone = parsings.contains(&c.parsing)
                || c.fs_path
                    .as_ref()
                    .is_some_and(|p| parsings.contains(&*p.to_string_lossy()));
            !gone
        })
        .map(|(i, _)| i)
        .collect();
    let removed = keep.len() != items.len();
    (keep, removed)
}

#[cfg(test)]
mod tests {
    use crate::fast::Set as HashSet;

    use super::ShellChild;
    use super::{KEPT_FOLDERS, ListingCache, entry_of, merge_shell_listing, without_shell_items};

    fn item(id: u32, name: &str, size: u64, t: i64) -> ShellChild {
        ShellChild {
            name: name.into(),
            parsing: format!(
                r"::{{20D04FE0-3AEA-1069-A2D8-08002B30309D}}\\\?\usb#phone\SID-{{10001,,1}}\{{{id:08X}-0000-0000-0000-000000000000}}"
            ),
            is_folder: false,
            fs_path: None,
            size: Some(size),
            modified_ms: Some(t),
            created_ms: Some(t),
        }
    }

    #[test]
    fn a_new_reading_keeps_the_unchanged_items_and_puts_in_only_the_differences() {
        let old = vec![
            item(1, "a.jpg", 10, 1),
            item(2, "b.jpg", 20, 2),
            item(3, "c.jpg", 30, 3),
        ];
        // b deleted, c changed (another size), d new; the shell gives them in another order
        let found = vec![
            item(4, "d.jpg", 40, 4),
            item(3, "c.jpg", 31, 5),
            item(1, "a.jpg", 10, 1),
        ];
        let m = merge_shell_listing(&old, found);
        assert_eq!((m.kept, m.changed, m.added, m.removed), (1, 1, 1, 1));
        let names: Vec<&str> = m.items.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            ["a.jpg", "c.jpg", "d.jpg"],
            "the old items keep their places, the new ones come after them"
        );
        assert_eq!(
            m.from_old,
            [Some(0), None, None],
            "only the unchanged one is taken over as it was"
        );
        assert_eq!(
            m.items[1].size,
            Some(31),
            "a changed item is the new reading's"
        );
        assert!(!m.is_same());
    }

    #[test]
    fn the_same_folder_read_again_changes_nothing() {
        let old = vec![item(1, "a.jpg", 10, 1), item(2, "b.jpg", 20, 2)];
        let m = merge_shell_listing(&old, old.iter().rev().cloned().collect());
        assert!(m.is_same());
        assert_eq!(m.from_old, [Some(0), Some(1)]);
        // an item the shell gives twice is one
        let m = merge_shell_listing(
            &old,
            vec![
                item(1, "a.jpg", 10, 1),
                item(1, "a.jpg", 10, 1),
                item(2, "b.jpg", 20, 2),
            ],
        );
        assert!(m.is_same(), "{m:?}");
        assert_eq!(m.items.len(), 2);
        // an empty folder read again, and everything gone
        assert!(merge_shell_listing(&[], Vec::new()).is_same());
        let gone = merge_shell_listing(&old, Vec::new());
        assert_eq!((gone.removed, gone.items.len()), (2, 0));
    }

    #[test]
    fn a_folder_left_and_come_back_to_shows_its_last_listing() {
        let a = r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\\?\usb#phone-test-kept\SID-1\{0009}";
        let mut cache = ListingCache::new();
        assert!(cache.kept(a).is_none());
        cache.remember(a, &[item(1, "a.jpg", 10, 1)]);
        cache.remember(a, &[item(1, "a.jpg", 10, 1), item(2, "b.jpg", 20, 2)]);
        let kept = cache
            .kept(&a.to_uppercase())
            .expect("kept, found without regard to case");
        assert_eq!(kept.len(), 2, "the last one");
        for i in 0..KEPT_FOLDERS {
            cache.remember(&format!("{a}-other-{i}"), &[]);
        }
        assert!(cache.kept(a).is_none(), "the oldest goes beyond the limit");
    }

    #[test]
    fn an_entry_carries_the_shell_fields_and_its_times() {
        let mut c = item(7, "photo.jpg", 1234, 1_700_000_000_000);
        c.is_folder = false;
        let e = entry_of(&c);
        assert_eq!(&*e.name, "photo.jpg");
        assert_eq!(e.kind, super::EntryKind::File);
        assert_eq!(e.size, 1234);
        assert!(e.modified.is_some() && e.created.is_some());
        c.is_folder = true;
        c.modified_ms = Some(-5);
        let e = entry_of(&c);
        assert_eq!(e.kind, super::EntryKind::Dir);
        assert!(e.modified.is_none());
    }

    #[test]
    fn a_delete_takes_out_the_named_items_and_reports_when_nothing_matched() {
        let items = vec![
            item(1, "a.jpg", 10, 1),
            item(2, "b.jpg", 20, 2),
            item(3, "c.jpg", 30, 3),
        ];
        let mut gone = HashSet::default();
        gone.insert(items[1].parsing.clone());
        let (keep, removed) = without_shell_items(&items, &gone);
        assert!(removed);
        assert_eq!(keep, vec![0, 2]);
        let none: HashSet<String> = HashSet::default();
        let (keep, removed) = without_shell_items(&items, &none);
        assert!(!removed);
        assert_eq!(keep.len(), 3);
    }
}
