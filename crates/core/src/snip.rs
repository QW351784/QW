//! Screen snip pure logic: the virtual-screen geometry, the overlay pointer/key model, in-memory
//! BGRA frames and region cuts, DIB/DIBV5/PNG clipboard encoding, and file naming/saving.
//! Ported from RustyFiles `rf-win/src/snip/{geom,model,frame,encode,save}.rs` (MIT); screen
//! capture, overlay windows, clipboard calls and known-folder/clock lookups stay in the app.

#![forbid(unsafe_code)]

pub mod capture;
pub mod clip;
pub mod encode;
pub mod escape;
pub mod finish;
pub mod frame;
pub mod geom;
pub mod model;
pub mod place;
pub mod save;
