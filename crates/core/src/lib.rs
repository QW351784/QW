//! arke-core: platform-independent directory model, sorting, filtering, search, thumbnail decoding and the background directory service.
//! No UI framework and no direct Windows API calls (only std and notify), with two exceptions:
//! - `archive` loads Windows' own libarchive (archiveint.dll) or runs its tar.exe for RAR and
//!   compressed tars, so RAR support comes from the copy Windows ships instead of a decoder linked
//!   into Arke.
//! - `winfs`, behind `RealFs`: the folder watcher (`ReadDirectoryChangesW`, see there for why not
//!   notify), folder listings (`GetFileInformationByHandleEx`) and the folder size walk
//!   (`FindFirstFileExW` with large fetches, also for listings of file servers), and telling
//!   network drives apart (`GetDriveTypeW`).

// Tests may unwrap / panic.
#![cfg_attr(
    test,
    expect(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::unwrap_in_result,
        clippy::panic,
        reason = "a failing test should stop right there"
    )
)]

// Translations for user-facing text (type names, error messages). The app picks the locale with rust_i18n::set_locale.
rust_i18n::i18n!("locales", fallback = "en");

/// Tests: how much a piece of code allocates at most. Counted for the whole process, since memory
/// is often freed on another thread than the one that allocated it (decoders hand rows to worker
/// threads), so it is exact only with no other test running at the same time, as under nextest.
#[cfg(test)]
mod alloc_peak {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::sync::atomic::{AtomicIsize, Ordering};

    static NOW: AtomicIsize = AtomicIsize::new(0);
    static PEAK: AtomicIsize = AtomicIsize::new(0);

    struct Counting;

    #[global_allocator]
    static COUNTING: Counting = Counting;

    fn add(bytes: isize) {
        let now = NOW.fetch_add(bytes, Ordering::Relaxed) + bytes;
        PEAK.fetch_max(now, Ordering::Relaxed);
    }

    // SAFETY: every call goes straight to the system allocator; only the counters are added.
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            // SAFETY: the caller's layout, passed on.
            let ptr = unsafe { System.alloc(layout) };
            if !ptr.is_null() {
                add(layout.size().cast_signed());
            }
            ptr
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            // SAFETY: as above.
            let ptr = unsafe { System.alloc_zeroed(layout) };
            if !ptr.is_null() {
                add(layout.size().cast_signed());
            }
            ptr
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            // SAFETY: the caller's pointer and layout, from `alloc` above.
            unsafe { System.dealloc(ptr, layout) };
            add(-layout.size().cast_signed());
        }

        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            // SAFETY: as above.
            let new = unsafe { System.realloc(ptr, layout, new_size) };
            if !new.is_null() {
                add(new_size.cast_signed() - layout.size().cast_signed());
            }
            new
        }
    }

    /// Runs `f` and returns its result with the most bytes allocated at once while it ran, above what was allocated when it started.
    pub(crate) fn during<T>(f: impl FnOnce() -> T) -> (T, usize) {
        let base = NOW.load(Ordering::Relaxed);
        PEAK.store(base, Ordering::Relaxed);
        let out = f();
        let peak = PEAK.load(Ordering::Relaxed);
        (out, (peak - base).max(0).cast_unsigned())
    }
}
// File formats live in arke-formats; they keep their paths here (`arke_core::office`, ...).
pub use arke_formats::{
    design, epub, exif, highlight, markdown, office, photo_header, raw, text, text_lines,
};

