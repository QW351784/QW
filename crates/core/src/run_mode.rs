//! "How QW runs": one mode choice that groups the common switches (default file manager, catching
//! Explorer folder windows, background start, Dock, Windows shell), while the individual switches
//! stay available for fine control. A switch set that matches none of the modes reads as Custom.
//!
//! Ported from RustyFiles `rf-app/src/run_mode.rs` (MIT), adapted for QW's Windows-only target:
//! starting with Windows is always part of the Instead/WithDock modes and is not skipped on any
//! other OS. Registry reads/writes and settings cards stay in the app.

#![forbid(unsafe_code)]

/// What is on now, as the mode card reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent Windows switch facts read from settings and the registry"
)]
pub struct Facts {
    /// QW is the default file manager.
    pub default_fm: bool,
    /// Explorer folder windows are caught and shown in QW.
    pub catch_explorer: bool,
    /// QW keeps running in the notification area after the last window closes.
    pub background: bool,
    /// QW starts with Windows.
    pub start_with_windows: bool,
    /// The Dock is enabled.
    pub dock: bool,
    /// The Windows shell switch (Winlogon value naming the guard); `None` where there is no
    /// guard (portable/Store copy).
    pub shell: Option<bool>,
}

/// The four set-ups the mode choice offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Beside Explorer: an ordinary app, nothing of Windows is changed.
    Beside,
    /// Instead of Explorer's folder windows: default file manager, Explorer folders caught,
    /// starts with Windows and waits in the background.
    Instead,
    /// Instead of Explorer's folder windows plus Dock/Start/desktop, Explorer still underneath.
    WithDock,
    /// The Windows shell (experimental): Explorer does not start from the next sign-in.
    Shell,
}

impl Mode {
    /// Every mode, in card order.
    pub const ALL: [Self; 4] = [Self::Beside, Self::Instead, Self::WithDock, Self::Shell];
}

/// The mode the switches make, or `None` ("Custom") when they make none. Starting with Windows
/// is not checked: turning it off later does not turn the setup into a different mode.
#[must_use]
pub fn mode_of(f: &Facts) -> Option<Mode> {
    let shell = f.shell.unwrap_or(false);
    match (f.default_fm, f.catch_explorer, f.background, f.dock, shell) {
        (false, false, _, false, false) => Some(Mode::Beside),
        (true, true, true, false, false) => Some(Mode::Instead),
        (true, true, true, true, false) => Some(Mode::WithDock),
        (true, _, _, true, true) => Some(Mode::Shell),
        _ => None,
    }
}

/// What choosing a mode changes: `None` leaves a switch as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Plan {
    /// New default-file-manager state.
    pub default_fm: Option<bool>,
    /// New catch-Explorer-folders state.
    pub catch_explorer: Option<bool>,
    /// New run-in-background state.
    pub background: Option<bool>,
    /// New start-with-Windows state.
    pub start_with_windows: Option<bool>,
    /// New Dock state.
    pub dock: Option<bool>,
    /// New shell-switch state (only when a guard exists).
    pub shell: Option<bool>,
    /// The Dock was to go off but stays on for this sign-in: QW is the running shell and without
    /// the Dock there would be no taskbar until the next sign-in.
    pub dock_kept_for_now: bool,
}

