//! The sort keys that need more than the entry's own fields: by tag, by the folder an item lies in
//! (its path) and by sync state. Everything here is pure; the values a comparison needs are made
//! ONCE before the sort (a batch read off the UI thread by the folder view) and handed over as one
//! `u32` rank per entry, so a comparison never reads anything.
//!
//! - Tag: the rank is the lowest position, in the user's tag list (Settings), among the tags an
//!   item has; no tag at all is [`NO_RANK`], which sorts last in both directions.
//! - Path: the rank is the place of the item's folder among all the folders present (compared
//!   component by component, digits as numbers), so a comparison is one integer compare.
//! - Sync: the state comes from the entry's attributes through [`sync_rank`] (the caller says
//!   whether the folder is inside a sync root, since an `Entry` here carries no such flag); a
//!   plain local item has no state ([`SYNC_NONE`]) and sorts last in both directions like an
//!   untagged item.
//!
//! This port keeps the rank logic self-contained: Ark's [`SortSpec`](crate::sort::SortSpec) sorts
//! the built-in columns, and [`RankedSpec`] sorts these three by the same name order
//! ([`natural_cmp`]). The per-folder layout file can store the column as Name plus its extra name
//! ([`ExtraColumn::stored`]) so that a build that does not know the new keys still reads the file.
//!
//! Ported from RustyFiles `rf-core/sortkeys.rs` (MIT).

use crate::fast::{Map as HashMap, Set as HashSet};
use std::cmp::Ordering;

use crate::entry::Entry;
use crate::sort::{SortColumn, natural_cmp};

/// "No value": an item without a tag. Sorts after every real rank whatever the direction.
pub const NO_RANK: u32 = u32::MAX;

/// FILE_ATTRIBUTE_PINNED (OneDrive & co.: "always keep on this device").
pub const ATTR_PINNED: u32 = 0x0008_0000;

/// The states of the sync column, in the order a sort by it puts them (ascending): what is only
/// in the cloud first, what is here, what is kept here on purpose last. A plain local item has no
/// state at all and its cell stays blank (a cloud folder at a drive root must not make every
/// ordinary folder beside it read as available on this device).
pub const SYNC_ONLINE_ONLY: u8 = 0;
/// The item is inside a sync root and its content is on this device.
pub const SYNC_AVAILABLE: u8 = 1;
/// The item is inside a sync root and pinned ("always keep on this device").
pub const SYNC_ALWAYS_HERE: u8 = 2;
/// The item has no sync state (a plain local item, or a stale pinned attribute).
pub const SYNC_NONE: u8 = 3;

/// The sync column's state of an entry. `in_cloud` says whether the item lies inside a cloud sync
/// root (Ark's `Entry` carries only attributes, not the root). Only an item inside a sync root
/// counts as available here, or as kept here on purpose. The pinned attribute alone is not enough:
/// Windows leaves it on files and folders that were once synced and are no longer connected to a
/// sync folder, and showing "always on this device" for them reads as if the sync were alive. So
/// a plain local item, and one that only carries the old attribute, gets no state.
pub fn sync_rank(e: &Entry, in_cloud: bool) -> u8 {
    if e.is_cloud_placeholder() {
        SYNC_ONLINE_ONLY
    } else if in_cloud && e.is_cloud_pinned() {
        SYNC_ALWAYS_HERE
    } else if in_cloud {
        SYNC_AVAILABLE
    } else {
        SYNC_NONE
    }
}

/// The tag rank of an item: the lowest `order_of(tag)` among its tags (the position of the tag in
/// the user's list), [`NO_RANK`] when it has none. A tag the list no longer knows counts as none.
pub fn tag_rank(tags: &[u32], order_of: &dyn Fn(u32) -> Option<u32>) -> u32 {
    tags.iter()
        .filter_map(|&t| order_of(t))
        .min()
        .unwrap_or(NO_RANK)
}

/// Compares two folder paths component by component (`\` or `/`), each with the natural order,
/// so `C:\a\z` comes before `C:\a b` although ' ' sorts before '\\' as a character, and a folder
/// comes right before its subfolders.
pub fn path_cmp(a: &str, b: &str) -> Ordering {
    let mut ai = a.split(['\\', '/']).filter(|c| !c.is_empty());
    let mut bi = b.split(['\\', '/']).filter(|c| !c.is_empty());
    loop {
        match (ai.next(), bi.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                let o = natural_cmp(x, y);
                if o != Ordering::Equal {
                    return o;
                }
            }
        }
    }
}

