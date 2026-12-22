use ardia_theme::tokens::space;
use gpui::{AnyElement, IntoElement, ParentElement, SharedString, Styled, div, prelude::*};

use crate::msg::Msg;
use crate::primitives::controls::{ButtonKind, PushButton};
use crate::primitives::tokens::typography::TextRole;
use crate::scale::px;
use crate::site::parts::sym;
use crate::window::chrome::Chrome;

pub(super) fn chooser_link(
    c: &Chrome,
    id: &'static str,
    label: SharedString,
    then: Msg,
) -> AnyElement {
    div()
        .debug_selector(move || id.into())
        .child(
            PushButton::new(id, label, c.p)
                .kind(ButtonKind::Link)
                .on_click(c.emit.click(then)),
        )
        .into_any_element()
}

pub(super) fn help_link(c: &Chrome, label: &str, then: Msg) -> Option<AnyElement> {
    let link = chooser_link(c, "device-help", label.to_owned().into(), then);
    (!label.is_empty()).then(|| div().flex().child(link).into_any_element())
}

pub(super) fn notice(
    c: &Chrome,
    icon: &'static str,
    text: &'static str,
    link: Option<(&'static str, Msg)>,
) -> AnyElement {
    let p = c.p;
    div()
        .flex()
        .flex_row()
        .gap(px(space::M))
        .py(px(space::S))
        .child(sym(c, icon, 13., 18., p.text_secondary))
        .child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(space::XS))
                .child(
                    TextRole::Supporting
                        .apply(div())
                        .text_color(p.text_secondary)
                        .child(text),
                )
                .when_some(link, |this, (title, msg)| {
                    this.child(
                        PushButton::new("device-notice-link", title, p)
                            .kind(ButtonKind::Link)
                            .on_click(c.emit.click(msg)),
                    )
                }),
        )
        .into_any_element()
}
