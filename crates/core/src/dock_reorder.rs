//! Reordering the dock's icons by dragging. Pure: the pointer, the slots and the clock are
//! arguments, so the rules and the state of a drag are tested without a window.
//!
//! THE RULES. A press that moves no more than [`DRAG_START`] sideways stays a click, whatever else
//! the pointer does. Beyond that the icon is picked up: it follows the pointer along the dock, the
//! other icons make room by sliding into the slots the new order gives them, and on release it
//! stays where it was dropped.
//!
//! * A pinned app goes anywhere among the pinned apps (the pin list is rewritten in that order).
//! * A running app that is not pinned goes anywhere among the running ones (the remembered order
//!   is rewritten); dropped among the pinned apps it is pinned there, if it can be started again.
//! * The separator, the Recycle Bin and the Downloads folder never move and nothing goes behind
//!   them.
//! * Let go well outside the dock, or cancelled with Escape or the right button: everything goes
//!   back, nothing is changed. Dragging an app out never unpins it.
//!
//! Ported from RustyFiles `rf-app/src/dock/reorder.rs` (MIT), with QW-owned dock item/pin models
//! and a local copy of the dock spring curve so `arke-core` stays free of Win32 and GPUI.

#![forbid(unsafe_code)]

/// How far sideways a press has to move before it is a drag (dock units, logical px at default).
pub const DRAG_START: f32 = 5.0;
/// How long an icon takes to slide into its new slot.
pub const SLIDE_MS: u32 = 150;
/// How far above/below the glass's edge the pointer counts as well outside the dock.
pub const OUTSIDE: f32 = 40.0;
/// How much bigger the icon in the hand is drawn (a fraction of its width).
pub const LIFT_GROW: f32 = 0.08;
/// How opaque the icon in the hand is drawn.
pub const LIFT_OPACITY: f32 = 0.94;
/// Room above the glass that a grown icon can reach into.
pub const HEADROOM: f32 = 12.0;

/// A press that has moved `dx` sideways (dock units): a click or a drag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    /// Within the click threshold.
    Click,
    /// Beyond the drag threshold.
    Drag,
}

/// Classifies a sideways press movement.
#[must_use]
pub fn press_kind(dx: f32) -> Press {
    if dx.abs() > DRAG_START {
        Press::Drag
    } else {
        Press::Click
    }
}

/// A dock app, as far as dragging needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DockApp {
    /// Display name.
    pub name: String,
    /// Group key used to remember the running order.
    pub key: String,
    /// Whether the app is pinned.
    pub pinned: bool,
    /// How the app is started again; `None` when running but not launchable.
    pub launch: Option<String>,
}

/// One item of the dock, as far as dragging needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DockItem {
    /// An app (pinned or running).
    App(DockApp),
    /// The divider between pinned and running apps.
    Separator,
    /// A fixed place (Recycle Bin, Downloads).
    Place,
}

/// A pinned app: its display name and how it starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinnedApp {
    /// Display name.
    pub name: String,
    /// How it starts (the launch text).
    pub launch: String,
}

/// One entry of the pinned order handed to the pin file: an existing pin by its position, or a
/// newly pinned app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Placed {
    /// An existing pin at this index in the old pin list.
    Existing(usize),
    /// A running app newly pinned here.
    New(Box<DockApp>),
}

/// What an item of the dock is for the purpose of moving it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// An app pinned to the dock (running or not).
    Pinned,
    /// A running app that is not pinned; `can_pin`: it can be started again, so a pin can be made.
    Running {
        /// Whether a drop among pinned apps may pin it.
        can_pin: bool,
    },
    /// The separator and the fixed places.
    Fixed,
}

/// The movement kind of each dock item.
#[must_use]
pub fn kinds(items: &[DockItem]) -> Vec<Kind> {
    items
        .iter()
        .map(|i| match i {
            DockItem::App(a) if a.pinned => Kind::Pinned,
            DockItem::App(a) => Kind::Running {
                can_pin: a.launch.is_some(),
            },
            DockItem::Separator | DockItem::Place => Kind::Fixed,
        })
        .collect()
}

fn counts(kinds: &[Kind]) -> (usize, usize, usize) {
    let pinned = kinds.iter().take_while(|k| **k == Kind::Pinned).count();
    let gap = if pinned > 0 {
        kinds[pinned..]
            .iter()
            .take_while(|k| **k == Kind::Fixed)
            .count()
            .min(1)
    } else {
        0
    };
    let running = kinds[pinned + gap..]
        .iter()
        .take_while(|k| matches!(k, Kind::Running { .. }))
        .count();
    (pinned, gap, running)
}

/// The slots (first, last, both included) item `ix` may be carried to; `None` when it cannot be
/// picked up.
#[must_use]
pub fn range(kinds: &[Kind], ix: usize) -> Option<(usize, usize)> {
    let (np, gap, nr) = counts(kinds);
    let first = np + gap;
    match kinds.get(ix)? {
        Kind::Pinned if ix < np => Some((0, np - 1)),
        Kind::Running { can_pin } if ix >= first && ix < first + nr => {
            Some((if *can_pin { 0 } else { first }, first + nr - 1))
        }
        _ => None,
    }
}

/// Of the slots `lo..=hi`, the one whose centre is nearest to `x` (the left one on a tie).
#[must_use]
pub fn nearest(centers: &[f32], lo: usize, hi: usize, x: f32) -> usize {
    let hi = hi.min(centers.len().saturating_sub(1));
    let mut best = lo.min(hi);
    for p in lo..=hi {
        if (centers[p] - x).abs() < (centers[best] - x).abs() {
            best = p;
        }
    }
    best
}

/// The order of `len` items with item `from` carried to slot `to`: `order[slot] = item`.
#[must_use]
pub fn order_after(len: usize, from: usize, to: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..len).filter(|i| *i != from).collect();
    order.insert(to.min(order.len()), from);
    order
}

/// What a drop changes in the model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Landing {
    /// Nothing changes (cancelled, outside, same slot, or not allowed).
    Nothing,
    /// A pinned app from slot `from` to slot `to`: the pin list is moved.
    MovePinned {
        /// Old dock slot.
        from: usize,
        /// New dock slot.
        to: usize,
    },
    /// A running app among the running ones (slots counted from the dock's first).
    MoveRunning {
        /// Old dock slot.
        from: usize,
        /// New dock slot.
        to: usize,
    },
    /// A running app dropped among the pinned ones: pinned at index `at`.
    Pin {
        /// Old dock slot of the running app.
        from: usize,
        /// Index in the pinned section.
        at: usize,
    },
}

