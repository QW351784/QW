//! Debounced store writes shared by the app's small persisted stores: one timer restart, one
//! coalescing writer thread per store, and one delayed menu save.

use std::time::Duration;

use gpui::{Context, Task};

/// Restarts the debounce timer and writes through `write` after `delay`, when there is a path to
/// save to. Dropping the previous task cancels the pending write.
pub(crate) fn schedule<T: 'static>(
    has_path: bool,
    slot: &mut Option<Task<()>>,
    delay: Duration,
    cx: &mut Context<T>,
    write: fn(&mut T),
) {
    if !has_path {
        return;
    }
    *slot = Some(cx.spawn(async move |this, cx| {
        cx.background_executor().timer(delay).await;
        let _ = this.update(cx, |store, _| write(store));
    }));
}

/// One wrapper per persisted store: debounce when it has a path and write through its writer.
macro_rules! debounce_store {
    ($store:ident, $cx:ident, $delay:expr) => {
        crate::save_scheduler::schedule(
            $store.path.is_some(),
            &mut $store.save_task,
            $delay,
            $cx,
            Self::send_to_writer,
        )
    };
}
pub(crate) use debounce_store;

/// Runs `save` on a background thread after `delay`, unless one is already waiting; clears the
/// flag before `save` runs, and also when the thread cannot start.
pub(crate) fn save_soon(
    saving: &'static std::sync::atomic::AtomicBool,
    name: &'static str,
    delay: Duration,
    save: impl FnOnce() + Send + 'static,
) {
    use std::sync::atomic::Ordering;
    if cfg!(test) || saving.swap(true, Ordering::AcqRel) {
        return;
    }
    if let Err(err) = std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            std::thread::sleep(delay);
            saving.store(false, Ordering::Release);
            save();
        })
    {
        log::error!("failed to spawn thread {name}: {err}");
        saving.store(false, Ordering::Release);
    }
}

/// Starts the one ordered writer thread for a store, dropping older queued snapshots when a newer
/// one arrives; ends when the store drops its sender.
pub(crate) fn spawn_writer<T: Send + 'static>(
    name: &str,
    save: impl Fn(T) + Send + 'static,
) -> flume::Sender<T> {
    let (tx, rx) = flume::unbounded::<T>();
    crate::explorer::spawn_thread(name, move || {
        while let Ok(mut value) = rx.recv() {
            while let Ok(newer) = rx.try_recv() {
                value = newer;
            }
            save(value);
        }
    });
    tx
}
