//! Pure window-filter rule for the snip's window-pick mode: which enumerated windows may be
//! pointed at. GDI screen capture, DWM frame bounds and window enumeration stay in the app.
//!
//! Ported from RustyFiles `rf-win/src/snip/capture.rs` (MIT).

use crate::desktop::geom::Rect;

/// What is known of a window when the list decides whether the window mode may pick it.
#[expect(
    clippy::struct_excessive_bools,
    reason = "window probe mirrors independent Win32 window properties one field each"
)]
#[derive(Clone, Debug)]
pub struct Probe<'a> {
    /// `IsWindowVisible` reported true.
    pub visible: bool,
    /// `IsIconic` reported true.
    pub minimized: bool,
    /// Hidden by DWM although "visible" (a window on another virtual desktop, a suspended
    /// app's frame).
    pub cloaked: bool,
    /// Has `WS_EX_TOOLWINDOW`.
    pub tool_window: bool,
    /// Has `WS_EX_NOACTIVATE`.
    pub no_activate: bool,
    /// Has a non-empty title.
    pub has_title: bool,
    /// Window class name.
    pub class: &'a str,
    /// Frame bounds the user actually sees, in screen coordinates.
    pub rect: Rect,
    /// One of our desktop cover windows.
    pub is_cover: bool,
}

/// Whether the window-pick mode may select the window. Desktop shells (`Progman`, `WorkerW`),
/// hidden/minimized/cloaked windows, our covers, untitled tool/never-activated helpers and
/// slivers smaller than 8 by 8 pixels are rejected.
pub fn accept(p: &Probe) -> bool {
    if !p.visible || p.minimized || p.cloaked || p.is_cover {
        return false;
    }
    // The desktop itself (its icons window and wallpaper host) is not "a window" to snip:
    // the region mode takes it.
    if matches!(p.class, "Progman" | "WorkerW") {
        return false;
    }
    // Tool windows without a title are the invisible helpers programs keep (and our own
    // islands): nothing to point at.
    if (p.tool_window || p.no_activate) && !p.has_title {
        return false;
    }
    // A sliver is a leftover of something else, not a window to pick.
    p.rect.width() >= 8 && p.rect.height() >= 8
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(class: &str) -> Probe<'_> {
        Probe {
            visible: true,
            minimized: false,
            cloaked: false,
            tool_window: false,
            no_activate: false,
            has_title: true,
            class,
            rect: Rect::new(0, 0, 800, 600),
            is_cover: false,
        }
    }

    #[test]
    fn an_ordinary_window_is_picked() {
        assert!(accept(&probe("Notepad")));
    }

    #[test]
    fn hidden_minimized_cloaked_and_cover_windows_are_not() {
        let mut p = probe("Notepad");
        p.visible = false;
        assert!(!accept(&p));
        let mut p = probe("Notepad");
        p.minimized = true;
        assert!(!accept(&p));
        let mut p = probe("ApplicationFrameWindow");
        p.cloaked = true;
        assert!(!accept(&p), "a window on another virtual desktop");
        let mut p = probe("GPUI");
        p.is_cover = true;
        assert!(!accept(&p));
    }

    #[test]
    fn the_desktop_windows_are_not_picked() {
        assert!(!accept(&probe("Progman")));
        assert!(!accept(&probe("WorkerW")));
    }

    #[test]
    fn untitled_helper_windows_and_slivers_are_not_picked() {
        let mut p = probe("X");
        p.tool_window = true;
        p.has_title = false;
        assert!(!accept(&p));
        p.has_title = true;
        assert!(accept(&p), "a titled tool window is a real one (a palette)");
        let mut q = probe("X");
        q.no_activate = true;
        q.has_title = false;
        assert!(!accept(&q));
        let mut s = probe("X");
        s.rect = Rect::new(0, 0, 5, 600);
        assert!(!accept(&s));
        s.rect = Rect::new(0, 0, 8, 8);
        assert!(accept(&s));
    }
}
