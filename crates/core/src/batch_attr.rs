//! Batch edits of file timestamps and Windows file attributes: compute a preview first, then
//! apply. Pure logic; the platform layer turns [`AttrChange`] into `SetFileAttributesW` /
//! `SetFileTime` calls, and [`AttrFlags::to_bits`] / [`AttrFlags::from_bits`] give the exact
//! `FILE_ATTRIBUTE_*` bits Windows uses.

use std::io;
use std::path::{Path, PathBuf};

use crate::organize::rule::ext_of;

/// A file timestamp that can be edited.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimeField {
    /// Creation time.
    Created,
    /// Last write time.
    Modified,
    /// Last access time.
    Accessed,
}

/// What to write into a timestamp.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeValue {
    /// Keep the current value.
    Keep,
    /// A fixed instant, Unix milliseconds.
    Fixed(i64),
    /// Read the time from the file name (`IMG_20240102_123456`, `2024-01-02 12.34.56`, a 10-digit
    /// Unix time in seconds, ...). Files without a date in the name are skipped.
    FromName,
    /// Take the current value of another field of the same file.
    CopyFrom(TimeField),
}

/// One timestamp edit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeEdit {
    /// The field to write.
    pub field: TimeField,
    /// Where the new value comes from.
    pub value: TimeValue,
}

/// A Windows file attribute bit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AttrFlag {
    /// `FILE_ATTRIBUTE_READONLY`.
    ReadOnly,
    /// `FILE_ATTRIBUTE_HIDDEN`.
    Hidden,
    /// `FILE_ATTRIBUTE_SYSTEM`.
    System,
    /// `FILE_ATTRIBUTE_ARCHIVE`.
    Archive,
}

impl AttrFlag {
    /// The `FILE_ATTRIBUTE_*` bit value.
    pub fn bit(self) -> u32 {
        match self {
            Self::ReadOnly => 0x1,
            Self::Hidden => 0x2,
            Self::System => 0x4,
            Self::Archive => 0x20,
        }
    }

    /// Display name: "read-only", "hidden", "system", "archive".
    pub fn name(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::Hidden => "hidden",
            Self::System => "system",
            Self::Archive => "archive",
        }
    }
}

/// What to do with one attribute bit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttrAction {
    /// Switch the bit on.
    Set,
    /// Switch the bit off.
    Clear,
    /// Flip the bit.
    Toggle,
}

/// One attribute edit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AttrEdit {
    /// The bit to edit.
    pub flag: AttrFlag,
    /// What to do with it.
    pub action: AttrAction,
}

/// Everything the batch edit should do to every matched file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AttrSpec {
    /// Timestamp edits; fields not listed stay as they are.
    pub times: Vec<TimeEdit>,
    /// Attribute edits; bits not listed stay as they are.
    pub attrs: Vec<AttrEdit>,
    /// Only touch files with one of these extensions (without dot, lower-case); empty = all.
    pub extensions: Vec<String>,
}

impl AttrSpec {
    /// Whether the spec has anything to write.
    pub fn is_empty(&self) -> bool {
        let times = self
            .times
            .iter()
            .all(|t| matches!(t.value, TimeValue::Keep));
        times && self.attrs.is_empty()
    }
}

/// The four `FILE_ATTRIBUTE_*` bits the panel edits.
#[expect(
    clippy::struct_excessive_bools,
    reason = "one field per Windows attribute bit"
)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AttrFlags {
    /// Read-only bit.
    pub read_only: bool,
    /// Hidden bit.
    pub hidden: bool,
    /// System bit.
    pub system: bool,
    /// Archive bit.
    pub archive: bool,
}

impl AttrFlags {
    /// The bits as the `u32` Windows uses (`GetFileAttributesW` / `SetFileAttributesW`).
    pub fn to_bits(self) -> u32 {
        let mut bits = 0;
        if self.read_only {
            bits |= AttrFlag::ReadOnly.bit();
        }
        if self.hidden {
            bits |= AttrFlag::Hidden.bit();
        }
        if self.system {
            bits |= AttrFlag::System.bit();
        }
        if self.archive {
            bits |= AttrFlag::Archive.bit();
        }
        bits
    }

