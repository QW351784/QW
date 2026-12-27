//! Minimal app identity model shared by the dock Start panel logic.
#![forbid(unsafe_code)]

/// An app entry as the Start panel lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    /// Display name.
    pub name: String,
    /// AppsFolder id (or shortcut path/id).
    pub id: String,
}
