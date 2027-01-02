//! Persistent folder visit history: the most recently visited folders kept across runs, recent
//! folders for the sidebar (skipping folders that were only on the way to one inside them), an
//! exclusion list applied to a folder and everything below it, forgetting, merging with a file
//! written by another process, and fuzzy ranking for quick folder search.
//!
//! Ported from RustyFiles `rf-app/src/folder_history.rs` (MIT). File I/O, background save worker
//! and the global mutex stay in the app; this module owns the in-memory model and pure rules.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

/// How many folders are kept (the least recently visited go first).
pub const KEEP: usize = 500;
/// A folder left within this time for one inside it was only on the way there: recent lists skip
/// it.
pub const PASSING_MS: i64 = 5000;

/// One remembered folder visit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Visit {
    /// Visited folder path.
    pub path: PathBuf,
    /// When it was last visited (ms since the Unix epoch).
    pub last_ms: i64,
    /// How many times it was visited.
    pub count: u32,
}

/// The same folder whatever its case or a trailing separator (Windows paths).
#[must_use]
pub fn key(p: &Path) -> String {
    p.to_string_lossy()
        .trim_end_matches(['\\', '/'])
        .to_lowercase()
}

fn display_name(p: &Path) -> String {
    let s = p.to_string_lossy();
    s.trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()
        .map_or_else(String::new, str::to_string)
}

fn key_is_under(k: &str, parent: &str) -> bool {
    k.strip_prefix(parent)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(['\\', '/']))
}

/// A quick-search score for `text` matching `q`, any case: contiguous matches score higher than
/// a scattered subsequence, with a small bonus for word starts. `None` when `q` is not a
/// subsequence of `text` at all.
fn fuzzy_score(text: &str, q: &str) -> Option<i32> {
    let text_l = text.to_lowercase();
    let q = q.to_lowercase();
    if q.is_empty() {
        return Some(0);
    }
    if let Some(pos) = text_l.find(&q) {
        return Some(if pos == 0 {
            120
        } else if text_l[..pos]
            .chars()
            .next_back()
            .is_some_and(|c| matches!(c, ' ' | '\\' | '/' | '_' | '-' | '.'))
        {
            100
        } else {
            80
        });
    }
    let mut score = 20;
    let mut last: Option<usize> = None;
    let mut ti = text_l.char_indices().peekable();
    for qc in q.chars() {
        let mut matched = None;
        for (i, tc) in ti.by_ref() {
            if tc == qc {
                matched = Some(i);
                break;
            }
        }
        let i = matched?;
        if last.is_some_and(|p| i == p + 1) {
            score += 8;
        }
        if i == 0
            || text_l[..i]
                .chars()
                .next_back()
                .is_some_and(|c| matches!(c, ' ' | '\\' | '/' | '_' | '-' | '.'))
        {
            score += 10;
        }
        last = Some(i);
    }
    Some(score)
}

fn touch(visits: &mut Vec<Visit>, p: &Path, now: i64) {
    let k = key(p);
    if let Some(i) = visits.iter().position(|v| key(&v.path) == k) {
        let mut v = visits.remove(i);
        // the folder that is already the latest again (a refresh, a reload) is not another visit
        if i != 0 {
            v.count = v.count.saturating_add(1);
        }
        v.last_ms = now;
        v.path = p.to_path_buf();
        visits.insert(0, v);
    } else {
        visits.insert(
            0,
            Visit {
                path: p.to_path_buf(),
                last_ms: now,
                count: 1,
            },
        );
        visits.truncate(KEEP);
    }
}

/// Puts `dir` on the list of folders left out, once.
pub fn leave_out(list: &mut Vec<String>, dir: &Path) {
    let d = dir.to_string_lossy().trim_end_matches('\\').to_string();
    if !d.is_empty() && !list.iter().any(|e| e.eq_ignore_ascii_case(&d)) {
        list.push(d);
    }
}

