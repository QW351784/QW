//! Bell-panel notification model: panel height for what it shows, slide-out timing for dismissed
//! notifications, stable app-group order across removals, keyboard cursor walking, and the short
//! labels for age and missing access.
//!
//! Ported from RustyFiles `rf-app/src/dock/notif_model.rs` (MIT). Windows toast polling/removal
//! (`rf_win::toasts`) and GPUI rendering stay in the app; this module owns local `Toast`/`Group`
//! data models and translatable label sets.

#![forbid(unsafe_code)]

use std::hash::BuildHasher;

/// Panel width, logical px.
pub const WIDTH: f32 = 380.0;
/// Space between the window's edge and the content, logical px.
pub const PAD: f32 = 12.0;
/// Header height, logical px.
pub const HEADER_H: f32 = 44.0;
/// A program's heading height in the list, logical px.
pub const GROUP_H: f32 = 32.0;
/// Maximum height of one notification (three text lines fit), logical px.
pub const ITEM_H: f32 = 92.0;
/// Gap between header/list and between list rows, logical px.
pub const GAP: f32 = 4.0;
/// Minimum panel height, logical px.
pub const MIN_H: f32 = 190.0;
/// Maximum panel height, logical px (the list scrolls inside).
pub const MAX_H: f32 = 600.0;

/// How long one notification takes to leave (slide and fade), ms.
pub const LEAVE_MS: u32 = 220;
/// With "clear all", notifications leave this long apart, ms.
pub const LEAVE_APART_MS: u32 = 55;
/// The last one starts no later than this after the first, ms.
pub const LEAVE_SPREAD_MS: u32 = 440;
/// How far a leaving notification slides, logical px.
pub const LEAVE_SLIDE: f32 = 72.0;
/// How long the panel keeps a notification out of sight after asking Windows to remove it, ms.
pub const LEAVE_HOLD_MS: u32 = 4000;

/// One notification, as far as layout and grouping need it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    /// Stable notification id within a poll.
    pub id: u32,
    /// App identifier used for grouping.
    pub app_id: String,
    /// Display name of the app.
    pub app: String,
    /// Notification title.
    pub title: String,
    /// Notification body text.
    pub body: String,
    /// Creation time, ms since the Unix epoch.
    pub created: i64,
}

/// A group of notifications from one app; `items` index into the accompanying toast slice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// App identifier for the group.
    pub app_id: String,
    /// Toast indices, newest first.
    pub items: Vec<usize>,
}

/// Grouping key of a toast.
#[must_use]
pub fn group_key(t: &Toast) -> String {
    t.app_id.clone()
}

/// Groups `toasts` by [`group_key`], groups newest-app first and items newest first.
#[must_use]
pub fn group(toasts: &[Toast]) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for (ix, t) in toasts.iter().enumerate() {
        let key = group_key(t);
        if let Some(g) = groups.iter_mut().find(|g| g.app_id == key) {
            g.items.push(ix);
        } else {
            groups.push(Group {
                app_id: key,
                items: vec![ix],
            });
        }
    }
    for g in &mut groups {
        g.items
            .sort_by(|&a, &b| toasts[b].created.cmp(&toasts[a].created).then(a.cmp(&b)));
    }
    groups.sort_by(|a, b| {
        let na = a.items.first().map_or(i64::MIN, |&i| toasts[i].created);
        let nb = b.items.first().map_or(i64::MIN, |&i| toasts[i].created);
        nb.cmp(&na).then(a.app_id.cmp(&b.app_id))
    });
    groups
}

/// The age as the right end of a notification says it: "now", "5 min", "2 h", "yesterday", or the
/// date already written in the user's own format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ago {
    /// Less than a minute ago.
    Now,
    /// Minutes ago.
    Minutes(u32),
    /// Hours ago.
    Hours(u32),
    /// Yesterday.
    Yesterday,
    /// Older: show the date string.
    Date,
}

/// Which access problem the panel reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// Access was refused.
    Denied,
    /// Windows has not asked yet.
    NotAsked,
    /// Notifications could not be read.
    Unavailable,
}

/// Short translatable labels used by the notification panel.
#[derive(Clone, Copy, Debug)]
pub struct Words {
    /// "now".
    pub now: &'static str,
    /// Minute unit.
    pub minute: &'static str,
    /// Hour unit.
    pub hour: &'static str,
    /// "yesterday".
    pub yesterday: &'static str,
    /// Notifications could not be read.
    pub access_unavailable: &'static str,
    /// Access is disabled in Windows.
    pub access_denied: &'static str,
    /// Unknown app heading.
    pub unknown_app: &'static str,
}

/// English labels.
pub const EN_WORDS: Words = Words {
    now: "now",
    minute: "min",
    hour: "h",
    yesterday: "yesterday",
    access_unavailable: "Notifications could not be read.",
    access_denied: "Notification access is off. Allow it in Windows.",
    unknown_app: "Unknown app",
};

