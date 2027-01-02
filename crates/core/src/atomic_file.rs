//! Whole-file atomic replacement: write a sibling temporary file, sync it, then rename over the
//! old file. A crash or full disk leaves the previous file intact.

use std::io::{self, Write};
use std::path::Path;

/// Writes `bytes` to `path` atomically. The temporary file is removed if writing or renaming
/// fails, and carries the process id so two writers cannot overwrite each other's temporary.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    let result = (|| {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}
