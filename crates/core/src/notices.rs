//! Notices: something QW turned on by itself, said once in a strip at the window's foot, with a
//! button that turns it off again. One notice at a time, each answered once and never returning.
//!
//! Ported from RustyFiles `rf-app/src/notices.rs` (MIT). The pure part decides which notice is due
//! from the notice facts and applies an answer's effect on those facts. The strip, prompt and
//! admin-helper calls stay in the app.

#![forbid(unsafe_code)]

/// Whether the strip offers the season's decorations (off: only Settings turns them on).
pub const OFFER_SEASONAL: bool = false;

/// A notice that waits to be seen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    /// The season's decorations are offered once per season.
    Seasonal,
    /// An update turned running in the background on.
    Background,
    /// Live wallpaper support was turned on because Wallpaper Engine or Lively runs.
    LiveWallpaper,
    /// The administrator helper is older than this build and must be set up again.
    HelperUpdate,
}

/// The notice-related facts the decision reads and an answer changes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent notice flags and the matching settings copied from QW's settings state"
)]
pub struct NoticeFacts {
    /// The administrator helper is outdated.
    pub helper_outdated: bool,
    /// The live-wallpaper notice has not been answered.
    pub live_wallpaper_notice_due: bool,
    /// The background notice has not been answered.
    pub background_notice_due: bool,
    /// Seasonal decorations are turned on.
    pub seasonal_decor: bool,
    /// Stamp of the season whose notice was already answered.
    pub seasonal_strip_seen: String,
    /// Stamp of the current season, when one is active.
    pub season_stamp: Option<String>,
    /// QW keeps running in the notification area after the last window closes.
    pub run_in_background: bool,
    /// Live wallpaper support is enabled.
    pub desktop_live_wallpaper: bool,
    /// The background tip is marked done so it will not ask again.
    pub background_tip_done: bool,
}

/// The notice that waits, if any. Order: outdated helper, live wallpaper, background, seasonal.
#[must_use]
pub fn due(f: &NoticeFacts) -> Option<Notice> {
    if f.helper_outdated {
        return Some(Notice::HelperUpdate);
    }
    if f.live_wallpaper_notice_due {
        return Some(Notice::LiveWallpaper);
    }
    if f.background_notice_due {
        return Some(Notice::Background);
    }
    if OFFER_SEASONAL
        && !f.seasonal_decor
        && f.season_stamp
            .as_ref()
            .is_some_and(|stamp| &f.seasonal_strip_seen != stamp)
    {
        return Some(Notice::Seasonal);
    }
    None
}

/// Applies an answer to a notice. `off`: the button that turns the thing off was pressed (for
/// the seasonal offer, that button turns decorations on). Either way the notice does not return.
pub fn answer(notice: Notice, off: bool, f: &mut NoticeFacts) {
    match notice {
        Notice::Seasonal => {
            if let Some(stamp) = &f.season_stamp {
                f.seasonal_strip_seen = stamp.clone();
            }
            if off {
                f.seasonal_decor = true;
            }
        }
        Notice::Background => {
            f.background_notice_due = false;
            if off {
                f.run_in_background = false;
                f.background_tip_done = true;
            }
        }
        Notice::LiveWallpaper => {
            f.live_wallpaper_notice_due = false;
            if off {
                f.desktop_live_wallpaper = false;
            }
        }
        Notice::HelperUpdate => {}
    }
}

#[cfg(test)]
mod tests {
    use super::{Notice, NoticeFacts, OFFER_SEASONAL, answer, due};

    #[test]
    fn a_notice_waits_until_it_is_answered_and_the_live_wallpaper_one_comes_first() {
        let mut f = NoticeFacts {
            season_stamp: Some("2026-12-26".into()),
            seasonal_strip_seen: "2026-12-26".into(),
            ..NoticeFacts::default()
        };
        assert_eq!(due(&f), None);
        f.background_notice_due = true;
        f.live_wallpaper_notice_due = true;
        f.desktop_live_wallpaper = true;
        assert_eq!(due(&f), Some(Notice::LiveWallpaper));
        answer(Notice::LiveWallpaper, true, &mut f);
        assert!(
            !f.desktop_live_wallpaper,
            "its off button turns the support off"
        );
        assert_eq!(due(&f), Some(Notice::Background));
        f.run_in_background = true;
        answer(Notice::Background, false, &mut f);
        assert_eq!(due(&f), None);
        assert!(f.run_in_background, "OK keeps what was turned on");
    }

    #[test]
    fn turning_the_background_off_from_its_notice_settles_the_tip_too() {
        let mut f = NoticeFacts {
            background_notice_due: true,
            run_in_background: true,
            ..NoticeFacts::default()
        };
        answer(Notice::Background, true, &mut f);
        assert!(!f.run_in_background);
        assert!(f.background_tip_done);
        assert!(!f.background_notice_due);
    }

    #[test]
    fn the_seasonal_strip_offers_once_a_season_when_enabled() {
        let mut f = NoticeFacts {
            season_stamp: Some("2026-12-26".into()),
            ..NoticeFacts::default()
        };
        assert!(!OFFER_SEASONAL || due(&f) == Some(Notice::Seasonal));
        assert!(!f.seasonal_decor);
        answer(Notice::Seasonal, true, &mut f);
        assert!(f.seasonal_decor);
        assert_eq!(f.seasonal_strip_seen, "2026-12-26");
        assert_eq!(due(&f), None);

        let mut f = NoticeFacts {
            season_stamp: Some("2026-12-26".into()),
            ..NoticeFacts::default()
        };
        answer(Notice::Seasonal, false, &mut f);
        assert!(!f.seasonal_decor, "OK leaves decorations off");
        assert_eq!(f.seasonal_strip_seen, "2026-12-26");
    }

    #[test]
    fn an_outdated_helper_comes_before_every_other_notice() {
        let mut f = NoticeFacts {
            live_wallpaper_notice_due: true,
            ..NoticeFacts::default()
        };
        f.helper_outdated = true;
        assert_eq!(due(&f), Some(Notice::HelperUpdate));
        answer(Notice::HelperUpdate, true, &mut f);
        assert_eq!(
            due(&f),
            Some(Notice::HelperUpdate),
            "helper state belongs to the task"
        );
        f.helper_outdated = false;
        assert_eq!(due(&f), Some(Notice::LiveWallpaper));
    }
}