/// What choosing `to` changes from what is on now. `running_as_shell`: this sign-in has no
/// Explorer (QW is the shell now, whatever the switch says for the next sign-in).
#[must_use]
pub fn plan(to: Mode, now: &Facts, running_as_shell: bool) -> Plan {
    let mut p = Plan::default();
    let set = |slot: &mut Option<bool>, current: bool, want: bool| {
        if current != want {
            *slot = Some(want);
        }
    };
    let (fm, catch, bg, start, dock, shell) = match to {
        Mode::Beside => (false, false, None, None, false, false),
        Mode::Instead => (true, true, Some(true), Some(true), false, false),
        Mode::WithDock => (true, true, Some(true), Some(true), true, false),
        Mode::Shell => (true, true, Some(true), None, true, true),
    };
    set(&mut p.default_fm, now.default_fm, fm);
    set(&mut p.catch_explorer, now.catch_explorer, catch);
    if let Some(bg) = bg {
        set(&mut p.background, now.background, bg);
    }
    if let Some(start) = start {
        set(&mut p.start_with_windows, now.start_with_windows, start);
    }
    if !dock && now.dock && running_as_shell {
        p.dock_kept_for_now = true;
    } else {
        set(&mut p.dock, now.dock, dock);
    }
    if let Some(on) = now.shell {
        set(&mut p.shell, on, shell);
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "test helper mirrors the independent switch fields"
    )]
    fn facts(
        default_fm: bool,
        catch_explorer: bool,
        background: bool,
        dock: bool,
        shell: bool,
    ) -> Facts {
        Facts {
            default_fm,
            catch_explorer,
            background,
            start_with_windows: false,
            dock,
            shell: Some(shell),
        }
    }

    #[test]
    fn the_switches_make_one_mode_or_custom() {
        assert_eq!(mode_of(&Facts::default()), Some(Mode::Beside));
        assert_eq!(
            plan(Mode::Instead, &Facts::default(), false).start_with_windows,
            Some(true)
        );
        assert_eq!(
            mode_of(&facts(false, false, true, false, false)),
            Some(Mode::Beside),
            "running in the background alone is still beside"
        );
        assert_eq!(
            mode_of(&facts(true, true, true, false, false)),
            Some(Mode::Instead)
        );
        assert_eq!(
            mode_of(&facts(true, true, true, true, false)),
            Some(Mode::WithDock)
        );
        assert_eq!(
            mode_of(&facts(true, true, true, true, true)),
            Some(Mode::Shell)
        );
        assert_eq!(
            mode_of(&facts(false, false, false, true, false)),
            None,
            "the Dock beside Explorer without the file manager"
        );
        assert_eq!(
            mode_of(&facts(true, false, false, false, false)),
            None,
            "default file manager alone"
        );
        assert_eq!(
            mode_of(&Facts {
                shell: None,
                ..facts(true, true, true, true, false)
            }),
            Some(Mode::WithDock),
            "no guard reads the shell as off"
        );
    }

    #[test]
    fn choosing_a_mode_makes_the_switches_read_as_that_mode() {
        let starts = [
            Facts::default(),
            facts(false, false, false, false, false),
            facts(true, true, true, true, true),
            facts(false, false, false, true, false),
            facts(true, false, true, false, false),
        ];
        for now in starts {
            for to in Mode::ALL
                .into_iter()
                .filter(|m| *m != Mode::Shell || now.shell.is_some())
            {
                let p = plan(to, &now, false);
                let after = Facts {
                    default_fm: p.default_fm.unwrap_or(now.default_fm),
                    catch_explorer: p.catch_explorer.unwrap_or(now.catch_explorer),
                    background: p.background.unwrap_or(now.background),
                    start_with_windows: p.start_with_windows.unwrap_or(now.start_with_windows),
                    dock: p.dock.unwrap_or(now.dock),
                    shell: p.shell.or(now.shell),
                };
                assert_eq!(mode_of(&after), Some(to), "from {now:?} to {to:?}");
            }
        }
    }

    #[test]
    fn a_mode_changes_only_what_differs() {
        let now = facts(true, true, true, false, false);
        assert_eq!(
            plan(
                Mode::Instead,
                &Facts {
                    start_with_windows: true,
                    ..now
                },
                false
            ),
            Plan::default()
        );
        let p = plan(Mode::WithDock, &now, false);
        assert_eq!(
            p,
            Plan {
                dock: Some(true),
                start_with_windows: Some(true),
                ..Plan::default()
            }
        );
        let p = plan(Mode::Beside, &now, false);
        assert_eq!((p.background, p.start_with_windows), (None, None));
    }

    #[test]
    fn leaving_the_shell_while_it_runs_keeps_the_dock_until_the_next_sign_in() {
        let now = facts(true, true, true, true, true);
        let p = plan(Mode::Instead, &now, true);
        assert_eq!(
            (p.shell, p.dock, p.dock_kept_for_now),
            (Some(false), None, true)
        );
        let p = plan(Mode::Instead, &now, false);
        assert_eq!((p.dock, p.dock_kept_for_now), (Some(false), false));
    }

    #[test]
    fn without_a_guard_the_shell_switch_is_not_touched() {
        let now = Facts {
            shell: None,
            ..facts(false, false, false, false, false)
        };
        assert_eq!(plan(Mode::Shell, &now, false).shell, None);
    }
}
