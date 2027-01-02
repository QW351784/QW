//! Pure "touching a path from the UI thread" helpers: archive-path splitting
//! by name first, and the folder prefixes whose labels a breadcrumb needs.
//!
//! Ported from RustyFiles `rf-app/src/nav_touch.rs` (MIT). Disk access goes
//! through [`Disk`]; localized label lookup and watcher work stay in the app.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

/// What the archive code asks of the disk. The real one is [`RealDisk`].
pub trait Disk {
    /// Whether `p` is a directory.
    fn is_dir(&self, p: &Path) -> bool;
    /// Whether `p` is a regular file.
    fn is_file(&self, p: &Path) -> bool;
}

/// Real filesystem disk implementation.
pub struct RealDisk;

impl Disk for RealDisk {
    fn is_dir(&self, p: &Path) -> bool {
        p.is_dir()
    }

    fn is_file(&self, p: &Path) -> bool {
        p.is_file()
    }
}

fn archive_name(name: &std::ffi::OsStr) -> bool {
    let Some(name) = name.to_str() else {
        return false;
    };
    if name.to_ascii_lowercase().ends_with(".001") {
        return true;
    }
    crate::archive::archive_kind(name).is_some()
}

fn archive_named(path: &Path) -> impl Iterator<Item = &Path> {
    path.ancestors()
        .take_while(|a| a.as_os_str().len() > 3)
        .filter(|a| a.file_name().is_some_and(archive_name))
}

/// Whether some name in `path` may be an archive file, without touching the disk.
pub fn may_hold_archive(path: &Path) -> bool {
    archive_named(path).next().is_some()
}

/// Splits `path` into `(archive file, path inside it)` when an ancestor is an archive file.
///
/// The names are checked first; the disk is only asked when a path component
/// looks like an archive file.
pub fn archive_split(disk: &dyn Disk, path: &Path) -> Option<(PathBuf, PathBuf)> {
    if !may_hold_archive(path) {
        return None;
    }
    if disk.is_dir(path) {
        return None;
    }
    let a = archive_named(path).find(|a| disk.is_file(a))?;
    let inner = path.strip_prefix(a).ok()?.to_path_buf();
    Some((a.to_path_buf(), inner))
}

