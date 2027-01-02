//! Bulk rename: pure name computation and validation (no filesystem I/O), ported from
//! RustyFiles `rf-core/rename.rs` (MIT).
//!
//! [`compute`] maps every input name to its new name (or a [`RenameError`]): duplicates between
//! the new names, collisions with sibling files that are not part of the batch, Windows-invalid
//! characters, reserved device names, trailing dots/spaces, over-long names and empty names are
//! all reported per item. [`plan`] turns the result into a swap-safe sequence of renames.
//! [`tidy_name`] repairs a typed name the way a person would; [`Edit`] / [`apply_edit`] replay an
//! in-place edit made in one name onto every other selected name.

use crate::fast::{Map as HashMap, Set as HashSet};

use regex::RegexBuilder;

/// One item taking part in a bulk rename.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameItem {
    /// Current name (file name only, no folder).
    pub name: String,
    /// Folders keep their whole name as stem and have no extension.
    pub is_dir: bool,
    /// Modified time, ms since the Unix epoch (used by `{date}`). 0 means unknown.
    pub modified_ms: i64,
    /// Created time, ms since the Unix epoch (used by `{created}`; 0 when unknown).
    pub created_ms: i64,
}

impl RenameItem {
    /// A file or folder item with its modified time; creation time stays unknown (0).
    pub fn new(name: impl Into<String>, is_dir: bool, modified_ms: i64) -> Self {
        Self {
            name: name.into(),
            is_dir,
            modified_ms,
            created_ms: 0,
        }
    }

    /// The item with its creation time (for `{created}`).
    #[must_use]
    pub fn with_created(mut self, created_ms: i64) -> Self {
        self.created_ms = created_ms;
        self
    }
}

/// Which case conversion [`Mode::Case`] applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseKind {
    /// all lower case
    Lower,
    /// ALL UPPER CASE
    Upper,
    /// First Letter Of Each Word Upper Cased
    Title,
}

/// How a new name is computed from the old one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    /// Literal or regular-expression find and replace; in literal mode the replacement is plain text.
    FindReplace {
        /// Text (or pattern, see `regex`) to look for.
        find: String,
        /// Text put in its place.
        replace: String,
        /// Ignore letter case while matching.
        case_insensitive: bool,
        /// Treat `find` as a regular expression (`$1` in `replace` refers to groups).
        regex: bool,
    },
    /// `{n}` / `{n:03}` counter, `{name}` stem, `{ext}` (no dot), `{date}` modified,
    /// `{created}` created, `{today}` (YYYY-MM-DD).
    Pattern {
        /// Template with `{...}` placeholders.
        pattern: String,
        /// Counter value for the first item.
        start: i64,
        /// Added to the counter for every following item.
        step: i64,
    },
    /// Lower/upper/title case of the stem (and the extension when `include_ext`).
    Case(CaseKind),
    /// Add a prefix and/or suffix around the stem.
    PrefixSuffix {
        /// Text put before the name.
        prefix: String,
        /// Text put after the name.
        suffix: String,
    },
}

/// Everything [`compute`] needs apart from the items themselves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameSpec {
    /// How each new name is computed.
    pub mode: Mode,
    /// Apply the mode to the whole name (including the extension) instead of the stem only.
    pub include_ext: bool,
    /// Names of sibling entries that are NOT part of the batch (collision check, case-insensitive).
    pub existing: Vec<String>,
}

impl RenameSpec {
    /// A spec for `mode` on stems only, with no sibling collisions.
    pub fn new(mode: Mode) -> Self {
        Self {
            mode,
            include_ext: false,
            existing: Vec::new(),
        }
    }
}

/// Why one item's new name cannot be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenameError {
    /// The name is empty or only whitespace.
    Empty,
    /// The name has a character Windows does not allow in file names.
    InvalidChars,
    /// The name ends in a dot or a space, which Windows strips.
    TrailingDotSpace,
    /// The base name is a Windows device name (CON, NUL, COM1, ...).
    Reserved,
    /// The name is longer than 255 UTF-16 units.
    TooLong,
    /// Another item of the same batch ends up with this name (case-insensitive).
    Duplicate,
    /// A sibling that is not part of the batch already has this name.
    Exists,
    /// The regular expression of a regex find/replace does not compile.
    BadRegex(String),
}

