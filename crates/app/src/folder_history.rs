//! Persistent folder visit history (`%APPDATA%\Arke\folder_history.json`).
//!
//! The pure model — latest folders, passing-folder filtering, exclusions, forgetting, fuzzy
//! ranking — lives in [`arke_core::folder_history`]. This store reads the file on a background
//! thread, merges visits made while the read is in flight, and writes changes after a short delay
//! on its own writer thread.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use arke_core::folder_history::{FolderHistory, Visit};
use gpui::{App, AppContext, Context, Entity, Global, Task};
use serde::{Deserialize, Serialize};

const SAVE_DELAY: Duration = Duration::from_millis(300);
static SAVE_COUNTER: AtomicU64 = AtomicU64::new(0);

pub(crate) fn default_path() -> Option<PathBuf> {
    crate::paths::roaming_file("folder_history.json")
}

#[derive(Serialize, Deserialize)]
struct Persisted {
    visits: Vec<PersistedVisit>,
}

#[derive(Serialize, Deserialize)]
struct PersistedVisit {
    path: PathBuf,
    last_ms: i64,
    count: u32,
}

impl From<&Visit> for PersistedVisit {
    fn from(v: &Visit) -> Self {
        Self {
            path: v.path.clone(),
            last_ms: v.last_ms,
            count: v.count,
        }
    }
}

impl PersistedVisit {
    fn into_visit(self) -> Visit {
        Visit {
            path: self.path,
            last_ms: self.last_ms,
            count: self.count,
        }
    }
}

fn load_visits(path: &Path) -> Vec<Visit> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(e) => {
            log::warn!("folder history: {e}");
            return Vec::new();
        }
    };
    match serde_json::from_str::<Persisted>(text.trim_start_matches('\u{feff}')) {
        Ok(p) => p
            .visits
            .into_iter()
            .map(PersistedVisit::into_visit)
            .collect(),
        Err(e) => {
            log::warn!("folder history: {e}");
            Vec::new()
        }
    }
}

fn save_visits(path: &Path, visits: &[Visit]) -> std::io::Result<()> {
    let persisted = Persisted {
        visits: visits.iter().map(PersistedVisit::from).collect(),
    };
    let text = serde_json::to_string_pretty(&persisted).map_err(std::io::Error::other)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let n = SAVE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("json.{}.{}.tmp", std::process::id(), n));
    let written = std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// The app-wide folder history, read once and written when a visit changes it.
pub(crate) struct FolderHistoryStore {
    history: FolderHistory,
    loaded: bool,
    dirty: bool,
    path: Option<PathBuf>,
    writer: Option<flume::Sender<Vec<Visit>>>,
    save_task: Option<Task<()>>,
}

struct GlobalFolderHistory(Entity<FolderHistoryStore>);

impl Global for GlobalFolderHistory {}

impl FolderHistoryStore {
    /// Creates the store and reads `path` in the background. `None` keeps it in memory only.
    pub(crate) fn init(path: Option<PathBuf>, cx: &mut App) -> Entity<Self> {
        let has_path = path.is_some();
        let store = cx.new(|_| Self {
            history: FolderHistory::new(),
            loaded: !has_path,
            dirty: false,
            path: path.clone(),
            writer: None,
            save_task: None,
        });
        cx.set_global(GlobalFolderHistory(store.clone()));
        let Some(path) = path else {
            return store;
        };
        let (tx, rx) = flume::bounded::<Vec<Visit>>(1);
        crate::explorer::spawn_thread("folder-history-load", move || {
            let _ = tx.send(load_visits(&path));
        });
        let weak = store.downgrade();
        cx.spawn(async move |cx| {
            let Ok(on_disk) = rx.recv_async().await else {
                return;
            };
            let _ = weak.update(cx, |store, cx| {
                store.history.take_in(on_disk);
                store.loaded = true;
                if store.dirty {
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
        match cx.try_global::<GlobalFolderHistory>() {
            Some(g) => g.0.clone(),
            None => Self::init(None, cx),
        }
    }

    /// Folders matching `query`, best first (all visits ordered by recency when empty).
    pub(crate) fn ranked(&self, query: &str) -> Vec<PathBuf> {
        arke_core::folder_history::rank(self.history.visits(), query)
            .into_iter()
            .map(|(_, v)| v.path.clone())
            .collect()
    }

    /// Notes a visit to `path` at the current time and saves soon when it touched the list.
    pub(crate) fn record(&mut self, path: &Path, cx: &mut Context<Self>) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
        if self.history.record(path, now) {
            self.dirty = true;
            self.schedule_save(cx);
            cx.notify();
        }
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
        let visits = self.history.visits().to_vec();
        let writer = self.writer.get_or_insert_with(|| {
            let (tx, rx) = flume::unbounded::<Vec<Visit>>();
            crate::explorer::spawn_thread("folder-history-save", move || {
                while let Ok(mut visits) = rx.recv() {
                    while let Ok(newer) = rx.try_recv() {
                        visits = newer;
                    }
                    if let Err(err) = save_visits(&path, &visits) {
                        log::warn!("folder history: {err}");
                    }
                }
            });
            tx
        });
        if writer.send(visits).is_err() {
            self.writer = None;
        }
    }
}
