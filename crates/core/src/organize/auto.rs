//! Rules that run by themselves: which folders need a watcher, what changed in each and is waiting
//! to be planned, and which destinations a recent automatic run produced (so a chain of rules
//! cannot go round in circles).
//!
//! The folder watcher, the timer, the background planning task and the status center stay in the
//! app. Ported from RustyFiles `rf-app/src/organizer/auto.rs` (MIT), keeping the pure scheduling
//! decisions.

#![forbid(unsafe_code)]

use crate::fast::{Map as HashMap, Set as HashSet};
use std::collections::{BTreeSet, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::organize::rule::Rule;
use crate::organize::safety::{ProtectedPaths, norm};
use crate::organize::store::RulesFile;

/// Changes must pause this long before the rules look at the files.
pub const SETTLE: Duration = Duration::from_secs(3);
/// A file that was in use or too new is looked at again after this, up to [`ATTEMPTS`] times.
pub const RETRY_AFTER: Duration = Duration::from_secs(12);
/// How many times a file that was in use is retried before giving up.
pub const ATTEMPTS: u8 = 20;
/// What a capped run left is looked at again after this.
pub const CONTINUE_AFTER: Duration = Duration::from_secs(2);
/// Files a run made are left alone by the watcher for this long (a chain of rules cannot go round
/// in circles).
pub const PRODUCED_FOR: Duration = Duration::from_secs(600);

/// One folder to watch: its normalized path (the key), the path, and whether the tree below is
/// watched too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Want {
    /// Normalised folder key, unique per watched folder.
    pub key: String,
    /// The folder itself.
    pub folder: PathBuf,
    /// Whether subfolders are watched too.
    pub tree: bool,
}

/// The rules that run by themselves: enabled, `auto` set and not looking back in time.
pub fn automatic_rules(file: &RulesFile) -> Vec<&Rule> {
    file.rules
        .iter()
        .filter(|r| r.enabled && r.auto && !r.needs_manual_run())
        .collect()
}

/// [`wanted_and_missing`] without the missing ones.
pub fn wanted(
    file: &RulesFile,
    protected: &ProtectedPaths,
    folder_exists: &dyn Fn(&std::path::Path) -> bool,
) -> Vec<Want> {
    wanted_and_missing(file, protected, folder_exists).0
}

/// The folders to watch, and the automatic rules (id, name) whose folder is not there (renamed, a
/// drive that is not plugged in): they cannot be watched and the person should hear that.
pub fn wanted_and_missing(
    file: &RulesFile,
    protected: &ProtectedPaths,
    folder_exists: &dyn Fn(&std::path::Path) -> bool,
) -> (Vec<Want>, Vec<(u32, String)>) {
    if !file.auto_enabled {
        return (Vec::new(), Vec::new());
    }
    let mut out: Vec<Want> = Vec::new();
    let mut missing: Vec<(u32, String)> = Vec::new();
    // (a rule that looks back in time cannot run by itself: see `Rule::needs_manual_run`)
    for r in file
        .rules
        .iter()
        .filter(|r| r.enabled && r.auto && !r.needs_manual_run())
    {
        if r.validate().is_err() || protected.refuse(&r.folder, r.subfolders).is_some() {
            continue;
        }
        if !folder_exists(&r.folder) {
            missing.push((r.id, r.name.clone()));
            continue;
        }
        let key = norm(&r.folder);
        match out.iter_mut().find(|w| w.key == key) {
            Some(w) => w.tree |= r.subfolders,
            None => out.push(Want {
                key,
                folder: r.folder.clone(),
                tree: r.subfolders,
            }),
        }
    }
    out.sort_by(|a, b| a.key.cmp(&b.key));
    (out, missing)
}

/// One change message from a watcher or a retry: the watched folder's key, the changed paths and
/// whether the whole folder must be scanned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Msg {
    /// Normalised folder key ([`Want::key`]).
    pub key: String,
    /// Changed paths inside the folder; ignored when `rescan` is set.
    pub paths: Vec<PathBuf>,
    /// Scan the whole watched folder (or tree) instead of only `paths`.
    pub rescan: bool,
    /// Retry attempt number, 0 for the first look.
    pub attempt: u8,
}

