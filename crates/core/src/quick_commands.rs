//! Pinned toolbar commands: the settings row, its plain readings, argument placeholder expansion
//! (`{folder}`, `{selection}`, `%sel%`) and program-path validation.
//!
//! Ported from RustyFiles `rf-settings/src/quick_command.rs` and `rf-app/src/quick_commands.rs`
//! (MIT). GPUI editor/buttons, Win32 lookup of bare program names and the actual process launch
//! stay in the app.

#![forbid(unsafe_code)]

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, ensure};
use serde::{Deserialize, Serialize};

use crate::addrcmd::{expand_vars, has_dir_part, is_absolute};

/// One command of the toolbar's own buttons, stored in settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickCommand {
    /// Button label (optional).
    #[serde(default)]
    pub label: String,
    /// Program path or name on `PATH`.
    pub program: String,
    /// Arguments, may contain `{folder}`, `{selection}` or `%sel%` placeholders.
    #[serde(default)]
    pub arguments: String,
    /// Optional icon file path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Tooltip (optional).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tooltip: String,
    /// Whether it also appears in the drop-down menu.
    #[serde(default)]
    pub in_menu: bool,
}

/// One argument for the launcher: text written by the user, or a path QW inserted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Arg {
    /// Literal argument text.
    Text(OsString),
    /// A folder or selected file path, passed as its own argument.
    Path(OsString),
}

/// Expands `%VAR%` in a trimmed, unquoted path, reading this process's environment.
#[must_use]
pub fn expand_path(text: &str) -> String {
    expand_path_with(text, &|key| std::env::var(key).ok())
}

/// Expands `%VAR%` in a trimmed, unquoted path using the supplied environment lookup.
#[must_use]
pub fn expand_path_with(text: &str, lookup: &dyn Fn(&str) -> Option<String>) -> String {
    expand_vars(text.trim().trim_matches('"'), lookup)
}

/// Program name without directories or extension, used when no label is given.
fn program_stem(program: &str) -> &str {
    let program = program.trim().trim_matches('"');
    let name = program.rsplit(['\\', '/']).next().unwrap_or(program);
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() => stem,
        _ => name,
    }
}

impl QuickCommand {
    /// The trimmed button label, when one was given.
    #[must_use]
    pub fn button_label(&self) -> Option<&str> {
        let label = self.label.trim();
        (!label.is_empty()).then_some(label)
    }

    /// The name shown in menus and messages: button label, else the program's file stem.
    #[must_use]
    pub fn name(&self) -> &str {
        self.button_label()
            .unwrap_or_else(|| program_stem(&self.program))
    }

    /// The tooltip: the given tooltip when non-empty, else [`Self::name`].
    #[must_use]
    pub fn tooltip_text(&self) -> &str {
        let tip = self.tooltip.trim();
        if tip.is_empty() { self.name() } else { tip }
    }

    /// The label in the drop-down menu: button label, else tooltip text.
    #[must_use]
    pub fn menu_label(&self) -> &str {
        self.button_label().unwrap_or_else(|| self.tooltip_text())
    }

    /// The resolved icon path when it is absolute, reading this process's environment.
    #[must_use]
    pub fn icon_path(&self) -> Option<String> {
        self.icon_path_with(&|key| std::env::var(key).ok())
    }

    /// The resolved icon path when it is absolute, using the supplied environment lookup.
    #[must_use]
    pub fn icon_path_with(&self, lookup: &dyn Fn(&str) -> Option<String>) -> Option<String> {
        let path = expand_path_with(self.icon.as_deref().unwrap_or(&self.program), lookup);
        is_absolute(&path).then_some(path)
    }
}

/// Splits a Windows-style argument string: whitespace separates tokens, single or double quotes
/// keep spaces inside one token, and a NUL byte is rejected. Paths WQ inserts stay separate args.
pub fn split_arguments(text: &str) -> Result<Vec<OsString>> {
    ensure!(!text.contains('\0'), "Invalid command arguments");
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut any = false;
    for ch in text.chars() {
        match quote {
            Some(q) => {
                if ch == q {
                    quote = None;
                } else {
                    cur.push(ch);
                }
                any = true;
            }
            None if ch.is_whitespace() => {
                if any {
                    args.push(OsString::from(std::mem::take(&mut cur)));
                    any = false;
                }
            }
            None => {
                if ch == '"' || ch == '\'' {
                    quote = Some(ch);
                } else {
                    cur.push(ch);
                }
                any = true;
            }
        }
    }
    if any {
        args.push(OsString::from(cur));
    }
    Ok(args)
}

