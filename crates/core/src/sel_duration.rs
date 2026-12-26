//! Pure part of the combined media duration shown in the status bar when video/audio files are
//! selected.
//!
//! Ported from RustyFiles `rf-app/src/folder_view/sel_duration.rs` (MIT). The GPUI task, the
//! Windows Shell property source and the shared property cache stay in the app; this module keeps
//! the media-extension rules, HDD/SSD worker planning, selection fingerprint, duration formatting
//! and the result value.

#![forbid(unsafe_code)]

use std::collections::HashSet;
use std::hash::BuildHasher;
use std::sync::Arc;
use std::time::Duration;

/// Property name whose value is the media duration.
pub const DURATION_PROP: &str = "System.Media.Duration";
/// Timeout for one Windows Shell property read.
pub const READ_LIMIT: Duration = Duration::from_secs(2);
/// Debounce before an uncached selection is read.
pub const DEBOUNCE_MS: u64 = 30;
/// Status-bar progress cadence during the Windows Shell fallback.
pub const PROGRESS_PING_MS: u64 = 200;
/// Status-bar progress cadence during header scanning.
pub const LIVE_PING_MS: u64 = 120;
/// Cap on uncached files probed by the header reader.
pub const MAX_FAST_PROBE: usize = 2000;
/// Cap on files that miss the header reader and fall back to Windows Shell properties.
pub const MAX_SHELL_FALLBACK: usize = 500;
/// Maximum parallel workers for header reads on non-spinning drives.
pub const MAX_FAST_WORKERS: usize = 8;

/// Combined media duration of the selected video/audio files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectionDuration {
    /// Sum of known durations in Windows 100-ns ticks.
    pub total_100ns: u64,
    /// Number of selected media files that contributed a positive duration.
    pub counted: usize,
    /// Total eligible local media files in the selection.
    pub total_media: usize,
    /// Whether uncached files are still being read in the background.
    pub loading: bool,
}

/// Whether `ext` (without the dot) is a video or audio container whose duration Windows reports.
/// Excludes NLE projects, MIDI, images and documents.
pub fn is_media_ext(ext: &str) -> bool {
    const EXTS: &[&str] = &[
        // Video containers
        "mp4", "m4v", "mkv", "mov", "avi", "wmv", "webm", "mts", "m2ts", "ts", "mpg", "mpeg", "3gp",
        "3g2", "flv", "asf", "vob", "ogv", "mxf", // Audio containers
        "mp3", "flac", "m4a", "aac", "ogg", "oga", "opus", "wav", "wma", "aiff", "aif", "ape",
        "alac", "mka", "wv",
    ];
    EXTS.iter().any(|e| ext.eq_ignore_ascii_case(e))
}

/// Whether the path's extension is an ISO BMFF or Matroska container the header reader handles.
pub fn has_fast_header_ext(path: &std::path::Path) -> bool {
    const FAST_EXTS: &[&str] = &[
        "mp4", "m4v", "mov", "m4a", "3gp", "3g2", "mkv", "webm", "mka",
    ];
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| FAST_EXTS.iter().any(|e| ext.eq_ignore_ascii_case(e)))
}

/// Header-reader worker count: spinning HDDs use one sequential thread to avoid seek thrashing;
/// SSDs/NVMe fan out up to [`MAX_FAST_WORKERS`], capped by core count.
pub fn fast_worker_count(eligible_len: usize, spinning: bool, available_cores: usize) -> usize {
    if eligible_len <= 2 || spinning {
        1
    } else {
        eligible_len
            .min(MAX_FAST_WORKERS)
            .min(available_cores)
            .max(1)
    }
}

/// The snapshot key for one selection: everything that changes what the duration result means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectionKey {
    /// Folder view generation.
    pub generation: u64,
    /// Listing generation.
    pub entries_gen: u64,
    /// Number of selected items.
    pub count: usize,
    /// XOR of mixed item indices.
    pub xor_hash: u64,
    /// Wrapping sum of mixed item indices.
    pub sum_hash: u64,
    /// Whether the selection came from a marquee drag.
    pub marquee: bool,
}

