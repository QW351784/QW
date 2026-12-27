//! Pure rules for starting an app from "All apps": shell-thread timeouts, elevation target choice and UAC-cancel detection.
//! COM property lookup, `ShellExecuteExW(runas)` and the STA shell thread stay in the Windows application layer.

#![forbid(unsafe_code)]
#![expect(missing_docs, reason = "ported upstream pure dock rules")]

use std::path::Path;
use std::time::Duration;

/// How long the shell thread may take to start something before the caller stops waiting.
pub const START_LIMIT: Duration = Duration::from_secs(15);
/// How long the shell thread may take to look up an app's parsing path.
pub const LOOK_LIMIT: Duration = Duration::from_secs(4);
/// `ERROR_CANCELLED` from Windows' consent prompt.
pub const ERROR_CANCELLED: u32 = 1223;

/// An existing `.exe` is launched directly for elevation; anything else is elevated by its AppsFolder parsing name.
pub fn pick_admin_target(parsing: &str, target: Option<&Path>, is_file: bool) -> String {
    match target {
        Some(path)
            if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
                && (is_file || path.exists()) =>
        {
            path.to_string_lossy().into_owned()
        }
        _ => parsing.to_owned(),
    }
}

/// Whether a shell failure code is the user answering "No" to Windows' consent prompt.
pub fn is_cancelled_code(code: Option<u32>) -> bool {
    code == Some(ERROR_CANCELLED)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn declining_the_consent_prompt_is_recognised_and_nothing_else_is() {
        assert!(is_cancelled_code(Some(1223)));
        assert!(!is_cancelled_code(Some(2)));
        assert!(!is_cancelled_code(None));
    }

    #[test]
    fn admin_launch_prefers_an_existing_exe_and_otherwise_uses_the_parsing_name() {
        let exe = PathBuf::from(r"C:\Windows\System32\notepad.exe");
        assert_eq!(
            pick_admin_target("shell:::notepad", Some(&exe), true),
            exe.to_string_lossy()
        );
        assert_eq!(
            pick_admin_target(
                "shell:::notepad",
                Some(&PathBuf::from(r"C:\app\thing.lnk")),
                true
            ),
            "shell:::notepad"
        );
        assert_eq!(
            pick_admin_target("shell:::notepad", None, false),
            "shell:::notepad"
        );
        assert_eq!(
            pick_admin_target("shell:::cmd", Some(&PathBuf::from("cmd.exe")), false),
            "shell:::cmd",
            "missing file is not used directly"
        );
        assert_eq!(
            pick_admin_target("shell:::tool", Some(&PathBuf::from("tool.exe")), true),
            "tool.exe"
        );
    }

    #[test]
    fn timeouts_match_upstream() {
        assert_eq!(START_LIMIT, Duration::from_secs(15));
        assert_eq!(LOOK_LIMIT, Duration::from_secs(4));
    }
}