/// Both lists in one: a folder in both keeps its latest visit and its larger count; most recent
/// first, at most [`KEEP`].
#[must_use]
pub fn merge(a: Vec<Visit>, b: Vec<Visit>) -> Vec<Visit> {
    let mut out: Vec<Visit> = Vec::with_capacity(a.len().max(b.len()));
    for v in a.into_iter().chain(b) {
        let k = key(&v.path);
        match out.iter_mut().find(|o| key(&o.path) == k) {
            Some(o) => {
                if v.last_ms > o.last_ms {
                    o.last_ms = v.last_ms;
                    o.path = v.path;
                }
                o.count = o.count.max(v.count);
            }
            None => out.push(v),
        }
    }
    out.sort_by_key(|v| std::cmp::Reverse(v.last_ms));
    out.truncate(KEEP);
    out
}

/// The `n` folders visited last: no drive, none of `pins`, and none that was only on the way to
/// one inside it.
#[must_use]
pub fn latest(visits: &[Visit], n: usize, pins: &[PathBuf]) -> Vec<PathBuf> {
    let pins: Vec<String> = pins.iter().map(|p| key(p)).collect();
    let mut after: Option<(String, i64)> = None;
    visits
        .iter()
        .filter(|v| {
            let k = key(&v.path);
            let passed = after.as_ref().is_some_and(|(next, ms)| {
                ms - v.last_ms < PASSING_MS && *next != k && key_is_under(next, &k)
            });
            let keep = !passed && !k.is_empty() && !k.ends_with(':') && !pins.contains(&k);
            after = Some((k, v.last_ms));
            keep
        })
        .take(n)
        .map(|v| v.path.clone())
        .collect()
}

/// `latest` as the sidebar shows it: a folder that is listed already keeps its row, so that rows
/// do not move under the pointer. One visited since goes first; an older one that gets the place
/// of a removed one goes last.
#[must_use]
pub fn in_place(shown: &[PathBuf], mut latest: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut rank: crate::fast::Map<&Path, usize> =
        crate::fast::Map::with_capacity_and_hasher(shown.len(), Default::default());
    for (ix, path) in shown.iter().enumerate() {
        rank.entry(path.as_path()).or_insert(ix);
    }
    let split = latest
        .iter()
        .position(|p| rank.contains_key(p.as_path()))
        .unwrap_or(latest.len());
    let mut rest = latest.split_off(split);
    rest.sort_by_key(|p| rank.get(p.as_path()).copied().unwrap_or(usize::MAX));
    latest.append(&mut rest);
    latest
}

/// The folders matching `q` (any case; empty: all of them), best first, each with how well its
/// name or path matches. Among equal matches the more recent and the more visited come first.
#[must_use]
pub fn rank<'a>(visits: &'a [Visit], q: &str) -> Vec<(i32, &'a Visit)> {
    let q = q.trim().to_lowercase();
    let mut v: Vec<(i32, i32, usize)> = visits
        .iter()
        .enumerate()
        .filter_map(|(i, v)| {
            let matched = if q.is_empty() {
                0
            } else {
                let name = display_name(&v.path);
                // the folder's own name counts more than a match somewhere in its parents
                let by_name = fuzzy_score(&name, &q).map(|s| s + 20);
                let by_path = fuzzy_score(&v.path.to_string_lossy(), &q);
                by_name.max(by_path)?
            };
            let recent = 10 - i32::try_from(i.min(10)).unwrap_or(10);
            let often = v.count.clamp(1, 32).ilog2().cast_signed();
            Some((matched, matched + recent + often, i))
        })
        .collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.2.cmp(&b.2)));
    v.into_iter().map(|(m, _, i)| (m, &visits[i])).collect()
}

/// In-memory folder history with exclusion and forget tracking. The app loads/saves the visit
/// list around this model.
#[derive(Debug, Default)]
pub struct FolderHistory {
    /// Most recently visited first.
    visits: Vec<Visit>,
    /// The sidebar's recent folders, as listed last.
    listed: Vec<PathBuf>,
    /// What [`Self::forget`] took out in this run: a [`key`] ("" for every folder) and when.
    forgotten: Vec<(String, i64)>,
    /// `history_excluded`: folders that, with all below them, are never kept.
    excluded: Vec<String>,
}

impl FolderHistory {
    /// An empty history.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The remembered folders, most recently visited first.
    #[must_use]
    pub fn visits(&self) -> &[Visit] {
        &self.visits
    }

    /// The sidebar's recent folders last produced by [`Self::listed`].
    #[must_use]
    pub fn listed_paths(&self) -> &[PathBuf] {
        &self.listed
    }

