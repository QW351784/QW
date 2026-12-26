//! Whether Smart App Control is on. It blocks programs and DLLs that are not signed or not
//! reputable, including shell extension DLLs loaded into other programs.
//!
//! The state is Microsoft's documented policy value `VerifiedAndReputablePolicyState` under
//! `HKLM\SYSTEM\CurrentControlSet\Control\CI\Policy` (readable without administrator rights):
//! 0 off, 1 on (enforcing), 2 evaluation (it is learning and blocks nothing yet). Only the pure
//! mapping from the registry value is here; the app reads the registry, read only. Ported from
//! RustyFiles `rf-win/src/smart_app_control.rs` (MIT).

#![forbid(unsafe_code)]

/// What the policy value says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Smart App Control is off.
    Off,
    /// Enforcing: unsigned programs and DLLs are blocked.
    On,
    /// Still learning whether to turn itself on: blocks nothing yet.
    Evaluation,
    /// The value is missing (a Windows without Smart App Control) or unreadable.
    Unknown,
}

/// The value's meaning. `None` means the registry value was missing or unreadable.
#[must_use]
pub fn state_from(value: Option<u32>) -> State {
    match value {
        Some(0) => State::Off,
        Some(1) => State::On,
        Some(2) => State::Evaluation,
        _ => State::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::{State, state_from};

    #[test]
    fn the_policy_value_means_off_on_or_evaluation() {
        assert_eq!(state_from(Some(0)), State::Off);
        assert_eq!(state_from(Some(1)), State::On);
        assert_eq!(
            state_from(Some(2)),
            State::Evaluation,
            "evaluation mode blocks nothing: no warning"
        );
        assert_eq!(state_from(None), State::Unknown);
        assert_eq!(state_from(Some(7)), State::Unknown);
    }

    #[test]
    fn only_the_enforcing_state_is_a_block() {
        assert!(
            state_from(Some(1)) == State::On
                && state_from(Some(2)) != State::On
                && state_from(Some(0)) != State::On
        );
    }
}