/// Folders of `path` whose localized names a breadcrumb and tab title ask for.
pub fn label_paths(path: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut acc = PathBuf::new();
    for comp in path.components() {
        acc.push(comp.as_os_str());
        if !matches!(comp, std::path::Component::RootDir) {
            out.push(acc.clone());
        }
    }
    for a in path.ancestors() {
        if !a.as_os_str().is_empty() && !out.iter().any(|o| o == a) {
            out.push(a.to_path_buf());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fast::Set as HashSet;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    struct SlowDisk {
        delay: Duration,
        asked: AtomicUsize,
        dirs: HashSet<PathBuf>,
        files: HashSet<PathBuf>,
    }

    impl SlowDisk {
        fn new(delay_ms: u64) -> Self {
            Self {
                delay: Duration::from_millis(delay_ms),
                asked: AtomicUsize::new(0),
                dirs: HashSet::default(),
                files: HashSet::default(),
            }
        }

        fn with_file(mut self, p: &str) -> Self {
            self.files.insert(PathBuf::from(p));
            self
        }

        fn with_dir(mut self, p: &str) -> Self {
            self.dirs.insert(PathBuf::from(p));
            self
        }

        fn asked(&self) -> usize {
            self.asked.load(Ordering::SeqCst)
        }

        fn touch(&self) {
            self.asked.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(self.delay);
        }
    }

    impl Disk for SlowDisk {
        fn is_dir(&self, p: &Path) -> bool {
            self.touch();
            self.dirs.contains(p)
        }

        fn is_file(&self, p: &Path) -> bool {
            self.touch();
            self.files.contains(p)
        }
    }

    #[test]
    fn a_slow_place_is_not_touched_to_learn_it_is_no_archive() {
        for p in [
            "//wsl.localhost/Ubuntu",
            "//wsl.localhost/Ubuntu/home/me/src",
            "//wsl$/docker-desktop/mnt",
            "//nas/share/photos/2024",
            "C:/Users/me/Documents",
            "D:/",
        ] {
            let disk = SlowDisk::new(150);
            let began = Instant::now();
            let got = archive_split(&disk, Path::new(p));
            assert_eq!(got, None, "{p}");
            assert_eq!(disk.asked(), 0, "{p}: the disk was asked");
            assert!(
                began.elapsed() < Duration::from_millis(100),
                "{p}: took {:?}",
                began.elapsed()
            );
        }
    }

    #[test]
    fn a_path_into_an_archive_still_splits() {
        let disk = SlowDisk::new(0).with_file("C:/data/x.zip");
        let got = archive_split(&disk, Path::new("C:/data/x.zip/in/a.txt"));
        assert_eq!(
            got,
            Some((PathBuf::from("C:/data/x.zip"), PathBuf::from("in/a.txt")))
        );
        let got = archive_split(&disk, Path::new("C:/data/x.zip"));
        assert_eq!(got, Some((PathBuf::from("C:/data/x.zip"), PathBuf::new())));
    }

    #[test]
    fn a_folder_that_is_named_like_an_archive_is_a_folder() {
        let disk = SlowDisk::new(0).with_dir("C:/data/x.zip");
        assert_eq!(archive_split(&disk, Path::new("C:/data/x.zip")), None);
        let disk = SlowDisk::new(0);
        assert_eq!(archive_split(&disk, Path::new("C:/data/y.7z/in")), None);
    }

    #[test]
    fn the_names_alone_tell_what_may_hold_an_archive() {
        assert!(!may_hold_archive(Path::new(
            "//wsl.localhost/Ubuntu/home/me"
        )));
        assert!(!may_hold_archive(Path::new("C:/")));
        assert!(may_hold_archive(Path::new("C:/data/x.zip")));
        assert!(may_hold_archive(Path::new(
            "//wsl.localhost/Ubuntu/home/me/x.tar.gz/inner"
        )));
        assert!(may_hold_archive(Path::new("C:/data/x.7z.001")));
        assert!(may_hold_archive(Path::new("C:/data/backup.001/sub")));
    }

    #[test]
    fn the_answers_are_those_of_the_first_version() {
        fn first_version(disk: &dyn Disk, path: &Path) -> Option<(PathBuf, PathBuf)> {
            if disk.is_dir(path) {
                return None;
            }
            for a in path.ancestors() {
                if a.as_os_str().len() <= 3 {
                    break;
                }
                if archive_name(a.file_name()?) && disk.is_file(a) {
                    let inner = path.strip_prefix(a).ok()?.to_path_buf();
                    return Some((a.to_path_buf(), inner));
                }
            }
            None
        }
        let disk = SlowDisk::new(0)
            .with_file("C:/a/one.zip")
            .with_file("C:/a/two.7z")
            .with_dir("C:/a/three.zip")
            .with_dir("C:/a/three.zip/deep")
            .with_file("C:/a/two.7z/inner.zip")
            .with_file("C:/a/plain.txt")
            .with_dir("C:/a/plain");
        for p in [
            "C:/a/one.zip",
            "C:/a/one.zip/x/y",
            "C:/a/two.7z/inner.zip/z",
            "C:/a/two.7z",
            "C:/a/three.zip",
            "C:/a/three.zip/deep",
            "C:/a/three.zip/deep/file.iso",
            "C:/a/plain.txt",
            "C:/a/plain",
            "C:/a/missing",
            "C:/a/missing.rar/q",
            "C:/",
            "//nas/share/x.zip/a",
            "",
        ] {
            let p = Path::new(p);
            assert_eq!(archive_split(&disk, p), first_version(&disk, p), "{p:?}");
        }
    }

    #[test]
    fn the_folders_a_breadcrumb_asks_for() {
        let got = label_paths(Path::new("C:/Users/demo"));
        assert_eq!(
            got,
            vec![
                PathBuf::from("C:"),
                PathBuf::from("C:/Users"),
                PathBuf::from("C:/Users/demo")
            ]
        );
        let got = label_paths(Path::new("//wsl.localhost/Ubuntu/home"));
        assert!(got.contains(&PathBuf::from("//wsl.localhost/Ubuntu/home")));
        assert_eq!(label_paths(Path::new("")), Vec::<PathBuf>::new());
    }
}
