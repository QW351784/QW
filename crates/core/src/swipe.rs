//! One history step per pointer swipe gesture, including its inertia.
//!
//! Ported from RustyFiles `rf-app/src/folder_view/swipe.rs` (MIT).

#![forbid(unsafe_code)]

/// What the folder view should do with one pointer update.
#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    /// Leave the gesture to the list's normal scrolling.
    Scroll,
    /// The gesture is horizontal navigation; consume this update instead of scrolling.
    Consume,
    /// Navigate back one history step.
    Back,
    /// Navigate forward one history step.
    Forward,
}

/// Gesture state across the pointer updates of one swipe.
#[derive(Default)]
pub enum Swipe {
    /// No gesture is being tracked.
    #[default]
    Idle,
    /// A gesture is in progress; `x` is horizontal travel and `vertical` accumulated vertical travel.
    Tracking {
        /// Accumulated horizontal travel.
        x: f32,
        /// Accumulated absolute vertical travel.
        vertical: f32,
    },
    /// The gesture already triggered navigation; the rest is consumed until it ends.
    Handled,
}

impl Swipe {
    /// Feeds one pointer update; `started` begins a fresh gesture and clears prior travel.
    pub fn update(&mut self, started: bool, dx: f32, dy: f32) -> Action {
        if started {
            *self = Self::Tracking {
                x: 0.,
                vertical: 0.,
            };
        }
        let (x, vertical) = match self {
            Self::Idle => return Action::Scroll,
            Self::Handled => return Action::Consume,
            Self::Tracking { x, vertical } => (x, vertical),
        };
        *x += dx;
        *vertical += dy.abs();
        // Once a scroll has a clear vertical component, even a sideways tail must not navigate.
        if *vertical >= 12. && x.abs() < 2. * *vertical {
            *self = Self::Idle;
            return Action::Scroll;
        }
        if x.abs() >= 96. {
            let back = *x > 0.;
            *self = Self::Handled;
            return if back { Action::Back } else { Action::Forward };
        }
        if x.abs() >= 12. && x.abs() >= 2. * *vertical {
            Action::Consume
        } else {
            Action::Scroll
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Action::*, Swipe};

    #[test]
    fn one_step_including_inertia_then_a_new_swipe() {
        let mut swipe = Swipe::Idle;
        assert_eq!(swipe.update(true, 45., 1.), Consume);
        assert_eq!(swipe.update(false, 60., -2.), Back);
        assert_eq!(swipe.update(false, 200., 0.), Consume);
        assert_eq!(swipe.update(false, -140., 0.), Consume);
        assert_eq!(swipe.update(true, -100., 0.), Forward);
    }

    #[test]
    fn vertical_and_diagonal_scrolls_stay_scrolls() {
        let mut swipe = Swipe::Idle;
        assert_eq!(swipe.update(true, 3., 15.), Scroll);
        assert_eq!(swipe.update(false, 120., 0.), Scroll);
        assert_eq!(swipe.update(true, -110., -90.), Scroll);
    }

    #[test]
    fn no_start_no_navigation_and_short_swipes_do_not_add_up() {
        let mut swipe = Swipe::Idle;
        assert_eq!(swipe.update(false, 160., 0.), Scroll);
        assert_eq!(swipe.update(true, 65., 0.), Consume);
        assert_eq!(swipe.update(true, 65., 0.), Consume);
        assert_eq!(swipe.update(false, -65., 0.), Scroll);
    }
}
