//! Rules + file facts -> a plan. Pure: nothing here reads or writes a file. Whether a name
//! exists is asked through `PlanContext::exists`, so the tests can answer from a set.
//! Ported from RustyFiles `rf-core/organize/plan.rs` (MIT).
//!
//! What a plan guarantees:
//! * the first enabled rule that matches a file decides what happens to it;
//! * nothing is ever overwritten: a name that is taken (on disk, or by an earlier step of the
//!   same plan) gets " (2)", " (3)" ... before the extension;
//! * a file that already is where the rule wants it makes no step;
//! * a rule whose result would be matched by a rule of the same folder again (a loop) makes no
//!   steps at all and is reported in [`Plan::loops`].

use crate::fast::Set as HashSet;
use std::path::{Component, Path, PathBuf};

use super::rule::{
    Action, FileFact, FileKind, Rule, RuleProblem, clean_value, ext_of, is_absolute, stem_of,
    trim_name,
};
use super::safety::{ProtectedPaths, Refusal, is_inside, is_partial_download, norm};
use crate::bulk_rename as rename;

/// The longest path the organizer makes, in UTF-16 units: Windows' extended-length maximum
/// (32 767, the terminating NUL included) less that NUL and the eight units of the longest
/// extended-length prefix the move engine adds.
pub const MAX_PATH_UNITS: usize = 32_767 - 8 - 1;
/// The longest file name NTFS takes (UTF-16 units).
pub const MAX_NAME_UNITS: usize = 255;
/// How far the numbering of a name goes before the file is given up.
const MAX_CLASH: u32 = 9999;

/// Where a step sends the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dest {
    /// To this full path (a different folder, a different name, or both).
    Move(PathBuf),
    /// To the Recycle Bin.
    Recycle,
}

/// One move the runner has to do, with what the file looked like when it was planned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// The file to move.
    pub source: PathBuf,
    /// Where it goes.
    pub dest: Dest,
    /// Id of the rule that produced the step.
    pub rule_id: u32,
    /// Name of the rule that produced the step.
    pub rule_name: String,
    /// The folder the rule watches: the source must be inside it when the step runs.
    pub root: PathBuf,
    /// Whether the rule also covers subfolders of `root`.
    pub subfolders: bool,
    /// What the file looked like when it was planned. The runner leaves a file alone when it is
    /// not the same any more (a preview can stay open for minutes; something else may have been
    /// written to that name since).
    pub size: u64,
    /// Modified time in Unix milliseconds when it was planned.
    pub modified_ms: i64,
}

/// Why a matched file got no step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    /// The name the template makes is not a valid Windows name (reserved name, empty...).
    InvalidName,
    /// The destination path is longer than Windows accepts.
    PathTooLong,
    /// The destination uses the file's date and the file has none.
    NoDate,
    /// Thousands of files already have the name.
    TooManyClashes,
    /// The rule sends files into a place that is kept free of them (Windows, Program Files,
    /// AppData, the app's own folders).
    ProtectedDest,
}

impl std::fmt::Display for SkipReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::InvalidName => "the template does not make a valid Windows name",
            Self::PathTooLong => "the new path is too long",
            Self::NoDate => "the file's date is unknown",
            Self::TooManyClashes => "too many files already have this name",
            Self::ProtectedDest => {
                "the destination folder is protected (Windows, Program Files, AppData or the app's own folder)"
            }
        })
    }
}

impl std::error::Error for SkipReason {}

/// A matched file that was skipped, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    /// The file that was left where it is.
    pub source: PathBuf,
    /// Id of the rule that matched it.
    pub rule_id: u32,
    /// Name of the rule that matched it.
    pub rule_name: String,
    /// Why it was skipped.
    pub reason: SkipReason,
}

/// Why an enabled rule was left out of the run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unusable {
    /// The rule does not validate.
    Problem(RuleProblem),
    /// The watched folder is protected.
    Refused(Refusal),
}

/// Everything a run of the rules would do.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// Moves to run, in order.
    pub steps: Vec<Step>,
    /// Matched files that could not be placed, with the reason.
    pub skipped: Vec<Skipped>,
    /// Rules (id, name) whose result a rule of the same folder would match again: no steps.
    pub loops: Vec<(u32, String)>,
    /// Enabled rules that cannot be used (id, name, why).
    pub unusable: Vec<(u32, String, Unusable)>,
    /// Matched files that already are where the rule wants them.
    pub in_place: usize,
    /// Files left alone without a word: hidden or system, partial downloads, the app's own
    /// files, shortcuts to a destination.
    pub ignored: usize,
}

