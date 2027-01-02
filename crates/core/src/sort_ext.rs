//! The part of sorting by tag, by path (the folder an item lies in) and by sync state that lives
//! inside the folder view.
//!
//! The comparisons and the rank helpers are [`crate::sortkeys`]; this module adds what the view
//! needs around them:
//!
//! - [`tag_table`] and [`tag_table_in`] turn QW's tag store into the lower-cased path → tag-rank
//!   table the sort reads (the rank is the lowest position in the user's tag list);
//! - [`make_ranks`] makes one rank per entry once, on a worker thread, from what the view already
//!   holds (the tag table, the parent folders of search hits) — no comparison ever reads anything;
//! - [`SortOffers`], [`offers_for`], [`ranks_order_the_list`] and [`key_after_reset`] decide what
//!   the sort menu offers and what happens to a sort key when the view goes to another folder.
//!
//! The background job, its epoch and the list's sort cache stay in the app. Ported from RustyFiles
//! `rf-app/src/folder_view/sort_ext.rs` (MIT), adapted to QW's name-based tag store and
//! [`ExtraColumn`] keys.

#![forbid(unsafe_code)]

use crate::fast::Map as HashMap;
use std::hash::BuildHasher;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::entry::Entry;
use crate::navtree::norm;
use crate::sortkeys::{ExtraColumn, NO_RANK, rank_paths};
use crate::tags::TagStore;

/// Which of the added sort keys the menu and the headers offer here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SortOffers {
    /// Sorting by tag.
    pub tag: bool,
    /// Sorting by the folder an item lies in.
    pub path: bool,
    /// Sorting by cloud sync state.
    pub sync: bool,
}

/// Where the folder of each entry comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Folders {
    /// One folder for all of them (a plain listing).
    Same(PathBuf),
    /// Each entry's own (search, a tag's page, a library).
    Each(Vec<Arc<Path>>),
}

impl Folders {
    /// The folder of entry `i`; an absent entry in [`Folders::Each`] has none.
    fn of(&self, i: usize) -> &Path {
        match self {
            Self::Same(p) => p,
            Self::Each(v) => v.get(i).map_or_else(|| Path::new(""), |p| p),
        }
    }
}

/// The tag store as the sort needs it: the normalised path of every tagged item → its tag rank
/// (the position of its first tag in the user's list). Items without a tag are left out.
pub fn tag_table(store: &TagStore) -> HashMap<String, u32> {
    let mut table: HashMap<String, u32> = HashMap::default();
    for (position, tag) in store.tags().iter().enumerate() {
        let rank = u32::try_from(position).unwrap_or(NO_RANK);
        for path in store.files_with_tag(&tag.name) {
            table
                .entry(norm(&path))
                .and_modify(|r| *r = (*r).min(rank))
                .or_insert(rank);
        }
    }
    table
}

/// [`tag_table`] for a plain folder: only the tagged items that lie DIRECTLY in `folder`, so a
/// subfolder's items and a folder whose name starts the same are left out. A trailing separator
/// is accepted and a drive root works the same.
pub fn tag_table_in(store: &TagStore, folder: &Path) -> HashMap<String, u32> {
    let want = norm(folder);
    let mut table: HashMap<String, u32> = HashMap::default();
    for (position, tag) in store.tags().iter().enumerate() {
        let rank = u32::try_from(position).unwrap_or(NO_RANK);
        for path in store.files_with_tag(&tag.name) {
            if path.parent().map(norm).as_deref() != Some(want.as_str()) {
                continue;
            }
            table
                .entry(norm(&path))
                .and_modify(|r| *r = (*r).min(rank))
                .or_insert(rank);
        }
    }
    table
}

/// Whether the ranks of `column` order the list now. A sort by a property column leaves the fixed
/// key (`Tag`, `Path`) underneath unchanged and keeps its own order in the same place: while it is
/// in force the ranks must not install theirs.
pub fn ranks_order_the_list(column: ExtraColumn, property_sort_active: bool) -> bool {
    column.needs_ranks() && !property_sort_active
}

/// The extra key a view keeps after it goes to another folder: a sort by path only means something
/// where results from several folders are listed, so it ends in a plain folder (`None`: no extra
/// key, the base key stays).
pub fn key_after_reset(
    column: ExtraColumn,
    results_from_many_folders: bool,
) -> Option<ExtraColumn> {
    if column == ExtraColumn::Path && !results_from_many_folders {
        None
    } else {
        Some(column)
    }
}

/// What the sort menu offers beyond the fixed keys. A key in force (`in_force`) is always listed,
/// so the menu can show it checked.
pub fn offers_for(
    in_force: Option<ExtraColumn>,
    is_search: bool,
    has_path: bool,
    sync_possible: bool,
) -> SortOffers {
    SortOffers {
        // anywhere the items have paths (a listing, search hits, a tag's page)
        tag: in_force == Some(ExtraColumn::Tag) || is_search || has_path,
        // only where entries from several folders are listed together
        path: in_force == Some(ExtraColumn::Path) || is_search,
        sync: in_force == Some(ExtraColumn::Sync) || sync_possible,
    }
}

