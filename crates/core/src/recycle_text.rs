//! The words of the Recycle Bin's new commands, as pure functions of the counts and results they
//! tell (tested without a window): the "delete for good" confirmation, the line that says what
//! happened, the bin settings' problems, and the refusal lines of the shortcut key field.
//!
//! Ported from RustyFiles `rf-app/src/recycle_text.rs` (MIT). QW keeps the wording in [`Words`]
//! with English and Chinese tables instead of the app's translation catalog; dialogs, status
//! cards and Win32 calls stay in the app. [`EmptyReport`] is the pure result of emptying the
//! bin that the status line describes.

#![forbid(unsafe_code)]

use crate::format::format_size;
use crate::hotkey::Refusal;
use crate::recycle_bin::{DeleteFacts, DeleteReport, Problem};

/// The outcome of emptying the Recycle Bin, checked against the bin before and after.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EmptyReport {
    /// Items in the bin before emptying.
    pub before: usize,
    /// Items that are gone from the bin afterwards.
    pub deleted: usize,
    /// Items still in the bin afterwards.
    pub left: usize,
    /// The shell's error, or the failure to list the bin, in one line.
    pub error: Option<String>,
    /// The empty request was sent and the answer never came: whether it ran is not known.
    pub unknown: bool,
}

impl EmptyReport {
    /// Did every item go with no error and no leftovers?
    #[must_use]
    pub fn all_done(&self) -> bool {
        !self.unknown && self.error.is_none() && self.left == 0 && self.deleted == self.before
    }
}

/// The text table for one interface language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Words {
    /// Whether this table writes Chinese (affects quoting, counting and spacing).
    pub zh: bool,
    /// Title of the permanent-delete confirmation.
    pub delete_title: &'static str,
    /// Suffix after the subject: "will be permanently deleted from the Recycle Bin."
    pub will_delete_suffix: &'static str,
    /// Label before the folder count in the detail line, ending with its separator.
    pub folders_label: &'static str,
    /// Closing line: the action cannot be undone.
    pub cannot_undo: &'static str,
    /// Nothing to delete was found in the bin.
    pub not_found: &'static str,
    /// The request was sent but the outcome is unknown.
    pub unknown_result: &'static str,
    /// Template `{}` for the permanently deleted count.
    pub deleted_permanently: &'static str,
    /// Template `{}` for the count that could not be deleted.
    pub could_not_delete: &'static str,
    /// Template `{}` for items removed although they were not requested.
    pub collateral_removed: &'static str,
    /// No item was deleted.
    pub nothing_deleted: &'static str,
    /// The bin could not be verified as emptied.
    pub empty_unverified: &'static str,
    /// The bin could not be emptied and nothing else explains it.
    pub empty_failed: &'static str,
    /// Size setting is not a whole number of megabytes.
    pub problem_not_number: &'static str,
    /// Size setting is below 1 MB.
    pub problem_too_small: &'static str,
    /// Size setting is too large with no drive capacity known.
    pub problem_too_big: &'static str,
    /// Template `{}` for a size larger than the drive (placeholder: drive size).
    pub problem_too_big_for_drive: &'static str,
    /// Shortcut key refusal: only modifiers were pressed.
    pub refusal_only_modifier: &'static str,
    /// Shortcut key refusal: the Windows key cannot be used.
    pub refusal_win_key: &'static str,
    /// Shortcut key refusal: this key cannot be a shortcut.
    pub refusal_key_not_allowed: &'static str,
    /// Shortcut key refusal: Windows reserved this combination.
    pub refusal_reserved: &'static str,
}

/// English wording.
pub const EN_WORDS: Words = Words {
    zh: false,
    delete_title: "Delete permanently?",
    will_delete_suffix: "will be permanently deleted from the Recycle Bin.",
    folders_label: "folders: ",
    cannot_undo: "This cannot be undone.",
    not_found: "No items to delete were found in the Recycle Bin",
    unknown_result: "Outcome unknown; items may have been deleted",
    deleted_permanently: "{} permanently deleted",
    could_not_delete: "{} could not be deleted",
    collateral_removed: "{} removed from the bin without being requested",
    nothing_deleted: "No items were deleted",
    empty_unverified: "Could not verify whether the Recycle Bin was emptied",
    empty_failed: "The Recycle Bin could not be emptied",
    problem_not_number: "Size must be a whole number of megabytes",
    problem_too_small: "Size must be at least 1 MB",
    problem_too_big: "Size is too large",
    problem_too_big_for_drive: "Size cannot be larger than the drive: {}",
    refusal_only_modifier: "Ctrl, Alt or Shift alone is not enough; press another key too",
    refusal_win_key: "The Windows key cannot be used in a shortcut",
    refusal_key_not_allowed: "This key cannot be a shortcut key",
    refusal_reserved: "Windows reserved this key combination for itself",
};

