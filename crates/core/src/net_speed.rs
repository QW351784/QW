//! The speed beside the dock's network symbol: what is received and sent a second, in two short
//! lines, plus the tooltip naming both directions. Below a kilobyte the line says "0 KB/s" so an
//! idle network does not change width every second.
//!
//! Ported from RustyFiles `rf-app/src/dock/net_speed.rs` (MIT). Rate sampling, drawing and dock
//! button layout stay in the app.

#![forbid(unsafe_code)]

use crate::format::format_size_base;

/// One kilobyte in bytes.
pub const KB: u64 = 1024;

/// The two speed lines as the island writes them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Texts {
    /// Download line, e.g. `5.0 MB/s`.
    pub down: String,
    /// Upload line, e.g. `0 KB/s`.
    pub up: String,
}

impl Texts {
    /// Formats a download/upload byte rate.
    #[must_use]
    pub fn of(down: u64, up: u64) -> Self {
        Self {
            down: text(down),
            up: text(up),
        }
    }

    /// The speed in words, for the tooltip.
    #[must_use]
    pub fn tip(&self, zh: bool) -> String {
        if zh {
            format!("下载 {}，上传 {}", self.down, self.up)
        } else {
            format!("Download {}, upload {}", self.down, self.up)
        }
    }
}

/// A speed in QW's size formatting with `/s`, and `0 KB/s` below a kilobyte: `512 B/s` is wider
/// than any other speed, and an idle network is never quite silent, so the line would change
/// every second.
#[must_use]
pub fn text(bytes: u64) -> String {
    let shown = format!("{}/s", format_size_base(bytes.max(KB), false));
    if bytes < KB
        && let Some((_, unit)) = shown.split_once(' ')
    {
        return format!("0 {unit}");
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::{KB, Texts, text};

    #[test]
    fn a_speed_below_a_kilobyte_is_nought_and_others_are_in_the_apps_sizes() {
        for idle in [0, 1, 512, KB - 1] {
            assert!(text(idle).starts_with("0 "), "{}", text(idle));
        }
        assert_eq!(text(0), "0 KB/s");
        assert!(text(KB).starts_with('1'), "{}", text(KB));
        assert!(text(KB).contains("KB/s"), "{}", text(KB));
        assert!(text(340 * KB).starts_with("34"), "{}", text(340 * KB));
        assert!(text(0).contains('/'), "a speed, not a size: {}", text(0));
    }

    #[test]
    fn no_speed_is_longer_than_the_one_the_button_is_measured_for() {
        let widest = text(1000 * KB).chars().count();
        assert_eq!(widest, "1000 KB/s".len());
        for bytes in (0..40).flat_map(|p| [1u64 << p, (1 << p) * 10 - 1, (1 << p) * 1000 - 1]) {
            assert!(
                text(bytes).chars().count() <= widest,
                "{}: {}",
                bytes,
                text(bytes)
            );
        }
    }

    #[test]
    fn the_tooltip_names_both_directions_in_both_languages() {
        let t = Texts::of(5 * KB * KB, 0);
        assert_eq!(t.down, "5.0 MB/s");
        assert_eq!(t.up, "0 KB/s");
        assert_eq!(t.tip(false), "Download 5.0 MB/s, upload 0 KB/s");
        assert_eq!(t.tip(true), "下载 5.0 MB/s，上传 0 KB/s");
    }
}
