//! Every way the shell host's process ends says why, in one line of the log, before it ends:
//! a single exit-reason vocabulary and line formatter, plus the catch-all decision.
//!
//! Ported from RustyFiles `rf-app/src/shell/exits.rs` (MIT). Writing to the log, the panic hook
//! and process startup paths stay in the app.

#![forbid(unsafe_code)]

/// How the shell host ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exit {
    /// A host of the same single-instance group answered the greeting; this process leaves to it.
    AnotherHost,
    /// `stop` arrived on the pipe.
    StopMessage,
    /// `restart` arrived on the pipe: the host ends to be started again at once.
    RestartMessage,
    /// The settings say the Dock's switch is off, and it was on while this host ran.
    SwitchOff,
    /// The session is ending.
    SessionEnding,
    /// The system has no monitor to put the dock on.
    NoMonitor,
    /// No island window could be opened.
    NoIsland,
    /// All the islands closed, leaving only panels.
    IslandsClosed,
    /// A panic.
    Panic,
    /// The application loop ended and no other reason was written: the catch-all.
    RunReturned,
}

impl Exit {
    /// Every exit reason, in logging vocabulary order.
    pub const ALL: [Self; 10] = [
        Self::AnotherHost,
        Self::StopMessage,
        Self::RestartMessage,
        Self::SwitchOff,
        Self::SessionEnding,
        Self::NoMonitor,
        Self::NoIsland,
        Self::IslandsClosed,
        Self::Panic,
        Self::RunReturned,
    ];

    /// The one-line reason for logs.
    #[must_use]
    pub fn describe(self) -> &'static str {
        match self {
            Self::AnotherHost => {
                "another host of this group answered its greeting, so this one leaves to it"
            }
            Self::StopMessage => "a stop message arrived on the host's pipe",
            Self::RestartMessage => {
                "a restart message arrived on the host's pipe, so it ends to start again"
            }
            Self::SwitchOff => "the Dock's switch is off in the settings file",
            Self::SessionEnding => "the session is ending",
            Self::NoMonitor => "this session has no monitor to put the dock on",
            Self::NoIsland => "no island window could be opened",
            Self::IslandsClosed => "all the island windows were closed",
            Self::Panic => "a panic",
            Self::RunReturned => "the application loop ended and nothing said why",
        }
    }
}

/// The log line: `shell host exits: <reason>[ (<detail>)]`.
#[must_use]
pub fn line(exit: Exit, detail: &str) -> String {
    let detail = detail.trim();
    if detail.is_empty() {
        format!("shell host exits: {}", exit.describe())
    } else {
        format!("shell host exits: {} ({detail})", exit.describe())
    }
}

/// The catch-all line for the host process: `Some` when no reason was written. A normal stop
/// writes its own line first, so the common ends are not said twice.
#[must_use]
pub fn catch_all_line(written: bool) -> Option<String> {
    (!written).then(|| line(Exit::RunReturned, ""))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fast::Set as HashSet;

    #[test]
    fn every_way_out_has_its_own_reason() {
        let mut seen = HashSet::default();
        for e in Exit::ALL {
            assert!(!e.describe().is_empty());
            assert!(seen.insert(e.describe()), "{e:?} repeats a reason");
        }
        assert_eq!(seen.len(), Exit::ALL.len());
    }

    #[test]
    fn the_catch_all_speaks_only_when_nothing_else_did() {
        assert_eq!(
            catch_all_line(false).as_deref(),
            Some("shell host exits: the application loop ended and nothing said why")
        );
        assert_eq!(
            catch_all_line(true),
            None,
            "a normal stop already wrote its own reason"
        );
    }

    #[test]
    fn the_line_names_the_reason_and_the_detail() {
        assert_eq!(
            line(Exit::StopMessage, ""),
            "shell host exits: a stop message arrived on the host's pipe"
        );
        assert_eq!(
            line(Exit::Panic, " src\\x.rs:1 boom "),
            "shell host exits: a panic (src\\x.rs:1 boom)"
        );
        assert_eq!(
            line(Exit::AnotherHost, "   "),
            "shell host exits: another host of this group answered its greeting, so this one leaves to it"
        );
    }
}
