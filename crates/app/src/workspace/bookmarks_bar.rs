//! The bookmarks bar: saved folders and links under the tabs, like a browser's.
//!
//! The bookmarks are kept by [`crate::bookmarks::BookmarkStore`]; this view draws them and
//! follows clicks. A folder expands a second row with its children instead of a floating menu,
//! so the bar stays inside the window's normal layout and the keyboard focus order.

use std::path::PathBuf;
use std::sync::Arc;

use arke_core::bookmarks::Bookmark as Item;
use gpui::{AnyElement, ClickEvent, Context, Window, div, prelude::*, px, svg};
use rust_i18n::t;

use super::Workspace;
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::bookmarks::BookmarkStore;
use crate::settings::SettingsStore;
use crate::shell::{KnownFolder, PickRequest, PlaceKind};
use crate::theme;
use crate::workspace::TooltipBelowExt as _;

impl Workspace {
    /// The bookmarks bar, when enabled and a folder pane is shown (not over a page).
    pub(super) fn render_bookmarks_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !SettingsStore::global(cx).read(cx).settings.bookmarks_bar || self.page_shown() {
            return None;
        }
        let items = BookmarkStore::global(cx).read(cx).items().to_vec();
        let open = self.bookmarks_open.filter(|&ix| ix < items.len());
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
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(name),
                        );
                    if is_folder {
                        let expanded = open == Some(ix);
                        chip = chip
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
        row = row.child(add).child(import).child(export);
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
                        div()
                            .id(("bookmark-child", child_ix))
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
                                    .path(Icon::Link.path())
                                    .size(theme::icon_sm())
                                    .text_color(theme::text_muted()),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(name),
                            )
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

    /// Removes a bookmark, closing the expanded folder when its own row goes.
    fn remove_bookmark(&mut self, at: Vec<usize>, cx: &mut Context<Self>) {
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

    /// Exports the bookmarks as Netscape HTML to Downloads (or the profile folder), like the
    /// settings backup: the browser bookmark format.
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
            let result = (|| {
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
            })();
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

    /// Opens a file dialog for a Netscape HTML bookmark file and merges its bookmarks into the
    /// store (skipping exact duplicates).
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
