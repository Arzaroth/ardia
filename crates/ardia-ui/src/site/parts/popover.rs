use ardia_theme::tokens::radius;
use gpui::{AnyElement, ElementId, ParentElement, Styled, div, prelude::*};

use super::{Click, PANEL_CLOSE_OFFSET};
use crate::primitives::controls::{CloseButton, FirstFocus};
use crate::scale::px;
use crate::window::chrome::Chrome;

pub fn prompt_popover(
    c: &Chrome,
    id: impl Into<ElementId>,
    width: f32,
    body: AnyElement,
    close: Option<Click>,
) -> crate::primitives::controls::PagePanel {
    closable_popover(c, id, width, body, close.map(|close| (close, None)))
}

pub(crate) fn closable_popover(
    c: &Chrome,
    id: impl Into<ElementId>,
    width: f32,
    body: AnyElement,
    close: Option<(Click, Option<FirstFocus>)>,
) -> crate::primitives::controls::PagePanel {
    let p = c.p;
    p.popover_panel(id, radius::card())
        .w(px(width))
        .relative()
        .text_color(p.text)
        .child(body)
        .when_some(close, |this, (close, first)| {
            this.child(
                div()
                    .absolute()
                    .top(px(PANEL_CLOSE_OFFSET))
                    .right(px(PANEL_CLOSE_OFFSET))
                    .child(
                        CloseButton::new("prompt-dismiss", p)
                            .first_focus(first)
                            .on_click(move |event, window, cx| close(event, window, cx)),
                    ),
            )
        })
}
