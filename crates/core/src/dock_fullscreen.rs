//! Pure full-screen foreground classification: screenshot overlays, shell classes, borderless games, maximised frames and display-mode change rules.
//! Win32 foreground/monitor/process queries and live Z-order band reads stay in the Windows application layer.

#![forbid(unsafe_code)]
#![allow(missing_docs, reason = "ported upstream pure full-screen rules")]
#![allow(
    clippy::case_sensitive_file_extension_comparisons,
    clippy::disallowed_types,
    clippy::needless_continue,
    clippy::struct_excessive_bools,
    reason = "ported upstream dock logic preserves its original algorithms; API awaits Windows app wiring"
)]
use crate::dock_layout::Rect;
use std::sync::RwLock;

/// Programs whose windows never count as full-screen applications, whatever they cover (setting `dock_fullscreen_ignored_apps`):
/// a DAW that paints its own title bar over the whole monitor, a screenshot tool's overlay. Lower-case file names, `.exe` added.
static IGNORED: RwLock<Vec<String>> = RwLock::new(Vec::new());

/// Parses the setting's text: file names separated by commas or semicolons, `.exe` optional, case ignored.
pub fn parse_ignored(list: &str) -> Vec<String> {
    list.split([',', ';'])
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .map(|s| {
            if s.ends_with(".exe") {
                s
            } else {
                format!("{s}.exe")
            }
        })
        .collect()
}

/// Sets the programs the full-screen test leaves alone (see [`IGNORED`]).
pub fn set_ignored_apps(list: &str) {
    let parsed = parse_ignored(list);
    if let Ok(mut g) = IGNORED.write() {
        *g = parsed;
    }
}

/// What the decision needs to know about the window in front.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Foreground {
    pub rect: Rect,
    /// A window of a program the user listed in `dock_fullscreen_ignored_apps`: never full screen.
    pub ignored: bool,
    /// The desktop, the taskbar, the Start menu or another piece of the shell.
    pub shell: bool,
    /// A window of this process (the islands themselves, the app's own windows).
    pub own: bool,
    /// Has both the border and the dialog-frame style bits that make a title bar (`WS_CAPTION`).
    pub caption: bool,
    /// Is maximised (`WS_MAXIMIZE`) and has a sizing frame (`WS_THICKFRAME`): an ordinary maximised window, however it paints its
    /// own title bar. Not one that belongs to another window ([`is_ordinary_maximized`]).
    pub maximized_frame: bool,
    /// A `WS_POPUP` window without a sizing frame (`WS_THICKFRAME`): games in borderless full-screen mode (such as SDL / Source 2)
    /// may keep `WS_CAPTION` bits in `GWL_STYLE` while covering the monitor as a borderless popup.
    pub borderless_popup: bool,
    /// Has the style bits of a title bar but no room for one ([`is_frameless`]).
    pub frameless: bool,
    /// An `ApplicationFrameWindow`: the frame every UWP app lives in.
    pub uwp_frame: bool,
    /// A screen-capture program's overlay ([`is_capture_overlay`]).
    pub capture: bool,
}

/// The programs whose screenshot overlay covers the monitor for a moment and takes the foreground (Win+Shift+S, Print Screen):
/// Windows 11's Snipping Tool, the older screen clipping host and Snip & Sketch. Windows' taskbar and its open flyouts stay as they
/// are under that overlay, and so a screenshot is expected to show the dock as it is: hiding it for "a full-screen app" took it out
/// of every screenshot. Matched by the program's file name (the overlay's class, `XamlWindow`, is any WinUI 3 app's). Print Screen
/// may belong to another program than Windows' own: Photoshop Express (`PSExpressCore.exe`, whose "ScreenshotWindow" is a
/// borderless topmost window on every monitor, seen on a user's PC where Print Screen closed the open panel), and the capture tools
/// people bind to it in its place (issue 2819: PixPin's shortcut took the foreground while its overlay was up, and the dock went out
/// of the picture with the area the user was picking).
///
/// Click to Do (`ClickToDo.exe`, Copilot+ PCs) is the same kind of overlay: Windows lays it over every monitor for a moment at each
/// press of the Windows key, and the docks of the other monitors blinked with it (issue 6110, found by the reporter).
pub const CAPTURE_EXES: [&str; 10] = [
    "SnippingTool.exe",
    "ScreenClippingHost.exe",
    "ScreenSketch.exe",
    "PSExpressCore.exe",
    "ShareX.exe",
    "Greenshot.exe",
    "Lightshot.exe",
    "flameshot.exe",
    "PixPin.exe",
    "ClickToDo.exe",
];