/// Inputs of [`plan`] that are not rules or files.
pub struct PlanContext<'a> {
    /// Current time, Unix milliseconds (for `Age` conditions and `{today}`-like checks).
    pub now_ms: i64,
    /// The offset from UTC the dates of `{year}` `{month}` `{day}` are taken in; `None` = the
    /// computer's time zone at that moment.
    pub offset_secs: Option<i32>,
    /// Kind from a lower-case extension (to judge the result of a rename).
    pub classify: fn(&str) -> FileKind,
    /// What `{kind}` expands to, by [`FileKind::index`].
    pub kind_labels: [String; 7],
    /// Does a file or folder with this path exist?
    pub exists: &'a dyn Fn(&Path) -> bool,
    /// Places that are never touched or written to.
    pub protected: &'a ProtectedPaths,
}

impl<'a> PlanContext<'a> {
    /// A context with English kind labels, UTC dates (`offset_secs = None` uses the system zone).
    pub fn new(
        now_ms: i64,
        classify: fn(&str) -> FileKind,
        exists: &'a dyn Fn(&Path) -> bool,
        protected: &'a ProtectedPaths,
    ) -> Self {
        Self {
            now_ms,
            offset_secs: None,
            classify,
            kind_labels: FileKind::ALL.map(|k| k.english_label().to_string()),
            exists,
            protected,
        }
    }
}

fn units(s: &str) -> usize {
    s.encode_utf16().count()
}

fn truncate_units(s: &str, budget: usize) -> &str {
    let mut used = 0;
    for (i, c) in s.char_indices() {
        used += c.len_utf16();
        if used > budget {
            return &s[..i];
        }
    }
    s
}

/// `name` with " (n)" before the extension, shortened to fit a file name if it has to:
/// `foto.jpg`, 2 -> `foto (2).jpg`.
pub fn numbered_name(name: &str, n: u32) -> String {
    let (stem, ext) = (stem_of(name), ext_of(name));
    let suffix = format!(" ({n})");
    let ext_part = if ext.is_empty() {
        String::new()
    } else {
        format!(".{ext}")
    };
    let budget = MAX_NAME_UNITS.saturating_sub(units(&suffix) + units(&ext_part));
    let stem = trim_name(truncate_units(stem, budget));
    format!("{stem}{suffix}{ext_part}")
}

/// The date parts of `ms` in the wanted time zone.
fn ymd(ms: i64, offset: Option<i32>) -> Option<(i32, u32, u32)> {
    let ts = jiff::Timestamp::from_millisecond(ms).ok()?;
    let tz = match offset {
        Some(secs) => jiff::tz::TimeZone::fixed(jiff::tz::Offset::from_seconds(secs).ok()?),
        None => jiff::tz::TimeZone::system(),
    };
    let z = ts.to_zoned(tz);
    Some((
        i32::from(z.year()),
        u32::try_from(z.month()).ok()?,
        u32::try_from(z.day()).ok()?,
    ))
}

struct Vars<'a> {
    stem: &'a str,
    ext: &'a str,
    kind: &'a str,
    ymd: Option<(i32, u32, u32)>,
}

impl Vars<'_> {
    fn get(&self, tok: &str) -> Option<String> {
        match tok {
            "name" => Some(clean_value(self.stem)),
            "ext" => Some(clean_value(self.ext)),
            "kind" => Some(clean_value(self.kind)),
            "year" => self.ymd.map(|(y, _, _)| format!("{y:04}")),
            "month" => self.ymd.map(|(_, m, _)| format!("{m:02}")),
            "day" => self.ymd.map(|(_, _, d)| format!("{d:02}")),
            _ => None,
        }
    }
}

fn uses_date(template: &str) -> bool {
    let mut used = false;
    rename::expand_template(template, |tok| {
        used |= matches!(tok, "year" | "month" | "day");
        None
    });
    used
}

fn vars_for<'a>(
    f: &'a FileFact,
    ctx: &'a PlanContext,
    template: &str,
) -> Result<Vars<'a>, SkipReason> {
    // Only 0 is unknown: a negative time is a real date before 1970.
    let t = if f.modified_ms != 0 {
        f.modified_ms
    } else {
        f.created_ms
    };
    let date = if t != 0 {
        ymd(t, ctx.offset_secs)
    } else {
        None
    };
    if date.is_none() && uses_date(template) {
        return Err(SkipReason::NoDate);
    }
    Ok(Vars {
        stem: stem_of(&f.name),
        ext: ext_of(&f.name),
        kind: &ctx.kind_labels[f.kind.index()],
        ymd: date,
    })
}

