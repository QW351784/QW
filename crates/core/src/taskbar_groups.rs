//! Taskbar button rules: which windows get a taskbar button, how windows group into buttons,
//! click behavior, and when a window is held invisible.
//!
//! Ported from RustyFiles `rf-win/src/tasklist.rs` and the grouping in `rf-app/src/taskbar_preview.rs`
//! (MIT), plus the click rule from the bar preview. Win32 enumeration, icons and window calls stay
//! in the app.

#![forbid(unsafe_code)]

use std::path::PathBuf;

/// `WS_EX_TOOLWINDOW`: tool windows usually get no taskbar button.
pub const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
/// `WS_EX_APPWINDOW`: forces a taskbar button even for owned windows.
pub const WS_EX_APPWINDOW: u32 = 0x0004_0000;
/// `WS_EX_NOACTIVATE`: windows that never take focus.
pub const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
/// `WS_EX_TOPMOST`: always-on-top windows.
pub const WS_EX_TOPMOST: u32 = 0x0000_0008;
/// `WS_EX_LAYERED`: layered windows.
pub const WS_EX_LAYERED: u32 = 0x0008_0000;
/// `LWA_ALPHA`: layered window uses its alpha byte.
pub const LWA_ALPHA: u32 = 0x0000_0002;

/// One top-level window as the taskbar sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    /// Window handle as an integer.
    pub hwnd: isize,
    /// Window title.
    pub title: String,
    /// Owning process id.
    pub pid: u32,
    /// The program path, when readable.
    pub exe: Option<PathBuf>,
    /// Explicit AppUserModelID, when the window sets one.
    pub app_id: Option<String>,
    /// Whether the window is minimized.
    pub minimized: bool,
    /// How the window asks to be started again, when it says so.
    pub relaunch: Option<Relaunch>,
}

/// What a window tells the taskbar to start for it when its own program is not the one to start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Relaunch {
    /// Program path to start.
    pub program: PathBuf,
    /// Arguments to pass.
    pub args: String,
    /// Display name the window asks for, when plain.
    pub name: Option<String>,
    /// Icon resource the window asks for, when present.
    pub icon: Option<(PathBuf, i32)>,
}

/// An icon resource as the shell writes it, `C:\x\app.ico` or `C:\x\app.dll,-101`: the file and the index (0 when none is given).
#[must_use]
pub fn icon_resource(text: &str) -> Option<(PathBuf, i32)> {
    let t = text.trim().trim_start_matches('@');
    let (file, index) = match t.rsplit_once(',') {
        Some((f, i)) if i.trim().parse::<i32>().is_ok() => (f, i.trim().parse::<i32>().ok()?),
        _ => (t, 0),
    };
    let file = file.trim().trim_matches('"');
    (!file.is_empty()).then(|| (PathBuf::from(file), index))
}

/// A relaunch command line's program and arguments: the program ends with its `.exe` and may stand in quotes.
#[must_use]
pub fn relaunch_of(command: &str, name: Option<String>) -> Option<Relaunch> {
    let line = command.trim();
    let end = line.to_ascii_lowercase().find(".exe")? + 4;
    let program = line[..end].trim().trim_matches('"');
    if program.is_empty() {
        return None;
    }
    let args = line[end..].trim_start_matches('"').trim().to_string();
    let name = name
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty() && !n.starts_with('@'));
    Some(Relaunch {
        program: PathBuf::from(program),
        args,
        name,
        icon: None,
    })
}

impl Task {
    /// What Explorer groups by: the app id, else the program path (case-insensitive).
    #[must_use]
    pub fn group(&self) -> String {
        self.group_key()
    }

    /// Group identity: explicit AppUserModelID (case-insensitive), else program path
    /// (case-insensitive), else the process id.
    #[must_use]
    pub fn group_key(&self) -> String {
        match (&self.app_id, &self.exe) {
            (Some(id), _) => id.to_lowercase(),
            (None, Some(exe)) => exe.to_string_lossy().to_lowercase(),
            (None, None) => format!("pid:{}", self.pid),
        }
    }
}