/// Whether `path` (a program's path or file name) is one of [`CAPTURE_EXES`].
pub fn is_capture_exe(path: &str) -> bool {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    CAPTURE_EXES.iter().any(|e| e.eq_ignore_ascii_case(name))
}

/// The frame window of every UWP app.
pub const UWP_FRAME_CLASS: &str = "ApplicationFrameWindow";

/// Window classes of the shell: they may cover the whole screen without being a full-screen application.
///
/// `Shell_LightDismissOverlay` is the invisible, click-catching sheet Windows lays over every monitor behind the clipboard (Win+V)
/// and emoji (Win+.) panels so a click outside closes them: it covers the screen without a title bar, so it looked like a full-screen
/// program and the dock hid on the monitors where the panel was not (issues 1538, 1695).
///
/// `#32769` is the desktop window itself, the root of every other: visible, without a title bar, as large as the primary monitor. No
/// walk over the windows meets it, but a chain of owners can end at it: Zoom makes it the owner of its thumbnail's windows while the
/// meeting is minimised, so the thumbnail in front was taken for a dialog of a full-screen Zoom (issue 2944).
pub const SHELL_CLASSES: [&str; 12] = [
    "#32769",
    "Shell_LightDismissOverlay",
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Windows.UI.Core.CoreWindow",
    "XamlExplorerHostIslandWindow",
    "MultitaskingViewFrame",
    // During Win+Ctrl+Left/Right the centre probe can hit Explorer's borderless switcher on each monitor (#2675).
    "VirtualDesktopHotkeySwitcher",
    // Win+Comma puts a monitor-sized Peek overlay in the foreground (#2675, #2676).
    "LivePreview",
    "TaskListThumbnailWnd",
];

/// Whether `class` (a window class name) belongs to the shell.
pub fn is_shell_class(class: &str) -> bool {
    SHELL_CLASSES.iter().any(|c| c.eq_ignore_ascii_case(class))
}

/// The decision: `fg` is the window in front (`None`: nothing is, or it could not be read), `monitor` the primary monitor's whole
/// rectangle (not its work area).
pub fn is_fullscreen(fg: Option<&Foreground>, monitor: Rect) -> bool {
    let Some(fg) = fg else { return false };
    if fg.shell || fg.own || fg.ignored || fg.maximized_frame || fg.capture {
        return false;
    }
    if monitor.width() <= 0 || monitor.height() <= 0 || !fg.rect.covers(&monitor) {
        return false;
    }
    // a title bar means an ordinary window that happens to reach the edges - except a UWP app's frame fitting the monitor exactly,
    // or a borderless WS_POPUP without a sizing frame (e.g. SDL / Source 2 games keeping WS_CAPTION in borderless full-screen mode),
    // or a window whose title bar bits take no room, over exactly the monitor (issue 6290)
    !fg.caption
        || (fg.uwp_frame && fg.rect == monitor)
        || fg.borderless_popup
        || (fg.frameless && fg.rect == monitor)
}

/// `WS_CAPTION` is `WS_BORDER | WS_DLGFRAME`: both bits make a title bar.
pub const WS_CAPTION_BITS: u32 = 0x00C0_0000;

pub fn has_caption(style: u32) -> bool {
    style & WS_CAPTION_BITS == WS_CAPTION_BITS
}

