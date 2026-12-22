use ardia_state::TabId;

use crate::coordinator::AppCoordinator;
use ardia_engine::EngineTabId;
use ardia_webkit::dropdown::Row;
use futures::channel::oneshot;

use crate::apple_passwords::logins::PageField;

pub(crate) fn close() {}

pub(crate) fn frame_secure(_: &TabId, _: &str) -> bool {
    false
}

pub(crate) fn state() -> (bool, bool) {
    (false, false)
}

pub(crate) fn show(
    _: &AppCoordinator,
    _: &TabId,
    _: Vec<Row>,
    _: (f64, f64, f64, f64),
    _: fn(&AppCoordinator, &TabId, Row),
    _: fn(&TabId),
    _: fn(),
) -> Result<(), ()> {
    Ok(())
}

pub(crate) fn ask_code(
    _: &AppCoordinator,
    _: EngineTabId,
    _: PageField,
    _: &str,
) -> oneshot::Receiver<Option<String>> {
    oneshot::channel().1
}

pub(crate) fn close_code() {}

pub(crate) fn keep_code_focused() {}

#[allow(clippy::too_many_arguments)]
pub(crate) fn show_on_page(
    _: &AppCoordinator,
    _: &TabId,
    _: EngineTabId,
    _: Vec<Row>,
    _: bool,
    _: PageField,
    _: fn(&AppCoordinator, &TabId, Row),
    _: fn(&AppCoordinator, &TabId),
    _: fn(&AppCoordinator, &TabId),
) -> Result<(), ()> {
    Err(())
}

pub(crate) fn key(_: &str, _: impl FnOnce(Row), _: impl FnOnce()) {}
