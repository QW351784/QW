//! Pure key-sequence planning for dock clicks (Start menu, quick settings,
//! notification centre).
//!
//! Ported from RustyFiles `rf-win/src/dock/triggers.rs` (MIT). `SendInput`,
//! the system build lookup and the click wiring stay in the app.

#![forbid(unsafe_code)]

/// One step of a key sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyStep {
    /// Virtual-key code.
    pub vk: u16,
    /// Whether this step releases the key.
    pub up: bool,
}

/// Left Windows key virtual-key code.
pub const VK_LWIN: u16 = 0x5B;
/// `A` virtual-key code.
pub const VK_A: u16 = 0x41;
/// `N` virtual-key code.
pub const VK_N: u16 = 0x4E;
/// First Windows 11 build number (22000).
pub const WIN11_BUILD: u32 = 22_000;

/// Steps for "hold Windows, tap `key`, release Windows" (or Windows alone).
pub fn win_chord(key: Option<u16>) -> Vec<KeyStep> {
    let mut v = vec![KeyStep {
        vk: VK_LWIN,
        up: false,
    }];
    if let Some(k) = key {
        v.push(KeyStep { vk: k, up: false });
        v.push(KeyStep { vk: k, up: true });
    }
    v.push(KeyStep {
        vk: VK_LWIN,
        up: true,
    });
    v
}

/// Whether every pressed key is released again and nothing is left held.
pub fn is_balanced(steps: &[KeyStep]) -> bool {
    let mut held: Vec<u16> = Vec::new();
    for s in steps {
        if s.up {
            match held.iter().rposition(|&k| k == s.vk) {
                Some(i) => {
                    held.remove(i);
                }
                None => return false,
            }
        } else {
            held.push(s.vk);
        }
    }
    held.is_empty()
}

/// Steps for the Start menu: a tap of the Windows key.
pub fn start_menu_steps() -> Vec<KeyStep> {
    win_chord(None)
}

/// Steps for quick settings: Win+A.
pub fn quick_settings_steps() -> Vec<KeyStep> {
    win_chord(Some(VK_A))
}

/// Steps for the notification centre on a given Windows build.
pub fn notification_center_steps_for_build(build: u32) -> Vec<KeyStep> {
    if build >= WIN11_BUILD {
        win_chord(Some(VK_N))
    } else {
        win_chord(Some(VK_A))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(vk: u16, up: bool) -> KeyStep {
        KeyStep { vk, up }
    }

    #[test]
    fn the_start_menu_is_a_tap_of_the_windows_key() {
        assert_eq!(
            start_menu_steps(),
            vec![k(VK_LWIN, false), k(VK_LWIN, true)]
        );
    }

    #[test]
    fn quick_settings_and_notifications_are_win_chords_released_in_reverse() {
        assert_eq!(
            quick_settings_steps(),
            vec![
                k(VK_LWIN, false),
                k(VK_A, false),
                k(VK_A, true),
                k(VK_LWIN, true)
            ]
        );
        assert_eq!(
            notification_center_steps_for_build(22631),
            vec![
                k(VK_LWIN, false),
                k(VK_N, false),
                k(VK_N, true),
                k(VK_LWIN, true)
            ]
        );
    }

    #[test]
    fn windows_10_gets_win_a_for_notifications_because_win_n_does_not_exist_there() {
        let win_a = vec![
            k(VK_LWIN, false),
            k(VK_A, false),
            k(VK_A, true),
            k(VK_LWIN, true),
        ];
        let win_n = vec![
            k(VK_LWIN, false),
            k(VK_N, false),
            k(VK_N, true),
            k(VK_LWIN, true),
        ];
        assert_eq!(notification_center_steps_for_build(19045), win_a);
        assert_eq!(notification_center_steps_for_build(21999), win_a);
        assert_eq!(notification_center_steps_for_build(0), win_a);
        assert_eq!(notification_center_steps_for_build(22000), win_n);
    }

    #[test]
    fn every_sequence_leaves_nothing_held_and_unbalanced_ones_are_recognised() {
        for s in [
            start_menu_steps(),
            quick_settings_steps(),
            notification_center_steps_for_build(22631),
            win_chord(Some(VK_A)),
        ] {
            assert!(is_balanced(&s), "{s:?}");
        }
        assert!(!is_balanced(&[k(VK_LWIN, false)]));
        assert!(!is_balanced(&[k(VK_LWIN, true)]));
        assert!(!is_balanced(&[
            k(VK_LWIN, false),
            k(VK_A, false),
            k(VK_LWIN, true)
        ]));
    }
}
