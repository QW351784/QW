//! Portable settings export/import: profile paths, private keys, and the
//! program/folder settings that need user confirmation on import.
//!
//! Ported from RustyFiles `rf-app/src/settings_transfer.rs` (MIT). Applying the
//! result to the live settings model and registry dialog switch stay in the app.

#![forbid(unsafe_code)]

/// Key under which the Open/Save dialog choice is exported.
pub const DIALOGS_KEY: &str = "open_save_dialogs";

/// Settings that name a program, command or file the app runs or loads.
pub const PROGRAM_KEYS: &[&str] = &[
    "git_path",
    "ide_path",
    "terminal_path",
    "terminal_profile",
    "terminal_arguments",
    "text_editor_path",
    "docx_template",
    "quicklook_path",
    "open_rules",
    "toolbar_commands",
    "app_icon",
    "theme_folder",
    "background_image",
    "dock_start_icon",
    "dock_task_manager_program",
    "ferry_enabled",
    "ferry_visibility",
    "ferry_auto_accept_trusted",
    "state_api",
];

/// Settings that hold folders (a UNC path can make Windows sign in there).
pub const FOLDER_KEYS: &[&str] = &[
    "pinned",
    "startup_pages",
    "new_tab_folder",
    "folder_aliases",
];

/// Machine-local and private settings left out of exports and kept on import.
pub const PRIVATE_KEYS: &[&str] = &[
    "before_bundle",
    "search_history",
    "session_tabs",
    "session_panes",
    "session_tab_marks",
    "session_tab_used",
    "session_active",
    "saved_sessions",
    "dialog_folders",
    "dialog_last_folders",
    "dock_weather_city",
    "dock_weather_location",
    "dock_calendar_url",
    "ferry_name",
    "ferry_inbox",
    "hd_downloads",
    "recent_cleared_ms",
    "recent_hidden",
    "recent_removed",
    "window",
    "settings_recent",
    "settings_page",
];

const PROFILE_VAR: &str = "%USERPROFILE%";

/// Keys of [`PROGRAM_KEYS`] whose imported value differs from the current one,
/// followed by [`FOLDER_KEYS`] that bring a network address not already present.
pub fn changed_programs(imported: &toml::Table, current: &toml::Table) -> Vec<&'static str> {
    let programs = PROGRAM_KEYS
        .iter()
        .copied()
        .filter(|k| imported.get(*k).is_some_and(|v| Some(v) != current.get(*k)));
    let folders = FOLDER_KEYS.iter().copied().filter(|k| {
        let of = |t: &toml::Table| match t.get(*k) {
            Some(v) => network_addresses(v),
            None => Vec::new(),
        };
        let ours = of(current);
        of(imported).iter().any(|a| !ours.contains(a))
    });
    programs.chain(folders).collect()
}

fn network_addresses(v: &toml::Value) -> Vec<String> {
    match v {
        toml::Value::String(s) => {
            let slash = |c: Option<char>| matches!(c, Some('\\' | '/'));
            let mut c = s.trim_start().chars();
            if slash(c.next()) && slash(c.next()) {
                vec![s.to_lowercase()]
            } else {
                Vec::new()
            }
        }
        toml::Value::Array(a) => a.iter().flat_map(network_addresses).collect(),
        toml::Value::Table(t) => t.values().flat_map(network_addresses).collect(),
        _ => Vec::new(),
    }
}

fn to_portable(value: &str, profile: &str) -> String {
    let p = profile.trim_end_matches('\\');
    if p.is_empty() || value.len() < p.len() || !value.is_char_boundary(p.len()) {
        return value.to_string();
    }
    let (head, rest) = value.split_at(p.len());
    if head.eq_ignore_ascii_case(p) && (rest.is_empty() || rest.starts_with('\\')) {
        format!("{PROFILE_VAR}{rest}")
    } else {
        value.to_string()
    }
}

fn from_portable(value: &str, profile: &str) -> String {
    let n = PROFILE_VAR.len();
    if value.len() >= n
        && value.is_char_boundary(n)
        && value[..n].eq_ignore_ascii_case(PROFILE_VAR)
        && (value.len() == n || value[n..].starts_with('\\'))
    {
        format!("{}{}", profile.trim_end_matches('\\'), &value[n..])
    } else {
        value.to_string()
    }
}

fn map_strings(v: &mut toml::Value, f: &dyn Fn(&str) -> String) {
    match v {
        toml::Value::String(s) => *s = f(s),
        toml::Value::Array(a) => a.iter_mut().for_each(|x| map_strings(x, f)),
        toml::Value::Table(t) => t.iter_mut().for_each(|(_, x)| map_strings(x, f)),
        _ => {}
    }
}

/// Exported settings text with private keys removed, profile paths made
/// portable, and the Open/Save dialog choice included.
pub fn export_text(
    settings: &toml::Table,
    dialogs_on: bool,
    profile: &str,
) -> Result<String, toml::ser::Error> {
    let mut t = settings.clone();
    for k in PRIVATE_KEYS {
        t.remove(*k);
    }
    for (_, value) in &mut t {
        map_strings(value, &|s| to_portable(s, profile));
    }
    t.insert(DIALOGS_KEY.into(), toml::Value::Boolean(dialogs_on));
    toml::to_string_pretty(&t)
}

