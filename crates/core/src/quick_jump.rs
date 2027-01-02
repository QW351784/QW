//! Quick jump overlay (Ctrl+G): switch directly to open QW / File Explorer folders, bookmarks,
//! recent folders, or fuzzy-search folders and files across every indexed drive.
//!
//! Ported from RustyFiles `rf-app/src/quick_jump.rs` (MIT). The GPUI overlay, index queries,
//! Explorer COM reads and Everything fallback stay in the app; this module owns the pure entry
//! model, path keys, bookmark flattening, multi-word scoring and row merging.

#![forbid(unsafe_code)]

use crate::fast::Set as HashSet;
use std::path::{Path, PathBuf};

use crate::bookmarks::Bookmark;

/// Context in which Quick Jump was opened (decides ranking priority).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JumpMode {
    /// The main window.
    Workspace,
    /// An Open dialog.
    PickerOpen,
    /// A Save dialog.
    PickerSave,
    /// A folder picker dialog.
    PickerFolder,
}

impl JumpMode {
    /// Whether only folders may be offered.
    pub fn folders_only(self) -> bool {
        self == Self::PickerFolder
    }
}

/// Where a candidate came from (higher origins take precedence on duplicates).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Origin {
    /// An open QW window folder.
    OpenRustyFiles = 0,
    /// An open File Explorer folder.
    OpenExplorer = 1,
    /// A local bookmark.
    Bookmark = 2,
    /// A recent folder.
    Recent = 3,
    /// A whole-disk index or Everything hit.
    Indexed = 4,
}

impl Origin {
    /// Short tag shown beside the row; `None` for ordinary disk hits.
    pub fn tag(self) -> Option<&'static str> {
        match self {
            Self::OpenRustyFiles => Some("Open"),
            Self::OpenExplorer => Some("Explorer"),
            Self::Bookmark => Some("Bookmark"),
            Self::Recent => Some("Recent"),
            Self::Indexed => None,
        }
    }
}

/// One candidate row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Full path.
    pub path: PathBuf,
    /// Display name (leaf, even for Windows paths on another host).
    pub name: String,
    /// Whether the entry is a folder.
    pub is_dir: bool,
    /// Where the entry came from.
    pub origin: Origin,
}

/// Leaf name that understands both `/` and `\` separators on every host.
fn display_name(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let trimmed = raw.trim_end_matches(['/', '\\']);
    let leaf = trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(trimmed);
    if leaf.is_empty() {
        raw.into_owned()
    } else {
        leaf.to_string()
    }
}

impl Entry {
    /// A folder candidate from a local path.
    pub fn folder(path: PathBuf, origin: Origin) -> Self {
        let name = display_name(&path);
        Self {
            path,
            name,
            is_dir: true,
            origin,
        }
    }

    /// A candidate from the disk index.
    pub fn from_disk(path: PathBuf, is_dir: bool) -> Self {
        let name = display_name(&path);
        Self {
            path,
            name,
            is_dir,
            origin: Origin::Indexed,
        }
    }
}

/// Rows visible without scrolling in the overlay.
pub const VISIBLE: usize = 11;
/// Maximum number of rows returned for a query.
pub const MAX_ROWS: usize = 40;
/// Row height in px.
pub const ROW_H: f32 = 38.0;
/// Vertical gap between rows in px.
pub const ROW_GAP: f32 = 2.0;

/// Case-folded key for deduplicating paths regardless of trailing separators. On Linux case and
/// trailing backslashes distinguish files; elsewhere paths fold case and use `\`.
pub fn path_key(path: &Path) -> String {
    let raw = path.to_string_lossy();
    #[cfg(target_os = "linux")]
    if path.is_absolute() {
        let trimmed = raw.trim_end_matches('/');
        return if trimmed.is_empty() {
            "/".into()
        } else {
            trimmed.to_owned()
        };
    }
    let trimmed = raw.trim_end_matches(['\\', '/']);
    if trimmed.len() == 2 && trimmed.as_bytes().get(1) == Some(&b':') {
        format!("{}\\", trimmed.to_lowercase())
    } else {
        trimmed.to_lowercase()
    }
}

/// Whether `q` looks like a direct path (`C:\...`, `\\server\share`, `%USERPROFILE%\...`).
pub fn as_typed_path(q: &str) -> Option<String> {
    let t = q.trim().trim_matches('"');
    let b = t.as_bytes();
    let looks = (b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic())
        || t.starts_with("\\\\")
        || t.starts_with('%');
    looks.then(|| t.to_string())
}

