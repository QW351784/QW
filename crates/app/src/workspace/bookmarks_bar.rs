//! The bookmarks bar: saved folders and links under the tabs, like a browser's.
//!
//! The bookmarks are kept by [`crate::bookmarks::BookmarkStore`]; this view draws them and
//! follows clicks. A folder expands a second row with its children instead of a floating menu,
//! so the bar stays inside the window's normal layout and the keyboard focus order.

use std::path::PathBuf;
use std::sync::Arc;

use arke_core::bookmarks::Bookmark as Item;
use gpui::{
    AnyElement, ClickEvent, Context, Entity, Focusable as _, MouseButton, MouseDownEvent, Render,
    SharedString, Subscription, Window, div, prelude::*, px, svg,
};
use rust_i18n::t;

use super::Workspace;
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::bookmarks::BookmarkStore;
use crate::settings::SettingsStore;
use crate::shell::{KnownFolder, PickRequest, PlaceKind};
use crate::text_input::{InputEvent, TextInput};
use crate::theme;
use crate::workspace::TooltipBelowExt as _;

/// Which bookmark on the bar is being renamed in place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BookmarkTarget {
    /// A top-level bookmark by its index on the bar.
    Top(usize),
    /// A link in the expanded folder row.
    Child(usize, usize),
}

/// The bookmark being renamed and the box it is typed in.
pub(super) struct BookmarkRename {
    pub(super) target: BookmarkTarget,
    pub(super) input: Entity<TextInput>,
    _subscriptions: [Subscription; 2],
}

/// A bookmark being dragged along the bar: its top-level index and label.
#[derive(Clone)]
struct DraggedBookmark {
    from: usize,
    folder: Option<usize>,
    name: SharedString,
}

impl Render for DraggedBookmark {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .h(theme::h_ctl_sm())
            .px(theme::s_8())
            .flex()
            .items_center()
            .gap(theme::s_4())
            .rounded(theme::r_8())
            .bg(theme::overlay())
            .shadow(theme::elev_float())
            .text_size(theme::fs_12())
            .child(svg().path(Icon::Link.path()).size(theme::icon_sm()))
            .child(self.name.clone())
    }
}

