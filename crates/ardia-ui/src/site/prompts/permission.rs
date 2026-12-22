use ardia_engine::PermissionResult;
use gpui::AnyElement;

use super::keys::{Keys, with_keys};
use super::stack::shown;
use super::{PromptPlace, bounded, guarded};
use crate::msg::Msg;
use crate::primitives::controls::FirstFocus;
use crate::primitives::presence::Showing;
use crate::site::model::{self, PermissionAsk};
use crate::site::parts::{PERMISSION_WIDTH, PromptBody, closable_popover, first_pill, prompt_body};
use crate::site::{PageSurface, SiteUi};
use crate::window::chrome::Chrome;

const ALLOW_ONCE: &str = "Allow This Time";

fn permission_key(ask: &PermissionAsk) -> String {
    format!("permission:{}", ask.id)
}

pub fn permission_prompt(
    c: &Chrome,
    ui: &SiteUi,
    place: &PromptPlace,
    ask: &PermissionAsk,
    showing: Showing,
) -> AnyElement {
    let key = permission_key(ask);
    ui.note_visible(&key);
    let copy = model::describe_permission(ask);
    let resolve = |result: PermissionResult, remember: bool| Msg::Permission {
        request: ask.id.clone(),
        result,
        remember,
    };
    let choices = [
        ("prompt-block", "Don't Allow", PermissionResult::Deny, true),
        (
            "prompt-allow-once",
            ALLOW_ONCE,
            PermissionResult::Accept,
            false,
        ),
        ("prompt-allow", "Allow", PermissionResult::Accept, true),
    ];
    let slots = Keys::slots::<3>();
    let buttons = choices
        .into_iter()
        .zip(&slots)
        .filter(|((.., remember), _)| *remember || ask.temporary)
        .map(|((id, title, result, remember), slot)| {
            let send = guarded(c, &key, vec![resolve(result, remember)]);
            let allow = id == "prompt-allow";
            first_pill(c, id, title, allow, Some(slot.clone()), Some(send))
        })
        .collect();
    let body = prompt_body(
        c,
        PromptBody {
            icons: copy.icons,
            image: None,
            title: copy.question.into(),
            message: Some("Click the lock to change this any time".into()),
            detail: Vec::new(),
            buttons,
        },
    );
    let width = place.fit(PERMISSION_WIDTH);
    let at = place.at(PageSurface::Prompt, width);
    let close = FirstFocus::default();
    let popover = bounded(
        closable_popover(
            c,
            "permission-prompt",
            width,
            body,
            Some((
                guarded(c, &key, vec![resolve(PermissionResult::Dismiss, false)]),
                Some(close.clone()),
            )),
        ),
        place,
        at.1,
    );
    let keys = Keys {
        takes_page_keys: true,
        close,
        row: slots.into(),
        arrows_move_in_row: !ask.temporary,
        escape: vec![resolve(PermissionResult::Dismiss, false)],
        ..Keys::default()
    };
    let body = with_keys(
        c,
        "permission-prompt",
        popover,
        keys,
        place.from_page,
        showing,
    );
    shown("site-permission-prompt", key, at, body, showing)
}