/// Expands a command's argument template for this run: `{folder}` becomes the open folder,
/// `{selection}` and `%sel%` expand to each selected path as a separate argument, and everything
/// else stays literal. Fails when a placeholder has no value.
pub fn program_arguments(
    command: &QuickCommand,
    folder: Option<&Path>,
    selected: &[PathBuf],
) -> Result<Vec<Arg>> {
    let mut arguments = Vec::new();
    for token in split_arguments(&command.arguments)? {
        match token.to_str() {
            Some("{folder}") => {
                let folder = folder.ok_or_else(|| anyhow!("Open a folder first."))?;
                arguments.push(Arg::Path(folder.as_os_str().to_owned()));
            }
            Some("{selection}" | "%sel%") => {
                ensure!(!selected.is_empty(), "Select files first.");
                arguments.extend(selected.iter().map(|p| Arg::Path(p.as_os_str().to_owned())));
            }
            _ => arguments.push(Arg::Text(token)),
        }
    }
    Ok(arguments)
}

/// Whether `program` is a valid command program: non-empty after `%VAR%` expansion and either a
/// bare name (searched on `PATH`) or an absolute path.
#[must_use]
pub fn valid_program(program: &str) -> bool {
    valid_program_with(program, &|key| std::env::var(key).ok())
}

/// [`valid_program`] with an explicit environment lookup.
#[must_use]
pub fn valid_program_with(program: &str, lookup: &dyn Fn(&str) -> Option<String>) -> bool {
    let expanded = expand_path_with(program, lookup);
    !expanded.is_empty() && (!has_dir_part(&expanded) || is_absolute(&expanded))
}

/// Adds or edits a row only when the row is still what the form was opened with (another window
/// may have removed or changed it meanwhile). Without `index`, appends.
pub fn save_command(
    commands: &mut Vec<QuickCommand>,
    index: Option<usize>,
    current: Option<&QuickCommand>,
    command: QuickCommand,
) {
    if let Some(i) = index {
        if let Some(row) = commands.get_mut(i)
            && Some(&*row) == current
        {
            *row = command;
        }
    } else {
        commands.push(command);
    }
}

