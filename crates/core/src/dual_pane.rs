//! Dual-pane state for a split tab: two panes with their own folder, history, selection and
//! sort order, the split axis (left/right or top/bottom), the divider ratio, which pane has
//! focus and whether navigating one pane moves the other. Pure data, saved with the workspace.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// How the two panes sit next to each other.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SplitAxis {
    /// Side by side, divider vertical (Arke's original split).
    #[default]
    Horizontal,
    /// Stacked, divider horizontal (top/bottom).
    Vertical,
}

/// Which of the two panes is meant.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Side {
    /// Left (horizontal) or top (vertical) pane.
    #[default]
    First,
    /// Right (horizontal) or bottom (vertical) pane.
    Second,
}

/// What a pane is sorted by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortKey {
    /// File name, natural order.
    #[default]
    Name,
    /// Size in bytes.
    Size,
    /// Last modified time.
    Modified,
    /// File kind / extension.
    Kind,
}

/// A pane's sort order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sort {
    /// The column sorted by.
    pub key: SortKey,
    /// Largest / last first when true.
    pub descending: bool,
}

impl Default for Sort {
    fn default() -> Self {
        Self {
            key: SortKey::Name,
            descending: false,
        }
    }
}

/// One pane: where it is, how it got there, what is selected and how it is sorted.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PaneState {
    /// The folder the pane shows.
    pub path: PathBuf,
    /// Sort order of the listing.
    pub sort: Sort,
    /// Selected file or folder (full path), if any.
    pub selected: Option<PathBuf>,
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
}

impl PaneState {
    /// A pane showing `path` with nothing in its history.
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            sort: Sort::default(),
            selected: None,
            back: Vec::new(),
            forward: Vec::new(),
        }
    }

    /// Goes to `path`, remembering where it was so [`Self::go_back`] can return. Going to the
    /// folder that is shown already does nothing (the selection stays).
    pub fn navigate(&mut self, path: &Path) -> bool {
        if path == self.path {
            return false;
        }
        self.back
            .push(std::mem::replace(&mut self.path, path.to_path_buf()));
        self.forward.clear();
        self.selected = None;
        true
    }

    /// Back to the previous folder; `false` when there is none.
    pub fn go_back(&mut self) -> bool {
        let Some(prev) = self.back.pop() else {
            return false;
        };
        let now = std::mem::replace(&mut self.path, prev);
        self.forward.push(now);
        self.selected = None;
        true
    }

    /// Forward again after [`Self::go_back`]; `false` when there is nothing ahead.
    pub fn go_forward(&mut self) -> bool {
        let Some(next) = self.forward.pop() else {
            return false;
        };
        let now = std::mem::replace(&mut self.path, next);
        self.back.push(now);
        self.selected = None;
        true
    }

    /// Whether [`Self::go_back`] would move.
    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    /// Whether [`Self::go_forward`] would move.
    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }
}

/// Smallest and largest divider ratio, so neither pane can be dragged to nothing.
pub const MIN_RATIO: f32 = 0.1;
/// See [`MIN_RATIO`].
pub const MAX_RATIO: f32 = 0.9;

/// A split tab: two panes, how they are laid out and which one is active.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DualPane {
    first: PaneState,
    second: PaneState,
    axis: SplitAxis,
    ratio: f32,
    focus: Side,
    synced: bool,
}

impl DualPane {
    /// Two panes split left/right in half, focus on the first.
    pub fn new(first: PathBuf, second: PathBuf) -> Self {
        Self {
            first: PaneState::new(first),
            second: PaneState::new(second),
            axis: SplitAxis::Horizontal,
            ratio: 0.5,
            focus: Side::First,
            synced: false,
        }
    }

    /// The pane on `side`.
    pub fn pane(&self, side: Side) -> &PaneState {
        match side {
            Side::First => &self.first,
            Side::Second => &self.second,
        }
    }

    /// The pane on `side`, to change it.
    pub fn pane_mut(&mut self, side: Side) -> &mut PaneState {
        match side {
            Side::First => &mut self.first,
            Side::Second => &mut self.second,
        }
    }

    /// The pane that has focus.
    pub fn active(&self) -> &PaneState {
        self.pane(self.focus)
    }

    /// The pane that has focus, to change it.
    pub fn active_mut(&mut self) -> &mut PaneState {
        self.pane_mut(self.focus)
    }

    /// Which pane has focus.
    pub fn focused(&self) -> Side {
        self.focus
    }

    /// Gives focus to `side`.
    pub fn focus(&mut self, side: Side) {
        self.focus = side;
    }

    /// Moves focus to the other pane (Tab key).
    pub fn toggle_focus(&mut self) {
        self.focus = self.other();
    }

    /// The pane without focus.
    pub fn other(&self) -> Side {
        match self.focus {
            Side::First => Side::Second,
            Side::Second => Side::First,
        }
    }

