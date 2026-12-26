//! A result and the keystrokes waiting for it belong to one edit in one opening.
//!
//! The search field of the emoji panel: its text, selection and caret in byte offsets, a pending
//! dead accent, wrap-around movements by grapheme and by word, UTF-8-safe editing, paste cleanup
//! and the revision guard that throws away an old result or an old Enter after the text changed.
//! Input events, painting and shaping stay in the app. Ported from RustyFiles
//! `rf-app/src/emoji_panel/query.rs` (MIT); grapheme and word stepping are local pure helpers.

#![forbid(unsafe_code)]

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

/// Keep pasted search text bounded so a huge clipboard item cannot stall search or shaping.
const MAX_QUERY_BYTES: usize = 256;

/// A key that was pressed while the panel waited for a search result and is queued for after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueuedKey {
    /// Enter: open the highlighted result.
    Enter,
    /// Escape: close the panel.
    Escape,
    /// Tab: move focus.
    Tab,
    /// Backspace.
    Backspace,
    /// Delete.
    Delete,
    /// Up arrow.
    Up,
    /// Down arrow.
    Down,
    /// Left arrow.
    Left,
    /// Right arrow.
    Right,
    /// Home.
    Home,
    /// End.
    End,
    /// A typed character.
    Character(char),
}

/// The search query and the edit state around it.
#[derive(Default, Debug, Clone)]
pub struct Query {
    /// The query text.
    pub text: String,
    /// The anchored end of the selection (byte offset).
    pub anchor: usize,
    /// The moving end of the selection and the caret (byte offset).
    pub head: usize,
    /// A dead key waiting for its base letter.
    pub accent: Option<char>,
    /// Bumped on every edit: a result or key for an older revision is ignored.
    pub revision: u64,
    /// A search for this revision is running.
    pub running: bool,
    /// Keys pressed while a search was running, to replay in order.
    pub waiting: Vec<QueuedKey>,
}

fn fit_graphemes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = 0;
    for (i, g) in s.grapheme_indices(true) {
        if i + g.len() > max_bytes {
            break;
        }
        end = i + g.len();
    }
    &s[..end]
}

fn sanitize_paste(raw: &str) -> String {
    // Stop shortly past MAX_QUERY_BYTES so a multi-megabyte clipboard cannot stall the UI thread.
    let limit = MAX_QUERY_BYTES + 64;
    let mut out = String::with_capacity(raw.len().min(MAX_QUERY_BYTES));
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push(' ');
            }
            '\n' => out.push(' '),
            '\t' => {}
            c if c.is_control() => {}
            c => out.push(c),
        }
        if out.len() >= limit {
            break;
        }
    }
    out
}

/// The grapheme boundary nearest at or after `byte` (the end for the last grapheme), as a click
/// inside a cluster snaps to its start.
fn grapheme_stop(text: &str, byte: usize) -> usize {
    if byte >= text.len() {
        return text.len();
    }
    if byte == 0 || text.is_ascii() {
        return byte;
    }
    text.grapheme_indices(true)
        .map(|(i, _)| i)
        .find(|&i| i >= byte)
        .unwrap_or(text.len())
}

/// The word (or run of separators) at `offset`, for a double-click.
fn word_at(text: &str, at: usize) -> Range<usize> {
    text.split_word_bound_indices()
        .find(|(i, s)| i + s.len() > at.min(text.len().saturating_sub(1)))
        .map_or(0..0, |(i, s)| i..i + s.len())
}

/// One step left or right from `at`: a whole grapheme, or a whole word (its far end) when `word`
/// is set. Forward over separators goes to the end of the next word, backward skips separators
/// before the previous word.
fn step(text: &str, at: usize, back: bool, word: bool) -> usize {
    if back {
        if word {
            text[..at]
                .split_word_bound_indices()
                .rev()
                .find(|(_, s)| !s.trim().is_empty())
                .map_or(0, |(i, _)| i)
        } else {
            text[..at]
                .grapheme_indices(true)
                .next_back()
                .map_or(0, |(i, _)| i)
        }
    } else if word {
        text[at..]
            .split_word_bound_indices()
            .find(|(_, s)| !s.trim().is_empty())
            .map_or(text.len(), |(i, s)| at + i + s.len())
    } else {
        at + text[at..].graphemes(true).next().map_or(0, str::len)
    }
}

