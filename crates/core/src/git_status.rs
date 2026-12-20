//! Read-only Git status for the details side panel, written in plain Rust with no Git library:
//! finds the repository around a folder, reads the checked-out branch (or detached commit) from
//! `HEAD` (loose refs and `packed-refs`), parses `.git/index` (versions 2 and 3) and compares
//! each tracked file's recorded size and modification time with the file on disk. Files in the
//! work tree that aren't in the index are reported as untracked.
//!
//! It does not compare the index with `HEAD` (staged changes would need reading Git objects) and
//! does not read merge/rebase state; index version 4 (path compression) is not parsed and leaves
//! the tracked list empty.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
#[cfg(not(unix))]
use std::time::UNIX_EPOCH;

/// What `HEAD` points at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Head {
    /// A branch, e.g. `main` (the short name under `refs/heads/`).
    Branch(String),
    /// A commit checked out directly (40 hex characters).
    Detached(String),
    /// `HEAD` was missing or not understood.
    Unknown,
}

impl Head {
    /// Text for the panel: the branch name or the short commit id.
    pub fn label(&self) -> String {
        match self {
            Self::Branch(name) => name.clone(),
            Self::Detached(sha) => sha.chars().take(8).collect(),
            Self::Unknown => String::new(),
        }
    }
}

/// How a file differs from what Git recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileChange {
    /// Tracked, but its size or modification time no longer matches the index.
    Modified,
    /// Tracked, but not on disk any more.
    Missing,
    /// On disk, but not tracked.
    Untracked,
}

impl FileChange {
    /// Short badge letter (`M`, `D`, `?`).
    pub fn badge(self) -> &'static str {
        match self {
            Self::Modified => "M",
            Self::Missing => "D",
            Self::Untracked => "?",
        }
    }
}

/// One entry of `.git/index` as far as status needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct IndexEntry {
    path: String,
    size: u32,
    mtime_sec: u32,
    mtime_nsec: u32,
}

/// The repository around a folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repo {
    root: PathBuf,
    git_dir: PathBuf,
    head: Head,
    head_sha: Option<String>,
}

fn be32(bytes: &[u8]) -> Option<u32> {
    let arr: [u8; 4] = bytes.get(..4)?.try_into().ok()?;
    Some(u32::from_be_bytes(arr))
}

/// Looks for the work tree holding `start` (or `start` itself): a folder with `.git` inside, or
/// a `.git` file pointing at a git directory (worktrees and submodules).
impl Repo {
    /// Finds the repository `start` is in; `None` when no `.git` is above it.
    pub fn discover(start: &Path) -> Option<Self> {
        let mut dir = if start.is_file() {
            start.parent()?.to_path_buf()
        } else {
            start.to_path_buf()
        };
        loop {
            let dot_git = dir.join(".git");
            if dot_git.is_dir() {
                return Some(Self::open(dir, dot_git));
            }
            if dot_git.is_file() {
                let text = fs::read_to_string(&dot_git).ok()?;
                let line = text.lines().next()?.strip_prefix("gitdir:")?.trim();
                let raw = Path::new(line);
                let git_dir = if raw.is_absolute() {
                    raw.to_path_buf()
                } else {
                    dir.join(raw)
                };
                return Some(Self::open(dir, git_dir.canonicalize().ok()?));
            }
            if !dir.pop() {
                return None;
            }
        }
    }

    fn open(root: PathBuf, git_dir: PathBuf) -> Self {
        let (head, head_sha) = read_head(&git_dir);
        Self {
            root,
            git_dir,
            head,
            head_sha,
        }
    }

    /// The work tree the repository was found from.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The `.git` directory.
    pub fn git_dir(&self) -> &Path {
        &self.git_dir
    }

    /// What `HEAD` points at.
    pub fn head(&self) -> &Head {
        &self.head
    }

    /// The commit `HEAD` resolves to, when the ref exists.
    pub fn head_sha(&self) -> Option<&str> {
        self.head_sha.as_deref()
    }

