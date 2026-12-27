//! Window switcher pure logic: the Alt+Tab chord state machine, the window item model, the card
//! grid layout, the selection, and one open session. Ported from RustyFiles
//! `rf-win/src/switcher/*` (MIT); window enumeration, the keyboard hook and the GPUI view stay
//! in the app.

#![forbid(unsafe_code)]

pub mod chord;
pub mod layout;
pub mod mru;
pub mod rules;
pub mod select;
pub mod session;

use std::path::PathBuf;

/// One window of the switcher's list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwitchItem {
    /// Window handle.
    pub hwnd: isize,
    /// Window title.
    pub title: String,
    /// Process id.
    pub pid: u32,
    /// The program, when it can be read.
    pub exe: Option<PathBuf>,
    /// The AppUserModelID of the process's package, for a Store app.
    pub app_id: Option<String>,
    /// What "windows of this app" groups by: the package, else the program, else the process.
    pub group: String,
    /// The window is minimized.
    pub minimized: bool,
    /// A Store app that is suspended on this desktop: listed, no live picture.
    pub suspended: bool,
    /// On another virtual desktop (only listed when asked for).
    pub other_desktop: bool,
}

impl SwitchItem {
    /// Whether the card shows the app's icon in place of a live picture: the desktop compositor
    /// has nothing to show of a window that is minimized, suspended or on another desktop.
    #[must_use]
    pub fn no_live_picture(&self) -> bool {
        self.minimized || self.suspended || self.other_desktop
    }
}