/// Chinese wording.
pub const ZH_WORDS: Words = Words {
    zh: true,
    delete_title: "要永久删除吗？",
    will_delete_suffix: "将从回收站永久删除。",
    folders_label: "文件夹：",
    cannot_undo: "此操作无法撤销。",
    not_found: "回收站中未找到要删除的项",
    unknown_result: "结果未知，项目可能已被删除",
    deleted_permanently: "{}已永久删除",
    could_not_delete: "{}无法删除",
    collateral_removed: "{}未要求却已从回收站移除",
    nothing_deleted: "未删除任何项目",
    empty_unverified: "无法确认回收站是否已清空",
    empty_failed: "无法清空回收站",
    problem_not_number: "大小必须是以 MB 为单位的整数",
    problem_too_small: "大小至少为 1 MB",
    problem_too_big: "大小过大",
    problem_too_big_for_drive: "大小不能超过驱动器容量：{}",
    refusal_only_modifier: "只按 Ctrl、Alt 或 Shift 不行，还要再按一个键",
    refusal_win_key: "快捷键中不能使用 Windows 键",
    refusal_key_not_allowed: "这个键不能作为快捷键",
    refusal_reserved: "Windows 已保留这个组合键",
};

/// "1 item" / "3 items" / "3 项".
#[must_use]
pub fn items(count: usize, w: Words) -> String {
    if w.zh {
        format!("{count} 项")
    } else if count == 1 {
        format!("{count} item")
    } else {
        format!("{count} items")
    }
}

fn fill(template: &str, value: &str) -> String {
    template.replacen("{}", value, 1)
}

/// Title of the permanent-delete confirmation.
#[must_use]
pub fn delete_title(w: Words) -> &'static str {
    w.delete_title
}

/// The confirmation's message: how many items (the name when it is one), how much data, that it
/// cannot be undone. `name` is the item's name when `facts.count == 1`.
#[must_use]
pub fn delete_message(facts: DeleteFacts, name: Option<&str>, w: Words) -> String {
    let subject = match name {
        Some(n) if facts.count == 1 => {
            if w.zh {
                format!("“{n}”")
            } else {
                format!("\"{n}\"")
            }
        }
        _ => items(facts.count, w),
    };
    let mut s = format!("{subject} {}", w.will_delete_suffix);
    let mut detail = Vec::new();
    if facts.count > 1 {
        detail.push(items(facts.count, w));
    }
    if facts.folders > 0 {
        detail.push(format!("{}{}", w.folders_label, facts.folders));
    }
    if facts.bytes > 0 {
        detail.push(format_size(facts.bytes));
    }
    if !detail.is_empty() {
        s.push('\n');
        s.push_str(&detail.join(" · "));
    }
    s.push('\n');
    s.push_str(w.cannot_undo);
    s
}

/// What the bin view's status line says after a deletion, and whether it is a problem (shown as
/// one).
#[must_use]
pub fn delete_status(r: &DeleteReport, w: Words) -> (String, bool) {
    if r.requested == 0 && r.error.is_none() {
        return (w.not_found.to_string(), true);
    }
    let mut parts = Vec::new();
    if r.unknown {
        parts.push(w.unknown_result.to_string());
    }
    if r.deleted > 0 {
        parts.push(fill(w.deleted_permanently, &items(r.deleted, w)));
    }
    if r.left > 0 {
        parts.push(fill(w.could_not_delete, &items(r.left, w)));
    }
    if r.collateral > 0 {
        parts.push(fill(w.collateral_removed, &items(r.collateral, w)));
    }
    if parts.is_empty() {
        parts.push(w.nothing_deleted.to_string());
    }
    let mut s = parts.join(" · ");
    if let Some(e) = &r.error {
        s.push_str(": ");
        s.push_str(e);
    }
    (s, !r.all_done())
}