    /// Reads the bits from a Windows attribute word; other bits are ignored.
    pub fn from_bits(bits: u32) -> Self {
        Self {
            read_only: bits & AttrFlag::ReadOnly.bit() != 0,
            hidden: bits & AttrFlag::Hidden.bit() != 0,
            system: bits & AttrFlag::System.bit() != 0,
            archive: bits & AttrFlag::Archive.bit() != 0,
        }
    }

    /// Whether the bit of `flag` is on.
    pub fn get(self, flag: AttrFlag) -> bool {
        match flag {
            AttrFlag::ReadOnly => self.read_only,
            AttrFlag::Hidden => self.hidden,
            AttrFlag::System => self.system,
            AttrFlag::Archive => self.archive,
        }
    }

    /// A copy with the bit of `flag` set to `on`.
    #[must_use]
    pub fn set(mut self, flag: AttrFlag, on: bool) -> Self {
        match flag {
            AttrFlag::ReadOnly => self.read_only = on,
            AttrFlag::Hidden => self.hidden = on,
            AttrFlag::System => self.system = on,
            AttrFlag::Archive => self.archive = on,
        }
        self
    }

    /// Whether no bit is on.
    pub fn is_empty(self) -> bool {
        self.to_bits() == 0
    }
}

/// What a file looks like before the edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttrFact {
    /// Full path of the file.
    pub path: PathBuf,
    /// File name (last path component).
    pub name: String,
    /// Modified time, Unix milliseconds.
    pub modified_ms: i64,
    /// Creation time, Unix milliseconds.
    pub created_ms: i64,
    /// Last access time, Unix milliseconds.
    pub accessed_ms: i64,
    /// Current attribute bits.
    pub flags: AttrFlags,
}

impl AttrFact {
    /// A fact from a path and its times/flags; `name` is taken from the path.
    #[must_use]
    pub fn new(
        path: impl Into<PathBuf>,
        modified_ms: i64,
        created_ms: i64,
        accessed_ms: i64,
        flags: AttrFlags,
    ) -> Self {
        let path = path.into();
        let name = path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        Self {
            path,
            name,
            modified_ms,
            created_ms,
            accessed_ms,
            flags,
        }
    }

    /// The current value of `field`.
    pub fn time(&self, field: TimeField) -> i64 {
        match field {
            TimeField::Created => self.created_ms,
            TimeField::Modified => self.modified_ms,
            TimeField::Accessed => self.accessed_ms,
        }
    }
}

/// One file's planned edit: what to write, not yet written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttrChange {
    /// The file to change.
    pub path: PathBuf,
    /// Timestamps to write, with their new values (Unix milliseconds).
    pub set_times: Vec<(TimeField, i64)>,
    /// Attribute bits to switch on.
    pub set_flags: AttrFlags,
    /// Attribute bits to switch off.
    pub clear_flags: AttrFlags,
}

impl AttrChange {
    /// Whether the edit would change nothing (so no file call is needed).
    pub fn is_empty(&self) -> bool {
        self.set_times.is_empty() && self.set_flags.is_empty() && self.clear_flags.is_empty()
    }
}

/// Why a file got no change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    /// The extension filter did not match.
    Filtered,
    /// The file name holds no date, so `TimeValue::FromName` cannot be filled.
    NoTimeInName,
    /// The computed result equals the current state.
    Unchanged,
}

impl std::fmt::Display for SkipReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Filtered => "filtered out by extension",
            Self::NoTimeInName => "no date in the file name",
            Self::Unchanged => "already has these values",
        })
    }
}

impl std::error::Error for SkipReason {}

