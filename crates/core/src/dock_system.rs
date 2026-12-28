//! Pure dock shell/system state rules: appbar recovery and secondary band planning, retry backoff,
//! direct messaging fallback, taskbar autohide unframing, full-screen deferral, power wake and shell-hook filters.
//! Win32 AppBar windows, timers, shell hooks, power notifications and explorer queries stay in the Windows application layer.

#![forbid(unsafe_code)]
#![allow(
    dead_code,
    reason = "ported pure logic awaits Windows application wiring"
)]
#![allow(
    clippy::too_many_lines,
    reason = "ported upstream pure dock system rules"
)]

use std::time::Duration;

use crate::dock_layout::{DockEdge, Rect, edge_axes, edge_axes_back};
use crate::dock_monitors::MonitorInfo;

/// Result of one direct `WM_COPYDATA` (`DW_APPBAR`) send to Explorer's taskbar window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SendOutcome {
    /// Explorer received and answered the message (`SendMessageTimeoutW` returned non-zero).
    Answered(usize),
    /// Explorer did not take the message in time (busy at sign-in, hung, or shared memory could not be allocated).
    TimedOut,
}

/// What [`bar_message`] should do with direct `DW_APPBAR` messaging on this Windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DirectDecision {
    UseDirect,
    UseShell32,
    RetryLater,
}

/// Whether Explorer on this Windows answers a request built here (0: not asked yet, 1: yes, 2: no). The layout of the request is read
/// from Windows 11; a Windows that does not understand it must not lose the dock's band, so the first use asks a question that
/// changes nothing (where the taskbar is) and looks at the answer.
///
/// WHY TIMEOUT DOES NOT SET 2 (issue 777): at Windows sign-in Explorer can take more than 4 s to finish starting, so the first
/// `ABM_GETTASKBARPOS` probe times out (`TimedOut`). Marking direct messaging unsupported on a timeout permanently fell back to
/// `SHAppBarMessage`, whose `ABM_QUERYPOS`/`ABM_SETPOS` replies are lost while the tray host owns the first `Shell_TrayWnd`,
/// leaving every monitor without a reserved band for the whole session. Only a real answer from Explorer that did not fill a valid
/// taskbar rectangle sets 2; a timeout keeps 0 so the next retry probes again once Explorer is ready.
static DIRECT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Pure state transition for [`DIRECT`] and the dock thread's per-round probe pause: `(next_direct, next_paused, decision)`.
fn decide_direct(
    current: u8,
    paused: bool,
    probe: Option<(SendOutcome, bool)>,
) -> (u8, bool, DirectDecision) {
    match current {
        1 => (1, false, DirectDecision::UseDirect),
        2 => (2, false, DirectDecision::UseShell32),
        _ if paused => (0, true, DirectDecision::RetryLater),
        _ => match probe {
            Some((SendOutcome::Answered(ans), sane)) if ans != 0 && sane => {
                (1, false, DirectDecision::UseDirect)
            }
            Some((SendOutcome::Answered(_), _)) => (2, false, DirectDecision::UseShell32),
            Some((SendOutcome::TimedOut, _)) | None => (0, true, DirectDecision::RetryLater),
        },
    }
}

/// Whether [`remove_registered_bar`] should try sending `ABM_REMOVE` directly to Explorer first (only when direct messaging is
/// already confirmed and Explorer has a taskbar window); otherwise it falls back to `SHAppBarMessage` so closing never skips removal
/// (issue 777).
fn removal_tries_direct(direct_state: u8, has_explorer_tray: bool) -> bool {
    direct_state == 1 && has_explorer_tray
}

/// A taskbar rectangle that can be one: not empty.
fn sane_taskbar_rect(rc: Rect) -> bool {
    rc.right > rc.left && rc.bottom > rc.top
}

const HSHELL_WINDOWDESTROYED: usize = 2;
const HSHELL_WINDOWACTIVATED: usize = 4;
const HSHELL_RUDEAPPACTIVATED: usize = 0x8004;
/// Shell-hook notifications Windows sends when a top-level window enters (`0x35`) or leaves (`0x36`) full screen, including
/// borderless resize-only transitions and secondary monitors (even in shell mode without Explorer).
const HSHELL_FULLSCREEN_ENTER: usize = 0x0035;
const HSHELL_FULLSCREEN_EXIT: usize = 0x0036;
/// `HSHELL_MONITORCHANGED` (winuser.h): a window went to another monitor. Not sent for moves on one monitor.
const HSHELL_MONITORCHANGED: usize = 16;