pub mod addrcmd;
pub mod aliases;
pub mod apps;
pub mod archive;
pub mod archive_choice;
pub mod archive_fs;
pub mod archive_path;
pub mod archive_service;
pub mod atomic_file;
pub mod auto_cols;
pub mod batch_attr;
pub mod bgra;
pub mod bookmarks;
pub mod bulk_rename;
pub mod calc;
mod checked_file;
pub mod cliphist;
pub mod collate;
pub mod compare;
pub mod content;
pub mod convert_defaults;
pub mod convert_table;
pub mod cut_marks;
pub mod dcjpeg;
pub mod desktop;
pub mod directlook;
pub mod dirsize;
pub mod disk_usage;
pub mod disk_usage_view;
pub mod dock_band_backdrop;
pub mod dock_covered;
pub mod dock_fullscreen;
pub mod dock_gaps;
pub mod dock_ghost;
pub mod dock_icon_shadow;
pub mod dock_iconload;
pub mod dock_icons;
pub mod dock_identity;
pub mod dock_island;
pub mod dock_lang_hint;
pub mod dock_launch;
pub mod dock_model;
pub mod dock_monitors;
pub mod dock_ownpins;
pub mod dock_panel;
pub mod dock_pinorder;
pub mod dock_pins;
pub mod dock_power;
pub mod dock_preview;
pub mod dock_recents;
pub mod dock_reorder;
pub mod dock_resample;
pub mod dock_root;
pub mod dock_searchmark;
pub mod dock_size;
pub mod dock_spring;
pub mod dock_start_pinyin;
pub mod dock_startapps;
pub mod dock_startdrag;
pub mod dock_startpins;
pub mod dock_startrecent;
pub mod dock_startuser;
pub mod dock_status_order;
pub mod dock_system;
pub mod dock_toastpos;
pub mod dock_tone;
pub mod dock_toolbar;
pub mod dock_winmove;
pub mod dock_winops;
pub mod dock_zoomwatch;
pub mod dual_pane;
pub mod duplicates;
pub mod duplicates_view;
pub mod emoji;
pub mod emoji_panel;
pub mod emoji_panel_query;
pub mod emoji_panel_tabs;
pub mod entry;
pub mod failure;
#[cfg(any(test, feature = "test-support"))]
pub mod fake;
pub mod fast_start;
pub mod ferry;
pub mod file_age;
pub mod file_look;
pub mod file_meta;
pub mod filediff;
pub mod filetype;
pub mod filter;
pub mod filter_strip;
pub mod flip_tiles;
pub mod fold_memory;
pub mod folder_handler;
pub mod folder_history;
pub mod folder_pictures;
pub mod folder_shortcut;
pub mod format;
pub mod frecency;
pub mod fs;
pub mod git_status;
pub mod gzip;
pub mod hash;
pub mod hash_verify;
pub mod history;
pub mod hotkey;
pub mod hyperdrive;
pub mod ical;
pub mod index;
pub mod index_query;
pub mod index_service;
pub mod journal;
pub mod keymap_editor;
pub mod last_window;
pub mod launchguard;
pub mod legacynames;
pub mod link;
pub mod list_ime;
pub mod loader;
pub mod look_geometry;
pub mod lost_guard;
pub mod media_duration;
pub mod media_info;
pub mod model;
pub mod name_words;
pub mod namefilter;
pub mod nav_anim;
pub mod navtree;
pub mod net;
pub mod net_speed;
pub mod network_menu;
pub mod new_folders;
pub mod notices;
pub mod notif_panel;
pub mod once;
pub mod openrules;
pub mod organize;
pub mod panecompare;
pub mod path;
pub mod pdf_text;
pub mod photo_meta;
pub mod photos;
mod pinyin;
pub mod previewpane;
pub mod propcols;
pub mod quick_commands;
pub mod quick_jump;
pub mod quick_search_bar_look;
pub mod rank;
pub mod recent_tabs;
pub mod recycle_bin;
pub mod recycle_groups;
pub mod recycle_text;
pub mod remote;
pub mod restart_windows;
pub mod risky_countdown;
pub mod rtl;
pub mod run_mode;
pub mod run_names;
pub mod scrub;
pub mod search;
pub mod search_kinds;
pub mod search_pipe;
pub mod sel_duration;
pub mod select_box;
pub mod selection;
pub mod service;
pub mod settings_find;
pub mod shelf;
pub mod shell_exits;
pub mod shell_merge;
pub mod sidebar_groups;
pub mod site;
pub mod smart_app_control;
pub mod snip;
pub mod snip_plan;
pub mod sort;
pub mod sort_ext;
pub mod sortkeys;
pub mod spring_load;
pub mod stopped_drives;
pub mod swipe;
pub mod switcher;
pub mod switcher_keys;
pub mod sync;
pub mod sync_ext;
pub mod syncstate;
pub mod tags;
pub mod takeover;
pub mod taskbar_groups;
pub mod tc_confirm;
pub mod text_menu;
pub mod textload;
pub mod thumb_cache;
pub mod thumbcache;
pub mod thumbs;
pub mod time;
pub mod timeline;
pub mod toolbar_layout;
pub mod touched;
pub mod transfer;
pub mod transfer_record;
pub mod tray_wire;
pub mod tree;
#[cfg(target_os = "linux")]
mod tree_watch;
pub mod treecompare;
pub mod treemap;
pub mod typeahead;
pub mod undo;
pub mod url_shortcut;
pub mod verify;
#[cfg(windows)]
pub mod version_resource;
pub mod viewer_zoom;
pub mod watches;
pub mod weather;
#[cfg(windows)]
mod wide;
pub mod wildcard;
#[cfg(windows)]
mod winfs;
pub mod wintags;