    /// Swaps the two panes (paths, history, everything) and keeps focus on the content that
    /// was active.
    pub fn swap(&mut self) {
        std::mem::swap(&mut self.first, &mut self.second);
        self.focus = self.other();
    }

    /// How the panes are laid out.
    pub fn axis(&self) -> SplitAxis {
        self.axis
    }

    /// Changes the split axis, keeping the ratio.
    pub fn set_axis(&mut self, axis: SplitAxis) {
        self.axis = axis;
    }

    /// Flips between left/right and top/bottom.
    pub fn toggle_axis(&mut self) {
        self.axis = match self.axis {
            SplitAxis::Horizontal => SplitAxis::Vertical,
            SplitAxis::Vertical => SplitAxis::Horizontal,
        };
    }

    /// Divider position: share of the width (or height) the first pane takes.
    pub fn ratio(&self) -> f32 {
        self.ratio
    }

    /// Moves the divider; clamped to [`MIN_RATIO`]..=[`MAX_RATIO`], and a NaN is ignored.
    pub fn set_ratio(&mut self, ratio: f32) {
        if ratio.is_nan() {
            return;
        }
        self.ratio = ratio.clamp(MIN_RATIO, MAX_RATIO);
    }

    /// Whether both panes are scrolled together while browsing.
    pub fn synced(&self) -> bool {
        self.synced
    }

    /// Turns browsing in step on or off.
    pub fn set_synced(&mut self, synced: bool) {
        self.synced = synced;
    }

    /// Navigates the focused pane; when synced, the other pane goes to the same folder.
    pub fn navigate(&mut self, path: &Path) {
        self.active_mut().navigate(path);
        if self.synced {
            let other = self.other();
            self.pane_mut(other).navigate(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_back_and_forward() {
        let mut pane = PaneState::new(PathBuf::from("/a"));
        assert!(!pane.can_go_back());
        assert!(!pane.navigate(Path::new("/a")));
        assert!(pane.navigate(Path::new("/a/b")));
        assert!(pane.navigate(Path::new("/a/b/c")));
        pane.selected = Some(PathBuf::from("/a/b/c/x.txt"));
        assert!(pane.go_back());
        assert_eq!(pane.path, PathBuf::from("/a/b"));
        assert!(pane.selected.is_none());
        assert!(pane.can_go_forward());
        assert!(pane.go_back());
        assert_eq!(pane.path, PathBuf::from("/a"));
        assert!(!pane.go_back());
        assert!(pane.go_forward());
        assert_eq!(pane.path, PathBuf::from("/a/b"));
        // a new folder drops what was ahead
        assert!(pane.navigate(Path::new("/elsewhere")));
        assert!(!pane.can_go_forward());
        assert!(!pane.go_forward());
    }

    #[test]
    fn axis_ratio_focus_swap_and_sync() {
        let mut d = DualPane::new(PathBuf::from("/left"), PathBuf::from("/right"));
        assert_eq!(d.axis(), SplitAxis::Horizontal);
        assert_eq!(d.focused(), Side::First);
        d.toggle_axis();
        assert_eq!(d.axis(), SplitAxis::Vertical);
        d.set_ratio(0.3);
        assert!((d.ratio() - 0.3).abs() < 1e-6);
        d.set_ratio(5.0);
        assert!((d.ratio() - MAX_RATIO).abs() < 1e-6);
        d.set_ratio(-1.0);
        assert!((d.ratio() - MIN_RATIO).abs() < 1e-6);
        d.set_ratio(f32::NAN);
        assert!((d.ratio() - MIN_RATIO).abs() < 1e-6);

        d.focus(Side::Second);
        assert_eq!(d.active().path, PathBuf::from("/right"));
        d.navigate(Path::new("/right/sub"));
        assert_eq!(d.pane(Side::Second).path, PathBuf::from("/right/sub"));
        assert_eq!(d.pane(Side::First).path, PathBuf::from("/left"));

        d.set_synced(true);
        d.navigate(Path::new("/shared"));
        assert_eq!(d.pane(Side::First).path, PathBuf::from("/shared"));
        assert_eq!(d.pane(Side::Second).path, PathBuf::from("/shared"));

        // swapping keeps focus on what was active ("/shared" was the second pane's latest)
        d.focus(Side::First);
        d.swap();
        assert_eq!(d.focused(), Side::Second);
        assert_eq!(d.active().path, PathBuf::from("/shared"));
        d.toggle_focus();
        assert_eq!(d.focused(), Side::First);
    }

    #[test]
    fn state_round_trips_through_json() {
        let mut d = DualPane::new(PathBuf::from("/a"), PathBuf::from("/b"));
        d.set_axis(SplitAxis::Vertical);
        d.set_ratio(0.25);
        d.pane_mut(Side::Second).sort = Sort {
            key: SortKey::Size,
            descending: true,
        };
        let json = serde_json::to_string(&d).expect("json");
        let back: DualPane = serde_json::from_str(&json).expect("back");
        assert_eq!(back, d);
    }
}
