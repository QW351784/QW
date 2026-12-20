//! DirectLook preview detection: which kind of preview a file gets, whether it is safe to load at
//! all, and how text is encoded. The decision is made from the extension and the first bytes
//! (magic numbers) — no content parsing, no loading of the whole file.
//!
//! Archives are not previewed here (they open in the archive panel), executables and unknown
//! binary data are refused, and files over [`MAX_PREVIEW_BYTES`] are refused so a huge file can
//! never be pulled into memory by mistake.

use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

/// Largest file the previewer loads whole.
pub const MAX_PREVIEW_BYTES: u64 = 128 * 1024 * 1024;

/// How many leading bytes are looked at.
const SNIFF: usize = 64;

/// What kind of preview a file can have.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PreviewKind {
    /// Plain text (code, logs, config, markdown, ...).
    Text,
    /// PNG, JPEG, GIF, BMP, WebP, AVIF, ICO.
    Image,
    /// MP3, FLAC, WAV, OGG, M4A, ...
    Audio,
    /// MP4, MKV, WebM, MOV, AVI, ...
    Video,
    /// PDF.
    Pdf,
}

/// Encoding of a text preview, from the byte order mark or a UTF-8 check of the first bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextEncoding {
    /// UTF-8 without a byte order mark.
    Utf8,
    /// UTF-8 with a byte order mark.
    Utf8Bom,
    /// UTF-16 little endian (with BOM).
    Utf16Le,
    /// UTF-16 big endian (with BOM).
    Utf16Be,
    /// Not valid UTF-8 and no BOM: read byte-wise (Windows-1252 / Latin-1).
    Legacy,
}

/// Why a file is not previewed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefuseReason {
    /// Bigger than [`MAX_PREVIEW_BYTES`].
    TooLarge,
    /// Executable or script that runs when opened.
    Executable,
    /// An archive; the archive panel handles it.
    Archive,
    /// Unknown binary data.
    Binary,
}

/// What the previewer should do with a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreviewPlan {
    /// Load and show, using the encoding when the kind is [`PreviewKind::Text`].
    Show {
        /// Kind of preview.
        kind: PreviewKind,
        /// Text encoding, when `kind` is [`PreviewKind::Text`].
        encoding: Option<TextEncoding>,
    },
    /// Don't load it.
    Refuse(RefuseReason),
}

impl PreviewPlan {
    /// Whether the plan loads a preview.
    pub fn is_shown(&self) -> bool {
        matches!(self, Self::Show { .. })
    }

    /// The kind, when shown.
    pub fn kind(&self) -> Option<PreviewKind> {
        match self {
            Self::Show { kind, .. } => Some(*kind),
            Self::Refuse(_) => None,
        }
    }
}

const EXECUTABLE_EXT: &[&str] = &[
    "exe", "com", "dll", "sys", "msi", "scr", "bat", "cmd", "ps1", "psm1", "vbs", "vbe", "js",
    "jse", "wsf", "wsh", "cpl", "lnk", "reg", "jar", "appx", "msix", "sh", "bash", "zsh", "run",
];

const ARCHIVE_EXT: &[&str] = &[
    "zip", "7z", "rar", "tar", "gz", "tgz", "xz", "bz2", "zst", "lz4", "cab", "iso", "img", "wim",
    "esd", "dmg", "deb", "rpm",
];

const TEXT_EXT: &[&str] = &[
    "txt",
    "md",
    "markdown",
    "rst",
    "log",
    "json",
    "jsonc",
    "toml",
    "yaml",
    "yml",
    "xml",
    "ini",
    "cfg",
    "conf",
    "env",
    "csv",
    "tsv",
    "rs",
    "c",
    "h",
    "cc",
    "cpp",
    "hpp",
    "cxx",
    "py",
    "pyi",
    "js",
    "mjs",
    "cjs",
    "ts",
    "tsx",
    "jsx",
    "html",
    "htm",
    "css",
    "scss",
    "less",
    "sh",
    "bat",
    "cmd",
    "ps1",
    "sql",
    "lua",
    "go",
    "java",
    "kt",
    "swift",
    "rb",
    "php",
    "pl",
    "r",
    "dart",
    "gradle",
    "cmake",
    "makefile",
    "dockerfile",
    "gitignore",
    "editorconfig",
    "csv",
    "srt",
    "vtt",
    "svg",
];

/// Lowers the extension of `name` into a fixed buffer-free owned string; empty when there is
/// none.
fn extension(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    match base.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() => ext.to_ascii_lowercase(),
        _ => String::new(),
    }
}