/// Flattens local folder/file bookmarks (skipping web URLs) in display order.
pub fn local_bookmarks(items: &[Bookmark]) -> Vec<Entry> {
    fn walk(items: &[Bookmark], out: &mut Vec<Entry>) {
        for item in items {
            match item {
                Bookmark::Link { name, target } => {
                    if let Some(path) = crate::bookmarks::local_path(target) {
                        let label = if name.trim().is_empty() {
                            display_name(&path)
                        } else {
                            name.clone()
                        };
                        out.push(Entry {
                            path,
                            name: label,
                            is_dir: true,
                            origin: Origin::Bookmark,
                        });
                    }
                }
                Bookmark::Folder { children, .. } => walk(children, out),
            }
        }
    }
    let mut out = Vec::new();
    walk(items, &mut out);
    out
}

/// Picks the best single token from a possibly multi-word query to pass into the disk index.
/// Uses the longest word, breaking ties toward the last word (usually the leaf name).
pub fn index_search_token(query: &str) -> Option<String> {
    let mut best: Option<&str> = None;
    for w in query.split_whitespace() {
        let trimmed = w.trim_matches(['\\', '/']);
        if trimmed.is_empty() {
            continue;
        }
        let better = match best {
            None => true,
            Some(prev) => trimmed.chars().count() >= prev.chars().count(),
        };
        if better {
            best = Some(trimmed);
        }
    }
    best.map(str::to_string)
}

/// How well an already-folded name `n` matches the folded query `q` (`initials` also allows
/// word initials). `None`: no match. Ported from the reference quick-search scorer.
fn score_folded(n: &str, q: &str, initials: bool) -> Option<i32> {
    if q.is_empty() {
        return Some(0);
    }
    let len = i32::try_from(n.chars().count()).unwrap_or(i32::MAX);
    let short = 40i32.saturating_sub(len).max(0);
    if n == q {
        return Some(1000);
    }
    if n.starts_with(q) {
        return Some(800 + short);
    }
    let is_start = |i: usize| i == 0 || !n[..i].chars().last().is_some_and(char::is_alphanumeric);
    if n.match_indices(q).map(|(i, _)| i).any(is_start) {
        return Some(600 + short);
    }
    if let Some(i) = n.find(q) {
        return Some(400 - i32::try_from(i).unwrap_or(i32::MAX).min(100) + short / 2);
    }
    if initials {
        let starts: Vec<char> = n
            .char_indices()
            .filter(|(i, _)| is_start(*i))
            .map(|(_, c)| c)
            .collect();
        let mut it = starts.iter();
        if q.chars().all(|qc| it.any(|&c| c == qc)) && q.chars().count() >= 2 {
            return Some(300 + short / 2);
        }
    }
    // A query typed with spaces still finds a name written as one word (issue 2395).
    // The spaces go out of the query and the name loses its separators. The match must start
    // where a word of the name starts so it stays below every older match.
    if q.chars().any(char::is_whitespace) {
        let want: Vec<char> = q.chars().filter(|c| !c.is_whitespace()).collect();
        if want.len() >= 2 {
            let mut flat: Vec<char> = Vec::new();
            let mut word_start: Vec<bool> = Vec::new();
            let mut after_separator = true;
            for c in n.chars() {
                if c.is_alphanumeric() {
                    flat.push(c);
                    word_start.push(after_separator);
                    after_separator = false;
                } else {
                    after_separator = true;
                }
            }
            if flat
                .windows(want.len())
                .enumerate()
                .any(|(i, w)| word_start[i] && w == want.as_slice())
            {
                return Some(200 + short / 2);
            }
        }
    }
    None
}

/// Multi-word fuzzy match score against an entry's name and full path. Every whitespace-separated
/// folded word must match either the name (weighted higher) or the path.
pub fn match_entry(name: &str, path_str: &str, words: &[String]) -> Option<i32> {
    if words.is_empty() {
        return Some(0);
    }
    let folded_name = crate::emoji::fold(name);
    let folded_path = crate::emoji::fold(path_str);
    let mut total = 0i32;
    for w in words {
        let exact = if folded_name == *w {
            120
        } else if folded_name.starts_with(w.as_str()) {
            40
        } else {
            0
        };
        let name_len = i32::try_from(folded_name.chars().count()).unwrap_or(i32::MAX);
        let short = 32i32.saturating_sub(name_len).max(0);
        let by_name = score_folded(&folded_name, w, false).map(|s| s + 40 + exact + short);
        let by_path = score_folded(&folded_path, w, false);
        total += by_name.max(by_path)?;
    }
    Some(total)
}