fn absolute(folder: &Path, base: &Path) -> PathBuf {
    if is_absolute(folder) {
        folder.to_path_buf()
    } else {
        base.join(folder)
    }
}

/// The folder a template makes for a file: every part is expanded and checked on its own, so
/// nothing a file name holds can add a folder level.
fn expand_dir(
    template: &str,
    rule: &Rule,
    f: &FileFact,
    ctx: &PlanContext,
) -> Result<PathBuf, SkipReason> {
    let vars = vars_for(f, ctx, template)?;
    let mut out = PathBuf::new();
    for c in Path::new(template).components() {
        match c {
            Component::Normal(n) => {
                let seg = rename::expand_template(&n.to_string_lossy(), |t| vars.get(t));
                let seg = trim_name(&seg);
                if rename::validate(seg).is_err() {
                    return Err(SkipReason::InvalidName);
                }
                out.push(seg);
            }
            Component::ParentDir => return Err(SkipReason::InvalidName),
            other => out.push(other.as_os_str()),
        }
    }
    Ok(absolute(&out, &rule.folder))
}

fn expand_name(template: &str, f: &FileFact, ctx: &PlanContext) -> Result<String, SkipReason> {
    let vars = vars_for(f, ctx, template)?;
    let name = rename::expand_template(template, |t| vars.get(t));
    let name = trim_name(&name);
    if rename::validate(name).is_err() || units(name) > MAX_NAME_UNITS {
        return Err(SkipReason::InvalidName);
    }
    Ok(name.to_string())
}

/// Where the rule wants the file, before any name is made unique.
fn wanted(rule: &Rule, f: &FileFact, ctx: &PlanContext) -> Result<Dest, SkipReason> {
    match &rule.action {
        Action::Recycle => Ok(Dest::Recycle),
        Action::MoveTo { folder } => Ok(Dest::Move(absolute(folder, &rule.folder).join(&f.name))),
        Action::MoveToTemplate { template } => Ok(Dest::Move(
            expand_dir(template, rule, f, ctx)?.join(&f.name),
        )),
        Action::Rename { template } => Ok(Dest::Move(
            f.path.with_file_name(expand_name(template, f, ctx)?),
        )),
    }
}

/// Where `rule` would put this file (or what it would call it), without looking at the
/// conditions, at names that exist or at loops: the live example of the rule editor.
pub fn preview_dest(rule: &Rule, f: &FileFact, ctx: &PlanContext) -> Result<Dest, SkipReason> {
    let d = wanted(rule, f, ctx)?;
    if let Dest::Move(p) = &d
        && units(&p.to_string_lossy()) > MAX_PATH_UNITS
    {
        return Err(SkipReason::PathTooLong);
    }
    Ok(d)
}

/// The folder a rule moves files into, as far as it is fixed (the part of a template before the
/// first variable). Shortcuts to it are left alone.
fn dest_root(rule: &Rule) -> Option<PathBuf> {
    match &rule.action {
        Action::MoveTo { folder } => Some(absolute(folder, &rule.folder)),
        Action::MoveToTemplate { template } => {
            let mut out = PathBuf::new();
            for c in Path::new(template).components() {
                if matches!(c, Component::Normal(n) if n.to_string_lossy().contains('{')) {
                    break;
                }
                out.push(c.as_os_str());
            }
            (!out.as_os_str().is_empty()).then(|| absolute(&out, &rule.folder))
        }
        Action::Rename { .. } | Action::Recycle => None,
    }
}

struct Usable {
    idx: usize,
    root: String,
}

struct Cand {
    fact: usize,
    rule: usize,
    dest: Result<Dest, SkipReason>,
}

/// Does `rule` see this file: it lies in the rule's folder (or below it, with subfolders on)?
fn covers(u: &Usable, rule: &Rule, parent: &str) -> bool {
    parent == u.root || (rule.subfolders && is_inside(parent, &u.root))
}

/// Enabled rules that validate and watch a folder that is allowed.
fn usable_rules(rules: &[Rule], ctx: &PlanContext, out: &mut Plan) -> Vec<Usable> {
    let mut usable: Vec<Usable> = Vec::new();
    for (idx, r) in rules.iter().enumerate() {
        if !r.enabled {
            continue;
        }
        if let Err(p) = r.validate() {
            out.unusable
                .push((r.id, r.name.clone(), Unusable::Problem(p)));
        } else if let Some(why) = ctx.protected.refuse(&r.folder, r.subfolders) {
            out.unusable
                .push((r.id, r.name.clone(), Unusable::Refused(why)));
        } else {
            usable.push(Usable {
                idx,
                root: norm(&r.folder),
            });
        }
    }
    usable
}

