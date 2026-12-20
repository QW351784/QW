//! The organizer rule: what it watches, which files it matches, what it does with them.
//! Ported from RustyFiles `rf-core/organize/rule.rs` (MIT).

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::bulk_rename as rename;
use crate::wildcard::Wildcard;

/// Milliseconds in a day, for [`Condition::Age`].
pub const DAY_MS: i64 = 86_400_000;

/// The variables a destination or rename template may use.
pub const TEMPLATE_VARS: [&str; 6] = ["name", "ext", "kind", "year", "month", "day"];

/// The coarse kind of a file. The caller decides it from the extension (the app uses its own
/// file categories, so the organizer agrees with the icons).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileKind {
    /// Pictures and other images.
    Image,
    /// Videos.
    Video,
    /// Music and sound.
    Audio,
    /// Documents, spreadsheets, text.
    Document,
    /// Compressed archives.
    Archive,
    /// Executables and installers.
    Program,
    /// Anything else.
    Other,
}

impl FileKind {
    /// All kinds, in [`Self::index`] order.
    pub const ALL: [Self; 7] = [
        Self::Image,
        Self::Video,
        Self::Audio,
        Self::Document,
        Self::Archive,
        Self::Program,
        Self::Other,
    ];

    /// Position in [`Self::ALL`] (for `kind_labels`).
    pub fn index(self) -> usize {
        self as usize
    }

    /// The folder name `{kind}` expands to when the caller gives no translated names.
    pub fn english_label(self) -> &'static str {
        match self {
            Self::Image => "Images",
            Self::Video => "Videos",
            Self::Audio => "Audio",
            Self::Document => "Documents",
            Self::Archive => "Archives",
            Self::Program => "Programs",
            Self::Other => "Other",
        }
    }
}

/// Do all the conditions have to hold, or any one of them?
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Join {
    /// Every condition must match.
    #[default]
    All,
    /// One matching condition is enough.
    Any,
}

/// How a [`Condition::Name`] compares the file name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NameOp {
    /// The name contains the text.
    Contains,
    /// The name starts with the text.
    StartsWith,
    /// The name ends with the text.
    EndsWith,
    /// `*` any run, `?` one character; several patterns may be separated by `;`.
    Wildcard,
}

/// "More than" / "less than" for sizes and ages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Cmp {
    /// Strictly greater than the limit.
    Greater,
    /// Strictly less than the limit.
    Less,
}

/// Which timestamp [`Condition::Age`] looks at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TimeField {
    /// Last modified time.
    Modified,
    /// Creation time.
    Created,
}

/// One test a file has to pass for a rule to match it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Condition {
    /// On the whole file name, case-insensitive (Turkish i / ı / İ / I are one letter here).
    Name {
        /// How to compare.
        op: NameOp,
        /// Text (or wildcard patterns) to look for.
        text: String,
    },
    /// Extensions without the dot ("jpg", "png").
    Extension {
        /// Extensions; a leading dot or `*.` is accepted and ignored.
        list: Vec<String>,
    },
    /// File kinds, as decided by the caller's classifier.
    Kind {
        /// Kinds that match.
        kinds: Vec<FileKind>,
    },
    /// Size in bytes.
    Size {
        /// Which way to compare.
        cmp: Cmp,
        /// Limit in bytes.
        bytes: u64,
    },
    /// The time field is more / less than `days` days ago.
    Age {
        /// Modified or created time.
        field: TimeField,
        /// Which way to compare.
        cmp: Cmp,
        /// Limit in days.
        days: u32,
    },
}

/// What a rule does with a file it matches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    /// Into this folder (a relative one is taken from the watched folder).
    MoveTo {
        /// Destination folder.
        folder: PathBuf,
    },
    /// Into a folder built from a template: `Pictures\{year}\{month}`.
    MoveToTemplate {
        /// Folder path template with `{name}` `{ext}` `{kind}` `{year}` `{month}` `{day}`.
        template: String,
    },
    /// A new file name from a template: `{year}-{month}-{day} {name}.{ext}`.
    Rename {
        /// File name template (no path separators).
        template: String,
    },
    /// To the Recycle Bin (never a permanent delete).
    Recycle,
}