/// What the bin view's status line says after emptying the Recycle Bin (`None` when emptied
/// cleanly).
#[must_use]
pub fn empty_status(r: &EmptyReport, w: Words) -> Option<(String, bool)> {
    if r.all_done() {
        return None;
    }
    let mut parts = Vec::new();
    if r.unknown {
        parts.push(w.empty_unverified.to_string());
    } else {
        if r.deleted > 0 {
            parts.push(fill(w.deleted_permanently, &items(r.deleted, w)));
        }
        if r.left > 0 {
            parts.push(fill(w.could_not_delete, &items(r.left, w)));
        }
    }
    if parts.is_empty() {
        parts.push(w.empty_failed.to_string());
    }
    let mut s = parts.join(" · ");
    if let Some(e) = &r.error {
        s.push_str(": ");
        s.push_str(e);
    }
    Some((s, true))
}

/// One line for a size that cannot be saved. `capacity_mb` is the drive's size in MB (0 = unknown).
#[must_use]
pub fn problem_text(p: Problem, w: Words) -> String {
    match p {
        Problem::NotANumber => w.problem_not_number.to_string(),
        Problem::TooSmall => w.problem_too_small.to_string(),
        Problem::TooBig(0) => w.problem_too_big.to_string(),
        Problem::TooBig(cap) => fill(
            w.problem_too_big_for_drive,
            &format_size(cap.saturating_mul(1024 * 1024)),
        ),
    }
}

