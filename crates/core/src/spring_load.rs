//! Spring-loaded folders: files dragged over a folder and held still there open that folder, so
//! the drop can go deeper. Off by default in settings.
//!
//! [`SpringMachine`] is the timing and nothing else (which target is rested on, since when, where
//! the pointer was), with the clock passed in so it is tested without waiting. GPUI drag events,
//! timers and cues stay in the app. Ported from RustyFiles `rf-app/src/spring_load.rs` (MIT),
//! using numeric surface ids instead of GPUI entity ids.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Identifies the specific drop-target surface/row that owns a spring-load rest, so an off-hover
/// copy of the same folder (sidebar pin, tree row, breadcrumb, other pane) cannot cancel the
/// hovered copy's rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Slot {
    /// A folder row inside a specific folder-view pane.
    List(u64),
    /// A specific node row inside a sidebar tree.
    Tree(u64, usize),
    /// A breadcrumb segment inside an address bar.
    Crumb(u64, usize),
    /// A sidebar entry (pinned folder, drive, cloud root).
    Sidebar(u64, usize),
}

/// How long files rest on a folder before it opens.
pub const SPRING_DELAY: Duration = Duration::from_millis(700);

/// How far (px) the pointer may wander and still count as resting: a hand is never perfectly still.
const SPRING_SLOP: f32 = 6.0;

/// The spring-load timing machine.
#[derive(Default)]
pub struct SpringMachine {
    rest: Option<Rest>,
    /// Counts the rests: a timer task belongs to one number and stops when the machine is on another.
    epoch: u64,
}

struct Rest {
    slot: Slot,
    target: PathBuf,
    since: Instant,
    anchor: (f32, f32),
    fired: bool,
}

/// What [`SpringMachine::over`] decided.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Over {
    /// The rest goes on: no new timer.
    Same,
    /// A new rest began: a timer of this number is to be started.
    Armed(u64),
}

/// What a timer task of one rest number should do now.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Tick {
    /// Open the folder and stop the timer.
    Fire,
    /// Not yet: look again after this long.
    Wait(Duration),
    /// This timer is over (another target, the pointer left, or it fired already).
    Stop,
}

