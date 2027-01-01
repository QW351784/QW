//! The rows about files and folders: what the list shows and how clicking and moving around
//! behave (Browsing), copying, moving and deleting (File operations), and the external copy and
//! preview programs (Integration). The page's own state here is those programs' command lines.

use std::borrow::Cow;

use gpui::{AnyElement, ClickEvent, Context, Entity, Focusable as _, Window, div, prelude::*};
use rust_i18n::t;

use super::rows::{
    card, choice, command_field, set, sub_row, sub_row_with, switch, text_button, two_controls,
};
use super::{Page, SettingsPanel};
use arke_core::nav_anim::FolderAnimPref;
use arke_core::previewpane::PreviewPos;

use crate::assets::Icon;
use crate::explorer::drop_policy::DragDefault;
use crate::settings::{NavScope, Settings, SettingsStore};
use crate::text_input::{InputEvent, TextInput};
use crate::theme;

/// A row with a switch for one on/off setting.
macro_rules! on_off_row {
    ($name:ident, $icon:expr, $title:expr, $desc:expr, $id:literal, $field:ident) => {
        pub(super) fn $name(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
            card(
                $icon,
                $title,
                $desc,
                switch($id, p.s.$field, |st| st.$field = !st.$field),
            )
        }
    };
}

/// A line of the card above, with a switch for one on/off setting.
macro_rules! on_off_line {
    ($name:ident, $title:expr, $desc:expr, $id:literal, $field:ident) => {
        pub(super) fn $name(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
            sub_row_with(
                $title,
                $desc,
                switch($id, p.s.$field, |st| st.$field = !st.$field),
            )
        }
    };
}

// Browsing › Shown items: hidden items with what else counts as hidden, then the rest.
on_off_row!(
    show_hidden,
    Icon::EyeOff,
    t!("settings.show_hidden"),
    None,
    "show-hidden",
    show_hidden
);
on_off_line!(
    hide_dotfiles,
    t!("settings.hide_dotfiles"),
    Some(t!("settings.hide_dotfiles_desc")),
    "hide-dotfiles",
    hide_dotfiles
);
on_off_line!(
    show_protected,
    t!("settings.show_protected"),
    Some(t!("settings.show_protected_desc")),
    "show-protected",
    show_protected
);
on_off_row!(
    show_extensions,
    Icon::FileExt,
    t!("settings.show_extensions"),
    None,
    "show-extensions",
    show_extensions
);
on_off_line!(
    network_thumbnails,
    t!("settings.network_thumbnails"),
    Some(t!("settings.network_thumbnails_desc")),
    "network-thumbnails",
    network_thumbnails
);
on_off_row!(
    folder_sizes,
    Icon::Drive,
    t!("settings.folder_sizes"),
    Some(t!("settings.folder_sizes_desc")),
    "folder-sizes",
    folder_sizes
);

/// "Show thumbnails"; network locations have a line of their own under it.
pub(super) fn thumbnails(p: &Page<'_>, cx: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::Image,
        t!("settings.show_thumbnails"),
        Some(t!("settings.show_thumbnails_desc")),
        thumbnail_controls(p.s, cx),
    )
}

/// "Show thumbnails": the switch, with "Clear cache (size)" beside it while the cache holds
/// anything (the size is counted at startup, off the UI thread).
fn thumbnail_controls(s: &Settings, cx: &mut Context<SettingsPanel>) -> AnyElement {
    let toggle = switch("show-thumbnails", s.show_thumbnails, |st| {
        st.show_thumbnails = !st.show_thumbnails;
    });
    let Some(bytes) = crate::media::thumb_cache()
        .counted_disk_bytes()
        .filter(|&b| b > 0)
    else {
        return toggle;
    };
    let size = arke_core::format::format_size_base(bytes, s.decimal_sizes);
    let clear = text_button(
        "clear-thumbnail-cache",
        t!("settings.clear_thumbnail_cache", size = size),
        cx.listener(|_, _: &ClickEvent, _, cx| SettingsPanel::clear_thumbnail_cache(cx)),
    );
    two_controls(clear, theme::s_12(), toggle)
}