impl Workspace {
    /// The bookmarks bar, when enabled and a folder pane is shown (not over a page).
    pub(super) fn render_bookmarks_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !SettingsStore::global(cx).read(cx).settings.bookmarks_bar || self.page_shown() {
            return None;
        }
        let items = BookmarkStore::global(cx).read(cx).items().to_vec();
        let open = self.bookmarks_open.filter(|&ix| ix < items.len());
        let renaming = self
            .bookmark_rename
            .as_ref()
            .map(|r| (r.target, r.input.clone()));
        let mut bar = div()
            .id("bookmarks-bar")
            .debug_selector(|| "bookmarks-bar".to_owned())
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .bg(theme::frame())
            .border_b_1()
            .border_color(theme::line())
            .text_size(theme::fs_12());
        let mut row = div()
            .id("bookmarks-row")
            .flex()
            .items_center()
            .gap(theme::s_2())
            .h(theme::h_ctl())
            .px(theme::s_2());
        row = row.child(
            div()
                .flex()
                .items_center()
                .gap(theme::s_2())
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .when(items.is_empty(), |d| {
                    d.child(
                        div()
                            .text_color(theme::text_subtle())
                            .child(t!("bookmarks.empty")),
                    )
                })
                .children(items.iter().enumerate().map(|(ix, item)| {
                    let name = item.name().to_owned();
                    let renaming_edit = renaming
                        .as_ref()
                        .filter(|(target, _)| *target == BookmarkTarget::Top(ix))
                        .map(|(_, edit)| edit.clone());
                    let renaming_here = renaming_edit.is_some();
                    let (icon, is_folder) = match item {
                        Item::Link { .. } => (Icon::Link, false),
                        Item::Folder { .. } => (Icon::Folder, true),
                    };
                    let mut chip = div()
                        .id(("bookmark-chip", ix))
                        .a11y_button(name.clone())
                        .flex()
                        .items_center()
                        .gap(theme::s_2())
                        .px(theme::s_2())
                        .h(theme::h_ctl_sm())
                        .max_w(theme::s_32() * 4.)
                        .rounded(theme::r_8())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::wash()))
                        .child(
                            svg()
                                .path(icon.path())
                                .size(theme::icon_sm())
                                .text_color(theme::text_muted()),
                        )
                        .child(if let Some(edit) = renaming_edit {
                            crate::place_names::rename_box(edit)
                        } else {
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(name.clone())
                                .into_any_element()
                        });
                    if is_folder {
                        let expanded = open == Some(ix);
                        chip = chip
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    let items = vec![
                                        (
                                            t!("bookmarks.rename").to_string().into(),
                                            super::sidebar::SidebarAction::BookmarkRename(ix, None),
                                        ),
                                        (
                                            t!("bookmarks.remove").to_string().into(),
                                            super::sidebar::SidebarAction::BookmarkRemove(ix, None),
                                        ),
                                    ];
                                    this.open_sidebar_menu(e.position, items, cx);
                                }),
                            )
                            .when(expanded, |d| d.bg(theme::wash_strong()))
                            .child(
                                svg()
                                    .path(Icon::ChevronRight.path())
                                    .size(theme::icon_sm())
                                    .text_color(theme::text_subtle()),
                            )
                            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                                this.bookmarks_open =
                                    (this.bookmarks_open != Some(ix)).then_some(ix);
                                cx.notify();
                            }));
                    } else if let Item::Link { target, .. } = item {
                        let target = target.clone();
                        chip =
                            chip.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.open_bookmark(&target, window, cx);
                            }));
                    }
                    let drag_name: SharedString = name.into();
                    chip = chip
                        .on_drag(
                            DraggedBookmark {
                                from: ix,
                                folder: None,
                                name: drag_name,
                            },
                            move |dragged, _, _, cx| cx.new(|_| dragged.clone()),
                        )
                        .drag_over::<DraggedBookmark>(|s, _, _, _| s.bg(theme::signal_wash()))
                        .on_drop(cx.listener(
                            move |_this, dragged: &DraggedBookmark, _window, cx| {
                                cx.stop_propagation();
                                BookmarkStore::global(cx).update(cx, |store, cx| {
                                    if let Some(folder) = dragged.folder {
                                        store.move_child(folder, dragged.from, ix, cx);
                                    } else if is_folder {
                                        store.move_into_folder(dragged.from, ix, cx);
                                    } else {
                                        store.move_top(dragged.from, ix, cx);
                                    }
                                });
                            },
                        ));
                    if !renaming_here {
                        chip = chip.child(
                            div()
                                .id(("bookmark-rename", ix))
                                .a11y_button(t!("bookmarks.rename").to_string())
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(theme::icon_sm() + px(4.))
                                .rounded(theme::r_4())
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::wash_strong()))
                                .child(
                                    svg()
                                        .path(Icon::Rename.path())
                                        .size(theme::scaled_px(10.))
                                        .text_color(theme::text_subtle()),
                                )
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    cx.stop_propagation();
                                    this.start_bookmark_rename(BookmarkTarget::Top(ix), window, cx);
                                })),
                        );
                    }
                    chip = chip.child(
                        div()
                            .id(("bookmark-remove", ix))
                            .a11y_button(t!("bookmarks.remove").to_string())
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(theme::icon_sm() + px(4.))
                            .rounded(theme::r_4())
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::danger_wash(false)))
                            .child(
                                svg()
                                    .path(Icon::Close.path())
                                    .size(theme::scaled_px(10.))
                                    .text_color(theme::text_subtle()),
                            )
                            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                                cx.stop_propagation();
                                this.remove_bookmark(vec![ix], cx);
                            })),
                    );
                    chip.into_any_element()
                })),
        );
        let add = div()
            .id("bookmark-add")
            .a11y_button(t!("bookmarks.add_current").to_string())
            .flex()
            .items_center()
            .justify_center()
            .flex_none()
            .size(theme::h_ctl_sm())
            .rounded(theme::r_8())
            .cursor_pointer()
            .hover(|s| s.bg(theme::wash_strong()))
            .child(
                svg()
                    .path(Icon::Plus.path())
                    .size(theme::icon_sm())
                    .text_color(theme::text_muted()),
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                let Some(path) = this
                    .active_view()
                    .read(cx)
                    .display_path()
                    .map(PathBuf::from)
                else {
                    return;
                };
                BookmarkStore::global(cx).update(cx, |store, cx| {
                    store.add_path(&path, cx);
                });
            }));
        let new_folder = div()
            .id("bookmark-new-folder")
            .a11y_button(t!("bookmarks.new_folder").to_string())
            .flex()
            .items_center()
            .justify_center()
            .flex_none()
            .size(theme::h_ctl_sm())
            .rounded(theme::r_8())
            .cursor_pointer()
            .hover(|s| s.bg(theme::wash_strong()))
            .tooltip_below(t!("bookmarks.new_folder").to_string())
            .child(
                svg()
                    .path(Icon::FolderPlus.path())
                    .size(theme::icon_sm())
                    .text_color(theme::text_muted()),
            )
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                let name = t!("bookmarks.new_folder").to_string();
                let inserted =
                    BookmarkStore::global(cx).update(cx, |store, cx| store.add_folder(name, cx));
                if let Some(ix) = inserted {
                    this.bookmarks_open = None;
                    this.start_bookmark_rename(BookmarkTarget::Top(ix), window, cx);
                } else {
                    cx.notify();
                }
            }));
        let import = div()
            .id("bookmark-import")
            .a11y_button(t!("bookmarks.import_html").to_string())
            .flex()
            .items_center()
            .justify_center()
            .flex_none()
            .size(theme::h_ctl_sm())
            .rounded(theme::r_8())
            .cursor_pointer()
            .hover(|s| s.bg(theme::wash_strong()))
            .tooltip_below(t!("bookmarks.import_html").to_string())
            .child(
                svg()
                    .path(Icon::Open.path())
                    .size(theme::icon_sm())
                    .text_color(theme::text_muted()),
            )
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.import_bookmarks_html(window, cx);
            }));
        let export = div()
            .id("bookmark-export")
            .a11y_button(t!("bookmarks.export_html").to_string())
            .flex()
            .items_center()
            .justify_center()
            .flex_none()
            .size(theme::h_ctl_sm())
            .rounded(theme::r_8())
            .cursor_pointer()
            .hover(|s| s.bg(theme::wash_strong()))
            .tooltip_below(t!("bookmarks.export_html").to_string())
            .child(
                svg()
                    .path(Icon::Copy.path())
                    .size(theme::icon_sm())
                    .text_color(theme::text_muted()),
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                this.export_bookmarks_html(cx);
            }));
        row = row.child(add).child(new_folder).child(import).child(export);
        bar = bar.child(row);
        // A folder's children in a second row, indented under the first.
        if let Some(ix) = open
            && let Some(Item::Folder { children, .. }) = items.get(ix)
        {
            let children = children.clone();
            bar = bar.child(
                div()
                    .id("bookmarks-children")
                    .flex()
                    .items_center()
                    .gap(theme::s_2())
                    .h(theme::h_ctl_sm())
                    .px(theme::s_2())
                    .pl(theme::s_16())
                    .border_t_1()
                    .border_color(theme::line())
                    .overflow_hidden()
                    .children(children.iter().enumerate().map(|(child_ix, child)| {
                        let Item::Link { name, target } = child else {
                            return div().into_any_element();
                        };
                        let target = target.clone();
                        let name = name.clone();
                        let target_id = BookmarkTarget::Child(ix, child_ix);
                        let renaming_edit = renaming
                            .as_ref()
                            .filter(|(t, _)| *t == target_id)
                            .map(|(_, edit)| edit.clone());
                        let renaming_here = renaming_edit.is_some();
                        div()
                            .id(("bookmark-child", child_ix))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    let items = vec![
                                        (
                                            t!("bookmarks.rename").to_string().into(),
                                            super::sidebar::SidebarAction::BookmarkRename(
                                                ix,
                                                Some(child_ix),
                                            ),
                                        ),
                                        (
                                            t!("bookmarks.remove").to_string().into(),
                                            super::sidebar::SidebarAction::BookmarkRemove(
                                                ix,
                                                Some(child_ix),
                                            ),
                                        ),
                                    ];
                                    this.open_sidebar_menu(e.position, items, cx);
                                }),
                            )
                            .a11y_button(name.clone())
                            .on_drag(
                                DraggedBookmark {
                                    from: child_ix,
                                    folder: Some(ix),
                                    name: name.clone().into(),
                                },
                                move |dragged, _, _, cx| cx.new(|_| dragged.clone()),
                            )
                            .drag_over::<DraggedBookmark>(|s, _, _, _| s.bg(theme::signal_wash()))
                            .on_drop(cx.listener(
                                move |_this, dragged: &DraggedBookmark, _window, cx| {
                                    cx.stop_propagation();
                                    if dragged.folder == Some(ix) {
                                        BookmarkStore::global(cx).update(cx, |store, cx| {
                                            store.move_child(ix, dragged.from, child_ix, cx);
                                        });
                                    }
                                },
                            ))
                            .flex()
                            .items_center()
                            .gap(theme::s_2())
                            .px(theme::s_2())
                            .h(theme::h_ctl_sm())
                            .max_w(theme::s_32() * 4.)
                            .rounded(theme::r_8())
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::wash()))
                            .child(
                                svg()
                                    .path(Icon::Link.path())
                                    .size(theme::icon_sm())
                                    .text_color(theme::text_muted()),
                            )
                            .child(if let Some(edit) = renaming_edit {
                                crate::place_names::rename_box(edit)
                            } else {
                                div()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(name)
                                    .into_any_element()
                            })
                            .when(!renaming_here, |d| {
                                d.child(
                                    div()
                                        .id(("bookmark-child-rename", child_ix))
                                        .a11y_button(t!("bookmarks.rename").to_string())
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .size(theme::icon_sm() + px(4.))
                                        .rounded(theme::r_4())
                                        .cursor_pointer()
                                        .hover(|s| s.bg(theme::wash_strong()))
                                        .child(
                                            svg()
                                                .path(Icon::Rename.path())
                                                .size(theme::scaled_px(10.))
                                                .text_color(theme::text_subtle()),
                                        )
                                        .on_click(cx.listener(
                                            move |this, _: &ClickEvent, window, cx| {
                                                cx.stop_propagation();
                                                this.start_bookmark_rename(target_id, window, cx);
                                            },
                                        )),
                                )
                            })
                            .child(
                                div()
                                    .id(("bookmark-child-remove", child_ix))
                                    .a11y_button(t!("bookmarks.remove").to_string())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(theme::icon_sm() + px(4.))
                                    .rounded(theme::r_4())
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::danger_wash(false)))
                                    .child(
                                        svg()
                                            .path(Icon::Close.path())
                                            .size(theme::scaled_px(10.))
                                            .text_color(theme::text_subtle()),
                                    )
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, _window, cx| {
                                            cx.stop_propagation();
                                            this.remove_bookmark(vec![ix, child_ix], cx);
                                        },
                                    )),
                            )
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.open_bookmark(&target, window, cx);
                            }))
                            .into_any_element()
                    })),
            );
        }
        Some(bar.into_any_element())
    }

    /// Opens a bookmark: a path goes to the active folder view, a web address to the browser.
    fn open_bookmark(&mut self, target: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = arke_core::bookmarks::local_path(target) {
            self.navigate_active(path, window, cx);
        } else {
            super::update_page::open_url(target, cx);
        }
    }

    /// Reads the shown name of `target` from the bookmark store.
    fn bookmark_name(target: BookmarkTarget, cx: &mut Context<Self>) -> String {
        let store = BookmarkStore::global(cx);
        let store = store.read(cx);
        let name = match target {
            BookmarkTarget::Top(ix) => store.items().get(ix).map(Item::name),
            BookmarkTarget::Child(ix, child_ix) => match store.items().get(ix) {
                Some(Item::Folder { children, .. }) => children.get(child_ix).map(Item::name),
                _ => None,
            },
        };
        name.unwrap_or_default().to_owned()
    }

    /// Starts an in-place rename of `target`, like renaming a pinned tab.
    pub(super) fn start_bookmark_rename(
        &mut self,
        target: BookmarkTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = Self::bookmark_name(target, cx);
        let input = cx.new(|cx| {
            let mut input = TextInput::new("", cx);
            input.set_text(current, cx);
            input.select_all_text(cx);
            input
        });
        let focus = input.read(cx).focus_handle(cx);
        let subscriptions =
            [
                cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                    match event {
                        InputEvent::Confirm => this.commit_bookmark_rename(window, cx),
                        InputEvent::Cancel => this.cancel_bookmark_rename(window, cx),
                        InputEvent::Changed => {}
                    }
                }),
                cx.on_blur(&focus, window, |this, window, cx| {
                    this.commit_bookmark_rename(window, cx);
                }),
            ];
        self.bookmark_rename = Some(BookmarkRename {
            target,
            input,
            _subscriptions: subscriptions,
        });
        window.focus(&focus, cx);
        cx.notify();
    }

    fn commit_bookmark_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = self.bookmark_rename.take() else {
            return;
        };
        let typed = rename.input.read(cx).committed_text().trim().to_owned();
        if !typed.is_empty() {
            let at = match rename.target {
                BookmarkTarget::Top(ix) => vec![ix],
                BookmarkTarget::Child(ix, child_ix) => vec![ix, child_ix],
            };
            BookmarkStore::global(cx).update(cx, |store, cx| {
                store.rename_at(&at, typed, cx);
            });
        }
        self.focus_active(window, cx);
        cx.notify();
    }

    fn cancel_bookmark_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.bookmark_rename.take().is_some() {
            self.focus_active(window, cx);
            cx.notify();
        }
    }

    /// Removes a bookmark, closing the expanded folder when its own row goes.
    pub(super) fn remove_bookmark(&mut self, at: Vec<usize>, cx: &mut Context<Self>) {
        if let Some(&first) = at.first() {
            match self.bookmarks_open {
                Some(open) if open == first && at.len() == 1 => self.bookmarks_open = None,
                Some(open) if open > first => self.bookmarks_open = Some(open - 1),
                _ => {}
            }
        }
        BookmarkStore::global(cx).update(cx, |store, cx| store.remove_at(at, cx));
    }

    /// Shows a bookmark import/export result in the active pane's toast.
    fn bookmark_notice(&self, text: String, cx: &mut Context<Self>) {
        self.active_view().update(cx, |view, cx| {
            view.notice.text = Some(text);
            view.notice.actions.clear();
            cx.notify();
        });
    }

    /// Exports the bookmarks as Netscape HTML to Downloads (or the profile folder), like the settings backup: the browser bookmark format.
    fn export_bookmarks_html(&mut self, cx: &mut Context<Self>) {
        let items = BookmarkStore::global(cx).read(cx).items().to_vec();
        let explorer = self.active_view().read(cx);
        let places = Arc::clone(&explorer.places);
        let shell = Arc::clone(&explorer.services.shell);
        let Some(folder) = places
            .iter()
            .find(|p| matches!(p.kind, PlaceKind::Folder(KnownFolder::Downloads)))
            .or_else(|| {
                places
                    .iter()
                    .find(|p| matches!(p.kind, PlaceKind::Folder(KnownFolder::Profile)))
            })
            .map(|p| p.path.clone())
        else {
            self.bookmark_notice(t!("bookmarks.export_no_folder").into_owned(), cx);
            return;
        };
        let html = arke_core::bookmarks::to_html(&items);
        let (tx, rx) = flume::bounded::<Result<PathBuf, String>>(1);
        crate::explorer::spawn_thread("bookmarks-export", move || {
            let result = {
                let stem = match shell.local_parts(std::time::SystemTime::now()) {
                    Some([y, m, d, ..]) => format!("bookmarks-{y}-{m:02}-{d:02}"),
                    None => "bookmarks".to_string(),
                };
                let name =
                    arke_core::path::unique_file_name(&stem, "html", |n| folder.join(n).exists());
                let path = folder.join(name);
                std::fs::write(&path, html)
                    .map(|()| path)
                    .map_err(|e| e.to_string())
            };
            let _ = tx.send(result);
        });
        cx.spawn(async move |this, cx| {
            let Ok(result) = rx.recv_async().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let text = match result {
                    Ok(path) => {
                        t!("bookmarks.exported", path = path.display().to_string()).into_owned()
                    }
                    Err(error) => t!("bookmarks.export_failed", error = error).into_owned(),
                };
                this.bookmark_notice(text, cx);
            });
        })
        .detach();
    }

    /// Opens a file dialog for a Netscape HTML bookmark file and merges its bookmarks into the store (skipping exact duplicates).
    fn import_bookmarks_html(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let request = PickRequest {
            title: t!("bookmarks.import_html").into_owned(),
            filter_name: "HTML".into(),
            patterns: "*.html;*.htm".into(),
            folder: self
                .active_view()
                .read(cx)
                .display_path()
                .map(PathBuf::from),
        };
        let shell = Arc::clone(&self.active_view().read(cx).services.shell);
        let owner = crate::explorer::Explorer::owner_from(window);
        let (tx, rx) = flume::bounded::<Result<Option<Vec<Item>>, String>>(1);
        crate::explorer::spawn_thread("bookmarks-import", move || {
            let result = (|| {
                let Some(path) = shell
                    .pick_file(&request, owner)
                    .map_err(|e| e.to_string())?
                else {
                    return Ok(None);
                };
                let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
                let text = String::from_utf8_lossy(&bytes);
                Ok(Some(arke_core::bookmarks::parse_html(&text)))
            })();
            let _ = tx.send(result);
        });
        cx.spawn(async move |this, cx| {
            let Ok(result) = rx.recv_async().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| match result {
                Ok(Some(imported)) => {
                    let count = imported.len();
                    BookmarkStore::global(cx).update(cx, |store, cx| {
                        store.edit(
                            move |items| {
                                for bookmark in imported {
                                    if !items.contains(&bookmark) {
                                        items.push(bookmark);
                                    }
                                }
                            },
                            cx,
                        );
                    });
                    this.bookmark_notice(t!("bookmarks.imported", count = count).into_owned(), cx);
                }
                Ok(None) => {}
                Err(error) => {
                    this.bookmark_notice(
                        t!("bookmarks.import_failed", error = error).into_owned(),
                        cx,
                    );
                }
            });
        })
        .detach();
    }
}
