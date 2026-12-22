use gpui::{AnyElement, ElementId, IntoElement, ParentElement, SharedString, div, prelude::*};

use super::Click;
use crate::primitives::controls::{ButtonKind, FirstFocus, PushButton};
use crate::window::chrome::Chrome;

pub fn pill(
    c: &Chrome,
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    primary: bool,
    on_click: Click,
) -> AnyElement {
    first_pill(c, id, title, primary, None, Some(on_click))
}

pub(crate) fn first_pill(
    c: &Chrome,
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    primary: bool,
    first: Option<FirstFocus>,
    on_click: Option<Click>,
) -> AnyElement {
    let id: SharedString = id.into();
    let selector = id.to_string();
    div()
        .debug_selector(move || selector)
        .child(
            PushButton::new(ElementId::Name(id), title, c.p)
                .kind(if primary {
                    ButtonKind::Primary
                } else {
                    ButtonKind::Plain
                })
                .height(ardia_theme::tokens::pill_height::PROMPT)
                .first_focus(first)
                .when_some(on_click, |button, on_click| {
                    button.on_click(move |event, window, cx| on_click(event, window, cx))
                }),
        )
        .into_any_element()
}
