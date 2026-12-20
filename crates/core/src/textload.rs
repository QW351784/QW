//! Text file loading: encoding detection (BOM, UTF-16, UTF-8, legacy code pages with chardetng)
//! and a line index for large files (the file is read in chunks, only the lines asked for are
//! decoded).
//!
//! Ported from RustyFiles `rf-core/textload.rs` (MIT).

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use encoding_rs::{Encoding, UTF_8, UTF_16BE, UTF_16LE};
use parking_lot::{Mutex, RwLock};

/// How many bytes are read for detection.
const SNIFF: usize = 64 * 1024;
/// One indexing chunk.
const CHUNK: usize = 4 << 20;

/// Country hint for guessing a legacy code page (e.g. "tr"); the app sets it at startup.
static LOCALE_TLD: RwLock<Option<&'static [u8]>> = RwLock::new(Some(b"tr"));

/// Sets the country hint (`None`: no hint) used when guessing a legacy code page.
pub fn set_locale_hint(tld: Option<&'static [u8]>) {
    *LOCALE_TLD.write() = tld;
}

fn utf8_valid_prefix(b: &[u8]) -> bool {
    match std::str::from_utf8(b) {
        Ok(_) => true,
        // a character cut off at the end: a chunk boundary, count it as valid
        Err(e) => e.error_len().is_none() && b.len() - e.valid_up_to() < 4,
    }
}

/// The encoding and the BOM length of a file's first bytes.
pub fn detect(head: &[u8]) -> (&'static Encoding, usize) {
    if let Some((enc, bom)) = Encoding::for_bom(head) {
        return (enc, bom);
    }
    // UTF-16 without a BOM: in mostly ASCII text one of every two bytes is 0
    if head.len() >= 4 {
        let (chunks, _) = head.as_chunks::<2>();
        let pairs = chunks.len();
        let odd0 = chunks.iter().filter(|p| p[1] == 0 && p[0] != 0).count();
        let even0 = chunks.iter().filter(|p| p[0] == 0 && p[1] != 0).count();
        if odd0 * 10 > pairs * 4 && even0 * 10 < pairs {
            return (UTF_16LE, 0);
        }
        if even0 * 10 > pairs * 4 && odd0 * 10 < pairs {
            return (UTF_16BE, 0);
        }
    }
    if utf8_valid_prefix(head) {
        return (UTF_8, 0);
    }
    let mut d = chardetng::EncodingDetector::new();
    d.feed(head, true);
    (d.guess(*LOCALE_TLD.read(), true), 0)
}

/// Decodes bytes with the detected encoding; returns the text and the encoding's name.
pub fn detect_and_decode(bytes: &[u8]) -> (String, &'static str) {
    let (enc, bom) = detect(&bytes[..bytes.len().min(SNIFF)]);
    let (s, _) = enc.decode_without_bom_handling(&bytes[bom..]);
    (s.into_owned(), enc.name())
}

/// A text file read line by line. Line breaks are indexed in the background; every indexed line
/// can be read at once.
pub struct TextFile {
    path: PathBuf,
    /// Read at positions (no shared cursor): the indexer's big reads never hold up a line.
    file: File,
    /// Lines read lately (a list asks for the same rows every frame while it scrolls).
    cache: Mutex<std::collections::HashMap<usize, String>>,
    enc: &'static Encoding,
    start: u64,
    len: u64,
    /// Byte positions of the line starts (the first entry is the start of the data).
    starts: RwLock<Vec<u64>>,
    scanned: AtomicU64,
    done: AtomicBool,
}

impl TextFile {
    /// Opens a text file and detects its encoding from the first bytes.
    pub fn open(path: &Path) -> std::io::Result<Self> {
        let mut file = File::open(path)?;
        let len = file.metadata()?.len();
        let mut head = vec![0u8; SNIFF.min(len as usize)];
        file.read_exact(&mut head)?;
        let (enc, bom) = detect(&head);
        Ok(Self {
            path: path.to_path_buf(),
            file,
            cache: Mutex::new(std::collections::HashMap::new()),
            enc,
            start: bom as u64,
            len,
            starts: RwLock::new(vec![bom as u64]),
            scanned: AtomicU64::new(bom as u64),
            done: AtomicBool::new(len <= bom as u64),
        })
    }

