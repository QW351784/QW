//! Pure rules for Wi-Fi/Bluetooth radio toggles: which state a press asks
//! for, and retrying a missed radio listing before believing the radio is gone.
//!
//! Ported from RustyFiles `rf-win/src/sysstatus/radio.rs` (MIT). WinRT
//! `Radio` calls, consent prompts and worker threads stay in the app.

#![forbid(unsafe_code)]

use std::time::Duration;

/// A radio kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Wi-Fi.
    WiFi,
    /// Bluetooth.
    Bluetooth,
}

/// Where a radio is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Power {
    /// Off.
    #[default]
    Off,
    /// On.
    On,
    /// Turned off by a hardware switch or a policy: it cannot be turned on from here.
    Disabled,
}

/// What a press on a radio's button asks for: on when it is off, off when it
/// is on, nothing when it cannot be switched.
#[must_use]
pub fn toggled(now: Power) -> Option<bool> {
    match now {
        Power::Off => Some(true),
        Power::On => Some(false),
        Power::Disabled => None,
    }
}

/// How many times the radio listing is asked for when it missed the radio.
pub const LIST_TRIES: u32 = 4;
/// How long between listing attempts.
pub const LIST_WAIT: Duration = Duration::from_millis(50);

/// Calls `ask` up to `tries` times, `wait` apart, until it finds something.
///
/// A failed or empty listing is asked again before its answer is believed.
pub fn asked_again<T>(tries: u32, wait: Duration, mut ask: impl FnMut() -> Option<T>) -> Option<T> {
    for attempt in 0..tries {
        if attempt > 0 {
            std::thread::sleep(wait);
        }
        if let Some(found) = ask() {
            return Some(found);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_asks_for_the_other_state_and_for_nothing_when_the_radio_cannot_be_switched() {
        assert_eq!(toggled(Power::Off), Some(true));
        assert_eq!(toggled(Power::On), Some(false));
        assert_eq!(toggled(Power::Disabled), None);
    }

    #[test]
    fn a_missed_listing_is_asked_again_before_a_machine_without_the_radio_is_believed() {
        let mut asked = 0;
        let found = asked_again(LIST_TRIES, Duration::ZERO, || {
            asked += 1;
            (asked == 2).then_some("Bluetooth")
        });
        assert_eq!(found, Some("Bluetooth"));
        assert_eq!(asked, 2);
    }

    #[test]
    fn a_machine_without_the_radio_is_asked_the_whole_number_of_tries() {
        let mut asked = 0;
        let found: Option<&str> = asked_again(LIST_TRIES, Duration::ZERO, || {
            asked += 1;
            None
        });
        assert_eq!(found, None);
        assert_eq!(asked, LIST_TRIES);
    }
}