impl std::fmt::Display for RenameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => f.write_str("name cannot be empty"),
            Self::InvalidChars => {
                f.write_str("invalid character: < > : \" / \\ | ? * or a control character")
            }
            Self::TrailingDotSpace => f.write_str("a name cannot end with a dot or a space"),
            Self::Reserved => f.write_str("reserved Windows device name"),
            Self::TooLong => f.write_str("name is too long"),
            Self::Duplicate => f.write_str("another item ends up with the same name"),
            Self::Exists => f.write_str("an item with this name already exists"),
            Self::BadRegex(e) => write!(f, "invalid regular expression: {e}"),
        }
    }
}

impl std::error::Error for RenameError {}

/// `(stem, ext-with-dot)`. A leading dot alone (`".gitignore"`) is not an extension.
pub fn split_ext(name: &str, is_dir: bool) -> (&str, &str) {
    if is_dir {
        return (name, "");
    }
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

/// Extensions Windows Explorer marks `NeverShowExt` (shortcuts).
pub const SHORTCUT_EXTENSIONS: [&str; 4] = ["lnk", "url", "pif", "appref-ms"];

/// Whether `ext` (with or without a leading dot) is a shortcut extension.
pub fn is_shortcut_ext(ext: &str) -> bool {
    let ext = ext.strip_prefix('.').unwrap_or(ext);
    SHORTCUT_EXTENSIONS
        .iter()
        .any(|s| ext.eq_ignore_ascii_case(s))
}

/// Whether `name` ends in a shortcut extension (leading-dot-only names like `".lnk"` are false).
pub fn has_shortcut_ext(name: &str) -> bool {
    let (_, ext) = split_ext(name, false);
    is_shortcut_ext(ext)
}

/// Title case: the first character of every word is upper-cased, the rest lower-cased.
fn title_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut start = true;
    for c in s.chars() {
        if c.is_alphanumeric() {
            if start {
                out.extend(c.to_uppercase());
            } else {
                out.extend(c.to_lowercase());
            }
            start = false;
        } else {
            out.push(c);
            start = true;
        }
    }
    out
}

fn local_date(ms: i64) -> String {
    if ms == 0 {
        return String::new();
    }
    let Ok(ts) = jiff::Timestamp::from_millisecond(ms) else {
        return String::new();
    };
    let zoned = ts.to_zoned(jiff::tz::TimeZone::system());
    format!(
        "{:04}-{:02}-{:02}",
        zoned.year(),
        zoned.month(),
        zoned.day()
    )
}

fn today() -> String {
    let z = jiff::Zoned::now();
    format!("{:04}-{:02}-{:02}", z.year(), z.month(), z.day())
}

/// Expands `{token}` placeholders in `pattern`: `lookup` gives the text for a token, or `None`
/// to keep `{token}` as it is (a typo then shows in the result instead of vanishing). A brace
/// that is never closed is kept too. The bulk rename and the folder organizer both expand
/// their templates with this, each with its own set of tokens.
pub fn expand_template(pattern: &str, mut lookup: impl FnMut(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = pattern;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            out.push_str(&rest[open..]);
            return out;
        };
        let tok = &after[..close];
        if let Some(text) = lookup(tok) {
            out.push_str(&text);
        } else {
            out.push('{');
            out.push_str(tok);
            out.push('}');
        }
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    out
}

/// The dates a pattern can take (YYYY-MM-DD): modified, created and today.
struct Dates {
    modified: String,
    created: String,
    today: String,
}

/// Expands `{n}`, `{n:03}`, `{name}`, `{ext}`, `{date}`, `{created}`, `{today}`; unknown braces
/// are kept literally.
fn expand_pattern(pattern: &str, n: i64, stem: &str, ext: &str, dates: &Dates) -> String {
    expand_template(pattern, |tok| match tok {
        "name" => Some(stem.to_string()),
        "ext" => Some(ext.trim_start_matches('.').to_string()),
        "date" => Some(dates.modified.clone()),
        "created" => Some(dates.created.clone()),
        "today" => Some(dates.today.clone()),
        "n" => Some(n.to_string()),
        t if t.starts_with("n:") => counter(t, n),
        _ => None,
    })
}

