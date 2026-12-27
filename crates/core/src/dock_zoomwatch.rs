//! Pure maximized-window tracking for the thin dock (`ZoomSet`).
//! Win32 window walks, placement hooks and coalescing thread stay in the Windows application layer.

#![forbid(unsafe_code)]
#![expect(missing_docs, reason = "ported upstream pure dock rules")]

use std::collections::HashMap;

/// The windows last seen with the maximised bit set, and the monitor each was on.
#[derive(Debug, Default)]
pub struct ZoomSet {
    zoomed: HashMap<isize, isize>,
}

impl ZoomSet {
    /// Seed the set from a first walk as (window handle, monitor handle).
    pub fn seed(&mut self, windows: impl IntoIterator<Item = (isize, isize)>) {
        self.zoomed.extend(windows);
    }

    /// A top-level window's location changed; true when it was maximised, restored, or changed monitor.
    pub fn moved(&mut self, window: isize, maximized: bool, monitor: isize) -> bool {
        match (self.zoomed.get(&window).copied(), maximized) {
            (None, true) => {
                self.zoomed.insert(window, monitor);
                true
            }
            (Some(_), false) => {
                self.zoomed.remove(&window);
                true
            }
            (Some(was), true) if was != monitor => {
                self.zoomed.insert(window, monitor);
                true
            }
            _ => false,
        }
    }

    /// A window went away; true when it was a tracked maximised window.
    pub fn destroyed(&mut self, window: isize) -> bool {
        self.zoomed.remove(&window).is_some()
    }

    /// Number of tracked maximised windows.
    pub fn len(&self) -> usize {
        self.zoomed.len()
    }

    /// Whether no maximised window is tracked.
    pub fn is_empty(&self) -> bool {
        self.zoomed.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::ZoomSet;

    const MON_A: isize = 0x11;
    const MON_B: isize = 0x22;

    #[test]
    fn a_maximise_and_a_restore_are_news_and_the_pixels_between_are_not() {
        let mut z = ZoomSet::default();
        assert!(
            !z.moved(1, false, 0),
            "a window that moves about is not news"
        );
        assert!(z.moved(1, true, MON_A), "maximised");
        assert!(
            !z.moved(1, true, MON_A),
            "the steps of the animation, the work area's resize"
        );
        assert!(z.moved(1, false, 0), "restored");
        assert!(!z.moved(1, false, 0));
        assert!(z.is_empty());
    }

    #[test]
    fn a_window_that_was_maximised_when_the_watch_started_is_heard_when_it_is_restored() {
        let mut z = ZoomSet::default();
        z.seed([(7, MON_A), (8, MON_B)]);
        assert_eq!(z.len(), 2);
        assert!(!z.moved(7, true, MON_A), "still maximised: nothing new");
        assert!(
            z.moved(7, false, 0),
            "the restore button: the dock must read again"
        );
        assert!(
            z.destroyed(8),
            "and a seeded window that goes away is heard, too"
        );
        assert!(z.is_empty());
        let mut unseeded = ZoomSet::default();
        assert!(!unseeded.moved(7, false, 0));
    }

    #[test]
    fn a_maximised_window_moved_to_another_monitor_is_news() {
        let mut z = ZoomSet::default();
        z.seed([(7, MON_B)]);
        assert!(z.moved(7, true, MON_A), "it came to the dock's monitor");
        assert!(!z.moved(7, true, MON_A));
        assert!(z.moved(7, true, MON_B), "and went away from it");
        assert!(!z.moved(7, true, MON_B));
    }

    #[test]
    fn a_handle_that_is_handed_out_again_starts_fresh() {
        let mut z = ZoomSet::default();
        assert!(z.moved(5, true, MON_A));
        assert!(z.destroyed(5));
        assert!(
            !z.destroyed(5),
            "a window that was not maximised is not news when it goes"
        );
        assert!(
            z.moved(5, true, MON_B),
            "the new window with the old handle"
        );
    }
}