/// What waits to be looked at in one folder.
#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    /// Paths that changed and wait to be planned.
    pub paths: BTreeSet<PathBuf>,
    /// The whole folder waits for a scan.
    pub rescan: bool,
    /// Highest retry attempt among the merged messages.
    pub attempt: u8,
}

impl Pending {
    /// Merges a message into what already waits: paths accumulate, rescan sticks and the attempt
    /// number is the highest seen.
    pub fn merge(&mut self, m: Msg) {
        self.rescan |= m.rescan;
        self.paths.extend(m.paths);
        self.attempt = self.attempt.max(m.attempt);
    }

    /// Whether nothing waits in this folder.
    pub fn is_empty(&self) -> bool {
        !self.rescan && self.paths.is_empty()
    }
}

/// Destinations recently produced by automatic runs, by normalised path, oldest first.
#[derive(Debug, Default, Clone)]
pub struct Produced {
    entries: VecDeque<(Instant, String)>,
}

impl Produced {
    /// An empty log.
    pub fn new() -> Self {
        Self::default()
    }

    /// Forgets entries older than [`PRODUCED_FOR`] relative to `now`.
    pub fn prune(&mut self, now: Instant) {
        self.entries
            .retain(|(at, _)| now.saturating_duration_since(*at) < PRODUCED_FOR);
    }

    /// Remembers that an automatic run moved something into `dest` at `now`, after pruning.
    pub fn remember(&mut self, dest: &str, now: Instant) {
        self.prune(now);
        self.entries.push_back((now, dest.to_string()));
    }

    /// The destinations still inside [`PRODUCED_FOR`] at `now`: what the planner is told to leave
    /// alone.
    pub fn skip_set(&mut self, now: Instant) -> HashSet<String> {
        self.prune(now);
        self.entries.iter().map(|(_, d)| d.clone()).collect()
    }

    /// How many destinations are currently remembered.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether nothing is remembered.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// The state of one folder's waiting work in a map keyed by [`Want::key`]: merges messages and
/// drops buckets of folders that are no longer watched.
#[derive(Debug, Default, Clone)]
pub struct Pendings {
    map: HashMap<String, Pending>,
}

impl Pendings {
    /// An empty set of buckets.
    pub fn new() -> Self {
        Self::default()
    }

    /// Merges `msg` into its folder's bucket, making one when needed.
    pub fn push(&mut self, msg: Msg) {
        if let Some(bucket) = self.map.get_mut(&msg.key) {
            bucket.merge(msg);
        } else {
            let mut bucket = Pending::default();
            let key = msg.key.clone();
            bucket.merge(msg);
            self.map.insert(key, bucket);
        }
    }

    /// Takes the waiting work of `key`, if any and if it is not empty.
    pub fn take(&mut self, key: &str) -> Option<Pending> {
        let bucket = self.map.remove(key)?;
        (!bucket.is_empty()).then_some(bucket)
    }

    /// Drops buckets of folders that are no longer watched.
    pub fn retain_watched(&mut self, wants: &[Want]) {
        self.map.retain(|k, _| wants.iter().any(|w| &w.key == k));
    }

    /// Whether a folder has work waiting.
    pub fn has(&self, key: &str) -> bool {
        self.map.get(key).is_some_and(|p| !p.is_empty())
    }

    /// How many buckets exist.
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// Whether no bucket exists.
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    use crate::organize::rule::{Action, Cmp, Condition, Rule, TimeField};
    use crate::organize::safety::ProtectedPaths;
    use crate::organize::store::RulesFile;

    use super::{
        Msg, PRODUCED_FOR, Pending, Pendings, Produced, automatic_rules, wanted, wanted_and_missing,
    };

    fn rule(id: u32, folder: &str, auto: bool, sub: bool) -> Rule {
        Rule {
            id,
            name: format!("r{id}"),
            folder: PathBuf::from(folder),
            subfolders: sub,
            auto,
            conditions: vec![Condition::Extension {
                list: vec!["jpg".into()],
            }],
            action: Action::MoveTo {
                folder: PathBuf::from(r"D:\Resimler"),
            },
            ..Rule::default()
        }
    }

