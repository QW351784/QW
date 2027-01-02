//! Pure state rules for dock attention indicators (taskbar flashes).
//!
//! Ported from RustyFiles `rf-win/src/dock/attention.rs` (MIT). The shell hook
//! thread, registry setting, window visibility checks and dock raise stay in
//! the app; the message state machine and timing rules are pure.

#![forbid(unsafe_code)]

use std::hash::BuildHasher;
use std::time::{Duration, Instant};

/// Shell hook code: a window was destroyed.
pub const HSHELL_WINDOWDESTROYED: usize = 2;
/// Shell hook code: a window was activated.
pub const HSHELL_WINDOWACTIVATED: usize = 4;
/// Shell hook code: a window changed its title or icon.
pub const HSHELL_REDRAW: usize = 6;
/// Shell hook code: a rude-app window was activated.
pub const HSHELL_RUDEAPPACTIVATED: usize = 0x8004;
/// Shell hook code: a window flashed for attention.
pub const HSHELL_FLASH: usize = 0x8006;

/// How long a request holds an auto-hidden dock up.
pub const RAISE_FOR: Duration = Duration::from_secs(10);

/// When a window asked for attention.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Asked {
    /// Start of the current dock-raise request.
    pub since: Instant,
    /// Latest flash of this request.
    pub last: Instant,
}

/// Whether a flash counts, given the user's ignore switch and Windows' `TaskbarFlashing`.
pub fn flash_counts(ignored: bool, windows: Option<u32>) -> bool {
    !ignored && windows != Some(0)
}

/// Applies one shell-hook message to the attention set; `true` when the set changed.
///
/// A window already in front is already seen. A flash after a pause of [`RAISE_FOR`]
/// starts a new request; one inside it only extends the previous request.
pub fn apply<S: BuildHasher>(
    set: &mut std::collections::HashMap<isize, Asked, S>,
    code: usize,
    hwnd: isize,
    foreground: isize,
    now: Instant,
) -> bool {
    match code {
        HSHELL_FLASH if hwnd != 0 && hwnd != foreground => {
            let new = !set.contains_key(&hwnd);
            let asked = set.entry(hwnd).or_insert(Asked {
                since: now,
                last: now,
            });
            if now.duration_since(asked.last) >= RAISE_FOR {
                asked.since = now;
            }
            asked.last = now;
            new
        }
        HSHELL_WINDOWACTIVATED | HSHELL_RUDEAPPACTIVATED | HSHELL_WINDOWDESTROYED => {
            set.remove(&hwnd).is_some()
        }
        _ => false,
    }
}

/// Whether a window asking for attention holds an auto-hidden dock up.
///
/// Only a visible, non-cloaked window raises it, and only during [`RAISE_FOR`].
pub fn raises_dock(visible: bool, cloaked: bool, asked_for: Duration) -> bool {
    visible && !cloaked && asked_for < RAISE_FOR
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fast::Map as HashMap;

    #[test]
    fn a_flash_counts_unless_windows_or_the_user_turned_flashing_off() {
        assert!(flash_counts(false, None));
        assert!(flash_counts(false, Some(1)));
        assert!(!flash_counts(false, Some(0)));
        assert!(!flash_counts(true, None) && !flash_counts(true, Some(1)));
    }

    #[test]
    fn only_a_window_the_user_can_see_holds_the_dock_up() {
        assert!(raises_dock(true, false, Duration::ZERO));
        assert!(!raises_dock(false, false, Duration::ZERO));
        assert!(!raises_dock(true, true, Duration::ZERO));
    }

    #[test]
    fn a_request_raises_the_dock_for_a_while_and_the_next_one_raises_it_again() {
        assert!(raises_dock(
            true,
            false,
            RAISE_FOR.saturating_sub(Duration::from_millis(1))
        ));
        assert!(!raises_dock(true, false, RAISE_FOR));
        let t = Instant::now();
        let mut s = HashMap::default();
        for sec in 0..30 {
            apply(&mut s, HSHELL_FLASH, 10, 99, t + Duration::from_secs(sec));
        }
        assert_eq!(s[&10].since, t);
        let later = t + Duration::from_secs(29) + RAISE_FOR;
        assert!(!apply(&mut s, HSHELL_FLASH, 10, 99, later));
        assert_eq!(s[&10].since, later);
    }

    #[test]
    fn a_window_wants_attention_from_its_flash_until_it_comes_to_the_front_or_goes() {
        let t = Instant::now();
        let mut s = HashMap::default();
        assert!(apply(&mut s, HSHELL_FLASH, 10, 99, t));
        assert!(!apply(&mut s, HSHELL_FLASH, 10, 99, t));
        assert!(!apply(&mut s, HSHELL_FLASH, 20, 20, t));
        assert!(!apply(&mut s, HSHELL_REDRAW, 10, 99, t));
        assert!(s.contains_key(&10) && !s.contains_key(&20));
        assert!(!apply(&mut s, HSHELL_WINDOWACTIVATED, 30, 30, t));
        assert!(apply(&mut s, HSHELL_RUDEAPPACTIVATED, 10, 10, t));
        assert!(s.is_empty());
        apply(&mut s, HSHELL_FLASH, 11, 99, t);
        assert!(apply(&mut s, HSHELL_WINDOWDESTROYED, 11, 99, t));
        assert!(!apply(&mut s, HSHELL_FLASH, 0, 99, t));
    }
}
