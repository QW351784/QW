//! Whether the first window opens on the CPU renderer first ("fast start"), decided per machine.
//!
//! A discrete card's graphics device takes about a hundred milliseconds to make while the software
//! rasterizer's takes about one; with fast start the window opens on software and the card takes
//! over a moment later. It pays only where the card's device is slow, so the time the device took
//! is remembered between starts and fast start is asked for when that was [`SLOW_DEVICE_MS`] or
//! more. A machine's first start opens on the card.
//!
//! Ported from RustyFiles `rf-app/src/fast_start.rs` (MIT). Reading/writing the measurement file,
//! setting the env var and the GPUI platform call stay in the app.

#![forbid(unsafe_code)]

/// A device that took this long to make is worth not waiting for.
pub const SLOW_DEVICE_MS: u32 = 60;

/// Whether to ask for the fast start, for what is remembered of this machine's device (`None`: nothing yet).
#[must_use]
pub fn wanted(last_device_ms: Option<u32>) -> bool {
    last_device_ms.is_some_and(|ms| ms >= SLOW_DEVICE_MS)
}

/// What the remembered file says: a number of milliseconds between 1 and 60 seconds, and nothing else.
#[must_use]
pub fn parse(text: &str) -> Option<u32> {
    text.trim()
        .parse::<u32>()
        .ok()
        .filter(|ms| (1..=60_000).contains(ms))
}

/// Whether a new measurement is worth writing: there was none, or it differs by more than a fifth
/// (the device's time varies by a few ms from start to start; the file is not written at every start).
#[must_use]
pub fn worth_writing(remembered: Option<u32>, now: u32) -> bool {
    remembered.is_none_or(|old| now.abs_diff(old) * 5 > old.max(1))
}

/// The app's decision before creating the platform: an explicit `FAST_START=1|0` environment
/// value decides when set; otherwise only the file manager's main window asks, and only when the
/// remembered device was slow. Other processes (dock, preview, pickers) always open on the card.
#[must_use]
pub fn asked(main_window: bool, remembered: Option<u32>, env: Option<&str>) -> bool {
    match env.map(str::trim) {
        Some("1") => true,
        Some("0") => false,
        _ => main_window && wanted(remembered),
    }
}

#[cfg(test)]
mod tests {
    use super::{asked, parse, wanted, worth_writing};

    #[test]
    fn the_fast_start_is_asked_for_where_the_device_is_slow_to_make() {
        assert!(
            !wanted(None),
            "a machine's first start: nothing is known, it opens on the card"
        );
        assert!(
            !wanted(Some(8)) && !wanted(Some(59)),
            "a device made in a few ms is waited for"
        );
        assert!(wanted(Some(60)) && wanted(Some(110)) && wanted(Some(400)));
    }

    #[test]
    fn the_file_is_a_number_of_milliseconds_or_nothing() {
        assert_eq!(
            (parse("110"), parse(" 7\r\n"), parse("60000")),
            (Some(110), Some(7), Some(60_000))
        );
        for bad in ["", "0", "abc", "-5", "110 ms", "60001", "1e3"] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_measurement_is_written_when_there_was_none_or_it_is_another_one() {
        assert!(worth_writing(None, 110));
        assert!(
            !worth_writing(Some(110), 110)
                && !worth_writing(Some(110), 118)
                && !worth_writing(Some(110), 95)
        );
        assert!(
            worth_writing(Some(110), 140)
                && worth_writing(Some(110), 40)
                && worth_writing(Some(8), 110)
        );
        assert!(!worth_writing(Some(5), 5) && worth_writing(Some(5), 7));
    }

    #[test]
    fn only_the_main_window_and_an_explicit_env_value_can_ask_for_it() {
        assert!(
            !asked(false, Some(400), None),
            "dock and helper processes open on the card"
        );
        assert!(!asked(true, None, None), "first start opens on the card");
        assert!(asked(true, Some(60), None));
        assert!(asked(false, None, Some("1")), "env override wins for tests");
        assert!(!asked(true, Some(400), Some("0")));
        assert!(!asked(true, Some(400), Some(" 0 ")));
        assert!(asked(true, Some(400), Some("1")));
        assert!(
            !asked(true, Some(10), Some("other")),
            "any other text falls back to the measurement"
        );
    }
}
