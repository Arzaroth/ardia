use std::cell::RefCell;
use std::collections::HashMap;

use ardia_state::shortcuts::Platform;
use gpui::{AnyElement, Hsla, IntoElement, ParentElement, Styled, Window, canvas, div, prelude::*};

use crate::look::Palette;
use crate::primitives::a11y::Accessible;
use crate::primitives::theme_bridge::hsla;
use crate::scale::px;
use crate::window::caption_buttons::{
    CloseWith, Control, MenuLook, WindowFrame, close_hover_fill, close_pressed_fill, press_caption,
};
use crate::window::chrome::Chrome;

pub const BUTTON_WIDTH: f32 = 46.0;
pub const WIDTH: f32 = BUTTON_WIDTH * 3.0;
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

pub fn menu_button(center: [f32; 2]) -> (MenuLook, [f32; 2]) {
    let size = ardia_theme::tokens::icon_button::TOOLBAR;
    let look = MenuLook {
        icon: crate::primitives::icons::Icon::Ellipsis,
        size: size.box_size,
        height: size.box_size,
        radius: ardia_theme::tokens::radius::control(),
        glyph: size.glyph,
    };
    let left_edge = ardia_theme::layout::sidebar::INSET;
    (look, [left_edge + size.box_size / 2.0, center[1]])
}

pub fn wanted(platform: Platform, frame: WindowFrame) -> bool {
    platform == Platform::Windows && !frame.full_screen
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
    crate::window::layout::Rect::new(viewport_width - WIDTH, 0.0, WIDTH, BUTTON_HEIGHT)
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

fn button(control: Control, p: &Palette, close_with: CloseWith) -> AnyElement {
    let selector = control.selector();
    let close = matches!(control, Control::Close);
    let (hover, pressed) = if close {
        (close_hover_fill(), close_pressed_fill())
    } else {
        fills(p.dark)
    };
    let lit = hsla(ardia_theme::tokens::system::WINDOWS_CLOSE_INK);
    let symbol = div()
        .id("caption-glyph")
        .font_family(GLYPH_FONT)
        .text_size(px(GLYPH_SIZE))
        .text_color(p.text)
        .when(close, |symbol| {
            symbol
                .group_hover(selector, move |style| style.text_color(lit))
                .group_active(selector, move |style| style.text_color(lit))
        })
        .child(glyph(control));
    let button = crate::primitives::controls::IconButton::toolbar_surface_on(
        div(),
        selector,
        control.label(),
        BUTTON_WIDTH,
        0.0,
        false,
        (hover, pressed),
    )
    .debug_selector(move || format!("fluent-{selector}"))
    .h_full()
    .group(selector)
    .on_a11y_action(gpui::accesskit::Action::Click, move |_, window, cx| {
        press_caption(control, &close_with, window, cx)
    })
    .child(symbol);
    match control.area() {
        Some(area) => button.window_control_area(area).into_any_element(),
        None => button.into_any_element(),
    }
}

pub(super) fn buttons(p: &Palette, maximized: bool, height: f32, close: CloseWith) -> AnyElement {
    div()
        .absolute()
        .right_0()
        .top_0()
        .w(px(WIDTH))
        .h(px(height))
        .occlude()
        .flex()
        .children(
            controls(maximized)
                .into_iter()
                .map(|control| button(control, p, std::rc::Rc::clone(&close))),
        )
        .into_any_element()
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

pub(super) fn reserve_title_bar(layout: &mut super::layout::ChromeLayout, window: &Window) {
    if super::caption_buttons::platform() != Platform::Windows || !revealed(window) {
        return;
    }
    if layout.page_full_screen
        || layout.window_frame.full_screen
        || layout.layout == ardia_state::model::EffectiveLayout::TopStrip
    {
        forget(window.window_handle().window_id());
        return;
    }
    layout.card = crate::sidebar::tab_strip::peeked_card(layout.card, BUTTON_HEIGHT);
}

pub fn strip(
    c: &Chrome,
    maximized: bool,
    window: &mut Window,
    strip_cover: f32,
) -> Vec<AnyElement> {
    let close_with = crate::window::caption_buttons::closes_the_browser_window(c);
    if c.layout.layout == ardia_state::model::EffectiveLayout::TopStrip {
        if let Some(band) = crate::sidebar::tab_strip::strip_band(c.layout, strip_cover) {
            return vec![
                div()
                    .absolute()
                    .top_0()
                    .right_0()
                    .w(px(WIDTH))
                    .h(px(strip_cover))
                    .overflow_hidden()
                    .child(buttons(c.p, maximized, band.rect.h, close_with))
                    .into_any_element(),
            ];
        }
        return vec![spoken_only(
            strip_rect(c.layout.width),
            maximized,
            close_with,
        )];
    }
    let viewport = crate::scale::points(window.viewport_size().width);
    let left = c
        .layout
        .sidebar
        .filter(|_| !c.layout.trailing)
        .map_or(0.0, |sidebar| sidebar.right())
        .clamp(0.0, (viewport - WIDTH).max(0.0));
    let rect = strip_rect(viewport);
    let shown = revealed(window);
    let watcher = canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            let over_strip = move |position: gpui::Point<gpui::Pixels>| {
                let (x, y) = crate::scale::logical_point(position);
                x >= left && x <= viewport && y <= BUTTON_HEIGHT
            };
            window.on_mouse_event(move |event: &gpui::MouseExitEvent, phase, window, cx| {
                if phase != gpui::DispatchPhase::Capture {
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
                if phase != gpui::DispatchPhase::Capture {
                    return;
                }
                let (x, y) = crate::scale::logical_point(event.position);
                if x >= left && y <= REVEAL_BAND && event.pressed_button.is_none() {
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
    if !shown {
        return vec![watcher, spoken_only(rect, maximized, close_with)];
    }
    let strip = div()
        .id("fluent-captions")
        .debug_selector(|| "fluent-captions".into())
        .absolute()
        .left(px(left))
        .right_0()
        .top_0()
        .h(px(BUTTON_HEIGHT))
        .when(c.layout.trailing || c.layout.peek.is_some(), |bar| {
            bar.bg(crate::primitives::controls::flyout_fill(c.p))
        })
        .occlude()
        .child(
            div()
                .absolute()
                .inset_0()
                .right(px(WIDTH))
                .window_control_area(gpui::WindowControlArea::Drag),
        )
        .child(buttons(c.p, maximized, BUTTON_HEIGHT, close_with))
        .into_any_element();
    vec![watcher, strip]
}
