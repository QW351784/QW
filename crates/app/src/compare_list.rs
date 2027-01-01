//! The list of deeper differences found by the recursive folder comparison (`treecompare`).

use gpui::{
    App, ClickEvent, Context, EventEmitter, FocusHandle, Focusable, KeyBinding, Window, actions,
    div, prelude::*,
};
use rust_i18n::t;

use arke_core::panecompare::Mark;

use crate::theme;

actions!(compare_list, [CompareListClose]);

const CONTEXT: &str = "CompareList";

pub(crate) fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", CompareListClose, Some(CONTEXT))]);
}

/// One differing item below the two compared folders, already owned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CompareEntry {
    pub(crate) key: String,
    pub(crate) left_mark: Option<Mark>,
    pub(crate) right_mark: Option<Mark>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CompareListEvent {
    Closed,
}

pub(crate) struct CompareListDialog {
    entries: Vec<CompareEntry>,
    focus: FocusHandle,
}

impl EventEmitter<CompareListEvent> for CompareListDialog {}

impl Focusable for CompareListDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl CompareListDialog {
    pub(crate) fn new(
        entries: Vec<CompareEntry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let dialog = Self {
            entries,
            focus: cx.focus_handle(),
        };
        window.focus(&dialog.focus, cx);
        dialog
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        cx.emit(CompareListEvent::Closed);
    }

    fn badge(mark: Option<Mark>) -> String {
        match mark {
            Some(Mark::Unique) => t!("compare.only_here").into_owned(),
            Some(Mark::Newer) => t!("compare.newer").into_owned(),
            Some(Mark::Older) => t!("compare.older").into_owned(),
            Some(
                Mark::Differs | Mark::KindDiffers | Mark::ContentDiffers | Mark::DiffersInside,
            ) => t!("compare.differs").into_owned(),
            None => String::new(),
        }
    }
}

impl Render for CompareListDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::components::{Button, Dialog};
        let rows: Vec<_> = self
            .entries
            .iter()
            .map(|entry| {
                let mark = entry.left_mark.or(entry.right_mark);
                div()
                    .flex()
                    .items_center()
                    .gap(theme::s_8())
                    .px(theme::s_8())
                    .py(theme::s_4())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis_start()
                            .text_color(theme::text_muted())
                            .child(entry.key.replace('\\', " / ")),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_color(theme::text_subtle())
                            .child(Self::badge(mark)),
                    )
                    .into_any_element()
            })
            .collect();
        Dialog::new("compare-list", t!("compare.list_title").into_owned())
            .key_context(CONTEXT)
            .focus_scope(&self.focus)
            .on_action(cx.listener(|this, _: &CompareListClose, _, cx| this.close(cx)))
            .child(
                div()
                    .text_color(theme::text_muted())
                    .child(tn!("compare.list_count", self.entries.len()).into_owned()),
            )
            .child(
                div()
                    .id("compare-list-rows")
                    .flex()
                    .flex_col()
                    .max_h(theme::scaled_px(360.))
                    .overflow_y_scroll()
                    .children(rows),
            )
            .when(crate::a11y::active(), |d| {
                d.child(crate::a11y::end_label_scope())
            })
            .child(
                div().flex().justify_end().child(
                    Button::new("compare-list-close", t!("confirm.ok").into_owned())
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close(cx))),
                ),
            )
    }
}