/// Pure filter for `"SHELLHOOK"` messages on the system window: wakes full-screen checking only on activation, destruction,
/// or full-screen transitions (ignoring flashes, title redraws, and `HSHELL_GETMINRECT`).
fn shellhook_may_toggle_fullscreen(code: usize) -> bool {
    matches!(
        code,
        HSHELL_WINDOWDESTROYED
            | HSHELL_WINDOWACTIVATED
            | HSHELL_RUDEAPPACTIVATED
            | HSHELL_FULLSCREEN_ENTER
            | HSHELL_FULLSCREEN_EXIT
    )
}

// Explorer can lose just one appbar when a display reconnects, without restarting
// its main tray. The normal set-position retries then run out against a stale
// registration. Check the actual work area twice before renewing that one bar.
#[derive(Default)]
struct BandRecovery {
    missing: bool,
    next: Duration,
}

impl BandRecovery {
    fn due(&mut self, now: Duration, missing: bool) -> bool {
        let again = self.missing && missing && now >= self.next;
        self.missing = missing;
        if again {
            self.next = now + Duration::from_secs(30);
        }
        again
    }
}

fn band_missing(info: MonitorInfo, edge: DockEdge, thickness: i32) -> bool {
    let screen = edge_axes(info.rect, edge);
    let work = edge_axes(info.work, edge);
    thickness > 0 && screen.bottom - work.bottom < thickness
}

/// Which of the held bands go (their monitor is no longer wanted or no longer there) and which monitors need a new one. Pure, so that
/// the bookkeeping is a test: `held` and `present` are device names, `want` is the wish.
fn other_bands_plan(
    held: &[String],
    want: &[(String, i32)],
    present: &[String],
) -> (Vec<String>, Vec<String>) {
    let wanted = |m: &String| want.iter().any(|(w, _)| w == m) && present.contains(m);
    let go: Vec<String> = held.iter().filter(|m| !wanted(m)).cloned().collect();
    let mut come: Vec<String> = Vec::new();
    for (m, _) in want {
        if present.contains(m) && !held.contains(m) && !come.contains(m) {
            come.push(m.clone());
        }
    }
    (go, come)
}

/// Delays before retrying a failed or timed-out toolbar registration (31 s total, covering a slow Explorer sign-in; issue 777).
const RETRY_DELAYS_MS: [u32; 5] = [1_000, 2_000, 4_000, 8_000, 16_000];
const POLL_MS: u32 = 500;
const DEBOUNCE_MS: u32 = 150;

fn retry_delay_ms(tries: u8) -> u32 {
    RETRY_DELAYS_MS[usize::from(tries.saturating_sub(1)).min(RETRY_DELAYS_MS.len() - 1)]
}

/// What Explorer offered a band on another monitor (`got`, for the whole `asked` monitor), with the cut of that monitor's own taskbar
/// given back: the side at the dock's edge is put back to the monitor's edge when it was cut by exactly the thickness of a taskbar that
/// stands across that monitor (its rectangle, shown or slid away, overlaps it along the edge). Any other cut (another program's
/// toolbar) is kept. Pure.
fn untrim_autohidden(asked: Rect, got: Rect, bars: &[Rect], edge: DockEdge) -> Rect {
    // (in the dock's own axes its edge is always the bottom: one rule for the four edges)
    let (a, g) = (edge_axes(asked, edge), edge_axes(got, edge));
    let cut = a.bottom - g.bottom;
    let across = |b: &Rect| b.left < a.right && b.right > a.left && b.width() >= a.width() / 2;
    if cut <= 0
        || !bars
            .iter()
            .map(|b| edge_axes(*b, edge))
            .any(|b| across(&b) && (b.height() - cut).abs() <= 1)
    {
        return got;
    }
    edge_axes_back(
        Rect {
            bottom: a.bottom,
            ..g
        },
        edge,
    )
}