/// The preview plan for a file name and its first bytes (`head` may be shorter than the file).
pub fn plan_for(name: &str, head: &[u8], size: u64) -> PreviewPlan {
    if size > MAX_PREVIEW_BYTES {
        return PreviewPlan::Refuse(RefuseReason::TooLarge);
    }
    let ext = extension(name);

    // strong signatures first, whatever the extension claims
    if let Some(kind) = magic_kind(head) {
        return match kind {
            Magic::Kind(kind) => PreviewPlan::Show {
                kind,
                encoding: None,
            },
            Magic::Archive => PreviewPlan::Refuse(RefuseReason::Archive),
            Magic::Executable => PreviewPlan::Refuse(RefuseReason::Executable),
            Magic::Text => text_plan(head),
        };
    }
    if EXECUTABLE_EXT.contains(&ext.as_str()) {
        return PreviewPlan::Refuse(RefuseReason::Executable);
    }
    if ARCHIVE_EXT.contains(&ext.as_str()) {
        return PreviewPlan::Refuse(RefuseReason::Archive);
    }
    if let Some(kind) = extension_kind(&ext) {
        return PreviewPlan::Show {
            kind,
            encoding: None,
        };
    }
    if TEXT_EXT.contains(&ext.as_str()) {
        return text_plan(head);
    }
    // no useful extension: text if it looks like text, binary otherwise
    if looks_textual(head) {
        text_plan(head)
    } else {
        PreviewPlan::Refuse(RefuseReason::Binary)
    }
}

/// Detects the preview plan of `path`: metadata (size guard) and the first bytes.
pub fn plan(path: &Path) -> io::Result<PreviewPlan> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    if size > MAX_PREVIEW_BYTES {
        return Ok(PreviewPlan::Refuse(RefuseReason::TooLarge));
    }
    let mut head = vec![0u8; SNIFF];
    let n = file.read(&mut head)?;
    head.truncate(n);
    let name = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    Ok(plan_for(&name, &head, size))
}

enum Magic {
    Kind(PreviewKind),
    Archive,
    Executable,
    Text,
}

fn magic_kind(head: &[u8]) -> Option<Magic> {
    use Magic::{Archive, Executable, Kind};
    let starts = |sig: &[u8]| head.starts_with(sig);
    if starts(b"%PDF-") {
        return Some(Kind(PreviewKind::Pdf));
    }
    if starts(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) || starts(&[0xFF, 0xD8, 0xFF]) {
        return Some(Kind(PreviewKind::Image));
    }
    if starts(b"GIF87a") || starts(b"GIF89a") || starts(b"BM") {
        return Some(Kind(PreviewKind::Image));
    }
    if starts(b"RIFF") && head.get(8..12) == Some(&b"WEBP"[..]) {
        return Some(Kind(PreviewKind::Image));
    }
    if starts(b"RIFF") && head.get(8..12) == Some(&b"WAVE"[..]) {
        return Some(Kind(PreviewKind::Audio));
    }
    if starts(b"RIFF") && head.get(8..12) == Some(&b"AVI "[..]) {
        return Some(Kind(PreviewKind::Video));
    }
    if head.get(4..8) == Some(&b"ftyp"[..]) {
        let brand = head.get(8..12).unwrap_or_default();
        return Some(match brand {
            b"avif" | b"avis" | b"heic" | b"heix" | b"mif1" | b"msf1" => Kind(PreviewKind::Image),
            _ => Kind(PreviewKind::Video),
        });
    }
    if starts(&[0x1A, 0x45, 0xDF, 0xA3]) {
        return Some(Kind(PreviewKind::Video));
    }
    if starts(b"fLaC") || starts(b"OggS") || starts(b"ID3") || starts(&[0xFF, 0xFB]) {
        return Some(Kind(PreviewKind::Audio));
    }
    if starts(b"PK\x03\x04")
        || starts(b"PK\x05\x06")
        || starts(&[0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C])
        || starts(b"Rar!\x1A\x07")
        || starts(&[0x1F, 0x8B])
        || starts(b"7z\xBC\xAF")
    {
        return Some(Archive);
    }
    if starts(b"\x7FELF") {
        return Some(Executable);
    }
    if starts(&[0xEF, 0xBB, 0xBF]) || starts(&[0xFF, 0xFE]) || starts(&[0xFE, 0xFF]) {
        return Some(Magic::Text);
    }
    None
}