impl Query {
    /// The selection as a byte range, whichever end the caret is on.
    pub fn range(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    /// Whether a part of the text is selected.
    pub fn has_selection(&self) -> bool {
        self.anchor != self.head
    }

    /// The selected text.
    pub fn selected(&self) -> &str {
        &self.text[self.range()]
    }

    /// Empties the query and its selection, keeping the revision and waiting keys.
    pub fn clear(&mut self) {
        self.text.clear();
        self.anchor = 0;
        self.head = 0;
        self.accent = None;
    }

    fn replace_selection(&mut self, input: &str) -> bool {
        let r = self.range();
        let room = MAX_QUERY_BYTES.saturating_sub(self.text.len() - r.len());
        let add = fit_graphemes(input, room);
        if r.is_empty() && add.is_empty() {
            return false;
        }
        self.text.replace_range(r.clone(), add);
        self.head = r.start + add.len();
        self.anchor = self.head;
        true
    }

    /// A dead key was pressed: remember `accent` and splice a previous pending accent before it.
    pub fn dead(&mut self, accent: char) -> bool {
        let mut changed = false;
        if self.has_selection() {
            let r = self.range();
            self.text.replace_range(r.clone(), "");
            self.anchor = r.start;
            self.head = r.start;
            changed = true;
        }
        if let Some(previous) = self.accent.replace(accent) {
            let mut buf = [0u8; 4];
            if self.replace_selection(previous.encode_utf8(&mut buf)) {
                changed = true;
            }
        }
        changed
    }

    /// Types `text` at the selection, composing with a pending dead accent.
    pub fn append(&mut self, text: &str) -> bool {
        if let Some(accent) = self.accent.take() {
            let composed = crate::emoji::compose(accent, text);
            self.replace_selection(&composed)
        } else {
            self.replace_selection(text)
        }
    }

    /// Pastes `raw`: newlines and tabs become spaces, control characters are dropped and the
    /// result is capped on grapheme boundaries.
    pub fn paste(&mut self, raw: &str) -> bool {
        let clean = sanitize_paste(raw);
        if clean.is_empty() {
            return false;
        }
        self.accent = None;
        self.replace_selection(&clean)
    }

    /// Backspace: cancel a dead key, delete the selection, or remove the previous grapheme/word.
    pub fn backspace(&mut self, word: bool) -> bool {
        if self.accent.take().is_some() {
            return false;
        }
        if self.has_selection() {
            let r = self.range();
            self.text.replace_range(r.clone(), "");
            self.anchor = r.start;
            self.head = r.start;
            return true;
        }
        if self.head == 0 {
            return false;
        }
        let prev = step(&self.text, self.head, true, word);
        self.text.replace_range(prev..self.head, "");
        self.anchor = prev;
        self.head = prev;
        true
    }

    /// Delete: drop a dead key or the selection; otherwise remove the next grapheme/word.
    pub fn delete(&mut self, word: bool) -> bool {
        self.accent = None;
        if self.has_selection() {
            let r = self.range();
            self.text.replace_range(r.clone(), "");
            self.anchor = r.start;
            self.head = r.start;
            return true;
        }
        if self.head >= self.text.len() {
            return false;
        }
        let next = step(&self.text, self.head, false, word);
        self.text.replace_range(self.head..next, "");
        self.anchor = self.head;
        true
    }

    /// Cuts the selected text, if any.
    pub fn cut(&mut self) -> Option<String> {
        if !self.has_selection() {
            return None;
        }
        self.accent = None;
        let r = self.range();
        let text = self.text[r.clone()].to_owned();
        self.text.replace_range(r.clone(), "");
        self.anchor = r.start;
        self.head = r.start;
        Some(text)
    }

    /// Selects the whole query; returns whether the selection changed.
    pub fn select_all(&mut self) -> bool {
        self.accent = None;
        let changed = self.anchor != 0 || self.head != self.text.len();
        self.anchor = 0;
        self.head = self.text.len();
        changed
    }

    /// Moves the caret left/right by grapheme or word, optionally extending the selection.
    /// `rtl` swaps the visual direction in right-to-left text.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "mirrors the four modifier flags of a horizontal move: direction, word, extend and rtl"
    )]
    pub fn move_horizontal(&mut self, left: bool, word: bool, extend: bool, rtl: bool) -> bool {
        self.accent = None;
        let back = left != rtl;
        if !extend && self.has_selection() {
            let r = self.range();
            let target = if back { r.start } else { r.end };
            self.anchor = target;
            self.head = target;
            return true;
        }
        let next = step(&self.text, self.head, back, word);
        let changed = next != self.head || (!extend && self.anchor != next);
        self.head = next;
        if !extend {
            self.anchor = next;
        }
        changed
    }

    /// Moves the caret to the start or the end of the query, optionally extending the selection.
    pub fn move_edge(&mut self, start: bool, extend: bool) -> bool {
        self.accent = None;
        let target = if start { 0 } else { self.text.len() };
        let changed = target != self.head || (!extend && self.anchor != target);
        self.head = target;
        if !extend {
            self.anchor = target;
        }
        changed
    }

    /// Places the caret at the nearest grapheme boundary at or before `byte`.
    pub fn set_caret(&mut self, byte: usize, extend: bool) {
        let at = grapheme_stop(&self.text, byte);
        self.accent = None;
        self.head = at;
        if !extend {
            self.anchor = at;
        }
    }

    /// Selects the word at `byte` (for a double-click).
    pub fn select_word_at(&mut self, byte: usize) {
        let at = grapheme_stop(&self.text, byte);
        self.accent = None;
        let r = word_at(&self.text, at);
        self.anchor = r.start;
        self.head = r.end;
    }

    /// Splice any pending dead accent at the caret so shaping and painting see one string: returns
    /// `(shown text, caret, selection, highlighted accent range)`.
    pub fn display(&self) -> (String, usize, Range<usize>, Option<Range<usize>>) {
        let Some(accent) = self.accent else {
            return (self.text.clone(), self.head, self.range(), None);
        };
        let mut s = String::with_capacity(self.text.len() + accent.len_utf8());
        s.push_str(&self.text[..self.head]);
        s.push(accent);
        let end = s.len();
        s.push_str(&self.text[self.head..]);
        (s, end, end..end, Some(self.head..end))
    }

    /// Subtract the temporary dead-accent bytes when mouse hit-testing [`Self::display`].
    pub fn display_to_text(&self, display_byte: usize) -> usize {
        let Some(accent) = self.accent else {
            return grapheme_stop(&self.text, display_byte);
        };
        let len = accent.len_utf8();
        let raw = if display_byte <= self.head {
            display_byte
        } else if display_byte <= self.head + len {
            self.head
        } else {
            display_byte - len
        };
        grapheme_stop(&self.text, raw)
    }

    /// Marks the query as edited: bumps the revision and drops keys queued for the old text.
    pub fn edited(&mut self) {
        self.revision += 1;
        self.waiting.clear();
    }

    /// Whether a result made for `revision` still belongs to the text there is now.
    pub fn accepts(&self, revision: u64) -> bool {
        self.revision == revision && !self.text.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_enter_and_an_old_scan_cannot_choose_after_an_edit() {
        let mut q = Query::default();
        q.append("he");
        q.edited();
        let first = q.revision;
        q.waiting.push(QueuedKey::Enter);
        q.append("a");
        q.edited();
        assert!(!q.accepts(first));
        assert!(q.waiting.is_empty());
        assert!(q.accepts(q.revision));
    }

    #[test]
    fn backspace_cancels_a_dead_key_then_removes_a_whole_grapheme() {
        let mut q = Query::default();
        q.append("ae\u{301}");
        q.accent = Some('^');
        assert!(!q.backspace(false));
        assert!(q.backspace(false));
        assert_eq!(q.text, "a");
        q.accent = Some('´');
        q.append("e");
        assert_eq!(q.text, "aé");
    }

    #[test]
    fn selection_cut_paste_and_word_edits_keep_utf8_boundaries() {
        let mut q = Query::default();
        assert!(q.append("red heart"));
        assert!(q.select_all());
        assert_eq!(q.selected(), "red heart");
        assert_eq!(q.cut().as_deref(), Some("red heart"));
        assert!(q.text.is_empty());
        assert_eq!(q.cut(), None);

        // Paste normalizes newlines/tabs and drops control chars.
        assert!(q.paste("kırmızı\r\nkalp\t\u{0007}"));
        assert_eq!(q.text, "kırmızı kalp");
        assert!(q.move_horizontal(true, true, true, false));
        assert_eq!(q.selected(), "kalp");
        assert!(q.paste("yüz"));
        assert_eq!(q.text, "kırmızı yüz");

        // Ctrl+Backspace deletes the preceding word; Delete removes forward.
        assert!(q.backspace(true));
        assert_eq!(q.text, "kırmızı ");
        assert!(q.move_edge(true, false));
        assert!(q.delete(true));
        assert_eq!(q.text, " ");
        assert!(q.delete(false));
        assert!(q.text.is_empty());
    }

    #[test]
    fn shift_selection_and_collapse_respect_ltr_and_rtl() {
        let mut q = Query::default();
        q.append("heart");
        assert!(q.move_horizontal(true, false, true, false));
        assert!(q.move_horizontal(true, false, true, false));
        assert_eq!(q.selected(), "rt");
        // Collapsing left lands at start of selection; typing inserts in place.
        assert!(q.move_horizontal(true, false, false, false));
        assert!(!q.has_selection());
        assert_eq!(q.head, 3);
        q.append("X");
        assert_eq!(q.text, "heaXrt");

        // RTL Arabic text: visual left moves forward in logical order.
        let mut ar = Query::default();
        ar.append("قلب");
        assert!(ar.move_edge(true, false));
        assert!(ar.move_horizontal(true, false, true, true));
        assert_eq!(ar.selected(), "ق");
        assert!(ar.move_horizontal(false, false, false, true));
        assert_eq!(ar.head, 0);
    }

    #[test]
    fn paste_is_capped_on_grapheme_boundaries_and_empty_paste_keeps_selection() {
        let mut q = Query::default();
        q.append("keep");
        q.select_all();
        assert!(!q.paste("\t\u{0000}"));
        assert_eq!(q.selected(), "keep");

        q.clear();
        let big = "👩‍💻".repeat(40);
        assert!(q.paste(&big));
        assert!(q.text.len() <= MAX_QUERY_BYTES);
        assert_eq!(q.text.len() % "👩‍💻".len(), 0);
    }

    #[test]
    fn mouse_click_word_select_and_dead_key_display_mapping() {
        let mut q = Query::default();
        q.append("happy face");
        q.select_word_at(2);
        assert_eq!(q.selected(), "happy");
        assert!(q.dead('^'));
        assert_eq!(q.text, " face");
        let (shown, caret, sel, accent) = q.display();
        assert_eq!(shown, "^ face");
        assert_eq!(caret, 1);
        assert!(sel.is_empty());
        assert_eq!(accent, Some(0..1));
        assert_eq!(q.display_to_text(0), 0);
        assert_eq!(q.display_to_text(1), 0);
        assert_eq!(q.display_to_text(2), 1);
    }

    #[test]
    fn word_steps_move_to_word_ends_and_grapheme_steps_whole_clusters() {
        assert_eq!(step("kırmızı kalp", 15, true, true), 11);
        assert_eq!(step("kırmızı kalp", 0, false, true), 10);
        assert_eq!(step("kırmızı kalp", 10, false, true), 15);
        assert_eq!(step("kalp", 0, true, true), 0);
        assert_eq!(step("ae\u{301}x", 5, true, false), 4);
        assert_eq!(step("ae\u{301}x", 1, false, false), 4);
        assert_eq!(grapheme_stop("ae\u{301}x", 2), 4);
        assert_eq!(grapheme_stop("ae\u{301}x", 99), 5);
        assert_eq!(grapheme_stop("plain", 3), 3);
    }
}
