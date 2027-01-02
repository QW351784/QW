//! Side-by-side line comparison of two selected files, through
//! [`arke_core::filediff::diff_lines`]. Read-only: it shows what changed, line by line.

use std::io;
use std::path::{Path, PathBuf};

use gpui::{
    App, ClickEvent, Context, EventEmitter, FocusHandle, Focusable, KeyBinding, Window, actions,
    div, prelude::*, px,
};
use rust_i18n::t;

use arke_core::filediff::{LineDiff, RowKind};

use crate::theme;

actions!(file_diff, [FileDiffClose]);

const CONTEXT: &str = "FileDiff";
const MAX_BYTES: u64 = 512 * 1024;
const MAX_ROWS: usize = 4000;

pub(crate) fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", FileDiffClose, Some(CONTEXT))]);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FileDiffEvent {
    Closed,
}

pub(crate) struct FileDiffDialog {
    left_name: String,
    right_name: String,
    left_path: PathBuf,
    right_path: PathBuf,
    left_text: String,
    right_text: String,
    left: Vec<String>,
    right: Vec<String>,
    hunk: usize,
    diff: LineDiff,
    byte_at: Option<u64>,
    problem: Option<String>,
    focus: FocusHandle,
}

impl EventEmitter<FileDiffEvent> for FileDiffDialog {}

impl Focusable for FileDiffDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn read_text(path: &Path) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err(t!("file_diff.not_file").into_owned());
    }
    if meta.len() > MAX_BYTES {
        return Err(t!("file_diff.too_large").into_owned());
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    if bytes.contains(&0) {
        return Err(t!("file_diff.binary").into_owned());
    }
    String::from_utf8(bytes).map_err(|_| t!("file_diff.not_utf8").into_owned())
}

