//! Pure dock launch decisions: post-launch window wait, argument quoting, restore/minimize strategies, tray-chat detection and packaged id filtering.
//! Win32 shell launching, COM activation, window queries and DWM calls stay in the Windows application layer.

#![forbid(unsafe_code)]
#![allow(
    dead_code,
    reason = "ported pure logic awaits Windows application wiring"
)]

use crate::dock_model::Launch;

/// Give the program up to a second to create a window. If the user has moved to a different window, leave the focus there.
fn wait_for_program_window(
    front: isize,
    mut foreground: impl FnMut() -> isize,
    mut find: impl FnMut() -> Option<isize>,
    mut wait: impl FnMut(),
) -> Option<isize> {
    for attempt in 0..=20 {
        if foreground() != front {
            return None;
        }
        if let Some(hwnd) = find() {
            return (hwnd != front && foreground() == front).then_some(hwnd);
        }
        if attempt < 20 {
            wait();
        }
    }
    None
}

/// `first`, then `rest`, with one space between when both are there.
fn after(first: &str, rest: &str) -> String {
    match (first.trim(), rest) {
        ("", r) => r.to_string(),
        (f, "") => f.to_string(),
        (f, r) => format!("{f} {r}"),
    }
}

/// Paths as arguments: each in quotes. A path that ends in a backslash (a drive's root, `C:\`) gets a second one, or the closing
/// quote would be read as a quote character (`"C:\"` is `C:"` to the program).
fn quote_all(files: &[std::path::PathBuf]) -> String {
    files
        .iter()
        .map(|f| {
            let s = f.to_string_lossy();
            if s.ends_with('\\') {
                format!("\"{s}\\\"")
            } else {
                format!("\"{s}\"")
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// How a task window is brought forward, once its restore (if it was minimised) has been asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// The usual way: the foreground calls.
    Front,
    /// The way Alt+Tab itself switches (`SwitchToThisWindow`): for a minimised window whose restore Windows refused.
    AltTab,
}

/// The decision of [`activate`]. A restore is refused for a window of a program that runs with more rights than ours (as
/// administrator: `ShowWindowAsync` answers false, error 5), and a window that stays minimised cannot be brought forward by any
/// foreground call. Measured on a real PC (the app was the
/// one running as administrator): the restore was refused and the window stayed minimised, `SwitchToThisWindow` restored it and put
/// it in front.
pub fn way(minimized: bool, restore_taken: bool) -> Way {
    if minimized && !restore_taken {
        Way::AltTab
    } else {
        Way::Front
    }
}

/// Whether a restore from the dock goes without DWM's animation ([`disable_transitions`]).
///
/// With no Explorer (issue 2086) on any Windows. And on Windows 10 in every mode: two reports from Windows 10 (the rustyfiles
/// Discord, 2026-12-18; builds 19044 and 19045, the Dock standing in for the taskbar while Explorer runs underneath) describe the
/// same thing as issue 2086: a click on the icon of a minimised app gives it the keyboard (Alt+F4 closes it) but the window is
/// not seen until the next window change; with Windows' "Animate windows when minimizing and maximizing" off it came up every
/// time. Not tried on a Windows 10 PC of our own: there is none. On Windows 11 beside Explorer the animation works and stays.
/// Pure.
pub fn restore_without_animation(shell: bool, win11: bool) -> bool {
    shell || !win11
}

/// How a window should be restored or minimized (issue 4818).
///
/// Classic Delphi applications (such as EZDML) route taskbar minimization and restoration through a hidden/0x0 `TApplication`
/// window (either the task window itself or the window's `GW_OWNER`). Calling `ShowWindowAsync(SW_RESTORE)` directly on
/// `TApplication` un-minimizes that 0x0 window without running Delphi's `WM_SYSCOMMAND(SC_RESTORE)` handler
/// (`Application.Restore`), leaving the main form hidden. Posting `WM_SYSCOMMAND` with `SC_RESTORE` (as Explorer's taskbar does)
/// restores both `TApplication` and its owned forms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RestorePlan {
    /// Normal Win32 window: `ShowWindowAsync(target, SW_RESTORE)` as before.
    ShowWindow(isize),
    /// Delphi `TApplication` window: `PostMessageW(target, WM_SYSCOMMAND, SC_RESTORE, 0)`.
    SysCommand(isize),
}

impl RestorePlan {
    pub(crate) fn target(self) -> isize {
        match self {
            Self::ShowWindow(h) | Self::SysCommand(h) => h,
        }
    }
}

pub(crate) fn is_delphi_app_class(class: &str) -> bool {
    class.eq_ignore_ascii_case("TApplication")
}

/// Pure decision for [`restore_target_async`] and [`is_minimized_target`]: returns which handle to restore and how, plus whether
/// it is currently minimized.
pub(crate) fn plan_restore(
    hwnd: isize,
    class: &str,
    owner: Option<(isize, &str, bool)>,
    hwnd_minimized: bool,
) -> (RestorePlan, bool) {
    if is_delphi_app_class(class) {
        return (RestorePlan::SysCommand(hwnd), hwnd_minimized);
    }
    if let Some((owner_hwnd, owner_class, owner_minimized)) = owner
        && owner_hwnd != 0
        && is_delphi_app_class(owner_class)
        // Issue 5987 (MobaXterm): the form alone is minimized and its owner is not. Such a program ignores SC_RESTORE on the
        // owner; restoring the form itself works.
        && (owner_minimized || !hwnd_minimized)
    {
        return (
            RestorePlan::SysCommand(owner_hwnd),
            owner_minimized || hwnd_minimized,
        );
    }
    (RestorePlan::ShowWindow(hwnd), hwnd_minimized)
}

/// Whether the executable is one of the tray-resident chat clients (QQ / Weixin / WeChat) that hide their signed-in main window
/// to the tray on close and open a new login screen if launched a second time.
pub fn is_tray_chat_program(path: &std::path::Path) -> bool {
    let text = path.to_string_lossy();
    let name = text.rsplit(['\\', '/']).next().unwrap_or(&text);
    name.eq_ignore_ascii_case("qq.exe")
        || name.eq_ignore_ascii_case("weixin.exe")
        || name.eq_ignore_ascii_case("wechat.exe")
}

/// Resolves the target executable of a Dock launch entry when it points to a tray-resident chat client (supporting both direct
/// `.exe` pins and `.lnk` shortcuts).
pub fn resolve_tray_chat_program(launch: &Launch) -> Option<std::path::PathBuf> {
    match launch {
        Launch::Exe { path, .. } => is_tray_chat_program(path).then(|| path.clone()),
        Launch::Link(_) | Launch::Packaged(_) => None,
    }
}

/// Whether an owned Delphi form's `SC_MINIMIZE` sent to its `TApplication` owner ended up minimizing only the hidden owner
/// while leaving the form itself on screen (issue 5987, MobaXterm 23.2). `form_shown`: other Delphi programs hide the form with its
/// owner without making it iconic, and there nothing is left to do.
pub(crate) fn should_fallback_minimize(
    form_shown: bool,
    form_minimized: bool,
    owner_minimized: bool,
) -> bool {
    form_shown && !form_minimized && owner_minimized
}

/// Of a jump-list identity's AppUserModelID (`model::jump_identity`), the part that is asked for a display name: only a packaged app's
/// id is (a classic program's explicit id is no package family). The `packaged` argument of [`known_names`].
pub fn packaged_id(aumid: Option<&str>) -> Option<&str> {
    aumid.filter(|a| crate::dock_model::looks_packaged(a))
}

#[cfg(test)]
mod name_tests {
    use super::packaged_id;

    #[test]
    fn only_a_packaged_apps_id_is_asked_for_a_display_name() {
        assert_eq!(
            packaged_id(Some("Microsoft.Paint_8wekyb3d8bbwe!App")),
            Some("Microsoft.Paint_8wekyb3d8bbwe!App")
        );
        assert_eq!(packaged_id(Some("Microsoft.VisualStudioCode")), None);
        assert_eq!(packaged_id(None), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn only_qq_and_weixin_use_the_tray_chat_restore_path() {
        assert!(is_tray_chat_program(std::path::Path::new(
            r"C:\Program Files\Tencent\QQNT\QQ.exe"
        )));
        assert!(is_tray_chat_program(std::path::Path::new(
            r"C:\Program Files\Tencent\Weixin\Weixin.exe"
        )));
        assert!(is_tray_chat_program(std::path::Path::new(
            r"C:\Program Files\Tencent\WeChat\WeChat.exe"
        )));
        assert!(!is_tray_chat_program(std::path::Path::new(
            r"C:\Program Files\Google\Chrome\Application\chrome.exe"
        )));
        assert!(!is_tray_chat_program(std::path::Path::new(
            r"C:\Program Files\Tencent\QQNT\QQEX.exe"
        )));
        assert_eq!(
            resolve_tray_chat_program(&Launch::Exe {
                path: PathBuf::from(r"C:\Program Files\Tencent\QQNT\QQ.exe"),
                args: String::new()
            }),
            Some(PathBuf::from(r"C:\Program Files\Tencent\QQNT\QQ.exe"))
        );
        assert_eq!(
            resolve_tray_chat_program(&Launch::Packaged("Example.App".into())),
            None
        );
    }

    #[test]
    fn a_minimised_window_whose_restore_was_refused_is_switched_to_the_alt_tab_way() {
        assert_eq!(
            way(true, false),
            Way::AltTab,
            "a program that runs as administrator refuses our restore"
        );
        assert_eq!(
            way(true, true),
            Way::Front,
            "the restore was taken: the usual calls follow"
        );
        assert_eq!(
            way(false, false),
            Way::Front,
            "not minimised: nothing was asked, nothing was refused"
        );
        assert_eq!(way(false, true), Way::Front);
    }

    #[test]
    fn a_restore_goes_without_animation_as_the_shell_and_on_windows_10() {
        assert!(restore_without_animation(true, true));
        assert!(restore_without_animation(true, false));
        assert!(
            restore_without_animation(false, false),
            "Windows 10 beside Explorer: the Dock stands in for the taskbar"
        );
        assert!(
            !restore_without_animation(false, true),
            "Windows 11 beside Explorer: the animation works"
        );
    }

    #[test]
    fn delphi_tapplication_and_owned_forms_restore_through_syscommand() {
        assert_eq!(
            plan_restore(10, "TApplication", None, true),
            (RestorePlan::SysCommand(10), true)
        );
        assert_eq!(
            plan_restore(10, "tapplication", None, false),
            (RestorePlan::SysCommand(10), false)
        );
        // Main form owned by a minimized TApplication: restore the TApplication owner via SC_RESTORE.
        assert_eq!(
            plan_restore(20, "TMainForm", Some((10, "TApplication", true)), false),
            (RestorePlan::SysCommand(10), true)
        );
        // Issue 5987: the form is minimized and the owner is not: the form is restored.
        assert_eq!(
            plan_restore(20, "TMainForm", Some((10, "TApplication", false)), true),
            (RestorePlan::ShowWindow(20), true)
        );
        assert_eq!(
            plan_restore(20, "TMainForm", Some((10, "TApplication", true)), true),
            (RestorePlan::SysCommand(10), true)
        );
        assert_eq!(
            plan_restore(20, "TMainForm", Some((10, "TApplication", false)), false),
            (RestorePlan::SysCommand(10), false)
        );
        // Ordinary Win32 windows keep ShowWindowAsync on themselves.
        assert_eq!(
            plan_restore(30, "Notepad", None, true),
            (RestorePlan::ShowWindow(30), true)
        );
        assert_eq!(
            plan_restore(40, "Dialog", Some((30, "Notepad", true)), false),
            (RestorePlan::ShowWindow(40), false)
        );
    }

    #[test]
    fn delphi_minimize_falls_back_only_when_owner_minimized_without_the_form() {
        assert!(should_fallback_minimize(true, false, true));
        assert!(!should_fallback_minimize(true, true, true));
        assert!(!should_fallback_minimize(true, true, false));
        assert!(!should_fallback_minimize(true, false, false));
        assert!(
            !should_fallback_minimize(false, false, true),
            "hidden with its owner: it is minimized already"
        );
    }
}
#[cfg(test)]
mod open_files_tests {
    use super::{after, quote_all};
    use std::path::PathBuf;

    #[test]
    fn dropped_files_follow_the_programs_own_arguments_each_in_quotes() {
        let files = [PathBuf::from(r"C:\My Files\a.txt"), PathBuf::from(r"D:\")];
        assert_eq!(
            quote_all(&files),
            r#""C:\My Files\a.txt" "D:\\""#,
            "a root's backslash is doubled before the quote"
        );
        assert_eq!(
            after("--profile work", &quote_all(&files[..1])),
            r#"--profile work "C:\My Files\a.txt""#
        );
        assert_eq!(after("  ", r#""x""#), r#""x""#);
    }
}

#[cfg(test)]
mod program_window_tests {
    use super::wait_for_program_window;
    use std::cell::Cell;

    #[test]
    fn a_window_that_appears_after_launch_can_be_activated() {
        let waits = Cell::new(0);
        let hwnd = wait_for_program_window(
            1,
            || 1,
            || (waits.get() == 2).then_some(2),
            || waits.set(waits.get() + 1),
        );
        assert_eq!(hwnd, Some(2));
        assert_eq!(waits.get(), 2);
    }

    #[test]
    fn an_already_open_window_can_be_activated_but_one_in_front_is_left_alone() {
        assert_eq!(
            wait_for_program_window(1, || 1, || Some(2), || panic!("no wait")),
            Some(2)
        );
        assert_eq!(
            wait_for_program_window(1, || 1, || Some(1), || panic!("no wait")),
            None
        );
    }

    #[test]
    fn changing_foreground_cancels_the_request_and_a_missing_window_times_out() {
        let front = Cell::new(1);
        assert_eq!(
            wait_for_program_window(1, || front.get(), || None, || front.set(3)),
            None
        );
        let waits = Cell::new(0);
        assert_eq!(
            wait_for_program_window(1, || 1, || None, || waits.set(waits.get() + 1)),
            None
        );
        assert_eq!(waits.get(), 20);
    }
}