/// The one line the shortcut key field shows when a combination is not taken.
#[must_use]
pub fn refusal_text(r: Refusal, w: Words) -> &'static str {
    match r {
        Refusal::OnlyModifier => w.refusal_only_modifier,
        Refusal::WinKey => w.refusal_win_key,
        Refusal::KeyNotAllowed => w.refusal_key_not_allowed,
        Refusal::Reserved => w.refusal_reserved,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_confirmation_names_one_item_and_counts_many() {
        let one = delete_message(
            DeleteFacts {
                count: 1,
                folders: 0,
                bytes: 0,
            },
            Some("rapor.pdf"),
            EN_WORDS,
        );
        assert!(one.starts_with("\"rapor.pdf\" "), "{one}");
        assert_eq!(one.lines().count(), 2, "{one}");
        let many = delete_message(
            DeleteFacts {
                count: 12,
                folders: 3,
                bytes: 5 * 1024 * 1024,
            },
            None,
            EN_WORDS,
        );
        assert!(many.starts_with("12 "), "{many}");
        assert!(many.contains(" · "), "{many}");
        assert!(many.contains('3'), "{many}");
        assert_eq!(many.lines().count(), 3, "{many}");
        let nameless = delete_message(
            DeleteFacts {
                count: 1,
                folders: 0,
                bytes: 0,
            },
            None,
            EN_WORDS,
        );
        assert!(nameless.starts_with("1 "), "{nameless}");
        let many_named = delete_message(
            DeleteFacts {
                count: 2,
                folders: 0,
                bytes: 0,
            },
            Some("x"),
            EN_WORDS,
        );
        assert!(!many_named.contains("\"x\""));
    }

    #[test]
    fn the_chinese_confirmation_counts_and_quotes_in_chinese_style() {
        let one = delete_message(
            DeleteFacts {
                count: 1,
                folders: 0,
                bytes: 0,
            },
            Some("报告.pdf"),
            ZH_WORDS,
        );
        assert!(one.starts_with("“报告.pdf” "), "{one}");
        assert!(one.ends_with("此操作无法撤销。"), "{one}");
        let many = delete_message(
            DeleteFacts {
                count: 2,
                folders: 1,
                bytes: 1024,
            },
            None,
            ZH_WORDS,
        );
        assert!(many.contains("2 项"), "{many}");
        assert!(many.contains("文件夹：1"), "{many}");
        assert_eq!(delete_title(ZH_WORDS), "要永久删除吗？");
        assert_eq!(items(1, ZH_WORDS), "1 项");
        assert_eq!(items(1, EN_WORDS), "1 item");
        assert_eq!(items(2, EN_WORDS), "2 items");
    }

    #[test]
    fn the_status_line_counts_what_happened() {
        let ok = DeleteReport {
            requested: 3,
            deleted: 3,
            left: 0,
            collateral: 0,
            error: None,
            unknown: false,
        };
        let (s, problem) = delete_status(&ok, EN_WORDS);
        assert!(s.starts_with("3 "), "{s}");
        assert!(!problem);
        let part = DeleteReport {
            requested: 3,
            deleted: 2,
            left: 1,
            collateral: 0,
            error: Some("in use".into()),
            unknown: false,
        };
        let (s, problem) = delete_status(&part, EN_WORDS);
        assert!(
            s.contains('2') && s.contains('1') && s.ends_with(": in use"),
            "{s}"
        );
        assert!(problem);
        let none = DeleteReport::default();
        assert!(delete_status(&none, EN_WORDS).1);
        let unknown = DeleteReport {
            requested: 2,
            deleted: 0,
            left: 0,
            collateral: 0,
            error: Some("timeout".into()),
            unknown: true,
        };
        let (s, problem) = delete_status(&unknown, EN_WORDS);
        assert!(
            problem && s.ends_with(": timeout") && !s.contains('0'),
            "{s}"
        );
        let extra = DeleteReport {
            requested: 1,
            deleted: 1,
            left: 0,
            collateral: 2,
            error: None,
            unknown: false,
        };
        let (s, problem) = delete_status(&extra, EN_WORDS);
        assert!(problem && s.contains('2'), "{s}");
        let (s, problem) = delete_status(&ok, ZH_WORDS);
        assert!(s.starts_with("3 项"), "{s}");
        assert!(!problem);
    }

    #[test]
    fn every_problem_and_refusal_has_a_line_in_both_languages() {
        for w in [EN_WORDS, ZH_WORDS] {
            for p in [
                Problem::NotANumber,
                Problem::TooSmall,
                Problem::TooBig(0),
                Problem::TooBig(2048),
            ] {
                let s = problem_text(p, w);
                assert!(!s.is_empty() && !s.contains('\n'), "{s}");
            }
            assert!(problem_text(Problem::TooBig(2048), w).contains('2'));
            for r in [
                Refusal::OnlyModifier,
                Refusal::WinKey,
                Refusal::KeyNotAllowed,
                Refusal::Reserved,
            ] {
                let s = refusal_text(r, w);
                assert!(!s.is_empty() && !s.contains('\n'), "{s}");
            }
        }
    }

    #[test]
    fn empty_status_reports_stuck_partial_error_and_unknown_outcomes() {
        assert_eq!(
            empty_status(
                &EmptyReport {
                    before: 5,
                    deleted: 5,
                    left: 0,
                    error: None,
                    unknown: false,
                },
                EN_WORDS
            ),
            None
        );
        let (s, problem) = empty_status(
            &EmptyReport {
                before: 89,
                deleted: 0,
                left: 89,
                error: None,
                unknown: false,
            },
            EN_WORDS,
        )
        .unwrap();
        assert!(problem && s.contains("89"), "{s}");
        let (s, problem) = empty_status(
            &EmptyReport {
                before: 10,
                deleted: 7,
                left: 3,
                error: None,
                unknown: false,
            },
            EN_WORDS,
        )
        .unwrap();
        assert!(problem && s.contains('7') && s.contains('3'), "{s}");
        let (s, problem) = empty_status(
            &EmptyReport {
                before: 0,
                deleted: 0,
                left: 0,
                error: Some("denied".into()),
                unknown: false,
            },
            EN_WORDS,
        )
        .unwrap();
        assert!(problem && s.ends_with(": denied"), "{s}");
        let (s, problem) = empty_status(
            &EmptyReport {
                before: 4,
                deleted: 0,
                left: 0,
                error: Some("timeout".into()),
                unknown: true,
            },
            ZH_WORDS,
        )
        .unwrap();
        assert!(
            problem && s.ends_with(": timeout") && s.starts_with("无法确认"),
            "{s}"
        );
        let (s, problem) = empty_status(
            &EmptyReport {
                before: 3,
                deleted: 2,
                left: 1,
                error: None,
                unknown: false,
            },
            ZH_WORDS,
        )
        .unwrap();
        assert!(problem && s.contains("2 项") && s.contains("1 项"), "{s}");
    }
}