fn extension_kind(ext: &str) -> Option<PreviewKind> {
    Some(match ext {
        "png" | "jpg" | "jpeg" | "jpe" | "jfif" | "gif" | "bmp" | "webp" | "avif" | "ico"
        | "tif" | "tiff" | "jxl" => PreviewKind::Image,
        "mp3" | "flac" | "wav" | "ogg" | "oga" | "opus" | "m4a" | "aac" | "wma" | "aiff" => {
            PreviewKind::Audio
        }
        "mp4" | "m4v" | "mkv" | "webm" | "mov" | "avi" | "wmv" | "flv" | "mpg" | "mpeg" | "ts"
        | "3gp" => PreviewKind::Video,
        "pdf" => PreviewKind::Pdf,
        _ => return None,
    })
}

fn text_plan(head: &[u8]) -> PreviewPlan {
    PreviewPlan::Show {
        kind: PreviewKind::Text,
        encoding: Some(detect_encoding(head)),
    }
}

/// Encoding of a text file from its first bytes.
pub fn detect_encoding(head: &[u8]) -> TextEncoding {
    if head.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return TextEncoding::Utf8Bom;
    }
    if head.starts_with(&[0xFF, 0xFE]) {
        return TextEncoding::Utf16Le;
    }
    if head.starts_with(&[0xFE, 0xFF]) {
        return TextEncoding::Utf16Be;
    }
    match std::str::from_utf8(head) {
        Ok(_) => TextEncoding::Utf8,
        // a multi-byte character cut at the end of the sniff buffer is still valid UTF-8
        Err(e) if e.error_len().is_none() => TextEncoding::Utf8,
        Err(_) => TextEncoding::Legacy,
    }
}

/// Whether the bytes look like text: no NUL, no other control characters (tab, newline, return,
/// form feed and escape are fine), and at least one printable byte.
fn looks_textual(head: &[u8]) -> bool {
    if head.is_empty() {
        return true;
    }
    let mut printable = 0usize;
    for &b in head {
        if b == 0 {
            return false;
        }
        if b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r' | 0x0C | 0x1B) {
            return false;
        }
        if b >= 0x20 {
            printable += 1;
        }
    }
    printable > 0
}

/// Where a preview is scrolled and how far it is zoomed; kept per open preview.
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewState {
    /// The file being previewed.
    pub path: PathBuf,
    /// Zoom factor, 0.1..=10.
    pub zoom: f32,
    /// First visible row (text) or pixel (documents), clamped at zero.
    pub scroll: u64,
}

/// Smallest zoom.
pub const MIN_ZOOM: f32 = 0.1;
/// Largest zoom.
pub const MAX_ZOOM: f32 = 10.0;

