//! Whole-file atomic replacement shared by every persisted store: exclusive sibling temporary
//! file, sync when durable, rename over the old file, cleanup on failure.

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Writes `bytes` to `path` atomically. Creates missing parents, flushes and renames on Unix,
/// keeps an existing file's permissions and symlink target, and removes the temporary on failure.
pub fn write_atomic(path: &Path, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    write_impl(path, bytes.as_ref(), true)
}

/// [`write_atomic`], returning `false` without writing when `path` already holds `bytes`.
pub fn write_atomic_if_changed(path: &Path, bytes: impl AsRef<[u8]>) -> io::Result<bool> {
    let bytes = bytes.as_ref();
    if same_contents(path, bytes) {
        return Ok(false);
    }
    write_atomic(path, bytes)?;
    Ok(true)
}

/// Compares an existing file against `bytes` without allocating a second full-size buffer.
fn same_contents(path: &Path, bytes: &[u8]) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if meta.len() != bytes.len() as u64 {
        return false;
    }
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut buf = [0u8; 16 * 1024];
    let mut at = 0;
    loop {
        match file.read(&mut buf) {
            Ok(0) => return at == bytes.len(),
            Ok(n) => {
                if bytes.get(at..at + n) != Some(&buf[..n]) {
                    return false;
                }
                at += n;
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return false,
        }
    }
}

/// Atomic replacement without `sync_all`, for rebuildable caches (checkpoints, thumbnails).
pub(crate) fn write_atomic_lazy(path: &Path, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    write_impl(path, bytes.as_ref(), false)
}

/// [`write_atomic_lazy`] for a large file streamed into the temporary file by `write`.
pub(crate) fn write_atomic_lazy_with(
    path: &Path,
    write: impl FnOnce(&mut std::fs::File) -> io::Result<()>,
) -> io::Result<()> {
    write_impl_with(path, false, write)
}

fn write_impl(path: &Path, bytes: &[u8], sync: bool) -> io::Result<()> {
    write_impl_with(path, sync, |file| file.write_all(bytes))
}

fn write_impl_with(
    path: &Path,
    sync: bool,
    write: impl FnOnce(&mut std::fs::File) -> io::Result<()>,
) -> io::Result<()> {
    #[cfg(unix)]
    let resolved = std::fs::canonicalize(path).ok();
    #[cfg(unix)]
    let path = resolved.as_deref().unwrap_or(path);
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let name = path.file_name().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "path has no file name to write",
        )
    })?;
    #[cfg(unix)]
    let permissions = std::fs::metadata(path).ok().map(|meta| meta.permissions());
    let (tmp, mut file) = create_sibling(path, name)?;
    let result = (|| {
        // Tighten the temporary's mode before any bytes are written, so existing private files
        // are never exposed through a wider default umask while the write is in progress.
        #[cfg(unix)]
        if let Some(permissions) = permissions {
            std::fs::set_permissions(&tmp, permissions)?;
        }
        write(&mut file)?;
        if sync {
            file.sync_all()?;
        }
        drop(file);
        std::fs::rename(&tmp, path)?;
        // Best effort: some file systems refuse directory fsync.
        #[cfg(unix)]
        if sync
            && let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty())
            && let Ok(dir) = std::fs::File::open(parent)
        {
            let _ = dir.sync_all();
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Creates the temporary beside `path`, retrying if a stale name is already taken.
fn create_sibling(path: &Path, name: &std::ffi::OsStr) -> io::Result<(PathBuf, std::fs::File)> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    for _ in 0..64 {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let mut tmp_name = OsString::from(name);
        tmp_name.push(format!(".tmp.{}.{n}", std::process::id()));
        let tmp = path.with_file_name(&tmp_name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(file) => return Ok((tmp, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not create a unique temporary file beside the target",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(dir: &Path) -> Vec<String> {
        let mut out: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        out.sort();
        out
    }

    #[test]
    fn writes_and_cleans_up() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        write_atomic(&path, "new content").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new content");
        write_atomic(&path, b"bytes too").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"bytes too");
        assert_eq!(names(dir.path()), ["settings.json"]);
        // A non-empty folder cannot be replaced by a file: the rename fails after writing.
        let target = dir.path().join("taken");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("inside"), b"x").unwrap();
        assert!(write_atomic(&target, b"new").is_err());
        assert_eq!(names(dir.path()), ["settings.json", "taken"]);
        assert_eq!(std::fs::read(target.join("inside")).unwrap(), b"x");
    }

    #[test]
    fn if_changed_skips_identical_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("menu.desktop");
        assert!(write_atomic_if_changed(&path, b"same").unwrap());
        let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(!write_atomic_if_changed(&path, b"same").unwrap());
        assert_eq!(
            std::fs::metadata(&path).unwrap().modified().unwrap(),
            modified
        );
        assert!(write_atomic_if_changed(&path, b"other").unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), b"other");
    }

    #[cfg(unix)]
    #[test]
    fn keeps_existing_permissions_and_symlinks() {
        use std::os::unix::fs::{PermissionsExt as _, symlink};
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real.json");
        let link = dir.path().join("link.json");
        std::fs::write(&real, b"old").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();
        symlink(&real, &link).unwrap();
        write_atomic(&link, b"updated").unwrap();
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::read(&real).unwrap(), b"updated");
        let mode = std::fs::metadata(&real).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn concurrent_writers_never_leave_a_partial_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("concurrent.json");
        std::fs::write(&path, b"seed").unwrap();
        let payloads: Vec<Vec<u8>> = (0..8).map(|i| vec![b'a' + i; 64 * 1024]).collect();
        std::thread::scope(|scope| {
            for payload in &payloads {
                let path = &path;
                scope.spawn(move || {
                    for _ in 0..8 {
                        write_atomic(path, payload).unwrap();
                    }
                });
            }
        });
        assert!(payloads.contains(&std::fs::read(&path).unwrap()));
        assert_eq!(names(dir.path()), ["concurrent.json"]);
    }
}