fn name_of(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

impl FileDiffDialog {
    pub(crate) fn new(
        left: PathBuf,
        right: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let left_name = name_of(&left);
        let right_name = name_of(&right);
        let mut problem = None;
        let mut left_text = String::new();
        let mut right_text = String::new();
        let mut left_lines = Vec::new();
        let mut right_lines = Vec::new();
        match (read_text(&left), read_text(&right)) {
            (Ok(a), Ok(b)) => {
                left_lines = a.lines().map(str::to_owned).collect();
                right_lines = b.lines().map(str::to_owned).collect();
                left_text = a;
                right_text = b;
            }
            (Err(e), _) | (_, Err(e)) => problem = Some(e),
        }
        let diff = if problem.is_none() {
            arke_core::filediff::diff_lines(&left_lines, &right_lines, &|| false)
                .unwrap_or_else(LineDiff::default)
        } else {
            LineDiff::default()
        };
        let dialog = Self {
            left_name,
            right_name,
            left_path: left,
            right_path: right,
            left_text,
            right_text,
            left: left_lines,
            right: right_lines,
            diff,
            hunk: 0,
            byte_at: None,
            problem,
            focus: cx.focus_handle(),
        };
        window.focus(&dialog.focus, cx);
        dialog
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        cx.emit(FileDiffEvent::Closed);
    }

    fn recompute(&mut self) {
        self.left = self.left_text.lines().map(str::to_owned).collect();
        self.right = self.right_text.lines().map(str::to_owned).collect();
        self.diff = arke_core::filediff::diff_lines(&self.left, &self.right, &|| false)
            .unwrap_or_else(LineDiff::default);
        self.hunk = self.hunk.min(self.diff.hunks.len().saturating_sub(1));
        self.byte_at = None;
    }

    /// Moves to the first byte where the two files differ, or to the next difference after the
    /// one last shown, through `filediff::first_difference`/`next_difference`. The matching line
    /// block is selected.
    fn scan_bytes(&mut self, next: bool, cx: &mut Context<Self>) {
        use arke_core::filediff::{first_difference, next_difference};
        let run = || -> io::Result<Option<u64>> {
            let mut left = std::fs::File::open(&self.left_path)?;
            let mut right = std::fs::File::open(&self.right_path)?;
            let never = || false;
            match (next, self.byte_at) {
                (true, Some(at)) => next_difference(&mut left, &mut right, at, &never),
                _ => first_difference(&mut left, &mut right, &never),
            }
        };
        match run() {
            Ok(Some(offset)) => {
                self.byte_at = Some(offset);
                self.select_hunk_at_byte(offset);
                self.problem = None;
            }
            Ok(None) => {
                self.byte_at = None;
                self.problem = Some(t!("file_diff.same_bytes").into_owned());
            }
            Err(error) => {
                self.problem =
                    Some(t!("file_diff.save_failed", error = error.to_string()).into_owned());
            }
        }
        cx.notify();
    }

    /// Selects the changed block whose starting byte offset is nearest before `offset`.
    fn select_hunk_at_byte(&mut self, offset: u64) {
        let starts = |text: &str, line: u32| -> u64 {
            text.split_inclusive('\n')
                .take(line as usize)
                .map(|l| l.len() as u64)
                .sum()
        };
        let mut best: Option<(u64, usize)> = None;
        for (ix, &row_ix) in self.diff.hunks.iter().enumerate() {
            let Some(row) = self.diff.rows.get(row_ix) else {
                continue;
            };
            let mut at: Option<u64> = None;
            if let Some(line) = row.left {
                let v = starts(&self.left_text, line);
                at = Some(at.map_or(v, |a: u64| a.min(v)));
            }
            if let Some(line) = row.right {
                let v = starts(&self.right_text, line);
                at = Some(at.map_or(v, |a: u64| a.min(v)));
            }
            if let Some(at) = at
                && at <= offset
                && best.is_none_or(|(b, _)| at >= b)
            {
                best = Some((at, ix));
            }
        }
        if let Some((_, ix)) = best {
            self.hunk = ix;
        }
    }

    fn copy_hunk(&mut self, from: arke_core::filediff::Side, cx: &mut Context<Self>) {
        use arke_core::filediff::{Side, copy_block};
        if self.hunk >= self.diff.hunks.len() {
            return;
        }
        let Some(updated) = copy_block(
            &self.left_text,
            &self.right_text,
            &self.diff,
            self.hunk,
            from,
        ) else {
            return;
        };
        let (path, text) = match from {
            Side::Left => (&self.right_path, updated),
            Side::Right => (&self.left_path, updated),
        };
        if let Err(error) = arke_core::atomic_file::write_atomic(path, &text) {
            self.problem =
                Some(t!("file_diff.save_failed", error = error.to_string()).into_owned());
            cx.notify();
            return;
        }
        match from {
            Side::Left => self.right_text = text,
            Side::Right => self.left_text = text,
        }
        self.problem = None;
        self.recompute();
        cx.notify();
    }

    fn line<'a>(lines: &'a [String], number: Option<u32>) -> &'a str {
        number
            .and_then(|n| lines.get(n as usize))
            .map_or("", String::as_str)
    }
}