    fn file(auto_enabled: bool, rules: Vec<Rule>) -> RulesFile {
        let mut f = RulesFile {
            auto_enabled,
            ..RulesFile::default()
        };
        for r in rules {
            f.add(r);
        }
        f
    }

    fn prot() -> ProtectedPaths {
        ProtectedPaths {
            user_profile: Some(PathBuf::from(r"C:\Users\Ali")),
            windows: Some(PathBuf::from(r"C:\Windows")),
            ..ProtectedPaths::default()
        }
    }

    #[test]
    fn nothing_is_wanted_unless_the_master_switch_and_an_automatic_rule_say_so() {
        let yes = |_: &std::path::Path| true;
        let rules = vec![rule(1, r"C:\Users\Ali\Downloads", true, false)];
        assert!(
            wanted(&file(false, rules.clone()), &prot(), &yes).is_empty(),
            "master switch off"
        );
        assert_eq!(wanted(&file(true, rules), &prot(), &yes).len(), 1);
        assert!(
            wanted(
                &file(true, vec![rule(1, r"C:\Users\Ali\Downloads", false, false)]),
                &prot(),
                &yes
            )
            .is_empty(),
            "no rule runs by itself"
        );
        assert!(wanted(&file(true, vec![]), &prot(), &yes).is_empty());
        let mut off = rule(1, r"C:\Users\Ali\Downloads", true, false);
        off.enabled = false;
        assert!(
            wanted(&file(true, vec![off]), &prot(), &yes).is_empty(),
            "a switched-off rule does not watch"
        );
    }

