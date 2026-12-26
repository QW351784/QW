//! Folder organizer: rules that sort files in watched folders by conditions and actions.
//! Ported from RustyFiles `rf-core/organize/` (MIT). Pure logic: planning never reads or writes
//! a file; the caller collects [`rule::FileFact`]s, supplies `exists` and runs the steps.

pub mod auto;
pub mod plan;
pub mod preview;
pub mod rule;
pub mod safety;
pub mod store;
pub mod summary;

pub use plan::{Dest, Plan, PlanContext, Step, plan, preview_dest};
pub use rule::{Action, Condition, FileFact, FileKind, Rule};
pub use safety::ProtectedPaths;
pub use store::{LoadOutcome, RulesFile};
pub use summary::{action_words, show_path, size_text};
