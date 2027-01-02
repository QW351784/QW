//! Pure parts of the hex viewer: row text (offset, 16 bytes in two groups of eight, printable ASCII) and detection of raw H.264/H.265 streams.
//!
//! Ported from RustyFiles `rf-app/src/look/viewers/hex.rs` (MIT). File reading, GPUI rendering and the info-card platform probe stay in the app.

#![forbid(unsafe_code)]

use std::fmt::Write as _;

/// How much of a file the hex viewer shows, in bytes.
pub const SHOW_MAX: usize = 256 << 10;
/// Bytes shown per row.
pub const ROW: usize = 16;
/// Extensions the info card describes better than a hex dump.
pub const INFO_CARD: &[&str] = &[
    "exe", "dll", "sys", "ocx", "cpl", "scr", "drv", "efi", "mui", "ax", "cer", "crt", "der", "pem",
];

/// One row: `"00000010"` offset, the bytes in two groups of eight, their printable ASCII (non-printable bytes become `·`).
#[must_use]
pub fn row_text(bytes: &[u8], row: usize) -> (String, String, String) {
    let start = row.saturating_mul(ROW);
    let chunk = &bytes[start.min(bytes.len())..(start + ROW).min(bytes.len())];
    let mut hex = String::with_capacity(ROW * 3);
    for i in 0..ROW {
        if i > 0 {
            hex.push(' ');
            if i == 8 {
                hex.push(' ');
            }
        }
        match chunk.get(i) {
            Some(b) => {
                let _ = write!(hex, "{b:02X}");
            }
            None => hex.push_str("  "),
        }
    }
    hex.truncate(hex.trim_end().len());
    let mut ascii = String::with_capacity(chunk.len());
    ascii.extend(chunk.iter().map(|&b| {
        if (0x20..0x7f).contains(&b) {
            b as char
        } else {
            '·'
        }
    }));
    (format!("{start:08X}"), hex, ascii)
}

/// Whether `head` looks like text rather than binary data.
fn looks_like_text(head: &[u8]) -> bool {
    if head.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return true;
    }
    if head.starts_with(&[0xFF, 0xFE]) || head.starts_with(&[0xFE, 0xFF]) {
        return true;
    }
    let sample = &head[..head.len().min(1024)];
    let control = sample
        .iter()
        .filter(|&&b| b < 0x09 || (0x0E..0x20).contains(&b) || b == 0x7F)
        .count();
    control * 20 <= sample.len()
}

/// Whether the hex viewer should open a file: a non-empty binary that is not an info-card extension, an ELF file or an app package.
pub fn handles(is_file: bool, head: &[u8], ext: &str, app_package: bool) -> bool {
    is_file
        && !head.is_empty()
        && !looks_like_text(head)
        && !INFO_CARD.contains(&ext)
        && !app_package
        && !head.starts_with(b"\x7fELF")
}

/// Whether `bytes` are a raw H.264 or H.265 Annex B stream with no container.
///
/// It must begin with a start code; the codec comes from a parameter set or an access unit delimiter anywhere in `bytes`, so streams that start with a
/// slice are still recognised when their parameter sets appear later.
#[must_use]
pub fn raw_video_stream(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0, 0, 0, 1, n, ..] | [0, 0, 1, n, ..] if n & 0x80 == 0 => {}
        _ => return None,
    }
    let nals = || {
        bytes
            .windows(3)
            .enumerate()
            .filter(|(_, w)| *w == [0, 0, 1])
            .map(|(i, _)| (bytes.get(i + 3).copied(), bytes.get(i + 4).copied()))
    };
    if nals().any(|(n, n2)| {
        matches!((n, n2), (Some(n), Some(n2)) if n & 0x81 == 0 && matches!((n >> 1) & 0x3F, 32..=35) && n2 & 7 != 0)
    }) {
        return Some("H.265");
    }
    if nals().any(|(n, _)| n.is_some_and(|n| n & 0x80 == 0 && matches!(n & 0x1F, 7..=9))) {
        return Some("H.264");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_have_offset_hex_and_ascii() {
        let data: Vec<u8> = (0u8..20).chain(b"Hi!".iter().copied()).collect();
        let (off, hex, ascii) = row_text(&data, 0);
        assert_eq!(off, "00000000");
        assert_eq!(hex, "00 01 02 03 04 05 06 07  08 09 0A 0B 0C 0D 0E 0F");
        assert_eq!(ascii.chars().count(), 16);
        let (off, hex, ascii) = row_text(&data, 1);
        assert_eq!(off, "00000010");
        assert_eq!(hex, "10 11 12 13 48 69 21");
        assert_eq!(ascii, "····Hi!");
        assert_eq!(row_text(&data, 99).0, "00000630");
    }

    #[test]
    fn a_raw_video_stream_is_told_by_its_first_bytes() {
        assert_eq!(
            raw_video_stream(&[0, 0, 0, 1, 0x40, 0x01, 0x0C]),
            Some("H.265")
        );
        assert_eq!(
            raw_video_stream(&[0, 0, 0, 1, 0x67, 0x64, 0x00]),
            Some("H.264")
        );
        assert_eq!(raw_video_stream(&[0, 0, 1, 0x09, 0xF0]), Some("H.264"));
        assert_eq!(raw_video_stream(b"PK\x03\x04 a zip"), None);
        assert_eq!(raw_video_stream(&[0, 0, 0, 1, 0x80]), None);
        assert_eq!(raw_video_stream(&[]), None);
    }

    #[test]
    fn a_stream_that_starts_with_a_slice_is_told_by_its_later_parameter_sets() {
        let mut h264 = vec![0, 0, 0, 1, 0x61, 0xe0, 0x40, 0x00, 0x58];
        h264.extend(std::iter::repeat_n(0x55, 1000));
        h264.extend([0, 0, 0, 1, 0x67, 0x64, 0x00, 0x1f, 0, 0, 1, 0x68, 0xee]);
        assert_eq!(raw_video_stream(&h264), Some("H.264"));
        let mut h265 = vec![0, 0, 0, 1, 0x02, 0x01, 0xd0];
        h265.extend(std::iter::repeat_n(0x55, 500));
        h265.extend([0, 0, 1, 0x28, 0x01, 0xaf, 0, 0, 0, 1, 0x40, 0x01, 0x0c]);
        assert_eq!(raw_video_stream(&h265), Some("H.265"));
        let mut slices = vec![0, 0, 0, 1, 0x61, 0xe0];
        slices.extend(std::iter::repeat_n(0x55, 100));
        slices.extend([0, 0, 1, 0x41, 0x9a]);
        assert_eq!(raw_video_stream(&slices), None);
    }

    #[test]
    fn info_card_extensions_and_elf_are_left_to_other_viewers() {
        assert!(handles(true, b"\x00\x01", "bin", false));
        assert!(!handles(false, b"\x00\x01", "bin", false));
        assert!(!handles(true, b"", "bin", false));
        assert!(!handles(true, b"\x00\x01", "exe", false));
        assert!(!handles(true, b"\x00\x01", "bin", true));
        assert!(!handles(true, &[0xEF, 0xBB, 0xBF, 0x41], "bin", false));
        assert!(!handles(true, b"\x7fELF\x02", "bin", false));
        assert!(!handles(true, b"plain text", "bin", false));
    }
}