    #[test]
    fn rules_that_cannot_work_do_not_watch() {
        let yes = |_: &std::path::Path| true;
        let f = file(
            true,
            vec![
                rule(1, r"C:\", true, false),
                rule(2, r"C:\Windows\Temp", true, false),
                rule(3, r"C:\Users\Ali", true, false),
                rule(4, "Downloads", true, false),
                rule(5, r"C:\Users\Ali\Desktop", true, false),
            ],
        );
        let w = wanted(&f, &prot(), &yes);
        assert_eq!(
            w.iter()
                .map(|w| w.folder.to_string_lossy().into_owned())
                .collect::<Vec<_>>(),
            [r"C:\Users\Ali\Desktop"]
        );
        // a folder that is not there cannot be watched
        let no = |_: &std::path::Path| false;
        assert!(wanted(&f, &prot(), &no).is_empty());
        // an invalid rule (no destination)
        let mut bad = rule(1, r"C:\Users\Ali\Downloads", true, false);
        bad.action = Action::MoveTo {
            folder: PathBuf::new(),
        };
        assert!(wanted(&file(true, vec![bad]), &prot(), &yes).is_empty());
    }

    #[test]
    fn one_watcher_per_folder_and_a_tree_when_any_rule_wants_subfolders() {
        let yes = |_: &std::path::Path| true;
        let f = file(
            true,
            vec![
                rule(1, r"C:\Users\Ali\Downloads", true, false),
                rule(2, r"c:\users\ali\downloads\", true, true),
                rule(3, r"D:\Gelen", true, false),
                rule(4, r"D:\Gelen", false, true),
            ],
        );
        let w = wanted(&f, &prot(), &yes);
        assert_eq!(w.len(), 2);
        assert_eq!(
            w.iter()
                .map(|w| (w.key.as_str(), w.tree))
                .collect::<Vec<_>>(),
            [(r"c:\users\ali\downloads", true), (r"d:\gelen", false)]
        );
    }

    #[test]
    fn a_rule_that_looks_back_in_time_never_watches() {
        let yes = |_: &std::path::Path| true;
        let age = |cmp| Condition::Age {
            field: TimeField::Modified,
            cmp,
            days: 30,
        };
        let mut old = rule(1, r"C:\Users\Ali\Downloads", true, false);
        old.conditions = vec![age(Cmp::Greater)];
        // files unpacked or copied in keep their old dates: the watcher must not take them for old files
        assert!(wanted(&file(true, vec![old.clone()]), &prot(), &yes).is_empty());
        let mut fresh = old;
        fresh.conditions = vec![age(Cmp::Less)];
        assert_eq!(wanted(&file(true, vec![fresh]), &prot(), &yes).len(), 1);
    }

    #[test]
    fn a_folder_that_is_gone_is_reported_not_silently_dropped() {
        let no = |_: &std::path::Path| false;
        let f = file(
            true,
            vec![
                rule(7, r"E:\Gelen", true, false),
                rule(8, r"C:\Windows\Temp", true, false),
            ],
        );
        let (wants, missing) = wanted_and_missing(&f, &prot(), &no);
        assert!(wants.is_empty());
        // (the protected folder is refused for its own reason, not reported as missing)
        assert_eq!(missing, [(f.rules[0].id, "r7".to_string())]);
        // the master switch off: nothing is said either
        let off = file(false, vec![rule(7, r"E:\Gelen", true, false)]);
        assert_eq!(wanted_and_missing(&off, &prot(), &no), (vec![], vec![]));
    }

    #[test]
    fn pending_files_are_merged() {
        let mut p = Pending::default();
        assert!(p.is_empty());
        p.merge(Msg {
            key: "k".into(),
            paths: vec![PathBuf::from("a"), PathBuf::from("b")],
            rescan: false,
            attempt: 2,
        });
        p.merge(Msg {
            key: "k".into(),
            paths: vec![PathBuf::from("b"), PathBuf::from("c")],
            rescan: false,
            attempt: 0,
        });
        assert_eq!(p.paths.len(), 3);
        assert_eq!(p.attempt, 2);
        assert!(!p.rescan);
        p.merge(Msg {
            key: "k".into(),
            paths: vec![],
            rescan: true,
            attempt: 0,
        });
        assert!(p.rescan && !p.is_empty());
    }

    #[test]
    fn pending_buckets_take_work_and_drop_unwatched_folders() {
        let mut ps = Pendings::new();
        assert!(ps.is_empty());
        ps.push(Msg {
            key: "k".into(),
            paths: vec![PathBuf::from("a")],
            rescan: false,
            attempt: 0,
        });
        assert!(ps.has("k"));
        let taken = ps.take("k").unwrap();
        assert_eq!(taken.paths.len(), 1);
        assert!(!ps.has("k"));
        assert!(ps.take("k").is_none());
        ps.push(Msg {
            key: "gone".into(),
            paths: vec![PathBuf::from("b")],
            rescan: false,
            attempt: 0,
        });
        ps.retain_watched(&[]);
        assert!(ps.is_empty());
    }

    #[test]
    fn produced_destinations_are_skipped_only_while_fresh() {
        let mut p = Produced::new();
        let base = Instant::now();
        assert!(p.is_empty());
        p.remember(r"d:\sorted", base);
        assert_eq!(
            p.skip_set(base),
            [r"d:\sorted".to_string()].into_iter().collect()
        );
        p.remember(r"d:\other", base + Duration::from_secs(5));
        assert_eq!(p.len(), 2);
        let later = base + PRODUCED_FOR + Duration::from_secs(6);
        assert!(p.skip_set(later).is_empty());
        assert_eq!(p.len(), 0);
        p.remember(r"d:\again", later);
        assert_eq!(p.len(), 1);
    }

    #[test]
    fn automatic_rules_list_only_enabled_automatic_ones_that_can_run_by_themselves() {
        let a = rule(1, r"C:\A", true, false);
        let b = rule(2, r"C:\B", false, false);
        let mut c = rule(3, r"C:\C", true, false);
        c.enabled = false;
        let mut d = rule(4, r"C:\D", true, false);
        d.conditions = vec![Condition::Age {
            field: TimeField::Modified,
            cmp: Cmp::Greater,
            days: 30,
        }];
        let f = file(true, vec![a.clone(), b, c, d]);
        let listed = automatic_rules(&f);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, a.id);
    }
}
