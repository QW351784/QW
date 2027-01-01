//! The Recycle Bin settings dialog: per-drive immediate deletion and the confirmation check box,
//! driven by `arke_core::recycle_bin` (`initial_edit`, `plan`, `save`).

use gpui::{
    App, ClickEvent, Context, EventEmitter, FocusHandle, Focusable, KeyBinding, SharedString,
    Window, actions, div, prelude::*,
};
use rust_i18n::t;
use std::sync::Arc;

use arke_core::recycle_bin::{
    BinSettings, BinSettingsEdit, BinSettingsStore, Problem, SaveOutcome, initial_edit, save,
};

use crate::theme;

actions!(bin_settings, [BinSettingsClose]);

const CONTEXT: &str = "BinSettings";

pub(crate) fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", BinSettingsClose, Some(CONTEXT))]);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BinSettingsEvent {
    Closed,
    Saved(usize, bool),
}

pub(crate) struct BinSettingsDialog {
    now: BinSettings,
    edit: BinSettingsEdit,
    store: Arc<dyn BinSettingsStore>,
    error: Option<String>,
    focus: FocusHandle,
}

impl EventEmitter<BinSettingsEvent> for BinSettingsDialog {}

impl Focusable for BinSettingsDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl BinSettingsDialog {
    pub(crate) fn new(
        now: BinSettings,
        store: Arc<dyn BinSettingsStore>,
        cx: &mut Context<Self>,
    ) -> Self {
        let edit = initial_edit(&now);
        let dialog = Self {
            now,
            edit,
            store,
            error: None,
            focus: cx.focus_handle(),
        };
        dialog
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        cx.emit(BinSettingsEvent::Closed);
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        match save(self.store.as_ref(), &self.now, &self.edit) {
            Ok(SaveOutcome::Unchanged) => {
                self.error = None;
                cx.emit(BinSettingsEvent::Closed);
            }
            Ok(SaveOutcome::Saved { volumes, confirm }) => {
                self.error = None;
                cx.emit(BinSettingsEvent::Saved(volumes, confirm));
            }
            Err(e) => {
                self.error = Some(match e {
                    arke_core::recycle_bin::SaveError::Invalid(problems) => problems
                        .into_iter()
                        .map(|(i, p)| {
                            let drive = self
                                .now
                                .volumes
                                .get(i)
                                .map_or_else(String::new, |v| v.label.clone());
                            let why = match p {
                                Problem::NotANumber => t!("recycle.bin_bad_number").into_owned(),
                                Problem::TooSmall => t!("recycle.bin_too_small").into_owned(),
                                Problem::TooBig(max) => {
                                    t!("recycle.bin_too_big", max = max).into_owned()
                                }
                            };
                            format!("{drive}: {why}")
                        })
                        .collect::<Vec<_>>()
                        .join("; "),
                    arke_core::recycle_bin::SaveError::Failed(e) => e,
                });
                cx.notify();
            }
        }
    }
}

impl Render for BinSettingsDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::components::{Button, CheckState, Checkbox, Dialog};
        let handle = cx.entity();
        let rows: Vec<_> = self
            .now
            .volumes
            .iter()
            .enumerate()
            .map(|(i, volume)| {
                let on = self
                    .edit
                    .volumes
                    .get(i)
                    .is_some_and(|v| v.remove_immediately);
                div()
                    .id(("bin-volume", i))
                    .flex()
                    .items_center()
                    .gap(theme::s_8())
                    .py(theme::s_4())
                    .child(
                        div()
                            .w(theme::scaled_px(44.))
                            .flex_none()
                            .font_weight(theme::FW_STRONG)
                            .child(volume.label.clone()),
                    )
                    .child(
                        Checkbox::new(
                            SharedString::from(format!("bin-remove-{i}")),
                            t!("recycle.bin_remove_now").into_owned(),
                            if on {
                                CheckState::Checked
                            } else {
                                CheckState::Unchecked
                            },
                        )
                        .on_toggle({
                            let handle = handle.clone();
                            move |checked, _, cx| {
                                handle.update(cx, |this: &mut Self, cx| {
                                    if let Some(v) = this.edit.volumes.get_mut(i) {
                                        v.remove_immediately = checked;
                                    }
                                    this.error = None;
                                    cx.notify();
                                });
                            }
                        }),
                    )
                    .into_any_element()
            })
            .collect();
        Dialog::new("bin-settings", t!("recycle.bin_settings").into_owned())
            .key_context(CONTEXT)
            .focus_scope(&self.focus)
            .on_action(cx.listener(|this, _: &BinSettingsClose, _, cx| this.close(cx)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(theme::s_6())
                    .children(rows)
                    .child(
                        Checkbox::new(
                            "bin-confirm-delete",
                            t!("recycle.bin_confirm").into_owned(),
                            if self.edit.confirm_delete {
                                CheckState::Checked
                            } else {
                                CheckState::Unchecked
                            },
                        )
                        .on_toggle({
                            let handle = handle.clone();
                            move |checked, _, cx| {
                                handle.update(cx, |this: &mut Self, cx| {
                                    if !this.now.confirm_locked {
                                        this.edit.confirm_delete = checked;
                                        this.error = None;
                                        cx.notify();
                                    }
                                });
                            }
                        }),
                    )
                    .when_some(self.error.clone(), |d, error| {
                        d.child(
                            div()
                                .text_size(theme::fs_12())
                                .text_color(theme::danger())
                                .child(error),
                        )
                    }),
            )
            .when(crate::a11y::active(), |d| {
                d.child(crate::a11y::end_label_scope())
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(theme::s_8())
                    .child(
                        Button::new("bin-settings-cancel", t!("confirm.cancel").into_owned())
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close(cx))),
                    )
                    .child(
                        Button::new("bin-settings-save", t!("confirm.ok").into_owned())
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.submit(cx))),
                    ),
            )
    }
}