const WS_POPUP: u32 = 0x8000_0000;
const WS_MAXIMIZE: u32 = 0x0100_0000;
const WS_THICKFRAME: u32 = 0x0004_0000;
const WS_MAXIMIZEBOX: u32 = 0x0001_0000;
const WS_EX_DLGMODALFRAME: u32 = 0x0000_0001;
const WS_EX_TOOLWINDOW_BIT: u32 = 0x0000_0080;
const WS_EX_APPWINDOW_BIT: u32 = 0x0004_0000;

/// A maximised window with a sizing frame (see [`Foreground::maximized_frame`]).
pub fn has_maximized_frame(style: u32) -> bool {
    style & (WS_MAXIMIZE | WS_THICKFRAME) == (WS_MAXIMIZE | WS_THICKFRAME)
}

/// Whether a maximised window with a sizing frame is an ordinary one. Not when it has no title bar and belongs to another window
/// (`owned`): dandanplay shows a video full screen in a second window like that, over its own main window, which stays as it is
/// (issue 5927). A program's main window has no owner, however it paints its title bar.
pub fn is_ordinary_maximized(style: u32, owned: bool) -> bool {
    has_maximized_frame(style) && (!owned || has_caption(style))
}

/// A `WS_POPUP` window without a sizing frame (`WS_THICKFRAME`) (see [`Foreground::borderless_popup`]).
pub fn is_borderless_popup(style: u32) -> bool {
    (style & WS_POPUP) != 0 && (style & WS_THICKFRAME) == 0
}

/// A window that can be neither sized nor is maximised, and whose client area is the whole window: nothing is left for a title bar,
/// whatever its style says. Longshot keeps `WS_CAPTION` without `WS_POPUP` on its full-screen window, on purpose, against a fault of a
/// graphics driver (issue 6290). A program that paints its own title bar this way keeps the sizing frame.
pub fn is_frameless(style: u32, window: Rect, client: Rect) -> bool {
    style & (WS_THICKFRAME | WS_MAXIMIZE) == 0 && client == window
}

/// Whether a non-fullscreen window looks like an auxiliary dialog/popup/panel (settings, subtitle picker, context menu)
/// rather than an independent top-level app window (such as a second browser window or another UWP app sharing
/// `ApplicationFrameHost.exe`).
pub fn is_auxiliary_window(class: &str, style: u32, ex_style: u32, has_owner: bool) -> bool {
    if !has_owner && class.eq_ignore_ascii_case(UWP_FRAME_CLASS) {
        return false;
    }
    if class == "#32770" {
        return true;
    }
    if ex_style & (WS_EX_DLGMODALFRAME | WS_EX_TOOLWINDOW_BIT) != 0 {
        return true;
    }
    if style & WS_POPUP != 0 {
        return true;
    }
    if ex_style & WS_EX_APPWINDOW_BIT != 0 {
        return false;
    }
    has_owner || (style & WS_MAXIMIZEBOX) == 0
}

/// Classification of one visible top-level window behind a foreground auxiliary popup on the same monitor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BehindWindow {
    /// Same process and full-screen on this monitor.
    SameAppFullscreen,
    /// Same process, not full-screen (e.g. a parent dialog behind a nested font/file picker).
    SameAppOther,
    /// A window of a different process or the desktop covering the monitor: stops the search.
    OtherBlocker,
}

/// Pure rule for walking windows directly behind an auxiliary popup of the same process: keeps full-screen
/// active only when a full-screen window of the same app sits directly behind it with no foreign app in between.
pub fn same_app_fullscreen_behind(behind: &[BehindWindow]) -> bool {
    for &w in behind {
        match w {
            BehindWindow::SameAppFullscreen => return true,
            BehindWindow::SameAppOther => continue,
            BehindWindow::OtherBlocker => return false,
        }
    }
    false
}

/// Whether two display modes (width, height) differ, a mode that could not be read (0 by 0) never counting as a change.
pub fn mode_differs(current: (u32, u32), saved: (u32, u32)) -> bool {
    current.0 > 0 && current.1 > 0 && saved.0 > 0 && saved.1 > 0 && current != saved
}