/// Reads exported text back with this PC's profile restored, private keys
/// stripped, and the optional Open/Save dialog choice removed.
pub fn import_text(text: &str, profile: &str) -> Result<(String, Option<bool>), String> {
    let mut t: toml::Table = toml::from_str(text).map_err(|e| e.to_string())?;
    let dialogs = t.remove(DIALOGS_KEY).and_then(|v| v.as_bool());
    for k in PRIVATE_KEYS {
        t.remove(*k);
    }
    for (_, value) in &mut t {
        map_strings(value, &|s| from_portable(s, profile));
    }
    Ok((toml::to_string(&t).map_err(|e| e.to_string())?, dialogs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_are_found_and_private_things_neither_leave_nor_arrive() {
        let current: toml::Table =
            toml::from_str("git_path = \"\"\nterminal_path = \"wt.exe\"\n").unwrap();
        let imported: toml::Table =
            toml::from_str("git_path = \"\\\\\\\\host\\\\x.exe\"\nterminal_path = \"wt.exe\"\nshow_hidden = true\n").unwrap();
        assert_eq!(changed_programs(&imported, &current), ["git_path"]);
        let mut s = toml::Table::new();
        s.insert(
            "search_history".into(),
            toml::Value::Array(vec!["secret".into()]),
        );
        s.insert(
            "recent_hidden".into(),
            toml::Value::Array(vec!["secret-path".into()]),
        );
        s.insert("show_hidden".into(), true.into());
        let text = export_text(&s, false, r"C:\Users\Me").unwrap();
        assert!(
            !text.contains("secret")
                && !text.contains("secret-path")
                && text.contains("show_hidden")
        );
        let (back, _) = import_text("search_history = [\"theirs\"]\nrecent_hidden = [\"theirs-path\"]\nshow_hidden = true\n", r"C:\Users\Me").unwrap();
        assert!(!back.contains("theirs") && !back.contains("theirs-path"));
        assert_eq!(
            from_portable("%USERPROFILE%x", r"C:\Users\Me"),
            "%USERPROFILE%x"
        );
        assert_eq!(
            from_portable(r"%USERPROFILE%\Docs", r"C:\Users\Me"),
            r"C:\Users\Me\Docs"
        );
    }

    #[test]
    fn a_folder_on_another_computer_is_asked_about_unless_this_pc_has_it() {
        let current: toml::Table = toml::from_str(r"pinned = ['\\nas\films', 'C:\Work']").unwrap();
        let asks = |text: &str| changed_programs(&toml::from_str(text).unwrap(), &current);
        assert!(asks(r"pinned = ['D:\Other', '\\NAS\films']").is_empty());
        assert_eq!(asks(r"pinned = ['\\elsewhere\x']"), ["pinned"]);
        assert_eq!(
            asks(r"new_tab_folder = '//elsewhere/x'"),
            ["new_tab_folder"]
        );
        assert_eq!(
            asks("[folder_aliases]\nx = '\\\\elsewhere\\x'"),
            ["folder_aliases"]
        );
    }

    #[test]
    fn the_calendar_feed_address_neither_leaves_nor_arrives() {
        let mut s = toml::Table::new();
        s.insert(
            "dock_calendar_url".into(),
            "https://calendar.example/private-token/basic.ics".into(),
        );
        let text = export_text(&s, false, r"C:\Users\Me").unwrap();
        assert!(!text.contains("private-token"));
        let (back, _) = import_text(
            "dock_calendar_url = \"https://x.example/t.ics\"\n",
            r"C:\Users\Me",
        )
        .unwrap();
        assert!(!back.contains("x.example"));
    }

    #[test]
    fn other_terminal_arguments_require_import_confirmation() {
        let imported: toml::Table =
            toml::from_str("terminal_arguments = '-d . some-program'").unwrap();
        assert_eq!(
            changed_programs(&imported, &toml::Table::new()),
            ["terminal_arguments"]
        );
    }

    #[test]
    fn a_different_quicklook_executable_requires_import_confirmation() {
        let imported: toml::Table =
            toml::from_str(r"quicklook_path = 'C:\Portable\QuickLook\QuickLook.exe'").unwrap();
        assert_eq!(
            changed_programs(&imported, &toml::Table::new()),
            ["quicklook_path"]
        );
    }

    #[test]
    fn profile_paths_travel_as_the_variable_and_come_back_as_this_pcs() {
        let mut t = toml::Table::new();
        t.insert(
            "pinned".into(),
            toml::Value::Array(vec![
                r"C:\Users\Myself\Downloads".into(),
                r"c:\users\myself".into(),
                r"C:\Users\Myselfie\Desktop".into(),
                r"D:\Work".into(),
            ]),
        );
        t.insert("theme".into(), "dark".into());
        let text = export_text(&t, false, r"C:\Users\Myself").unwrap();
        assert!(text.contains(r"%USERPROFILE%\Downloads"), "{text}");
        assert!(text.contains(r"C:\Users\Myselfie\Desktop"));
        assert!(text.contains(r"D:\Work"));
        assert!(text.contains("open_save_dialogs = false"));
        let (back, dialogs) = import_text(&text, r"C:\Users\Other\").unwrap();
        assert_eq!(dialogs, Some(false));
        let t: toml::Table = toml::from_str(&back).unwrap();
        let pinned: Vec<&str> = t["pinned"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(
            pinned,
            [
                r"C:\Users\Other\Downloads",
                r"C:\Users\Other",
                r"C:\Users\Myselfie\Desktop",
                r"D:\Work"
            ]
        );
        assert!(!t.contains_key(DIALOGS_KEY));
    }

    #[test]
    fn a_file_that_is_not_toml_is_an_error_not_an_empty_import() {
        assert!(import_text("theme = ", r"C:\Users\x").is_err());
    }

    #[test]
    fn an_older_export_has_no_dialog_choice() {
        let (_, dialogs) = import_text("theme = \"dark\"", r"C:\Users\x").unwrap();
        assert_eq!(dialogs, None);
    }
}
