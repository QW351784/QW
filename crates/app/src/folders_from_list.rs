//! "New › Folders from a list": asks for folder names and creates them in one run.
//!
//! Names are separated by `|` (or one per line when pasted); the list is parsed and validated by
//! [`arke_core::new_folders::names_from_text`] before anything is created, so a bad name rejects
//! the whole list.

use gpui::{
    App, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable, KeyBinding,
    Subscription, Window, actions, div, prelude::*,
};
use rust_i18n::t;

use crate::a11y::A11yExt as _;
use crate::net_dialog::{field, label};
use crate::text_input::{InputEvent, TextInput};
use crate::theme;

actions!(folders_from_list, [FoldersFromListCancel]);

const CONTEXT: &str = "FoldersFromList";

pub(crate) fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new(
        "escape",
        FoldersFromListCancel,
        Some(CONTEXT),
    )]);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FoldersFromListEvent {
    /// The parsed, valid folder names.
    Submit(Vec<String>),
    Closed,
}

pub(crate) struct FoldersFromListDialog {
    input: Entity<TextInput>,
    error: Option<String>,
    focus: FocusHandle,
    _input: Subscription,
}

impl EventEmitter<FoldersFromListEvent> for FoldersFromListDialog {}

impl Focusable for FoldersFromListDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl FoldersFromListDialog {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            let mut input = TextInput::new("", cx);
            input.set_placeholder(t!("folders_from_list.placeholder").into_owned(), cx);
            input
        });
        let subscription = cx.subscribe_in(&input, window, Self::on_input);
        window.focus(&input.focus_handle(cx), cx);
        Self {
            input,
            error: None,
            focus: cx.focus_handle(),
            _input: subscription,
        }
    }

    fn on_input(
        &mut self,
        _: &Entity<TextInput>,
        event: &InputEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Confirm => self.submit(cx),
            InputEvent::Cancel => {
                if self.error.take().is_some() {
                    cx.notify();
                } else {
                    cx.emit(FoldersFromListEvent::Closed);
                }
            }
            InputEvent::Changed => {
                if self.error.take().is_some() {
                    cx.notify();
                }
            }
        }
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let text = self.input.read(cx).text().replace('|', "\n");
        match arke_core::new_folders::names_from_text(&text) {
            Ok(names) => {
                self.error = None;
                cx.emit(FoldersFromListEvent::Submit(names));
            }
            Err(error) => {
                self.error = Some(describe(&error));
                cx.notify();
            }
        }
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        cx.emit(FoldersFromListEvent::Closed);
    }
}

fn describe(error: &arke_core::new_folders::ListError) -> String {
    use arke_core::new_folders::ListError;
    match error {
        ListError::Empty => t!("folders_from_list.empty").into_owned(),
        ListError::Bad(name, why) => {
            t!("folders_from_list.bad", name = name, why = why.to_string()).into_owned()
        }
    }
}

impl Render for FoldersFromListDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::components::{Button, Dialog, DialogButtons, error_line};
        Dialog::new(
            "folders-from-list",
            t!("folders_from_list.title").into_owned(),
        )
        .key_context(CONTEXT)
        .focus_scope(&self.focus)
        .on_action(cx.listener(|this, _: &FoldersFromListCancel, _, cx| this.cancel(cx)))
        .child(
            div()
                .text_color(theme::text_muted())
                .child(t!("folders_from_list.intro").into_owned()),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(theme::s_4())
                .child(label(t!("folders_from_list.names").into_owned()))
                .child(field(&self.input, window, cx)),
        )
        .when(crate::a11y::active(), |d| {
            d.child(crate::a11y::end_label_scope())
        })
        .when_some(self.error.clone(), |d, error| {
            d.child(
                error_line(error.clone())
                    .id("folders-from-list-error")
                    .a11y_live(gpui::Role::Alert, error),
            )
        })
        .buttons(DialogButtons::new(
            Button::new(
                "folders-from-list-cancel",
                t!("confirm.cancel").into_owned(),
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.cancel(cx))),
            Button::new("folders-from-list-ok", t!("confirm.ok").into_owned())
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.submit(cx))),
        ))
    }
}