/// Windows Z-order band (`GetWindowBand`) for ordinary desktop windows.
pub const ZBID_DESKTOP: u32 = 1;
/// Z-order band for an inactive full-screen Store (UWP) app.
pub const ZBID_IMMERSIVE_INACTIVEMOBODY: u32 = 8;
/// Z-order band for an active full-screen Store (UWP) app.
pub const ZBID_IMMERSIVE_ACTIVEMOBODY: u32 = 10;

/// Whether a Z-order band belongs to a full-screen Microsoft Store (UWP) app.
/// Windows moves full-screen Store apps out of `ZBID_DESKTOP` into these bands, where `EnumWindows`
/// from a desktop process omits them and a desktop-band `HWND_TOPMOST` window cannot paint over them.
pub const fn is_immersive_app_band(band: u32) -> bool {
    matches!(
        band,
        ZBID_IMMERSIVE_INACTIVEMOBODY | ZBID_IMMERSIVE_ACTIVEMOBODY
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const MON: Rect = Rect::new(0, 0, 1920, 1080);

    fn fg(rect: Rect) -> Foreground {
        Foreground {
            rect,
            ignored: false,
            shell: false,
            own: false,
            caption: false,
            maximized_frame: false,
            borderless_popup: false,
            frameless: false,
            uwp_frame: false,
            capture: false,
        }
    }

    #[test]
    fn a_screenshot_overlay_is_never_full_screen() {
        // (Snipping Tool's overlay: a borderless window over the whole monitor, in front while the user picks the area)
        assert!(!is_fullscreen(
            Some(&Foreground {
                capture: true,
                ..fg(MON)
            }),
            MON
        ));
    }

    #[test]
    fn capture_programs_are_known_by_their_file_name() {
        assert!(is_capture_exe(
            r"C:\Program Files\WindowsApps\Microsoft.ScreenSketch_11.2609.15.0_x64__8wekyb3d8bbwe\SnippingTool\SnippingTool.exe"
        ));
        assert!(is_capture_exe("snippingtool.EXE"));
        assert!(is_capture_exe(
            r"C:\Windows\SystemApps\x\ScreenClippingHost.exe"
        ));
        assert!(!is_capture_exe(r"C:\Windows\notepad.exe"));
        assert!(!is_capture_exe("SnippingToolX.exe"));
        // (Print Screen bound to Photoshop Express)
        assert!(is_capture_exe(
            r"C:\Program Files\WindowsApps\AdobeSystemsIncorporated.AdobePhotoshopExpress_6.11.0.0_x64__mtcwf2zmmt10c\PSExpressCore.exe"
        ));
        assert!(is_capture_exe("sharex.exe"));
        // (issue 2819: PixPin's screenshot shortcut)
        assert!(is_capture_exe(r"C:\Program Files\PixPin\PixPin.exe"));
        // (issue 6110: Windows' Click to Do overlay at the Windows key)
        assert!(is_capture_exe("ClickToDo.exe"));
    }

    #[test]
    fn the_clipboard_panels_click_catcher_is_not_a_full_screen_program() {
        assert!(is_shell_class("Shell_LightDismissOverlay"));
        // (what was measured: a 4000 px popup without a caption from ShellAppRuntime, over the whole primary monitor)
        let mut f = fg(Rect::new(-618, -618, 3382, 3382));
        f.caption = false;
        f.shell = is_shell_class("Shell_LightDismissOverlay");
        assert!(!is_fullscreen(Some(&f), Rect::new(0, 0, 2560, 1440)));
    }

    #[test]
    fn a_game_with_title_bar_bits_and_no_title_bar_is_full_screen() {
        // Longshot's window (issue 6290): WS_CAPTION, WS_SYSMENU and WS_MINIMIZEBOX, no WS_POPUP
        let style = 0x14CA_0000;
        assert!(has_caption(style) && !is_borderless_popup(style));
        assert!(is_frameless(style, MON, MON));
        // a real title bar takes its room from the client area
        assert!(!is_frameless(style, MON, Rect::new(0, 31, 1920, 1080)));
        // a program that paints its own title bar can be sized, or is maximised
        assert!(!is_frameless(style | WS_THICKFRAME, MON, MON));
        assert!(!is_frameless(style | WS_MAXIMIZE, MON, MON));
        let game = Foreground {
            caption: true,
            frameless: true,
            ..fg(MON)
        };
        assert!(is_fullscreen(Some(&game), MON));
        assert!(!is_fullscreen(
            Some(&Foreground {
                frameless: false,
                ..game
            }),
            MON
        ));
        // reaching past the monitor's edges it is a window somebody made large
        assert!(!is_fullscreen(
            Some(&Foreground {
                rect: Rect::new(-8, -8, 1928, 1088),
                ..game
            }),
            MON
        ));
    }

    #[test]
    fn switching_virtual_desktops_does_not_hide_the_dock_on_any_monitor() {
        // Explorer covered each of three monitors with a separate popup (#2675).
        for left in [-1920, 0, 1920] {
            let monitor = Rect::new(left, 0, left + 1920, 1080);
            let popup = Foreground {
                borderless_popup: true,
                ..fg(monitor)
            };
            assert!(is_fullscreen(Some(&popup), monitor));
            let switcher = Foreground {
                shell: is_shell_class("VirtualDesktopHotkeySwitcher"),
                ..popup
            };
            assert!(!is_fullscreen(Some(&switcher), monitor));
        }
    }

    #[test]
    fn peeking_at_the_desktop_does_not_hide_the_dock() {
        let peek = Foreground {
            shell: is_shell_class("LivePreview"),
            borderless_popup: true,
            ..fg(MON)
        };
        assert!(!is_fullscreen(Some(&peek), MON));
    }

    #[test]
    fn a_game_covering_the_monitor_is_full_screen() {
        assert!(is_fullscreen(Some(&fg(MON)), MON));
        // a borderless window a few px bigger than the monitor
        assert!(is_fullscreen(Some(&fg(Rect::new(-1, -1, 1921, 1081))), MON));
    }

    #[test]
    fn an_ordinary_or_smaller_window_is_not() {
        assert!(
            !is_fullscreen(Some(&fg(Rect::new(0, 0, 1920, 1032))), MON),
            "a maximised window above the taskbar"
        );
        assert!(!is_fullscreen(
            Some(&fg(Rect::new(100, 100, 900, 700))),
            MON
        ));
        assert!(
            !is_fullscreen(Some(&fg(Rect::new(-32000, -32000, -31840, -31972))), MON),
            "a minimised window"
        );
        assert!(!is_fullscreen(None, MON));
    }

    #[test]
    fn a_maximised_window_with_a_title_bar_is_not_even_without_a_taskbar() {
        // with the Windows taskbar on auto-hide a maximised window reaches the monitor's edges
        let max = Foreground {
            caption: true,
            ..fg(Rect::new(-8, -8, 1928, 1088))
        };
        assert!(!is_fullscreen(Some(&max), MON));
    }

    #[test]
    fn a_frameless_maximised_window_is_not_full_screen_either() {
        // Electron / Qt windows without a title bar: maximised with a sizing frame, grown by the frame past the monitor
        let max = Foreground {
            maximized_frame: true,
            ..fg(Rect::new(-8, -8, 1928, 1088))
        };
        assert!(!is_fullscreen(Some(&max), MON));
        // a game's borderless window has no sizing frame, whatever else it has
        assert!(is_fullscreen(Some(&fg(Rect::new(0, 0, 1920, 1080))), MON));
    }

    /// Issue 5927: dandanplay's full-screen video, as the reporter measured it (style 0x170F0000, owned by the main window, 7 px past
    /// every edge of the monitor).
    #[test]
    fn a_maximised_window_without_a_title_bar_that_belongs_to_another_is_full_screen() {
        let video = 0x170F_0000u32;
        assert!(has_maximized_frame(video) && !has_caption(video));
        assert!(!is_ordinary_maximized(video, true));
        assert!(
            is_ordinary_maximized(video, false),
            "a frameless program's own main window"
        );
        assert!(
            is_ordinary_maximized(video | WS_CAPTION_BITS, true),
            "a maximised dialog with a title bar"
        );
        let w = Foreground {
            maximized_frame: is_ordinary_maximized(video, true),
            ..fg(Rect::new(-7, -7, 1927, 1087))
        };
        assert!(is_fullscreen(Some(&w), MON));
    }

    #[test]
    fn a_full_screen_uwp_app_keeps_its_title_bar_but_fits_the_monitor_exactly() {
        let uwp = |rect| Foreground {
            caption: true,
            uwp_frame: true,
            ..fg(rect)
        };
        assert!(is_fullscreen(Some(&uwp(MON)), MON));
        // maximised: a few px outside the monitor, not full screen
        assert!(!is_fullscreen(
            Some(&uwp(Rect::new(-8, -8, 1928, 1088))),
            MON
        ));
        // an ordinary window with a title bar that fits the monitor exactly is still not
        assert!(!is_fullscreen(
            Some(&Foreground {
                caption: true,
                ..fg(MON)
            }),
            MON
        ));
    }

    #[test]
    fn a_borderless_popup_game_keeping_caption_is_full_screen() {
        // e.g. Dota 2 / SDL_app borderless full-screen (style 0x96CA0000: WS_POPUP | WS_CAPTION, no WS_THICKFRAME)
        let style = 0x96CA_0000u32;
        assert!(has_caption(style));
        assert!(!has_maximized_frame(style));
        assert!(is_borderless_popup(style));
        assert!(
            !is_borderless_popup(style | WS_THICKFRAME),
            "a resizable popup with a sizing frame is not borderless"
        );

        let game = |rect| Foreground {
            caption: true,
            borderless_popup: true,
            ..fg(rect)
        };
        assert!(is_fullscreen(Some(&game(MON)), MON));
        assert!(is_fullscreen(
            Some(&game(Rect::new(-1, -1, 1921, 1081))),
            MON
        ));
        assert!(
            !is_fullscreen(Some(&game(Rect::new(100, 100, 900, 700))), MON),
            "a smaller popup dialog is not full screen"
        );
    }

    #[test]
    fn an_ignored_program_is_never_full_screen() {
        // FL Studio: a borderless WS_POPUP painting its own title bar over the whole monitor
        assert!(!is_fullscreen(
            Some(&Foreground {
                ignored: true,
                borderless_popup: true,
                ..fg(MON)
            }),
            MON
        ));
    }

    #[test]
    fn the_ignored_list_is_parsed_leniently() {
        assert_eq!(
            parse_ignored(" FL64.exe, lightshot ;; Game.EXE "),
            ["fl64.exe", "lightshot.exe", "game.exe"]
        );
        assert!(parse_ignored("  ").is_empty());
    }

    #[test]
    fn the_desktop_the_shell_and_ourselves_are_never_full_screen() {
        assert!(!is_fullscreen(
            Some(&Foreground {
                shell: true,
                ..fg(MON)
            }),
            MON
        ));
        assert!(!is_fullscreen(
            Some(&Foreground {
                own: true,
                ..fg(MON)
            }),
            MON
        ));
    }

    #[test]
    fn only_the_primary_monitor_counts() {
        // a game on a second monitor to the right does not cover the primary one
        assert!(!is_fullscreen(
            Some(&fg(Rect::new(1920, 0, 3840, 1080))),
            MON
        ));
        // a degenerate monitor never makes everything full screen
        assert!(!is_fullscreen(Some(&fg(MON)), Rect::new(0, 0, 0, 0)));
    }

    #[test]
    fn immersive_app_bands_are_recognized() {
        assert!(is_immersive_app_band(ZBID_IMMERSIVE_INACTIVEMOBODY));
        assert!(is_immersive_app_band(ZBID_IMMERSIVE_ACTIVEMOBODY));
        assert!(!is_immersive_app_band(ZBID_DESKTOP));
        assert!(!is_immersive_app_band(3));
        assert!(!is_immersive_app_band(16));
    }

    #[test]
    fn shell_classes_and_styles() {
        assert!(is_shell_class("Progman"));
        assert!(is_shell_class("workerw"));
        assert!(is_shell_class("Shell_TrayWnd"));
        assert!(!is_shell_class("Chrome_WidgetWin_1"));
        assert!(has_caption(0x00C0_0000 | 0x1000_0000));
        assert!(!has_caption(0x8000_0000)); // WS_POPUP alone
        assert!(!has_caption(0x0080_0000)); // WS_BORDER alone
        assert!(has_maximized_frame(0x0100_0000 | 0x0004_0000 | 0x1000_0000));
        assert!(
            !has_maximized_frame(0x0100_0000),
            "maximised without a sizing frame (a game)"
        );
        assert!(
            !has_maximized_frame(0x0004_0000),
            "a sizing frame without being maximised"
        );
    }

    #[test]
    fn auxiliary_window_distinguishes_popups_from_independent_app_windows() {
        let normal_app = WS_CAPTION_BITS | WS_THICKFRAME | WS_MAXIMIZEBOX;
        assert!(
            is_auxiliary_window("#32770", normal_app, 0, false),
            "standard Win32 dialog (e.g. Preferences / Open File)"
        );
        assert!(
            is_auxiliary_window("PotPlayer64", normal_app, WS_EX_DLGMODALFRAME, false),
            "modal dialog frame"
        );
        assert!(
            is_auxiliary_window("PotPlayer64", normal_app, WS_EX_TOOLWINDOW_BIT, false),
            "floating tool panel"
        );
        assert!(
            is_auxiliary_window("PotPlayer64", WS_POPUP, 0, false),
            "custom skin popup"
        );
        assert!(
            is_auxiliary_window("PotPlayer64", normal_app, 0, true),
            "owned resizable panel without WS_EX_APPWINDOW"
        );
        assert!(
            is_auxiliary_window("PotPlayer64", WS_CAPTION_BITS, 0, false),
            "non-maximizable unowned settings dialog"
        );

        assert!(
            !is_auxiliary_window("Chrome_WidgetWin_1", normal_app, 0, false),
            "independent second browser window"
        );
        assert!(
            !is_auxiliary_window("PotPlayer64", WS_CAPTION_BITS, WS_EX_APPWINDOW_BIT, false),
            "explicit taskbar app window"
        );
        assert!(
            !is_auxiliary_window("PotPlayer64", normal_app, WS_EX_APPWINDOW_BIT, true),
            "hidden-owner taskbar app window"
        );
        assert!(
            !is_auxiliary_window(UWP_FRAME_CLASS, WS_CAPTION_BITS, 0, false),
            "independent UWP app sharing ApplicationFrameHost PID"
        );
    }

    #[test]
    fn same_app_popup_keeps_fullscreen_only_when_same_app_fullscreen_is_directly_behind() {
        assert!(same_app_fullscreen_behind(&[
            BehindWindow::SameAppFullscreen
        ]));
        assert!(
            same_app_fullscreen_behind(&[
                BehindWindow::SameAppOther,
                BehindWindow::SameAppFullscreen
            ]),
            "nested dialog (e.g. Font picker -> Preferences -> fullscreen video)"
        );
        assert!(
            !same_app_fullscreen_behind(&[
                BehindWindow::OtherBlocker,
                BehindWindow::SameAppFullscreen
            ]),
            "an unrelated app sits between this popup and the fullscreen window"
        );
        assert!(!same_app_fullscreen_behind(&[
            BehindWindow::SameAppOther,
            BehindWindow::OtherBlocker
        ]));
        assert!(!same_app_fullscreen_behind(&[]));
    }

    /// Read-only: the live read of the window in front is self-consistent (a rectangle that is not inverted, or no window at all).
    #[test]
    fn a_changed_display_mode_counts_only_when_both_modes_were_read() {
        assert!(mode_differs((1440, 1080), (2560, 1440)));
        assert!(!mode_differs((2560, 1440), (2560, 1440)));
        assert!(!mode_differs((0, 0), (2560, 1440)));
        assert!(!mode_differs((1440, 1080), (0, 0)));
    }
}
