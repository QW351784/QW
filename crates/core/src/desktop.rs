//! The model of the desktop that QW draws itself: what is on the wallpaper and where each icon sits.
//! Nothing here touches the system: the registry is read through [`registry::RegRead`], folders through
//! the app layer, so every rule is tested on plain data.
//! Ported so far from RustyFiles `rf-core/desktop/`: `geom`, `corners`, `registry`, `virtuals`, `grid`, `placement`, `wallpaper`, `store`, `cover`, `items`, `layout`, `arrival`, `import`, plus rf-app pure desktop helpers `tile`, `select`, `typeahead`, `size_keys`, `menupoint`, `label`, `geometry`, `drop`, `names`, `links`, `rename_check`, `policy`, `menu_plan`, `label_shadow` (MIT).

pub mod arrival;
pub mod corners;
pub mod cover;
pub mod cover_activation;
pub mod drop;
pub mod geom;
pub mod geometry;
pub mod grid;
pub mod import;
pub mod items;
pub mod label;
pub mod label_shadow;
pub mod layout;
pub mod links;
pub mod menu_plan;
pub mod menupoint;
pub mod names;
pub mod placement;
pub mod policy;
pub mod registry;
pub mod rename_check;
pub mod select;
pub mod size_keys;
pub mod store;
pub mod tile;
pub mod typeahead;
pub mod virtuals;
pub mod wallpaper;

pub use geom::{Rect, Rgb, Size};
