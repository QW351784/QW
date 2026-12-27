//! Pure network speed calculation from adapter byte counters: bytes received
//! and sent per second between two readings.
//!
//! Ported from RustyFiles `rf-win/src/sysstatus/netspeed.rs` (MIT). Reading
//! `GetIfTable2` and filtering hardware adapters stay in the app.

#![forbid(unsafe_code)]

use std::time::Instant;

/// One adapter's counters since it came up, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Adapter {
    /// Locally unique interface id (`InterfaceLuid`).
    pub luid: u64,
    /// Bytes received.
    pub received: u64,
    /// Bytes sent.
    pub sent: u64,
}

/// One reading of the counters. Two of them make a [`Rate`].
#[derive(Clone, Debug)]
pub struct Counters {
    /// Reading time.
    pub at: Instant,
    /// Adapters that were up and were hardware interfaces.
    pub adapters: Vec<Adapter>,
}

/// Bytes a second.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rate {
    /// Download rate.
    pub down: u64,
    /// Upload rate.
    pub up: u64,
}

/// The speed between two readings.
///
/// An adapter present in only one reading (it came up or went away) and one
/// whose counters restarted count for nothing. `None` when no time went by.
#[must_use]
pub fn rate(before: &Counters, now: &Counters) -> Option<Rate> {
    let secs = now.at.saturating_duration_since(before.at).as_secs_f64();
    if secs <= 0.0 {
        return None;
    }
    let (mut received, mut sent) = (0u64, 0u64);
    for a in &now.adapters {
        if let Some(b) = before.adapters.iter().find(|b| b.luid == a.luid) {
            received = received.saturating_add(a.received.saturating_sub(b.received));
            sent = sent.saturating_add(a.sent.saturating_sub(b.sent));
        }
    }
    Some(Rate {
        down: (received as f64 / secs) as u64,
        up: (sent as f64 / secs) as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::{Adapter, Counters, Rate, rate};
    use std::time::{Duration, Instant};

    fn counters(at: Instant, adapters: &[(u64, u64, u64)]) -> Counters {
        Counters {
            at,
            adapters: adapters
                .iter()
                .map(|&(luid, received, sent)| Adapter {
                    luid,
                    received,
                    sent,
                })
                .collect(),
        }
    }

    #[test]
    fn the_speed_is_the_bytes_of_every_card_over_the_time_between_the_readings() {
        let t = Instant::now();
        let before = counters(t, &[(1, 1_000, 500), (2, 0, 0)]);
        let now = counters(
            t + Duration::from_secs(2),
            &[(1, 5_000, 1_500), (2, 2_000, 0)],
        );
        assert_eq!(
            rate(&before, &now),
            Some(Rate {
                down: 3_000,
                up: 500
            })
        );
        assert_eq!(
            rate(
                &now,
                &counters(
                    t + Duration::from_secs(3),
                    &[(1, 5_000, 1_500), (2, 2_000, 0)]
                )
            ),
            Some(Rate::default()),
            "an idle network"
        );
    }

    #[test]
    fn a_card_that_came_up_or_started_counting_again_makes_no_jump() {
        let t = Instant::now();
        let later = t + Duration::from_secs(1);
        let before = counters(t, &[(1, 9_000, 9_000)]);
        assert_eq!(
            rate(
                &before,
                &counters(later, &[(1, 9_100, 9_010), (2, 7_000_000, 7_000_000)])
            ),
            Some(Rate { down: 100, up: 10 }),
            "a new card"
        );
        assert_eq!(
            rate(&before, &counters(later, &[(1, 40, 9_010)])),
            Some(Rate { down: 0, up: 10 }),
            "a counter that began again"
        );
        assert_eq!(
            rate(&before, &counters(later, &[(2, 50, 50)])),
            Some(Rate::default()),
            "another card altogether"
        );
    }

    #[test]
    fn two_readings_at_the_same_moment_have_no_speed() {
        let t = Instant::now();
        assert_eq!(
            rate(&counters(t, &[(1, 0, 0)]), &counters(t, &[(1, 10, 10)])),
            None
        );
        assert_eq!(
            rate(
                &counters(t + Duration::from_secs(1), &[(1, 0, 0)]),
                &counters(t, &[(1, 10, 10)])
            ),
            None
        );
    }
}
