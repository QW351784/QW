//! A link: a few words that open something (a page, a web site, another dialog), in the accent.

use gpui::{Div, ElementId, Role, SharedString, Stateful, StyleRefinement, div, prelude::*};

use super::ClickHandler;
use crate::a11y::A11yExt as _;
use crate::keynav::KeyStop;
use crate::theme;

/// A link: text in the accent ([`theme::signal`]), underlined under the pointer, in the size of
/// the text around it (set one with `.text_size(...)`). Screen readers read it as a link named by its text.
///
/// For a command that acts on what is shown, use a [`super::Button`]: a link goes somewhere.
#[derive(IntoElement)]
#[must_use]
pub struct Link {
    id: ElementId,
    label: SharedString,
    key_stop: bool,
    on_click: Option<ClickHandler>,
    refine: StyleRefinement,
}

impl Link {
    /// A link reading `label`. `id` is also the debug selector tests find it by.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            key_stop: false,
            on_click: None,
            refine: StyleRefinement::default(),
        }
    }

    /// The link as the `div` it draws, for what the app adds itself (a tooltip).
    pub fn into_div(self) -> Stateful<Div> {
        let Self {
            id,
            label,
            key_stop,
            on_click,
            refine,
        } = self;
        let selector = id.to_string();
        let mut el = div()
            .id(id)
            .debug_selector(move || selector)
            .a11y(Role::Link, label.clone())
            .when(key_stop, KeyStop::key_stop)
            .flex_none()
            .cursor_pointer()
            .text_color(theme::signal())
            .hover(Styled::underline)
            .when_some(on_click, |d, handler| {
                d.on_click(move |event, window, cx| handler(event, window, cx))
            })
            .child(label);
        el.style().refine(&refine);
        el
    }
}

styled_refine!(Link);

render_into_div!(Link);

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    use super::*;
    use crate::components::testing::{Count, aria, click, open, tab_and_press};

    fn counted(count: &Count) -> impl Fn() -> gpui::AnyElement + 'static {
        let count = count.clone();
        move || {
            let count = count.clone();
            Link::new("licenses", "Licenses")
                .key_stop()
                .on_click(move |_, _, _| count.hit())
                .into_any_element()
        }
    }

    #[gpui::test]
    fn a_click_opens_it(cx: &mut TestAppContext) {
        let count = Count::default();
        let cx = open(cx, counted(&count));
        click(cx, "licenses");
        assert_eq!(count.get(), 1);
    }

    #[gpui::test]
    fn enter_opens_a_key_stop(cx: &mut TestAppContext) {
        let count = Count::default();
        let cx = open(cx, counted(&count));
        tab_and_press(cx, "enter");
        assert_eq!(count.get(), 1);
    }

    #[gpui::test]
    fn screen_readers_read_a_link_by_its_text(cx: &mut TestAppContext) {
        let count = Count::default();
        let cx = open(cx, counted(&count));
        assert!(aria(cx, "Licenses").contains("\"role\": \"Link\""));
    }
}

key_stop_method!(Link);
click_handler_method!(Link);
