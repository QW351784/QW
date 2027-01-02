//! The sync status of a cloud folder's items (the Status column, and the mark beside the name while
//! the column is off), as File Explorer shows it: icons, with their text in the tooltip.
//!
//! The entry's attributes give a first answer at once; Windows' own sync status replaces it when
//! it arrives. Only the rows drawn are asked, off this thread, the last ones drawn first: an item
//! takes about 10 ms with OneDrive.
//!
//! The end of an upload changes nothing on the disk that the folder watcher could see, so an item
//! that is pending, syncing, in warning or in error is asked again every [`ASK_AGAIN`] for as
//! long as it is drawn. This module owns the pure asking/answering state machine; the GPUI task,
//! Windows `rf-win::syncstatus` reader, icons and tooltips stay in the app. Ported from RustyFiles
//! `rf-app/src/folder_view/sync_ext.rs` (MIT).

#![forbid(unsafe_code)]

use crate::fast::{Map as HashMap, Set as HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use crate::syncstate::{SyncState, SyncStatus};

/// How long a pending/syncing/error/warning item waits before it is asked again while still drawn.
pub const ASK_AGAIN: Duration = Duration::from_secs(2);
/// After a change on the disk: several come together before one refresh.
pub const CHANGE_SETTLES: Duration = Duration::from_millis(300);
/// How many items one background status read asks for.
pub const BATCH: usize = 16;
/// How often in a row an item that was pending may stay without an answer before its attributes
/// speak for it again.
pub const MISSES: u8 = 5;

/// The sync-query state of the folder view: which items are known, which are queued to ask, which
/// failed reads are retried and how many misses a pending item had.
#[derive(Default, Debug, Clone)]
pub struct SyncExt {
    known: HashMap<Arc<str>, SyncStatus>,
    asked: HashSet<Arc<str>>,
    want: Vec<Arc<str>>,
    /// Answered with a state that ends by itself, and not asked since: what the timer asks again.
    retry: HashSet<Arc<str>>,
    misses: HashMap<Arc<str>, u8>,
}

impl SyncExt {
    /// A fresh state: nothing known, nothing asked.
    pub fn new() -> Self {
        Self::default()
    }

    /// Queues `name` unless it was asked already. Returns whether it was queued.
    pub fn ask(&mut self, name: &Arc<str>) -> bool {
        let new = self.asked.insert(Arc::clone(name));
        if new {
            self.want.push(Arc::clone(name));
        }
        new
    }

    /// Takes the next batch to ask, newest queued items first (the rows last drawn are nearest the
    /// pointer and are wanted first). Empty when nothing waits.
    pub fn next_batch(&mut self) -> Vec<Arc<str>> {
        self.want.split_off(self.want.len().saturating_sub(BATCH))
    }

    /// Every item is asked again when it is drawn; what is shown stays until its new answer is in.
    pub fn ask_all_anew(&mut self) {
        self.asked.clear();
        self.want.clear();
        self.retry.clear();
    }

    /// The answer known for `name`, when Windows has replied at least once.
    pub fn known_status(&self, name: &str) -> Option<&SyncStatus> {
        self.known.get(name)
    }

    /// Whether `name` has already been queued or answered for the current asking round.
    pub fn is_asked(&self, name: &str) -> bool {
        self.asked.contains(name)
    }

    /// Whether some item whose state ends by itself must be asked again (`retry_due` is due).
    pub fn has_retry(&self) -> bool {
        !self.retry.is_empty()
    }

    /// How many items are still waiting to be sent in a batch.
    pub fn waiting(&self) -> usize {
        self.want.len()
    }

    /// Takes the answers for `names` in: what they say replaces what was known of these items. One
    /// without an answer goes back to its attributes, but one that was pending keeps its state for
    /// [`MISSES`] tries: a read that failed once must not end an upload's marks with a green tick.
    /// Returns whether anything shown changed.
    pub fn take_in(&mut self, names: &[Arc<str>], got: Vec<(String, SyncStatus)>) -> bool {
        let mut got: HashMap<String, SyncStatus> = got.into_iter().collect();
        let mut changed = false;
        for name in names {
            let again = match got.remove(&**name) {
                Some(status) => {
                    self.misses.remove(name);
                    let passing = status.state.is_some_and(SyncState::passing);
                    if self.known.get(name) != Some(&status) {
                        self.known.insert(Arc::clone(name), status);
                        changed = true;
                    }
                    passing
                }
                None if self.passing(name) && self.missed(name) < MISSES => true,
                None => {
                    self.misses.remove(name);
                    changed |= self.known.remove(name).is_some();
                    false
                }
            };
            // (a refresh may have come while this answer was on its way: the item is asked anew
            // then, and a second time in the queue it would take its own answer away)
            if again && self.asked.contains(name) && !self.want.contains(name) {
                self.retry.insert(Arc::clone(name));
            }
        }
        changed
    }

    fn passing(&self, name: &Arc<str>) -> bool {
        self.known
            .get(name)
            .and_then(|s| s.state)
            .is_some_and(SyncState::passing)
    }

    fn missed(&mut self, name: &Arc<str>) -> u8 {
        let n = self.misses.entry(Arc::clone(name)).or_default();
        *n = n.saturating_add(1);
        *n
    }

    /// The items of `retry` are asked again the next time they are drawn.
    pub fn retry_due(&mut self) {
        for name in self.retry.drain() {
            self.asked.remove(&name);
        }
    }
}

/// Whether Windows is asked for an item in folder `parent` while the view shows `shown`. The columns
/// view and a search also show other folders' items, and a tag, a library or a search from Home has
/// no folder of its own: those keep the state their attributes give.
pub fn asks_windows(parent: Option<&Path>, shown: Option<&Path>) -> bool {
    shown.is_some() && parent == shown
}

/// The id of an icon of item `name`. The toolkit keeps an open tooltip for as long as the id is the
/// same, so the id changes with what the icon says (`what`) and with the item.
pub fn icon_id(name: &str, what: &str) -> String {
    format!("sync-{what}-{name}")
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;

    use crate::syncstate::{SyncState, SyncStatus};

    use super::{BATCH, MISSES, SyncExt, asks_windows, icon_id};

    fn status(state: SyncState) -> SyncStatus {
        SyncStatus {
            state: Some(state),
            marks: Vec::new(),
        }
    }

    fn names(n: usize) -> Vec<Arc<str>> {
        (0..n).map(|i| format!("f{i}").into()).collect()
    }

    fn all(names: &[Arc<str>], state: SyncState) -> Vec<(String, SyncStatus)> {
        names
            .iter()
            .map(|n| (n.to_string(), status(state)))
            .collect()
    }

    fn draw(s: &mut SyncExt, rows: &[Arc<str>]) {
        for n in rows {
            s.ask(n);
        }
    }

    /// Asks for `rows` and takes in the same answer for each, until none is left to ask.
    fn answer(s: &mut SyncExt, rows: &[Arc<str>], state: SyncState) {
        draw(s, rows);
        loop {
            let batch = s.next_batch();
            if batch.is_empty() {
                break;
            }
            s.take_in(&batch, all(&batch, state));
        }
    }

    /// Issue 2198: an upload ends without a change on the disk, so a pending item is asked again
    /// until it is up to date.
    #[test]
    fn a_pending_item_is_asked_again_until_it_is_up_to_date() {
        let rows = names(2);
        let mut s = SyncExt::default();
        draw(&mut s, &rows);
        let batch = s.next_batch();
        assert!(s.take_in(
            &batch,
            vec![
                ("f0".into(), status(SyncState::Pending)),
                ("f1".into(), status(SyncState::Available)),
            ]
        ));
        s.retry_due();
        draw(&mut s, &rows);
        let batch = s.next_batch();
        assert_eq!(batch, [Arc::clone(&rows[0])]);
        // the same answer again draws nothing anew
        assert!(!s.take_in(&batch, all(&batch, SyncState::Pending)));
        s.retry_due();
        draw(&mut s, &rows);
        let batch = s.next_batch();
        assert!(s.take_in(&batch, all(&batch, SyncState::AlwaysHere)));
        s.retry_due();
        draw(&mut s, &rows);
        assert!(s.next_batch().is_empty());
        assert_eq!(s.known[&rows[0]], status(SyncState::AlwaysHere));
    }

    /// The timer came due while a refresh had more pending items queued than one batch takes:
    /// those were queued a second time, and the second of the two took the answer of the first away.
    #[test]
    fn the_timer_leaves_items_that_still_wait_for_their_answer() {
        let rows = names(BATCH + 4);
        let mut s = SyncExt::default();
        answer(&mut s, &rows, SyncState::Pending);
        s.ask_all_anew();
        draw(&mut s, &rows);
        let first = s.next_batch();
        s.retry_due();
        draw(&mut s, &rows);
        assert_eq!(s.want.len(), 4);
        s.take_in(&first, all(&first, SyncState::Pending));
        answer(&mut s, &rows, SyncState::Pending);
        assert!(
            rows.iter()
                .all(|n| s.known.get(n) == Some(&status(SyncState::Pending)))
        );
        s.retry_due();
        assert!(s.asked.is_empty());
    }

    /// An answer that was on its way when a refresh came must not make its item due while that is
    /// queued anew.
    #[test]
    fn a_late_answer_does_not_queue_its_item_twice() {
        let rows = names(1);
        for drawn_before_the_answer in [true, false] {
            let mut s = SyncExt::default();
            draw(&mut s, &rows);
            let late = s.next_batch();
            s.ask_all_anew();
            if drawn_before_the_answer {
                draw(&mut s, &rows);
            }
            s.take_in(&late, all(&late, SyncState::Pending));
            draw(&mut s, &rows);
            s.retry_due();
            draw(&mut s, &rows);
            assert_eq!(s.next_batch(), rows);
        }
    }

    #[test]
    fn a_pending_item_outlives_a_read_that_failed() {
        let rows = names(1);
        let mut s = SyncExt::default();
        answer(&mut s, &rows, SyncState::Syncing);
        for _ in 1..MISSES {
            s.retry_due();
            draw(&mut s, &rows);
            assert_eq!(s.next_batch(), rows);
            assert!(!s.take_in(&rows, Vec::new()));
            assert_eq!(s.known[&rows[0]], status(SyncState::Syncing));
        }
        // an answer starts the count anew
        s.retry_due();
        answer(&mut s, &rows, SyncState::Error);
        assert!(s.misses.is_empty());
        assert_eq!(s.known[&rows[0]], status(SyncState::Error));
    }

    #[test]
    fn an_item_without_an_answer_goes_back_to_its_attributes() {
        let rows = names(1);
        let mut s = SyncExt::default();
        answer(&mut s, &rows, SyncState::Available);
        assert!(s.take_in(&rows, Vec::new()));
        assert!(s.known.is_empty() && s.retry.is_empty());
        // one that was pending does so after a few tries, and is left alone then
        s.ask_all_anew();
        answer(&mut s, &rows, SyncState::Syncing);
        let tries = (1..=20).find(|_| s.take_in(&rows, Vec::new()));
        assert_eq!(tries, Some(MISSES as usize));
        s.retry_due();
        s.ask_all_anew();
        draw(&mut s, &rows);
        assert!(!s.take_in(&rows, Vec::new()));
        assert!(s.known.is_empty() && s.retry.is_empty() && s.misses.is_empty());
    }

    /// A tag, a library or a search from Home shows items of many folders and has none itself:
    /// their badge went missing.
    #[test]
    fn only_the_shown_folders_own_items_are_asked_of_windows() {
        let (a, b) = (Path::new("a"), Path::new("b"));
        assert!(asks_windows(Some(a), Some(a)));
        assert!(!asks_windows(Some(b), Some(a)));
        assert!(!asks_windows(Some(a), None));
        assert!(!asks_windows(None, Some(a)));
        assert!(!asks_windows(None, None));
    }

    #[test]
    fn an_icons_id_changes_with_its_text_and_its_item() {
        assert_eq!(icon_id("a.txt", "Syncing"), icon_id("a.txt", "Syncing"));
        assert_ne!(icon_id("a.txt", "Syncing"), icon_id("a.txt", "Available"));
        assert_ne!(icon_id("a.txt", "Syncing"), icon_id("b.txt", "Syncing"));
    }

    #[test]
    fn the_public_accessors_report_known_and_queued_state() {
        let rows = names(2);
        let mut s = SyncExt::new();
        assert!(s.ask(&rows[0]));
        assert!(!s.ask(&rows[0]));
        assert!(s.is_asked("f0"));
        assert_eq!(s.waiting(), 1);
        let batch = s.next_batch();
        assert_eq!(s.waiting(), 0);
        assert!(s.known_status("f0").is_none());
        s.take_in(&batch, all(&batch, SyncState::OnlineOnly));
        assert_eq!(
            s.known_status("f0").and_then(|st| st.state),
            Some(SyncState::OnlineOnly)
        );
        assert!(!s.has_retry());
        assert!(s.known_status("missing").is_none());
    }
}