impl Render for FileDiffDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::components::{Button, Dialog};
        let title = t!(
            "file_diff.title",
            left = self.left_name,
            right = self.right_name
        )
        .into_owned();
        let mut body = div()
            .id("file-diff-body")
            .flex()
            .flex_col()
            .max_h(px(480.))
            .overflow_y_scroll()
            .border_1()
            .border_color(theme::line())
            .rounded(theme::r_8());
        if let Some(problem) = &self.problem {
            body = body.child(
                div()
                    .px(theme::s_12())
                    .py(theme::s_12())
                    .text_color(theme::danger())
                    .child(problem.clone()),
            );
        } else if self.diff.is_same() {
            body = body.child(
                div()
                    .px(theme::s_12())
                    .py(theme::s_12())
                    .text_color(theme::text_muted())
                    .child(t!("file_diff.same").into_owned()),
            );
        } else {
            let rows = self.diff.rows.iter().take(MAX_ROWS);
            body = body.children(rows.map(|row| {
                let left = Self::line(&self.left, row.left);
                let right = Self::line(&self.right, row.right);
                let tint = match row.kind {
                    RowKind::Same => theme::paper(),
                    RowKind::Changed => theme::diff_wash(theme::diff_changed()),
                    RowKind::Removed => theme::diff_wash(theme::danger()),
                    RowKind::Added => theme::diff_wash(theme::diff_unique()),
                };
                let row_id = format!(
                    "diff-{}-{}",
                    row.left.map_or("-".to_owned(), |n| n.to_string()),
                    row.right.map_or("-".to_owned(), |n| n.to_string())
                );
                div()
                    .id(row_id)
                    .flex()
                    .flex_row()
                    .bg(tint)
                    .border_b_1()
                    .border_color(theme::line())
                    .child(
                        div()
                            .w(px(48.))
                            .px(theme::s_4())
                            .text_color(theme::text_subtle())
                            .child(row.left.map_or(String::new(), |n| (n + 1).to_string())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .px(theme::s_4())
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .child(left.to_owned()),
                    )
                    .child(div().w(px(1.)).h_full().bg(theme::line()))
                    .child(
                        div()
                            .w(px(48.))
                            .px(theme::s_4())
                            .text_color(theme::text_subtle())
                            .child(row.right.map_or(String::new(), |n| (n + 1).to_string())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .px(theme::s_4())
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .child(right.to_owned()),
                    )
            }));
            if self.diff.rows.len() > MAX_ROWS {
                body = body.child(
                    div()
                        .px(theme::s_12())
                        .py(theme::s_8())
                        .text_color(theme::text_muted())
                        .child(t!("file_diff.truncated").into_owned()),
                );
            }
        }
        Dialog::new("file-diff", title)
            .key_context(CONTEXT)
            .focus_scope(&self.focus)
            .on_action(cx.listener(|this, _: &FileDiffClose, _, cx| this.close(cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme::s_8())
                    .child(
                        div().flex_1().text_color(theme::text_muted()).child(
                            t!(
                                "file_diff.summary",
                                removed = self.diff.removed,
                                added = self.diff.added
                            )
                            .into_owned(),
                        ),
                    )
                    .when(!self.diff.hunks.is_empty(), |d| {
                        let total = self.diff.hunks.len();
                        let hunk = self.hunk;
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(theme::s_4())
                                .child(Button::new("diff-prev", "‹").on_click(cx.listener(
                                    move |this, _: &ClickEvent, _, cx| {
                                        this.hunk = if this.hunk == 0 {
                                            total.saturating_sub(1)
                                        } else {
                                            this.hunk - 1
                                        };
                                        cx.notify();
                                    },
                                )))
                                .child(div().text_color(theme::text_muted()).child(format!(
                                    "{}/{}",
                                    hunk + 1,
                                    total
                                )))
                                .child(Button::new("diff-next", "›").on_click(cx.listener(
                                    move |this, _: &ClickEvent, _, cx| {
                                        this.hunk = (this.hunk + 1) % total.max(1);
                                        cx.notify();
                                    },
                                )))
                                .child(
                                    Button::new(
                                        "diff-left-to-right",
                                        t!("file_diff.copy_to_right").into_owned(),
                                    )
                                    .on_click(cx.listener(
                                        |this, _: &ClickEvent, _, cx| {
                                            this.copy_hunk(arke_core::filediff::Side::Left, cx);
                                        },
                                    )),
                                )
                                .child(
                                    Button::new(
                                        "diff-right-to-left",
                                        t!("file_diff.copy_to_left").into_owned(),
                                    )
                                    .on_click(cx.listener(
                                        |this, _: &ClickEvent, _, cx| {
                                            this.copy_hunk(arke_core::filediff::Side::Right, cx);
                                        },
                                    )),
                                )
                                .child(
                                    Button::new(
                                        "diff-byte-first",
                                        t!("file_diff.byte_first").into_owned(),
                                    )
                                    .on_click(cx.listener(
                                        |this, _: &ClickEvent, _, cx| {
                                            this.scan_bytes(false, cx);
                                        },
                                    )),
                                )
                                .child(
                                    Button::new(
                                        "diff-byte-next",
                                        t!("file_diff.byte_next").into_owned(),
                                    )
                                    .on_click(cx.listener(
                                        |this, _: &ClickEvent, _, cx| {
                                            this.scan_bytes(true, cx);
                                        },
                                    )),
                                ),
                        )
                    }),
            )
            .child(body)
            .when(crate::a11y::active(), |d| {
                d.child(crate::a11y::end_label_scope())
            })
            .child(
                div().flex().justify_end().child(
                    Button::new("file-diff-ok", t!("confirm.ok").into_owned())
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close(cx))),
                ),
            )
    }
}
