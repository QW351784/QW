//! Folder aliases (Files' "@name"): a user-defined short name for a folder, typed in the
//! address box as `@name` or `@name\sub\path`.
//!
//! Ported from RustyFiles `rf-app/src/aliases.rs` (MIT). Upstream keeps one process-wide list
//! behind a lock because path parsing anywhere reads it; QW keeps the same rules in an explicit
//! [`AliasBook`] value so the app can own it in its settings state and pass it where paths are
//! parsed. The GPUI edit dialog and settings persistence stay in the app.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

/// The character that starts an alias.
pub const PREFIX: char = '@';

/// Why a name typed for an alias cannot be saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AliasError {
    /// Empty after trimming, or contains a path separator.
    InvalidName,
    /// Another folder already uses this name (case ignored).
    Taken,
}

/// A set of folder aliases, sorted case-insensitively by name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AliasBook {
    list: Vec<(String, PathBuf)>,
}

impl AliasBook {
    /// An empty book.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces every alias and sorts them by lower-cased name, as the settings copy does.
    pub fn set(&mut self, list: impl IntoIterator<Item = (String, PathBuf)>) {
        let mut v: Vec<(String, PathBuf)> = list.into_iter().collect();
        v.sort_by_cached_key(|(n, _)| n.to_lowercase());
        self.list = v;
    }

    /// Every alias in sorted order.
    #[must_use]
    pub fn all(&self) -> Vec<(String, PathBuf)> {
        self.list.clone()
    }

    /// Whether `name` can be an alias: trimmed, not empty, and no `\` or `/`.
    #[must_use]
    pub fn is_valid_name(name: &str) -> bool {
        let n = name.trim();
        !n.is_empty() && !n.contains(['\\', '/']) && !n.starts_with(PREFIX)
    }

    /// Splits typed text into the alias name and the sub-path after it. `@name` has an empty
    /// sub-path; anything that does not start with `@` is not an alias.
    #[must_use]
    pub fn split(text: &str) -> Option<(&str, &str)> {
        let rest = text.trim().strip_prefix(PREFIX)?;
        Some(match rest.find(['\\', '/']) {
            Some(i) => (rest[..i].trim(), &rest[i..]),
            None => (rest.trim(), ""),
        })
    }

    /// `@name` / `@name\sub` → the folder path (sub-path and trailing separator kept).
    #[must_use]
    pub fn resolve(&self, text: &str) -> Option<String> {
        let (name, sub) = Self::split(text)?;
        let (_, path) = self.find(name)?;
        let base = path.to_string_lossy();
        let base = base.trim_end_matches(['\\', '/']);
        Some(if sub.is_empty() {
            format!("{base}\\")
        } else {
            format!("{base}{}", sub.replace('/', "\\"))
        })
    }