// Browsing › Clicking and navigating.
on_off_row!(
    single_click,
    Icon::ArrowRight,
    t!("settings.single_click"),
    Some(t!("settings.single_click_desc")),
    "single-click",
    single_click
);

/// While single clicks open (`registry.rs`), whether resting the pointer selects (#46).
pub(super) fn point_to_select(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    sub_row(
        t!("settings.point_to_select"),
        switch("point-to-select", p.s.point_to_select, |st| {
            st.point_to_select = !st.point_to_select;
        }),
    )
}

// What the list shows of the selection: the check boxes, and under them the item count with the
// selection's summary in the status row under the list (#528).
on_off_row!(
    selection_boxes,
    Icon::Check,
    t!("settings.checkboxes"),
    Some(t!("settings.checkboxes_desc")),
    "show-checkboxes",
    show_checkboxes
);
// A row of its own: as a line under "Show check boxes" it read like an option of them.
on_off_row!(
    status_chip,
    Icon::Info,
    t!("settings.status_chip"),
    None,
    "status-chip",
    status_chip
);
on_off_row!(
    double_click_up,
    Icon::ArrowUp,
    t!("settings.double_click_up"),
    None,
    "double-click-up",
    double_click_up
);

/// Folder aliases: one `@name=path` per Enter (an empty path removes the alias).
pub(super) fn folder_aliases(p: &Page<'_>, cx: &mut Context<SettingsPanel>) -> AnyElement {
    let input = &p.panel.alias_input;
    let focused = input.focus_handle(cx).is_focused(p.window);
    let names =
        p.s.folder_aliases
            .iter()
            .map(|a| format!("@{} = {}", a.name, a.path.display()))
            .collect::<Vec<_>>()
            .join("\n");
    let control = div()
        .flex()
        .flex_col()
        .gap(theme::s_4())
        .child(command_field((input, focused)))
        .when(!names.is_empty(), |d| {
            d.child(
                div()
                    .text_size(theme::fs_12())
                    .text_color(theme::text_muted())
                    .child(names),
            )
        })
        .into_any_element();
    card(
        Icon::Folder,
        t!("settings.folder_aliases"),
        Some(t!("settings.folder_aliases_desc")),
        control,
    )
}