/// The preview of a batch edit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AttrPlan {
    /// Files that would change, in input order.
    pub changes: Vec<AttrChange>,
    /// Files left alone, with the reason.
    pub skipped: Vec<(PathBuf, SkipReason)>,
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        _ => 0,
    }
}

fn valid_ymd(year: i64, month: i64, day: i64) -> bool {
    (1970..=2200).contains(&year)
        && (1..=12).contains(&month)
        && (1..=days_in_month(year, month)).contains(&day)
}

fn valid_hms(hour: i64, minute: i64, second: i64) -> bool {
    (0..24).contains(&hour) && (0..60).contains(&minute) && (0..=60).contains(&second)
}

/// Milliseconds since the Unix epoch for a UTC civil date and time.
fn civil_ms(year: i64, month: i64, day: i64, hour: i64, minute: i64, second: i64) -> Option<i64> {
    if !valid_ymd(year, month, day) || !valid_hms(hour, minute, second) {
        return None;
    }
    let days = crate::time::days_from_civil(year, month, day);
    Some(days * 86_400_000 + hour * 3_600_000 + minute * 60_000 + second * 1000)
}

struct Chunk {
    digits: String,
    start: usize,
    end: usize,
}

fn digit_chunks(name: &str) -> Vec<Chunk> {
    let mut out: Vec<Chunk> = Vec::new();
    let mut cur = String::new();
    let mut start = 0;
    for (i, c) in name.char_indices() {
        if c.is_ascii_digit() {
            if cur.is_empty() {
                start = i;
            }
            cur.push(c);
        } else if !cur.is_empty() {
            out.push(Chunk {
                digits: std::mem::take(&mut cur),
                start,
                end: i,
            });
        }
    }
    if !cur.is_empty() {
        let end = name.len();
        out.push(Chunk {
            digits: cur,
            start,
            end,
        });
    }
    out
}

fn gap_between<'a>(name: &'a str, a: &Chunk, b: &Chunk) -> &'a str {
    name.get(a.end..b.start).unwrap_or("")
}

fn parse_i(s: &str) -> Option<i64> {
    s.parse::<i64>().ok()
}

/// What follows a date inside a file name.
enum TimeTail {
    /// Not a time at all (nothing, or unrelated digits): midnight is meant.
    None,
    /// Looks like a time but the numbers are out of range.
    Invalid,
    /// A valid `(hour, minute, second)`.
    Valid(i64, i64, i64),
}

/// The time right after a date chunk: `HHMMSS`, `HHMM`, or `HH MM SS` split into three 2-digit
/// chunks by short separators (`_`, `-`, `.`, `:`, space).
fn time_tail(name: &str, date: &Chunk, chunks: &[Chunk], next: usize) -> TimeTail {
    let Some(c) = chunks.get(next) else {
        return TimeTail::None;
    };
    let gap = gap_between(name, date, c);
    if gap.is_empty() || gap.len() > 3 || gap.chars().any(|x| x.is_ascii_alphanumeric()) {
        return TimeTail::None;
    }
    let valid = |h: i64, mi: i64, sec: i64| {
        if valid_hms(h, mi, sec) {
            TimeTail::Valid(h, mi, sec)
        } else {
            TimeTail::Invalid
        }
    };
    match c.digits.len() {
        6 => {
            let (Some(h), Some(mi), Some(sec)) = (
                parse_i(&c.digits[0..2]),
                parse_i(&c.digits[2..4]),
                parse_i(&c.digits[4..6]),
            ) else {
                return TimeTail::Invalid;
            };
            valid(h, mi, sec)
        }
        4 => {
            let (Some(h), Some(mi)) = (parse_i(&c.digits[0..2]), parse_i(&c.digits[2..4])) else {
                return TimeTail::Invalid;
            };
            valid(h, mi, 0)
        }
        2 => {
            // HH MM SS as three 2-digit chunks with short separators
            let (Some(m), Some(sec_chunk)) = (chunks.get(next + 1), chunks.get(next + 2)) else {
                return TimeTail::None;
            };
            if m.digits.len() != 2 || sec_chunk.digits.len() != 2 {
                return TimeTail::None;
            }
            let short = |g: &str| {
                !g.is_empty() && g.len() <= 2 && !g.chars().any(|x| x.is_ascii_alphanumeric())
            };
            if !short(gap_between(name, c, m)) || !short(gap_between(name, m, sec_chunk)) {
                return TimeTail::None;
            }
            let (Some(h), Some(mi), Some(sec_chunk_val)) = (
                parse_i(&c.digits),
                parse_i(&m.digits),
                parse_i(&sec_chunk.digits),
            ) else {
                return TimeTail::Invalid;
            };
            valid(h, mi, sec_chunk_val)
        }
        _ => TimeTail::None,
    }
}