/// What dropping item `from` at slot `to` does. `outside`: the pointer is well outside the dock,
/// which cancels.
#[must_use]
pub fn drop_result(kinds: &[Kind], from: usize, to: usize, outside: bool) -> Landing {
    if outside || from == to {
        return Landing::Nothing;
    }
    let Some((lo, hi)) = range(kinds, from) else {
        return Landing::Nothing;
    };
    if to < lo || to > hi {
        return Landing::Nothing;
    }
    let (np, gap, _) = counts(kinds);
    match kinds[from] {
        Kind::Pinned => Landing::MovePinned { from, to },
        Kind::Running { .. } if to < np => Landing::Pin { from, at: to },
        // (dropped on the divider's own slot: it stays a running app, the first of them)
        Kind::Running { .. } => Landing::MoveRunning {
            from,
            to: to.max(np + gap),
        },
        Kind::Fixed => Landing::Nothing,
    }
}

fn pin_from_app(app: &DockApp) -> Option<PinnedApp> {
    app.launch.as_ref().map(|launch| PinnedApp {
        name: app.name.clone(),
        launch: launch.clone(),
    })
}

/// The place in the pin list of each pinned item the island shows, left to right.
fn pin_places(items: &[DockItem], pins: &[PinnedApp]) -> Vec<usize> {
    let mut shown = items
        .iter()
        .filter_map(|i| {
            if let DockItem::App(a) = i {
                a.pinned.then_some(a)
            } else {
                None
            }
        })
        .peekable();
    let mut places = Vec::new();
    for (ix, pin) in pins.iter().enumerate() {
        if shown
            .peek()
            .is_some_and(|a| a.name == pin.name && a.launch.as_ref() == Some(&pin.launch))
        {
            shown.next();
            places.push(ix);
        }
    }
    places
}

/// A drop told in the island's places, told in the pin list's (the same when every pin is shown).
fn in_pin_list(landing: Landing, items: &[DockItem], pins: &[PinnedApp]) -> Landing {
    let places = pin_places(items, pins);
    let place = |n: usize| places.get(n).copied().unwrap_or(pins.len());
    match landing {
        Landing::MovePinned { from, to } => Landing::MovePinned {
            from: place(from),
            to: place(to),
        },
        Landing::Pin { from, at } => Landing::Pin {
            from,
            at: place(at),
        },
        other => other,
    }
}

/// Changes the island's model for a drop: the pin list (`pins`) or the remembered order of the
/// running apps (`seen`, the group keys). `items` are the island's items as drawn. Returns false
/// when nothing could be changed (a drop of nothing, an app that cannot be pinned).
pub fn apply_landing(
    landing: Landing,
    items: &[DockItem],
    pins: &mut Vec<PinnedApp>,
    seen: &mut Vec<String>,
) -> bool {
    let pinned = items
        .iter()
        .take_while(|i| matches!(i, DockItem::App(a) if a.pinned))
        .count();
    let first_running =
        pinned + usize::from(pinned > 0 && matches!(items.get(pinned), Some(DockItem::Separator)));
    match in_pin_list(landing, items, pins) {
        Landing::MovePinned { from, to } if from < pins.len() && to < pins.len() => {
            move_item(pins, from, to);
            true
        }
        Landing::MoveRunning { from, to } if from >= first_running && to >= first_running => {
            let mut keys: Vec<String> = items
                .iter()
                .skip(pinned)
                .filter_map(|i| {
                    if let DockItem::App(a) = i {
                        (!a.pinned).then(|| a.key.clone())
                    } else {
                        None
                    }
                })
                .collect();
            if from - first_running >= keys.len() || to - first_running >= keys.len() {
                return false;
            }
            move_item(&mut keys, from - first_running, to - first_running);
            *seen = fill_slots(seen, &keys);
            true
        }
        Landing::Pin { from, at } => {
            let Some(DockItem::App(app)) = items.get(from) else {
                return false;
            };
            let Some(pin) = pin_from_app(app) else {
                return false;
            };
            pins.insert(at.min(pins.len()), pin);
            true
        }
        _ => false,
    }
}

/// Whether the pointer at height `y` is well outside a glass with top `glass_top` and bottom
/// `glass_bottom` (dock units).
#[must_use]
pub fn is_outside(y: f32, glass_top: f32, glass_bottom: f32) -> bool {
    y < glass_top - OUTSIDE || y > glass_bottom + OUTSIDE
}

/// Whether the pointer at (`x`, `y`) is clearly not on the dock: beside the glass, under it, or
/// above it by more than the headroom a grown icon reaches into (window units; `glass` is
/// `[x, y, w, h]`).
#[must_use]
pub fn off_island(x: f32, y: f32, glass: [f32; 4]) -> bool {
    x < glass[0] || x > glass[0] + glass[2] || y < glass[1] - HEADROOM || y > glass[1] + glass[3]
}

/// The right button that puts an icon back is not a request for a menu or for Task Manager. Its
/// release comes to two handlers, the icon's and then the row's: the icon only looks, the row
/// takes the flag, so both are stopped by the one press.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RightGuard {
    armed: bool,
}

impl RightGuard {
    /// The right button went down; `carrying`: an icon was in the hand, and this press puts it back.
    pub fn press(&mut self, carrying: bool) {
        self.armed = carrying;
    }

    /// The release reached an icon: swallowed? (Does not use the flag up.)
    #[must_use]
    pub fn icon_up(&self) -> bool {
        self.armed
    }

    /// The release reached the row, the last handler: swallowed? Uses the flag up.
    pub fn row_up(&mut self) -> bool {
        std::mem::take(&mut self.armed)
    }
}

/// The places of the pinned apps after a drop, for the pin file, when the drop changes the pin
/// list; `None` for a drop that does not touch the file (running order is session-only).
#[must_use]
pub fn placed(landing: Landing, items: &[DockItem], pins: &[PinnedApp]) -> Option<Vec<Placed>> {
    let pin_count = pins.len();
    match in_pin_list(landing, items, pins) {
        Landing::MovePinned { from, to } if from < pin_count && to < pin_count => {
            let mut order: Vec<usize> = (0..pin_count).collect();
            move_item(&mut order, from, to);
            Some(order.into_iter().map(Placed::Existing).collect())
        }
        Landing::Pin { from, at } => {
            let Some(DockItem::App(app)) = items.get(from) else {
                return None;
            };
            let mut order: Vec<Placed> = (0..pin_count).map(Placed::Existing).collect();
            order.insert(at.min(pin_count), Placed::New(Box::new(app.clone())));
            Some(order)
        }
        _ => None,
    }
}