pub use entry::{Entry, EntryKind};
pub use fs::{Fs, RealFs};
pub use history::{History, Location, NavKind, NavPage};
pub use model::{Delta, DeltaOutcome, DirModel};
pub use search::{RootListing, SearchHit, SearchResults, SearchService};
pub use selection::Selection;
pub use service::{DirService, Gen, IoEvent, ListAhead, ListOptions, ListTiming};
pub use sort::{
    DateSection, DayBuckets, GroupKey, SearchColumn, SearchSort, SortColumn, SortKey, SortSpec,
    name_bucket, size_bucket, sort_search_hits,
};
pub use typeahead::TypeAhead;
#[cfg(windows)]
pub use wide::wide;
#[cfg(windows)]
pub use winfs::check as listing_check;
pub mod calendar;
pub mod dock_appmenu;
pub mod dock_attention;
pub mod dock_badges;
pub mod dock_band;
pub mod dock_clock;
pub mod dock_corners;
pub mod dock_empty_spot;
pub mod dock_grow;
pub mod dock_grow_panels;
pub mod dock_hit;
pub mod dock_hover;
pub mod dock_hyperisland;
pub mod dock_iconpick;
pub mod dock_iconwatch;
pub mod dock_layout;
pub mod dock_linkicon;
pub mod dock_magnify;
pub mod dock_size_live;
pub mod dock_startkeys;
pub mod dock_startlist;
pub mod dock_startpage;
pub mod dock_startpane;
pub mod dock_taskmgr;
pub mod dock_thin;
pub mod dock_tray_order;
pub mod dock_tray_strip;
pub mod dock_tray_tip;
pub mod dock_triggers;
pub mod nav_touch;
pub mod press_activate;
pub mod psd_thumb_matrix;
pub mod settings_transfer;
pub mod sysstatus_inuse;
pub mod sysstatus_netspeed;
pub mod sysstatus_radio;
pub mod toasts_restext;
pub mod viewers_csv;
pub mod viewers_hex;

pub(crate) mod fast {
    pub(crate) type Map<K, V> = std::collections::HashMap<K, V, foldhash::fast::RandomState>;
    pub(crate) fn map_with_capacity<K, V>(capacity: usize) -> Map<K, V> {
        Map::with_capacity_and_hasher(capacity, foldhash::fast::RandomState::default())
    }
    pub(crate) type Set<K> = std::collections::HashSet<K, foldhash::fast::RandomState>;
    pub(crate) fn set_with_capacity<K>(capacity: usize) -> Set<K> {
        Set::with_capacity_and_hasher(capacity, foldhash::fast::RandomState::default())
    }
}