/// 1. Which rule takes which file, and where it wants it.
fn collect_candidates(
    rules: &[Rule],
    facts: &[FileFact],
    ctx: &PlanContext,
    usable: &[Usable],
    out: &mut Plan,
) -> Vec<Cand> {
    let mut cands: Vec<Cand> = Vec::new();
    for (fi, f) in facts.iter().enumerate() {
        if f.hidden || is_partial_download(&f.name) || ctx.protected.is_app_file(&f.path) {
            out.ignored += 1;
            continue;
        }
        let parent = f.path.parent().map_or_else(String::new, norm);
        let Some(u) = usable
            .iter()
            .find(|u| covers(u, &rules[u.idx], &parent) && rules[u.idx].matches(f, ctx.now_ms))
        else {
            continue;
        };
        let rule = &rules[u.idx];
        if let (Some(target), Some(root)) = (&f.link_target, dest_root(rule))
            && is_inside(&norm(target), &norm(&root))
        {
            out.ignored += 1;
            continue;
        }
        cands.push(Cand {
            fact: fi,
            rule: u.idx,
            dest: wanted(rule, f, ctx),
        });
    }
    cands
}

/// 2. Loops: would a rule of the same folder take the result again?
fn find_loops(
    rules: &[Rule],
    facts: &[FileFact],
    ctx: &PlanContext,
    usable: &[Usable],
    cands: &[Cand],
) -> HashSet<usize> {
    let mut looping: HashSet<usize> = HashSet::default();
    for c in cands {
        let (rule, f) = (&rules[c.rule], &facts[c.fact]);
        let Ok(Dest::Move(dest)) = &c.dest else {
            continue;
        };
        if norm(dest) == norm(&f.path) {
            continue;
        }
        let root = norm(&rule.folder);
        let dest_dir = dest.parent().map_or_else(String::new, norm);
        if !is_inside(&dest_dir, &root) {
            continue;
        }
        let mut result = f.clone();
        result.path.clone_from(dest);
        result.name = dest
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        result.kind = (ctx.classify)(&ext_of(&result.name).to_lowercase());
        let again = usable.iter().filter(|x| x.root == root).any(|x| {
            let xr = &rules[x.idx];
            (xr.subfolders || dest_dir == root) && xr.matches(&result, ctx.now_ms)
        });
        if again {
            looping.insert(c.rule);
        }
    }
    looping
}

/// 3. Names that are free, in the order of the facts.
fn assign_steps(
    rules: &[Rule],
    facts: &[FileFact],
    ctx: &PlanContext,
    cands: &[Cand],
    looping: &HashSet<usize>,
    out: &mut Plan,
) {
    let mut taken: HashSet<String> = HashSet::default();
    for c in cands {
        if looping.contains(&c.rule) {
            continue;
        }
        let (rule, f) = (&rules[c.rule], &facts[c.fact]);
        let step = |dest: Dest| Step {
            source: f.path.clone(),
            dest,
            rule_id: rule.id,
            rule_name: rule.name.clone(),
            root: rule.folder.clone(),
            subfolders: rule.subfolders,
            size: f.size,
            modified_ms: f.modified_ms,
        };
        let skip = |reason: SkipReason| Skipped {
            source: f.path.clone(),
            rule_id: rule.id,
            rule_name: rule.name.clone(),
            reason,
        };
        let dest = match &c.dest {
            Ok(d) => d.clone(),
            Err(reason) => {
                out.skipped.push(skip(*reason));
                continue;
            }
        };
        let base = match dest {
            Dest::Recycle => {
                out.steps.push(step(Dest::Recycle));
                continue;
            }
            Dest::Move(p) => p,
        };
        if norm(&base) == norm(&f.path) {
            out.in_place += 1;
            continue;
        }
        let dir = base.parent().map_or_else(PathBuf::new, Path::to_path_buf);
        if ctx.protected.refuse_dest(&dir).is_some() {
            out.skipped.push(skip(SkipReason::ProtectedDest));
            continue;
        }
        let Some((dest, ok)) = unique_dest(&base, &taken, ctx) else {
            out.skipped.push(skip(SkipReason::InvalidName));
            continue;
        };
        if !ok {
            out.skipped.push(skip(SkipReason::TooManyClashes));
            continue;
        }
        if units(&dest.to_string_lossy()) > MAX_PATH_UNITS {
            out.skipped.push(skip(SkipReason::PathTooLong));
            continue;
        }
        taken.insert(norm(&dest));
        out.steps.push(step(Dest::Move(dest)));
    }
}