/// Carries the element at `from` to `to`, the ones between shifting by one.
pub fn move_item<T>(v: &mut Vec<T>, from: usize, to: usize) {
    if from >= v.len() || from == to {
        return;
    }
    let x = v.remove(from);
    v.insert(to.min(v.len()), x);
}

/// The list `all` with the elements in `subset` put in the order `subset` has, each in a place the
/// subset held before. A subset not made of exactly the elements it stands for leaves the list
/// as it was.
#[must_use]
pub fn fill_slots(all: &[String], subset: &[String]) -> Vec<String> {
    let held: Vec<usize> = all
        .iter()
        .enumerate()
        .filter(|(_, k)| subset.contains(k))
        .map(|(i, _)| i)
        .collect();
    let mut sorted_a: Vec<&String> = held.iter().map(|&i| &all[i]).collect();
    let mut sorted_b: Vec<&String> = subset.iter().collect();
    sorted_a.sort();
    sorted_b.sort();
    if sorted_a != sorted_b {
        return all.to_vec();
    }
    let mut out = all.to_vec();
    for (slot, key) in held.iter().zip(subset) {
        out[*slot].clone_from(key);
    }
    out
}

// ---------------------------------------------------------------------------------------------
// The dock's fixed-time spring (a local copy of RustyFiles' `rf-win/dock/spring.rs` arithmetic).

const MAX_SPRING_BOUNCE: f32 = 0.6;
const CURVE_REACH: f32 = 7.854;

#[derive(Clone, Copy, Debug)]
struct Spring {
    omega: f32,
    zeta: f32,
}

impl Spring {
    fn new(duration_ms: f32, bounce: f32) -> Self {
        let d = if duration_ms.is_finite() {
            duration_ms.max(1.0)
        } else {
            1.0
        };
        let b = if bounce.is_finite() {
            bounce.clamp(0.0, MAX_SPRING_BOUNCE)
        } else {
            0.0
        };
        Self {
            omega: std::f32::consts::TAU / d,
            zeta: 1.0 - b,
        }
    }

    fn at(&self, e0: f32, v0: f32, t_ms: f32) -> (f32, f32) {
        let t = if t_ms.is_finite() { t_ms.max(0.0) } else { 0.0 };
        let (w, z) = (self.omega, self.zeta);
        if z >= 1.0 {
            let c = v0 + w * e0;
            let decay = (-w * t).exp();
            return ((e0 + c * t) * decay, (v0 - w * c * t) * decay);
        }
        let wd = w * (1.0 - z * z).sqrt();
        let decay = (-z * w * t).exp();
        let (s, c) = (wd * t).sin_cos();
        let b = (v0 + z * w * e0) / wd;
        (
            decay * (e0 * c + b * s),
            decay * (v0 * c - (w * w * e0 + z * w * v0) / wd * s),
        )
    }
}

fn curve_with(x: f32, bounce: f32) -> f32 {
    if !x.is_finite() || x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let s = Spring::new(1.0, bounce);
    let reach = CURVE_REACH / s.omega;
    let at = |x: f32| 1.0 + s.at(-1.0, 0.0, reach * x).0;
    at(x) / at(1.0)
}

/// A slide: the icon is `from` dock units away from its slot at `t0` (ms on the dock's clock) and
/// goes into it as the dock's spring over the slide's time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Slide {
    /// Starting distance from the slot in dock units.
    pub from: f32,
    /// Start time in dock milliseconds.
    pub t0: u64,
    /// How far it swings past its slot (0: not at all).
    pub bounce: f32,
}

impl Slide {
    /// How far the icon still is from its slot at `now`.
    #[must_use]
    pub fn offset(&self, now: u64, duration_ms: u32) -> f32 {
        let elapsed = now.saturating_sub(self.t0);
        if duration_ms == 0 || elapsed >= u64::from(duration_ms) {
            return 0.0;
        }
        self.from * (1.0 - curve_with(elapsed as f32 / duration_ms as f32, self.bounce))
    }

    /// Whether it is still moving at `now`.
    #[must_use]
    pub fn running(&self, now: u64, duration_ms: u32) -> bool {
        self.from != 0.0 && now.saturating_sub(self.t0) < u64::from(duration_ms)
    }
}

/// The slide of an icon that stood at `old_x` (drawn `old_offset` away from it) and now has its
/// slot at `new_x`.
#[must_use]
pub fn slide_from(old_x: f32, old_offset: f32, new_x: f32) -> f32 {
    old_x + old_offset - new_x
}

/// Where the icon in the hand is drawn: the pointer less where it was grabbed, kept between the
/// slots' ends.
#[must_use]
pub fn follow_x(pointer_x: f32, grab: f32, lo: f32, hi: f32) -> f32 {
    let (lo, hi) = if lo <= hi { (lo, hi) } else { (hi, lo) };
    (pointer_x - grab).clamp(lo, hi)
}

/// A drag in progress.
#[derive(Clone, Debug)]
pub struct Drag {
    /// The item in the hand (its index before the drag).
    pub ix: usize,
    kinds: Vec<Kind>,
    range: (usize, usize),
    /// Where the pointer was in the icon's slot when picked up.
    grab: f32,
    /// `order[slot] = item`.
    order: Vec<usize>,
    /// Per item: how far it still is from its slot.
    slides: Vec<Slide>,
    /// The item in the hand: its distance from where the pointer would put it.
    lift: Slide,
    /// The pointer is well outside the dock: everything is shown as it will be put back.
    outside: bool,
    pointer_x: f32,
    /// Where it was last seen vertically (`None` until the first move).
    pointer_y: Option<f32>,
    /// How long a slide takes (`SLIDE_MS`, or 0 with animations off).
    dur: u32,
    /// The slides' bounce.
    bounce: f32,
}

/// How a drag ended.
#[derive(Clone, Debug, PartialEq)]
pub struct Finished {
    /// What the drop changes in the model.
    pub drop: Landing,
    /// `order[slot] = item` of the items as before the drop; identity when nothing changes.
    pub order: Vec<usize>,
    /// The slides to play on, indexed by the NEW item index (the slot).
    pub slides: Vec<Slide>,
    /// The duration the slides play over.
    pub dur: u32,
}

