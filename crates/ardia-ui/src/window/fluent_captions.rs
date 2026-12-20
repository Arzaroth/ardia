use std::cell::RefCell;
use std::collections::HashMap;

use ardia_state::shortcuts::Platform;
use gpui::{
    AnyElement, App, Hsla, IntoElement, ParentElement, Styled, Window, canvas, div, prelude::*,
};

use crate::primitives::a11y::Accessible;
use crate::primitives::theme_bridge::hsla;
use crate::scale::px;
use crate::window::caption_buttons::{
    CloseWith, Control, Spot, WindowFrame, close_hover_fill, close_pressed_fill, press_caption,
};
use crate::window::chrome::Chrome;

pub const BUTTON_WIDTH: f32 = 46.0;
pub const BUTTON_HEIGHT: f32 = 32.0;
pub const GLYPH_SIZE: f32 = 10.0;
pub const REVEAL_BAND: f32 = 6.0;
pub const GLYPH_FONT: &str = "Segoe Fluent Icons";
pub const EXIT_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(1200);

#[derive(Clone, Copy, Debug, Default)]
struct Reveal {
    shown: bool,
    moves: u64,
}

thread_local! {
    static REVEALED: RefCell<HashMap<gpui::WindowId, Reveal>> = RefCell::new(HashMap::new());
}

pub fn wanted(platform: Platform, spot: Spot, frame: WindowFrame) -> bool {
    platform == Platform::Windows && !frame.full_screen && !spot.bare()
}

pub fn revealed(window: &Window) -> bool {
    let id = window.window_handle().window_id();
    REVEALED.with_borrow(|revealed| revealed.get(&id).is_some_and(|reveal| reveal.shown))
}

fn reveal(window: &mut Window, shown: bool) {
    let id = window.window_handle().window_id();
    let was = REVEALED.with_borrow_mut(|revealed| {
        let reveal = revealed.entry(id).or_default();
        std::mem::replace(&mut reveal.shown, shown)
    });
    if was != shown {
        window.refresh();
    }
}

fn moved_inside(window: &Window) -> u64 {
    let id = window.window_handle().window_id();
    REVEALED.with_borrow_mut(|revealed| {
        let reveal = revealed.entry(id).or_default();
        reveal.moves += 1;
        reveal.moves
    })
}

fn moves(window: &Window) -> u64 {
    let id = window.window_handle().window_id();
    REVEALED.with_borrow(|revealed| revealed.get(&id).map_or(0, |reveal| reveal.moves))
}

pub fn forget(window: gpui::WindowId) {
    REVEALED.with_borrow_mut(|revealed| revealed.remove(&window));
}

pub fn glyph(control: Control) -> &'static str {
    match control {
        Control::Minimize | Control::MinimizeLight => "\u{E921}",
        Control::Maximize | Control::ZoomLight => "\u{E922}",
        Control::Restore => "\u{E923}",
        Control::Close | Control::CloseLight | Control::Menu => "\u{E8BB}",
    }
}

pub fn controls(maximized: bool) -> [Control; 3] {
    [
        Control::Minimize,
        if maximized {
            Control::Restore
        } else {
            Control::Maximize
        },
        Control::Close,
    ]
}

pub fn strip_rect(viewport_width: f32) -> crate::window::layout::Rect {
    let width = BUTTON_WIDTH * 3.0;
    crate::window::layout::Rect::new(viewport_width - width, 0.0, width, BUTTON_HEIGHT)
}

fn fills(dark: bool) -> (Hsla, Hsla) {
    use ardia_theme::tokens::system::{
        WINDOWS_CAPTION_HOVER_DARK, WINDOWS_CAPTION_HOVER_LIGHT, WINDOWS_CAPTION_PRESSED_DARK,
        WINDOWS_CAPTION_PRESSED_LIGHT,
    };
    if dark {
        (
            hsla(WINDOWS_CAPTION_HOVER_DARK),
            hsla(WINDOWS_CAPTION_PRESSED_DARK),
        )
    } else {
        (
            hsla(WINDOWS_CAPTION_HOVER_LIGHT),
            hsla(WINDOWS_CAPTION_PRESSED_LIGHT),
        )
    }
}

