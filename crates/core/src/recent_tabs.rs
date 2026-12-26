//! How the "tabs in recently used order" list appears while its shortcut keys are held: the delay
//! before it comes, the panel and row geometry, and how much room a tab's folder place gets beside
//! its name.
//!
//! Ported from RustyFiles `rf-app/src/recent_tab_list.rs` (MIT). The tab walk and GPUI rendering
//! stay in the app; this module owns the pure appearance rules.

#![forbid(unsafe_code)]

/// How long the keys are held before the list comes.
pub const WAIT_MS: u64 = 200;
/// Rows shown at most; past them the list scrolls with the tab in front.
pub const VISIBLE: usize = 12;
/// Height of one row, logical px.
pub const ROW_H: f32 = 34.0;
/// Gap between rows, logical px.
pub const ROW_GAP: f32 = 2.0;
/// Panel width when the window is wide enough, logical px.
pub const WIDTH: f32 = 460.0;
/// Panel inner padding, logical px.
pub const PANEL_PAD: f32 = 8.0;
/// Row horizontal padding, logical px.
pub const ROW_PAD: f32 = 12.0;
/// Gap between the icon, name and place, logical px.
pub const GAP: f32 = 12.0;
/// Width of the small tab icon, logical px.
pub const ICON_SM: f32 = 14.0;
/// The most of the room beside the icon that a name takes when the tab also has a place to show.
pub const NAME_SHARE: f32 = 0.6;

/// When the list comes after a shortcut-key step.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Comes {
    /// No list will show for this step.
    Never,
    /// After [`WAIT_MS`], if the keys are still held then.
    Soon,
    /// Show immediately.
    Now,
}

/// After a step in a window of `tabs` tabs. `held`: a Ctrl, Alt, Shift or Windows key of the
/// shortcut is down. `again`: it was down since the step before, so this is not a quick press.
#[must_use]
pub fn comes(tabs: usize, held: bool, again: bool) -> Comes {
    // with two tabs there is only the other one to go to, and with no key to hold nothing
    // would take the list away again
    if !held || tabs <= 2 {
        Comes::Never
    } else if again {
        Comes::Now
    } else {
        Comes::Soon
    }
}

/// State of one walk through the tabs, from its first step until the keys are let go.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RecentTabList {
    /// It has come (before: it waits, see [`Comes::Soon`]).
    pub up: bool,
    /// The row it was scrolled to; a different row in front scrolls again.
    pub scrolled_to: Option<usize>,
}

impl RecentTabList {
    /// A list that is waiting, not shown yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Brings the list up.
    pub fn show(&mut self) {
        self.up = true;
    }

    /// Scrolls to `row` only when another row was scrolled to before; returns true when the
    /// caller should scroll.
    pub fn scroll_to(&mut self, row: usize) -> bool {
        if self.scrolled_to == Some(row) {
            false
        } else {
            self.scrolled_to = Some(row);
            true
        }
    }
}

/// The panel's width in a window `viewport_w` wide.
#[must_use]
pub fn width(viewport_w: f32) -> f32 {
    WIDTH.min(viewport_w - 32.0).max(0.0)
}

/// The room for a row's name and place together: the panel less its border and padding, the
/// row's padding, the icon and the two gaps.
#[must_use]
pub fn text_room(panel_w: f32) -> f32 {
    (panel_w - 2.0 * (1.0 + PANEL_PAD + ROW_PAD) - ICON_SM - 2.0 * GAP).max(0.0)
}

/// The room for a tab's place in a panel `panel_w` wide, beside a name that would take
/// `name_w`.
#[must_use]
pub fn place_room(panel_w: f32, name_w: f32) -> f32 {
    let room = text_room(panel_w);
    room - name_w.min(room * NAME_SHARE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_waits_at_the_first_press_and_is_there_at_the_second() {
        assert_eq!(comes(5, true, false), Comes::Soon);
        assert_eq!(comes(5, true, true), Comes::Now);
        assert_eq!(comes(3, true, true), Comes::Now);
    }

    #[test]
    fn there_is_no_list_with_two_tabs_or_with_no_key_held() {
        for again in [false, true] {
            assert_eq!(comes(2, true, again), Comes::Never);
            assert_eq!(comes(1, true, again), Comes::Never);
            assert_eq!(
                comes(9, false, again),
                Comes::Never,
                "nothing would take it away again"
            );
        }
    }

    #[test]
    fn a_place_has_the_room_a_short_name_leaves_and_never_less_than_its_share() {
        let room = 460. - 2. * (1. + 8. + 12.) - 14. - 2. * 12.;
        assert_eq!(text_room(460.), room);
        assert_eq!(place_room(460., 50.), room - 50.);
        assert!(
            (place_room(460., 5000.) - room * 0.4).abs() < 0.01,
            "a long name does not push the place out"
        );
        assert_eq!(
            place_room(20., 50.),
            0.,
            "a window too small asks for no less than nothing"
        );
        assert_eq!((width(1200.), width(300.), width(10.)), (460., 268., 0.));
    }

    #[test]
    fn a_walk_brings_the_list_up_and_scrolls_only_when_the_front_row_changes() {
        let mut list = RecentTabList::new();
        assert!(!list.up);
        assert!(list.scroll_to(2));
        assert!(!list.scroll_to(2));
        assert!(list.scroll_to(1));
        list.show();
        assert!(list.up);
        assert_eq!(list.scrolled_to, Some(1));
    }
}