/// Chinese labels.
pub const ZH_WORDS: Words = Words {
    now: "刚刚",
    minute: "分钟",
    hour: "小时",
    yesterday: "昨天",
    access_unavailable: "无法读取通知。",
    access_denied: "通知访问已关闭，请在 Windows 中允许。",
    unknown_app: "未知应用",
};

/// Whether a leaving notification has finished its slide-out and should be collapsed out of layout.
#[must_use]
pub fn is_hidden_leaving(since_ms: i64) -> bool {
    since_ms >= i64::from(LEAVE_MS)
}

/// Keeps existing app group order steady across removals: groups with newly arrived notifications
/// move to the top in `new_groups` order, while groups that only kept or lost items preserve their
/// previous relative order from `prev_keys`.
#[must_use]
pub fn keep_group_order<S: BuildHasher>(
    prev_keys: &[String],
    prev_ids: &std::collections::HashSet<u32, S>,
    toasts: &[Toast],
    new_groups: Vec<Group>,
) -> Vec<Group> {
    if prev_keys.is_empty() {
        return new_groups;
    }
    let key_of = |g: &Group| {
        g.items
            .first()
            .map_or_else(String::new, |&i| group_key(&toasts[i]))
    };
    let mut arrived = Vec::new();
    let mut stayed = Vec::new();
    for g in new_groups {
        let has_new = g.items.iter().any(|&i| !prev_ids.contains(&toasts[i].id));
        if has_new {
            arrived.push(g);
        } else {
            stayed.push((key_of(&g), g));
        }
    }
    let mut prev_rank: crate::fast::Map<&str, usize> =
        crate::fast::Map::with_capacity_and_hasher(prev_keys.len(), Default::default());
    for (ix, key) in prev_keys.iter().enumerate() {
        prev_rank.entry(key.as_str()).or_insert(ix);
    }
    stayed.sort_by_key(|(k, _)| prev_rank.get(k.as_str()).copied().unwrap_or(usize::MAX));
    arrived.extend(stayed.into_iter().map(|(_, g)| g));
    arrived
}

/// When notification `i` of `n` that leave together starts to go, ms after the first.
#[must_use]
pub fn leave_delay(i: usize, n: usize) -> u32 {
    if n <= 1 {
        return 0;
    }
    let apart = (LEAVE_SPREAD_MS / (n as u32 - 1)).min(LEAVE_APART_MS);
    apart * i as u32
}

/// How long the whole leaving of `n` takes, ms.
#[must_use]
pub fn leave_total(n: usize) -> u32 {
    if n == 0 {
        0
    } else {
        leave_delay(n - 1, n) + LEAVE_MS
    }
}

/// A leaving notification `since_ms` after its own start: opacity and slide distance (logical px).
/// Before its start it stands as it was; after [`LEAVE_MS`] it is gone.
#[must_use]
pub fn leave_frame(since_ms: i64) -> (f32, f32) {
    let t = (since_ms as f32 / LEAVE_MS as f32).clamp(0.0, 1.0);
    (1.0 - t * t, LEAVE_SLIDE * t * t * t)
}

/// What the panel shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Content {
    /// The list has not been read yet (size guessed from the last count).
    Loading {
        /// Number of items last known.
        items: usize,
    },
    /// Access is not granted: one line and a button.
    NoAccess,
    /// "No notifications".
    Empty,
    /// A list of grouped notifications.
    List {
        /// Number of app groups.
        groups: usize,
        /// Total number of notifications.
        items: usize,
    },
}

/// The window's height for what it shows, held between [`MIN_H`] and [`MAX_H`].
#[must_use]
pub fn height(c: Content) -> f32 {
    let body = match c {
        Content::Loading { items: 0 } | Content::Empty => 96.0,
        Content::NoAccess => 120.0,
        Content::Loading { items } => list(items.div_ceil(2), items),
        Content::List { groups, items } => list(groups, items),
    };
    (HEADER_H + GAP + body + 2.0 * PAD).clamp(MIN_H, MAX_H)
}

fn list(groups: usize, items: usize) -> f32 {
    let rows = groups + items;
    groups as f32 * GROUP_H + items as f32 * ITEM_H + rows.saturating_sub(1) as f32 * GAP
}

/// Notification age text in the language of `w`.
#[must_use]
pub fn time_text(ago: Ago, date: &str, w: Words) -> String {
    match ago {
        Ago::Now => w.now.to_string(),
        Ago::Minutes(n) => format!("{n} {}", w.minute),
        Ago::Hours(n) => format!("{n} {}", w.hour),
        Ago::Yesterday => w.yesterday.to_string(),
        Ago::Date => date.to_string(),
    }
}

