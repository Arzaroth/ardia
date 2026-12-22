use gpui::{
    AnyElement, App, IntoElement, KeyDownEvent, ParentElement, RenderOnce, ScrollHandle, Styled,
    Window, div, prelude::*,
};

use ardia_theme::layout::panel;
use ardia_theme::tokens::{radius, space};

use super::keys::prompts_answer_keys;
use crate::msg::{Emit, Msg};
use crate::primitives::a11y::{Accessible, Role};
use crate::primitives::controls::{focus_ring, keyboard_focus};
use crate::scale::px;
use crate::site::SiteMsg;
use crate::window::chrome::Chrome;

const ID: &str = "device-options";

#[derive(IntoElement)]
pub(super) struct DeviceList {
    rows: Vec<AnyElement>,
    picks: Vec<i32>,
    selected: Option<i32>,
    chooser: i32,
    answers_keys: bool,
    accent: gpui::Hsla,
    emit: Emit,
}

#[derive(Default)]
struct Scrolled {
    to: ScrollHandle,
}

impl DeviceList {
    pub fn new(
        c: &Chrome,
        chooser: i32,
        rows: Vec<AnyElement>,
        picks: Vec<i32>,
        selected: Option<i32>,
    ) -> Self {
        DeviceList {
            answers_keys: prompts_answer_keys(c) && !rows.is_empty(),
            rows,
            picks,
            selected,
            chooser,
            accent: c.p.form_accent,
            emit: c.emit.clone(),
        }
    }
}

fn moved_to(key: &str, at: Option<usize>, count: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    match key {
        "down" => Some(at.map_or(0, |at| (at + 1).min(last))),
        "up" => Some(at.map_or(0, |at| at.saturating_sub(1))),
        "home" => Some(0),
        "end" => Some(last),
        _ => None,
    }
}

impl RenderOnce for DeviceList {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let list = div()
            .id(ID)
            .a11y(Role::ListBox, "Devices")
            .max_h(px(200.))
            .min_h(px(0.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(space::XXS))
            .children(self.rows);
        if !self.answers_keys {
            return list.mx(px(-panel::INSET)).into_any_element();
        }
        let focus = keyboard_focus(&ID.into(), true, window, cx);
        let kept = window.use_keyed_state("device-options-scroll", cx, |_, _| Scrolled::default());
        let scroll = kept.read(cx).to.clone();
        let focused = focus.is_focused(window);
        let Self {
            picks,
            selected,
            chooser,
            emit,
            ..
        } = self;
        let follow = scroll.clone();
        div()
            .relative()
            .mx(px(-panel::INSET))
            .min_h(px(0.))
            .flex()
            .flex_col()
            .child(list.track_scroll(&scroll).track_focus(&focus).on_key_down(
                move |event: &KeyDownEvent, window, cx| {
                    if event.keystroke.modifiers.modified() {
                        return;
                    }
                    let at = picks.iter().position(|pick| Some(*pick) == selected);
                    let Some(to) = moved_to(&event.keystroke.key, at, picks.len()) else {
                        return;
                    };
                    cx.stop_propagation();
                    follow.scroll_to_item(to);
                    let pick = picks[to];
                    emit.send(
                        Msg::Site(SiteMsg::SelectDevice { chooser, pick }),
                        window,
                        cx,
                    );
                },
            ))
            .when(focused, |shell| {
                shell.child(focus_ring(self.accent, radius::control(), true))
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::moved_to;

    #[test]
    fn arrows_walk_the_devices_and_stop_at_the_ends() {
        assert_eq!(moved_to("down", None, 3), Some(0));
        assert_eq!(moved_to("down", Some(0), 3), Some(1));
        assert_eq!(moved_to("down", Some(2), 3), Some(2));
        assert_eq!(moved_to("up", Some(2), 3), Some(1));
        assert_eq!(moved_to("up", Some(0), 3), Some(0));
        assert_eq!(moved_to("home", Some(2), 3), Some(0));
        assert_eq!(moved_to("end", None, 3), Some(2));
        assert_eq!(moved_to("down", None, 0), None);
        assert_eq!(moved_to("enter", Some(1), 3), None);
    }
}