fn parts(p: &Path) -> Vec<String> {
    p.to_string_lossy()
        .split(['\\', '/'])
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// True when `a` and `b` name the same path (case-insensitively and regardless of a trailing
/// separator), checked by text so Windows paths work on any host.
#[must_use]
pub fn same_path(a: &Path, b: &Path) -> bool {
    parts(a) == parts(b)
}

/// True when `dir` is `ancestor` itself or lies inside it (component-wise, case-insensitively).
fn is_same_or_descendant(dir: &Path, ancestor: &Path) -> bool {
    let a = parts(ancestor);
    if a.is_empty() {
        return false;
    }
    parts(dir).starts_with(&a)
}

/// Whether a drag of `sources` may spring-open `target`.
///
/// Opening a dragged folder itself or a folder inside it is refused (nothing dragged could be
/// dropped under it). Opening the folder the dragged items came from IS allowed: once the drag
/// has moved away, resting on the origin folder lets the user return to it.
#[must_use]
pub fn can_open(sources: &[PathBuf], target: &Path) -> bool {
    !sources.is_empty() && !sources.iter().any(|s| is_same_or_descendant(target, s))
}

impl SpringMachine {
    /// The pointer is at `pos` over `target` in `slot` while files are dragged.
    pub fn over(&mut self, slot: Slot, target: &Path, pos: (f32, f32), now: Instant) -> Over {
        if let Some(r) = self.rest.as_mut()
            && r.slot == slot
            && same_path(&r.target, target)
        {
            let (dx, dy) = (pos.0 - r.anchor.0, pos.1 - r.anchor.1);
            if dx * dx + dy * dy <= SPRING_SLOP * SPRING_SLOP {
                return Over::Same;
            }
            // moved: the wait begins again from here
            r.since = now;
            r.anchor = pos;
            if std::mem::take(&mut r.fired) {
                // it had opened already, and a new rest on the same folder is a new wish
                self.epoch += 1;
                return Over::Armed(self.epoch);
            }
            return Over::Same;
        }
        self.epoch += 1;
        self.rest = Some(Rest {
            slot,
            target: target.to_path_buf(),
            since: now,
            anchor: pos,
            fired: false,
        });
        Over::Armed(self.epoch)
    }

    /// The pointer is not over `target` in `slot` (any more).
    pub fn leave(&mut self, slot: Slot, target: &Path) {
        if self
            .rest
            .as_ref()
            .is_some_and(|r| r.slot == slot && same_path(&r.target, target))
        {
            self.end();
        }
    }

    /// The drag is over (dropped, cancelled or gone).
    pub fn end(&mut self) {
        self.rest = None;
        self.epoch += 1;
    }

    /// What the timer task of rest number `epoch` does now.
    pub fn tick(&mut self, epoch: u64, now: Instant) -> Tick {
        if epoch != self.epoch {
            return Tick::Stop;
        }
        let Some(r) = self.rest.as_mut().filter(|r| !r.fired) else {
            return Tick::Stop;
        };
        let elapsed = now.saturating_duration_since(r.since);
        if elapsed >= SPRING_DELAY {
            r.fired = true;
            Tick::Fire
        } else {
            Tick::Wait(SPRING_DELAY.checked_sub(elapsed).unwrap_or(Duration::ZERO))
        }
    }

    /// How far (0 to 1) the wait on `target` in `slot` has come, for the cue; `None` when it is
    /// not waited on.
    #[must_use]
    pub fn progress(&self, slot: Slot, target: &Path, now: Instant) -> Option<f32> {
        let r = self
            .rest
            .as_ref()
            .filter(|r| !r.fired && r.slot == slot && same_path(&r.target, target))?;
        Some(
            (now.saturating_duration_since(r.since).as_secs_f32() / SPRING_DELAY.as_secs_f32())
                .min(1.0),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ms: u64, base: Instant) -> Instant {
        base + Duration::from_millis(ms)
    }

    fn armed(o: Over) -> u64 {
        match o {
            Over::Armed(e) => e,
            Over::Same => panic!("expected a new rest"),
        }
    }

    #[test]
    fn fires_after_the_delay_on_the_same_target() {
        let (mut m, t0, s) = (SpringMachine::default(), Instant::now(), Slot::List(1));
        let e = armed(m.over(s, Path::new(r"C:\a"), (10., 10.), t0));
        assert!(matches!(m.tick(e, at(100, t0)), Tick::Wait(_)));
        assert_eq!(
            m.over(s, Path::new(r"C:\a"), (12., 11.), at(300, t0)),
            Over::Same
        );
        assert_eq!(m.tick(e, at(700, t0)), Tick::Fire);
    }

    #[test]
    fn a_new_target_starts_the_wait_again_and_ends_the_old_timer() {
        let (mut m, t0, s) = (SpringMachine::default(), Instant::now(), Slot::List(1));
        let e1 = armed(m.over(s, Path::new(r"C:\a"), (10., 10.), t0));
        let e2 = armed(m.over(s, Path::new(r"C:\b"), (10., 10.), at(500, t0)));
        assert_eq!(
            m.tick(e1, at(700, t0)),
            Tick::Stop,
            "the first folder's timer is dead"
        );
        assert!(
            matches!(m.tick(e2, at(900, t0)), Tick::Wait(_)),
            "the second has waited only 400 ms"
        );
        assert_eq!(m.tick(e2, at(1200, t0)), Tick::Fire);
    }

    #[test]
    fn a_big_move_on_the_same_target_waits_again_but_a_small_one_does_not() {
        let (mut m, t0, s) = (SpringMachine::default(), Instant::now(), Slot::List(1));
        let e = armed(m.over(s, Path::new(r"C:\a"), (0., 0.), t0));
        assert_eq!(
            m.over(s, Path::new(r"C:\a"), (3., 3.), at(400, t0)),
            Over::Same
        );
        assert_eq!(
            m.over(s, Path::new(r"C:\a"), (30., 0.), at(500, t0)),
            Over::Same
        );
        // the same timer goes on, measuring from the move at 500 ms
        assert!(matches!(m.tick(e, at(700, t0)), Tick::Wait(_)));
        assert_eq!(m.tick(e, at(1200, t0)), Tick::Fire);
    }

    #[test]
    fn it_does_not_fire_twice_for_the_same_rest() {
        let (mut m, t0, s) = (SpringMachine::default(), Instant::now(), Slot::List(1));
        let e = armed(m.over(s, Path::new(r"C:\a"), (0., 0.), t0));
        assert_eq!(m.tick(e, at(700, t0)), Tick::Fire);
        assert_eq!(m.tick(e, at(1400, t0)), Tick::Stop);
        assert_eq!(
            m.over(s, Path::new(r"C:\a"), (1., 1.), at(1500, t0)),
            Over::Same
        );
        // a real move and a new rest on it is a new wish
        let e2 = armed(m.over(s, Path::new(r"C:\a"), (40., 40.), at(1600, t0)));
        assert_ne!(e, e2);
        assert_eq!(m.tick(e2, at(2300, t0)), Tick::Fire);
    }

    #[test]
    fn leaving_or_ending_the_drag_cancels() {
        let (mut m, t0, s) = (SpringMachine::default(), Instant::now(), Slot::List(1));
        let e = armed(m.over(s, Path::new(r"C:\a"), (0., 0.), t0));
        m.leave(s, Path::new(r"C:\other"));
        assert!(
            matches!(m.tick(e, at(100, t0)), Tick::Wait(_)),
            "another target's leave is not ours"
        );
        m.leave(s, Path::new(r"c:\A"));
        assert_eq!(m.tick(e, at(700, t0)), Tick::Stop);
        let e = armed(m.over(s, Path::new(r"C:\a"), (0., 0.), at(800, t0)));
        m.end();
        assert_eq!(m.tick(e, at(1600, t0)), Tick::Stop);
        assert_eq!(m.progress(s, Path::new(r"C:\a"), at(1600, t0)), None);
    }

    #[test]
    fn progress_grows_to_one_for_the_waited_folder_only() {
        let (mut m, t0, s) = (SpringMachine::default(), Instant::now(), Slot::List(1));
        m.over(s, Path::new(r"C:\a"), (0., 0.), t0);
        let half = m.progress(s, Path::new(r"C:\a"), at(350, t0)).unwrap();
        assert!((half - 0.5).abs() < 0.01);
        let full = m.progress(s, Path::new(r"C:\a"), at(5000, t0)).unwrap();
        assert!((full - 1.0).abs() < 1e-6);
        assert_eq!(m.progress(s, Path::new(r"C:\b"), at(350, t0)), None);
    }

    /// A folder shown in more than one place at once must not have its off-hover copies cancel
    /// or flicker the hovered copy's rest on every drag-move event.
    #[test]
    fn off_hover_copies_of_the_same_folder_do_not_cancel_the_active_rest() {
        let (mut m, t0) = (SpringMachine::default(), Instant::now());
        let downloads = Path::new(r"C:\Users\me\Downloads");
        let list = Slot::List(1);
        let other_pane = Slot::List(2);
        let sidebar_pin = Slot::Sidebar(3, 1);
        let sidebar_drive = Slot::Sidebar(3, 7);
        let tree_row = Slot::Tree(4, 12);
        let crumb = Slot::Crumb(3, 2);

        let e = armed(m.over(list, downloads, (120., 80.), t0));

        // Repeated drag-over dispatches invoke `leave` on every non-hovered copy of the same path.
        for other in [other_pane, sidebar_pin, sidebar_drive, tree_row, crumb] {
            m.leave(other, downloads);
        }

        // The hovered copy keeps its progress smoothly; the other copies show no spring cue.
        let half = m.progress(list, downloads, at(350, t0)).unwrap();
        assert!((half - 0.5).abs() < 0.01);
        assert_eq!(m.progress(sidebar_pin, downloads, at(350, t0)), None);
        assert_eq!(m.progress(tree_row, downloads, at(350, t0)), None);
        assert_eq!(m.tick(e, at(700, t0)), Tick::Fire);
    }

    #[test]
    fn moving_directly_between_two_copies_of_the_same_folder_works_in_either_dispatch_order() {
        let (mut m, t0) = (SpringMachine::default(), Instant::now());
        let downloads = Path::new(r"C:\Users\me\Downloads");
        let list = Slot::List(1);
        let sidebar = Slot::Sidebar(2, 0);

        // Dispatch order 1: new slot's `over` runs before old slot's `leave`.
        let e1 = armed(m.over(list, downloads, (300., 80.), t0));
        let e2 = armed(m.over(sidebar, downloads, (40., 80.), at(200, t0)));
        m.leave(list, downloads);
        assert_eq!(m.tick(e1, at(700, t0)), Tick::Stop);
        assert_eq!(m.tick(e2, at(900, t0)), Tick::Fire);

        // Dispatch order 2: two sidebar rows for the same drive (pinned C:\ and Drives C:\).
        let drive_pin = Slot::Sidebar(2, 2);
        let drive_row = Slot::Sidebar(2, 9);
        let e3 = armed(m.over(drive_pin, Path::new(r"C:\"), (40., 120.), at(1000, t0)));
        m.leave(drive_row, Path::new(r"C:\"));
        assert_eq!(m.tick(e3, at(1700, t0)), Tick::Fire);
    }

    #[test]
    fn can_return_to_origin_folder_but_never_into_a_dragged_folder_or_its_child() {
        let root = PathBuf::from("root");
        let downloads = root.join("Downloads");
        let file = downloads.join("archive.zip");
        let sub = downloads.join("Sub");
        let inner = sub.join("Inner");
        let sibling = root.join("Downloads2");

        // Returning to the origin folder or its drive/parent is allowed.
        assert!(
            can_open(std::slice::from_ref(&file), &downloads),
            "a file's origin folder can be spring-opened again"
        );
        assert!(
            can_open(std::slice::from_ref(&file), &root),
            "an ancestor of the origin folder can be spring-opened"
        );
        assert!(
            can_open(std::slice::from_ref(&sub), &downloads),
            "a dragged folder's parent can be spring-opened again"
        );
        assert!(
            can_open(std::slice::from_ref(&downloads), &sibling),
            "a sibling sharing a name prefix is not a descendant"
        );

        // Dragging a folder onto itself or inside its own subtree is still refused.
        assert!(!can_open(std::slice::from_ref(&downloads), &downloads));
        assert!(!can_open(std::slice::from_ref(&downloads), &sub));
        assert!(!can_open(std::slice::from_ref(&downloads), &inner));
        assert!(
            !can_open(&[file, sub], &inner),
            "if any dragged item is an ancestor, refuse"
        );
        assert!(!can_open(&[], &downloads), "empty drag never opens");
    }

    #[test]
    fn windows_paths_match_case_insensitively_and_ignore_trailing_slash() {
        let file = vec![PathBuf::from(r"F:\Downloads\clip.mp4")];
        let folder = vec![PathBuf::from(r"F:\Downloads\Photos")];
        assert!(can_open(&file, Path::new(r"f:\downloads")));
        assert!(can_open(&file, Path::new(r"F:\Downloads\")));
        assert!(can_open(&file, Path::new(r"F:\")));
        assert!(!can_open(&folder, Path::new(r"f:\downloads\photos")));
        assert!(!can_open(&folder, Path::new(r"f:\downloads\photos\2026")));
        assert!(same_path(
            Path::new(r"F:\Downloads"),
            Path::new(r"f:\downloads\")
        ));
    }
}