impl SettingsPanel {
    pub(super) fn on_alias_input(
        &mut self,
        input: &Entity<TextInput>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(event, InputEvent::Cancel) {
            window.focus(&self.focus, cx);
            return;
        }
        if !matches!(event, InputEvent::Confirm) {
            return;
        }
        let text = input.read(cx).committed_text();
        let Some((name, path)) = text.split_once('=') else {
            return;
        };
        let mut book = arke_core::aliases::AliasBook::new();
        book.set(
            SettingsStore::global(cx)
                .read(cx)
                .settings
                .folder_aliases
                .iter()
                .map(|a| (a.name.clone(), a.path.clone())),
        );
        let path = path.trim().trim_matches('"');
        let ok = if path.is_empty() {
            let name = name.trim().trim_start_matches('@');
            book.remove(name);
            true
        } else {
            book.apply_edit(std::path::Path::new(path), name).is_ok()
        };
        if ok {
            let rows: Vec<crate::settings::FolderAlias> = book
                .all()
                .into_iter()
                .map(|(name, path)| crate::settings::FolderAlias { name, path })
                .collect();
            set(cx, move |st| st.folder_aliases = rows);
            input.update(cx, |input, cx| input.set_text("", cx));
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }
}

/// What back and forward move through.
pub(super) fn nav_scope_options() -> [(NavScope, Cow<'static, str>); 2] {
    [
        (NavScope::AcrossTabs, t!("settings.nav_scope_across")),
        (NavScope::WithinTab, t!("settings.nav_scope_within")),
    ]
}

pub(super) fn nav_scope(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::ArrowLeft,
        t!("settings.nav_scope"),
        Some(t!("settings.nav_scope_desc")),
        choice(
            "nav-scope",
            &nav_scope_options(),
            p.s.nav_scope,
            |st, v| st.nav_scope = v,
            p.ui,
        ),
    )
}

on_off_line!(
    compare_subfolders,
    t!("settings.compare_subfolders"),
    Some(t!("settings.compare_subfolders_desc")),
    "compare-subfolders",
    compare_subfolders
);
on_off_line!(
    auto_column_widths,
    t!("settings.auto_column_widths"),
    Some(t!("settings.auto_column_widths_desc")),
    "auto-column-widths",
    auto_column_widths
);
on_off_line!(
    swipe_nav,
    t!("settings.swipe_nav"),
    Some(t!("settings.swipe_nav_desc")),
    "swipe-nav",
    swipe_nav
);
/// Folder content slide transition choices.
pub(super) fn folder_anim_options() -> [(FolderAnimPref, Cow<'static, str>); 6] {
    [
        (FolderAnimPref::Off, t!("settings.folder_anim_off")),
        (FolderAnimPref::Auto, t!("settings.folder_anim_auto")),
        (
            FolderAnimPref::BottomToTop,
            t!("settings.folder_anim_bottom_to_top"),
        ),
        (
            FolderAnimPref::TopToBottom,
            t!("settings.folder_anim_top_to_bottom"),
        ),
        (
            FolderAnimPref::RightToLeft,
            t!("settings.folder_anim_right_to_left"),
        ),
        (
            FolderAnimPref::LeftToRight,
            t!("settings.folder_anim_left_to_right"),
        ),
    ]
}

pub(super) fn folder_anim(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::Refresh,
        t!("settings.folder_anim"),
        Some(t!("settings.folder_anim_desc")),
        choice(
            "folder-anim",
            &folder_anim_options(),
            p.s.folder_anim,
            |st, v| st.folder_anim = v,
            p.ui,
        ),
    )
}

/// Preview pane placement choices.
pub(super) fn preview_pos_options() -> [(PreviewPos, Cow<'static, str>); 2] {
    [
        (PreviewPos::Right, t!("settings.preview_pos_right")),
        (PreviewPos::Bottom, t!("settings.preview_pos_bottom")),
    ]
}

pub(super) fn preview_pos(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::Preview,
        t!("settings.preview_pos"),
        Some(t!("settings.preview_pos_desc")),
        choice(
            "preview-pos",
            &preview_pos_options(),
            p.s.preview_pos,
            |st, v| st.preview_pos = v,
            p.ui,
        ),
    )
}

on_off_row!(
    preview_pane,
    Icon::Preview,
    t!("settings.preview"),
    Some(t!("settings.preview_desc")),
    "preview",
    preview_pane
);
on_off_line!(
    bookmarks_bar,
    t!("settings.bookmarks_bar"),
    Some(t!("settings.bookmarks_bar_desc")),
    "bookmarks-bar",
    bookmarks_bar
);

// File operations › Copy and move.

/// What a drag with no key held does.
pub(super) fn drag_default_options() -> [(DragDefault, Cow<'static, str>); 2] {
    [
        (DragDefault::Explorer, t!("settings.drag_default_explorer")),
        (DragDefault::Copy, t!("settings.drag_default_copy")),
    ]
}

/// The onboarding's Total / Double Commander preset sets this too; here it can be changed back
/// without redoing the setup.
pub(super) fn drag_default(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::Copy,
        t!("settings.drag_default"),
        None,
        choice(
            "drag-default",
            &drag_default_options(),
            p.s.drag_default,
            |st, v| st.drag_default = v,
            p.ui,
        ),
    )
}

on_off_row!(
    fast_copy,
    Icon::Bolt,
    t!("settings.fast_copy"),
    Some(t!("settings.fast_copy_desc")),
    "fast-copy",
    fast_copy
);
on_off_row!(
    queue_same_drive,
    Icon::Drive,
    t!("settings.queue_same_drive"),
    Some(t!("settings.queue_same_drive_desc")),
    "queue-same-drive",
    queue_same_drive
);
on_off_row!(
    verify_copies,
    Icon::Check,
    t!("settings.verify_copies"),
    Some(t!("settings.verify_copies_desc")),
    "verify-copies",
    verify_copies
);

// File operations › Delete and rename.
on_off_row!(
    fast_recycle,
    Icon::Bolt,
    t!("settings.fast_recycle"),
    Some(t!("settings.fast_recycle_desc")),
    "fast-recycle",
    fast_recycle
);
on_off_row!(
    confirm_recycle,
    Icon::Trash,
    t!("settings.confirm_recycle"),
    Some(t!("settings.confirm_recycle_desc")),
    "confirm-recycle",
    confirm_recycle
);
on_off_row!(
    warn_extension,
    Icon::Rename,
    t!("settings.warn_extension"),
    None,
    "warn-extension",
    warn_extension_change
);

// Integration › Other programs.

/// What the external copy program's empty field shows: its syntax by example (`external.rs`).
pub(super) const COPY_PLACEHOLDER: &str = if cfg!(windows) {
    "program.exe {op} {sources} {dest}"
} else {
    "program {op} {sources} {dest}"
};
/// The same for the external preview program.
pub(super) const PREVIEW_PLACEHOLDER: &str = if cfg!(windows) {
    "program.exe {file}"
} else {
    "program {file}"
};

/// The program Space hands an item to instead of Arke's own Quick Look.
pub(super) fn external_preview(p: &Page<'_>, cx: &mut Context<SettingsPanel>) -> AnyElement {
    let input = &p.panel.preview_input;
    let focused = input.focus_handle(cx).is_focused(p.window);
    card(
        Icon::Preview,
        t!("settings.external_preview"),
        // The pipe form is a Windows named pipe; elsewhere only the command line is taken.
        cfg!(windows).then(|| t!("settings.external_preview_desc")),
        command_field((input, focused)),
    )
}

/// What the external preview program's empty message field shows: the pipe's line by example.
pub(super) const SWITCH_PLACEHOLDER: &str = "Switch|{file}";

/// What the external preview program is sent when the selection moves while its preview is open
/// (a line for the pipe above; empty: nothing).
pub(super) fn external_preview_switch(p: &Page<'_>, cx: &mut Context<SettingsPanel>) -> AnyElement {
    let input = &p.panel.switch_input;
    let focused = input.focus_handle(cx).is_focused(p.window);
    sub_row_with(
        t!("settings.external_preview_switch"),
        Some(t!("settings.external_preview_switch_desc")),
        command_field((input, focused)),
    )
}

/// The program copies and moves go to instead of Arke's engine.
pub(super) fn external_copy(p: &Page<'_>, cx: &mut Context<SettingsPanel>) -> AnyElement {
    let input = &p.panel.copy_input;
    let focused = input.focus_handle(cx).is_focused(p.window);
    card(
        Icon::Copy,
        t!("settings.external_copy"),
        None,
        command_field((input, focused)),
    )
}

impl SettingsPanel {
    /// An external program's command line: saved as typed (it is only read when a copy starts or
    /// Space is pressed); Enter and Esc return to the page.
    pub(super) fn on_command_input(
        &mut self,
        input: &Entity<TextInput>,
        event: &InputEvent,
        field: fn(&mut Settings) -> &mut String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = input.read(cx).committed_text().trim().to_owned();
        set(cx, move |s| {
            let line = field(s);
            if *line != text {
                *line = text;
            }
        });
        if matches!(event, InputEvent::Confirm | InputEvent::Cancel) {
            window.focus(&self.focus, cx);
        }
    }

    /// The command lines and the download route follow the settings changed elsewhere (a
    /// reset, its undo, an import), while they don't have the keyboard.
    pub(super) fn sync_text_boxes(&mut self, window: &Window, cx: &mut Context<Self>) {
        let (copy, preview, switch, route) = {
            let s = &SettingsStore::global(cx).read(cx).settings;
            (
                s.external_copy.clone(),
                s.external_preview.clone(),
                s.external_preview_switch.clone(),
                s.update_route.clone(),
            )
        };
        for (input, text) in [
            (self.copy_input.clone(), copy),
            (self.preview_input.clone(), preview),
            (self.switch_input.clone(), switch),
            (self.route_input.clone(), route),
        ] {
            if input.focus_handle(cx).is_focused(window) {
                continue;
            }
            input.update(cx, |input, cx| {
                if input.text() != text {
                    input.set_text(text, cx);
                }
            });
        }
    }

    pub(super) fn clear_thumbnail_cache(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let cleared = cx
                .background_spawn(async { crate::media::thumb_cache().clear() })
                .await;
            if let Err(err) = cleared {
                log::warn!("clearing the thumbnail cache: {err}");
            }
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }
}