    /// The file's path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The name of the detected encoding.
    pub fn encoding_name(&self) -> &'static str {
        self.enc.name()
    }

    /// The file's length in bytes.
    pub fn len(&self) -> u64 {
        self.len
    }

    /// Whether the file has no text (empty, or only a BOM).
    pub fn is_empty(&self) -> bool {
        self.len <= self.start
    }

    /// Whether the whole file has been indexed.
    pub fn is_indexed(&self) -> bool {
        self.done.load(Ordering::Acquire)
    }

    fn wide(&self) -> Option<bool> {
        if self.enc == UTF_16LE {
            Some(true)
        } else if self.enc == UTF_16BE {
            Some(false)
        } else {
            None
        }
    }

    /// Indexes one more chunk; false when the file has ended.
    pub fn index_chunk(&self) -> bool {
        if self.is_indexed() {
            return false;
        }
        let from = self.scanned.load(Ordering::Acquire);
        let mut buf = vec![0u8; CHUNK.min((self.len - from) as usize)];
        if read_at(&self.file, &mut buf, from).is_err() {
            self.done.store(true, Ordering::Release);
            return false;
        }
        let mut found = Vec::new();
        match self.wide() {
            None => found.extend(memchr::memchr_iter(b'\n', &buf).map(|i| from + i as u64 + 1)),
            Some(le) => {
                for i in memchr::memchr_iter(b'\n', &buf) {
                    let pos = from + i as u64;
                    let (lo, other) = if le {
                        (pos, i + 1)
                    } else {
                        let Some(lo) = pos.checked_sub(1) else {
                            continue;
                        };
                        (lo, i.wrapping_sub(1))
                    };
                    if lo >= self.start
                        && (lo - self.start).is_multiple_of(2)
                        && buf.get(other) == Some(&0)
                    {
                        found.push(lo + 2);
                    }
                }
            }
        }
        // in UTF-16 a chunk boundary must stay on a two-byte pair
        let next = from + buf.len() as u64;
        self.starts.write().extend(found);
        self.scanned.store(next, Ordering::Release);
        if next >= self.len {
            self.done.store(true, Ordering::Release);
            return false;
        }
        true
    }

    /// Indexes the rest of the file.
    pub fn index_all(&self) {
        while self.index_chunk() {}
    }

    /// The number of indexed lines (an empty line after a trailing line break at the end of the
    /// file is not counted).
    pub fn line_count(&self) -> usize {
        let s = self.starts.read();
        let n = s.len();
        if self.is_indexed() && n > 1 && s.last().is_some_and(|&last| last >= self.len) {
            n - 1
        } else {
            n
        }
    }

    /// Line `i` (without its line break); `None` when it is not indexed yet.
    pub fn line(&self, i: usize) -> Option<String> {
        let cached = self.cache.lock().get(&i).cloned();
        if let Some(s) = cached {
            return Some(s);
        }
        let (a, b) = {
            let s = self.starts.read();
            let a = *s.get(i)?;
            let b = match s.get(i + 1) {
                Some(b) => *b,
                None if self.is_indexed() => self.len,
                None => return None,
            };
            drop(s);
            (a, b)
        };
        let mut buf = vec![0u8; (b - a).min(1 << 20) as usize];
        read_at(&self.file, &mut buf, a).ok()?;
        let (s, _) = self.enc.decode_without_bom_handling(&buf);
        let line = s.trim_end_matches(['\n', '\r']).to_string();
        {
            let mut c = self.cache.lock();
            if c.len() >= 1024 {
                c.clear();
            }
            c.insert(i, line.clone());
        }
        Some(line)
    }
}

/// Fills `buf` from `file` at `pos`, without moving a shared cursor.
fn read_at(file: &File, mut buf: &mut [u8], mut pos: u64) -> std::io::Result<()> {
    while !buf.is_empty() {
        #[cfg(windows)]
        let n = std::os::windows::fs::FileExt::seek_read(file, buf, pos)?;
        #[cfg(unix)]
        let n = std::os::unix::fs::FileExt::read_at(file, buf, pos)?;
        if n == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        buf = &mut buf[n..];
        pos += n as u64;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16le_bom(s: &str) -> Vec<u8> {
        let mut v = vec![0xFF, 0xFE];
        for u in s.encode_utf16() {
            v.extend_from_slice(&u.to_le_bytes());
        }
        v
    }

    #[test]
    fn utf8_bom_and_utf16() {
        assert_eq!(detect_and_decode(b"\xEF\xBB\xBFmerhaba").0, "merhaba");
        assert_eq!(detect_and_decode(&utf16le_bom("şöğ")).0, "şöğ");
    }

    #[test]
    fn windows_1254_turkish() {
        let (s, enc) = detect_and_decode(&[0xFE, 0xFD, 0xF0, 0x20, 0x61]);
        assert_eq!(s, "şığ a");
        assert_eq!(enc, "windows-1254");
    }

    #[test]
    fn plain_utf8() {
        assert_eq!(
            detect_and_decode("çay ve şeker".as_bytes()),
            ("çay ve şeker".to_string(), "UTF-8")
        );
    }

    #[test]
    fn line_index_reads_lines_by_number() {
        use std::fmt::Write as _;
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("lines.txt");
        let mut body = String::new();
        for i in 0..10_000 {
            write!(body, "satır {i}\r\n").unwrap();
        }
        std::fs::write(&path, body.as_bytes()).unwrap();
        let f = TextFile::open(&path).unwrap();
        f.index_all();
        assert_eq!(f.line_count(), 10_000);
        assert_eq!(f.line(0).unwrap(), "satır 0");
        assert_eq!(f.line(9_999).unwrap(), "satır 9999");
        assert_eq!(f.encoding_name(), "UTF-8");
        assert_eq!(f.path(), path.as_path());
        assert!(!f.is_empty());
    }

    #[test]
    fn line_index_utf16() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("lines16.txt");
        std::fs::write(&path, utf16le_bom("bir\niki\nüç")).unwrap();
        let f = TextFile::open(&path).unwrap();
        f.index_all();
        assert_eq!(f.line_count(), 3);
        assert_eq!(f.line(2).unwrap(), "üç");
    }

    #[test]
    fn a_chunk_boundary_in_the_middle_of_a_file_keeps_the_index() {
        // more than one 4 MiB chunk: lines crossing the boundary are still found
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("big.txt");
        let line = format!("{}\n", "x".repeat(1023));
        let body = line.repeat(9_000);
        std::fs::write(&path, body.as_bytes()).unwrap();
        let f = TextFile::open(&path).unwrap();
        assert!(!f.is_indexed());
        assert!(f.index_chunk());
        assert!(f.line_count() >= 4_096, "{}", f.line_count());
        f.index_all();
        assert_eq!(f.line_count(), 9_000);
        assert_eq!(f.line(8_999).unwrap().len(), 1023);
    }
}