/// One rank per input folder: the position of its folder among the distinct folders in
/// [`path_cmp`] order (equal folders share a rank, the first rank is 0). Costs one sort of the
/// DISTINCT folders, not of the items.
pub fn rank_paths<'a>(folders: impl IntoIterator<Item = &'a str>) -> Vec<u32> {
    // Windows paths ignore case, so spellings that differ only in case are ONE folder: they are
    // compared by `folder_key`. (With path_cmp's byte tie-break alone, another folder could sort
    // between two spellings and split the hits of one folder into two runs.)
    let keys: Vec<String> = folders.into_iter().map(folder_key).collect();
    let mut distinct: Vec<&str> = {
        let mut seen: HashSet<&str> = HashSet::default();
        keys.iter()
            .map(String::as_str)
            .filter(|k| seen.insert(*k))
            .collect()
    };
    distinct.sort_by(|x, y| path_cmp(x, y));
    // (two keys that still compare equal, such as "01" and "1", share a rank)
    let mut rank_of: HashMap<&str, u32> =
        HashMap::with_capacity_and_hasher(distinct.len(), Default::default());
    let mut next = 0u32;
    for (i, f) in distinct.iter().enumerate() {
        if i > 0 && path_cmp(distinct[i - 1], f) != Ordering::Equal {
            next += 1;
        }
        rank_of.insert(*f, next);
    }
    keys.iter().map(|k| rank_of[k.as_str()]).collect()
}

/// The folder as Windows sees it: components lower-cased and joined with one separator, so that
/// `C:\Users`, `c:\users\` and `C:/Users` are one folder.
fn folder_key(f: &str) -> String {
    let mut out = String::with_capacity(f.len());
    for c in f.split(['\\', '/']).filter(|c| !c.is_empty()) {
        if !out.is_empty() {
            out.push('\\');
        }
        out.push_str(&c.to_lowercase());
    }
    out
}

/// A sort column beyond the ones the file list always had; sorted by a rank per entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExtraColumn {
    /// By tag: the tag's position in the user's list.
    Tag,
    /// By the folder the item lies in.
    Path,
    /// By cloud sync state.
    Sync,
}

impl ExtraColumn {
    /// The name the column is stored under after the base column.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Tag => "tag",
            Self::Path => "path",
            Self::Sync => "sync",
        }
    }

    /// How a layout file stores the column: `(key an older build knows, name of the newer key)`. A
    /// newer key is written as `Name` (the order an older build can give) plus its own name, so
    /// the older build still parses the file and just sorts by name.
    pub const fn stored(self) -> (SortColumn, Option<&'static str>) {
        (SortColumn::Name, Some(self.name()))
    }

    /// The inverse of [`stored`](Self::stored): `None` for no or an unknown extra name (a layout
    /// written by a later build), where the base column an older build would have read stands.
    pub fn from_stored(extra: Option<&str>) -> Option<Self> {
        match extra {
            Some("tag") => Some(Self::Tag),
            Some("path") => Some(Self::Path),
            Some("sync") => Some(Self::Sync),
            _ => None,
        }
    }

    /// Whether the rank is built from a side table (tag list, folder list) instead of straight
    /// from the entry. (The sync rank is computed by [`sync_rank`], one call per entry.)
    pub const fn needs_ranks(self) -> bool {
        matches!(self, Self::Tag | Self::Path)
    }
}

/// How a ranked column orders a listing: the rank first, folders first inside one rank when
/// [`dirs_first`](Self::dirs_first), then the name in the sort's direction. A missing rank
/// ([`NO_RANK`], or [`SYNC_NONE`] for the sync column) comes last whichever way the sort runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RankedSpec {
    /// The column being sorted (the rank vector says what each entry has).
    pub column: ExtraColumn,
    /// Ascending order.
    pub ascending: bool,
    /// Folders first within equal ranks, in both directions.
    pub dirs_first: bool,
}

impl RankedSpec {
    /// Spec for a column, ascending, folders first (what the built-in columns default to).
    pub const fn new(column: ExtraColumn) -> Self {
        Self {
            column,
            ascending: true,
            dirs_first: true,
        }
    }