fn button(control: Control, c: &Chrome, close_with: CloseWith) -> AnyElement {
    let selector = control.selector();
    let close = matches!(control, Control::Close);
    let (hover, pressed) = if close {
        (close_hover_fill(), close_pressed_fill())
    } else {
        fills(c.p.dark)
    };
    let lit = hsla(ardia_theme::tokens::system::WINDOWS_CLOSE_INK);
    let ink = c.p.text;
    let button = div()
        .id(selector)
        .debug_selector(move || format!("fluent-{selector}"))
        .group(selector)
        .w(px(BUTTON_WIDTH))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .font_family(GLYPH_FONT)
        .text_size(px(GLYPH_SIZE))
        .text_color(ink)
        .hover(move |style| {
            let style = style.bg(hover);
            if close { style.text_color(lit) } else { style }
        })
        .active(move |style| {
            let style = style.bg(pressed);
            if close { style.text_color(lit) } else { style }
        })
        .a11y_button(control.label())
        .on_a11y_action(gpui::accesskit::Action::Click, move |_, window, cx| {
            press_caption(control, &close_with, window, cx)
        })
        .child(glyph(control));
    match control.area() {
        Some(area) => button.window_control_area(area).into_any_element(),
        None => button.into_any_element(),
    }
}

fn spoken_only(
    rect: crate::window::layout::Rect,
    maximized: bool,
    close_with: CloseWith,
) -> AnyElement {
    div()
        .id("fluent-captions-spoken")
        .debug_selector(|| "fluent-captions-spoken".into())
        .absolute()
        .left(px(rect.x))
        .top(px(rect.y))
        .w(px(rect.w))
        .h(px(REVEAL_BAND))
        .occlude()
        .flex()
        .children(
            controls(maximized)
                .into_iter()
                .enumerate()
                .map(|(index, control)| {
                    let close_with = std::rc::Rc::clone(&close_with);
                    div()
                        .id(("fluent-caption-spoken", index))
                        .w(px(BUTTON_WIDTH))
                        .h_full()
                        .a11y_button(control.label())
                        .on_a11y_action(gpui::accesskit::Action::Click, move |_, window, cx| {
                            press_caption(control, &close_with, window, cx)
                        })
                }),
        )
        .into_any_element()
}

pub fn strip(c: &Chrome, maximized: bool, window: &mut Window, _cx: &mut App) -> Vec<AnyElement> {
    let viewport = f32::from(window.viewport_size().width);
    let rect = strip_rect(viewport);
    let always = maximized;
    let shown = always || revealed(window);
    let watcher = canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            let over_strip = move |position: gpui::Point<gpui::Pixels>| {
                let (x, y) = crate::scale::logical_point(position);
                x >= rect.x && y <= rect.y + rect.h
            };
            window.on_mouse_event(move |event: &gpui::MouseExitEvent, phase, window, cx| {
                if phase != gpui::DispatchPhase::Capture || always {
                    return;
                }
                if !over_strip(event.position) {
                    reveal(window, false);
                    return;
                }
                let since = moves(window);
                window
                    .spawn(cx, async move |cx| {
                        cx.background_executor().timer(EXIT_TIMEOUT).await;
                        let _ = cx.update(|window, _| {
                            if moves(window) == since {
                                reveal(window, false);
                            }
                        });
                    })
                    .detach();
            });
            window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, window, _| {
                if phase != gpui::DispatchPhase::Capture || always {
                    return;
                }
                let (_, y) = crate::scale::logical_point(event.position);
                if y <= REVEAL_BAND && event.pressed_button.is_none() {
                    moved_inside(window);
                    reveal(window, true);
                } else if over_strip(event.position) {
                    moved_inside(window);
                } else {
                    reveal(window, false);
                }
            });
        },
    )
    .absolute()
    .size_0()
    .into_any_element();
    let close_with = crate::window::caption_buttons::closes_the_browser_window(c);
    if !shown {
        return vec![watcher, spoken_only(rect, maximized, close_with)];
    }
    let strip = div()
        .id("fluent-captions")
        .debug_selector(|| "fluent-captions".into())
        .absolute()
        .left(px(rect.x))
        .top(px(rect.y))
        .w(px(rect.w))
        .h(px(rect.h))
        .flex()
        .bg(c.p.card.opacity(1.0))
        .rounded_bl(px(c.layout.frame.radius))
        .occlude()
        .child(crate::content::web_slot::page_hole(c.layout.frame.radius))
        .children(
            controls(maximized)
                .into_iter()
                .map(|control| button(control, c, std::rc::Rc::clone(&close_with))),
        )
        .into_any_element();
    vec![watcher, strip]
}
