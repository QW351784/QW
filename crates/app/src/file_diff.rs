//! Side-by-side line comparison of two selected files, through
//! [`arke_core::filediff::diff_lines`]. Read-only: it shows what changed, line by line.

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
    left: Vec<String>,
    right: Vec<String>,
    diff: LineDiff,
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
        let mut left_lines = Vec::new();
        let mut right_lines = Vec::new();
        match (read_text(&left), read_text(&right)) {
            (Ok(a), Ok(b)) => {
                left_lines = a.lines().map(str::to_owned).collect();
                right_lines = b.lines().map(str::to_owned).collect();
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
            left: left_lines,
            right: right_lines,
            diff,
            problem,
            focus: cx.focus_handle(),
        };
        window.focus(&dialog.focus, cx);
        dialog
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        cx.emit(FileDiffEvent::Closed);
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
                div().text_color(theme::text_muted()).child(
                    t!(
                        "file_diff.summary",
                        removed = self.diff.removed,
                        added = self.diff.added
                    )
                    .into_owned(),
                ),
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