impl Drag {
    /// Picks up item `ix` with the pointer at `pointer_x` (window units, as the slots are).
    /// `None`: that item cannot be moved.
    #[must_use]
    pub fn begin(
        kinds: Vec<Kind>,
        ix: usize,
        pointer_x: f32,
        slots: &[(f32, f32)],
        dur: u32,
        bounce: f32,
    ) -> Option<Self> {
        let range = range(&kinds, ix)?;
        let slot_x = slots.get(ix)?.0;
        let n = kinds.len();
        Some(Self {
            ix,
            kinds,
            range,
            grab: pointer_x - slot_x,
            order: (0..n).collect(),
            slides: vec![Slide::default(); n],
            lift: Slide::default(),
            outside: false,
            pointer_x,
            pointer_y: None,
            dur,
            bounce,
        })
    }

    /// How many items the drag was made for.
    #[must_use]
    pub fn len(&self) -> usize {
        self.order.len()
    }

    /// Whether the drag has no items (it cannot, but keeps the `len`/`is_empty` pair).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    /// The slot item `item` is in now.
    #[must_use]
    pub fn slot_of(&self, item: usize) -> usize {
        self.order.iter().position(|&i| i == item).unwrap_or(item)
    }

    /// The slot the item in the hand would take if let go now.
    #[must_use]
    pub fn target(&self) -> usize {
        self.slot_of(self.ix)
    }

    /// Where the pointer was last seen (window units), `None` before the first move.
    #[must_use]
    pub fn pointer(&self) -> Option<(f32, f32)> {
        self.pointer_y.map(|y| (self.pointer_x, y))
    }

    /// Whether the pointer is well outside the dock.
    #[must_use]
    pub fn is_outside(&self) -> bool {
        self.outside
    }

    /// Where the item in the hand is drawn.
    #[must_use]
    pub fn held_x(&self, slots: &[(f32, f32)], now: u64) -> f32 {
        let base = if self.outside {
            slots[self.ix].0
        } else {
            self.pointer_base(slots)
        };
        base + self.lift.offset(now, self.dur)
    }

    fn pointer_base(&self, slots: &[(f32, f32)]) -> f32 {
        follow_x(
            self.pointer_x,
            self.grab,
            slots[self.range.0].0,
            slots[self.range.1].0,
        )
    }

    /// Where item `item` is drawn: its slot plus the rest of its slide into it. Not for the item
    /// in the hand (use [`Self::held_x`]).
    #[must_use]
    pub fn item_x(&self, item: usize, slots: &[(f32, f32)], now: u64) -> f32 {
        slots[self.slot_of(item)].0 + self.slides[item].offset(now, self.dur)
    }

    /// Whether anything is still sliding at `now`.
    #[must_use]
    pub fn sliding(&self, now: u64) -> bool {
        self.lift.running(now, self.dur) || self.slides.iter().any(|s| s.running(now, self.dur))
    }

    /// The pointer moved to (`x`, `y`), window units; `glass` is `[x, y, w, h]`. Returns true
    /// when what is drawn changes.
    pub fn moved(
        &mut self,
        x: f32,
        y: f32,
        glass: [f32; 4],
        slots: &[(f32, f32)],
        now: u64,
    ) -> bool {
        if slots.len() != self.order.len() {
            return false;
        }
        let was_x = self.held_x(slots, now);
        let was_outside = self.outside;
        self.pointer_x = x;
        self.pointer_y = Some(y);
        self.outside = is_outside(y, glass[1], glass[1] + glass[3]);
        let target = if self.outside {
            self.ix
        } else {
            let held_center = self.pointer_base(slots) + slots[self.ix].1 / 2.0;
            let centers: Vec<f32> = slots.iter().map(|&(sx, w)| sx + w / 2.0).collect();
            nearest(&centers, self.range.0, self.range.1, held_center)
        };
        let mut changed = false;
        if target != self.target() {
            let next = order_after(self.order.len(), self.ix, target);
            for (slot, &item) in next.iter().enumerate() {
                let before = self.slot_of(item);
                if before != slot && item != self.ix {
                    let off = self.slides[item].offset(now, self.dur);
                    self.slides[item] = Slide {
                        from: slide_from(slots[before].0, off, slots[slot].0),
                        t0: now,
                        bounce: self.bounce,
                    };
                }
            }
            self.order = next;
            changed = true;
        }
        if was_outside != self.outside {
            self.lift = Slide {
                from: was_x
                    - if self.outside {
                        slots[self.ix].0
                    } else {
                        self.pointer_base(slots)
                    },
                t0: now,
                bounce: self.bounce,
            };
            changed = true;
        }
        changed || (!self.outside && (was_x - self.held_x(slots, now)).abs() > f32::EPSILON)
    }