/// Fill missing task AppUserModelIDs from a process-id lookup, cached per process.
#[must_use]
pub fn with_process_ids(
    tasks: Vec<Task>,
    mut lookup: impl FnMut(u32) -> Option<String>,
) -> Vec<Task> {
    let mut seen: std::collections::HashMap<u32, Option<String>> = std::collections::HashMap::new();
    tasks
        .into_iter()
        .map(|mut t| {
            if t.app_id.is_none() {
                t.app_id = seen.entry(t.pid).or_insert_with(|| lookup(t.pid)).clone();
            }
            t
        })
        .collect()
}

/// Tasks grouped like taskbar buttons: `(group key, its windows)` in order of first appearance,
/// windows within a group in input order.
#[must_use]
pub fn grouped(tasks: &[Task]) -> Vec<(String, Vec<Task>)> {
    let mut groups: Vec<(String, Vec<Task>)> = Vec::new();
    for t in tasks {
        let k = t.group_key();
        match groups.iter_mut().find(|g| g.0 == k) {
            Some(g) => g.1.push(t.clone()),
            None => groups.push((k, vec![t.clone()])),
        }
    }
    groups
}

/// Explorer's taskbar-button style rules (testable without Windows).
#[must_use]
pub fn style_is_task(has_owner: bool, ex_style: u32) -> bool {
    let tool = ex_style & WS_EX_TOOLWINDOW != 0;
    let no_activate = ex_style & WS_EX_NOACTIVATE != 0;
    if tool && no_activate {
        return false;
    }
    if ex_style & WS_EX_APPWINDOW != 0 {
        return true;
    }
    !has_owner && !tool && !no_activate
}

/// Whether a layered window is held at alpha zero so nothing of it can be seen.
#[must_use]
pub fn see_through(ex_style: u32, alpha_flags: u32, alpha: u8) -> bool {
    ex_style & WS_EX_LAYERED != 0 && alpha_flags & LWA_ALPHA != 0 && alpha == 0
}

/// The full surface rule: a taskbar button candidate, and an always-on-top window is still shown
/// unless the shell overlay check identifies it as a Windows 11 banner.
pub fn task_surface(has_owner: bool, ex_style: u32, shell_overlay: impl FnOnce() -> bool) -> bool {
    style_is_task(has_owner, ex_style) && (ex_style & WS_EX_TOPMOST == 0 || !shell_overlay())
}

/// What clicking a grouped taskbar button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Click {
    /// The group has a window in front: minimize the representative window.
    Minimize(isize),
    /// Bring the representative window forward, restoring it first when minimized.
    Focus {
        /// Representative window handle.
        hwnd: isize,
        /// Whether that window is minimized and needs restoring.
        restore: bool,
    },
}