/// One organizer rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rule {
    /// Stable inside the rules file; the rule's name may change.
    pub id: u32,
    /// Display name.
    pub name: String,
    /// Disabled rules are skipped by [`crate::organize::plan::plan`].
    pub enabled: bool,
    /// The folder the rule watches.
    pub folder: PathBuf,
    /// Also the files in the folders below `folder` (off by default).
    pub subfolders: bool,
    /// Whether all conditions or any one must match.
    pub join: Join,
    /// Tests a file has to pass; empty means every file matches.
    pub conditions: Vec<Condition>,
    /// What happens to a matched file.
    pub action: Action,
    /// Run by itself when files arrive (off by default; needs the master switch too).
    pub auto: bool,
}

impl Default for Rule {
    fn default() -> Self {
        Self {
            id: 0,
            name: String::new(),
            enabled: true,
            folder: PathBuf::new(),
            subfolders: false,
            join: Join::All,
            conditions: Vec::new(),
            action: Action::Recycle,
            auto: false,
        }
    }
}

/// What a file looks like to the rules. The caller collects these (one `stat` per file); the
/// engine never touches the disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFact {
    /// Full path of the file.
    pub path: PathBuf,
    /// The last component of `path`.
    pub name: String,
    /// Size in bytes.
    pub size: u64,
    /// Unix milliseconds; 0 = unknown.
    pub modified_ms: i64,
    /// Unix milliseconds; 0 = unknown.
    pub created_ms: i64,
    /// File kind from the extension.
    pub kind: FileKind,
    /// Hidden or system: never touched.
    pub hidden: bool,
    /// For a shortcut (.lnk): the folder or file it points to. A shortcut to a rule's own
    /// destination stays where it is.
    pub link_target: Option<PathBuf>,
}

impl FileFact {
    /// A visible file fact without a link target.
    pub fn new(
        path: impl Into<PathBuf>,
        size: u64,
        modified_ms: i64,
        created_ms: i64,
        kind: FileKind,
    ) -> Self {
        let path = path.into();
        let name = path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        Self {
            path,
            name,
            size,
            modified_ms,
            created_ms,
            kind,
            hidden: false,
            link_target: None,
        }
    }
}

/// Whether `p` is an absolute path on Windows: `/x`, `C:\x`, `C:/x` or a UNC `\\server\share\x`.
/// Unlike [`Path::is_absolute`] this does not depend on the OS the test runs on.
pub fn is_absolute(p: &Path) -> bool {
    if p.is_absolute() {
        return true;
    }
    let s = p.to_string_lossy();
    let b = s.as_bytes();
    if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')
    {
        return true;
    }
    s.starts_with(r"\\") || s.starts_with("//")
}

/// Fold a string for case-insensitive comparison; Turkish i / ı / İ / I are one letter.
pub fn fold_case(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'İ' | 'I' | 'ı' | 'i' => 'i',
            c => c.to_lowercase().next().unwrap_or(c),
        })
        .collect()
}

/// Does `hay` contain `needle`, ignoring case (see [`fold_case`])?
pub fn contains_ignore_case(hay: &str, needle: &str) -> bool {
    fold_case(hay).contains(&fold_case(needle))
}

/// Does `name` match any `;`-separated wildcard pattern in `text`?
pub fn matches_patterns(text: &str, name: &str) -> bool {
    text.split(';')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .any(|p| Wildcard::new(p).is_match(name))
}

/// The extension of a file name without the dot ("" for none); `.gitignore` and `name.` have
/// none, as in the folder listing.
pub fn ext_of(name: &str) -> &str {
    match name.rfind('.') {
        Some(i) if i > 0 && i + 1 < name.len() => &name[i + 1..],
        _ => "",
    }
}

/// The name without its extension.
pub fn stem_of(name: &str) -> &str {
    match name.rfind('.') {
        Some(i) if i > 0 && i + 1 < name.len() => &name[..i],
        _ => name,
    }
}

/// One entry of an extension list as typed: "JPG", ".jpg", "*.jpg" all mean "jpg".
pub fn clean_ext(raw: &str) -> String {
    fold_case(raw.trim().trim_start_matches('*').trim_start_matches('.'))
}

/// An extension list typed in one box: `"jpg, png; .gif"` -> `["jpg", "png", "gif"]`.
pub fn parse_ext_list(text: &str) -> Vec<String> {
    text.split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .map(clean_ext)
        .filter(|e| !e.is_empty())
        .collect()
}