/// `{n:03}` style width for the counter: zero-padded to the given width (at most 32).
fn counter(tok: &str, n: i64) -> Option<String> {
    if tok.len() < 3 {
        return None;
    }
    let w = tok[2..].parse::<usize>().ok()?.min(32);
    Some(format!("{n:0w$}"))
}

// CONIN$/CONOUT$ and COM/LPT with a superscript ¹, ² or ³ are device names too.
const RESERVED: [&str; 30] = [
    "CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$", "COM1", "COM2", "COM3", "COM4", "COM5",
    "COM6", "COM7", "COM8", "COM9", "COM¹", "COM²", "COM³", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5",
    "LPT6", "LPT7", "LPT8", "LPT9", "LPT¹", "LPT²", "LPT³",
];

/// Validates a single file name against Windows rules.
pub fn validate(name: &str) -> Result<(), RenameError> {
    if name.trim().is_empty() {
        return Err(RenameError::Empty);
    }
    if name.chars().any(|c| {
        matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || (c as u32) < 32
    }) {
        return Err(RenameError::InvalidChars);
    }
    if name.ends_with('.') || name.ends_with(' ') {
        return Err(RenameError::TrailingDotSpace);
    }
    let base = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_uppercase();
    if RESERVED.contains(&base.as_str()) {
        return Err(RenameError::Reserved);
    }
    // Windows counts a name in UTF-16 units, not characters: 128 emoji are 256 units and cannot be made.
    if name.encode_utf16().count() > 255 {
        return Err(RenameError::TooLong);
    }
    Ok(())
}

/// File Explorer's rule for several items renamed to one name: when every new name is the same,
/// they become `name (1)`, `name (2)`, ... in order, the number before the extension
/// (`photo (2).jpg`). `None` when the names differ (a pattern made them different already) or
/// there is only one. `taken` says whether a name is used by another item of the folder
/// (compared without case); such a number is skipped, as Explorer skips it.
pub fn number_same_names(names: &[String], taken: impl Fn(&str) -> bool) -> Option<Vec<String>> {
    let first = names.first()?.to_lowercase();
    if names.len() < 2 || names[0].is_empty() || names.iter().any(|n| n.to_lowercase() != first) {
        return None;
    }
    let (stem, ext) = match names[0].rfind('.') {
        Some(i) if i > 0 => (&names[0][..i], &names[0][i..]),
        _ => (names[0].as_str(), ""),
    };
    let mut out = Vec::with_capacity(names.len());
    let mut n = 1u32;
    while out.len() < names.len() {
        let candidate = format!("{stem} ({n}){ext}");
        n += 1;
        if !taken(&candidate) {
            out.push(candidate);
        }
    }
    Some(out)
}

/// The Find/Replace pattern, built once for all the items (not per item: with thousands of
/// files selected that was a regex build per file per keystroke).
fn find_regex(spec: &RenameSpec) -> Option<Result<regex::Regex, RenameError>> {
    let Mode::FindReplace {
        find,
        case_insensitive,
        regex,
        ..
    } = &spec.mode
    else {
        return None;
    };
    if find.is_empty() {
        return None;
    }
    let pat = if *regex {
        find.clone()
    } else {
        regex::escape(find)
    };
    Some(
        RegexBuilder::new(&pat)
            .case_insensitive(*case_insensitive)
            .build()
            .map_err(|e| {
                RenameError::BadRegex(
                    e.to_string()
                        .lines()
                        .last()
                        .unwrap_or("")
                        .trim()
                        .to_string(),
                )
            }),
    )
}