/// Click result for a group: front (any window of the group is in front) minimizes the first
/// window; otherwise the first window is focused and restored when it was minimized.
#[must_use]
pub fn click_action(group: &[Task], front: isize) -> Option<Click> {
    let first = group.first()?;
    Some(if group.iter().any(|t| t.hwnd == front) {
        Click::Minimize(first.hwnd)
    } else {
        Click::Focus {
            hwnd: first.hwnd,
            restore: first.minimized,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(pid: u32, exe: Option<&str>, id: Option<&str>) -> Task {
        Task {
            hwnd: isize::try_from(pid).unwrap(),
            title: String::new(),
            pid,
            exe: exe.map(PathBuf::from),
            app_id: id.map(String::from),
            minimized: false,
            relaunch: None,
        }
    }

    #[test]
    fn style_rules_match_explorer() {
        let tool = WS_EX_TOOLWINDOW;
        let app = WS_EX_APPWINDOW;
        assert!(style_is_task(false, 0), "a plain top-level window");
        assert!(!style_is_task(true, 0), "an owned dialog has no button");
        assert!(!style_is_task(false, tool), "tool windows have none");
        assert!(
            style_is_task(true, app),
            "APPWINDOW forces a button, even owned"
        );
        assert!(
            style_is_task(false, tool | app),
            "APPWINDOW wins over TOOLWINDOW"
        );
        assert!(
            !style_is_task(false, WS_EX_NOACTIVATE),
            "no-activate windows have none"
        );
        assert!(
            !style_is_task(false, tool | WS_EX_NOACTIVATE | app),
            "a toast banner gets no button"
        );
    }

    #[test]
    fn a_windows_11_banner_is_not_an_always_on_top_app() {
        let ex = 0x0020_0008;
        assert!(style_is_task(false, ex), "styles alone admit this banner");
        assert!(
            !task_surface(false, ex, || true),
            "the shell overlay gets no button"
        );
        assert!(
            task_surface(false, ex, || false),
            "another app can have the same styles"
        );
        assert!(
            task_surface(false, 0x0020_0000, || panic!(
                "ordinary windows need no shell lookup"
            )),
            "without topmost the overlay is not even asked"
        );
    }

    #[test]
    fn groups_by_app_id_then_program_then_pid() {
        let g = grouped(&[
            task(1, Some(r"C:\a\Chrome.exe"), None),
            task(
                2,
                Some(r"C:\b\code.exe"),
                Some("Microsoft.VisualStudioCode"),
            ),
            task(3, Some(r"C:\A\chrome.exe"), None),
            task(
                4,
                Some(r"C:\c\other.exe"),
                Some("microsoft.visualstudiocode"),
            ),
            task(5, None, None),
            task(6, None, None),
        ]);
        assert_eq!(g.len(), 4);
        assert_eq!(
            g[0].1.iter().map(|t| t.pid).collect::<Vec<_>>(),
            vec![1, 3],
            "program path is case-insensitive"
        );
        assert_eq!(
            g[1].1.iter().map(|t| t.pid).collect::<Vec<_>>(),
            vec![2, 4],
            "AppUserModelID is case-insensitive and beats program"
        );
        assert_eq!(g[2].0, "pid:5");
        assert_eq!(g[3].0, "pid:6");
    }

    #[test]
    fn groups_keep_first_appearance_order() {
        let g = grouped(&[
            task(10, Some(r"C:\b.exe"), None),
            task(11, Some(r"C:\a.exe"), None),
            task(12, Some(r"C:\b.exe"), None),
        ]);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].0, r"c:\b.exe");
        assert_eq!(g[1].0, r"c:\a.exe");
        assert_eq!(grouped(&[]).len(), 0);
    }

    #[test]
    fn clicking_front_minimizes_else_focuses_and_restores() {
        let mut a = task(1, Some(r"C:\a.exe"), None);
        let mut b = task(2, Some(r"C:\a.exe"), None);
        b.minimized = true;
        let group = vec![a.clone(), b.clone()];
        assert_eq!(click_action(&group, a.hwnd), Some(Click::Minimize(a.hwnd)));
        assert_eq!(
            click_action(&group, b.hwnd),
            Some(Click::Minimize(a.hwnd)),
            "any window of the group in front counts as the group being active"
        );
        assert_eq!(
            click_action(&group, 99),
            Some(Click::Focus {
                hwnd: a.hwnd,
                restore: false
            })
        );
        a.minimized = true;
        let group = vec![a.clone(), b];
        assert_eq!(
            click_action(&group, 99),
            Some(Click::Focus {
                hwnd: a.hwnd,
                restore: true
            }),
            "the representative (first) window decides restore"
        );
        assert_eq!(click_action(&[], 99), None);
    }

    #[test]
    fn a_layered_window_at_alpha_zero_is_not_seen() {
        assert!(see_through(WS_EX_LAYERED, LWA_ALPHA, 0));
        assert!(!see_through(WS_EX_LAYERED, LWA_ALPHA, 1));
        assert!(!see_through(WS_EX_LAYERED, 0, 0), "another alpha flag");
        assert!(!see_through(0, LWA_ALPHA, 0), "not layered");
    }
}