impl PreviewState {
    /// A fresh preview of `path`: 100% zoom, at the top.
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            zoom: 1.0,
            scroll: 0,
        }
    }

    /// Sets the zoom, clamped to [`MIN_ZOOM`]..=[`MAX_ZOOM`]; NaN is ignored.
    pub fn set_zoom(&mut self, zoom: f32) {
        if zoom.is_nan() {
            return;
        }
        self.zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
    }

    /// Scrolls by `delta` (negative scrolls up), never above the top.
    pub fn scroll_by(&mut self, delta: i64) {
        self.scroll = self.scroll.saturating_add_signed(delta);
    }

    /// Points the same state at another file without losing nothing of the new file.
    pub fn reset_for(&mut self, path: PathBuf) {
        self.path = path;
        self.zoom = 1.0;
        self.scroll = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn show(name: &str, head: &[u8]) -> PreviewPlan {
        plan_for(name, head, head.len() as u64)
    }

    #[test]
    fn magic_numbers_win_over_extensions() {
        assert_eq!(
            show(
                "picture.dat",
                &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]
            ),
            PreviewPlan::Show {
                kind: PreviewKind::Image,
                encoding: None
            }
        );
        assert_eq!(show("doc", b"%PDF-1.7").kind(), Some(PreviewKind::Pdf));
        let webp = b"RIFF\x10\x00\x00\x00WEBPVP8 ";
        assert_eq!(show("x.bin", webp).kind(), Some(PreviewKind::Image));
        let flac = b"fLaC\x00\x00";
        assert_eq!(show("x", flac).kind(), Some(PreviewKind::Audio));
        let mut mp4 = vec![0u8, 0, 0, 0x18];
        mp4.extend_from_slice(b"ftypisom");
        assert_eq!(show("clip", &mp4).kind(), Some(PreviewKind::Video));
        let mut avif = vec![0u8, 0, 0, 0x18];
        avif.extend_from_slice(b"ftypavif");
        assert_eq!(show("pic", &avif).kind(), Some(PreviewKind::Image));
        assert_eq!(
            show("data.txt", b"PK\x03\x04rest"),
            PreviewPlan::Refuse(RefuseReason::Archive)
        );
        assert_eq!(
            show("readme.txt", b"\x7FELF..."),
            PreviewPlan::Refuse(RefuseReason::Executable)
        );
    }

    #[test]
    fn extensions_cover_the_common_kinds() {
        assert_eq!(
            show("a.mp4", b"\x00\x00\x00\x00").kind(),
            Some(PreviewKind::Video)
        );
        assert_eq!(show("a.flac", b"....").kind(), Some(PreviewKind::Audio));
        assert_eq!(show("a.webp", b"....").kind(), Some(PreviewKind::Image));
        assert_eq!(show("a.avif", b"....").kind(), Some(PreviewKind::Image));
        assert_eq!(show("notes.md", b"# hi").kind(), Some(PreviewKind::Text));
        assert_eq!(
            show("main.rs", b"fn main() {}").kind(),
            Some(PreviewKind::Text)
        );
        assert_eq!(
            show("setup.exe", b"MZ\x90\x00"),
            PreviewPlan::Refuse(RefuseReason::Executable)
        );
        assert_eq!(
            show("run.bat", b"@echo off"),
            PreviewPlan::Refuse(RefuseReason::Executable)
        );
        assert_eq!(
            show("bundle.zip", b"PK\x03\x04"),
            PreviewPlan::Refuse(RefuseReason::Archive)
        );
        assert_eq!(
            show("blob.bin", &[0x00, 0x01, 0x02, 0x03]),
            PreviewPlan::Refuse(RefuseReason::Binary)
        );
        assert_eq!(
            show("noext", b"just some text\n"),
            PreviewPlan::Show {
                kind: PreviewKind::Text,
                encoding: Some(TextEncoding::Utf8)
            }
        );
    }

    #[test]
    fn text_encodings_are_recognised() {
        assert_eq!(detect_encoding(b"plain ascii"), TextEncoding::Utf8);
        assert_eq!(
            detect_encoding("héllo wörld".as_bytes()),
            TextEncoding::Utf8
        );
        // a multibyte character cut at the end of the sniff window is still UTF-8
        let cut = b"abc\xC3";
        assert_eq!(detect_encoding(cut), TextEncoding::Utf8);
        assert_eq!(
            detect_encoding(&[0xEF, 0xBB, 0xBF, b'a']),
            TextEncoding::Utf8Bom
        );
        assert_eq!(
            detect_encoding(&[0xFF, 0xFE, b'a', 0]),
            TextEncoding::Utf16Le
        );
        assert_eq!(
            detect_encoding(&[0xFE, 0xFF, 0, b'a']),
            TextEncoding::Utf16Be
        );
        assert_eq!(detect_encoding(&[0xC3, 0x28]), TextEncoding::Legacy);
        let bom_plan = show("x.txt", &[0xFF, 0xFE, b'a', 0]);
        assert_eq!(
            bom_plan,
            PreviewPlan::Show {
                kind: PreviewKind::Text,
                encoding: Some(TextEncoding::Utf16Le)
            }
        );
    }

    #[test]
    fn large_files_are_refused_before_reading() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let big = tmp.path().join("big.txt");
        let f = File::create(&big).expect("create");
        f.set_len(MAX_PREVIEW_BYTES + 1).expect("sparse");
        assert_eq!(
            plan(&big).expect("plan"),
            PreviewPlan::Refuse(RefuseReason::TooLarge)
        );
        let small = tmp.path().join("small.md");
        fs::write(&small, b"# title").expect("write");
        let plan = plan(&small).expect("plan");
        assert_eq!(plan.kind(), Some(PreviewKind::Text));
        assert!(plan.is_shown());
        assert_eq!(plan, show("small.md", b"# title"));
    }

    #[test]
    fn preview_state_clamps_zoom_and_scroll() {
        let mut state = PreviewState::new(PathBuf::from("/a.txt"));
        assert_eq!(state.zoom, 1.0);
        state.set_zoom(0.01);
        assert_eq!(state.zoom, MIN_ZOOM);
        state.set_zoom(99.0);
        assert_eq!(state.zoom, MAX_ZOOM);
        state.set_zoom(f32::NAN);
        assert_eq!(state.zoom, MAX_ZOOM);
        state.scroll_by(10);
        assert_eq!(state.scroll, 10);
        state.scroll_by(-50);
        assert_eq!(state.scroll, 0);
        state.set_zoom(2.0);
        state.reset_for(PathBuf::from("/b.txt"));
        assert_eq!(state.path, PathBuf::from("/b.txt"));
        assert_eq!(state.zoom, 1.0);
        assert_eq!(state.scroll, 0);
    }
}