    /// Whether `p` is currently one of the listed recent folders.
    #[must_use]
    pub fn is_listed(&self, p: &Path) -> bool {
        self.listed.iter().any(|l| l == p)
    }

    /// Current exclusion list.
    #[must_use]
    pub fn excluded(&self) -> &[String] {
        &self.excluded
    }

    /// Whether `p` is one of the excluded folders or lies below one.
    #[must_use]
    pub fn is_excluded(&self, p: &Path) -> bool {
        is_excluded(p, &self.excluded)
    }

    /// Notes a visit to `p` at `now_ms`. Returns false and records nothing when excluded.
    pub fn record(&mut self, p: &Path, now_ms: i64) -> bool {
        if self.is_excluded(p) {
            return false;
        }
        if p.to_string_lossy().is_empty() {
            return false;
        }
        touch(&mut self.visits, p, now_ms);
        true
    }

    /// The file's list into memory, without what was taken out or excluded since.
    pub fn take_in(&mut self, on_disk: Vec<Visit>) {
        self.visits = merge(std::mem::take(&mut self.visits), on_disk);
        let (visits, forgotten, excluded) = (&mut self.visits, &self.forgotten, &self.excluded);
        visits.retain(|v| !is_excluded(&v.path, excluded));
        visits.retain(|v| {
            !forgotten
                .iter()
                .any(|(k, at)| v.last_ms <= *at && (k.is_empty() || *k == key(&v.path)))
        });
    }

    /// Takes the new list of left-out folders and drops what it covers; true when the list
    /// changed.
    pub fn set_excluded(&mut self, excluded: &[String]) -> bool {
        if self.excluded == excluded {
            return false;
        }
        self.excluded = excluded.to_vec();
        self.visits.retain(|v| !is_excluded(&v.path, excluded));
        true
    }

    /// Takes a folder out of the history, or all of them when `folder` is `None`.
    pub fn forget(&mut self, folder: Option<&Path>, now_ms: i64) {
        let k = folder.map_or_else(String::new, key);
        self.visits.retain(|v| !k.is_empty() && key(&v.path) != k);
        self.forgotten.push((k, now_ms));
    }

    /// The sidebar's recent folders: the `n` visited last that are not in `pins`, keeping rows
    /// of folders already listed in place.
    pub fn listed(&mut self, n: usize, pins: &[PathBuf]) -> Vec<PathBuf> {
        self.listed = in_place(&self.listed, latest(&self.visits, n, pins));
        self.listed.clone()
    }
}