/// Validates the editor fields: returns the trimmed program and an optional trimmed icon path.
/// Relative program paths with a directory part and relative icon paths are refused.
pub fn command_paths(
    program: &str,
    icon: &str,
) -> std::result::Result<(String, Option<String>), &'static str> {
    let program = program.trim().trim_matches('"');
    let icon = icon.trim().trim_matches('"');
    if !valid_program(program) {
        return Err("Enter a program name or absolute path.");
    }
    if !icon.is_empty() && !is_absolute(&expand_path(icon)) {
        return Err("Enter the full path to an icon file.");
    }
    Ok((
        program.to_owned(),
        (!icon.is_empty()).then(|| icon.to_owned()),
    ))
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::Path;

    use super::{
        Arg, QuickCommand, command_paths, program_arguments, save_command, valid_program,
        valid_program_with,
    };

    fn windows_env(key: &str) -> Option<String> {
        (key == "SystemRoot").then(|| r"C:\Windows".to_string())
    }

    #[test]
    fn the_editor_rejects_relative_paths_and_keeps_a_blank_icon_optional() {
        assert!(command_paths("   ", "").is_err());
        assert!(command_paths(r"tools\app.exe", "").is_err());
        assert!(command_paths("tool", "icon.ico").is_err());
        assert_eq!(command_paths(" \"tool\" ", "  "), Ok(("tool".into(), None)));
        let icon = r"C:\My Icons\tool.ico";
        assert_eq!(
            command_paths("tool", &format!(" \"{icon}\" ")),
            Ok(("tool".into(), Some(icon.into())))
        );
    }

    #[test]
    fn add_and_edit_keep_the_other_windows_changes() {
        let original: QuickCommand = serde_json::from_str(r#"{"program":"tool"}"#).unwrap();
        let mut commands = Vec::new();
        save_command(&mut commands, None, None, original.clone());
        let edited = QuickCommand {
            in_menu: true,
            ..original.clone()
        };
        save_command(&mut commands, Some(0), Some(&original), edited.clone());
        save_command(&mut commands, Some(0), Some(&original), original.clone());
        save_command(&mut commands, Some(1), Some(&original), original.clone());
        assert_eq!(commands, [edited]);
    }

    #[test]
    fn an_icon_only_command_does_not_require_a_button_label() {
        let mut command: QuickCommand = serde_json::from_str(
            r#"{"program":"C:\\Tools\\update_all.bat","tooltip":"Update tools"}"#,
        )
        .unwrap();
        assert_eq!(command.button_label(), None);
        assert_eq!(command.name(), "update_all");
        assert_eq!(command.tooltip_text(), "Update tools");
        assert_eq!(command.menu_label(), "Update tools");
        command.tooltip.clear();
        assert_eq!(command.tooltip_text(), "update_all");
    }

    #[test]
    fn toolbar_accepts_environment_paths_and_commands_saved_before_icons() {
        let command: QuickCommand = serde_json::from_str(
            r#"{"label":"Editor","program":"%SystemRoot%\\notepad.exe","arguments":"\"%sel%\""}"#,
        )
        .unwrap();
        assert!(valid_program_with(&command.program, &windows_env));
        assert!(valid_program(r"tool.exe"));
        assert!(!valid_program(r"relative\tool.exe"));
        assert!(command.icon.is_none());
        assert_eq!(command.button_label(), Some("Editor"));
        assert_eq!(command.tooltip_text(), "Editor");
        assert!(!command.in_menu);
        assert_eq!(
            command.icon_path_with(&windows_env),
            Some(r"C:\Windows\notepad.exe".into())
        );
        let path = Path::new(r"C:\A folder\file.txt").to_path_buf();
        assert_eq!(
            program_arguments(&command, None, std::slice::from_ref(&path)).unwrap(),
            vec![Arg::Path(path.into_os_string())]
        );
    }

    #[test]
    fn placeholders_keep_spaces_and_expand_to_separate_arguments() {
        let command = QuickCommand {
            label: "Tool".into(),
            program: "tool.exe".into(),
            arguments: r#"--name "two words" {folder} {selection}"#.into(),
            icon: None,
            tooltip: String::new(),
            in_menu: false,
        };
        let folder = Path::new(r"C:\A folder\");
        let files = [folder.join("one & two.txt"), folder.join("три.txt")];
        let arguments = program_arguments(&command, Some(folder), &files).unwrap();
        assert_eq!(
            arguments,
            [
                Arg::Text(OsString::from("--name")),
                Arg::Text(OsString::from("two words")),
                Arg::Path(folder.as_os_str().to_owned()),
                Arg::Path(files[0].clone().into_os_string()),
                Arg::Path(files[1].clone().into_os_string()),
            ]
        );
        assert!(program_arguments(&command, Some(folder), &[]).is_err());
        assert!(program_arguments(&command, None, &files).is_err());
    }

    #[test]
    fn putting_a_command_in_the_menu_survives_a_settings_round_trip() {
        let command = QuickCommand {
            label: "My tool".into(),
            program: "tool.exe".into(),
            arguments: String::new(),
            icon: None,
            tooltip: "Run the tool".into(),
            in_menu: true,
        };
        let saved = serde_json::to_string(&command).unwrap();
        let restored: QuickCommand = serde_json::from_str(&saved).unwrap();
        assert_eq!(command, restored);
        assert!(restored.in_menu);
        assert_eq!(restored.menu_label(), "My tool");
    }

    #[test]
    fn argument_splitting_rejects_nul_and_keeps_empty_quoted_arguments() {
        assert!(super::split_arguments("a\0b").is_err());
        assert_eq!(
            super::split_arguments("  ").unwrap(),
            Vec::<OsString>::new()
        );
        assert_eq!(
            super::split_arguments(r#"a "" b"#).unwrap(),
            vec![OsString::from("a"), OsString::new(), OsString::from("b")],
            "an empty quoted argument stays an argument"
        );
        assert_eq!(
            super::split_arguments("'one two' three").unwrap(),
            vec![OsString::from("one two"), OsString::from("three")]
        );
    }
}