/// Reads a date/time out of a file name (UTC): `IMG_20240102_123456`, `2024-01-02 12.34.56`,
/// `20240102123456`, `2024-01-02` (midnight), or a 10-digit Unix time in seconds in
/// `1000000000..=2000000000`. Returns Unix milliseconds. A time part that is present but out of
/// range (`24.00.00`, month 13) makes the name invalid instead of falling back to midnight.
pub fn parse_time_from_name(name: &str) -> Option<i64> {
    let chunks = digit_chunks(name);
    let tail = |date: &Chunk, next: usize| -> Option<(i64, i64, i64)> {
        match time_tail(name, date, &chunks, next) {
            TimeTail::None => Some((0, 0, 0)),
            TimeTail::Invalid => None,
            TimeTail::Valid(h, mi, s) => Some((h, mi, s)),
        }
    };
    for (i, c) in chunks.iter().enumerate() {
        match c.digits.len() {
            14 => {
                let parts = (
                    parse_i(&c.digits[0..4])?,
                    parse_i(&c.digits[4..6])?,
                    parse_i(&c.digits[6..8])?,
                    parse_i(&c.digits[8..10])?,
                    parse_i(&c.digits[10..12])?,
                    parse_i(&c.digits[12..14])?,
                );
                if let Some(ms) = civil_ms(parts.0, parts.1, parts.2, parts.3, parts.4, parts.5) {
                    return Some(ms);
                }
            }
            10 => {
                if let Some(secs) = parse_i(&c.digits)
                    && (1_000_000_000..=2_000_000_000).contains(&secs)
                {
                    return Some(secs * 1000);
                }
            }
            8 => {
                if let (Some(y), Some(mo), Some(d)) = (
                    parse_i(&c.digits[0..4]),
                    parse_i(&c.digits[4..6]),
                    parse_i(&c.digits[6..8]),
                ) && valid_ymd(y, mo, d)
                {
                    let (h, mi, s) = tail(c, i + 1)?;
                    return civil_ms(y, mo, d, h, mi, s);
                }
            }
            4 => {
                // YYYY - MM - DD split into three chunks by short separators
                let (Some(m), Some(d)) = (chunks.get(i + 1), chunks.get(i + 2)) else {
                    continue;
                };
                if m.digits.len() != 2 || d.digits.len() != 2 {
                    continue;
                }
                let gap1 = gap_between(name, c, m);
                let gap2 = gap_between(name, m, d);
                let short = |g: &str| {
                    !g.is_empty() && g.len() <= 2 && !g.chars().any(|x| x.is_ascii_alphanumeric())
                };
                if short(gap1)
                    && short(gap2)
                    && let (Some(y), Some(mo), Some(day)) =
                        (parse_i(&c.digits), parse_i(&m.digits), parse_i(&d.digits))
                    && valid_ymd(y, mo, day)
                {
                    let (h, mi, s) = tail(d, i + 3)?;
                    return civil_ms(y, mo, day, h, mi, s);
                }
            }
            _ => {}
        }
    }
    None
}