fn transform(
    item: &RenameItem,
    idx: usize,
    spec: &RenameSpec,
    re: Option<&Result<regex::Regex, RenameError>>,
) -> Result<String, RenameError> {
    let (stem, ext) = split_ext(&item.name, item.is_dir);
    let (target, tail): (&str, &str) = if spec.include_ext {
        (&item.name, "")
    } else {
        (stem, ext)
    };
    let body = match &spec.mode {
        Mode::FindReplace { replace, regex, .. } => {
            if let Some(re) = re {
                let re = re.as_ref().map_err(Clone::clone)?;
                if *regex {
                    re.replace_all(target, replace.as_str()).into_owned()
                } else {
                    re.replace_all(target, regex::NoExpand(replace.as_str()))
                        .into_owned()
                }
            } else {
                target.to_string()
            }
        }
        Mode::Pattern {
            pattern,
            start,
            step,
        } => {
            let idx = i64::try_from(idx).unwrap_or(i64::MAX);
            let n = start.saturating_add(step.saturating_mul(idx));
            let name_tok = if spec.include_ext {
                item.name.as_str()
            } else {
                stem
            };
            // (a date is formatted only when the pattern uses it)
            let when = |tok: &str, ms: i64| {
                if pattern.contains(tok) {
                    local_date(ms)
                } else {
                    String::new()
                }
            };
            let dates = Dates {
                modified: when("{date", item.modified_ms),
                created: when("{created", item.created_ms),
                today: if pattern.contains("{today") {
                    today()
                } else {
                    String::new()
                },
            };
            expand_pattern(pattern, n, name_tok, ext, &dates)
        }
        Mode::Case(k) => {
            // The extension (when included) is never cased with locale rules: ".AVI" must
            // become ".avi", not ".avı".
            let (words, ext_part) = if spec.include_ext {
                split_ext(target, item.is_dir)
            } else {
                (target, "")
            };
            let words = match k {
                CaseKind::Lower => words.to_lowercase(),
                CaseKind::Upper => words.to_uppercase(),
                CaseKind::Title => title_case(words),
            };
            let ext_part = match k {
                CaseKind::Upper => ext_part.to_ascii_uppercase(),
                _ => ext_part.to_ascii_lowercase(),
            };
            format!("{words}{ext_part}")
        }
        Mode::PrefixSuffix { prefix, suffix } => format!("{prefix}{target}{suffix}"),
    };
    Ok(format!("{body}{tail}"))
}

/// Computes new names. The result has the same length/order as `items`; an unchanged name is
/// `Ok(old)`.
pub fn compute(items: &[RenameItem], spec: &RenameSpec) -> Vec<Result<String, RenameError>> {
    let re = find_regex(spec);
    let mut out: Vec<Result<String, RenameError>> = items
        .iter()
        .enumerate()
        .map(|(i, it)| {
            let n = transform(it, i, spec, re.as_ref())?;
            validate(&n)?;
            Ok(n)
        })
        .collect();

    // Fold each name once; the duplicate/exists checks reuse these keys.
    let keys: Vec<Option<String>> = out
        .iter()
        .map(|r| r.as_ref().ok().map(|n| n.to_lowercase()))
        .collect();
    let mut count: HashMap<&str, usize> =
        HashMap::with_capacity_and_hasher(keys.len(), Default::default());
    for key in keys.iter().flatten() {
        *count.entry(key.as_str()).or_default() += 1;
    }
    let existing: HashSet<String> = spec.existing.iter().map(|s| s.to_lowercase()).collect();
    for (r, key) in out.iter_mut().zip(&keys) {
        let Some(k) = key.as_deref() else { continue };
        if count.get(k).copied().unwrap_or(0) > 1 {
            *r = Err(RenameError::Duplicate);
        } else if existing.contains(k) {
            *r = Err(RenameError::Exists);
        }
    }
    out
}

/// One rename inside a single folder (names only).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// Current name.
    pub from: String,
    /// Name it is renamed to (may be a temporary name from `tmp`).
    pub to: String,
}

