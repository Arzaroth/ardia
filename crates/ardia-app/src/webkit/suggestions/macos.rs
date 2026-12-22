use std::cell::Cell;
use std::rc::Rc;

use ardia_engine::EngineTabId;
use ardia_state::TabId;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSPoint, NSRect, NSSize};

use crate::apple_passwords::logins::PageField;
use crate::coordinator::AppCoordinator;
use crate::webkit::services;
use ardia_webkit::dropdown::{self, Handlers, Look, Row, code};
use futures::channel::oneshot;

pub(crate) use ardia_webkit::dropdown::close;

pub(crate) fn frame_secure(tab: &TabId, key: &str) -> bool {
    services::frame_is_secure(tab, key)
        && services::page_url(tab).is_some_and(|u| u.starts_with("https:"))
        && services::page_secure(tab)
}

pub(crate) fn state() -> (bool, bool) {
    (dropdown::is_shown(), dropdown::selected_row().is_some())
}

pub(crate) fn show(
    app: &AppCoordinator,
    tab: &TabId,
    rows: Vec<Row>,
    rect: (f64, f64, f64, f64),
    pick: fn(&AppCoordinator, &TabId, Row),
    sync: fn(&TabId),
    dismiss: fn(),
) -> Result<(), ()> {
    let (web, field) = services::web_rect(tab, rect.0, rect.1, rect.2, rect.3).ok_or(())?;
    let me = app.weak();
    let pick_tab = tab.clone();
    let select_tab = tab.clone();
    let dismiss_tab = tab.clone();
    let handlers = Handlers {
        on_pick: Rc::new(move |row| {
            if let Some(app) = me.upgrade() {
                pick(&app, &pick_tab, row);
            }
        }),
        on_select: Rc::new(move || sync(&select_tab)),
        on_dismiss: Rc::new(move || {
            sync(&dismiss_tab);
            dismiss();
        }),
        glass: || None,
    };
    if !dropdown::show(Look::Menu, rows, false, field, &web, handlers) {
        return Err(());
    }
    sync(tab);
    Ok(())
}

fn page_in(view: Retained<AnyObject>) -> Option<Retained<AnyObject>> {
    let class = (*view).class().name().to_string_lossy();
    let hidden: bool = unsafe { objc2::msg_send![&*view, isHidden] };
    if hidden {
        return None;
    }
    if class.contains("RenderWidgetHostView") {
        return Some(view);
    }
    let children: Retained<objc2_foundation::NSArray<AnyObject>> =
        unsafe { objc2::msg_send![&*view, subviews] };
    children.iter().find_map(page_in)
}

fn field_on_page(
    app: &AppCoordinator,
    engine_tab: EngineTabId,
    place: PageField,
) -> Option<(Retained<AnyObject>, NSRect)> {
    let host = app
        .engine()
        .and_then(|engine| engine.native_view_handle(engine_tab).ok())?;
    let view = unsafe { Retained::retain(host.handle().as_ptr().cast::<AnyObject>()) }
        .and_then(page_in)?;
    let (bounds, flipped): (NSRect, bool) = unsafe {
        (
            objc2::msg_send![&*view, bounds],
            objc2::msg_send![&*view, isFlipped],
        )
    };
    let (x, y, width, height) = place.in_view(bounds.size.width, bounds.size.height, flipped);
    let field = NSRect::new(
        NSPoint::new(bounds.origin.x + x, bounds.origin.y + y),
        NSSize::new(width.max(1.0), height.max(1.0)),
    );
    Some((view, field))
}

pub(crate) fn ask_code(
    app: &AppCoordinator,
    engine_tab: EngineTabId,
    place: PageField,
    message: &str,
) -> oneshot::Receiver<Option<String>> {
    let (answer, reply) = oneshot::channel();
    let answer = Cell::new(Some(answer));
    let answered = Rc::new(move |code| {
        if let Some(answer) = answer.take() {
            let _ = answer.send(code);
        }
    });
    let asked = field_on_page(app, engine_tab, place).is_some_and(|(view, field)| {
        code::ask(
            message,
            field,
            &view,
            gpui_macos::system_glass_view,
            answered,
        )
    });
    if !asked {
        log::warn!("the Apple Passwords code popup had no page to open on");
    }
    reply
}

pub(crate) fn close_code() {
    code::close();
}

pub(crate) fn keep_code_focused() {
    code::take_focus_back();
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn show_on_page(
    app: &AppCoordinator,
    tab: &TabId,
    engine_tab: EngineTabId,
    rows: Vec<Row>,
    first_chosen: bool,
    place: PageField,
    pick: fn(&AppCoordinator, &TabId, Row),
    sync: fn(&AppCoordinator, &TabId),
    dismiss: fn(&AppCoordinator, &TabId),
) -> Result<(), ()> {
    let (view, field) = field_on_page(app, engine_tab, place).ok_or(())?;
    let on_app = |run: fn(&AppCoordinator, &TabId)| {
        let me = app.weak();
        let tab = tab.clone();
        Rc::new(move || {
            if let Some(app) = me.upgrade() {
                run(&app, &tab);
            }
        })
    };
    let me = app.weak();
    let pick_tab = tab.clone();
    let handlers = Handlers {
        on_pick: Rc::new(move |row| {
            if let Some(app) = me.upgrade() {
                pick(&app, &pick_tab, row);
            }
        }),
        on_select: on_app(sync),
        on_dismiss: on_app(dismiss),
        glass: gpui_macos::system_glass_view,
    };
    if !dropdown::show(Look::Glass, rows, first_chosen, field, &view, handlers) {
        return Err(());
    }
    sync(app, tab);
    Ok(())
}

pub(crate) fn key(key: &str, pick: impl FnOnce(Row), close: impl FnOnce()) {
    if !dropdown::is_shown() {
        return;
    }
    match key {
        "down" => dropdown::move_selection(1),
        "up" => dropdown::move_selection(-1),
        "enter" => match dropdown::selected_row() {
            Some(row) => pick(row),
            None => close(),
        },
        _ => close(),
    }
}
