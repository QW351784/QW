//! The bookmarks bar's stored bookmarks (`%APPDATA%\Arke\bookmarks.json`).
//!
//! The pure file format, Netscape HTML, and load/save rules are in
//! [`arke_core::bookmarks`]. This sidecar store keeps them for the window, reads the file on a
//! background thread, applies edits made while that read is in flight with `apply_loaded`, and
//! writes changes after a short delay on its own writer thread.

use std::path::{Path, PathBuf};
use std::time::Duration;

use arke_core::bookmarks::{Bookmark, BookmarkEdit, Bookmarks, apply_loaded};
use gpui::{App, AppContext, Context, Entity, Global, Task};

/// A burst of edits becomes one write.
const SAVE_DELAY: Duration = Duration::from_millis(300);

pub(crate) fn default_path() -> Option<PathBuf> {
    crate::paths::roaming_file("bookmarks.json")
}

/// The app-wide bookmarks, read once and written when edited.
pub(crate) struct BookmarkStore {
    bookmarks: Bookmarks,
    /// Edits made before the disk read finished, applied over what was read.
    pending: Vec<BookmarkEdit>,
    /// Whether an edit is waiting to be written after loading.
    dirty: bool,
    loaded: bool,
    path: Option<PathBuf>,
    writer: Option<flume::Sender<Bookmarks>>,
    save_task: Option<Task<()>>,
}

struct GlobalBookmarks(Entity<BookmarkStore>);

impl Global for GlobalBookmarks {}

impl BookmarkStore {
    /// Creates the store and reads `path` in the background. `None` keeps it in memory only
    /// (tests, benchmarks).
    pub(crate) fn init(path: Option<PathBuf>, cx: &mut App) -> Entity<Self> {
        let has_path = path.is_some();
        let store = cx.new(|_| Self {
            bookmarks: Bookmarks::default(),
            pending: Vec::new(),
            dirty: false,
            loaded: !has_path,
            path: path.clone(),
            writer: None,
            save_task: None,
        });
        cx.set_global(GlobalBookmarks(store.clone()));
        let Some(path) = path else {
            return store;
        };
        let (tx, rx) = flume::bounded::<Bookmarks>(1);
        crate::explorer::spawn_thread("bookmarks-load", move || {
            let loaded = arke_core::bookmarks::load(&path);
            let _ = tx.send(loaded);
        });
        let weak = store.downgrade();
        cx.spawn(async move |cx| {
            let Ok(loaded) = rx.recv_async().await else {
                return;
            };
            let _ = weak.update(cx, |store, cx| {
                let (bookmarks, needs_save) =
                    apply_loaded(loaded, std::mem::take(&mut store.pending));
                store.bookmarks = bookmarks;
                store.loaded = true;
                if needs_save || store.dirty {
                    store.dirty = true;
                    store.schedule_save(cx);
                }
                cx.notify();
            });
        })
        .detach();
        store
    }

    /// The app-wide store; created in memory only if nothing set it up (GPUI tests).
    pub(crate) fn global(cx: &mut App) -> Entity<Self> {
        match cx.try_global::<GlobalBookmarks>() {
            Some(g) => g.0.clone(),
            None => Self::init(None, cx),
        }
    }

    pub(crate) fn items(&self) -> &[Bookmark] {
        &self.bookmarks.items
    }

    /// Applies one edit, queued until the initial read finishes, then saves soon.
    pub(crate) fn edit(
        &mut self,
        f: impl FnOnce(&mut Vec<Bookmark>) + 'static,
        cx: &mut Context<Self>,
    ) {
        if !self.loaded {
            self.pending.push(Box::new(f));
            self.dirty = true;
            cx.notify();
            return;
        }
        let before = self.bookmarks.clone();
        f(&mut self.bookmarks.items);
        if self.bookmarks != before {
            self.dirty = true;
            self.schedule_save(cx);
            cx.notify();
        }
    }

    /// Appends a new empty bookmark folder called `name`, returning its top-level index when the
    /// store is already loaded (the bar can rename it in place). Before loading finishes the push
    /// is queued and `None` is returned, since existing items will come before it.
    pub(crate) fn add_folder(&mut self, name: String, cx: &mut Context<Self>) -> Option<usize> {
        let index = self.loaded.then(|| self.bookmarks.items.len());
        let folder = Bookmark::Folder {
            name,
            children: Vec::new(),
        };
        self.edit(move |items| items.push(folder), cx);
        index
    }