/// Whether the band stays as it is for now. An exclusive full-screen game switches the resolution, and moving the band for the new
/// one changes the work area under it a second or so later: some games answer by dropping to a small window in the top left corner
/// (issue 5832). Only a band already held waits; the first registration and giving the band back go through.
fn waits_for_fullscreen(held: bool, wanted: bool, fullscreen: bool) -> bool {
    held && wanted && fullscreen
}

/// Console display power states carried by `GUID_CONSOLE_DISPLAY_STATE` (`WM_POWERBROADCAST` / `PBT_POWERSETTINGCHANGE`).
const DISPLAY_POWER_OFF: u32 = 0;
const DISPLAY_POWER_ON: u32 = 1;

/// Reads the `u32` display power state from a `GUID_CONSOLE_DISPLAY_STATE` notification payload. Pure.
fn display_power_state(data: &[u8]) -> Option<u32> {
    let bytes: [u8; 4] = data.get(..4)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

/// Updates `was_off` from a `GUID_CONSOLE_DISPLAY_STATE` payload and returns `true` only when the display transitioned from off to on.
///
/// Ignores the initial `On` notification Windows sends on registration and plain dim/undim transitions (`On -> Dimmed -> On`).
fn display_power_woke(was_off: &mut bool, state: u32) -> bool {
    match state {
        DISPLAY_POWER_OFF => {
            *was_off = true;
            false
        }
        DISPLAY_POWER_ON => std::mem::replace(was_off, false),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secondary_appbar_recovers_only_after_a_persistent_loss_and_backs_off() {
        let rect = Rect::new(2560, -361, 4480, 719);
        let mut m = MonitorInfo {
            handle: 1,
            rect,
            work: rect,
            dpi: 96,
        };
        assert!(band_missing(m, DockEdge::Bottom, 72));
        m.work.bottom = 647;
        assert!(!band_missing(m, DockEdge::Bottom, 72));
        assert!(band_missing(m, DockEdge::Right, 72));
        m.work.right -= 72;
        assert!(!band_missing(m, DockEdge::Right, 72));
        let mut r = BandRecovery::default();
        for (t, missing, due) in [
            (0, true, false),
            (2, false, false),
            (4, true, false),
            (6, true, true),
            (8, true, false),
            (34, true, false),
            (36, true, true),
            (70, false, false),
            (72, true, false),
        ] {
            assert_eq!(r.due(Duration::from_secs(t), missing), due);
        }
    }

    #[test]
    fn only_a_held_band_waits_for_a_full_screen_program_to_leave() {
        assert!(waits_for_fullscreen(true, true, true));
        assert!(!waits_for_fullscreen(true, true, false));
        assert!(
            !waits_for_fullscreen(false, true, true),
            "the first registration goes through"
        );
        assert!(
            !waits_for_fullscreen(true, false, true),
            "giving the band back goes through"
        );
    }

    #[test]
    fn a_direct_probe_timeout_keeps_the_state_unknown_and_only_a_bad_reply_falls_back() {
        // Timeout while Explorer is still busy at sign-in (issue 777): stay 0, pause further probes until the retry timer, and do not poison to shell32
        assert_eq!(
            decide_direct(0, false, Some((SendOutcome::TimedOut, false))),
            (0, true, DirectDecision::RetryLater)
        );
        assert_eq!(
            decide_direct(0, false, Some((SendOutcome::TimedOut, true))),
            (0, true, DirectDecision::RetryLater)
        );
        // Once paused, later messages in the same retry round skip probing immediately
        assert_eq!(
            decide_direct(0, true, None),
            (0, true, DirectDecision::RetryLater)
        );
        // Real answer with a valid taskbar rectangle confirms direct messaging permanently and clears any pause
        assert_eq!(
            decide_direct(0, false, Some((SendOutcome::Answered(1), true))),
            (1, false, DirectDecision::UseDirect)
        );
        assert_eq!(
            decide_direct(1, true, None),
            (1, false, DirectDecision::UseDirect)
        );
        // Real answer from Explorer with zero or an empty rectangle means this Windows did not understand our block
        assert_eq!(
            decide_direct(0, false, Some((SendOutcome::Answered(0), true))),
            (2, false, DirectDecision::UseShell32)
        );
        assert_eq!(
            decide_direct(0, false, Some((SendOutcome::Answered(1), false))),
            (2, false, DirectDecision::UseShell32)
        );
        assert_eq!(
            decide_direct(2, true, None),
            (2, false, DirectDecision::UseShell32)
        );
        // Progressive retry schedule covers a slow sign-in without hammering Explorer
        assert_eq!(
            (1..=6).map(retry_delay_ms).collect::<Vec<_>>(),
            vec![1_000, 2_000, 4_000, 8_000, 16_000, 16_000]
        );
    }

    #[test]
    fn removal_uses_direct_only_when_confirmed_and_falls_back_otherwise() {
        // Only a confirmed direct path with a live Explorer tray tries direct ABM_REMOVE; otherwise shutdown falls back to SHAppBarMessage
        assert!(removal_tries_direct(1, true));
        assert!(!removal_tries_direct(0, true));
        assert!(!removal_tries_direct(2, true));
        assert!(!removal_tries_direct(1, false));
    }

    #[test]
    fn only_a_rectangle_that_is_one_counts_as_the_taskbars_answer() {
        assert!(sane_taskbar_rect(Rect::new(0, 1392, 2560, 1440)));
        assert!(
            sane_taskbar_rect(Rect::new(-1440, 2311, 0, 2359)),
            "a monitor to the left"
        );
        assert!(
            !sane_taskbar_rect(Rect::new(0, 0, 0, 0)),
            "what comes back when nothing was written"
        );
        assert!(!sane_taskbar_rect(Rect::new(0, 1440, 2560, 1440)));
    }

    #[test]
    fn a_secondary_taskbar_that_hides_itself_does_not_lift_the_band() {
        use super::untrim_autohidden;
        // the left monitor of two 2560x1440 ones, its taskbar 48 px high: shown, or slid down out of sight
        let mon = Rect::new(-2560, 0, 0, 1440);
        let offered = Rect::new(-2560, 0, 0, 1392);
        for bar in [
            Rect::new(-2560, 1392, 0, 1440),
            Rect::new(-2560, 1438, 0, 1486),
        ] {
            assert_eq!(
                untrim_autohidden(mon, offered, &[bar], DockEdge::Bottom),
                mon
            );
        }
        // another program's toolbar (a cut of another height) is kept, and so is a cut on a monitor without a taskbar
        assert_eq!(
            untrim_autohidden(
                mon,
                Rect::new(-2560, 0, 0, 1400),
                &[Rect::new(-2560, 1392, 0, 1440)],
                DockEdge::Bottom
            ),
            Rect::new(-2560, 0, 0, 1400)
        );
        assert_eq!(
            untrim_autohidden(
                mon,
                offered,
                &[Rect::new(0, 1392, 2560, 1440)],
                DockEdge::Bottom
            ),
            offered
        );
        // nothing cut: as offered
        assert_eq!(
            untrim_autohidden(
                mon,
                mon,
                &[Rect::new(-2560, 1392, 0, 1440)],
                DockEdge::Bottom
            ),
            mon
        );
        // the same on the other edges, each with a taskbar 48 px thick along it
        for (edge, offered, bar) in [
            (
                DockEdge::Top,
                Rect::new(-2560, 48, 0, 1440),
                Rect::new(-2560, 0, 0, 48),
            ),
            (
                DockEdge::Left,
                Rect::new(-2512, 0, 0, 1440),
                Rect::new(-2560, 0, -2512, 1440),
            ),
            (
                DockEdge::Right,
                Rect::new(-2560, 0, -48, 1440),
                Rect::new(-48, 0, 0, 1440),
            ),
        ] {
            assert_eq!(
                untrim_autohidden(mon, offered, &[bar], edge),
                mon,
                "{edge:?}"
            );
            assert_eq!(
                untrim_autohidden(mon, offered, &[], edge),
                offered,
                "{edge:?}: another program's cut is kept"
            );
        }
    }

    #[test]
    fn the_bands_on_other_monitors_come_for_wanted_monitors_that_are_there_and_go_for_the_rest() {
        let n = |s: &str| s.to_string();
        let want = vec![(n("B"), 48), (n("C"), 48)];
        // nothing held yet: one for each wanted monitor that is plugged in
        assert_eq!(
            other_bands_plan(&[], &want, &[n("B"), n("C")]),
            (vec![], vec![n("B"), n("C")])
        );
        // a wanted monitor that is not there gets none
        assert_eq!(
            other_bands_plan(&[], &want, &[n("B")]),
            (vec![], vec![n("B")])
        );
        // held and still wanted: nothing to do
        assert_eq!(
            other_bands_plan(&[n("B"), n("C")], &want, &[n("B"), n("C")]),
            (vec![], vec![])
        );
        // a monitor that was unplugged, and one that is no longer wanted, give theirs back
        assert_eq!(
            other_bands_plan(&[n("B"), n("C")], &want, &[n("B")]),
            (vec![n("C")], vec![])
        );
        assert_eq!(
            other_bands_plan(&[n("B"), n("C")], &[(n("C"), 30)], &[n("B"), n("C")]),
            (vec![n("B")], vec![])
        );
        // the wish emptied: all go
        assert_eq!(
            other_bands_plan(&[n("B")], &[], &[n("B")]),
            (vec![n("B")], vec![])
        );
        // a monitor named twice in the wish gets one band
        assert_eq!(
            other_bands_plan(&[], &[(n("B"), 48), (n("B"), 30)], &[n("B")]),
            (vec![], vec![n("B")])
        );
    }

    #[test]
    fn display_power_wake_fires_only_after_the_display_was_off() {
        assert_eq!(display_power_state(&[]), None);
        assert_eq!(display_power_state(&[1, 0, 0]), None);
        assert_eq!(
            display_power_state(&0u32.to_le_bytes()),
            Some(DISPLAY_POWER_OFF)
        );
        assert_eq!(
            display_power_state(&1u32.to_le_bytes()),
            Some(DISPLAY_POWER_ON)
        );
        assert_eq!(display_power_state(&2u32.to_le_bytes()), Some(2));

        let mut was_off = false;
        // Initial registration notification (`On`) and dim/undim cycles do not count as a wake from power-off.
        assert!(!display_power_woke(&mut was_off, DISPLAY_POWER_ON));
        assert!(!display_power_woke(&mut was_off, 2));
        assert!(!display_power_woke(&mut was_off, DISPLAY_POWER_ON));
        // Off -> On fires once; repeated On does not fire again.
        assert!(!display_power_woke(&mut was_off, DISPLAY_POWER_OFF));
        assert!(display_power_woke(&mut was_off, DISPLAY_POWER_ON));
        assert!(!display_power_woke(&mut was_off, DISPLAY_POWER_ON));
        // Off -> Dimmed -> On still counts as waking from off.
        assert!(!display_power_woke(&mut was_off, DISPLAY_POWER_OFF));
        assert!(!display_power_woke(&mut was_off, 2));
        assert!(display_power_woke(&mut was_off, DISPLAY_POWER_ON));
    }

    #[test]
    fn shellhook_filter_wakes_only_on_fullscreen_and_activation_codes() {
        assert!(shellhook_may_toggle_fullscreen(HSHELL_FULLSCREEN_ENTER));
        assert!(shellhook_may_toggle_fullscreen(HSHELL_FULLSCREEN_EXIT));
        assert!(shellhook_may_toggle_fullscreen(HSHELL_RUDEAPPACTIVATED));
        assert!(shellhook_may_toggle_fullscreen(HSHELL_WINDOWACTIVATED));
        assert!(shellhook_may_toggle_fullscreen(HSHELL_WINDOWDESTROYED));

        // Noise codes (flash, redraw, getminrect, appcommand) never wake full-screen checks.
        assert!(!shellhook_may_toggle_fullscreen(5)); // HSHELL_GETMINRECT
        assert!(!shellhook_may_toggle_fullscreen(6)); // HSHELL_REDRAW
        assert!(!shellhook_may_toggle_fullscreen(12)); // HSHELL_APPCOMMAND
        assert!(!shellhook_may_toggle_fullscreen(0x8006)); // HSHELL_FLASH
    }
}
