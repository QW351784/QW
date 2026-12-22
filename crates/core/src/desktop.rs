//! The model of the desktop that QW draws itself: what is on the wallpaper and where each icon sits.
//! Nothing here touches the system: the registry is read through [`registry::RegRead`], folders through
//! the app layer, so every rule is tested on plain data.
//! Ported so far from RustyFiles `rf-core/desktop/`: `geom`, `corners`, `registry`, `virtuals`, `grid`, `placement`, `wallpaper`, `store`, `cover`, `items`, `layout`, `arrival`, `import`, plus rf-app pure desktop helpers `tile`, `select`, `typeahead`, `size_keys`, `menupoint` (MIT).

pub mod arrival;
pub mod corners;
pub mod cover;
pub mod geom;
pub mod grid;
pub mod import;
pub mod items;
pub mod layout;
pub mod menupoint;
pub mod placement;
pub mod registry;
pub mod select;
pub mod size_keys;
pub mod store;
pub mod tile;
pub mod typeahead;
pub mod virtuals;
pub mod wallpaper;

pub use geom::{Rect, Rgb, Size};