    /// Sets the shown name of the bookmark at `at` (`[i]` or `[i, j]`).
    pub(crate) fn rename_at(&mut self, at: &[usize], name: String, cx: &mut Context<Self>) {
        let at = at.to_vec();
        self.edit(
            move |items| {
                let mut list = items;
                let Some((&last, parents)) = at.split_last() else {
                    return;
                };
                for &ix in parents {
                    let Some(Bookmark::Folder { children, .. }) = list.get_mut(ix) else {
                        return;
                    };
                    list = children;
                }
                if let Some(item) = list.get_mut(last) {
                    match item {
                        Bookmark::Link { name: n, .. } | Bookmark::Folder { name: n, .. } => {
                            *n = name;
                        }
                    }
                }
            },
            cx,
        );
    }

    /// Adds a bookmark for a local path under its own name unless the same target is already
    /// bookmarked anywhere.
    pub(crate) fn add_path(&mut self, path: &Path, cx: &mut Context<Self>) {
        let target = path.to_string_lossy();
        if has_target(self.items(), &target) {
            return;
        }
        let bookmark = Bookmark::for_path(path);
        self.edit(move |items| items.push(bookmark), cx);
    }

    /// Moves a top-level bookmark to another position on the bar.
    pub(crate) fn move_top(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        self.edit(
            move |items| {
                if from >= items.len() || from == to {
                    return;
                }
                let item = items.remove(from);
                let at = to.min(items.len());
                items.insert(at, item);
            },
            cx,
        );
    }

    /// Moves a link from one top-level place to another, used when it is dropped onto a folder.
    pub(crate) fn move_into_folder(&mut self, from: usize, folder: usize, cx: &mut Context<Self>) {
        self.edit(
            move |items| {
                if from >= items.len() || from == folder {
                    return;
                }
                if !matches!(items[from], Bookmark::Link { .. })
                    || !matches!(items.get(folder), Some(Bookmark::Folder { .. }))
                {
                    return;
                }
                let item = items.remove(from);
                let target = if from < folder { folder - 1 } else { folder };
                if let Some(Bookmark::Folder { children, .. }) = items.get_mut(target) {
                    children.push(item);
                }
            },
            cx,
        );
    }

    /// Moves a link within an expanded folder.
    pub(crate) fn move_child(
        &mut self,
        folder: usize,
        from: usize,
        to: usize,
        cx: &mut Context<Self>,
    ) {
        self.edit(
            move |items| {
                let Some(Bookmark::Folder { children, .. }) = items.get_mut(folder) else {
                    return;
                };
                if from >= children.len() || from == to {
                    return;
                }
                let child = children.remove(from);
                let at = to.min(children.len());
                children.insert(at, child);
            },
            cx,
        );
    }

    /// Removes the bookmark at a top-level or nested index path (`[i]` or `[i, j, ...]`).
    pub(crate) fn remove_at(&mut self, at: Vec<usize>, cx: &mut Context<Self>) {
        if at.is_empty() {
            return;
        }
        self.edit(
            move |items| {
                let mut list = items;
                let Some((&last, parents)) = at.split_last() else {
                    return;
                };
                for &ix in parents {
                    let Some(Bookmark::Folder { children, .. }) = list.get_mut(ix) else {
                        return;
                    };
                    list = children;
                }
                if last < list.len() {
                    list.remove(last);
                }
            },
            cx,
        );
    }

    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        if self.path.is_none() {
            return;
        }
        self.save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            let _ = this.update(cx, |store, _| store.send_to_writer());
        }));
    }

    fn send_to_writer(&mut self) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let store = self.bookmarks.clone();
        let writer = self.writer.get_or_insert_with(|| {
            let (tx, rx) = flume::unbounded::<Bookmarks>();
            // One thread writes in order, so an older list can never land after a newer one.
            crate::explorer::spawn_thread("bookmarks-save", move || {
                while let Ok(mut store) = rx.recv() {
                    while let Ok(newer) = rx.try_recv() {
                        store = newer;
                    }
                    if let Err(err) = arke_core::bookmarks::save(&path, &store) {
                        log::warn!("bookmarks: {err}");
                    }
                }
            });
            tx
        });
        if writer.send(store).is_err() {
            self.writer = None;
        }
    }
}

fn has_target(items: &[Bookmark], target: &str) -> bool {
    items.iter().any(|b| match b {
        Bookmark::Link { target: t, .. } => t.eq_ignore_ascii_case(target),
        Bookmark::Folder { children, .. } => has_target(children, target),
    })
}
