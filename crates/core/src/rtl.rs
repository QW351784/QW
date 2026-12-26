//! Right-to-left text display and rename-box marks: isolates around file names and paths so
//! adjacent Arabic segments do not swap around separators, capacity and size lines that keep
//! numbers with their units, and stripping only the isolate pair the rename box added.
//!
//! Ported from RustyFiles `rf-app/src/rtl.rs` (MIT). GPUI column-edge placement and input state
//! updates stay in the app.

#![forbid(unsafe_code)]

/// Whether `text` contains any right-to-left character (Arabic, Hebrew, Syriac, Thaana, NKo,
/// presentation forms and RTL historic scripts).
#[must_use]
pub fn has_rtl(text: &str) -> bool {
    text.chars().any(is_rtl_char)
}

fn is_rtl_char(c: char) -> bool {
    matches!(c,
        '\u{0590}'..='\u{05FF}'
        | '\u{0600}'..='\u{06FF}'
        | '\u{0700}'..='\u{074F}'
        | '\u{0750}'..='\u{077F}'
        | '\u{0780}'..='\u{07BF}'
        | '\u{07C0}'..='\u{08FF}'
        | '\u{FB1D}'..='\u{FDFF}'
        | '\u{FE70}'..='\u{FEFF}'
        | '\u{10800}'..='\u{10FFF}'
        | '\u{1E800}'..='\u{1EFFF}'
    )
}

/// Whether the first strong character of `text` is right-to-left. Digits, punctuation and
/// whitespace are skipped; a Latin/Greek/Cyrillic letter is strong left-to-right; no strong
/// character at all answers false.
#[must_use]
pub fn first_strong_is_rtl(text: &str) -> bool {
    for c in text.chars() {
        if is_rtl_char(c) {
            return true;
        }
        if c.is_alphabetic() {
            return false;
        }
    }
    false
}

/// Isolate each component only in the displayed copy. Adjacent Arabic folder names otherwise
/// swap places around neutral separators in a single text run.
#[must_use]
pub fn display_path(path: &str) -> String {
    if !has_rtl(path) || !path.contains(['\\', '/']) {
        return path.to_owned();
    }
    let mut out = String::from("\u{200e}");
    for ch in path.chars() {
        if matches!(ch, '\\' | '/') {
            out.push('\u{200e}');
            out.push(ch);
            out.push('\u{200e}');
        } else {
            out.push(ch);
        }
    }
    out
}

/// Wraps `text` in a right-to-left isolate when its first strong character is RTL; text already
/// wrapped in one is returned unchanged.
#[must_use]
pub fn display_text(text: &str) -> String {
    if text.starts_with('\u{2067}') && text.ends_with('\u{2069}') {
        return text.to_owned();
    }
    if first_strong_is_rtl(text) {
        format!("\u{2067}{text}\u{2069}")
    } else {
        text.to_owned()
    }
}

/// The text a rename box holds for `name` and the byte offset of the name inside it. The box
/// holds the same isolate the committed row shows the name in.
#[must_use]
pub fn edit_text(name: &str) -> (String, usize) {
    if first_strong_is_rtl(name) {
        (format!("\u{2067}{name}\u{2069}"), '\u{2067}'.len_utf8())
    } else {
        (name.to_owned(), 0)
    }
}

/// `text` from a rename box with the isolate pair of [`edit_text`] taken out. The pair guides the
/// layout only and must never reach the file name itself; isolate marks that are part of the
/// name stay.
#[must_use]
pub fn strip_edit_marks(text: &str) -> String {
    let mut name = text.to_owned();
    for at in box_marks(text).into_iter().rev() {
        name.remove(at);
    }
    name
}

/// Byte offsets, in order, of the marks in `text` that are the box's own.
fn box_marks(text: &str) -> Vec<usize> {
    let last = text.len().saturating_sub('\u{2069}'.len_utf8());
    if text.starts_with('\u{2067}') && text.ends_with('\u{2069}') {
        return vec![0, last];
    }
    let mut open = Vec::new();
    for (at, c) in text.char_indices() {
        match c {
            '\u{2066}' | '\u{2067}' | '\u{2068}' => open.push((at, c)),
            '\u{2069}' => {
                let Some((from, mark)) = open.pop() else {
                    continue;
                };
                if mark != '\u{2067}' || !first_strong_is_rtl(&text[from + mark.len_utf8()..at]) {
                    continue;
                }
                let before = &text[..from];
                let own_tail = before.ends_with(char::is_whitespace) && !before.trim().is_empty();
                if from == 0 || (at == last && !own_tail) {
                    return vec![from, at];
                }
            }
            _ => {}
        }
    }
    let opens = text
        .chars()
        .filter(|c| matches!(c, '\u{2066}' | '\u{2067}' | '\u{2068}'))
        .count();
    let closes = text.chars().filter(|c| *c == '\u{2069}').count();
    if opens > closes && text.starts_with('\u{2067}') {
        return vec![0];
    }
    if closes > opens && text.ends_with('\u{2069}') {
        return vec![last];
    }
    Vec::new()
}

/// The drive card capacity line with its free word between the two sizes. Each size keeps its own
/// left-to-right isolate; the whole line takes an RTL isolate when the free word needs one.
#[must_use]
pub fn capacity_line(free: &str, free_word: &str, total: &str) -> String {
    if has_rtl(free_word) && !first_strong_is_rtl(free) {
        format!("\u{2067}\u{2066}{free}\u{2069} {free_word} / \u{2066}{total}\u{2069}\u{2069}")
    } else {
        format!("{free} {free_word} / {total}")
    }
}

