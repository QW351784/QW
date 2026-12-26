//! Search-pipe protocol between a dock and a main window's file index.
//!
//! Messages are one line each, fields separated by tabs; a tab, line break or backslash inside a
//! field is escaped (`\t`, `\n`, `\r`, `\\`).
//!
//! ```text
//! dock -> main   \x01qs-files <TAB> id <TAB> query
//! main -> dock   \x01qs-files-reply <TAB> id <TAB> ok|building|off <TAB> n <TAB> (score <TAB> d|f <TAB> path){n}
//! ```
//!
//! Ported from RustyFiles `rf-app/src/search_pipe.rs` (MIT). The named-pipe transport, thread
//! spawning and file-index search stay in the app; this module owns the wire format, request
//! overtaking, idle shutdown verdict and private-message routing.

#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const REQUEST: &str = "\u{1}qs-files";
const REPLY: &str = "\u{1}qs-files-reply";

/// Skip very long paths individually so shorter hits can still be sent.
pub const MAX_PATH_CHARS: usize = 4_000;
/// The pipe reader accepts 64 KiB and the writer adds a newline.
pub const MAX_REPLY_BYTES: usize = 64 * 1024 - 1;

/// "Find files for this query."
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    /// Monotonic request id.
    pub id: u64,
    /// Text typed into the search.
    pub query: String,
}

/// How far the main app's file index is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Index {
    /// At least one drive is indexed and none is being built.
    Ready,
    /// Still being built (or not started yet): files may be missing.
    Building,
    /// Turned off in Settings.
    Off,
}

/// One ranked search result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    /// Ranking score.
    pub score: i32,
    /// Whether the hit is a directory.
    pub dir: bool,
    /// Full path of the hit.
    pub path: PathBuf,
}

/// The main app's answer to a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    /// The request id being answered.
    pub id: u64,
    /// Index state when the answer was made.
    pub index: Index,
    /// Ranked hits that fit in one pipe message.
    pub hits: Vec<Hit>,
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out
}

fn unescape(s: &str) -> Option<String> {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        out.push(match it.next()? {
            '\\' => '\\',
            't' => '\t',
            'n' => '\n',
            'r' => '\r',
            _ => return None,
        });
    }
    Some(out)
}

/// Encodes a search request as one protocol line.
#[must_use]
pub fn encode_request(r: &Request) -> String {
    format!("{REQUEST}\t{}\t{}", r.id, escape(&r.query))
}

/// Whether a message is a request (cheap check before decoding).
#[must_use]
pub fn is_request(msg: &str) -> bool {
    msg.strip_prefix(REQUEST)
        .is_some_and(|rest| rest.starts_with('\t'))
}

/// Decodes a request line; `None` for anything that is not a valid request.
#[must_use]
pub fn decode_request(msg: &str) -> Option<Request> {
    let rest = msg.strip_prefix(REQUEST)?.strip_prefix('\t')?;
    let (id, query) = rest.split_once('\t')?;
    Some(Request {
        id: id.parse().ok()?,
        query: unescape(query)?,
    })
}

/// Encodes a reply as one protocol line, keeping the highest-ranked hits that fit the pipe.
#[must_use]
pub fn encode_reply(r: &Reply) -> String {
    let state = match r.index {
        Index::Ready => "ok",
        Index::Building => "building",
        Index::Off => "off",
    };
    let header = format!("{REPLY}\t{}\t{state}\t", r.id);
    let budget = MAX_REPLY_BYTES - header.len() - r.hits.len().to_string().len();
    let mut hits = String::new();
    let mut count = 0;
    for h in &r.hits {
        let path = h.path.to_string_lossy();
        if path.chars().count() > MAX_PATH_CHARS {
            continue;
        }
        let entry = format!(
            "\t{}\t{}\t{}",
            h.score,
            if h.dir { 'd' } else { 'f' },
            escape(&path)
        );
        if hits.len() + entry.len() > budget {
            // Keep the highest-ranked hits that fit in one reply.
            break;
        }
        hits.push_str(&entry);
        count += 1;
    }
    format!("{header}{count}{hits}")
}

/// Whether a message is a reply.
#[must_use]
pub fn is_reply(msg: &str) -> bool {
    msg.strip_prefix(REPLY)
        .is_some_and(|rest| rest.starts_with('\t'))
}