/// Whether `p` is one of the `excluded` folders or lies below one.
fn is_excluded(p: &Path, excluded: &[String]) -> bool {
    let k = key(p);
    excluded.iter().filter(|e| !e.is_empty()).any(|e| {
        // whole names only: C:\Foo is not C:\Foobar
        k.strip_prefix(&key(Path::new(e)))
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(['\\', '/']))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn visit(p: &str, last_ms: i64, count: u32) -> Visit {
        Visit {
            path: PathBuf::from(p),
            last_ms,
            count,
        }
    }

    #[test]
    fn a_visit_goes_to_the_front_once_and_a_reload_is_not_counted() {
        let mut v = Vec::new();
        touch(&mut v, Path::new(r"C:\a"), 1);
        touch(&mut v, Path::new(r"C:\b"), 2);
        touch(&mut v, Path::new(r"c:\A\"), 3);
        assert_eq!(v.len(), 2);
        assert_eq!((v[0].path.as_path(), v[0].count), (Path::new(r"c:\A\"), 2));
        touch(&mut v, Path::new(r"C:\a"), 4);
        assert_eq!(v[0].count, 2, "the latest folder again is a reload");
        assert_eq!(v[0].last_ms, 4);
    }

    #[test]
    fn merging_keeps_the_latest_visit_and_the_larger_count() {
        let m = merge(
            vec![visit(r"C:\a", 5, 1), visit(r"C:\b", 1, 9)],
            vec![visit(r"c:\B", 7, 2), visit(r"C:\c", 3, 1)],
        );
        let got: Vec<_> = m
            .iter()
            .map(|v| (v.path.to_string_lossy().into_owned(), v.last_ms, v.count))
            .collect();
        assert_eq!(
            got,
            [
                (r"c:\B".into(), 7, 9),
                (r"C:\a".into(), 5, 1),
                (r"C:\c".into(), 3, 1)
            ]
        );
    }

    #[test]
    fn the_sidebar_lists_the_last_folders_without_those_on_the_way() {
        let v = [
            visit(r"C:\Work\App\src", 60_000, 1),
            visit(r"C:\Work\App", 59_000, 1),
            visit(r"C:\Work", 58_000, 3),
            visit(r"C:\", 57_000, 9),
            visit(r"D:\Music", 50_000, 1),
            visit(r"C:\Work\Notes", 40_000, 1),
            visit(r"C:\Work\Plans", 30_000, 1),
            visit(r"D:\Old", 1, 1),
        ];
        let of = |n, pins: &[PathBuf]| {
            latest(&v, n, pins)
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            of(3, &[]),
            [r"C:\Work\App\src", r"D:\Music", r"C:\Work\Notes"]
        );
        assert_eq!(
            of(9, &[PathBuf::from(r"d:\music\")]),
            [
                r"C:\Work\App\src",
                r"C:\Work\Notes",
                r"C:\Work\Plans",
                r"D:\Old"
            ]
        );
        // stayed in before going on to the one inside
        let v = [
            visit(r"C:\Work\App", 60_000, 1),
            visit(r"C:\Work", 50_000, 1),
        ];
        assert_eq!(latest(&v, 5, &[]).len(), 2);
    }

    #[test]
    fn a_listed_folder_keeps_its_row() {
        let p = |names: &[&str]| names.iter().map(PathBuf::from).collect::<Vec<_>>();
        assert_eq!(in_place(&[], p(&["a", "b"])), p(&["a", "b"]));
        assert_eq!(
            in_place(&p(&["a", "b", "c"]), p(&["c", "a", "b"])),
            p(&["a", "b", "c"]),
            "opened from the list"
        );
        assert_eq!(
            in_place(&p(&["a", "b", "c"]), p(&["new", "c", "a"])),
            p(&["new", "a", "c"])
        );
        assert_eq!(
            in_place(&p(&["a", "b", "c"]), p(&["c", "a", "older"])),
            p(&["a", "c", "older"]),
            "b was removed"
        );
    }

    #[test]
    fn a_forgotten_folder_does_not_come_back_from_the_file() {
        let disk = || vec![visit(r"C:\a", 5, 1), visit(r"C:\b", 4, 1)];
        let mut h = FolderHistory::default();
        h.forgotten.push((key(Path::new(r"C:\A")), 10));
        h.take_in(disk());
        assert_eq!(h.visits, [visit(r"C:\b", 4, 1)]);
        // visited again since: it is back
        h.visits.insert(0, visit(r"C:\a", 11, 1));
        h.take_in(disk());
        assert_eq!(h.visits.len(), 2);
        let mut h = FolderHistory::default();
        h.forgotten.push((String::new(), 10));
        h.take_in(disk());
        assert!(h.visits.is_empty(), "all of them");
    }

    #[test]
    fn the_name_beats_the_parents_and_recency_breaks_ties() {
        let v = [
            visit(r"C:\Users\me\Downloads\old", 3, 1),
            visit(r"D:\Downloads", 2, 1),
            visit(r"E:\x", 1, 1),
        ];
        let r: Vec<_> = rank(&v, "down")
            .into_iter()
            .map(|(_, v)| v.path.to_string_lossy().into_owned())
            .collect();
        assert_eq!(r, [r"D:\Downloads", r"C:\Users\me\Downloads\old"]);
        let all: Vec<_> = rank(&v, "").into_iter().map(|(_, v)| v.last_ms).collect();
        assert_eq!(all, [3, 2, 1]);
        assert!(rank(&v, "zzz").is_empty());
        // scattered subsequence still matches, just below a contiguous one
        let v = [visit(r"C:\Wrk\App", 2, 1), visit(r"C:\Work", 1, 1)];
        let r: Vec<_> = rank(&v, "wk")
            .into_iter()
            .map(|(_, v)| v.path.to_string_lossy().into_owned())
            .collect();
        assert_eq!(r, [r"C:\Work", r"C:\Wrk\App"]);
    }

    fn left_out(list: &[&str]) -> Vec<String> {
        list.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn a_left_out_folder_covers_itself_and_what_is_below_it() {
        let of = |p: &str, e: &str| is_excluded(Path::new(p), &left_out(&[e]));
        assert!(of(r"C:\Foo", r"c:\foo"));
        assert!(of(r"c:\FOO\bar\baz", r"C:\Foo"));
        assert!(
            of(r"C:\Foo\", r"C:\Foo"),
            "a trailing separator on the folder"
        );
        assert!(of(r"C:\Foo\bar", r"C:\Foo\"), "and on the entry");
        assert!(!of(r"C:\Foobar", r"C:\Foo"), "whole names only");
        assert!(!of(r"C:\", r"C:\Foo"));
        assert!(of(r"D:\", r"D:\"), "a drive");
        assert!(of(r"D:\a\b", r"D:\"));
        assert!(!of(r"C:\a", r"D:\"));
        assert!(of(r"\\Server\Share\x", r"\\server\share"));
        assert!(of(r"\\server\share", r"\\server\share\"));
        assert!(!of(r"\\server\share2", r"\\server\share"));
        assert!(!of(r"C:\a", ""), "an empty entry leaves nothing out");
        assert!(!is_excluded(Path::new(r"C:\a"), &[]));
    }

    #[test]
    fn a_visit_to_a_left_out_folder_is_not_recorded() {
        let mut h = FolderHistory::default();
        assert!(h.set_excluded(&left_out(&[r"C:\Secret"])));
        assert!(!h.record(Path::new(r"c:\secret\inside"), 1));
        assert!(!h.record(Path::new(r"C:\Secret"), 2));
        assert!(h.record(Path::new(r"C:\Secrets"), 3));
        assert_eq!(h.visits(), [visit(r"C:\Secrets", 3, 1)]);
    }

    #[test]
    fn leaving_a_folder_out_drops_it_from_the_list_and_from_the_file() {
        let disk = || {
            vec![
                visit(r"C:\a\b", 5, 1),
                visit(r"C:\a", 4, 1),
                visit(r"C:\ab", 3, 1),
            ]
        };
        let mut h = FolderHistory::default();
        h.take_in(disk());
        assert!(h.set_excluded(&left_out(&[r"C:\A"])));
        assert_eq!(h.visits(), [visit(r"C:\ab", 3, 1)]);
        h.take_in(disk());
        assert_eq!(h.visits(), [visit(r"C:\ab", 3, 1)]);
        assert!(
            !h.set_excluded(&left_out(&[r"C:\A"])),
            "the same list again"
        );
        assert!(h.set_excluded(&[]));
        assert!(h.record(Path::new(r"C:\a"), 9));
        assert_eq!(h.visits()[0], visit(r"C:\a", 9, 1));
    }

    #[test]
    fn leaving_out_and_forgetting_are_case_insensitive_and_deduplicated() {
        let mut list = Vec::new();
        leave_out(&mut list, Path::new(r"C:\Secret\"));
        leave_out(&mut list, Path::new(r"c:\secret"));
        assert_eq!(list, [r"C:\Secret"]);
        let mut h = FolderHistory::default();
        h.record(Path::new(r"C:\a"), 1);
        h.record(Path::new(r"C:\b"), 2);
        h.forget(Some(Path::new(r"c:\A\")), 3);
        assert_eq!(h.visits(), [visit(r"C:\b", 2, 1)]);
        h.record(Path::new(r"C:\a"), 4);
        h.take_in(vec![visit(r"C:\a", 1, 1)]);
        assert_eq!(
            h.visits()[0],
            visit(r"C:\a", 4, 1),
            "visited after forgetting stays"
        );
        h.forget(None, 5);
        assert!(h.visits().is_empty());
        // listing keeps the existing rows in place
        let mut h = FolderHistory::default();
        h.record(Path::new(r"C:\a"), 1);
        h.record(Path::new(r"C:\b"), 2);
        assert_eq!(
            h.listed(5, &[]),
            [PathBuf::from(r"C:\b"), PathBuf::from(r"C:\a")]
        );
        assert!(h.is_listed(Path::new(r"C:\a")));
        h.record(Path::new(r"C:\c"), 3);
        assert_eq!(
            h.listed(2, &[]),
            [PathBuf::from(r"C:\c"), PathBuf::from(r"C:\b")]
        );
    }
}
