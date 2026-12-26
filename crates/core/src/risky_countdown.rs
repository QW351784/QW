//! Keep or undo after a change whose failure leaves no visible way back (for example taking over
//! the default file manager or the Windows key): a dialog asks "Keep this change?" and undoes it
//! by itself after [`SECONDS`] unless Keep is pressed. Put away without an answer still undoes.
//!
//! Ported from RustyFiles `rf-app/src/settings_risky.rs` (MIT). The countdown is pure; the dialog,
//! timer task, registry writes and the default-file-manager worker queue stay in the app.

#![forbid(unsafe_code)]

use std::time::{Duration, Instant};

/// How long the dialog waits before it undoes by itself.
pub const SECONDS: u64 = 15;

/// Where the question stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// Neither button pressed and the countdown has not run out.
    Waiting,
    /// Keep was pressed: the change stands.
    Kept,
    /// Undo was pressed or the countdown ran out: the change must be put back.
    Undone,
}

/// The countdown, pure: the dialog's buttons and its timer only ask it what to do, so an undo
/// runs once whoever asks first.
#[derive(Debug, Clone, Copy)]
pub struct Countdown {
    answer: Answer,
    started: Instant,
}

impl Countdown {
    /// Starts a countdown at `now`.
    #[must_use]
    pub fn new(now: Instant) -> Self {
        Self {
            answer: Answer::Waiting,
            started: now,
        }
    }

    /// Where the question currently stands.
    #[must_use]
    pub fn answer(&self) -> Answer {
        self.answer
    }

    /// Keep: the countdown stops (an answer given already stands).
    pub fn keep(&mut self) {
        if self.answer == Answer::Waiting {
            self.answer = Answer::Kept;
        }
    }

    /// Undo pressed: whether the change is to be undone now (only while nothing was answered yet).
    pub fn undo(&mut self) -> bool {
        let due = self.answer == Answer::Waiting;
        if due {
            self.answer = Answer::Undone;
        }
        due
    }

    /// The whole seconds left, rounded up, for the dialog's line.
    #[must_use]
    pub fn left(&self, now: Instant) -> u64 {
        let gone = now.saturating_duration_since(self.started);
        let rem = Duration::from_secs(SECONDS).saturating_sub(gone);
        rem.as_secs() + u64::from(rem.subsec_nanos() > 0)
    }

    /// At a tick of the timer: whether the time ran out with no answer, so the change is undone
    /// now (once).
    pub fn tick(&mut self, now: Instant) -> bool {
        self.answer == Answer::Waiting && self.left(now) == 0 && self.undo()
    }
}

#[cfg(test)]
mod tests {
    use super::{Answer, Countdown, SECONDS};
    use std::time::{Duration, Instant};

    #[test]
    fn the_countdown_starts_at_fifteen_and_rounds_partial_seconds_up() {
        let t0 = Instant::now();
        let c = Countdown::new(t0);
        assert_eq!(c.answer(), Answer::Waiting);
        assert_eq!(c.left(t0), SECONDS);
        assert_eq!(c.left(t0 + Duration::from_millis(100)), SECONDS);
        assert_eq!(c.left(t0 + Duration::from_secs(1)), 14);
        assert_eq!(c.left(t0 + Duration::from_millis(14_500)), 1);
        assert_eq!(c.left(t0 + Duration::from_secs(15)), 0);
        assert_eq!(c.left(t0 + Duration::from_secs(30)), 0);
    }

    #[test]
    fn keep_stops_the_countdown_and_no_later_tick_undoes() {
        let t0 = Instant::now();
        let mut c = Countdown::new(t0);
        c.keep();
        assert_eq!(c.answer(), Answer::Kept);
        assert!(!c.tick(t0 + Duration::from_secs(60)));
        assert!(!c.undo(), "undo after keep does nothing");
        assert_eq!(c.answer(), Answer::Kept);
    }

    #[test]
    fn undo_runs_once_however_it_is_asked() {
        let t0 = Instant::now();
        let mut c = Countdown::new(t0);
        assert!(c.undo());
        assert!(!c.undo());
        assert!(!c.tick(t0 + Duration::from_secs(60)));
        c.keep();
        assert_eq!(
            c.answer(),
            Answer::Undone,
            "a later keep cannot cancel an undo"
        );
    }

    #[test]
    fn running_out_undoes_once_exactly_at_the_deadline() {
        let t0 = Instant::now();
        let mut c = Countdown::new(t0);
        assert!(!c.tick(t0 + Duration::from_secs(14)));
        assert_eq!(c.answer(), Answer::Waiting);
        assert!(!c.tick(t0 + Duration::from_millis(14_999)));
        assert!(c.tick(t0 + Duration::from_secs(15)));
        assert_eq!(c.answer(), Answer::Undone);
        assert!(!c.tick(t0 + Duration::from_secs(16)), "the undo runs once");
    }
}