/// The first free name for `base`: the name itself, or `name (2)`, `name (3)` ... before the
/// extension. `None` when `base` has no file name at all.
fn unique_dest(base: &Path, taken: &HashSet<String>, ctx: &PlanContext) -> Option<(PathBuf, bool)> {
    let dir = base.parent().map_or_else(PathBuf::new, Path::to_path_buf);
    let name = base.file_name()?.to_string_lossy().into_owned();
    let mut dest = base.to_path_buf();
    let mut n = 1u32;
    loop {
        if !taken.contains(&norm(&dest)) && !(ctx.exists)(&dest) {
            return Some((dest, true));
        }
        n += 1;
        if n > MAX_CLASH {
            return Some((dest, false));
        }
        dest = dir.join(numbered_name(&name, n));
    }
}

/// Plans one run: see the module docs for what the result guarantees.
pub fn plan(rules: &[Rule], facts: &[FileFact], ctx: &PlanContext) -> Plan {
    let mut out = Plan::default();
    let usable = usable_rules(rules, ctx, &mut out);
    let cands = collect_candidates(rules, facts, ctx, &usable, &mut out);
    let looping = find_loops(rules, facts, ctx, &usable, &cands);
    let mut looping_sorted: Vec<usize> = looping.iter().copied().collect();
    looping_sorted.sort_unstable();
    for i in looping_sorted {
        out.loops.push((rules[i].id, rules[i].name.clone()));
    }
    assign_steps(rules, facts, ctx, &cands, &looping, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organize::rule::{Cmp, Condition, DAY_MS, NameOp, TimeField};

    const DL: &str = "/home/ali/Downloads";
    const PICS: &str = "/home/ali/Pictures";

    fn classify(ext: &str) -> FileKind {
        match ext {
            "jpg" | "jpeg" | "png" => FileKind::Image,
            "mp4" | "mkv" => FileKind::Video,
            "pdf" | "docx" | "txt" => FileKind::Document,
            "zip" => FileKind::Archive,
            _ => FileKind::Other,
        }
    }

    fn prot() -> ProtectedPaths {
        ProtectedPaths {
            windows: Some(PathBuf::from(r"C:\Windows")),
            program_files: vec![PathBuf::from(r"C:\Program Files")],
            user_profile: Some(PathBuf::from(r"C:\Users\Ali")),
            app_data: vec![PathBuf::from(r"C:\Users\Ali\AppData")],
            app_dirs: vec![PathBuf::from(r"C:\Users\Ali\AppData\Roaming\qw")],
            app_files: vec![
                PathBuf::from(r"C:\Users\Ali\Downloads\qw.exe"),
                PathBuf::from("/home/ali/Downloads/qw.exe"),
            ],
        }
    }

    /// 2024-03-07 23:30 UTC.
    const T0: i64 = 1_709_854_200_000;

    fn file(dir: &str, name: &str) -> FileFact {
        FileFact::new(
            PathBuf::from(dir).join(name),
            1000,
            T0,
            T0,
            classify(&ext_of(name).to_lowercase()),
        )
    }

    fn rule(id: u32, name: &str, conditions: Vec<Condition>, action: Action) -> Rule {
        Rule {
            id,
            name: name.into(),
            folder: PathBuf::from(DL),
            conditions,
            action,
            ..Rule::default()
        }
    }

    fn ext(list: &[&str]) -> Condition {
        Condition::Extension {
            list: list.iter().map(ToString::to_string).collect(),
        }
    }

    fn run_with(
        rules: &[Rule],
        facts: &[FileFact],
        existing: &[&str],
        offset: Option<i32>,
    ) -> Plan {
        let existing: HashSet<String> = existing.iter().map(|p| norm(Path::new(p))).collect();
        let exists = move |p: &Path| existing.contains(&norm(p));
        let protected = prot();
        let mut ctx = PlanContext::new(T0 + 40 * DAY_MS, classify, &exists, &protected);
        ctx.offset_secs = offset.or(Some(0));
        plan(rules, facts, &ctx)
    }

    fn run(rules: &[Rule], facts: &[FileFact], existing: &[&str]) -> Plan {
        run_with(rules, facts, existing, None)
    }

    fn moved(p: &Plan) -> Vec<(String, String)> {
        p.steps
            .iter()
            .map(|s| {
                (
                    s.source.to_string_lossy().into_owned(),
                    match &s.dest {
                        Dest::Move(d) => d.to_string_lossy().into_owned(),
                        Dest::Recycle => "<bin>".into(),
                    },
                )
            })
            .collect()
    }

    fn to_pics() -> Action {
        Action::MoveTo {
            folder: PathBuf::from(PICS),
        }
    }

    #[test]
    fn first_matching_enabled_rule_wins() {
        let mut off = rule(
            1,
            "off",
            vec![ext(&["jpg"])],
            Action::MoveTo {
                folder: PathBuf::from("/mnt/x"),
            },
        );
        off.enabled = false;
        let rules = [
            off,
            rule(2, "pictures", vec![ext(&["jpg", "png"])], to_pics()),
            rule(
                3,
                "everything",
                vec![],
                Action::MoveTo {
                    folder: PathBuf::from("/mnt/all"),
                },
            ),
        ];
        let p = run(&rules, &[file(DL, "a.JPG"), file(DL, "b.txt")], &[]);
        assert_eq!(
            moved(&p),
            [
                (format!("{DL}/a.JPG"), format!("{PICS}/a.JPG")),
                (format!("{DL}/b.txt"), "/mnt/all/b.txt".to_string()),
            ]
        );
        assert_eq!(p.steps[0].rule_id, 2);
        assert_eq!(p.steps[1].rule_name, "everything");
    }

    #[test]
    fn a_relative_destination_is_taken_from_the_watched_folder() {
        let r = rule(
            1,
            "r",
            vec![ext(&["pdf"])],
            Action::MoveTo {
                folder: PathBuf::from("Docs"),
            },
        );
        let p = run(&[r], &[file(DL, "a.pdf")], &[]);
        assert_eq!(
            moved(&p),
            [(format!("{DL}/a.pdf"), format!("{DL}/Docs/a.pdf"))]
        );
    }

    #[test]
    fn templates_use_the_modified_date_in_the_chosen_time_zone() {
        let r = rule(
            1,
            "r",
            vec![ext(&["jpg"])],
            Action::MoveToTemplate {
                template: format!("{PICS}/{{year}}/{{month}}/{{day}}"),
            },
        );
        // 23:30 UTC on the 7th is 02:30 on the 8th at UTC+3
        let p = run_with(std::slice::from_ref(&r), &[file(DL, "a.jpg")], &[], Some(0));
        assert_eq!(
            moved(&p),
            [(format!("{DL}/a.jpg"), format!("{PICS}/2024/03/07/a.jpg"))]
        );
        let p = run_with(&[r], &[file(DL, "a.jpg")], &[], Some(3 * 3600));
        assert_eq!(
            moved(&p),
            [(format!("{DL}/a.jpg"), format!("{PICS}/2024/03/08/a.jpg"))]
        );
    }

    #[test]
    fn template_kind_name_and_ext() {
        let mut r = rule(
            1,
            "r",
            vec![],
            Action::MoveToTemplate {
                template: "/mnt/archive/{kind}/{ext}/{name}".into(),
            },
        );
        r.conditions = vec![ext(&["jpg", "pdf"])];
        let p = run(&[r], &[file(DL, "tatil.jpg"), file(DL, "rapor.pdf")], &[]);
        assert_eq!(
            moved(&p),
            [
                (
                    format!("{DL}/tatil.jpg"),
                    "/mnt/archive/Images/jpg/tatil/tatil.jpg".to_string()
                ),
                (
                    format!("{DL}/rapor.pdf"),
                    "/mnt/archive/Documents/pdf/rapor/rapor.pdf".to_string()
                ),
            ]
        );
        // translated kind names come from the context
        let existing: HashSet<String> = HashSet::default();
        let exists = move |p: &Path| existing.contains(&norm(p));
        let protected = prot();
        let mut ctx = PlanContext::new(0, classify, &exists, &protected);
        ctx.offset_secs = Some(0);
        ctx.kind_labels[FileKind::Image.index()] = "Resimler".into();
        let r = rule(
            1,
            "r",
            vec![],
            Action::MoveToTemplate {
                template: "/mnt/{kind}".into(),
            },
        );
        let p = plan(&[r], &[file(DL, "a.jpg")], &ctx);
        assert_eq!(
            moved(&p),
            [(format!("{DL}/a.jpg"), "/mnt/Resimler/a.jpg".to_string())]
        );
    }

    #[test]
    fn rename_by_template() {
        // (the new name must fall out of the rule's reach, or it is a loop: see below)
        let starts = |s: &str| Condition::Name {
            op: NameOp::StartsWith,
            text: s.into(),
        };
        let r = rule(
            1,
            "r",
            vec![starts("tatil")],
            Action::Rename {
                template: "{year}-{month}-{day} {name}.{ext}".into(),
            },
        );
        let p = run(&[r], &[file(DL, "tatil.JPG")], &[]);
        assert_eq!(
            moved(&p),
            [(
                format!("{DL}/tatil.JPG"),
                format!("{DL}/2024-03-07 tatil.JPG")
            )]
        );
        // a file in a subfolder is renamed where it is
        let mut r = rule(
            1,
            "r",
            vec![starts("a")],
            Action::Rename {
                template: "{year}-{name}.{ext}".into(),
            },
        );
        r.subfolders = true;
        let sub = format!("{DL}/trip");
        let p = run(&[r], &[file(&sub, "a.jpg")], &[]);
        assert_eq!(
            moved(&p),
            [(format!("{sub}/a.jpg"), format!("{sub}/2024-a.jpg"))]
        );
    }

    #[test]
    fn recycle_is_a_step_without_a_name() {
        let r = rule(
            1,
            "old",
            vec![Condition::Age {
                field: TimeField::Modified,
                cmp: Cmp::Greater,
                days: 30,
            }],
            Action::Recycle,
        );
        let p = run(&[r], &[file(DL, "a.tmpl")], &[]);
        assert_eq!(p.steps.len(), 1);
        assert_eq!(p.steps[0].dest, Dest::Recycle);
    }

    #[test]
    fn recycle_without_conditions_is_unusable() {
        let r = rule(9, "bin all", vec![], Action::Recycle);
        let p = run(&[r], &[file(DL, "a.txt")], &[]);
        assert!(p.steps.is_empty());
        assert_eq!(
            p.unusable,
            [(
                9,
                "bin all".to_string(),
                Unusable::Problem(RuleProblem::RecycleNeedsCondition)
            )]
        );
    }

    #[test]
    fn names_are_made_unique_against_the_disk_and_the_plan() {
        let mut r = rule(1, "r", vec![ext(&["jpg"])], to_pics());
        r.subfolders = true;
        let facts = [
            file(DL, "a.jpg"),
            file(&format!("{DL}/old"), "a.jpg"),
            file(DL, "b.jpg"),
            file(&format!("{DL}/old"), "b.jpg"),
            file(DL, "c.jpg"),
        ];
        let existing = [
            format!("{PICS}/a.jpg"),
            format!("{PICS}/a (2).jpg"),
            format!("{PICS}/c (2).jpg"),
        ];
        let existing: Vec<&str> = existing.iter().map(String::as_str).collect();
        let p = run(&[r], &facts, &existing);
        let dest: Vec<String> = moved(&p).into_iter().map(|(_, d)| d).collect();
        assert_eq!(
            dest,
            [
                format!("{PICS}/a (3).jpg"),
                format!("{PICS}/a (4).jpg"),
                format!("{PICS}/b.jpg"),
                format!("{PICS}/b (2).jpg"),
                format!("{PICS}/c.jpg"),
            ]
        );
    }

    #[test]
    fn extensionless_and_dotted_names_are_numbered_sensibly() {
        assert_eq!(numbered_name("foto.jpg", 2), "foto (2).jpg");
        assert_eq!(numbered_name("LICENSE", 3), "LICENSE (3)");
        assert_eq!(numbered_name("a.tar.gz", 2), "a.tar (2).gz");
        assert_eq!(numbered_name(".gitignore", 2), ".gitignore (2)");
        assert_eq!(numbered_name("İlk Ödev.docx", 12), "İlk Ödev (12).docx");
    }

    #[test]
    fn a_file_already_in_place_makes_no_step() {
        let r = rule(
            1,
            "r",
            vec![ext(&["jpg"])],
            Action::MoveTo {
                folder: PathBuf::from(DL),
            },
        );
        let p = run(&[r], &[file(DL, "a.jpg")], &[]);
        assert!(p.steps.is_empty() && p.skipped.is_empty());
        assert_eq!(p.in_place, 1);
        // same place spelled differently
        let r = rule(
            1,
            "r",
            vec![ext(&["jpg"])],
            Action::MoveTo {
                folder: PathBuf::from("/HOME/ALI/downloads/"),
            },
        );
        let p = run(&[r], &[file(DL, "a.jpg")], &[]);
        assert!(p.steps.is_empty());
        assert_eq!(p.in_place, 1);
    }

    #[test]
    fn hidden_partial_and_app_files_are_ignored() {
        let r = rule(1, "r", vec![], to_pics());
        let mut hidden = file(DL, "hidden.jpg");
        hidden.hidden = true;
        let facts = [
            hidden,
            file(DL, "partial.crdownload"),
            file(DL, "~$lock.docx"),
            file(DL, "qw.exe"),
            file(DL, "ok.jpg"),
        ];
        let p = run(&[r], &facts, &[]);
        assert_eq!(p.ignored, 4);
        assert_eq!(
            moved(&p),
            [(format!("{DL}/ok.jpg"), format!("{PICS}/ok.jpg"))]
        );
    }

    #[test]
    fn shortcut_to_the_destination_is_left_alone() {
        let r = rule(1, "r", vec![ext(&["lnk"])], to_pics());
        let mut to_pics_lnk = file(DL, "pics.lnk");
        to_pics_lnk.link_target = Some(PathBuf::from(PICS));
        let mut elsewhere = file(DL, "other.lnk");
        elsewhere.link_target = Some(PathBuf::from("/home/ali/Desktop"));
        let p = run(&[r], &[to_pics_lnk, elsewhere], &[]);
        assert_eq!(p.ignored, 1);
        assert_eq!(
            moved(&p),
            [(format!("{DL}/other.lnk"), format!("{PICS}/other.lnk"))]
        );
    }

    #[test]
    fn looping_rule_makes_no_steps_and_is_reported() {
        // "a*" files are renamed to "b..." and the same rule matches "b*" again
        let r = rule(
            1,
            "loop",
            vec![Condition::Name {
                op: NameOp::Wildcard,
                text: "*.txt".into(),
            }],
            Action::Rename {
                template: "{name}-x.{ext}".into(),
            },
        );
        let p = run(std::slice::from_ref(&r), &[file(DL, "a.txt")], &[]);
        assert!(p.steps.is_empty());
        assert_eq!(p.loops, [(1, "loop".to_string())]);
        // a rule that pushes files out of its own folder is fine
        let out = rule(2, "out", vec![ext(&["txt"])], to_pics());
        let p = run(&[out], &[file(DL, "a.txt")], &[]);
        assert!(p.loops.is_empty());
        assert_eq!(p.steps.len(), 1);
    }

    #[test]
    fn protected_destination_is_skipped() {
        let r = rule(
            1,
            "r",
            vec![ext(&["jpg"])],
            Action::MoveTo {
                folder: PathBuf::from(r"C:\Windows\Temp"),
            },
        );
        // a destination under C:\\Windows is refused even when the watched folder is elsewhere
        let p = run(&[r], &[file(DL, "a.jpg")], &[]);
        assert!(p.steps.is_empty());
        assert_eq!(p.skipped.len(), 1);
        assert_eq!(p.skipped[0].reason, SkipReason::ProtectedDest);
        let mut r = rule(
            2,
            "bad",
            vec![ext(&["jpg"])],
            Action::MoveTo {
                folder: PathBuf::from(r"C:\Windows\Temp"),
            },
        );
        r.folder = PathBuf::from(r"C:\Windows");
        let p = run(&[r], &[file(DL, "a.jpg")], &[]);
        assert!(p.steps.is_empty());
        assert_eq!(p.unusable.len(), 1);
        assert!(matches!(p.unusable[0].2, Unusable::Refused(_)));
    }

    #[test]
    fn protected_watched_folder_makes_the_rule_unusable() {
        let mut r = rule(1, "r", vec![], to_pics());
        r.folder = PathBuf::from(r"C:\Program Files\App");
        let p = run(&[r], &[file(DL, "a.jpg")], &[]);
        assert!(p.steps.is_empty());
        assert_eq!(
            p.unusable,
            [(1, "r".to_string(), Unusable::Refused(Refusal::ProgramFiles))]
        );
    }

    #[test]
    fn template_without_a_date_skips_undated_files() {
        let r = rule(
            1,
            "r",
            vec![],
            Action::MoveToTemplate {
                template: format!("{PICS}/{{year}}"),
            },
        );
        let mut undated = file(DL, "a.jpg");
        undated.modified_ms = 0;
        undated.created_ms = 0;
        let p = run(&[r], &[undated], &[]);
        assert!(p.steps.is_empty());
        assert_eq!(p.skipped.len(), 1);
        assert_eq!(p.skipped[0].reason, SkipReason::NoDate);
    }

    #[test]
    fn preview_dest_shows_where_a_rule_would_put_a_file() {
        let r = rule(
            1,
            "r",
            vec![],
            Action::MoveToTemplate {
                template: format!("{PICS}/{{year}}/{{kind}}"),
            },
        );
        let existing: HashSet<String> = HashSet::default();
        let exists = move |p: &Path| existing.contains(&norm(p));
        let protected = prot();
        let ctx = PlanContext::new(0, classify, &exists, &protected);
        let d = preview_dest(&r, &file(DL, "a.jpg"), &ctx).expect("preview");
        assert_eq!(
            d,
            Dest::Move(PathBuf::from(format!("{PICS}/2024/Images/a.jpg")))
        );
    }
}
