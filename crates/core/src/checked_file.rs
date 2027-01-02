//! Read-with-retry and set-aside helpers shared by the small JSON stores that must never overwrite a file they could not read.

use std::path::{Path, PathBuf};

/// Outcome of reading and parsing a checked file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Checked<T> {
    /// No file exists.
    Absent,
    /// The file exists but could not be read or parsed after retries.
    Unreadable,
    /// Parsed successfully.
    Found(T),
}

/// Outcome of reading a checked JSON store through its public loader.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Loaded<T> {
    /// There is no file.
    Absent,
    /// The file exists but could not be read or parsed after retries.
    Unreadable,
    /// A readable file was found.
    Found(T),
}

/// Reads and parses `path`, wrapping the result in [`Loaded`].
pub(crate) fn load_checked<T>(path: &Path, parse: impl Fn(&str) -> Option<T>) -> Loaded<T> {
    match load(path, parse) {
        Checked::Absent => Loaded::Absent,
        Checked::Unreadable => Loaded::Unreadable,
        Checked::Found(value) => Loaded::Found(value),
    }
}

/// Reads and parses `path`, retrying transient sharing/parse failures a few times.
pub(crate) fn load<T>(path: &Path, parse: impl Fn(&str) -> Option<T>) -> Checked<T> {
    let mut last = Checked::Unreadable;
    for attempt in 0..4 {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        last = match std::fs::read_to_string(path) {
            Ok(text) => parse(&text).map_or(Checked::Unreadable, Checked::Found),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Checked::Absent,
            Err(_) => Checked::Unreadable,
        };
        if !matches!(last, Checked::Unreadable) {
            return last;
        }
    }
    last
}

/// Moves an unreadable `*.json` file aside to `.json.broken`, `.json.broken2` ... without
/// overwriting an earlier one. `what` names the file kind in the final error.
pub(crate) fn set_aside(path: &Path, what: &str) -> std::io::Result<PathBuf> {
    for n in 1..100 {
        let name = if n == 1 {
            "broken".to_string()
        } else {
            format!("broken{n}")
        };
        let to = path.with_extension(format!("json.{name}"));
        if !to.exists() {
            std::fs::rename(path, &to)?;
            return Ok(to);
        }
    }
    Err(std::io::Error::other(format!("too many set-aside {what}")))
}
