//! Pure cross-monitor window placement: display numbering, target selection, moved/fitted rectangles and new-window matching.
//! Win32 window enumeration, placement and activation stay in the Windows application layer.

#![forbid(unsafe_code)]
#![allow(
    missing_docs,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "ported upstream pure monitor move rules"
)]
#![allow(
    clippy::implicit_hasher,
    reason = "ported upstream dock logic preserves its original algorithms; API awaits Windows app wiring"
)]
use crate::fast::Set as HashSet;
use std::path::{Path, PathBuf};

use crate::dock_layout::Rect;
use crate::dock_model::Launch;
use crate::dock_monitors::Display;
use crate::dock_winops::WinRef;

/// A monitor a window can be sent to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Screen {
    pub number: u32,
    /// Its `HMONITOR`.
    pub handle: isize,
    pub rect: Rect,
    pub work: Rect,
    pub primary: bool,
}

/// The number at the end of a display's device name (`\\.\DISPLAY12` -> 12).
pub fn display_number(name: &str) -> Option<u32> {
    let digits = name.len() - name.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    name[name.len() - digits..].parse().ok().filter(|n| *n > 0)
}

/// The displays with their numbers, in the order of the numbers.
pub fn numbered(displays: &[Display]) -> Vec<Screen> {
    let mut v: Vec<&Display> = displays.iter().collect();
    // (a stable sort: names with no number stay in the order of the list)
    v.sort_by_key(|d| display_number(&d.name).map_or((true, 0), |n| (false, n)));
    v.into_iter()
        .enumerate()
        .map(|(i, d)| Screen {
            number: i as u32 + 1,
            handle: d.info.handle,
            rect: d.info.rect,
            work: d.info.work,
            primary: d.primary,
        })
        .collect()
}

/// The numbers of the monitors a window that is on `on` (a monitor's handle) can be sent to: all the others. None with one monitor.
pub fn targets(screens: &[Screen], on: Option<isize>) -> Vec<u32> {
    if screens.len() < 2 {
        return Vec::new();
    }
    screens
        .iter()
        .filter(|s| Some(s.handle) != on)
        .map(|s| s.number)
        .collect()
}

/// A length's share of the free room, carried over to another room.
fn carried(pos: i32, start: i32, free_from: i32, free_to: i32) -> i32 {
    if free_from <= 0 {
        return free_to.max(0) / 2;
    }
    let share = (f64::from(pos - start) / f64::from(free_from)).clamp(0.0, 1.0);
    (share * f64::from(free_to.max(0))).round() as i32
}

/// Where a window that stands at `win` in the work area `from` goes in the work area `to` (see the module's note).
pub fn moved_rect(win: Rect, from: Rect, to: Rect) -> Rect {
    let (w, h) = (win.width().min(to.width()), win.height().min(to.height()));
    let x = to.left
        + carried(
            win.left,
            from.left,
            from.width() - win.width(),
            to.width() - w,
        );
    let y = to.top
        + carried(
            win.top,
            from.top,
            from.height() - win.height(),
            to.height() - h,
        );
    Rect::new(x, y, x + w, y + h)
}

/// A window brought inside a work area: no larger than it and with no part outside it.
pub fn fitted_rect(win: Rect, work: Rect) -> Rect {
    let (w, h) = (
        win.width().min(work.width()),
        win.height().min(work.height()),
    );
    let x = win.left.clamp(work.left, (work.right - w).max(work.left));
    let y = win.top.clamp(work.top, (work.bottom - h).max(work.top));
    Rect::new(x, y, x + w, y + h)
}

/// The first of `tasks` (a window, its process, that process's program) that is a window of `program` and is not among `known`.
pub fn new_window_of(
    tasks: &[(isize, u32, Option<PathBuf>)],
    known: &HashSet<isize>,
    program: &Path,
) -> Option<WinRef> {
    let same = |p: &Path| {
        p.as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(&program.as_os_str().to_string_lossy())
    };
    tasks
        .iter()
        .find(|(hwnd, _, exe)| !known.contains(hwnd) && exe.as_deref().is_some_and(same))
        .map(|(hwnd, pid, _)| WinRef {
            hwnd: *hwnd,
            pid: *pid,
        })
}

/// The program a launch starts, when that is a program on disk: the program itself, or the target of a shortcut. `None` for a
/// packaged app and for a shortcut to something that is no program.
pub fn program_of(launch: &Launch) -> Option<PathBuf> {
    let is_exe = |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe"));
    match launch {
        Launch::Exe { path, .. } => is_exe(path).then(|| path.clone()),
        Launch::Link(_) | Launch::Packaged(_) => None,
    }
}

/// Converts a `WINDOWPLACEMENT::rcNormalPosition` (workspace coordinates relative to docked appbars) to screen coordinates.
pub fn workspace_to_screen(r: Rect, monitor_rect: Rect, monitor_work: Rect) -> Rect {
    let dx = monitor_work.left - monitor_rect.left;
    let dy = monitor_work.top - monitor_rect.top;
    Rect::new(r.left + dx, r.top + dy, r.right + dx, r.bottom + dy)
}

