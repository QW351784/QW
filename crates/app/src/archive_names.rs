//! Code-page detection for old ZIP names on disk, using [`arke_core::legacynames`].
//!
//! A ZIP without the UTF-8 flag stores names in the computer's old code page. The shell's ANSI
//! code page is the right answer on most machines, but a Chinese, Japanese or Korean archive
//! opened on a PC of another region shows mojibake. Before listing or extracting, read the raw
//! directory names of a local ZIP and let `legacynames::guess` pick GBK, Big5, Shift_JIS or
//! EUC-KR when the names clearly belong to one of them; otherwise the caller's ANSI decoder is
//! used as before.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use arke_core::legacynames::Decoder;

/// At most this many raw names are looked at, enough to recognize the language without reading a
/// huge archive's whole directory if it has tens of thousands of entries.
const MAX_NAMES: usize = 4096;
/// At most this many non-UTF-8 names are kept for the detector.
const MAX_LEGACY: usize = 512;

/// The guessed decoder for the ZIP at `path`, if its legacy names are clearly CJK. `None` for
/// non-ZIP archives, unreadable files, UTF-8-only archives, or names that don't identify one
/// code page.
pub(crate) fn guess_zip(path: &Path) -> Option<Decoder> {
    let file = File::open(path).ok()?;
    let zip = zip::ZipArchive::new(BufReader::new(file)).ok()?;
    let entries = zip.metadata();
    let mut raws: Vec<Vec<u8>> = Vec::new();
    for index in 0..entries.len().min(MAX_NAMES) {
        let Ok(entry) = entries.entry(index) else {
            break;
        };
        let raw = entry.name_raw();
        if std::str::from_utf8(raw).is_err() {
            raws.push(raw.to_vec());
            if raws.len() >= MAX_LEGACY {
                break;
            }
        }
    }
    if raws.is_empty() {
        return None;
    }
    let names: Vec<&[u8]> = raws.iter().map(Vec::as_slice).collect();
    arke_core::legacynames::guess(&names)
}