    /// Whether rank `r` means "no value" for this column, which sorts last in both directions.
    fn missing(&self, r: u32) -> bool {
        r == NO_RANK || (self.column == ExtraColumn::Sync && r == u32::from(SYNC_NONE))
    }

    /// Rank order: rank in the sort's direction, a missing rank ([`Self::missing`]) last in both
    /// directions.
    fn rank_order(&self, ra: u32, rb: u32) -> Ordering {
        let (ma, mb) = (self.missing(ra), self.missing(rb));
        match (ma, mb) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => {
                let o = ra.cmp(&rb);
                if self.ascending { o } else { o.reverse() }
            }
        }
    }

    /// Folders before files when [`Self::dirs_first`], in both directions.
    fn dirs_order(&self, a: &Entry, b: &Entry) -> Ordering {
        if self.dirs_first {
            b.is_dir_like().cmp(&a.is_dir_like())
        } else {
            Ordering::Equal
        }
    }

    /// Name order ([`natural_cmp`]) in the sort's direction.
    fn name_order(&self, a: &Entry, b: &Entry) -> Ordering {
        let o = natural_cmp(&a.name, &b.name);
        if self.ascending { o } else { o.reverse() }
    }

    /// Compares two entries by their ranks.
    ///
    /// * By path ([`ExtraColumn::Path`]), the rank is the folder's place, so items of one folder
    ///   stay together: the rank comes first, then folders before files inside one folder (when
    ///   [`Self::dirs_first`]), then the name. Not "all folders, then all files".
    /// * By tag or sync state, folders lead the whole list (when [`Self::dirs_first`]), then the
    ///   rank comes, then the name; a missing rank sorts last whichever way the sort runs.
    pub fn compare_ranked(&self, a: &Entry, ra: u32, b: &Entry, rb: u32) -> Ordering {
        if self.column == ExtraColumn::Path {
            let rank = self.rank_order(ra, rb);
            if rank != Ordering::Equal {
                return rank;
            }
            let dirs = self.dirs_order(a, b);
            if dirs != Ordering::Equal {
                return dirs;
            }
            return self.name_order(a, b);
        }
        let dirs = self.dirs_order(a, b);
        if dirs != Ordering::Equal {
            return dirs;
        }
        let rank = self.rank_order(ra, rb);
        if rank != Ordering::Equal {
            return rank;
        }
        self.name_order(a, b)
    }

    /// Sorts `idx` (indices into `entries`) by [`Self::compare_ranked`]. `ranks` has one rank per
    /// entry (from [`tag_rank`], [`rank_paths`], or [`sync_rank`]); an entry past the end of
    /// `ranks` counts as having no rank.
    pub fn sort_indices_ranked(&self, entries: &[Entry], ranks: &[u32], idx: &mut [u32]) {
        let rank = |i: u32| ranks.get(i as usize).copied().unwrap_or(NO_RANK);
        idx.sort_by(|&i, &j| {
            self.compare_ranked(&entries[i as usize], rank(i), &entries[j as usize], rank(j))
        });
    }
}