    /// Changed and untracked files, sorted by path (relative to [`Self::root`]).
    pub fn status(&self) -> Vec<(PathBuf, FileChange)> {
        let entries = self.index_entries();
        let tracked: BTreeSet<&str> = entries.iter().map(|e| e.path.as_str()).collect();
        let mut out: Vec<(PathBuf, FileChange)> = Vec::new();
        let mut tracked_roots: BTreeSet<String> = BTreeSet::new();

        for e in &entries {
            let full = self.root.join(&e.path);
            let Ok(meta) = fs::symlink_metadata(&full) else {
                out.push((PathBuf::from(&e.path), FileChange::Missing));
                continue;
            };
            if !entry_matches(e, &meta) {
                out.push((PathBuf::from(&e.path), FileChange::Modified));
            }
            // folders that hold tracked files are not "untracked" even if they aren't listed
            let mut parent = Path::new(&e.path).parent();
            while let Some(p) = parent {
                if p.as_os_str().is_empty() {
                    break;
                }
                tracked_roots.insert(p.to_string_lossy().into_owned());
                parent = p.parent();
            }
        }

        // walk the work tree for files the index doesn't know
        let mut stack = vec![self.root.clone()];
        while let Some(dir) = stack.pop() {
            let Ok(rd) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in rd.flatten() {
                let Ok(ft) = entry.file_type() else {
                    continue;
                };
                if ft.is_symlink() {
                    continue;
                }
                let path = entry.path();
                let rel = path
                    .strip_prefix(&self.root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                if ft.is_dir() {
                    if rel == ".git" {
                        continue;
                    }
                    stack.push(path);
                } else if ft.is_file() && !tracked.contains(rel.as_str()) {
                    out.push((PathBuf::from(rel), FileChange::Untracked));
                }
            }
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out.dedup_by(|a, b| a.0 == b.0);
        out
    }

    /// Tracked files from `.git/index`; empty when there is no index or it isn't version 2/3.
    fn index_entries(&self) -> Vec<IndexEntry> {
        let Ok(bytes) = fs::read(self.git_dir.join("index")) else {
            return Vec::new();
        };
        parse_index(&bytes).unwrap_or_default()
    }
}

/// Whether the file on disk still has the size and modification time the index recorded.
fn entry_matches(e: &IndexEntry, meta: &fs::Metadata) -> bool {
    if meta.len() as u32 != e.size {
        return false;
    }
    let (sec, nsec) = mtime_parts(meta);
    #[cfg(unix)]
    {
        sec == e.mtime_sec && nsec == e.mtime_nsec
    }
    #[cfg(not(unix))]
    {
        let _ = nsec;
        sec == e.mtime_sec
    }
}

fn mtime_parts(meta: &fs::Metadata) -> (u32, u32) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        (meta.mtime() as u32, meta.mtime_nsec() as u32)
    }
    #[cfg(not(unix))]
    {
        let sec = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs() as u32);
        (sec, 0)
    }
}

fn read_head(git_dir: &Path) -> (Head, Option<String>) {
    let Ok(text) = fs::read_to_string(git_dir.join("HEAD")) else {
        return (Head::Unknown, None);
    };
    let text = text.trim();
    if let Some(rest) = text.strip_prefix("ref:") {
        let name = rest.trim();
        let sha = resolve_ref(git_dir, name);
        let branch = name.strip_prefix("refs/heads/").unwrap_or(name).to_string();
        (Head::Branch(branch), sha)
    } else if text.len() >= 40 && text.bytes().take(40).all(|b| b.is_ascii_hexdigit()) {
        let sha = text[..40].to_string();
        (Head::Detached(sha.clone()), Some(sha))
    } else {
        (Head::Unknown, None)
    }
}

/// The commit a ref points at: the loose ref file first, then `packed-refs`.
fn resolve_ref(git_dir: &Path, name: &str) -> Option<String> {
    if let Ok(s) = fs::read_to_string(git_dir.join(name)) {
        let s = s.trim();
        if !s.is_empty() {
            return Some(s.to_string());
        }
    }
    let packed = fs::read_to_string(git_dir.join("packed-refs")).ok()?;
    for line in packed.lines() {
        if line.starts_with('#') || line.starts_with('^') {
            continue;
        }
        let mut parts = line.split_whitespace();
        if let (Some(sha), Some(r)) = (parts.next(), parts.next())
            && r == name
        {
            return Some(sha.to_string());
        }
    }
    None
}