/// Decodes a reply line; extra fields from a newer version are ignored.
#[must_use]
pub fn decode_reply(msg: &str) -> Option<Reply> {
    let rest = msg.strip_prefix(REPLY)?.strip_prefix('\t')?;
    let mut f = rest.split('\t');
    let id = f.next()?.parse().ok()?;
    let index = match f.next()? {
        "ok" => Index::Ready,
        "building" => Index::Building,
        "off" => Index::Off,
        _ => return None,
    };
    let n: usize = f.next()?.parse().ok()?;
    let mut hits = Vec::with_capacity(n.min(64));
    for _ in 0..n {
        let score = f.next()?.parse().ok()?;
        let dir = match f.next()? {
            "d" => true,
            "f" => false,
            _ => return None,
        };
        let path = PathBuf::from(unescape(f.next()?)?);
        hits.push(Hit { score, dir, path });
    }
    Some(Reply { id, index, hits })
}

/// The id of the next request: increasing within a process and starting from the clock so a
/// restarted dock never reuses an old id.
#[must_use]
pub fn next_id() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_millis() as u64);
    let mut prev = LAST.load(Ordering::Relaxed);
    loop {
        let next = now.max(prev + 1);
        match LAST.compare_exchange(prev, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return next,
            Err(p) => prev = p,
        }
    }
}

/// The newest request seen (a request older than this is not worth searching for).
static NEWEST: AtomicU64 = AtomicU64::new(0);

/// Whether a request is overtaken: a newer one has been seen. Remembers this one as seen.
pub fn overtaken(id: u64) -> bool {
    let newest = NEWEST.fetch_max(id, Ordering::Relaxed);
    newest > id
}

/// The greeting of a second window-less start, swallowed by the running main app.
pub const START_ARG: &str = "--no-window";
/// Message sent to a second window-less start so it does not open another window.
pub const START_MSG: &str = "\u{1}no-window";
/// Tells the running main app to quit (stops the dock too).
pub const QUIT_MSG: &str = "\u{1}quit";

/// A main app that was started only for the dock's search ends itself after this long without a
/// request, when it has no window.
pub const IDLE_QUIT_MS: u64 = 10 * 60 * 1000;

/// When the last request (or greeting) arrived, ms since 1970.
static LAST_ACTIVITY: AtomicU64 = AtomicU64::new(0);

/// Marks that something asked this process for files (or started it): idle time restarts.
pub fn touch() {
    LAST_ACTIVITY.store(now_ms(), Ordering::Relaxed);
}

/// Millisecond clock used by [`touch`] and [`idle_now`].
#[must_use]
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Time since the last [`touch`] at `now_ms`.
#[must_use]
pub fn idle_since_touch(now_ms: u64) -> u64 {
    now_ms.saturating_sub(LAST_ACTIVITY.load(Ordering::Relaxed))
}

/// What an idle check decides for a window-less search process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Idle {
    /// Still wanted: look again later.
    Waiting,
    /// A window has been opened in this process: it is an ordinary windowed app now.
    Windowed,
    /// Nobody has asked for files for long enough and there is no window: end the process.
    Over,
}

/// Idle shutdown rule: a windowed process never exits; a window-less one exits after
/// [`IDLE_QUIT_MS`] without a request.
#[must_use]
pub fn idle_verdict(has_window: bool, idle_ms: u64) -> Idle {
    if has_window {
        Idle::Windowed
    } else if idle_ms >= IDLE_QUIT_MS {
        Idle::Over
    } else {
        Idle::Waiting
    }
}

/// What the main app's message router should do with one pipe message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Incoming {
    /// Not part of this protocol; let the normal launch-argument path handle it.
    NotOurs,
    /// Ours but swallowed: greeting, blank query, damaged request, or an overtaken id.
    Ignored,
    /// Ours and worth answering: run the index search for this request.
    Search(Request),
}

