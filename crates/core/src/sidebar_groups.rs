//! User-named groups of folders in the sidebar, as OneCommander has them.
//!
//! Ported from RustyFiles `rf-app/src/sidebar_groups.rs` (MIT). Dialogs, prompt UI and settings
//! persistence stay in the app; this module owns the group model and the pure add/remove/move/
//! rename/follow rules. Groups are addressed by name, kept unique case-insensitively.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

/// A named group of sidebar folders.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SidebarGroup {
    /// Unique group name.
    pub name: String,
    /// Folder paths in display order.
    pub folders: Vec<PathBuf>,
    /// Whether the group is folded in the sidebar.
    pub folded: bool,
}

/// Why a proposed group name cannot be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameProblem {
    /// The name is empty after trimming.
    Empty,
    /// Another group already has that name (ignoring letter case).
    Taken,
}

/// Trims a group name and keeps it unique, ignoring letter case. `except` is the group being
/// renamed, which may keep its own name (even with different letter case).
pub fn checked_name(
    groups: &[SidebarGroup],
    name: &str,
    except: Option<&str>,
) -> Result<String, NameProblem> {
    let name = name.trim();
    if name.is_empty() {
        return Err(NameProblem::Empty);
    }
    let lowered = name.to_lowercase();
    let taken = groups
        .iter()
        .any(|g| except != Some(g.name.as_str()) && g.name.to_lowercase() == lowered);
    if taken {
        return Err(NameProblem::Taken);
    }
    Ok(name.to_string())
}

/// Index of the group called `name`.
pub fn find(groups: &[SidebarGroup], name: &str) -> Option<usize> {
    groups.iter().position(|g| g.name == name)
}

/// Adds `folders` at the end of group `name`, skipping those it already holds. Returns whether
/// anything was added.
pub fn add_folders(groups: &mut [SidebarGroup], name: &str, folders: &[PathBuf]) -> bool {
    let Some(g) = find(groups, name).map(|i| &mut groups[i]) else {
        return false;
    };
    let before = g.folders.len();
    for f in folders {
        if !g.folders.contains(f) {
            g.folders.push(f.clone());
        }
    }
    g.folders.len() != before
}

/// Removes `folder` from group `name` (the folder itself is untouched). Returns whether it was removed.
pub fn remove_folder(groups: &mut [SidebarGroup], name: &str, folder: &Path) -> bool {
    let Some(g) = find(groups, name).map(|i| &mut groups[i]) else {
        return false;
    };
    let before = g.folders.len();
    g.folders.retain(|f| f != folder);
    g.folders.len() != before
}

/// Moves `folder` from group `from` into group `to`: before `target` when `target` is one of
/// `to`'s folders (after it when dragging down within the same group), otherwise at the end.
/// When `to` already holds the folder (a copy dragged from another group), that copy stays and
/// the dragged one is removed. Returns whether anything changed.
pub fn move_folder(
    groups: &mut [SidebarGroup],
    from: &str,
    folder: &Path,
    to: &str,
    target: Option<&Path>,
) -> bool {
    let (Some(fi), Some(ti)) = (find(groups, from), find(groups, to)) else {
        return false;
    };
    let Some(at) = groups[fi].folders.iter().position(|f| f == folder) else {
        return false;
    };
    if target == Some(folder) {
        return false;
    }
    let moving = groups[fi].folders.remove(at);
    if fi != ti && groups[ti].folders.contains(&moving) {
        return true;
    }
    let dest = &mut groups[ti].folders;
    let ix = match target.and_then(|t| dest.iter().position(|f| f == t)) {
        // Within its own group, dragged down: lands after the folder it was let go on.
        Some(t) if fi == ti && t >= at => t + 1,
        Some(t) => t,
        None => dest.len(),
    };
    dest.insert(ix.min(dest.len()), moving);
    true
}

/// Moves group `name` one place up or down. Returns whether it moved.
pub fn move_group(groups: &mut [SidebarGroup], name: &str, up: bool) -> bool {
    let Some(i) = find(groups, name) else {
        return false;
    };
    let j = if up {
        i.checked_sub(1)
    } else {
        Some(i + 1).filter(|j| *j < groups.len())
    };
    let Some(j) = j else {
        return false;
    };
    groups.swap(i, j);
    true
}

/// Rows after the folder `from` was renamed or moved to `to`, or deleted (`None`). The folder's
/// rows and those of folders inside it follow the move. `None` when no group holds it.
pub fn after_move(
    groups: &[SidebarGroup],
    from: &Path,
    to: Option<&Path>,
) -> Option<Vec<SidebarGroup>> {
    let mut changed = false;
    let next = groups
        .iter()
        .map(|g| match folders_after(&g.folders, from, to) {
            Some(folders) => {
                changed = true;
                SidebarGroup {
                    folders,
                    ..g.clone()
                }
            }
            None => g.clone(),
        })
        .collect();
    changed.then_some(next)
}

fn folders_after(folders: &[PathBuf], from: &Path, to: Option<&Path>) -> Option<Vec<PathBuf>> {
    let mut changed = false;
    let mut out = Vec::with_capacity(folders.len());
    for f in folders {
        if f == from {
            changed = true;
            if let Some(to) = to {
                out.push(to.to_path_buf());
            }
        } else if let Ok(rest) = f.strip_prefix(from) {
            changed = true;
            if let Some(to) = to {
                out.push(to.join(rest));
            }
        } else {
            out.push(f.clone());
        }
    }
    changed.then_some(out)
}

