//! Pure HyperIsland add-on notice admission rules: per-app rolling-second rate limit and decide-window expiry.
//! Windows named pipes, security descriptors, Tokio I/O and the four-instance server stay in the Windows application layer.

#![forbid(unsafe_code)]
#![expect(missing_docs, reason = "ported upstream pure dock rules")]

use std::time::{Duration, Instant};

/// Maximum admitted notices in the rolling window.
pub const MAX_IN_WINDOW: usize = 12;
/// Maximum admitted notices per app id in the rolling window.
pub const MAX_PER_APP: usize = 3;
/// Length of the rolling rate-limit window.
pub const WINDOW: Duration = Duration::from_secs(1);
/// How long the dock has to accept a notice before the client is told "off".
pub const DECIDE: Duration = Duration::from_millis(70);

/// Rolling one-second admission log, bounded even when clients rotate ids.
#[derive(Default)]
pub struct Rate(Vec<(String, Instant)>);

impl Rate {
    /// Admit a notice for `app` at `now` if the app and global limits allow it.
    pub fn allow(&mut self, app: &str, now: Instant) -> bool {
        self.0.retain(|(_, at)| now.duration_since(*at) < WINDOW);
        if self.0.len() >= MAX_IN_WINDOW
            || self.0.iter().filter(|(id, _)| id == app).count() >= MAX_PER_APP
        {
            return false;
        }
        self.0.push((app.to_owned(), now));
        true
    }

    /// Number of entries currently retained in the rolling window.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether the rolling window is empty.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Whether a pending notice may still be shown: the client must not have timed out.
pub fn still_acceptable(now: Instant, until: Instant) -> bool {
    now < until
}

/// The fixed textual reply for a pipe request.
pub fn reply(parsed: bool, shown: bool) -> &'static str {
    if !parsed {
        "bad\n"
    } else if shown {
        "shown\n"
    } else {
        "off\n"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_per_rolling_second_and_a_bound_even_with_made_up_ids() {
        let mut rate = Rate::default();
        let start = Instant::now();
        for ms in [0, 100, 900] {
            assert!(rate.allow("a", start + Duration::from_millis(ms)));
        }
        assert!(!rate.allow("a", start + Duration::from_millis(999)));
        assert!(rate.allow("b", start + Duration::from_millis(999)));
        let now = start + Duration::from_secs(1);
        assert!(rate.allow("a", now));
        for i in 0..8 {
            assert!(rate.allow(&i.to_string(), now));
        }
        assert!(!rate.allow("new", now));
        assert!(rate.allow("new", now + Duration::from_secs(1)));
        assert_eq!(rate.len(), 1);
    }

    #[test]
    fn a_notice_the_client_has_given_up_on_does_not_show_later() {
        let now = Instant::now();
        assert!(still_acceptable(now, now + DECIDE));
        assert!(!still_acceptable(now + DECIDE, now + DECIDE));
        assert!(!still_acceptable(now, now));
    }

    #[test]
    fn replies_match_the_three_protocol_outcomes() {
        assert_eq!(reply(false, false), "bad\n");
        assert_eq!(reply(true, false), "off\n");
        assert_eq!(reply(true, true), "shown\n");
    }
}