/// Routes one message on the main app's pipe. `start`/`quit` private messages are swallowed
/// without being treated as launch arguments.
#[must_use]
pub fn route(msg: &str) -> Incoming {
    if msg.trim() == START_MSG || msg.trim() == QUIT_MSG {
        touch();
        return Incoming::Ignored;
    }
    if !is_request(msg) {
        return Incoming::NotOurs;
    }
    let Some(req) = decode_request(msg) else {
        return Incoming::Ignored;
    };
    if req.query.trim().is_empty() || overtaken(req.id) {
        return Incoming::Ignored;
    }
    touch();
    Incoming::Search(req)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(id: u64, q: &str) -> Request {
        Request {
            id,
            query: q.into(),
        }
    }

    #[test]
    fn a_request_survives_the_wire_with_tabs_lines_slashes_and_turkish_letters() {
        for q in [
            "rapor",
            "Şirket Çıktıları",
            "a\tb",
            "satır\nsonu\r",
            "C:\\Users\\x\\",
            "\\t literal",
            "",
            "tırnak \"çift\" 'tek'",
            "*.psd",
            "emoji 😀",
        ] {
            let r = req(1_700_000_000_123, q);
            let line = encode_request(&r);
            assert!(is_request(&line));
            assert!(
                !line.contains('\n') && !line.contains('\r'),
                "one line: {line:?}"
            );
            assert_eq!(decode_request(&line), Some(r), "{q:?}");
        }
    }

    #[test]
    fn a_reply_survives_the_wire_with_every_state_and_odd_paths() {
        let hits = vec![
            Hit {
                score: 812,
                dir: false,
                path: PathBuf::from(r"C:\Users\Özgür\Belgeler\rapor 2026.docx"),
            },
            Hit {
                score: -3,
                dir: true,
                path: PathBuf::from(r"D:\Proje\Çalışma Klasörü"),
            },
            Hit {
                score: 5,
                dir: false,
                path: PathBuf::from("C:\\tab\there\\and\\back\\slash"),
            },
        ];
        for index in [Index::Ready, Index::Building, Index::Off] {
            let r = Reply {
                id: 42,
                index,
                hits: hits.clone(),
            };
            let line = encode_reply(&r);
            assert!(is_reply(&line) && !is_request(&line));
            assert!(!line.contains('\n'));
            assert_eq!(decode_reply(&line), Some(r));
        }
        let empty = Reply {
            id: 7,
            index: Index::Building,
            hits: vec![],
        };
        assert_eq!(decode_reply(&encode_reply(&empty)), Some(empty));
    }

    #[test]
    fn messages_that_are_not_ours_or_are_damaged_are_not_decoded() {
        assert!(!is_request("C:\\Users\\x"));
        assert!(!is_request("\u{1}select-here:C:\\x"));
        assert!(
            !is_request("\u{1}qs-files-reply\t1\tok\t0"),
            "a reply is not a request"
        );
        assert!(!is_reply("\u{1}qs-files\t1\tq"));
        assert_eq!(
            decode_request("\u{1}qs-files\tx\tq"),
            None,
            "id is a number"
        );
        assert_eq!(decode_request("\u{1}qs-files\t5"), None, "no query field");
        assert_eq!(
            decode_request("\u{1}qs-files\t5\tbad\\q"),
            None,
            "unknown escape"
        );
        assert_eq!(decode_reply("\u{1}qs-files-reply\t1\tmaybe\t0"), None);
        assert_eq!(
            decode_reply("\u{1}qs-files-reply\t1\tok\t2\t5\tf\tC:\\\\a"),
            None,
            "two announced, one sent"
        );
        assert_eq!(
            decode_reply("\u{1}qs-files-reply\t1\tok\t1\t5\tx\tC:\\\\a"),
            None,
            "unknown kind"
        );
        assert_eq!(
            decode_reply("\u{1}qs-files-reply\t1\tok\t1\t5\tf\tC:\\a"),
            None,
            "a lone backslash is not an escape"
        );
        assert_eq!(decode_reply("ping"), None);
        let r = decode_reply("\u{1}qs-files-reply\t1\tok\t1\t5\tf\tC:\\\\a\tmore\tstuff").unwrap();
        assert_eq!(
            r.hits.len(),
            1,
            "extra fields from a newer version are ignored"
        );
    }

    #[test]
    fn a_path_too_long_for_the_pipe_is_left_out_not_sent() {
        let long = format!("C:\\{}", "x".repeat(MAX_PATH_CHARS + 10));
        let r = Reply {
            id: 1,
            index: Index::Ready,
            hits: vec![
                Hit {
                    score: 1,
                    dir: false,
                    path: long.into(),
                },
                Hit {
                    score: 2,
                    dir: false,
                    path: "C:\\ok".into(),
                },
            ],
        };
        let back = decode_reply(&encode_reply(&r)).unwrap();
        assert_eq!(back.hits.len(), 1);
        assert_eq!(back.hits[0].path, PathBuf::from("C:\\ok"));
        let seven = Reply {
            id: 1,
            index: Index::Ready,
            hits: (0..7)
                .map(|i| Hit {
                    score: i,
                    dir: false,
                    path: format!("C:\\{}", "ç".repeat(MAX_PATH_CHARS - 10)).into(),
                })
                .collect(),
        };
        assert!(encode_reply(&seven).len() < 64 * 1024);
    }

    #[test]
    fn a_full_reply_keeps_the_ranked_hits_that_fit_the_pipe() {
        let mut reply = Reply {
            id: u64::MAX,
            index: Index::Building,
            hits: (0..60)
                .rev()
                .map(|score| Hit {
                    score,
                    dir: false,
                    path: format!("C:\\files\\item-{score}").into(),
                })
                .collect(),
        };
        assert_eq!(decode_reply(&encode_reply(&reply)), Some(reply.clone()));

        let long_parent = "資料\\".repeat(1_000);
        for hit in &mut reply.hits {
            hit.path = format!("C:\\{long_parent}item-{}", hit.score).into();
        }
        let encoded = encode_reply(&reply);
        assert!(encoded.len() < 64 * 1024, "reply exceeded the pipe limit");
        assert_eq!(decode_reply(&encoded).unwrap().hits, reply.hits[..8]);
    }

    #[test]
    fn ids_only_go_up() {
        let a = next_id();
        let b = next_id();
        let c = next_id();
        assert!(a < b && b < c);
        assert!(a > 1_000_000_000_000, "milliseconds since 1970");
    }

    #[test]
    fn an_older_request_is_overtaken_by_a_newer_one_and_a_newer_one_is_not() {
        let base = u64::MAX / 2;
        assert!(!overtaken(base + 5));
        assert!(overtaken(base + 3), "5 has been seen");
        assert!(!overtaken(base + 5), "the newest itself is not overtaken");
        assert!(!overtaken(base + 9));
    }

    #[test]
    fn a_main_app_ignores_blank_requests_and_only_handles_its_own_messages() {
        assert_eq!(route("C:\\a\\b"), Incoming::NotOurs);
        assert_eq!(route(&encode_request(&req(1, "   "))), Incoming::Ignored);
        assert_eq!(route("\u{1}qs-files\tbroken"), Incoming::Ignored);
        assert_eq!(route(START_MSG), Incoming::Ignored);
        assert_eq!(route(QUIT_MSG), Incoming::Ignored);
        assert_eq!(route("shell:RecycleBinFolder"), Incoming::NotOurs);
        let base = u64::MAX / 3;
        let r = req(base, "rapor");
        assert_eq!(route(&encode_request(&r)), Incoming::Search(r.clone()));
        assert_eq!(
            route(&encode_request(&r)),
            Incoming::Search(r.clone()),
            "the same id is not newer, so it is still searched"
        );
        let newer = req(base + 1, "newer");
        assert_eq!(route(&encode_request(&newer)), Incoming::Search(newer));
        assert_eq!(
            route(&encode_request(&r)),
            Incoming::Ignored,
            "a newer request has been seen"
        );
    }

    #[test]
    fn a_window_less_search_process_ends_after_ten_idle_minutes_and_only_without_a_window() {
        assert_eq!(idle_verdict(false, 0), Idle::Waiting);
        assert_eq!(idle_verdict(false, IDLE_QUIT_MS - 1), Idle::Waiting);
        assert_eq!(idle_verdict(false, IDLE_QUIT_MS), Idle::Over);
        assert_eq!(idle_verdict(true, IDLE_QUIT_MS * 5), Idle::Windowed);
        touch();
        assert!(idle_since_touch(now_ms()) < 5_000);
    }
}
