//! Debounced store writes shared by the app's small persisted stores.
//!
//! Each store already owns its writer (`send_to_writer`); this only restarts the timer and
//! schedules the write, so bookmarks, folder history, workspaces and the shelf do not keep four
//! copies of the same spawn logic.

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