/// Turns `(old, new)` pairs into an ordered, swap-safe list of renames. Every pair whose target
/// equals another batch member's current name goes through a temporary name (`tmp(i)`, which
/// must not exist in the folder): first all moves-out, then the plain moves, then all moves-in.
/// Unchanged pairs are skipped; case-only renames go direct.
pub fn plan(pairs: &[(String, String)], tmp: impl Fn(usize) -> String) -> Vec<Step> {
    let changed: Vec<(usize, &(String, String))> = pairs
        .iter()
        .enumerate()
        .filter(|(_, (a, b))| a != b)
        .collect();
    let olds: HashSet<String> = changed.iter().map(|(_, (a, _))| a.to_lowercase()).collect();
    let (mut out, mut direct, mut back) = (Vec::new(), Vec::new(), Vec::new());
    for (i, (old, new)) in changed {
        let old_lower = old.to_lowercase();
        let new_lower = new.to_lowercase();
        let case_only = old_lower == new_lower;
        if !case_only && olds.contains(&new_lower) {
            let t = tmp(i);
            out.push(Step {
                from: old.clone(),
                to: t.clone(),
            });
            back.push(Step {
                from: t,
                to: new.clone(),
            });
        } else {
            direct.push(Step {
                from: old.clone(),
                to: new.clone(),
            });
        }
    }
    out.extend(direct);
    out.extend(back);
    out
}

/// A name typed or pasted with characters Windows does not allow, made into one it does, the
/// way a person would have written it: a colon becomes " - ", a slash, backslash and bar become
/// "-", a double quote becomes a single one, and `* ? < >` and control characters go. Runs of
/// spaces are made one, and trailing spaces and dots are removed. A name that is fine is given
/// back as it is.
pub fn tidy_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 8);
    for c in name.chars() {
        match c {
            ':' => out.push_str(if out.ends_with(' ') { "- " } else { " - " }),
            '/' | '\\' | '|' => out.push('-'),
            '"' => out.push('\''),
            '*' | '?' | '<' | '>' => {}
            c if (c as u32) < 0x20 => {}
            c => out.push(c),
        }
    }
    let mut single = String::with_capacity(out.len());
    for c in out.chars() {
        if !(c == ' ' && single.ends_with(' ')) {
            single.push(c);
        }
    }
    single.trim_start().trim_end_matches([' ', '.']).to_string()
}

// ------------------------------------------------------------------ several names edited in place at once

/// One edit of the leading name box while several items are renamed in place: of the text
/// before it, `front` characters at the start and `back` at the end stayed, the `removed`
/// characters between them were replaced by `inserted`. Counted in characters, not bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    /// Characters kept at the start of the name.
    pub front: usize,
    /// Characters kept at the end of the name.
    pub back: usize,
    /// Characters between the kept parts of the old name that were replaced.
    pub removed: usize,
    /// Text that replaced them.
    pub inserted: String,
    /// The text of the `front` characters that stayed at the start of the leading name.
    pub head: String,
    /// The text of the `back` characters that stayed at the end of the leading name.
    pub tail: String,
}

