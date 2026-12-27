//! Pure Escape state machine for the snip overlay when its windows never take keyboard focus.
//! The low-level keyboard hook feeds key messages into [`handle`], which decides whether the
//! snip swallows a fresh plain Escape press (and its repeats and release) or lets it through.
//! Hook installation, modifier polling and the thread stay in the app.
//!
//! Ported from RustyFiles `rf-win/src/snip/escape.rs` (MIT).

/// `VK_ESCAPE` as a virtual-key code.
const VK_ESCAPE: u32 = 0x1B;
/// `WM_KEYDOWN`.
const WM_KEYDOWN: u32 = 0x0100;
/// `WM_KEYUP`.
const WM_KEYUP: u32 = 0x0101;
/// `WM_SYSKEYDOWN`.
const WM_SYSKEYDOWN: u32 = 0x0104;
/// `WM_SYSKEYUP`.
const WM_SYSKEYUP: u32 = 0x0105;
/// `LLKHF_ALTDOWN`: the Alt key is down for a low-level keyboard event.
const LLKHF_ALTDOWN: u32 = 0x20;

/// What the hook does with one Escape event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Verdict {
    /// The event is taken: no other program sees it.
    pub swallow: bool,
    /// A fresh press the snip should act on (reported once per press, not for repeats).
    pub press: bool,
}

const PASS: Verdict = Verdict {
    swallow: false,
    press: false,
};

/// The Escape key as the hook sees it, pure.
#[derive(Clone, Copy, Debug)]
pub struct EscState {
    /// Escape has been seen up since the grab began (or was up when it began).
    seen_up: bool,
    /// The press now down was taken by us, so its release is ours too.
    down_taken: bool,
}

impl EscState {
    /// Creates the state; `down_now` is whether Escape is down when the grab begins.
    pub fn new(down_now: bool) -> Self {
        Self {
            seen_up: !down_now,
            down_taken: false,
        }
    }

    /// Processes one Escape event. `plain` is true when no Ctrl, Alt or Windows key is down
    /// (Escape combined with one of them belongs to the system: Ctrl+Esc, Alt+Esc).
    pub fn on_key(&mut self, down: bool, plain: bool) -> Verdict {
        if !plain {
            return PASS;
        }
        if down {
            if !self.seen_up {
                // the continuation of a press that began before the overlay: not ours
                return PASS;
            }
            let first = !self.down_taken;
            self.down_taken = true;
            Verdict {
                swallow: true,
                press: first,
            }
        } else {
            self.seen_up = true;
            // A release whose press we did not take goes through, or the program that has the
            // key down would never see it up.
            let ours = std::mem::take(&mut self.down_taken);
            Verdict {
                swallow: ours,
                press: false,
            }
        }
    }
}

/// Decides what the keyboard hook does for one message, from the raw message, virtual key,
/// keyboard-hook flags and whether Ctrl/Alt/Windows are currently up.
pub fn handle(state: &mut EscState, msg: u32, vk: u32, flags: u32, plain_mods: bool) -> Verdict {
    if vk != VK_ESCAPE {
        return PASS;
    }
    let down = match msg {
        WM_KEYDOWN | WM_SYSKEYDOWN => true,
        WM_KEYUP | WM_SYSKEYUP => false,
        _ => return PASS,
    };
    let plain = plain_mods && flags & LLKHF_ALTDOWN == 0;
    state.on_key(down, plain)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fresh_escape_is_reported_once_and_taken_with_its_repeats_and_its_release() {
        let mut s = EscState::new(false);
        assert_eq!(
            s.on_key(true, true),
            Verdict {
                swallow: true,
                press: true
            },
            "taken: the program underneath must not see it"
        );
        assert_eq!(
            s.on_key(true, true),
            Verdict {
                swallow: true,
                press: false
            },
            "a repeat is taken and is not another press"
        );
        assert_eq!(
            s.on_key(false, true),
            Verdict {
                swallow: true,
                press: false
            },
            "its release is taken too, or the program sees an Escape up with no down"
        );
        assert_eq!(
            s.on_key(true, true),
            Verdict {
                swallow: true,
                press: true
            },
            "and the next press counts again"
        );
    }

    #[test]
    fn an_escape_already_down_when_the_grab_begins_is_not_the_snips_and_goes_through() {
        let mut s = EscState::new(true);
        assert_eq!(
            s.on_key(true, true),
            PASS,
            "the repeats of the older press go to the program that has it down"
        );
        assert_eq!(
            s.on_key(false, true),
            PASS,
            "its release goes through, or that program would never see it up"
        );
        assert_eq!(
            s.on_key(true, true),
            Verdict {
                swallow: true,
                press: true
            },
            "a press after that is ours"
        );
    }

    #[test]
    fn escape_with_ctrl_alt_or_a_windows_key_is_the_systems() {
        let mut s = EscState::new(false);
        assert_eq!(s.on_key(true, false), PASS);
        assert_eq!(s.on_key(false, false), PASS);
        // and it leaves the state alone: the next plain press is still fresh
        assert_eq!(
            s.on_key(true, true),
            Verdict {
                swallow: true,
                press: true
            }
        );
    }

    #[test]
    fn a_release_whose_press_was_not_taken_is_not_taken() {
        let mut s = EscState::new(false);
        // Ctrl+Esc went down (passed), Ctrl was let go, then Escape came up plain
        assert_eq!(s.on_key(true, false), PASS);
        assert_eq!(s.on_key(false, true), PASS);
    }

    #[test]
    fn the_hook_decides_only_for_the_escape_key_and_only_for_key_messages() {
        let mut s = EscState::new(false);
        // another key, in every message: untouched
        for vk in [0x41u32, 0x0D, 0x2E, 0x1B + 1] {
            assert_eq!(handle(&mut s, WM_KEYDOWN, vk, 0, true), PASS, "vk {vk:#x}");
            assert_eq!(handle(&mut s, WM_KEYUP, vk, 0, true), PASS);
        }
        // a message that is not a key message
        assert_eq!(handle(&mut s, 0x0200, VK_ESCAPE, 0, true), PASS);
        // Escape: taken
        assert!(handle(&mut s, WM_KEYDOWN, VK_ESCAPE, 0, true).swallow);
        assert!(handle(&mut s, WM_KEYUP, VK_ESCAPE, 0, true).swallow);
        // Alt+Esc arrives as a system key with the Alt flag: the system's
        assert_eq!(
            handle(&mut s, WM_SYSKEYDOWN, VK_ESCAPE, LLKHF_ALTDOWN, true),
            PASS
        );
        // a Ctrl or Windows key down
        assert_eq!(handle(&mut s, WM_KEYDOWN, VK_ESCAPE, 0, false), PASS);
        // the remaining key-up message names are accepted as releases
        assert_eq!(handle(&mut s, WM_SYSKEYUP, VK_ESCAPE, 0, true), PASS);
    }
}