/// A size for a line that opens with a Latin path or name. An RTL size is embedded right-to-left
/// (U+202B, U+202C) so an Arabic unit stays with its number.
#[must_use]
pub fn size_after_name(size: &str) -> String {
    if first_strong_is_rtl(size) {
        format!("\u{202B}{size}\u{202C}")
    } else {
        size.to_owned()
    }
}

/// How much wider a drag of its handle from `from` to `to` makes a column. The pointer's place
/// is never mirrored, and right to left a column grows to the left.
#[must_use]
pub fn widened(from: f32, to: f32, rtl: bool) -> f32 {
    if rtl { from - to } else { to - from }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_paths_keep_disk_order() {
        for path in [
            r"C:\مشاريع\العميل\Logo-v2.psd",
            r"\\server\Share\حساب\تقرير 2026.pdf",
            "/tmp/صور/ملف/",
        ] {
            let label = display_path(path);
            assert_eq!(label.replace('\u{200e}', ""), path);
            assert_eq!(
                label.matches('\u{200e}').count(),
                1 + 2 * path.matches(['\\', '/']).count()
            );
        }
        assert_eq!(display_path(r"C:\Users\demo"), r"C:\Users\demo");
    }

    #[test]
    fn dragging_a_column_edge_outwards_widens_it_in_both_directions() {
        assert_eq!(widened(100., 140., false), 40.);
        assert_eq!(widened(100., 60., true), 40.);
        assert_eq!(widened(100., 140., true), -40.);
    }

    #[test]
    fn isolates_only_rtl_first_strong_display_text() {
        assert_eq!(display_text("سلام"), "\u{2067}سلام\u{2069}");
        assert_eq!(display_text("\u{2067}سلام\u{2069}"), "\u{2067}سلام\u{2069}");
        assert_eq!(display_text("Folder سلام"), "Folder سلام");
        assert_eq!(display_text("123 سلام"), "\u{2067}123 سلام\u{2069}");
    }

    #[test]
    fn a_rename_box_holds_the_row_isolate_and_gives_the_name_back() {
        let (shown, offset) = edit_text("سلام.mp4");
        assert_eq!(shown, "\u{2067}سلام.mp4\u{2069}");
        assert_eq!(offset, 3);
        assert_eq!(strip_edit_marks(&shown), "سلام.mp4");
        let (shown, offset) = edit_text("clip.mp4");
        assert_eq!((shown.as_str(), offset), ("clip.mp4", 0));
        assert_eq!(strip_edit_marks(&shown), "clip.mp4");
    }

    #[test]
    fn a_rename_box_gives_back_a_name_with_its_own_isolate_marks() {
        for name in [
            "\u{2067}سلام\u{2069}.mp4",
            "سلام \u{2066}clip\u{2069}.mp4",
            "clip \u{2067}سلام\u{2069}.mp4",
            "\u{2066}clip\u{2069}.mp4",
        ] {
            let (shown, _) = edit_text(name);
            assert_eq!(strip_edit_marks(&shown), name, "{name:?}");
        }
    }

    #[test]
    fn half_of_the_boxes_pair_never_reaches_the_name() {
        assert_eq!(strip_edit_marks("\u{2067}سلام.mp4"), "سلام.mp4");
        assert_eq!(strip_edit_marks("سلام.mp4\u{2069}"), "سلام.mp4");
        assert_eq!(
            strip_edit_marks("\u{2067}سلام \u{2066}clip\u{2069}.mp4"),
            "سلام \u{2066}clip\u{2069}.mp4"
        );
        assert_eq!(strip_edit_marks("clip.mp4"), "clip.mp4");
        assert_eq!(
            strip_edit_marks("clip \u{2067}سلام\u{2069}.mp4"),
            "clip \u{2067}سلام\u{2069}.mp4"
        );
    }

    #[test]
    fn text_typed_outside_the_boxes_pair_does_not_save_the_marks() {
        assert_eq!(strip_edit_marks("\u{2067}ملف.txt\u{2069}1"), "ملف.txt1");
        assert_eq!(strip_edit_marks("x\u{2067}ملف.txt\u{2069}"), "xملف.txt");
        assert_eq!(strip_edit_marks(" \u{2067}ملف.txt\u{2069}"), " ملف.txt");
        assert_eq!(
            strip_edit_marks("clip \u{2067}سلام\u{2069}"),
            "clip \u{2067}سلام\u{2069}"
        );
    }

    #[test]
    fn a_capacity_line_keeps_each_size_with_its_unit_in_arabic() {
        assert_eq!(
            capacity_line("120 GB", "فارغ", "1.00 TB"),
            "\u{2067}\u{2066}120 GB\u{2069} فارغ / \u{2066}1.00 TB\u{2069}\u{2069}"
        );
        assert_eq!(
            capacity_line("120 GB", "free", "1.00 TB"),
            "120 GB free / 1.00 TB"
        );
    }

    #[test]
    fn a_capacity_line_with_arabic_units_needs_no_marks() {
        assert_eq!(
            capacity_line("120 غيغابايت", "فارغ", "1.00 تيرابايت"),
            "120 غيغابايت فارغ / 1.00 تيرابايت"
        );
    }

    #[test]
    fn a_size_after_a_latin_name_is_embedded_only_with_an_arabic_unit() {
        assert_eq!(
            size_after_name("3.70 غيغابايت"),
            "\u{202B}3.70 غيغابايت\u{202C}"
        );
        assert_eq!(size_after_name("3.70 GB"), "3.70 GB");
        assert_eq!(size_after_name("3,70 ГБ"), "3,70 ГБ");
    }
}