/// Converts a screen rectangle to `WINDOWPLACEMENT::rcNormalPosition` workspace coordinates for the target monitor.
pub fn screen_to_workspace(r: Rect, monitor_rect: Rect, monitor_work: Rect) -> Rect {
    let dx = monitor_work.left - monitor_rect.left;
    let dy = monitor_work.top - monitor_rect.top;
    Rect::new(r.left - dx, r.top - dy, r.right - dx, r.bottom - dy)
}

/// Computes the new `WINDOWPLACEMENT::rcNormalPosition` for a minimized window moved from `from` to `to`, clamping/centering within
/// `to_work` so the restored window is never off-screen.
pub fn moved_minimized_rect(
    normal_wp: Rect,
    from_rect: Rect,
    from_work: Rect,
    to_rect: Rect,
    to_work: Rect,
) -> Rect {
    let screen = if normal_wp.width() > 0 && normal_wp.height() > 0 {
        moved_rect(
            workspace_to_screen(normal_wp, from_rect, from_work),
            from_work,
            to_work,
        )
    } else {
        let w = (to_work.width() / 2).max(1);
        let h = (to_work.height() / 2).max(1);
        let x = to_work.left + (to_work.width() - w) / 2;
        let y = to_work.top + (to_work.height() - h) / 2;
        Rect::from_xywh(x, y, w, h)
    };
    screen_to_workspace(screen, to_rect, to_work)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The window of an app that was just started: of its program, and not one that was there before.
    #[test]
    fn the_new_window_of_a_started_program_is_told_from_the_old_ones() {
        let exe = |s: &str| Some(PathBuf::from(s));
        let tasks = vec![
            (10, 1, exe(r"C:\Apps\Notes.exe")),
            (11, 2, exe(r"C:\Apps\Other.exe")),
            (12, 3, exe(r"c:\apps\notes.EXE")),
            (13, 4, None),
        ];
        let known: HashSet<isize> = [10, 11].into_iter().collect();
        assert_eq!(
            new_window_of(&tasks, &known, Path::new(r"C:\Apps\Notes.exe")),
            Some(WinRef { hwnd: 12, pid: 3 }),
            "the one that was not there, whatever the case"
        );
        assert_eq!(
            new_window_of(&tasks, &known, Path::new(r"C:\Apps\Other.exe")),
            None,
            "its window was there before"
        );
        assert_eq!(
            new_window_of(&tasks, &HashSet::default(), Path::new(r"C:\Apps\None.exe")),
            None
        );
        // what is started: a program, or a shortcut's program; never a packaged app
        assert_eq!(
            program_of(&Launch::Exe {
                path: PathBuf::from(r"C:\Apps\Notes.exe"),
                args: String::new()
            }),
            Some(PathBuf::from(r"C:\Apps\Notes.exe"))
        );
        assert_eq!(
            program_of(&Launch::Exe {
                path: PathBuf::from(r"C:\Docs\a.pdf"),
                args: String::new()
            }),
            None
        );
        assert_eq!(program_of(&Launch::Packaged("x!App".into())), None);
    }

    #[test]
    fn a_displays_device_number_is_read_from_its_name() {
        assert_eq!(display_number(r"\\.\DISPLAY1"), Some(1));
        assert_eq!(display_number(r"\\.\DISPLAY12"), Some(12));
        assert_eq!(display_number("DISPLAY"), None);
        assert_eq!(display_number(""), None);
        assert_eq!(
            display_number(r"\\.\DISPLAY0"),
            None,
            "Windows counts from 1"
        );
    }

    #[test]
    fn a_window_can_be_sent_to_every_monitor_but_its_own() {
        let s = |number, handle| Screen {
            number,
            handle,
            rect: Rect::new(0, 0, 100, 100),
            work: Rect::new(0, 0, 100, 100),
            primary: number == 1,
        };
        assert!(
            targets(&[s(1, 10)], Some(10)).is_empty(),
            "one monitor: nowhere to send it"
        );
        assert_eq!(
            targets(&[s(1, 10), s(2, 20), s(3, 30)], Some(20)),
            vec![1, 3]
        );
        assert_eq!(
            targets(&[s(1, 10), s(2, 20)], None),
            vec![1, 2],
            "a window on no known monitor can go to either"
        );
    }

    #[test]
    fn a_moved_window_keeps_its_size_and_its_place_in_the_room() {
        let (a, b) = (
            Rect::new(0, 0, 2560, 1400),
            Rect::new(2560, -600, 4000, 1900),
        );
        // in the middle of one: in the middle of the other
        let mid = moved_rect(Rect::new(780, 300, 1780, 1100), a, b);
        assert_eq!((mid.width(), mid.height()), (1000, 800));
        assert_eq!((mid.left - b.left, b.right - mid.right), (220, 220));
        assert_eq!((mid.top - b.top, b.bottom - mid.bottom), (850, 850));
        // in the lower right corner: in that corner
        let corner = moved_rect(Rect::new(1560, 600, 2560, 1400), a, b);
        assert_eq!((corner.right, corner.bottom), (b.right, b.bottom));
        // wider than the other monitor: as wide as it, and inside it
        let wide = moved_rect(Rect::new(100, 100, 2400, 900), a, b);
        assert_eq!((wide.left, wide.right), (b.left, b.right));
        // a window that hung over the first monitor's edge is inside the second
        let over = moved_rect(Rect::new(-300, -50, 700, 750), a, b);
        assert!(
            over.left >= b.left
                && over.top >= b.top
                && over.right <= b.right
                && over.bottom <= b.bottom
        );
    }

    #[test]
    fn fitting_brings_a_window_inside_and_leaves_one_that_is_inside_alone() {
        let work = Rect::new(0, 0, 1920, 1040);
        let inside = Rect::new(100, 100, 900, 700);
        assert_eq!(fitted_rect(inside, work), inside);
        assert_eq!(
            fitted_rect(Rect::new(1500, 800, 2300, 1400), work),
            Rect::new(1120, 440, 1920, 1040),
            "over the lower right edge"
        );
        assert_eq!(
            fitted_rect(Rect::new(-5000, -3000, -4200, -2400), work),
            Rect::new(0, 0, 800, 600),
            "beyond every edge"
        );
        assert_eq!(
            fitted_rect(Rect::new(-200, -200, 3000, 2000), work),
            work,
            "larger than the work area"
        );
        // a work area that does not start at 0 (a second monitor, a taskbar on the left)
        let second = Rect::new(2560, -618, 4000, 1894);
        let f = fitted_rect(Rect::new(0, 0, 1000, 800), second);
        assert_eq!((f.left, f.top, f.width(), f.height()), (2560, 0, 1000, 800));
    }

    #[test]
    fn displays_are_numbered_by_their_place_in_the_order_of_their_names() {
        use crate::dock_monitors::{Display, MonitorInfo};
        let d = |name: &str, handle, primary| Display {
            name: name.into(),
            info: MonitorInfo {
                handle,
                rect: Rect::new(0, 0, 10, 10),
                work: Rect::new(0, 0, 10, 9),
                dpi: 96,
            },
            primary,
        };
        let got = |list: &[Display]| {
            numbered(list)
                .iter()
                .map(|s| (s.number, s.handle, s.primary))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            got(&[d(r"\\.\DISPLAY2", 20, false), d(r"\\.\DISPLAY1", 10, true)]),
            vec![(1, 10, true), (2, 20, false)]
        );
        // a gap in the device numbers is no gap in the numbers shown
        assert_eq!(
            got(&[d(r"\\.\DISPLAY1", 10, true), d(r"\\.\DISPLAY5", 50, false)]),
            vec![(1, 10, true), (2, 50, false)]
        );
        assert_eq!(
            got(&[d(r"\\.\DISPLAY5", 50, false), d(r"\\.\DISPLAY1", 10, true)]),
            vec![(1, 10, true), (2, 50, false)]
        );
        // names with no number come last, as they were listed
        assert_eq!(
            got(&[
                d("B", 30, false),
                d("A", 40, false),
                d(r"\\.\DISPLAY5", 50, true)
            ]),
            vec![(1, 50, true), (2, 30, false), (3, 40, false)]
        );
    }

    #[test]
    fn minimized_window_placement_respects_taskbar_offsets_and_stays_inside_target() {
        let from_rect = Rect::new(0, 0, 1920, 1080);
        let from_work = Rect::new(0, 48, 1920, 1080); // 48 px top taskbar
        let to_rect = Rect::new(-1440, 0, 0, 900);
        let to_work = Rect::new(-1380, 0, 0, 900); // 60 px left taskbar, negative origin
        let wp = Rect::new(100, 100, 900, 700);
        let screen = workspace_to_screen(wp, from_rect, from_work);
        assert_eq!(screen, Rect::new(100, 148, 900, 748));
        assert_eq!(screen_to_workspace(screen, from_rect, from_work), wp);

        let moved_wp = moved_minimized_rect(wp, from_rect, from_work, to_rect, to_work);
        let moved_screen = workspace_to_screen(moved_wp, to_rect, to_work);
        assert!(
            to_work.covers(&moved_screen),
            "{moved_screen:?} outside {to_work:?}"
        );
        assert_eq!((moved_screen.width(), moved_screen.height()), (800, 600));

        // empty/degenerate normal placement falls back to a centered box inside target work area
        let empty = moved_minimized_rect(
            Rect::new(0, 0, 0, 0),
            from_rect,
            from_work,
            to_rect,
            to_work,
        );
        let empty_screen = workspace_to_screen(empty, to_rect, to_work);
        assert!(
            to_work.covers(&empty_screen),
            "{empty_screen:?} outside {to_work:?}"
        );
        assert!(empty_screen.width() > 0 && empty_screen.height() > 0);
    }
}
