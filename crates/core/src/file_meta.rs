//! File metadata for the details / property columns: times, size, read-only mark, and on each
//! platform the parts it can give cheaply (permission text, hard links, owner on Unix; link count
//! on Windows). Uses `symlink_metadata`, so a link is described as itself, not as its target.

use std::fs::Metadata;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Metadata of one file or folder, as the property columns show it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileMeta {
    /// The path described.
    pub path: PathBuf,
    /// Size in bytes (0 for folders on most platforms).
    pub size: u64,
    /// Whether it is a folder.
    pub is_dir: bool,
    /// Whether the read-only mark is set.
    pub readonly: bool,
    /// Creation time, when the platform and file system record one.
    pub created: Option<SystemTime>,
    /// Last write time.
    pub modified: Option<SystemTime>,
    /// Last access time.
    pub accessed: Option<SystemTime>,
    /// Permission text as `ls` prints it (`-rw-r--r--`, `drwxr-xr-x`); Unix only.
    pub mode_text: Option<String>,
    /// Number of hard links to the file (Unix and Windows).
    pub links: Option<u64>,
    /// Owning user and group (`uid:gid`); Unix only.
    pub owner: Option<String>,
}

impl FileMeta {
    /// Reads the metadata of `path` without following a link at the end of it.
    pub fn read(path: &Path) -> io::Result<Self> {
        let meta = std::fs::symlink_metadata(path)?;
        Ok(Self::from_metadata(path, &meta))
    }

    /// Builds the record from metadata that was already read.
    pub fn from_metadata(path: &Path, meta: &Metadata) -> Self {
        let mut out = Self {
            path: path.to_path_buf(),
            size: meta.len(),
            is_dir: meta.is_dir(),
            readonly: meta.permissions().readonly(),
            created: meta.created().ok(),
            modified: meta.modified().ok(),
            accessed: meta.accessed().ok(),
            mode_text: None,
            links: None,
            owner: None,
        };
        fill_platform(path, meta, &mut out);
        out
    }

    /// Size in the app's size units (`KB`, `MB`, ...).
    pub fn size_text(&self) -> String {
        crate::format::format_size(self.size)
    }

    /// `Folder` or `File`.
    pub fn kind_text(&self) -> &'static str {
        if self.is_dir { "Folder" } else { "File" }
    }
}

#[cfg(unix)]
fn fill_platform(_path: &Path, meta: &Metadata, out: &mut FileMeta) {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
    out.mode_text = Some(mode_text(
        meta.file_type().is_dir(),
        meta.permissions().mode(),
    ));
    out.links = Some(meta.nlink());
    out.owner = Some(format!("{}:{}", meta.uid(), meta.gid()));
}

/// `ls`-style ten characters: kind, then read/write/execute for user, group and others.
#[cfg(unix)]
fn mode_text(is_dir: bool, mode: u32) -> String {
    let mut s = String::with_capacity(10);
    s.push(if is_dir { 'd' } else { '-' });
    for shift in [6, 3, 0] {
        s.push(if mode & (4 << shift) != 0 { 'r' } else { '-' });
        s.push(if mode & (2 << shift) != 0 { 'w' } else { '-' });
        s.push(if mode & (1 << shift) != 0 { 'x' } else { '-' });
    }
    s
}

#[cfg(windows)]
fn fill_platform(path: &Path, _meta: &Metadata, out: &mut FileMeta) {
    out.links = windows_link_count(path);
}

/// Number of hard links, from `GetFileInformationByHandle`. Opening with
/// `FILE_FLAG_OPEN_REPARSE_POINT` reports the link itself rather than its target, matching
/// `symlink_metadata`; `FILE_FLAG_BACKUP_SEMANTICS` lets the same call open folders.
#[cfg(windows)]
fn windows_link_count(path: &Path) -> Option<u64> {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, CreateFileW, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, GetFileInformationByHandle, OPEN_EXISTING,
    };
    use windows::core::PCWSTR;

    struct Owned(HANDLE);
    impl Drop for Owned {
        fn drop(&mut self) {
            // SAFETY: this wrapper owns the handle and closes it exactly once.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
    let name = crate::wide::wide(crate::path::verbatim(path));
    // SAFETY: `name` is NUL-terminated and outlives the call.
    let handle = unsafe {
        CreateFileW(
            PCWSTR(name.as_ptr()),
            FILE_READ_ATTRIBUTES.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        )
    }
    .ok()?;
    let handle = Owned(handle);
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `handle` is a valid open file handle and `info` is writable.
    unsafe { GetFileInformationByHandle(handle.0, &raw mut info) }.ok()?;
    Some(u64::from(info.nNumberOfLinks))
}

#[cfg(not(any(unix, windows)))]
fn fill_platform(_: &Path, _: &Metadata, _: &mut FileMeta) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_metadata_parts() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("note.txt");
        std::fs::write(&path, b"hello").expect("write");
        let meta = FileMeta::read(&path).expect("meta");
        assert_eq!(meta.size, 5);
        assert!(!meta.is_dir);
        assert_eq!(meta.kind_text(), "File");
        assert_eq!(meta.size_text(), crate::format::format_size(5));
        assert!(meta.modified.is_some());
        assert!(meta.accessed.is_some());
        #[cfg(unix)]
        {
            assert_eq!(meta.links, Some(1));
            assert!(meta.owner.is_some());
            let mode = meta.mode_text.expect("mode");
            assert_eq!(mode.len(), 10);
            assert!(mode.starts_with('-'));
            assert!(mode[1..].contains('r'));
            assert!(
                mode[7..].contains('r'),
                "others can read a default file: {mode}"
            );
        }
        #[cfg(windows)]
        assert!(meta.links.is_some());
    }

    #[test]
    fn folder_metadata_and_missing_path() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let meta = FileMeta::read(tmp.path()).expect("meta");
        assert!(meta.is_dir);
        assert_eq!(meta.kind_text(), "Folder");
        #[cfg(unix)]
        assert!(meta.mode_text.expect("mode").starts_with('d'));
        assert!(FileMeta::read(&tmp.path().join("nope")).is_err());
    }
}
