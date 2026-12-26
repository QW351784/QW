//! The table converter helper's pure side: `qwexplorer --table-helper <file> <format>
//! [--semicolon] [--compact]` arguments and the helper's stdout lines (`OK <path>` or `ERR <why>`).
//!
//! Ported from RustyFiles `rf-app/src/convert_table.rs` (MIT). The helper runs in its own process
//! so a hostile workbook cannot take down the file manager; spawning, timeout, cancellation and
//! the actual conversion stay in the app.

#![forbid(unsafe_code)]

use std::path::PathBuf;

/// First argument that marks the table-helper process.
pub const ARG: &str = "--table-helper";
/// A conversion that has not ended after this long is stopped (a file that makes the parser spin).
pub const LIMIT_SECS: u64 = 15 * 60;

/// Whether the first command-line argument starts the table helper.
#[must_use]
pub fn is_arg(first: Option<&str>) -> bool {
    first == Some(ARG)
}

/// The parsed helper request: source file, target format name, and option flags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperRequest {
    /// The one table file to read.
    pub file: PathBuf,
    /// The target format's extension/name as the format layer knows it.
    pub format: String,
    /// Write CSV with semicolons.
    pub semicolon: bool,
    /// Write JSON compactly.
    pub compact_json: bool,
}

/// Reads the words after `--table-helper`. `None` when the source file or target format is
/// missing (the helper then reports that it was started wrongly).
#[must_use]
pub fn parse_args(args: &[String]) -> Option<HelperRequest> {
    let file = args.first()?;
    let format = args.get(1)?;
    Some(HelperRequest {
        file: PathBuf::from(file),
        format: format.clone(),
        semicolon: args.iter().any(|a| a == "--semicolon"),
        compact_json: args.iter().any(|a| a == "--compact"),
    })
}

/// What the helper said, read: the new files, or why not. Silence or an `ERR ` line is an error.
pub fn read_reply(text: &str) -> anyhow::Result<Vec<PathBuf>> {
    let mut made = Vec::new();
    for line in text.lines() {
        if let Some(p) = line.strip_prefix("OK ") {
            made.push(PathBuf::from(p));
        } else if let Some(why) = line.strip_prefix("ERR ") {
            anyhow::bail!("{why}");
        }
    }
    anyhow::ensure!(
        !made.is_empty(),
        "the converter stopped on this file (it may be damaged)"
    );
    Ok(made)
}

#[cfg(test)]
mod tests {
    use super::{ARG, HelperRequest, is_arg, parse_args, read_reply};
    use std::path::PathBuf;

    #[test]
    fn the_helpers_words_are_read() {
        let ok = read_reply("OK C:\\a\\b.csv\nOK C:\\a\\b (2).csv\n").unwrap();
        assert_eq!(ok.len(), 2);
        assert_eq!(ok[0], PathBuf::from("C:\\a\\b.csv"));
        assert_eq!(
            read_reply("ERR not JSON: eof").unwrap_err().to_string(),
            "not JSON: eof"
        );
        assert!(
            read_reply("").is_err(),
            "a helper that said nothing was stopped"
        );
        assert!(read_reply("something else\n").is_err());
    }

    #[test]
    fn the_first_argument_marks_the_helper_and_the_rest_is_a_request() {
        assert!(is_arg(Some(ARG)));
        assert!(!is_arg(Some("--background")));
        assert!(!is_arg(None));
        let args: Vec<String> = ["C:\\data\\book.xlsx", "csv", "--semicolon", "--compact"]
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        assert_eq!(
            parse_args(&args),
            Some(HelperRequest {
                file: PathBuf::from("C:\\data\\book.xlsx"),
                format: "csv".into(),
                semicolon: true,
                compact_json: true,
            })
        );
        let plain: Vec<String> = ["a.ods", "json"].iter().map(|s| (*s).to_string()).collect();
        let req = parse_args(&plain).unwrap();
        assert!(!req.semicolon && !req.compact_json);
        assert_eq!(parse_args(&["a.ods".to_string()]), None);
        assert_eq!(parse_args(&[]), None);
    }
}