fn origin_bonus(origin: Origin, is_dir: bool, mode: JumpMode) -> i32 {
    let base = match origin {
        Origin::OpenRustyFiles => 160,
        Origin::OpenExplorer => 130,
        Origin::Bookmark => 95,
        Origin::Recent => 50,
        Origin::Indexed => 0,
    };
    let dir_bonus = if is_dir {
        match mode {
            JumpMode::PickerSave => 120,
            JumpMode::PickerOpen | JumpMode::Workspace => 25,
            JumpMode::PickerFolder => 0,
        }
    } else {
        0
    };
    base + dir_bonus
}

/// Merges local candidates (open windows, bookmarks, recent folders) with indexed disk hits for
/// `raw_query`. Pure. Returns the typed-path candidate (`None` if not a path) and at most
/// [`MAX_ROWS`] rows.
pub fn merge_rows(
    mode: JumpMode,
    current_dir: Option<&Path>,
    raw_query: &str,
    locals: &[Entry],
    indexed: &[Entry],
) -> (Option<String>, Vec<Entry>) {
    let typed = as_typed_path(raw_query);
    let folded = crate::emoji::fold(raw_query.trim());
    let words: Vec<String> = folded.split_whitespace().map(str::to_string).collect();
    let current_key = current_dir.map(path_key);

    if words.is_empty() {
        let mut seen = HashSet::default();
        let mut out = Vec::new();
        for e in locals {
            if mode.folders_only() && !e.is_dir {
                continue;
            }
            let k = path_key(&e.path);
            if current_key.as_deref() == Some(k.as_str()) {
                continue;
            }
            if seen.insert(k) {
                out.push(e.clone());
                if out.len() >= MAX_ROWS {
                    break;
                }
            }
        }
        return (typed, out);
    }

    let mut seen = HashSet::default();
    let mut scored: Vec<(i32, Origin, usize, Entry)> = Vec::new();
    for (idx, e) in locals.iter().chain(indexed.iter()).enumerate() {
        if mode.folders_only() && !e.is_dir {
            continue;
        }
        let k = path_key(&e.path);
        if !seen.insert(k) {
            continue;
        }
        let path_str = e.path.to_string_lossy();
        let Some(m) = match_entry(&e.name, &path_str, &words) else {
            continue;
        };
        let depth = i32::try_from(e.path.components().count()).unwrap_or(i32::MAX);
        let total = m + origin_bonus(e.origin, e.is_dir, mode) - depth * 3;
        scored.push((total, e.origin, idx, e.clone()));
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    scored.truncate(MAX_ROWS);
    (typed, scored.into_iter().map(|(_, _, _, e)| e).collect())
}

#[cfg(test)]
mod tests {
    use super::{
        Entry, JumpMode, Origin, index_search_token, local_bookmarks, merge_rows, path_key,
    };
    use crate::bookmarks::Bookmark;
    use std::path::{Path, PathBuf};

    fn dir(p: &str, origin: Origin) -> Entry {
        Entry::folder(PathBuf::from(p), origin)
    }

    fn file(p: &str) -> Entry {
        Entry::from_disk(PathBuf::from(p), false)
    }

    #[test]
    fn empty_query_prioritizes_open_folders_skips_current_and_deduplicates() {
        let locals = vec![
            dir(r"C:\Work\Current", Origin::OpenRustyFiles),
            dir(r"D:\Projects\App", Origin::OpenRustyFiles),
            dir(r"d:\projects\app\", Origin::OpenExplorer),
            dir(r"E:\Docs", Origin::OpenExplorer),
            dir(r"C:\Work\Current\", Origin::Recent),
            dir(r"C:\Users\me\Downloads", Origin::Recent),
        ];
        let (typed, rows) = merge_rows(
            JumpMode::PickerSave,
            Some(Path::new(r"C:\Work\Current")),
            "",
            &locals,
            &[],
        );
        assert!(typed.is_none());
        let paths: Vec<_> = rows
            .iter()
            .map(|r| (r.path.to_string_lossy().into_owned(), r.origin))
            .collect();
        assert_eq!(
            paths,
            vec![
                (r"D:\Projects\App".to_string(), Origin::OpenRustyFiles),
                (r"E:\Docs".to_string(), Origin::OpenExplorer),
                (r"C:\Users\me\Downloads".to_string(), Origin::Recent),
            ]
        );
    }

    #[test]
    fn multi_word_query_matches_across_parent_path_and_name() {
        let indexed = vec![
            file(r"C:\AI\rustyfiles\crates\rf-app\src\picker.rs"),
            file(r"C:\Other\picker.rs"),
            dir(r"C:\AI\rustyfiles\outputs", Origin::Indexed),
        ];
        let (_, rows) = merge_rows(JumpMode::PickerOpen, None, "rusty picker", &[], &indexed);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].path,
            PathBuf::from(r"C:\AI\rustyfiles\crates\rf-app\src\picker.rs")
        );
    }

    #[test]
    fn save_mode_prefers_folders_and_folder_mode_drops_files() {
        let indexed = vec![
            file(r"C:\Work\report.pdf"),
            dir(r"C:\Work\reports", Origin::Indexed),
        ];
        let (_, save_rows) = merge_rows(JumpMode::PickerSave, None, "report", &[], &indexed);
        assert_eq!(save_rows.len(), 2);
        assert!(
            save_rows[0].is_dir,
            "Save mode ranks destination folders above files"
        );

        let (_, folder_rows) = merge_rows(JumpMode::PickerFolder, None, "report", &[], &indexed);
        assert_eq!(folder_rows.len(), 1);
        assert!(folder_rows[0].is_dir);
    }

    #[test]
    fn index_token_picks_longest_word_and_prefers_leaf_on_tie() {
        assert_eq!(index_search_token("ai picker").as_deref(), Some("picker"));
        assert_eq!(index_search_token("work docs").as_deref(), Some("docs"));
        assert_eq!(
            index_search_token("  rustyfiles  ").as_deref(),
            Some("rustyfiles")
        );
        assert_eq!(index_search_token("   "), None);
    }

    #[test]
    fn local_bookmarks_flattens_nested_and_skips_urls() {
        let bms = vec![
            Bookmark::Link {
                name: "Web".into(),
                target: "https://example.com".into(),
            },
            Bookmark::Link {
                name: "Work".into(),
                target: r"D:\Work".into(),
            },
            Bookmark::Folder {
                name: "Group".into(),
                children: vec![Bookmark::Link {
                    name: String::new(),
                    target: r"\\nas\share".into(),
                }],
            },
        ];
        let got = local_bookmarks(&bms);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].path, PathBuf::from(r"D:\Work"));
        assert_eq!(got[0].name, "Work");
        assert_eq!(got[1].path, PathBuf::from(r"\\nas\share"));
        assert_eq!(got[1].name, "share");
    }

    #[test]
    fn exact_name_and_shallower_path_rank_first() {
        let indexed = vec![
            file(r"C:\AI\rustyfiles\target\debug\rustyfiles_dialog.dll"),
            dir(r"C:\AI\rustyfiles", Origin::Indexed),
        ];
        let (_, rows) = merge_rows(JumpMode::PickerOpen, None, "rustyfiles", &[], &indexed);
        assert_eq!(rows[0].path, PathBuf::from(r"C:\AI\rustyfiles"));
    }

    #[test]
    fn typed_paths_are_recognized_without_stealing_plain_words() {
        assert_eq!(
            super::as_typed_path(r#""C:\Temp""#).as_deref(),
            Some(r"C:\Temp")
        );
        assert_eq!(
            super::as_typed_path(r"\\nas\share").as_deref(),
            Some(r"\\nas\share")
        );
        assert_eq!(
            super::as_typed_path("%USERPROFILE%\\Docs").as_deref(),
            Some("%USERPROFILE%\\Docs")
        );
        assert_eq!(super::as_typed_path("rusty picker"), None);
        let (typed, rows) = merge_rows(JumpMode::PickerOpen, None, "C:\\Work", &[], &[]);
        assert_eq!(typed.as_deref(), Some("C:\\Work"));
        assert!(rows.is_empty());
    }

    #[test]
    fn row_limit_and_folders_only_empty_query_are_respected() {
        let locals: Vec<_> = (0..60)
            .map(|i| dir(&format!("/tmp/folder-{i}"), Origin::Recent))
            .collect();
        let (_, rows) = merge_rows(JumpMode::PickerOpen, None, "", &locals, &[]);
        assert_eq!(rows.len(), super::MAX_ROWS);
        let (_, empty_rows) = merge_rows(JumpMode::PickerFolder, None, "", &[], &[]);
        assert!(empty_rows.is_empty());
    }

    #[test]
    fn path_key_keeps_distinct_linux_names() {
        assert_ne!(path_key(Path::new("/tmp/A")), path_key(Path::new("/tmp/a")));
        assert_ne!(
            path_key(Path::new(r"/tmp/a\")),
            path_key(Path::new("/tmp/a"))
        );
        assert_eq!(path_key(Path::new("/tmp/a/")), "/tmp/a");
        assert_eq!(path_key(Path::new("/")), "/");
    }

    #[test]
    fn path_key_preserves_drive_root_and_strips_other_trailing_separators() {
        assert_eq!(path_key(Path::new(r"C:\")), r"c:\");
        assert_eq!(path_key(Path::new(r"C:\Foo\")), r"c:\foo");
        assert_eq!(path_key(Path::new(r"c:\foo")), r"c:\foo");
    }
}