/// Reads the index header and entries (v2/v3). The stat fields we use sit at fixed offsets;
/// names end at the NUL and entries are padded with 1..=8 NUL bytes to a multiple of 8.
fn parse_index(bytes: &[u8]) -> Option<Vec<IndexEntry>> {
    if bytes.len() < 12 || &bytes[..4] != b"DIRC" {
        return None;
    }
    let version = be32(&bytes[4..])?;
    if !(2..=3).contains(&version) {
        return None;
    }
    let count = be32(&bytes[8..])? as usize;
    let mut at = 12usize;
    let mut out = Vec::with_capacity(count.min(1 << 20));
    for _ in 0..count {
        if at + 62 > bytes.len() {
            return None;
        }
        let e = &bytes[at..];
        let mtime_seconds = be32(&e[8..])?;
        let mtime_nanos = be32(&e[12..])?;
        let size = be32(&e[36..])?;
        let flags = u16::from_be_bytes([e[60], e[61]]);
        let mut name_at = at + 62;
        if version == 3 && flags & 0x4000 != 0 {
            name_at += 2; // extended flags
        }
        let name_len = (flags & 0x0FFF) as usize;
        let name_end = if name_len < 0x0FFF {
            name_at + name_len
        } else {
            let rest = bytes.get(name_at..)?;
            name_at + rest.iter().position(|&b| b == 0)?
        };
        let name = std::str::from_utf8(bytes.get(name_at..name_end)?).ok()?;
        let entry_len = name_end - at;
        let padded = (entry_len + 8) & !7;
        at += padded;
        out.push(IndexEntry {
            path: name.to_string(),
            size,
            mtime_sec: mtime_seconds,
            mtime_nsec: mtime_nanos,
        });
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, File};

    /// Writes a version 2 index holding the given (path, size, mtime_sec, mtime_nsec) entries.
    fn write_index(git_dir: &Path, entries: &[(&str, u32, u32, u32)]) {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"DIRC");
        buf.extend_from_slice(&2u32.to_be_bytes());
        buf.extend_from_slice(&(entries.len() as u32).to_be_bytes());
        for &(name, size, sec, nsec) in entries {
            let start = buf.len();
            let mut e = vec![0u8; 62];
            e[8..12].copy_from_slice(&sec.to_be_bytes());
            e[12..16].copy_from_slice(&nsec.to_be_bytes());
            e[36..40].copy_from_slice(&size.to_be_bytes());
            let flags = (name.len() as u16).min(0x0FFF);
            e[60..62].copy_from_slice(&flags.to_be_bytes());
            buf.extend_from_slice(&e);
            buf.extend_from_slice(name.as_bytes());
            buf.push(0);
            while (buf.len() - start) % 8 != 0 {
                buf.push(0);
            }
        }
        fs::write(git_dir.join("index"), buf).expect("index");
    }

    fn entry_for(name: &str, path: &Path) -> (String, u32, u32, u32) {
        let meta = fs::metadata(path).expect("meta");
        let (sec, nsec) = mtime_parts(&meta);
        (name.to_string(), meta.len() as u32, sec, nsec)
    }

    fn repo_with_file() -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path().join("work");
        fs::create_dir_all(root.join(".git/refs/heads")).expect("dirs");
        fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n").expect("HEAD");
        let sha = "0123456789abcdef0123456789abcdef01234567";
        fs::write(root.join(".git/refs/heads/main"), format!("{sha}\n")).expect("ref");
        fs::write(root.join("a.txt"), b"hello").expect("file");
        (tmp, root)
    }

    #[test]
    fn discovers_repo_opens_head_and_reports_clean_tree() {
        let (_tmp, root) = repo_with_file();
        let nested = root.join("a.txt");
        let repo = Repo::discover(&nested).expect("repo");
        assert_eq!(repo.root(), root.as_path());
        assert_eq!(repo.head(), &Head::Branch("main".into()));
        assert_eq!(
            repo.head_sha(),
            Some("0123456789abcdef0123456789abcdef01234567")
        );
        assert_eq!(repo.head().label(), "main");

        let e = entry_for("a.txt", &root.join("a.txt"));
        write_index(&repo.git_dir, &[(&e.0, e.1, e.2, e.3)]);
        assert!(repo.status().is_empty());
    }

    #[test]
    fn modified_missing_and_untracked_are_reported_sorted() {
        let (_tmp, root) = repo_with_file();
        fs::write(root.join("gone.txt"), b"bye").expect("file");
        let repo = Repo::discover(&root).expect("repo");
        let mut entries = vec![
            entry_for("a.txt", &root.join("a.txt")),
            entry_for("gone.txt", &root.join("gone.txt")),
        ];
        fs::write(root.join("a.txt"), b"hello world").expect("change size");
        fs::remove_file(root.join("gone.txt")).expect("delete");
        fs::create_dir_all(root.join("sub")).expect("dir");
        fs::write(root.join("sub/new.txt"), b"new").expect("file");
        write_index(
            &repo.git_dir,
            &entries
                .iter()
                .map(|e| (e.0.as_str(), e.1, e.2, e.3))
                .collect::<Vec<_>>(),
        );
        entries.clear();

        let status = repo.status();
        assert_eq!(
            status,
            vec![
                (PathBuf::from("a.txt"), FileChange::Modified),
                (PathBuf::from("gone.txt"), FileChange::Missing),
                (PathBuf::from("sub/new.txt"), FileChange::Untracked),
            ]
        );
        assert_eq!(FileChange::Modified.badge(), "M");
        assert_eq!(FileChange::Missing.badge(), "D");
        assert_eq!(FileChange::Untracked.badge(), "?");
    }

    #[test]
    fn same_size_with_a_new_mtime_is_still_modified() {
        let (_tmp, root) = repo_with_file();
        let repo = Repo::discover(&root).expect("repo");
        let e = entry_for("a.txt", &root.join("a.txt"));
        write_index(&repo.git_dir, &[(&e.0, e.1, e.2, e.3)]);
        // same byte count, new timestamp
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        File::options()
            .write(true)
            .open(root.join("a.txt"))
            .expect("open")
            .set_modified(later)
            .expect("mtime");
        assert_eq!(
            repo.status(),
            vec![(PathBuf::from("a.txt"), FileChange::Modified)]
        );
    }

    #[test]
    fn packed_refs_detached_head_and_no_repo() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path().join("work");
        fs::create_dir_all(root.join(".git")).expect("dirs");
        let sha = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        fs::write(root.join(".git/HEAD"), "ref: refs/heads/feature\n").expect("HEAD");
        fs::write(
            root.join(".git/packed-refs"),
            format!("# pack-refs with: peeled\n{sha} refs/heads/feature\n"),
        )
        .expect("packed");
        let repo = Repo::discover(&root).expect("repo");
        assert_eq!(repo.head(), &Head::Branch("feature".into()));
        assert_eq!(repo.head_sha(), Some(sha));
        // no index: nothing tracked, so the file on disk is untracked
        fs::write(root.join("x.txt"), b"x").expect("file");
        assert_eq!(
            repo.status(),
            vec![(PathBuf::from("x.txt"), FileChange::Untracked)]
        );

        fs::write(root.join(".git/HEAD"), format!("{sha}\n")).expect("detached");
        let repo = Repo::discover(&root).expect("repo");
        assert_eq!(repo.head(), &Head::Detached(sha.into()));
        assert_eq!(repo.head().label(), "aaaaaaaa");

        let bare = tmp.path().join("not-a-repo");
        fs::create_dir_all(&bare).expect("dir");
        assert!(Repo::discover(&bare).is_none());
    }

    #[test]
    fn gitdir_file_points_at_the_repository() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let real = tmp.path().join("real-git");
        fs::create_dir_all(real.join("refs/heads")).expect("dirs");
        let sha = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        fs::write(real.join("HEAD"), "ref: refs/heads/wt\n").expect("HEAD");
        fs::write(real.join("refs/heads/wt"), sha).expect("ref");
        let work = tmp.path().join("worktree");
        fs::create_dir_all(&work).expect("dir");
        fs::write(work.join(".git"), "gitdir: ../real-git\n").expect("pointer");
        let repo = Repo::discover(&work).expect("repo");
        assert_eq!(repo.root(), work.as_path());
        assert_eq!(repo.head(), &Head::Branch("wt".into()));
        assert_eq!(repo.head_sha(), Some(sha));
    }
}