    /// The drag ends. `commit`: the button was let go (not Escape, not the right button, not a
    /// lost release). Where the icons are drawn at this moment becomes the start of the slides
    /// that carry them to their final slots.
    #[must_use]
    pub fn finish(self, commit: bool, slots: &[(f32, f32)], now: u64) -> Finished {
        let n = self.order.len();
        let held = self.held_x(slots, now);
        let drop = if commit {
            drop_result(&self.kinds, self.ix, self.target(), self.outside)
        } else {
            Landing::Nothing
        };
        let order: Vec<usize> = if drop == Landing::Nothing {
            (0..n).collect()
        } else {
            self.order.clone()
        };
        let slides = (0..n)
            .map(|slot| {
                let item = order[slot];
                let at = if item == self.ix {
                    held
                } else {
                    self.item_x(item, slots, now)
                };
                Slide {
                    from: slide_from(at, 0.0, slots[slot].0),
                    t0: now,
                    bounce: self.bounce,
                }
            })
            .collect();
        Finished {
            drop,
            order,
            slides,
            dur: self.dur,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two pinned apps, two running ones, the separator and two places: `P P R R | B D`.
    fn row(can_pin: bool) -> Vec<Kind> {
        vec![
            Kind::Pinned,
            Kind::Pinned,
            Kind::Running { can_pin },
            Kind::Running { can_pin },
            Kind::Fixed,
            Kind::Fixed,
            Kind::Fixed,
        ]
    }

    /// Slots 54 apart, 44 wide, the separator thin.
    fn slots() -> Vec<(f32, f32)> {
        vec![
            (12.0, 44.0),
            (66.0, 44.0),
            (120.0, 44.0),
            (174.0, 44.0),
            (228.0, 1.0),
            (239.0, 44.0),
            (293.0, 44.0),
        ]
    }

    const NOW: u64 = 1_000;

    fn glass() -> [f32; 4] {
        [0.0, 12.0, 400.0, 72.0]
    }

    fn app(name: &str, pinned: bool, launch: bool) -> DockItem {
        DockItem::App(DockApp {
            name: name.into(),
            key: name.to_lowercase(),
            pinned,
            launch: launch.then(|| format!("c:/apps/{name}.exe")),
        })
    }

    fn pin_of(name: &str) -> PinnedApp {
        PinnedApp {
            name: name.into(),
            launch: format!("c:/apps/{name}.exe"),
        }
    }

    /// The items of a dock with pins `a`, `b` and running `x`, `y`.
    fn model_items() -> Vec<DockItem> {
        vec![
            app("a", true, true),
            app("b", true, true),
            app("x", false, true),
            app("y", false, true),
            DockItem::Separator,
            DockItem::Place,
            DockItem::Place,
        ]
    }

    fn names(items: &[DockItem]) -> Vec<String> {
        items
            .iter()
            .filter_map(|i| {
                if let DockItem::App(a) = i {
                    Some(format!(
                        "{}{}",
                        a.name.to_lowercase(),
                        if a.pinned { "*" } else { "" }
                    ))
                } else {
                    None
                }
            })
            .collect()
    }

    #[test]
    fn a_press_is_a_click_until_it_moves_more_than_a_few_pixels_sideways() {
        assert_eq!(press_kind(0.0), Press::Click);
        assert_eq!(
            press_kind(DRAG_START),
            Press::Click,
            "limit is still a click"
        );
        assert_eq!(press_kind(-DRAG_START), Press::Click);
        assert_eq!(press_kind(DRAG_START + 0.1), Press::Drag);
        assert_eq!(press_kind(-30.0), Press::Drag, "either way");
    }

    #[test]
    fn a_pinned_app_goes_among_the_pinned_a_running_one_among_the_running() {
        let k = row(false);
        assert_eq!(range(&k, 0), Some((0, 1)));
        assert_eq!(range(&k, 1), Some((0, 1)));
        assert_eq!(range(&k, 2), Some((2, 3)));
        assert_eq!(range(&k, 3), Some((2, 3)));
        for fixed in 4..7 {
            assert_eq!(range(&k, fixed), None, "fixed items are not picked up");
        }
        assert_eq!(range(&k, 9), None);
        assert_eq!(range(&row(true), 2), Some((0, 3)));
        let only_running = [
            Kind::Running { can_pin: true },
            Kind::Running { can_pin: true },
            Kind::Fixed,
        ];
        assert_eq!(range(&only_running, 1), Some((0, 1)));
        assert_eq!(range(&[Kind::Fixed, Kind::Fixed], 0), None);
    }

    #[test]
    fn the_nearest_slot_is_found_within_the_allowed_ones() {
        let centers = [34.0, 88.0, 142.0, 196.0];
        assert_eq!(nearest(&centers, 0, 3, 40.0), 0);
        assert_eq!(nearest(&centers, 0, 3, 100.0), 1);
        assert_eq!(nearest(&centers, 0, 3, 1000.0), 3);
        assert_eq!(nearest(&centers, 0, 3, -1000.0), 0);
        assert_eq!(nearest(&centers, 0, 1, 196.0), 1, "never outside range");
        assert_eq!(nearest(&centers, 2, 3, 0.0), 2);
        assert_eq!(nearest(&centers, 0, 3, 61.0), 0, "a tie goes left");
        assert_eq!(nearest(&centers, 3, 9, 1000.0), 3, "range cut to row");
    }

    #[test]
    fn the_order_after_carrying_an_item_shifts_the_ones_between() {
        assert_eq!(order_after(5, 1, 3), vec![0, 2, 3, 1, 4]);
        assert_eq!(order_after(5, 3, 1), vec![0, 3, 1, 2, 4]);
        assert_eq!(order_after(5, 2, 2), vec![0, 1, 2, 3, 4]);
        assert_eq!(order_after(3, 0, 2), vec![1, 2, 0]);
    }

    #[test]
    fn a_drop_among_its_own_kind_moves_it_and_same_slot_changes_nothing() {
        let k = row(true);
        assert_eq!(
            drop_result(&k, 0, 1, false),
            Landing::MovePinned { from: 0, to: 1 }
        );
        assert_eq!(
            drop_result(&k, 1, 0, false),
            Landing::MovePinned { from: 1, to: 0 }
        );
        assert_eq!(
            drop_result(&k, 3, 2, false),
            Landing::MoveRunning { from: 3, to: 2 }
        );
        assert_eq!(drop_result(&k, 1, 1, false), Landing::Nothing);
    }

    #[test]
    fn a_running_app_dropped_among_the_pinned_is_pinned_there() {
        let k = row(true);
        assert_eq!(
            drop_result(&k, 2, 0, false),
            Landing::Pin { from: 2, at: 0 }
        );
        assert_eq!(
            drop_result(&k, 3, 1, false),
            Landing::Pin { from: 3, at: 1 }
        );
        assert_eq!(drop_result(&row(false), 2, 0, false), Landing::Nothing);
    }

    #[test]
    fn nothing_goes_where_it_may_not_and_the_fixed_items_do_not_move() {
        let k = row(true);
        assert_eq!(drop_result(&k, 0, 2, false), Landing::Nothing);
        assert_eq!(drop_result(&k, 0, 5, false), Landing::Nothing);
        assert_eq!(drop_result(&k, 2, 5, false), Landing::Nothing);
        assert_eq!(drop_result(&k, 4, 0, false), Landing::Nothing, "separator");
        assert_eq!(drop_result(&k, 6, 1, false), Landing::Nothing, "place");
    }

    #[test]
    fn a_drop_well_outside_the_dock_cancels_and_never_unpins() {
        let k = row(true);
        assert_eq!(drop_result(&k, 0, 1, true), Landing::Nothing);
        assert_eq!(drop_result(&k, 2, 0, true), Landing::Nothing);
        assert!(is_outside(-30.0, 12.0, 84.0));
        assert!(!is_outside(-27.0, 12.0, 84.0));
        assert!(!is_outside(50.0, 12.0, 84.0));
        assert!(is_outside(125.0, 12.0, 84.0));
        assert!(!is_outside(123.0, 12.0, 84.0));
    }

    #[test]
    fn items_move_in_a_list_and_a_subset_fills_the_places_it_held() {
        let mut v = vec![1, 2, 3, 4];
        move_item(&mut v, 0, 2);
        assert_eq!(v, vec![2, 3, 1, 4]);
        move_item(&mut v, 3, 0);
        assert_eq!(v, vec![4, 2, 3, 1]);
        move_item(&mut v, 9, 0);
        assert_eq!(v, vec![4, 2, 3, 1], "out of range ignored");
        let s = |a: &[&str]| a.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(
            fill_slots(&s(&["p", "a", "q", "b"]), &s(&["b", "a"])),
            s(&["p", "b", "q", "a"])
        );
        assert_eq!(
            fill_slots(&s(&["p", "a", "q", "b"]), &s(&["a", "b"])),
            s(&["p", "a", "q", "b"])
        );
        assert_eq!(
            fill_slots(&s(&["a", "b"]), &s(&["b", "zzz"])),
            s(&["a", "b"])
        );
        assert_eq!(fill_slots(&s(&["a", "b"]), &s(&["a", "a"])), s(&["a", "b"]));
    }

    #[test]
    fn a_slide_starts_away_from_its_slot_ends_in_it_and_never_overshoots() {
        let s = Slide {
            from: 54.0,
            t0: 100,
            bounce: 0.0,
        };
        assert_eq!(s.offset(100, SLIDE_MS), 54.0);
        assert_eq!(s.offset(100 + u64::from(SLIDE_MS), SLIDE_MS), 0.0);
        assert_eq!(s.offset(10_000, SLIDE_MS), 0.0);
        assert_eq!(s.offset(50, SLIDE_MS), 54.0, "clock behind is start");
        let mut last = 54.0;
        for ms in 0..=SLIDE_MS {
            let o = s.offset(100 + u64::from(ms), SLIDE_MS);
            assert!(
                (0.0..=54.0).contains(&o) && o <= last + 1e-4,
                "monotonic and bounded at {ms}: {o}"
            );
            last = o;
        }
        let back = Slide {
            from: -54.0,
            t0: 0,
            bounce: 0.0,
        };
        assert!((-54.0..=0.0).contains(&back.offset(40, SLIDE_MS)));
        assert_eq!(s.offset(100, 0), 0.0, "no animation arrives at once");
        assert!(s.running(120, SLIDE_MS) && !s.running(100 + u64::from(SLIDE_MS), SLIDE_MS));
        assert!(!Slide::default().running(0, SLIDE_MS));
    }

    #[test]
    fn a_slide_starts_where_the_icon_was_drawn() {
        assert_eq!(slide_from(66.0, 10.0, 120.0), -44.0);
        assert_eq!(slide_from(120.0, 0.0, 66.0), 54.0);
    }

    #[test]
    fn the_icon_in_the_hand_follows_the_pointer_between_the_ends_of_its_zone() {
        assert_eq!(follow_x(100.0, 20.0, 12.0, 66.0), 66.0);
        assert_eq!(follow_x(50.0, 20.0, 12.0, 66.0), 30.0);
        assert_eq!(follow_x(0.0, 20.0, 12.0, 66.0), 12.0);
        assert_eq!(follow_x(50.0, 20.0, 66.0, 12.0), 30.0);
    }

    #[test]
    fn the_models_new_order_is_the_order_the_drag_showed() {
        let pins = vec![pin_of("a"), pin_of("b")];
        let items = model_items();
        let k = kinds(&items);
        let s = slots();
        let shown = |end: &Finished| {
            end.order
                .iter()
                .take(4)
                .map(|&i| names(&items)[i].clone())
                .collect::<Vec<_>>()
        };

        // pinned a carried behind b
        let mut d = Drag::begin(k.clone(), 0, 22.0, &s, SLIDE_MS, 0.0).unwrap();
        d.moved(70.0, 50.0, glass(), &s, NOW);
        let end = d.finish(true, &s, NOW);
        let (mut p2, mut seen) = (pins.clone(), vec!["a".to_string(), "x".into(), "y".into()]);
        assert!(apply_landing(end.drop, &items, &mut p2, &mut seen));
        assert_eq!(shown(&end), ["b*", "a*", "x", "y"]);
        assert_eq!(
            p2.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            ["b", "a"]
        );

        // running y carried in front of x: only remembered order changes
        let mut d = Drag::begin(k.clone(), 3, 180.0, &s, SLIDE_MS, 0.0).unwrap();
        d.moved(100.0, 50.0, glass(), &s, NOW);
        assert_eq!(d.target(), 2);
        let end = d.finish(true, &s, NOW);
        let (mut p2, mut seen) = (pins.clone(), vec!["a".to_string(), "x".into(), "y".into()]);
        assert!(apply_landing(end.drop, &items, &mut p2, &mut seen));
        assert_eq!(p2, pins, "no pin is made or moved");
        assert_eq!(seen, ["a", "y", "x"]);

        // running x carried between the pinned: pinned there
        let mut d = Drag::begin(k, 2, 130.0, &s, SLIDE_MS, 0.0).unwrap();
        d.moved(66.0, 50.0, glass(), &s, NOW);
        assert_eq!(d.target(), 1);
        let end = d.finish(true, &s, NOW);
        assert_eq!(end.drop, Landing::Pin { from: 2, at: 1 });
        let (mut p2, mut seen) = (pins.clone(), vec!["a".to_string(), "x".into(), "y".into()]);
        assert!(apply_landing(end.drop, &items, &mut p2, &mut seen));
        assert_eq!(
            p2.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            ["a", "x", "b"]
        );
        let (mut p3, mut seen3) = (pins.clone(), vec!["a".to_string(), "x".into()]);
        assert!(!apply_landing(
            Landing::Nothing,
            &items,
            &mut p3,
            &mut seen3
        ));
        assert_eq!((p3, seen3), (pins, vec!["a".to_string(), "x".into()]));
    }

    #[test]
    fn running_apps_move_with_the_divider_shown() {
        let pins = vec![pin_of("a"), pin_of("b")];
        let mut items = vec![
            app("a", true, true),
            app("b", true, true),
            DockItem::Separator,
            app("x", false, true),
            app("y", false, true),
        ];
        let k = kinds(&items);
        assert_eq!(
            k[..5],
            [
                Kind::Pinned,
                Kind::Pinned,
                Kind::Fixed,
                Kind::Running { can_pin: true },
                Kind::Running { can_pin: true }
            ]
        );
        assert_eq!(range(&k, 0), Some((0, 1)));
        assert_eq!(range(&k, 2), None, "divider is not picked up");
        assert_eq!(range(&k, 3), Some((0, 4)));
        let cannot: Vec<Kind> = k
            .iter()
            .map(|x| {
                if let Kind::Running { .. } = x {
                    Kind::Running { can_pin: false }
                } else {
                    *x
                }
            })
            .collect();
        assert_eq!(range(&cannot, 4), Some((3, 4)));
        let (mut p2, mut seen2) = (pins.clone(), vec!["a".to_string(), "x".into(), "y".into()]);
        assert_eq!(
            drop_result(&k, 4, 3, false),
            Landing::MoveRunning { from: 4, to: 3 }
        );
        assert!(apply_landing(
            drop_result(&k, 4, 3, false),
            &items,
            &mut p2,
            &mut seen2
        ));
        assert_eq!(p2, pins);
        assert_eq!(seen2, ["a", "y", "x"]);
        assert_eq!(
            drop_result(&k, 4, 2, false),
            Landing::MoveRunning { from: 4, to: 3 },
            "dropped on the divider's slot: still the first running app"
        );
        assert_eq!(
            drop_result(&k, 4, 1, false),
            Landing::Pin { from: 4, at: 1 }
        );
        items.truncate(2);
    }

    #[test]
    fn carrying_an_icon_across_makes_the_others_slide_into_the_room() {
        let s = slots();
        let mut d = Drag::begin(row(true), 0, 22.0, &s, SLIDE_MS, 0.0).unwrap();
        assert_eq!(d.target(), 0);
        assert!(d.moved(70.0, 50.0, glass(), &s, NOW));
        assert_eq!(d.target(), 1);
        assert_eq!(d.slot_of(1), 0);
        assert!((d.item_x(1, &s, NOW) - 66.0).abs() < 1e-3);
        assert!((d.item_x(1, &s, NOW + u64::from(SLIDE_MS)) - 12.0).abs() < 1e-3);
        assert!(d.sliding(NOW) && !d.sliding(NOW + u64::from(SLIDE_MS)));
        assert!((d.held_x(&s, NOW) - 60.0).abs() < 1e-3);
        d.moved(900.0, 50.0, glass(), &s, NOW + 10);
        assert_eq!(d.target(), 1);
        assert!((d.held_x(&s, NOW + 10) - 66.0).abs() < 1e-3);
    }

    #[test]
    fn a_small_move_inside_the_slot_changes_the_look_but_not_the_order() {
        let s = slots();
        let mut d = Drag::begin(row(true), 0, 22.0, &s, SLIDE_MS, 0.0).unwrap();
        assert!(d.moved(30.0, 50.0, glass(), &s, NOW));
        assert_eq!(d.target(), 0);
        assert!(!d.moved(30.0, 50.0, glass(), &s, NOW));
    }

    #[test]
    fn dropping_commits_the_order_and_the_slides_start_where_the_icons_were_drawn() {
        let s = slots();
        let mut d = Drag::begin(row(true), 0, 22.0, &s, SLIDE_MS, 0.0).unwrap();
        d.moved(70.0, 50.0, glass(), &s, NOW);
        let end = d.finish(true, &s, NOW + 10);
        assert_eq!(end.drop, Landing::MovePinned { from: 0, to: 1 });
        assert_eq!(end.order, vec![1, 0, 2, 3, 4, 5, 6]);
        assert!(
            end.slides[0].from > 46.0 && end.slides[0].from < 51.0,
            "{:?}",
            end.slides[0]
        );
        assert!(
            (end.slides[1].from + 6.0).abs() < 1e-3,
            "{:?}",
            end.slides[1]
        );
        assert_eq!(end.slides[2].from, 0.0);
    }

    #[test]
    fn dropping_a_running_app_among_the_pinned_pins_it_and_on_places_does_not() {
        let s = slots();
        let mut d = Drag::begin(row(true), 2, 130.0, &s, SLIDE_MS, 0.0).unwrap();
        d.moved(20.0, 50.0, glass(), &s, NOW);
        assert_eq!(d.target(), 0);
        assert_eq!(
            d.clone().finish(true, &s, NOW).drop,
            Landing::Pin { from: 2, at: 0 }
        );
        let mut d = Drag::begin(row(true), 2, 130.0, &s, SLIDE_MS, 0.0).unwrap();
        d.moved(900.0, 50.0, glass(), &s, NOW);
        assert_eq!(d.target(), 3);
        assert_eq!(
            d.finish(true, &s, NOW).drop,
            Landing::MoveRunning { from: 2, to: 3 }
        );
        let mut d = Drag::begin(row(false), 3, 180.0, &s, SLIDE_MS, 0.0).unwrap();
        d.moved(-500.0, 50.0, glass(), &s, NOW);
        assert_eq!(d.target(), 2);
    }

    #[test]
    fn the_places_and_the_separator_cannot_be_picked_up() {
        let s = slots();
        for fixed in 4..7 {
            assert!(Drag::begin(row(true), fixed, 100.0, &s, SLIDE_MS, 0.0).is_none());
        }
    }

    #[test]
    fn leaving_the_dock_far_above_puts_everything_back_and_a_drop_there_does_nothing() {
        let s = slots();
        let mut d = Drag::begin(row(true), 0, 22.0, &s, SLIDE_MS, 0.0).unwrap();
        d.moved(100.0, 50.0, glass(), &s, NOW);
        assert_eq!(d.target(), 1);
        assert!(d.moved(100.0, -60.0, glass(), &s, NOW + 20));
        assert!(d.is_outside());
        assert_eq!(d.target(), 0);
        assert!((d.held_x(&s, NOW + 20 + u64::from(SLIDE_MS)) - 12.0).abs() < 1e-3);
        let end = d.clone().finish(true, &s, NOW + 30);
        assert_eq!(end.drop, Landing::Nothing);
        assert_eq!(end.order, vec![0, 1, 2, 3, 4, 5, 6]);
        d.moved(100.0, 50.0, glass(), &s, NOW + 40);
        assert!(!d.is_outside());
        assert_eq!(d.target(), 1);
    }

    #[test]
    fn cancelling_with_escape_or_the_right_button_puts_everything_back() {
        let s = slots();
        let mut d = Drag::begin(row(true), 1, 80.0, &s, SLIDE_MS, 0.0).unwrap();
        d.moved(20.0, 50.0, glass(), &s, NOW);
        assert_eq!(d.target(), 0);
        let end = d.finish(false, &s, NOW + 5);
        assert_eq!(end.drop, Landing::Nothing);
        assert_eq!(end.order, vec![0, 1, 2, 3, 4, 5, 6]);
        assert!(
            end.slides[1].from < -50.0 && end.slides[1].from > -61.0,
            "{:?}",
            end.slides[1]
        );
    }

    #[test]
    fn a_pointer_beside_under_or_far_above_the_glass_is_off_the_dock() {
        let g = [100.0, 12.0, 300.0, 72.0];
        assert!(!off_island(200.0, 50.0, g));
        assert!(!off_island(100.0, 12.0, g), "glass corners are on it");
        assert!(!off_island(400.0, 84.0, g));
        assert!(!off_island(200.0, 12.0 - HEADROOM, g));
        assert!(off_island(200.0, 12.0 - HEADROOM - 1.0, g));
        assert!(off_island(99.0, 50.0, g) && off_island(401.0, 50.0, g));
        assert!(off_island(200.0, 85.0, g));
    }

    #[test]
    fn the_drag_remembers_where_the_pointer_was_last() {
        let s = slots();
        let mut d = Drag::begin(row(true), 0, 22.0, &s, SLIDE_MS, 0.0).unwrap();
        assert_eq!(d.pointer(), None);
        d.moved(70.0, 130.0, glass(), &s, NOW);
        assert_eq!(d.pointer(), Some((70.0, 130.0)));
        assert_eq!(d.len(), 7);
        assert!(!d.is_empty());
    }

    #[test]
    fn the_right_press_that_puts_an_icon_back_is_swallowed_by_both_handlers_once() {
        let mut g = RightGuard::default();
        g.press(false);
        assert!(!g.icon_up() && !g.row_up());
        g.press(true);
        assert!(g.icon_up(), "icon's handler is stopped");
        assert!(g.row_up(), "row's handler also sees the guard");
        assert!(!g.icon_up() && !g.row_up(), "next release is real");
    }

    #[test]
    fn a_swallowed_release_that_never_came_does_not_swallow_the_next_click() {
        let mut g = RightGuard::default();
        g.press(true);
        g.press(false);
        assert!(!g.icon_up() && !g.row_up());
    }

    #[test]
    fn only_a_drop_that_changes_the_pins_is_told_to_the_file_by_position() {
        let items = model_items();
        let pins = vec![pin_of("a"), pin_of("b")];
        let positions = |p: Option<Vec<Placed>>| -> Vec<String> {
            p.unwrap()
                .iter()
                .map(|x| match x {
                    Placed::Existing(i) => i.to_string(),
                    Placed::New(a) => a.name.clone(),
                })
                .collect()
        };
        assert_eq!(
            positions(placed(
                Landing::MovePinned { from: 0, to: 1 },
                &items,
                &pins
            )),
            ["1", "0"]
        );
        assert_eq!(
            positions(placed(
                Landing::MovePinned { from: 1, to: 0 },
                &items,
                &pins
            )),
            ["1", "0"]
        );
        assert_eq!(
            positions(placed(Landing::Pin { from: 2, at: 1 }, &items, &pins)),
            ["0", "x", "1"]
        );
        assert_eq!(
            positions(placed(Landing::Pin { from: 3, at: 0 }, &items, &pins)),
            ["y", "0", "1"]
        );
        assert!(placed(Landing::MoveRunning { from: 2, to: 3 }, &items, &pins).is_none());
        assert!(placed(Landing::Nothing, &items, &pins).is_none());
        assert!(placed(Landing::MovePinned { from: 0, to: 5 }, &items, &pins).is_none());
        assert!(
            placed(Landing::Pin { from: 4, at: 0 }, &items, &pins).is_none(),
            "separator is not an app"
        );
    }

    #[test]
    fn a_pinned_app_moves_past_an_idle_pin_not_shown_on_the_island() {
        // pins a, b, c; b idle and not shown; the island shows a* and c*.
        let pins = vec![pin_of("a"), pin_of("b"), pin_of("c")];
        let items = vec![app("a", true, true), app("c", true, true)];
        let (mut moved, mut seen) = (pins.clone(), Vec::new());
        assert!(apply_landing(
            Landing::MovePinned { from: 1, to: 0 },
            &items,
            &mut moved,
            &mut seen
        ));
        assert_eq!(
            moved.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            ["c", "a", "b"]
        );
        let mut moved = pins.clone();
        assert!(apply_landing(
            Landing::MovePinned { from: 0, to: 1 },
            &items,
            &mut moved,
            &mut seen
        ));
        assert_eq!(
            moved.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            ["b", "c", "a"]
        );
        let placed_order = placed(Landing::MovePinned { from: 0, to: 1 }, &items, &pins).unwrap();
        assert_eq!(
            placed_order,
            vec![
                Placed::Existing(1),
                Placed::Existing(2),
                Placed::Existing(0)
            ]
        );
        // a running app dropped between the shown pins is pinned there, not beside the idle one
        let items = vec![
            app("a", true, true),
            app("c", true, true),
            app("x", false, true),
        ];
        let mut pinned = pins;
        assert!(apply_landing(
            Landing::Pin { from: 2, at: 1 },
            &items,
            &mut pinned,
            &mut seen
        ));
        assert_eq!(
            pinned.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            ["a", "b", "x", "c"],
            "idle b keeps its place; filtering it leaves a*, x*, c*"
        );
    }

    /// The bell is held while an icon is carried, so slots differ in width.
    fn bell_slots() -> Vec<(f32, f32)> {
        vec![
            (12.0, 68.0),
            (90.0, 60.0),
            (160.0, 52.0),
            (222.0, 48.0),
            (280.0, 1.0),
            (291.0, 44.0),
            (345.0, 44.0),
        ]
    }

    fn four_pinned() -> Vec<Kind> {
        vec![
            Kind::Pinned,
            Kind::Pinned,
            Kind::Pinned,
            Kind::Pinned,
            Kind::Fixed,
            Kind::Fixed,
            Kind::Fixed,
        ]
    }

    #[test]
    fn slots_of_different_widths_do_not_make_the_target_flip_near_a_boundary() {
        let s = bell_slots();
        let mut d = Drag::begin(four_pinned(), 0, 30.0, &s, SLIDE_MS, 0.0).unwrap();
        let (mut last, mut changes) = (d.target(), 0);
        let mut x = 30.0;
        while x < 330.0 {
            d.moved(x, 50.0, glass(), &s, NOW);
            assert!(
                d.target() >= last,
                "target went back from {last} to {} at x = {x}",
                d.target()
            );
            if d.target() != last {
                changes += 1;
                last = d.target();
            }
            x += 0.25;
        }
        assert_eq!((last, changes), (3, 3));
        while x > 30.0 {
            d.moved(x, 50.0, glass(), &s, NOW);
            assert!(d.target() <= last);
            last = d.target();
            x -= 0.25;
        }
        assert_eq!(last, 0);
    }

    #[test]
    fn a_drag_that_ends_where_it_began_changes_nothing() {
        let s = slots();
        let mut d = Drag::begin(row(true), 1, 80.0, &s, SLIDE_MS, 0.0).unwrap();
        d.moved(84.0, 50.0, glass(), &s, NOW);
        assert_eq!(d.finish(true, &s, NOW).drop, Landing::Nothing);
    }
}