/// One rank per entry for `column` (Tag or Path); runs on a worker thread. Pure: it reads only what
/// it is given. Any other column needs no ranks and yields an empty vector.
pub fn make_ranks<S: BuildHasher>(
    column: ExtraColumn,
    entries: &[Entry],
    folders: &Folders,
    tags: &std::collections::HashMap<String, u32, S>,
) -> Vec<u32> {
    match column {
        ExtraColumn::Tag => {
            // (nothing is tagged: no path is built at all)
            if tags.is_empty() {
                return vec![NO_RANK; entries.len()];
            }
            entries
                .iter()
                .enumerate()
                .map(|(i, e)| {
                    let key = norm(&folders.of(i).join(&*e.name));
                    tags.get(&key).copied().unwrap_or(NO_RANK)
                })
                .collect()
        }
        ExtraColumn::Path => match folders {
            Folders::Same(_) => vec![0; entries.len()],
            Folders::Each(v) => {
                let text: Vec<std::borrow::Cow<'_, str>> =
                    v.iter().map(|p| p.to_string_lossy()).collect();
                let mut ranks = rank_paths(text.iter().map(|c| &**c));
                ranks.resize(entries.len(), NO_RANK);
                ranks
            }
        },
        ExtraColumn::Sync => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use crate::fast::Map as HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use crate::entry::{Entry, EntryKind};
    use crate::sortkeys::{ExtraColumn, NO_RANK, RankedSpec};
    use crate::tags::TagStore;

    use super::{
        Folders, SortOffers, key_after_reset, make_ranks, offers_for, ranks_order_the_list,
        tag_table, tag_table_in,
    };

    fn file(name: &str) -> Entry {
        Entry::new(name, EntryKind::File, 1, None, 0)
    }

    /// A store with the user's list Blue first, Red second, and three files in `/docs`.
    fn store() -> TagStore {
        let mut s = TagStore::default();
        s.add_tag("Blue", 1).unwrap();
        s.add_tag("Red", 2).unwrap();
        s.assign(Path::new("/docs/Report.txt"), "Red").unwrap();
        s.assign(Path::new("/docs/both.txt"), "Red").unwrap();
        s.assign(Path::new("/docs/both.txt"), "Blue").unwrap();
        s
    }

    #[test]
    fn the_tag_table_holds_the_lowest_position_of_each_tagged_path() {
        let t = tag_table(&store());
        assert_eq!(t.get(r"\docs\report.txt"), Some(&1));
        assert_eq!(t.get(r"\docs\both.txt"), Some(&0));
        assert_eq!(t.len(), 2);
    }

    #[test]
    fn a_property_sort_in_force_keeps_the_ranks_from_ordering_the_list() {
        assert!(ranks_order_the_list(ExtraColumn::Tag, false));
        assert!(ranks_order_the_list(ExtraColumn::Path, false));
        assert!(!ranks_order_the_list(ExtraColumn::Tag, true));
        assert!(!ranks_order_the_list(ExtraColumn::Path, true));
        // keys that need no ranks never do, property sort or not
        assert!(!ranks_order_the_list(ExtraColumn::Sync, false));
        assert!(!ranks_order_the_list(ExtraColumn::Sync, true));
    }

    #[test]
    fn a_sort_by_path_ends_in_a_plain_folder_and_nothing_else_changes() {
        assert_eq!(key_after_reset(ExtraColumn::Path, false), None);
        assert_eq!(
            key_after_reset(ExtraColumn::Path, true),
            Some(ExtraColumn::Path)
        );
        for k in [ExtraColumn::Tag, ExtraColumn::Sync] {
            assert_eq!(key_after_reset(k, false), Some(k));
            assert_eq!(key_after_reset(k, true), Some(k));
        }
    }

    #[test]
    fn the_sort_menu_offers_tag_where_items_have_paths_path_only_in_results_and_sync_only_where_it_shows()
     {
        // a plain folder without cloud files
        assert_eq!(
            offers_for(None, false, true, false),
            SortOffers {
                tag: true,
                path: false,
                sync: false
            }
        );
        // a plain folder with cloud files and the sync column on
        assert_eq!(
            offers_for(None, false, true, true),
            SortOffers {
                tag: true,
                path: false,
                sync: true
            }
        );
        // search results: every folder
        assert_eq!(
            offers_for(None, true, false, false),
            SortOffers {
                tag: true,
                path: true,
                sync: false
            }
        );
        // a folder with no paths (a phone, an archive listing): none of the three
        assert_eq!(
            offers_for(None, false, false, false),
            SortOffers {
                tag: false,
                path: false,
                sync: false
            }
        );
        // a key in force is always listed so that the menu can show it checked
        assert!(offers_for(Some(ExtraColumn::Path), false, true, false).path);
        assert!(offers_for(Some(ExtraColumn::Sync), false, false, false).sync);
        assert!(offers_for(Some(ExtraColumn::Tag), false, false, false).tag);
    }

    #[test]
    fn the_table_of_a_plain_folder_holds_only_the_tagged_items_directly_in_it() {
        let mut s = store();
        let mut add = |path: &str, tag: &str| {
            s.assign(Path::new(path), tag).unwrap();
        };
        add("/docs/Sub/deep.txt", "Red"); // a subfolder's item
        add("/docsX/near.txt", "Red"); // a folder whose name starts the same
        add("/other/other.txt", "Red");
        add("/doc/before.txt", "Red");
        let t = tag_table_in(&s, Path::new("/docs"));
        let mut keys: Vec<&String> = t.keys().collect();
        keys.sort();
        assert_eq!(keys, vec![r"\docs\both.txt", r"\docs\report.txt"]);
        assert_eq!(t[r"\docs\both.txt"], 0);
        // a trailing separator and a root work the same
        assert_eq!(tag_table_in(&s, Path::new("/docs/")), t);
        assert_eq!(tag_table_in(&s, Path::new("/")).len(), 0);
        let mut root = store();
        root.assign(Path::new("/top.txt"), "Blue").unwrap();
        assert_eq!(
            tag_table_in(&root, Path::new("/"))
                .keys()
                .collect::<Vec<_>>(),
            vec![r"\top.txt"]
        );
        // the plain folder's table and the whole table agree on every item in the folder
        for (k, v) in &t {
            assert_eq!(tag_table(&s)[k], *v);
        }
    }

    #[test]
    fn tag_ranks_are_found_by_the_normalised_path_of_each_entry() {
        let t = tag_table(&store());
        let es = vec![
            file("REPORT.txt"),
            file("other.txt"),
            file("both.txt"),
            file("gone.txt"),
        ];
        let r = make_ranks(
            ExtraColumn::Tag,
            &es,
            &Folders::Same(PathBuf::from("/docs")),
            &t,
        );
        assert_eq!(r, vec![1, NO_RANK, 0, NO_RANK]);
        // search hits: each entry has its own folder
        let each = Folders::Each(vec![
            Path::new("/docs").into(),
            Path::new("/elsewhere").into(),
            Path::new("/docs").into(),
            Path::new("/docs").into(),
        ]);
        assert_eq!(
            make_ranks(ExtraColumn::Tag, &es, &each, &t),
            vec![1, NO_RANK, 0, NO_RANK]
        );
    }

    #[test]
    fn with_nothing_tagged_no_path_is_built_and_every_rank_is_none() {
        let es = vec![file("a"), file("b")];
        let r = make_ranks(
            ExtraColumn::Tag,
            &es,
            &Folders::Same(PathBuf::from("/x")),
            &HashMap::default(),
        );
        assert_eq!(r, vec![NO_RANK, NO_RANK]);
    }

    #[test]
    fn path_ranks_follow_the_folders_of_the_hits() {
        let es = vec![file("a"), file("b"), file("c")];
        let each = Folders::Each(vec![
            Path::new("/z").into(),
            Path::new("/a").into(),
            Path::new("/z").into(),
        ]);
        assert_eq!(
            make_ranks(ExtraColumn::Path, &es, &each, &HashMap::default()),
            vec![1, 0, 1]
        );
        // a plain listing has one folder: one rank
        assert_eq!(
            make_ranks(
                ExtraColumn::Path,
                &es,
                &Folders::Same(PathBuf::from("/q")),
                &HashMap::default()
            ),
            vec![0, 0, 0]
        );
        // sync needs no table
        assert!(
            make_ranks(
                ExtraColumn::Sync,
                &es,
                &Folders::Same(PathBuf::from("/q")),
                &HashMap::default()
            )
            .is_empty()
        );
    }

    #[test]
    fn a_sort_by_tag_made_from_the_table_puts_the_users_first_tag_first() {
        let t = tag_table(&store());
        let es = vec![
            file("zeta.txt"),
            file("report.txt"),
            file("both.txt"),
            file("alpha.txt"),
        ];
        let ranks = make_ranks(
            ExtraColumn::Tag,
            &es,
            &Folders::Same(PathBuf::from("/docs")),
            &t,
        );
        let mut idx: Vec<u32> = (0..4).collect();
        RankedSpec::new(ExtraColumn::Tag).sort_indices_ranked(&es, &ranks, &mut idx);
        // both (blue), report (red), then the untagged by name
        assert_eq!(idx, vec![2, 1, 3, 0]);
    }

    #[test]
    fn a_folders_rank_list_shorter_than_the_entries_gives_the_rest_no_rank() {
        let es = vec![file("a"), file("b"), file("c")];
        let each = Folders::Each(vec![Arc::from(Path::new("/z")), Arc::from(Path::new("/a"))]);
        let r = make_ranks(ExtraColumn::Path, &es, &each, &HashMap::default());
        assert_eq!(r.len(), 3);
        assert_eq!(r[0], 1);
        assert_eq!(r[1], 0);
        assert_eq!(r[2], NO_RANK);
    }
}