/// The sorted order of a ranked key after a few entries changed, without sorting again: the old
/// order with the entries that are gone taken out and the changed or new ones put in by binary
/// search (the watcher case). `fresh` is the new entry list, its first `kept` entries are the old
/// ones that stayed (`remap[old index]` = their new index, `u32::MAX` = gone) and the rest are new
/// or changed ones, whose rank `rank_of_new` gives (a changed file keeps the rank it had).
/// `old_ranks` has one rank per old entry. Costs O(n + k log n) for k changes.
pub fn patch_ranked(
    spec: &RankedSpec,
    fresh: &[Entry],
    kept: usize,
    sorted_old: &[u32],
    remap: &[u32],
    old_ranks: &[u32],
    rank_of_new: impl Fn(&Entry) -> u32,
) -> Vec<u32> {
    let mut ranks = vec![NO_RANK; fresh.len()];
    for (old, &new) in remap.iter().enumerate() {
        if new != u32::MAX {
            ranks[new as usize] = old_ranks.get(old).copied().unwrap_or(NO_RANK);
        }
    }
    for j in kept..fresh.len() {
        ranks[j] = rank_of_new(&fresh[j]);
    }
    let mut v: Vec<u32> = sorted_old
        .iter()
        .filter_map(|&i| remap.get(i as usize).copied().filter(|&j| j != u32::MAX))
        .collect();
    for j in kept..fresh.len() {
        let pos = v.partition_point(|&x| {
            spec.compare_ranked(&fresh[x as usize], ranks[x as usize], &fresh[j], ranks[j])
                == Ordering::Less
        });
        v.insert(pos, j as u32);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entry::EntryKind;
    use crate::sort::SortColumn;

    const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
    const FILE_ATTRIBUTE_ARCHIVE: u32 = 0x20;
    const FILE_ATTRIBUTE_OFFLINE: u32 = 0x1000;
    const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;

    fn file(name: &str, a: u32) -> Entry {
        Entry::new(name, EntryKind::File, 1, None, a)
    }

    /// A folder that was synced once and is no longer connected keeps the pinned attribute
    /// ("always keep on this device") but lies outside any sync root now: it has no sync state,
    /// not a state that looks like a live sync.
    #[test]
    fn a_pinned_attribute_without_the_cloud_tag_is_no_sync_state() {
        let old = file("old", FILE_ATTRIBUTE_DIRECTORY | ATTR_PINNED);
        assert_eq!(sync_rank(&old, false), SYNC_NONE);
        let live = file("live", FILE_ATTRIBUTE_DIRECTORY | ATTR_PINNED);
        assert_eq!(sync_rank(&live, true), SYNC_ALWAYS_HERE);
    }

    #[test]
    fn sync_states_follow_the_columns_three_cases_in_the_stated_order() {
        let online = file("a", FILE_ATTRIBUTE_OFFLINE);
        let recall = file("b", FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS);
        let here = file("c", FILE_ATTRIBUTE_ARCHIVE);
        let pinned = file("d", FILE_ATTRIBUTE_ARCHIVE | ATTR_PINNED);
        // a placeholder that is also pinned is still only online (the column draws the cloud
        // first)
        let both = file("e", FILE_ATTRIBUTE_OFFLINE | ATTR_PINNED);
        // a plain local folder beside a sync folder has no sync state
        let plain = file("f", FILE_ATTRIBUTE_DIRECTORY);
        let in_cloud = |e: &Entry| &*e.name != "f";
        assert_eq!(
            [&online, &recall, &here, &pinned, &both, &plain].map(|e| sync_rank(e, in_cloud(e))),
            [0, 0, 1, 2, 0, SYNC_NONE]
        );
        let es = vec![pinned, here, online, recall, plain];
        let ranks: Vec<u32> = es.iter().map(|e| u32::from(sync_rank(e, true))).collect();
        // "plain" is the last one: no state, given explicitly as SYNC_NONE
        let ranks = [ranks[0], ranks[1], ranks[2], ranks[3], u32::from(SYNC_NONE)];
        let mut idx: Vec<u32> = (0..5).collect();
        RankedSpec::new(ExtraColumn::Sync).sort_indices_ranked(&es, &ranks, &mut idx);
        // online-only (a, b by name), available, always here, no state last
        assert_eq!(idx, vec![2, 3, 1, 0, 4]);
        let desc = RankedSpec {
            ascending: false,
            ..RankedSpec::new(ExtraColumn::Sync)
        };
        desc.sort_indices_ranked(&es, &ranks, &mut idx);
        // no state stays last in this direction too
        assert_eq!(idx, vec![0, 1, 3, 2, 4]);
    }

    #[test]
    fn a_tag_rank_is_the_lowest_position_in_the_users_list() {
        let order = |t: u32| match t {
            10 => Some(0),
            20 => Some(1),
            30 => Some(2),
            _ => None,
        };
        assert_eq!(tag_rank(&[30, 20], &order), 1);
        assert_eq!(tag_rank(&[20, 10], &order), 0);
        assert_eq!(tag_rank(&[], &order), NO_RANK);
        // a tag that was deleted from the list counts as none
        assert_eq!(tag_rank(&[99], &order), NO_RANK);
        assert_eq!(tag_rank(&[99, 30], &order), 2);
    }

    #[test]
    fn tagged_items_come_first_by_tag_order_then_name_and_untagged_stay_last_both_ways() {
        let es = vec![
            file("untagged-b", 0),                           // 0
            file("blue-a", 0),                               // 1
            file("red-z", 0),                                // 2
            file("red-a", 0),                                // 3
            file("untagged-a", 0),                           // 4
            Entry::new("a-dir", EntryKind::Dir, 0, None, 0), // 5, red
        ];
        // positions in the user's list: red 0, blue 1
        let ranks = vec![NO_RANK, 1, 0, 0, NO_RANK, 0];
        let mut idx: Vec<u32> = (0..6).collect();
        let asc = RankedSpec::new(ExtraColumn::Tag);
        asc.sort_indices_ranked(&es, &ranks, &mut idx);
        // folders first (the default), red by name, blue, then untagged by name
        assert_eq!(idx, vec![5, 3, 2, 1, 4, 0]);
        let desc = RankedSpec {
            ascending: false,
            ..asc
        };
        desc.sort_indices_ranked(&es, &ranks, &mut idx);
        // direction flips the tag order and the names, the untagged are STILL last
        assert_eq!(idx, vec![5, 1, 2, 3, 0, 4]);
        // no folder preference: the folder is just a red item
        let mixed = RankedSpec {
            dirs_first: false,
            ..asc
        };
        mixed.sort_indices_ranked(&es, &ranks, &mut idx);
        assert_eq!(idx, vec![5, 3, 2, 1, 4, 0]);
    }

    #[test]
    fn a_rank_vector_that_is_too_short_does_not_panic_and_counts_as_none() {
        let es = vec![file("b", 0), file("a", 0), file("c", 0)];
        let mut idx: Vec<u32> = (0..3).collect();
        RankedSpec::new(ExtraColumn::Tag).sort_indices_ranked(&es, &[0], &mut idx);
        // entry 0 has rank 0, the others (no rank given) are untagged
        assert_eq!(idx, vec![0, 1, 2]);
    }

    #[test]
    fn folder_paths_compare_component_by_component() {
        assert_eq!(path_cmp(r"C:\a\z", r"C:\a b"), Ordering::Less);
        assert_eq!(path_cmp(r"C:\a", r"C:\a\b"), Ordering::Less);
        assert_eq!(path_cmp(r"C:\d2", r"C:\d10"), Ordering::Less);
        // spellings that differ only in case are different but stay next to each other, both
        // ways round
        assert_ne!(path_cmp(r"C:\A", r"c:\a"), Ordering::Equal);
        assert_eq!(
            path_cmp(r"C:\A", r"c:\a"),
            path_cmp(r"c:\a", r"C:\A").reverse()
        );
        assert_eq!(path_cmp(r"C:\x\", r"C:\x"), Ordering::Equal);
        assert_eq!(path_cmp("C:/x/y", r"C:\x\y"), Ordering::Equal);
    }

    #[test]
    fn paths_are_ranked_by_folder_and_equal_folders_share_a_rank() {
        let folders = [r"D:\b", r"C:\z", r"C:\a\sub", r"D:\b", r"C:\a", r"C:\z"];
        // distinct, in order: C:\a 0, C:\a\sub 1, C:\z 2, D:\b 3
        assert_eq!(rank_paths(folders), vec![3, 2, 1, 3, 0, 2]);
        assert!(rank_paths(std::iter::empty::<&str>()).is_empty());
    }

    #[test]
    fn a_sort_by_path_groups_by_folder_then_name() {
        let es = vec![
            file("b.txt", 0),
            file("a.txt", 0),
            file("z.txt", 0),
            file("a.txt", 0),
        ];
        let folders = [r"C:\two", r"C:\two", r"C:\one", r"C:\one"];
        let ranks = rank_paths(folders);
        let mut idx: Vec<u32> = (0..4).collect();
        let spec = RankedSpec::new(ExtraColumn::Path);
        spec.sort_indices_ranked(&es, &ranks, &mut idx);
        // one: a.txt(3), z.txt(2); two: a.txt(1), b.txt(0)
        assert_eq!(idx, vec![3, 2, 1, 0]);
        let desc = RankedSpec {
            ascending: false,
            ..spec
        };
        desc.sort_indices_ranked(&es, &ranks, &mut idx);
        assert_eq!(idx, vec![0, 1, 2, 3]);
    }

    #[test]
    fn spellings_of_one_folder_that_differ_in_case_share_a_rank_and_stay_one_block() {
        // Windows paths ignore case: a root typed as c:\users and one returned as C:\Users are
        // one folder, and a different folder that sorts between the two spellings must not split
        // them
        let folders = [r"C:\Users\Foo", r"C:\Users\Zed", r"c:\users\foo"];
        assert_eq!(rank_paths(folders), vec![0, 1, 0]);
        let es = vec![file("b.txt", 0), file("a.txt", 0), file("c.txt", 0)];
        let ranks = rank_paths(folders);
        let mut idx: Vec<u32> = (0..3).collect();
        RankedSpec::new(ExtraColumn::Path).sort_indices_ranked(&es, &ranks, &mut idx);
        // both hits of the one folder (b.txt, c.txt by name), then the other folder's a.txt
        assert_eq!(idx, vec![0, 2, 1]);
    }

    #[test]
    fn a_sort_by_path_keeps_each_folders_hits_together_with_folders_first_only_inside_a_folder() {
        let dir = |n: &str| Entry::new(n, EntryKind::Dir, 0, None, 0);
        // x is a directory hit in C:\two, a a file hit in C:\one, y a directory hit in C:\one
        let es = vec![dir("x"), file("a", 0), dir("y"), file("b", 0)];
        let folders = [r"C:\two", r"C:\one", r"C:\one", r"C:\two"];
        let ranks = rank_paths(folders);
        let mut idx: Vec<u32> = (0..4).collect();
        let spec = RankedSpec::new(ExtraColumn::Path);
        spec.sort_indices_ranked(&es, &ranks, &mut idx);
        // one: y (directory first), a; two: x (directory first), b. Not "all directories, then
        // all files".
        assert_eq!(idx, vec![2, 1, 0, 3]);
        // descending flips the folders and the names but a directory still leads inside its
        // folder
        let desc = RankedSpec {
            ascending: false,
            ..spec
        };
        desc.sort_indices_ranked(&es, &ranks, &mut idx);
        assert_eq!(idx, vec![0, 3, 2, 1]);
        // folders not preferred: the folder, then the name alone
        let mixed = RankedSpec {
            dirs_first: false,
            ..spec
        };
        mixed.sort_indices_ranked(&es, &ranks, &mut idx);
        assert_eq!(idx, vec![1, 2, 3, 0]);
    }

    #[test]
    fn patching_a_ranked_order_removes_the_gone_and_places_the_new_by_their_rank() {
        // old entries: a(tag 0), b(untagged), c(tag 1), d(untagged); sorted: a c b d
        let old_ranks = vec![0, NO_RANK, 1, NO_RANK];
        let old_sorted = vec![0u32, 2, 1, 3];
        // b is gone and c was changed (it comes back at the end, carrying its rank); e is new.
        // fresh = a, d, e, c; kept = 2 (a, d)
        let fresh = vec![file("a", 0), file("d", 0), file("e", 0), file("c", 0)];
        let remap = vec![0, u32::MAX, u32::MAX, 1];
        let spec = RankedSpec::new(ExtraColumn::Tag);
        let v = patch_ranked(&spec, &fresh, 2, &old_sorted, &remap, &old_ranks, |e| {
            if &*e.name == "c" { 1 } else { NO_RANK }
        });
        // a (0), c (1), then the untagged by name: d, e
        assert_eq!(v, vec![0, 3, 1, 2]);
        // the result is what a full sort with the same ranks gives
        let ranks = vec![0, NO_RANK, NO_RANK, 1];
        let mut full: Vec<u32> = (0..4).collect();
        spec.sort_indices_ranked(&fresh, &ranks, &mut full);
        assert_eq!(v, full);
    }

    #[test]
    fn the_new_keys_are_stored_as_name_plus_their_own_name_and_read_back() {
        for k in [ExtraColumn::Tag, ExtraColumn::Path, ExtraColumn::Sync] {
            let (base, extra) = k.stored();
            assert_eq!(
                base,
                SortColumn::Name,
                "an older build must be able to read {k:?}"
            );
            assert_eq!(ExtraColumn::from_stored(extra), Some(k));
            assert!(extra.is_some());
        }
        for k in [ExtraColumn::Tag, ExtraColumn::Path] {
            assert!(k.needs_ranks());
        }
        assert!(!ExtraColumn::Sync.needs_ranks());
        // a name from a later build: no extra column, the base column stands
        assert_eq!(ExtraColumn::from_stored(Some("owner")), None);
        assert_eq!(ExtraColumn::from_stored(None), None);
    }
}