/// The edit that turns `before` into `after` (each keystroke is one: a typed or deleted
/// character, a paste, a selection replaced).
pub fn edit_between(before: &str, after: &str) -> Edit {
    let a: Vec<char> = before.chars().collect();
    let b: Vec<char> = after.chars().collect();
    let front = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let back = a[front..]
        .iter()
        .rev()
        .zip(b[front..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    Edit {
        front,
        back,
        removed: a.len() - front - back,
        inserted: b[front..b.len() - back].iter().collect(),
        head: a[..front].iter().collect(),
        tail: a[a.len() - back..].iter().collect(),
    }
}

/// `edit` (made in another name) done to `name`. It is placed from the START of the name or
/// from its END: from the side whose kept text this name shares (a name that ends in the
/// leading name's ".txt" but starts otherwise is edited from the end), and where both or
/// neither match, from the side the edit was nearer to in the leading name. So names of
/// different lengths change alike: "File1", "File22" with Home, Delete give "ile1", "ile22".
/// When the whole leading name was replaced (`front` and `back` both 0) every name becomes the
/// new text.
pub fn apply_edit(name: &str, edit: &Edit) -> String {
    let c: Vec<char> = name.chars().collect();
    if edit.front == 0 && edit.back == 0 {
        return edit.inserted.clone();
    }
    let len = c.len();
    let (head_ok, tail_ok) = (name.starts_with(&edit.head), name.ends_with(&edit.tail));
    let from_start = match (head_ok, tail_ok) {
        (true, false) => true,
        (false, true) => false,
        _ => edit.front <= edit.back,
    };
    let (start, end) = if from_start {
        let start = edit.front.min(len);
        (start, (start + edit.removed).min(len))
    } else {
        let end = len.saturating_sub(edit.back);
        (end.saturating_sub(edit.removed), end)
    };
    let mut out: String = c[..start].iter().collect();
    out.push_str(&edit.inserted);
    out.extend(&c[end..]);
    out
}

/// The tokens the in-place rename can insert (`{n:02}`, `{today}`, `{created}`, `{date}`),
/// filled in for one item: `n` is its place in the view (from 1), the dates are the item's
/// own. Other braces stay as they are.
pub fn fill_tokens(text: &str, n: i64, modified_ms: i64, created_ms: i64) -> String {
    let dates = Dates {
        modified: local_date(modified_ms),
        created: local_date(created_ms),
        today: today(),
    };
    expand_template(text, |tok| match tok {
        "date" => Some(dates.modified.clone()),
        "created" => Some(dates.created.clone()),
        "today" => Some(dates.today.clone()),
        "n" => Some(n.to_string()),
        t if t.starts_with("n:") => counter(t, n),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str) -> RenameItem {
        RenameItem::new(name, false, 0)
    }

    fn ok(items: &[RenameItem], spec: &RenameSpec) -> Vec<String> {
        compute(items, spec)
            .into_iter()
            .map(|r| r.expect("rename should be valid"))
            .collect()
    }

    #[test]
    fn split_ext_and_shortcut_extensions() {
        assert_eq!(split_ext("photo.jpg", false), ("photo", ".jpg"));
        assert_eq!(split_ext(".gitignore", false), (".gitignore", ""));
        assert_eq!(split_ext("folder.tar.gz", false), ("folder.tar", ".gz"));
        assert_eq!(split_ext("dir.v1", true), ("dir.v1", ""));
        assert!(has_shortcut_ext("App.lnk"));
        assert!(is_shortcut_ext(".url"));
        assert!(!has_shortcut_ext(".lnk"));
        assert!(!is_shortcut_ext("exe"));
    }

    #[test]
    fn find_and_replace_is_literal_unless_regex_is_set() {
        let items = vec![item("a.b.txt"), item("aXb.txt")];
        let spec = RenameSpec::new(Mode::FindReplace {
            find: "a.b".into(),
            replace: "c".into(),
            case_insensitive: false,
            regex: false,
        });
        assert_eq!(ok(&items, &spec), ["c.txt", "aXb.txt"]);

        let spec = RenameSpec::new(Mode::FindReplace {
            find: r"a(\w)b".into(),
            replace: "x$1".into(),
            case_insensitive: false,
            regex: true,
        });
        assert_eq!(ok(&items, &spec)[1], "xX.txt");
    }

    #[test]
    fn find_and_replace_case_insensitive_and_bad_regex() {
        let items = vec![item("Photo.JPG")];
        let spec = RenameSpec {
            mode: Mode::FindReplace {
                find: "photo".into(),
                replace: "pic".into(),
                case_insensitive: true,
                regex: false,
            },
            include_ext: true,
            existing: Vec::new(),
        };
        assert_eq!(ok(&items, &spec), ["pic.JPG"]);

        let bad = RenameSpec::new(Mode::FindReplace {
            find: "(".into(),
            replace: String::new(),
            case_insensitive: false,
            regex: true,
        });
        assert!(matches!(
            compute(&items, &bad)[0],
            Err(RenameError::BadRegex(_))
        ));
    }

    #[test]
    fn pattern_expands_counter_name_ext_and_keeps_unknown_tokens() {
        let items = vec![item("report.txt"), item("notes.txt")];
        let spec = RenameSpec::new(Mode::Pattern {
            pattern: "{name}-{n:02}{keep}".into(),
            start: 1,
            step: 2,
        });
        assert_eq!(
            ok(&items, &spec),
            ["report-01{keep}.txt", "notes-03{keep}.txt"]
        );
    }

    #[test]
    fn pattern_include_ext_and_prefix_suffix_and_case() {
        let items = vec![item("Report.TXT"), item("data.BIN")];
        let pre = RenameSpec::new(Mode::PrefixSuffix {
            prefix: "new_".into(),
            suffix: "_v2".into(),
        });
        assert_eq!(ok(&items, &pre), ["new_Report_v2.TXT", "new_data_v2.BIN"]);

        let lower = RenameSpec {
            mode: Mode::Case(CaseKind::Lower),
            include_ext: true,
            existing: Vec::new(),
        };
        assert_eq!(ok(&items, &lower), ["report.txt", "data.bin"]);

        let title = RenameSpec::new(Mode::Case(CaseKind::Title));
        assert_eq!(ok(&[item("hello WORLD.DOC")], &title)[0], "Hello World.DOC");

        let upper = RenameSpec {
            mode: Mode::Case(CaseKind::Upper),
            include_ext: true,
            existing: Vec::new(),
        };
        assert_eq!(ok(&items, &upper), ["REPORT.TXT", "DATA.BIN"]);
    }

    #[test]
    fn validation_reports_windows_rules_per_item() {
        assert_eq!(validate(""), Err(RenameError::Empty));
        assert_eq!(validate("  "), Err(RenameError::Empty));
        assert_eq!(validate("a:b.txt"), Err(RenameError::InvalidChars));
        assert_eq!(validate("a\tb"), Err(RenameError::InvalidChars));
        assert_eq!(validate("name."), Err(RenameError::TrailingDotSpace));
        assert_eq!(validate("name "), Err(RenameError::TrailingDotSpace));
        assert_eq!(validate("CON.txt"), Err(RenameError::Reserved));
        assert_eq!(validate("lpt1"), Err(RenameError::Reserved));
        assert_eq!(validate(&"a".repeat(256)), Err(RenameError::TooLong));
        assert_eq!(validate(&"😀".repeat(128)), Err(RenameError::TooLong));
        assert_eq!(validate(&"a".repeat(255)), Ok(()));
        assert_eq!(validate("正常名字.txt"), Ok(()));
    }

    #[test]
    fn duplicates_inside_batch_and_with_existing_are_errors() {
        let items = vec![item("a.txt"), item("b.txt"), item("c.txt")];
        let spec = RenameSpec {
            mode: Mode::FindReplace {
                find: ".".into(),
                replace: "-".into(),
                case_insensitive: false,
                regex: false,
            },
            include_ext: true,
            existing: vec!["C-TXT".into()],
        };
        let out = compute(&items, &spec);
        assert_eq!(out[0], Ok("a-txt".to_string()));
        assert_eq!(out[1], Ok("b-txt".to_string()));
        assert_eq!(out[2], Err(RenameError::Exists));

        let clash = vec![item("x1.txt"), item("x2.txt")];
        let spec = RenameSpec::new(Mode::Pattern {
            pattern: "same".into(),
            start: 1,
            step: 1,
        });
        let out = compute(&clash, &spec);
        assert_eq!(out[0], Err(RenameError::Duplicate));
        assert_eq!(out[1], Err(RenameError::Duplicate));
    }

    #[test]
    fn number_same_names_skips_taken_numbers() {
        let same = vec!["Holiday".to_string(); 3];
        assert_eq!(
            number_same_names(&same, |_| false).expect("numbered"),
            ["Holiday (1)", "Holiday (2)", "Holiday (3)"]
        );
        assert_eq!(
            number_same_names(&same, |n| n == "Holiday (2)").expect("numbered"),
            ["Holiday (1)", "Holiday (3)", "Holiday (4)"]
        );
        let photos = vec!["a.jpg".to_string(), "a.jpg".to_string()];
        assert_eq!(
            number_same_names(&photos, |_| false).expect("numbered"),
            ["a (1).jpg", "a (2).jpg"]
        );
        assert!(
            number_same_names(&["a.txt".to_string(), "b.txt".to_string()], |_| false).is_none()
        );
        assert!(number_same_names(&["a.txt".to_string()], |_| false).is_none());
    }

    #[test]
    fn plan_is_swap_safe_and_skips_unchanged() {
        let pairs = vec![
            ("a".to_string(), "b".to_string()),
            ("b".to_string(), "c".to_string()),
            ("same".to_string(), "same".to_string()),
            ("Case".to_string(), "case".to_string()),
        ];
        let steps = plan(&pairs, |i| format!("__tmp{i}"));
        // a -> tmp0 (b still holds that name), b -> c direct, Case -> case direct, tmp0 -> b
        assert_eq!(
            steps,
            vec![
                Step {
                    from: "a".into(),
                    to: "__tmp0".into()
                },
                Step {
                    from: "b".into(),
                    to: "c".into()
                },
                Step {
                    from: "Case".into(),
                    to: "case".into()
                },
                Step {
                    from: "__tmp0".into(),
                    to: "b".into()
                },
            ]
        );

        // A full swap: both sides have to leave their names first.
        let swap = vec![
            ("x".to_string(), "y".to_string()),
            ("y".to_string(), "x".to_string()),
        ];
        let steps = plan(&swap, |i| format!("__tmp{i}"));
        assert_eq!(steps.len(), 4);
        assert_eq!(steps[0].to, "__tmp0");
        assert_eq!(steps[1].to, "__tmp1");
        assert_eq!(
            steps[2],
            Step {
                from: "__tmp0".into(),
                to: "y".into()
            }
        );
        assert_eq!(
            steps[3],
            Step {
                from: "__tmp1".into(),
                to: "x".into()
            }
        );
    }

    #[test]
    fn tidy_name_repairs_characters() {
        assert_eq!(
            tidy_name("Episode 1: The Beginning"),
            "Episode 1 - The Beginning"
        );
        assert_eq!(tidy_name("1/2"), "1-2");
        assert_eq!(tidy_name("he said \"hi\"*?"), "he said 'hi'");
        assert_eq!(tidy_name("  a   b...  "), "a b");
        assert_eq!(tidy_name("already fine.txt"), "already fine.txt");
        assert_eq!(tidy_name("a: b"), "a - b");
    }

    #[test]
    fn edit_between_and_apply_edit_work_from_both_sides() {
        let edit = edit_between("File1", "FileX");
        assert_eq!(
            edit,
            Edit {
                front: 4,
                back: 0,
                removed: 1,
                inserted: "X".into(),
                head: "File".into(),
                tail: String::new(),
            }
        );
        // The edit was nearer the end of the leading name, so it is done at the end of longer names.
        assert_eq!(apply_edit("File22", &edit), "File2X");
        assert_eq!(
            apply_edit("Other.txt", &edit_between("File1.txt", "New.txt")),
            "New.txt"
        );

        let del = edit_between("File1", "ile1");
        assert_eq!(apply_edit("File22", &del), "ile22");

        let tail_edit = edit_between("report.pdf", "report.pdf.bak");
        assert_eq!(apply_edit("notes.pdf", &tail_edit), "notes.pdf.bak");

        let replace_all = edit_between("abc", "xyz");
        assert_eq!(apply_edit("anything", &replace_all), "xyz");
    }

    #[test]
    fn fill_tokens_substitutes_counter_and_dates() {
        let now = today();
        assert_eq!(
            fill_tokens("img_{n:03}{unknown}", 7, 0, 0),
            "img_007{unknown}"
        );
        let filled = fill_tokens("{today}", 1, 0, 0);
        assert_eq!(filled, now);
        // 2024-01-02 00:00 UTC is still 2024-01-01 or 2024-01-02 in local time, never empty.
        let dated = fill_tokens("{date}", 1, 1_704_153_600_000, 0);
        assert!(dated.starts_with("2024-01-0"));
        assert_eq!(fill_tokens("{created}", 1, 0, 0), "");
    }
}