/// The one line the panel says when the list cannot be read.
#[must_use]
pub fn access_line(a: Access, w: Words) -> &'static str {
    match a {
        Access::Unavailable => w.access_unavailable,
        Access::Denied | Access::NotAsked => w.access_denied,
    }
}

/// A program's heading when Windows would not say its name.
#[must_use]
pub fn unknown_app(w: Words) -> &'static str {
    w.unknown_app
}

/// The cursor after an arrow key. No cursor yet: Down takes the first, Up the last. Ends hold
/// (no wrapping).
#[must_use]
pub fn step_cursor(order: &[u32], cursor: Option<u32>, down: bool) -> Option<u32> {
    if order.is_empty() {
        return None;
    }
    let at = cursor.and_then(|c| order.iter().position(|&i| i == c));
    let next = match (at, down) {
        (None, true) => 0,
        (None, false) => order.len() - 1,
        (Some(i), true) => (i + 1).min(order.len() - 1),
        (Some(i), false) => i.saturating_sub(1),
    };
    Some(order[next])
}

/// Position of notification `id` among the children of the list's column (each app heading is a
/// child, then its notifications), for scrolling the cursor into view.
#[must_use]
pub fn child_index(groups: &[Group], toasts: &[Toast], id: u32) -> Option<usize> {
    let mut at = 0;
    for g in groups {
        at += 1;
        for &i in &g.items {
            if toasts.get(i).is_some_and(|t| t.id == id) {
                return Some(at);
            }
            at += 1;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fast::Set as HashSet;

    fn toast(id: u32, app_id: &str, created: i64) -> Toast {
        Toast {
            id,
            app_id: app_id.into(),
            app: app_id.into(),
            title: String::new(),
            body: String::new(),
            created,
        }
    }

    #[test]
    fn notifications_leave_one_after_the_other_and_many_of_them_do_not_take_longer() {
        assert_eq!((leave_delay(0, 1), leave_total(1)), (0, LEAVE_MS));
        assert_eq!(
            [leave_delay(0, 4), leave_delay(1, 4), leave_delay(3, 4)],
            [0, LEAVE_APART_MS, 3 * LEAVE_APART_MS]
        );
        assert!(
            leave_delay(39, 40) <= LEAVE_SPREAD_MS && leave_delay(39, 40) > LEAVE_SPREAD_MS - 40,
            "{}",
            leave_delay(39, 40)
        );
        assert!(leave_delay(1, 40) > 0 && leave_delay(1, 40) < LEAVE_APART_MS);
        assert!(leave_total(40) <= LEAVE_SPREAD_MS + LEAVE_MS);
        assert_eq!(leave_total(0), 0);
        assert_eq!(leave_frame(-30), (1.0, 0.0));
        assert_eq!(leave_frame(0), (1.0, 0.0));
        assert_eq!(leave_frame(i64::from(LEAVE_MS)), (0.0, LEAVE_SLIDE));
        assert_eq!(leave_frame(9_000), (0.0, LEAVE_SLIDE));
        let mut last = (1.0f32, 0.0f32);
        for ms in (0..=i64::from(LEAVE_MS)).step_by(10) {
            let f = leave_frame(ms);
            assert!(f.0 <= last.0 && f.1 >= last.1, "at {ms} ms");
            last = f;
        }
    }

    #[test]
    fn the_age_is_said_in_every_language() {
        let say = |a, w| time_text(a, "12.11.2026", w);
        assert_eq!(say(Ago::Now, EN_WORDS), "now");
        assert_eq!(say(Ago::Now, ZH_WORDS), "刚刚");
        assert_eq!(say(Ago::Minutes(5), EN_WORDS), "5 min");
        assert_eq!(say(Ago::Minutes(5), ZH_WORDS), "5 分钟");
        assert_eq!(say(Ago::Hours(2), EN_WORDS), "2 h");
        assert_eq!(say(Ago::Hours(2), ZH_WORDS), "2 小时");
        assert_eq!(say(Ago::Yesterday, EN_WORDS), "yesterday");
        assert_eq!(say(Ago::Yesterday, ZH_WORDS), "昨天");
        assert_eq!(say(Ago::Date, EN_WORDS), "12.11.2026");
        assert_eq!(say(Ago::Date, ZH_WORDS), "12.11.2026");
    }

    #[test]
    fn the_missing_access_is_one_line_in_every_language() {
        for a in [Access::Denied, Access::NotAsked, Access::Unavailable] {
            for w in [EN_WORDS, ZH_WORDS] {
                let line = access_line(a, w);
                assert!(!line.is_empty() && !line.contains('\n'), "{a:?}: {line:?}");
            }
        }
        assert_ne!(
            access_line(Access::Denied, EN_WORDS),
            access_line(Access::Unavailable, EN_WORDS)
        );
        assert_eq!(
            access_line(Access::Denied, EN_WORDS),
            "Notification access is off. Allow it in Windows."
        );
        assert_eq!(unknown_app(EN_WORDS), "Unknown app");
        assert_eq!(unknown_app(ZH_WORDS), "未知应用");
    }

    #[test]
    fn the_panels_height_follows_what_it_shows_and_stays_between_its_limits() {
        let h = height;
        assert_eq!(h(Content::Empty), h(Content::Loading { items: 0 }));
        assert!(h(Content::Empty) >= MIN_H);
        assert!(h(Content::NoAccess) >= h(Content::Empty));
        assert!(
            h(Content::List {
                groups: 1,
                items: 1
            }) > h(Content::Empty) - 1.0
        );
        assert!(
            h(Content::List {
                groups: 2,
                items: 3
            }) > h(Content::List {
                groups: 1,
                items: 1
            })
        );
        assert_eq!(
            h(Content::List {
                groups: 30,
                items: 90
            }),
            MAX_H,
            "a long list scrolls inside the largest panel"
        );
        assert_eq!(
            h(Content::Loading { items: 4 }),
            h(Content::List {
                groups: 2,
                items: 4
            })
        );
        assert!(
            h(Content::List {
                groups: 3,
                items: 6
            }) <= MAX_H
        );
        assert!(
            h(Content::List {
                groups: 1,
                items: 1
            }) >= HEADER_H
                + GAP
                + GROUP_H
                + GAP
                + (16.0 + 4.0 + 20.0 + 2.0 + 3.0 * 16.0)
                + 2.0 * PAD
        );
    }

    #[test]
    fn the_arrows_walk_the_list_and_stop_at_its_ends() {
        let o = [5, 6, 7];
        assert_eq!(step_cursor(&o, None, true), Some(5));
        assert_eq!(step_cursor(&o, None, false), Some(7));
        assert_eq!(step_cursor(&o, Some(5), true), Some(6));
        assert_eq!(step_cursor(&o, Some(7), true), Some(7), "no wrapping");
        assert_eq!(step_cursor(&o, Some(5), false), Some(5));
        assert_eq!(step_cursor(&o, Some(7), false), Some(6));
        assert_eq!(
            step_cursor(&o, Some(99), true),
            Some(5),
            "cursor gone starts over"
        );
        assert_eq!(step_cursor(&[], Some(1), true), None);
    }

    #[test]
    fn the_scroll_target_counts_the_headings() {
        let list = vec![toast(1, "a", 100), toast(2, "b", 300), toast(3, "a", 200)];
        let g = group(&list);
        // b (300): heading, id 2. a: heading, id 3 (200), id 1 (100)
        assert_eq!(child_index(&g, &list, 2), Some(1));
        assert_eq!(child_index(&g, &list, 3), Some(3));
        assert_eq!(child_index(&g, &list, 1), Some(4));
        assert_eq!(child_index(&g, &list, 9), None);
    }

    #[test]
    fn groups_keep_order_on_removal_and_move_to_top_on_arrival() {
        let prev = vec![
            toast(1, "discord", 300),
            toast(2, "grok", 250),
            toast(3, "grok", 100),
            toast(4, "outlook", 200),
        ];
        let prev_groups = group(&prev);
        let prev_keys: Vec<String> = prev_groups
            .iter()
            .map(|g| group_key(&prev[g.items[0]]))
            .collect();
        let prev_ids: HashSet<u32> = prev.iter().map(|t| t.id).collect();
        assert_eq!(prev_keys, ["discord", "grok", "outlook"]);

        // Removing the newest Grok toast drops its timestamp below Outlook, yet Grok keeps its position.
        let after_remove = vec![
            toast(1, "discord", 300),
            toast(3, "grok", 100),
            toast(4, "outlook", 200),
        ];
        let kept = keep_group_order(&prev_keys, &prev_ids, &after_remove, group(&after_remove));
        assert_eq!(
            kept.iter().map(|g| g.app_id.as_str()).collect::<Vec<_>>(),
            ["discord", "grok", "outlook"]
        );

        // A newly arrived Outlook toast moves Outlook to the top while Discord and Grok keep order.
        let after_arrive = vec![
            toast(1, "discord", 300),
            toast(3, "grok", 100),
            toast(4, "outlook", 200),
            toast(5, "outlook", 400),
        ];
        let moved = keep_group_order(&prev_keys, &prev_ids, &after_arrive, group(&after_arrive));
        assert_eq!(
            moved.iter().map(|g| g.app_id.as_str()).collect::<Vec<_>>(),
            ["outlook", "discord", "grok"]
        );

        assert!(!is_hidden_leaving(0));
        assert!(!is_hidden_leaving(i64::from(LEAVE_MS) - 1));
        assert!(is_hidden_leaving(i64::from(LEAVE_MS)));
    }
}