impl Condition {
    /// Is the condition left empty (nothing to match against)? Such a condition never matches.
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Name { text, .. } => text.trim().is_empty(),
            Self::Extension { list } => list.iter().all(|e| clean_ext(e).is_empty()),
            Self::Kind { kinds } => kinds.is_empty(),
            Self::Size { .. } | Self::Age { .. } => false,
        }
    }

    /// Does `f` pass this condition at time `now_ms` (Unix milliseconds)?
    pub fn matches(&self, f: &FileFact, now_ms: i64) -> bool {
        if self.is_empty() {
            return false;
        }
        match self {
            Self::Name { op, text } => {
                let text = text.trim();
                match op {
                    NameOp::Contains => contains_ignore_case(&f.name, text),
                    NameOp::StartsWith => fold_case(&f.name).starts_with(&fold_case(text)),
                    NameOp::EndsWith => fold_case(&f.name).ends_with(&fold_case(text)),
                    NameOp::Wildcard => matches_patterns(text, &f.name),
                }
            }
            Self::Extension { list } => {
                let ext = fold_case(ext_of(&f.name));
                !ext.is_empty() && list.iter().any(|e| clean_ext(e) == ext)
            }
            Self::Kind { kinds } => kinds.contains(&f.kind),
            Self::Size { cmp, bytes } => match cmp {
                Cmp::Greater => f.size > *bytes,
                Cmp::Less => f.size < *bytes,
            },
            Self::Age { field, cmp, days } => {
                let t = match field {
                    TimeField::Modified => f.modified_ms,
                    TimeField::Created => f.created_ms,
                };
                // Only 0 is unknown: a negative time is a real date before 1970.
                if t == 0 {
                    return false;
                }
                let age = now_ms - t;
                let limit = i64::from(*days) * DAY_MS;
                match cmp {
                    Cmp::Greater => age > limit,
                    Cmp::Less => age < limit,
                }
            }
        }
    }
}

/// Why a rule cannot be used as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleProblem {
    /// The rule has no name.
    NoName,
    /// The watched folder is not an absolute path.
    FolderNotAbsolute,
    /// The condition (0-based) has nothing to compare with.
    EmptyCondition(usize),
    /// The action has no destination / template.
    NoDestination,
    /// A template names a variable that does not exist.
    UnknownVariable(String),
    /// A template contains `..`, forbidden characters or bad braces.
    BadTemplate,
    /// A rename template is a file name: no folders in it.
    RenameNeedsName,
    /// "To the Recycle Bin" for every file of a folder is never what anyone means.
    RecycleNeedsCondition,
}

impl std::fmt::Display for RuleProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoName => f.write_str("give the rule a name"),
            Self::FolderNotAbsolute => f.write_str("choose a folder to watch"),
            Self::EmptyCondition(_) => {
                f.write_str("a condition is empty: type a value or remove the condition")
            }
            Self::NoDestination => f.write_str("set a destination"),
            Self::UnknownVariable(v) => write!(f, "unknown variable: {v}"),
            Self::BadTemplate => {
                f.write_str("the template is invalid: forbidden character, bad braces or \"..\"")
            }
            Self::RenameNeedsName => {
                f.write_str("the new name template must be a file name: no path separators")
            }
            Self::RecycleNeedsCondition => {
                f.write_str("add at least one condition to send files to the Recycle Bin")
            }
        }
    }
}

impl std::error::Error for RuleProblem {}

/// Characters a file name cannot hold become `_` (values that go into a template).
pub fn clean_value(s: &str) -> String {
    s.chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || (c as u32) < 32
            {
                '_'
            } else {
                c
            }
        })
        .collect()
}

/// Windows drops trailing dots and spaces from a name; so do we, before checking it.
pub fn trim_name(s: &str) -> &str {
    s.trim_end_matches(['.', ' '])
}

/// Checks a template without a file: every variable known, no stray braces, and what comes
/// out is a valid file name (`path == false`) or folder path (`path == true`).
pub fn check_template(template: &str, path: bool) -> Result<(), RuleProblem> {
    let mut unknown: Option<String> = None;
    let out = rename::expand_template(template, |tok| {
        if TEMPLATE_VARS.contains(&tok) {
            Some("x".to_string())
        } else {
            unknown.get_or_insert_with(|| tok.to_string());
            None
        }
    });
    if let Some(u) = unknown {
        return Err(RuleProblem::UnknownVariable(u));
    }
    if out.contains('{') || out.contains('}') || out.trim().is_empty() {
        return Err(RuleProblem::BadTemplate);
    }
    if !path {
        if out.contains(['\\', '/']) {
            return Err(RuleProblem::RenameNeedsName);
        }
        return rename::validate(trim_name(&out)).map_err(|_err| RuleProblem::BadTemplate);
    }
    for c in Path::new(&out).components() {
        match c {
            Component::ParentDir => return Err(RuleProblem::BadTemplate),
            Component::Normal(n) => {
                let n = n.to_string_lossy();
                if rename::validate(trim_name(&n)).is_err() {
                    return Err(RuleProblem::BadTemplate);
                }
            }
            _ => {}
        }
    }
    Ok(())
}