#[cfg(test)]
mod tests {
    use super::{
        NameProblem, SidebarGroup, add_folders, after_move, checked_name, move_folder, move_group,
        remove_folder,
    };
    use std::path::{Path, PathBuf};

    fn group(name: &str, folders: &[&str]) -> SidebarGroup {
        SidebarGroup {
            name: name.into(),
            folders: folders.iter().map(PathBuf::from).collect(),
            folded: false,
        }
    }

    fn names(g: &SidebarGroup) -> Vec<String> {
        g.folders
            .iter()
            .map(|f| f.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn a_name_is_trimmed_and_kept_unique_whatever_its_letter_case() {
        let groups = [group("Projects", &[]), group("Work", &[])];
        assert_eq!(
            checked_name(&groups, "  Photos ", None),
            Ok("Photos".to_string())
        );
        assert_eq!(checked_name(&groups, "   ", None), Err(NameProblem::Empty));
        assert_eq!(checked_name(&groups, "work", None), Err(NameProblem::Taken));
        assert_eq!(
            checked_name(&groups, "WORK", Some("Work")),
            Ok("WORK".to_string())
        );
        assert_eq!(
            checked_name(&groups, "Projects", Some("Work")),
            Err(NameProblem::Taken)
        );
    }

    #[test]
    fn folders_are_added_once_and_removed_by_path() {
        let mut groups = vec![group("P", &["/d/a"])];
        assert!(add_folders(
            &mut groups,
            "P",
            &["/d/b".into(), "/d/a".into()]
        ));
        assert_eq!(names(&groups[0]), ["/d/a", "/d/b"]);
        assert!(!add_folders(&mut groups, "P", &["/d/b".into()]));
        assert!(!add_folders(&mut groups, "nope", &["/d/c".into()]));
        assert!(remove_folder(&mut groups, "P", Path::new("/d/a")));
        assert_eq!(names(&groups[0]), ["/d/b"]);
        assert!(!remove_folder(&mut groups, "P", Path::new("/d/a")));
    }

    #[test]
    fn a_folder_moves_within_its_group_as_the_pins_do() {
        let mut groups = vec![group("P", &["a", "b", "c", "d"])];
        assert!(move_folder(
            &mut groups,
            "P",
            Path::new("a"),
            "P",
            Some(Path::new("c"))
        ));
        assert_eq!(names(&groups[0]), ["b", "c", "a", "d"]);
        assert!(move_folder(
            &mut groups,
            "P",
            Path::new("d"),
            "P",
            Some(Path::new("b"))
        ));
        assert_eq!(names(&groups[0]), ["d", "b", "c", "a"]);
        assert!(move_folder(&mut groups, "P", Path::new("d"), "P", None));
        assert_eq!(names(&groups[0]), ["b", "c", "a", "d"]);
        assert!(!move_folder(
            &mut groups,
            "P",
            Path::new("b"),
            "P",
            Some(Path::new("b"))
        ));
    }

    #[test]
    fn a_folder_moves_into_another_group() {
        let mut groups = vec![group("P", &["a", "b"]), group("T", &["x", "y"])];
        assert!(move_folder(
            &mut groups,
            "P",
            Path::new("a"),
            "T",
            Some(Path::new("y"))
        ));
        assert_eq!(names(&groups[0]), ["b"]);
        assert_eq!(names(&groups[1]), ["x", "a", "y"]);
        assert!(move_folder(&mut groups, "P", Path::new("b"), "T", None));
        assert_eq!(names(&groups[1]), ["x", "a", "y", "b"]);
        let mut groups = vec![group("P", &["a"]), group("T", &["a", "x"])];
        assert!(move_folder(
            &mut groups,
            "P",
            Path::new("a"),
            "T",
            Some(Path::new("x"))
        ));
        assert!(groups[0].folders.is_empty());
        assert_eq!(names(&groups[1]), ["a", "x"]);
    }

    #[test]
    fn groups_move_up_and_down_within_bounds() {
        let mut groups = vec![group("A", &[]), group("B", &[]), group("C", &[])];
        assert!(!move_group(&mut groups, "A", true));
        assert!(!move_group(&mut groups, "C", false));
        assert!(move_group(&mut groups, "C", true));
        assert!(move_group(&mut groups, "A", false));
        assert_eq!(
            groups.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(),
            ["C", "A", "B"]
        );
    }

    #[test]
    fn rows_follow_a_folder_renamed_or_deleted() {
        let groups = vec![
            group("P", &["/p/website", "/p/app/web"]),
            group("T", &["/w"]),
        ];
        let moved = after_move(&groups, Path::new("/p/app"), Some(Path::new("/p/app2"))).unwrap();
        assert_eq!(names(&moved[0]), ["/p/website", "/p/app2/web"]);
        assert_eq!(moved[1], groups[1]);
        let gone = after_move(&groups, Path::new("/p/website"), None).unwrap();
        assert_eq!(names(&gone[0]), ["/p/app/web"]);
        assert!(after_move(&groups, Path::new("/other"), None).is_none());
    }
}