    /// Aliases starting with the typed name, while only the name is typed (`@pro`).
    #[must_use]
    pub fn matches(&self, text: &str) -> Vec<(String, PathBuf)> {
        match Self::split(text) {
            Some((q, "")) => {
                let q = q.to_lowercase();
                self.list
                    .iter()
                    .filter(|(n, _)| n.to_lowercase().starts_with(&q))
                    .cloned()
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    /// The alias name pointing at `dir`, if any.
    #[must_use]
    pub fn name_of(&self, dir: &Path) -> Option<String> {
        self.list
            .iter()
            .find(|(_, p)| p == dir)
            .map(|(n, _)| n.clone())
    }

    /// The name the edit dialog opens with: the current alias, or the folder's own name in
    /// lower case with spaces changed to hyphens.
    #[must_use]
    pub fn initial_name(&self, dir: &Path) -> String {
        if let Some(current) = self.name_of(dir) {
            return current;
        }
        let full = dir.to_string_lossy();
        let trimmed = full.trim_end_matches(['\\', '/']);
        let segment = trimmed
            .rsplit(['\\', '/'])
            .next()
            .filter(|n| !n.is_empty() && !n.ends_with(':'))
            .map(str::to_string);
        let folder = segment.unwrap_or_else(|| full.into_owned());
        folder.to_lowercase().replace(' ', "-")
    }

    /// Checks a name typed in the edit dialog for `dir`, trimming spaces and a leading `@`.
    /// Returns the cleaned name or why it cannot be saved.
    pub fn check_new_name(&self, typed: &str, dir: &Path) -> Result<String, AliasError> {
        let name = typed.trim().trim_start_matches(PREFIX).trim().to_string();
        if !Self::is_valid_name(&name) {
            return Err(AliasError::InvalidName);
        }
        let name_lower = name.to_lowercase();
        let taken = self
            .list
            .iter()
            .any(|(n, p)| n.to_lowercase() == name_lower && p != dir);
        if taken {
            return Err(AliasError::Taken);
        }
        Ok(name)
    }

    /// Applies an edit for `dir`: removes its old alias (if any) and inserts the new name.
    pub fn apply_edit(&mut self, dir: &Path, typed: &str) -> Result<(), AliasError> {
        let name = self.check_new_name(typed, dir)?;
        if let Some(old) = self.name_of(dir) {
            self.list.retain(|(n, _)| n != &old);
        }
        self.list.push((name, dir.to_path_buf()));
        self.list.sort_by_cached_key(|(n, _)| n.to_lowercase());
        Ok(())
    }

    /// Removes the alias named `name` (exact spelling), reporting whether one was there.
    pub fn remove(&mut self, name: &str) -> bool {
        let before = self.list.len();
        self.list.retain(|(n, _)| n != name);
        self.list.len() != before
    }

    fn find(&self, name: &str) -> Option<&(String, PathBuf)> {
        let lower = name.to_lowercase();
        self.list
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name) || n.to_lowercase() == lower)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book() -> AliasBook {
        let mut b = AliasBook::new();
        b.set([
            ("proje".to_string(), PathBuf::from(r"D:\İşler\Proje")),
            ("Ölçüm".to_string(), PathBuf::from(r"E:\data\")),
        ]);
        b
    }

    #[test]
    fn resolves_names_and_sub_paths() {
        let b = book();
        assert_eq!(b.resolve("@proje").as_deref(), Some(r"D:\İşler\Proje\"));
        assert_eq!(
            b.resolve("@PROJE\\src/lib").as_deref(),
            Some(r"D:\İşler\Proje\src\lib")
        );
        assert_eq!(b.resolve(" @ölçüm\\").as_deref(), Some(r"E:\data\"));
        assert_eq!(b.resolve("@yok"), None);
        assert_eq!(b.resolve(r"C:\proje"), None);
        assert!(AliasBook::is_valid_name("iş"));
        assert!(!AliasBook::is_valid_name("a\\b"));
        assert!(!AliasBook::is_valid_name("  "));
    }

    #[test]
    fn the_book_sorts_by_name_and_matches_a_typed_prefix() {
        let b = book();
        let names: Vec<String> = b.all().into_iter().map(|(n, _)| n).collect();
        assert_eq!(names, ["proje", "Ölçüm"]);
        assert_eq!(
            b.matches("@PR")
                .into_iter()
                .map(|(n, _)| n)
                .collect::<Vec<_>>(),
            ["proje"]
        );
        assert!(
            b.matches("@proje\\sub").is_empty(),
            "sub-path is not a prefix query"
        );
        assert!(b.matches("proje").is_empty());
    }

    #[test]
    fn a_folder_is_found_by_its_path_and_prefills_its_own_name() {
        let b = book();
        assert_eq!(b.name_of(Path::new(r"E:\data\")).as_deref(), Some("Ölçüm"));
        assert_eq!(b.name_of(Path::new(r"E:\other")), None);
        assert_eq!(b.initial_name(Path::new(r"E:\data\")), "Ölçüm");
        assert_eq!(b.initial_name(Path::new(r"F:\My Photos")), "my-photos");
    }

    #[test]
    fn a_new_name_cannot_collide_with_another_folder() {
        let b = book();
        let dir = Path::new(r"F:\Work\New");
        assert_eq!(b.check_new_name(" @new ", dir), Ok("new".into()));
        assert_eq!(b.check_new_name("proje", dir), Err(AliasError::Taken));
        assert_eq!(b.check_new_name("PROJE", dir), Err(AliasError::Taken));
        assert_eq!(b.check_new_name("a/b", dir), Err(AliasError::InvalidName));
        assert_eq!(b.check_new_name("  ", dir), Err(AliasError::InvalidName));
        assert_eq!(b.check_new_name("@", dir), Err(AliasError::InvalidName));
        assert_eq!(
            b.check_new_name("proje", Path::new(r"D:\İşler\Proje")),
            Ok("proje".into()),
            "the same folder keeps its own name"
        );
    }

    #[test]
    fn editing_moves_the_folder_to_its_new_name_and_removing_forgets_it() {
        let mut b = book();
        let dir = Path::new(r"D:\İşler\Proje");
        b.apply_edit(dir, "işler").unwrap();
        assert_eq!(b.name_of(dir).as_deref(), Some("işler"));
        assert!(b.resolve("@proje").is_none());
        assert_eq!(b.resolve("@işler").as_deref(), Some(r"D:\İşler\Proje\"));
        assert!(b.remove("işler"));
        assert!(!b.remove("işler"));
        assert!(b.name_of(dir).is_none());
    }
}
