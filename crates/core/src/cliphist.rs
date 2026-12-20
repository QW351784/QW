//! Our own clipboard history (Win+V), the pure part: what is kept and what is dropped.
//! The Windows side (listening, reading, pasting) lives in the app layer. The history is
//! memory only, and no function here logs an entry's content.
//! Ported from RustyFiles `rf-core/cliphist/` (MIT).

pub mod privacy;
pub mod store;

pub use privacy::{Present, SkipReason, Verdict, decide};
pub use store::{Entry, Kept, Limits, Store};