fn mix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

/// Fingerprints a selection without storing its indices.
pub fn selection_key<S: BuildHasher>(
    generation: u64,
    entries_gen: u64,
    selected: &HashSet<u32, S>,
    marquee: bool,
) -> SelectionKey {
    let mut xor_hash = 0u64;
    let mut sum_hash = 0u64;
    for &i in selected {
        let h = mix64(u64::from(i));
        xor_hash ^= h;
        sum_hash = sum_hash.wrapping_add(h);
    }
    SelectionKey {
        generation,
        entries_gen,
        count: selected.len(),
        xor_hash,
        sum_hash,
        marquee,
    }
}

/// Positive duration ticks from a property value, or `None` for empty/negative/non-integer values.
pub fn ticks_of(value: i64) -> Option<u64> {
    (value > 0).then_some(value as u64)
}

/// Formats 100-ns ticks as `"HH:MM:SS"`, matching Windows' `System.Media.Duration` text.
pub fn hms_text(ticks: u64) -> Arc<str> {
    let secs = ticks / 10_000_000;
    Arc::from(format!(
        "{:02}:{:02}:{:02}",
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    ))
}

#[cfg(test)]
mod tests {
    use super::{
        MAX_FAST_WORKERS, SelectionKey, fast_worker_count, has_fast_header_ext, hms_text,
        is_media_ext, selection_key, ticks_of,
    };
    use std::collections::HashSet;
    use std::path::Path;

    #[test]
    fn media_extensions_ignore_case_and_exclude_projects() {
        assert!(is_media_ext("MP4") && is_media_ext("mkv") && is_media_ext("mp3"));
        assert!(!is_media_ext("prproj") && !is_media_ext("mid") && !is_media_ext("png"));
        assert!(has_fast_header_ext(Path::new("clip.MOV")));
        assert!(!has_fast_header_ext(Path::new("clip.avi")));
    }

    #[test]
    fn fast_worker_count_uses_one_thread_on_hdd_and_parallel_on_ssd() {
        assert_eq!(fast_worker_count(1122, true, 16), 1);
        assert_eq!(fast_worker_count(50, true, 8), 1);
        assert_eq!(fast_worker_count(1122, false, 16), MAX_FAST_WORKERS);
        assert_eq!(fast_worker_count(50, false, 4), 4);
        assert_eq!(fast_worker_count(2, false, 16), 1);
        assert_eq!(fast_worker_count(4, false, 16), 4);
    }

    #[test]
    fn selection_key_ignores_insertion_order_and_tracks_every_part() {
        let a: HashSet<u32> = [3, 1, 9].into_iter().collect();
        let b: HashSet<u32> = [9, 3, 1].into_iter().collect();
        let k = selection_key(2, 5, &a, false);
        assert_eq!(k, selection_key(2, 5, &b, false));
        assert_ne!(k, selection_key(3, 5, &a, false));
        assert_ne!(k, selection_key(2, 6, &a, false));
        assert_ne!(k, selection_key(2, 5, &HashSet::from([1, 3]), false));
        assert_ne!(k, selection_key(2, 5, &a, true));
        assert_eq!(
            k,
            SelectionKey {
                generation: 2,
                entries_gen: 5,
                count: 3,
                xor_hash: k.xor_hash,
                sum_hash: k.sum_hash,
                marquee: false,
            }
        );
    }

    #[test]
    fn ticks_and_hms_match_windows_display_text() {
        assert_eq!(ticks_of(0), None);
        assert_eq!(ticks_of(-1), None);
        assert_eq!(ticks_of(50_000_000), Some(50_000_000));
        assert_eq!(&*hms_text(0), "00:00:00");
        assert_eq!(&*hms_text(50_000_000), "00:00:05");
        assert_eq!(&*hms_text(3_765 * 10_000_000), "01:02:45");
    }
}