impl Rule {
    /// All conditions (or any, see `join`); a rule without conditions matches every file.
    pub fn matches(&self, f: &FileFact, now_ms: i64) -> bool {
        if self.conditions.is_empty() {
            return true;
        }
        match self.join {
            Join::All => self.conditions.iter().all(|c| c.matches(f, now_ms)),
            Join::Any => self.conditions.iter().any(|c| c.matches(f, now_ms)),
        }
    }

    /// A rule with an "older than N days" condition cannot run by itself: it is the folder
    /// watcher that would judge it, and a file that has just arrived (unpacked from a zip,
    /// copied from another drive, moved in) keeps its old dates, so the rule would take files
    /// the user has only just put there. Such a rule runs by hand only.
    pub fn needs_manual_run(&self) -> bool {
        self.conditions.iter().any(|c| {
            matches!(
                c,
                Condition::Age {
                    cmp: Cmp::Greater,
                    ..
                }
            )
        })
    }

    /// Checks the rule is complete and safe to run as written.
    pub fn validate(&self) -> Result<(), RuleProblem> {
        if self.name.trim().is_empty() {
            return Err(RuleProblem::NoName);
        }
        if !is_absolute(&self.folder) {
            return Err(RuleProblem::FolderNotAbsolute);
        }
        if let Some(i) = self.conditions.iter().position(Condition::is_empty) {
            return Err(RuleProblem::EmptyCondition(i));
        }
        match &self.action {
            Action::MoveTo { folder } => {
                if folder.as_os_str().is_empty() {
                    return Err(RuleProblem::NoDestination);
                }
                if folder
                    .components()
                    .any(|c| matches!(c, Component::ParentDir))
                {
                    return Err(RuleProblem::BadTemplate);
                }
            }
            Action::MoveToTemplate { template } => {
                if template.trim().is_empty() {
                    return Err(RuleProblem::NoDestination);
                }
                check_template(template, true)?;
            }
            Action::Rename { template } => {
                if template.trim().is_empty() {
                    return Err(RuleProblem::NoDestination);
                }
                check_template(template, false)?;
            }
            Action::Recycle => {
                if self.conditions.is_empty() {
                    return Err(RuleProblem::RecycleNeedsCondition);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fact(name: &str) -> FileFact {
        FileFact::new(
            PathBuf::from("/watched").join(name),
            1000,
            0,
            0,
            FileKind::Other,
        )
    }
    fn name(op: NameOp, text: &str) -> Condition {
        Condition::Name {
            op,
            text: text.into(),
        }
    }

    #[test]
    fn age_rules_that_look_back_do_not_run_by_themselves() {
        let age = |cmp| Condition::Age {
            field: TimeField::Modified,
            cmp,
            days: 30,
        };
        let mut r = Rule {
            conditions: vec![age(Cmp::Greater)],
            ..Rule::default()
        };
        assert!(r.needs_manual_run());
        r.conditions = vec![age(Cmp::Less)];
        assert!(
            !r.needs_manual_run(),
            "files that are new are what a watcher sees"
        );
        r.conditions = vec![name(NameOp::Contains, "x"), age(Cmp::Greater)];
        assert!(r.needs_manual_run());
        r.conditions = vec![];
        assert!(!r.needs_manual_run());
    }

    #[test]
    fn extension_helpers() {
        assert_eq!(ext_of("a.JPG"), "JPG");
        assert_eq!(ext_of(".gitignore"), "");
        assert_eq!(ext_of("trailing."), "");
        assert_eq!(ext_of("a.tar.gz"), "gz");
        assert_eq!(stem_of("a.tar.gz"), "a.tar");
        assert_eq!(stem_of(".gitignore"), ".gitignore");
        assert_eq!(
            parse_ext_list("JPG, .png;*.gif  webp"),
            ["jpg", "png", "gif", "webp"]
        );
    }

    #[test]
    fn name_conditions_are_case_blind() {
        assert!(name(NameOp::Contains, "istanbul").matches(&fact("İSTANBUL gezi.txt"), 0));
        assert!(name(NameOp::Contains, "ILIK").matches(&fact("ılık hava.txt"), 0));
        assert!(name(NameOp::Contains, "ılık").matches(&fact("ILIK.txt"), 0));
        assert!(name(NameOp::StartsWith, "ımg").matches(&fact("IMG_001.jpg"), 0));
        assert!(name(NameOp::StartsWith, "IMG").matches(&fact("img_001.jpg"), 0));
        assert!(!name(NameOp::StartsWith, "001").matches(&fact("img_001.jpg"), 0));
        assert!(name(NameOp::EndsWith, ".JPG").matches(&fact("a.jpg"), 0));
        assert!(name(NameOp::Wildcard, "rapor-??.pdf").matches(&fact("RAPOR-01.pdf"), 0));
        assert!(name(NameOp::Wildcard, "*.bak;*.old").matches(&fact("x.OLD"), 0));
        assert!(!name(NameOp::Wildcard, "*.bak").matches(&fact("x.baks"), 0));
    }

    #[test]
    fn empty_conditions_never_match() {
        assert!(!name(NameOp::Contains, "  ").matches(&fact("a"), 0));
        assert!(!Condition::Extension { list: vec![] }.matches(&fact("a.txt"), 0));
        assert!(
            !Condition::Extension {
                list: vec![String::new(), " . ".into()]
            }
            .matches(&fact("a.txt"), 0)
        );
        assert!(!Condition::Kind { kinds: vec![] }.matches(&fact("a"), 0));
    }

    #[test]
    fn extension_condition() {
        let c = Condition::Extension {
            list: vec!["jpg".into(), ".PNG".into()],
        };
        assert!(c.matches(&fact("a.JPG"), 0));
        assert!(c.matches(&fact("a.png"), 0));
        assert!(!c.matches(&fact("a.gif"), 0));
        // no extension: never "one of"
        assert!(!c.matches(&fact("jpg"), 0));
        assert!(!c.matches(&fact(".jpg"), 0));
    }

    #[test]
    fn size_condition() {
        let mut f = fact("a.bin");
        f.size = 5_000_000;
        let gt = |bytes| Condition::Size {
            cmp: Cmp::Greater,
            bytes,
        };
        let lt = |bytes| Condition::Size {
            cmp: Cmp::Less,
            bytes,
        };
        assert!(gt(4_000_000).matches(&f, 0));
        assert!(!gt(5_000_000).matches(&f, 0));
        assert!(lt(5_000_001).matches(&f, 0));
        assert!(!lt(5_000_000).matches(&f, 0));
    }

    #[test]
    fn age_condition() {
        let mut f = fact("a.bin");
        f.modified_ms = 1_000_000_000_000;
        f.created_ms = 1_000_000_000_000 + 20 * DAY_MS;
        let now = 1_000_000_000_000 + 40 * DAY_MS;
        let m = |cmp, days| Condition::Age {
            field: TimeField::Modified,
            cmp,
            days,
        };
        let c = |cmp, days| Condition::Age {
            field: TimeField::Created,
            cmp,
            days,
        };
        // modified 40 days ago, created 20
        assert!(m(Cmp::Greater, 30).matches(&f, now));
        assert!(!m(Cmp::Less, 30).matches(&f, now));
        assert!(c(Cmp::Less, 30).matches(&f, now));
        assert!(!c(Cmp::Greater, 30).matches(&f, now));
        // exactly on the limit is neither more nor less
        assert!(!m(Cmp::Greater, 40).matches(&f, now));
        assert!(!m(Cmp::Less, 40).matches(&f, now));
        // unknown time: no answer is a "no"
        f.modified_ms = 0;
        assert!(!m(Cmp::Greater, 1).matches(&f, now));
        assert!(!m(Cmp::Less, 1).matches(&f, now));
        // before 1970 is a real date
        f.modified_ms = -143_467_200_000;
        assert!(m(Cmp::Greater, 30).matches(&f, now));
        assert!(!m(Cmp::Less, 30).matches(&f, now));
    }

    #[test]
    fn all_and_any() {
        let mut r = Rule {
            conditions: vec![
                name(NameOp::Contains, "rapor"),
                Condition::Extension {
                    list: vec!["pdf".into()],
                },
            ],
            ..Rule::default()
        };
        assert!(r.matches(&fact("rapor.pdf"), 0));
        assert!(!r.matches(&fact("rapor.docx"), 0));
        r.join = Join::Any;
        assert!(r.matches(&fact("rapor.docx"), 0));
        assert!(r.matches(&fact("x.pdf"), 0));
        assert!(!r.matches(&fact("x.txt"), 0));
        r.conditions.clear();
        assert!(r.matches(&fact("x.txt"), 0));
    }

    #[test]
    fn templates_are_checked() {
        assert!(check_template("/home/ali/Pictures/{year}/{month}", true).is_ok());
        assert!(check_template("Arşiv/{kind}", true).is_ok());
        assert_eq!(
            check_template("/x/{yıl}", true),
            Err(RuleProblem::UnknownVariable("yıl".into()))
        );
        assert_eq!(
            check_template("/x/../y", true),
            Err(RuleProblem::BadTemplate)
        );
        assert_eq!(
            check_template("/x/a|b", true),
            Err(RuleProblem::BadTemplate)
        );
        // a brace that never closes
        assert_eq!(
            check_template("/x/{year", true),
            Err(RuleProblem::BadTemplate)
        );
        assert_eq!(
            check_template("/x/con", true),
            Err(RuleProblem::BadTemplate)
        );
        assert_eq!(check_template("{year}-{name}.{ext}", false), Ok(()));
        assert_eq!(
            check_template(r"a\{name}", false),
            Err(RuleProblem::RenameNeedsName)
        );
        assert_eq!(
            check_template("a/{name}", false),
            Err(RuleProblem::RenameNeedsName)
        );
        assert_eq!(check_template("", false), Err(RuleProblem::BadTemplate));
        assert_eq!(check_template("   ", false), Err(RuleProblem::BadTemplate));
        assert_eq!(check_template("nul", false), Err(RuleProblem::BadTemplate));
        // a trailing dot comes from an empty {ext}: fine, it is trimmed
        assert_eq!(check_template("{name}.{ext}", false), Ok(()));
    }

    #[test]
    fn rules_are_validated() {
        let ok = Rule {
            name: "Resimler".into(),
            folder: PathBuf::from("/home/ali/Downloads"),
            conditions: vec![Condition::Extension {
                list: vec!["jpg".into()],
            }],
            action: Action::MoveTo {
                folder: PathBuf::from("/home/ali/Pictures"),
            },
            ..Rule::default()
        };
        assert_eq!(ok.validate(), Ok(()));
        let mut r = ok.clone();
        r.name = "  ".into();
        assert_eq!(r.validate(), Err(RuleProblem::NoName));
        let mut r = ok.clone();
        r.folder = PathBuf::from("Downloads");
        assert_eq!(r.validate(), Err(RuleProblem::FolderNotAbsolute));
        let mut r = ok;
        r.conditions.push(Condition::Kind { kinds: vec![] });
        assert_eq!(r.validate(), Err(RuleProblem::EmptyCondition(1)));
    }

    #[test]
    fn actions_are_validated() {
        let ok = Rule {
            name: "Resimler".into(),
            folder: PathBuf::from("/home/ali/Downloads"),
            conditions: vec![Condition::Extension {
                list: vec!["jpg".into()],
            }],
            action: Action::MoveTo {
                folder: PathBuf::from("/home/ali/Pictures"),
            },
            ..Rule::default()
        };
        let mut r = ok.clone();
        r.action = Action::Recycle;
        r.conditions.clear();
        assert_eq!(r.validate(), Err(RuleProblem::RecycleNeedsCondition));
        let mut r = ok.clone();
        r.action = Action::MoveTo {
            folder: PathBuf::new(),
        };
        assert_eq!(r.validate(), Err(RuleProblem::NoDestination));
        let mut r = ok;
        r.action = Action::Rename {
            template: "{foo}".into(),
        };
        assert_eq!(
            r.validate(),
            Err(RuleProblem::UnknownVariable("foo".into()))
        );
    }

    #[test]
    fn rule_round_trips_through_json() {
        let r = Rule {
            id: 7,
            name: "PDF".into(),
            folder: PathBuf::from("/home/ali/Downloads"),
            conditions: vec![Condition::Extension {
                list: vec!["pdf".into()],
            }],
            action: Action::MoveToTemplate {
                template: "Docs/{year}".into(),
            },
            ..Rule::default()
        };
        let json = serde_json::to_string(&r).expect("serialize");
        let back: Rule = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, r);
    }
}