/// Does `name` pass the extension filter of `spec`? An empty list passes everything.
pub fn matches_extensions(name: &str, extensions: &[String]) -> bool {
    if extensions.is_empty() {
        return true;
    }
    let ext = ext_of(name).to_lowercase();
    !ext.is_empty()
        && extensions
            .iter()
            .any(|e| e.trim().trim_start_matches('.').eq_ignore_ascii_case(&ext))
}

/// Computes what `spec` would do to `facts`: the preview the UI shows before anything is
/// written. Nothing here touches the disk.
pub fn plan(facts: &[AttrFact], spec: &AttrSpec) -> AttrPlan {
    let mut out = AttrPlan::default();
    for f in facts {
        if !matches_extensions(&f.name, &spec.extensions) {
            out.skipped.push((f.path.clone(), SkipReason::Filtered));
            continue;
        }
        let mut change = AttrChange {
            path: f.path.clone(),
            set_times: Vec::new(),
            set_flags: AttrFlags::default(),
            clear_flags: AttrFlags::default(),
        };
        let mut no_time = false;
        for edit in &spec.times {
            let new_value = match edit.value {
                TimeValue::Keep => continue,
                TimeValue::Fixed(ms) => ms,
                TimeValue::CopyFrom(src) => f.time(src),
                TimeValue::FromName => {
                    let Some(ms) = parse_time_from_name(&f.name) else {
                        no_time = true;
                        break;
                    };
                    ms
                }
            };
            if new_value != f.time(edit.field) {
                change.set_times.push((edit.field, new_value));
            }
        }
        if no_time {
            out.skipped.push((f.path.clone(), SkipReason::NoTimeInName));
            continue;
        }
        for edit in &spec.attrs {
            let now = f.flags.get(edit.flag);
            let want = match edit.action {
                AttrAction::Set => true,
                AttrAction::Clear => false,
                AttrAction::Toggle => !now,
            };
            if want != now {
                if want {
                    change.set_flags = change.set_flags.set(edit.flag, true);
                } else {
                    change.clear_flags = change.clear_flags.set(edit.flag, true);
                }
            }
        }
        if change.is_empty() {
            out.skipped.push((f.path.clone(), SkipReason::Unchanged));
        } else {
            out.changes.push(change);
        }
    }
    out
}

