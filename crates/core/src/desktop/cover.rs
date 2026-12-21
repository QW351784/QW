//! The decisions of "cover mode": our desktop drawn in one borderless window per monitor, laid over
//! Explorer's desktop while Explorer is still the shell. Nothing here touches the system; the Win32
//! layer carries the decisions out.
//!
//! Ported from RustyFiles `rf-core/desktop/cover/` (MIT): `geometry`, `zorder`, `activation`, `plan`,
//! `bare`, `showdesktop`.

pub mod activation;
pub mod bare;
pub mod geometry;
pub mod plan;
pub mod showdesktop;
pub mod zorder;

/// A window handle as the rest of the code carries it (`HWND.0 as isize`).
pub type Hwnd = isize;