/// Sets or clears the read-only bit with `std::fs` permissions (works on every platform).
pub fn apply_read_only(path: &Path, read_only: bool) -> io::Result<()> {
    let meta = std::fs::metadata(path)?;
    let mut perms = meta.permissions();
    perms.set_readonly(read_only);
    std::fs::set_permissions(path, perms)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flags(bits: u32) -> AttrFlags {
        AttrFlags::from_bits(bits)
    }

    fn fact(name: &str, modified_ms: i64, flags: AttrFlags) -> AttrFact {
        AttrFact::new(
            PathBuf::from("/dir").join(name),
            modified_ms,
            modified_ms,
            modified_ms,
            flags,
        )
    }

    #[test]
    fn flag_bits_round_trip() {
        let f = AttrFlags {
            read_only: true,
            hidden: false,
            system: true,
            archive: true,
        };
        assert_eq!(f.to_bits(), 0x1 | 0x4 | 0x20);
        assert_eq!(AttrFlags::from_bits(0x25), f);
        assert_eq!(AttrFlags::from_bits(0x80), AttrFlags::default());
        assert!(AttrFlags::default().is_empty());
        assert!(
            f.set(AttrFlag::Archive, false)
                .set(AttrFlag::Hidden, true)
                .hidden
        );
        assert_eq!(AttrFlag::Hidden.name(), "hidden");
        assert_eq!(AttrFlag::ReadOnly.bit(), 1);
    }

    #[test]
    fn parse_compact_and_dashed_dates() {
        let expected = civil_ms(2024, 1, 2, 12, 34, 56).expect("date");
        assert_eq!(
            parse_time_from_name("IMG_20240102_123456.jpg"),
            Some(expected)
        );
        assert_eq!(
            parse_time_from_name("2024-01-02 12.34.56.png"),
            Some(expected)
        );
        assert_eq!(parse_time_from_name("2024-01-02_12-34-56"), Some(expected));
        assert_eq!(
            parse_time_from_name("20240102123456.tar.gz"),
            Some(expected)
        );
        assert_eq!(
            parse_time_from_name("备份 2024-01-02 12.34.56"),
            Some(expected)
        );
        assert_eq!(
            parse_time_from_name("2024-01-02"),
            Some(civil_ms(2024, 1, 2, 0, 0, 0).expect("d"))
        );
        assert_eq!(
            parse_time_from_name("20240102"),
            Some(civil_ms(2024, 1, 2, 0, 0, 0).expect("d"))
        );
        assert_eq!(parse_time_from_name("photo.jpg"), None);
        assert_eq!(
            parse_time_from_name("IMG_20241340_123456.jpg"),
            None,
            "month 13"
        );
        assert_eq!(parse_time_from_name("2023-02-29"), None, "not a leap year");
        assert_eq!(parse_time_from_name("file-1234.txt"), None);
    }

    #[test]
    fn parse_unix_seconds_and_leap_year() {
        assert_eq!(
            parse_time_from_name("1700000000.mp4"),
            Some(1_700_000_000_000)
        );
        assert_eq!(parse_time_from_name("17000000001.bin"), None, "11 digits");
        assert_eq!(
            parse_time_from_name("20240229_235959"),
            civil_ms(2024, 2, 29, 23, 59, 59)
        );
        assert_eq!(parse_time_from_name("20230229_000000"), None);
        assert_eq!(parse_time_from_name("2024-12-31 24.00.00"), None);
    }

    #[test]
    fn extensions_filter() {
        let exts = vec!["JPG".to_string(), ".png".to_string()];
        assert!(matches_extensions("a.jpg", &exts));
        assert!(matches_extensions("a.PNG", &exts));
        assert!(!matches_extensions("a.gif", &exts));
        assert!(!matches_extensions("jpg", &exts));
        assert!(matches_extensions("anything", &[]));
    }

    #[test]
    fn plan_sets_and_clears_attributes_and_counts_unchanged() {
        let spec = AttrSpec {
            attrs: vec![
                AttrEdit {
                    flag: AttrFlag::ReadOnly,
                    action: AttrAction::Set,
                },
                AttrEdit {
                    flag: AttrFlag::Hidden,
                    action: AttrAction::Toggle,
                },
                AttrEdit {
                    flag: AttrFlag::System,
                    action: AttrAction::Clear,
                },
                AttrEdit {
                    flag: AttrFlag::Archive,
                    action: AttrAction::Set,
                },
            ],
            ..AttrSpec::default()
        };
        let facts = [
            fact("a.txt", 0, flags(0x1 | 0x4 | 0x2)), // already readonly, hidden, system; no archive
            fact("b.txt", 0, flags(0x1 | 0x20)),      // readonly, archive: only hidden flips
        ];
        let p = plan(&facts, &spec);
        assert_eq!(p.changes.len(), 2);
        let a = &p.changes[0];
        assert_eq!(a.set_flags.to_bits(), 0x20, "archive set");
        assert_eq!(
            a.clear_flags.to_bits(),
            0x2 | 0x4,
            "hidden toggled off, system cleared"
        );
        let b = &p.changes[1];
        assert_eq!(b.set_flags.to_bits(), 0x2, "hidden toggled on");
        assert_eq!(b.clear_flags.to_bits(), 0);

        // repeating the same edit on the result changes nothing
        let now = flags(0x20 | 0x4); // a.txt after edit: readonly+system? see above
        let _ = now;
        let after = [fact("a.txt", 0, flags(0x1 | 0x20))];
        let spec2 = AttrSpec {
            attrs: vec![
                AttrEdit {
                    flag: AttrFlag::ReadOnly,
                    action: AttrAction::Set,
                },
                AttrEdit {
                    flag: AttrFlag::Archive,
                    action: AttrAction::Set,
                },
            ],
            ..AttrSpec::default()
        };
        let p = plan(&after, &spec2);
        assert!(p.changes.is_empty());
        assert_eq!(
            p.skipped,
            [(PathBuf::from("/dir/a.txt"), SkipReason::Unchanged)]
        );
    }

    #[test]
    fn plan_writes_fixed_copied_and_name_times() {
        let spec = AttrSpec {
            times: vec![
                TimeEdit {
                    field: TimeField::Modified,
                    value: TimeValue::Fixed(1_000),
                },
                TimeEdit {
                    field: TimeField::Accessed,
                    value: TimeValue::CopyFrom(TimeField::Created),
                },
                TimeEdit {
                    field: TimeField::Created,
                    value: TimeValue::FromName,
                },
            ],
            ..AttrSpec::default()
        };
        let mut a = fact("IMG_20240102_123456.jpg", 500, AttrFlags::default());
        a.created_ms = 777;
        a.accessed_ms = 888;
        let p = plan(&[a], &spec);
        assert_eq!(p.changes.len(), 1);
        let c = &p.changes[0];
        let from_name = civil_ms(2024, 1, 2, 12, 34, 56).expect("date");
        assert!(c.set_times.contains(&(TimeField::Modified, 1_000)));
        assert!(c.set_times.contains(&(TimeField::Accessed, 777)));
        assert!(c.set_times.contains(&(TimeField::Created, from_name)));

        // a file with no date in the name is skipped when FromName is asked for
        let b = fact("photo.jpg", 500, AttrFlags::default());
        let p = plan(&[b], &spec);
        assert!(p.changes.is_empty());
        assert_eq!(p.skipped[0].1, SkipReason::NoTimeInName);

        // keep writes nothing
        let keep = AttrSpec {
            times: vec![TimeEdit {
                field: TimeField::Modified,
                value: TimeValue::Keep,
            }],
            ..AttrSpec::default()
        };
        assert!(keep.is_empty());
        let p = plan(&[fact("a.jpg", 5, AttrFlags::default())], &keep);
        assert!(p.changes.is_empty());
        assert_eq!(p.skipped[0].1, SkipReason::Unchanged);
    }

    #[test]
    fn plan_filters_extensions_and_empty_spec() {
        let spec = AttrSpec {
            attrs: vec![AttrEdit {
                flag: AttrFlag::Archive,
                action: AttrAction::Clear,
            }],
            extensions: vec!["txt".into()],
            ..AttrSpec::default()
        };
        let facts = [fact("a.txt", 0, flags(0x20)), fact("b.bin", 0, flags(0x20))];
        let p = plan(&facts, &spec);
        assert_eq!(p.changes.len(), 1);
        assert_eq!(p.changes[0].path, PathBuf::from("/dir/a.txt"));
        assert_eq!(p.changes[0].clear_flags.to_bits(), 0x20);
        assert_eq!(
            p.skipped,
            [(PathBuf::from("/dir/b.bin"), SkipReason::Filtered)]
        );
        assert!(AttrSpec::default().is_empty());
    }

    #[test]
    fn apply_read_only_sets_and_clears_the_permission() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("f.txt");
        std::fs::write(&path, b"x").expect("write");
        apply_read_only(&path, true).expect("set readonly");
        assert!(
            std::fs::metadata(&path)
                .expect("meta")
                .permissions()
                .readonly()
        );
        apply_read_only(&path, false).expect("clear readonly");
        assert!(
            !std::fs::metadata(&path)
                .expect("meta")
                .permissions()
                .readonly()
        );
        assert!(apply_read_only(&dir.path().join("missing"), true).is_err());
    }
}
