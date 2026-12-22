use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use futures::FutureExt;
use futures::future::{BoxFuture, Either, select};
use gpui::{App, Context, Task, WeakEntity, Window, WindowId};

use super::{InlineText, TextInput};

pub(super) const PASTE_GIVES_UP_AFTER: Duration = Duration::from_secs(10);

pub type PasteboardRead = BoxFuture<'static, Option<String>>;

#[derive(Clone)]
pub struct PasteboardLater(pub Arc<dyn Fn() -> PasteboardRead + Send + Sync>);

impl gpui::Global for PasteboardLater {}

#[derive(Default)]
struct WaitingFields(HashMap<WindowId, WeakEntity<TextInput>>);

impl gpui::Global for WaitingFields {}

pub fn a_paste_waits(window: &Window, cx: &App) -> bool {
    cx.try_global::<WaitingFields>()
        .and_then(|fields| {
            let field = fields.0.get(&window.window_handle().window_id())?;
            field.upgrade()
        })
        .is_some_and(|field| field.read(cx).waits_for_paste())
}

#[derive(PartialEq)]
struct Revision {
    text: u64,
    selection: Range<usize>,
    reversed: bool,
    inline: InlineText,
}

pub(super) struct SlowPaste {
    asked_at: Revision,
    focus: u64,
    landed: bool,
    _reading: Task<()>,
}

impl Drop for SlowPaste {
    fn drop(&mut self) {
        if !self.landed {
            log::info!("a paste from a slow clipboard didn't land");
            ardia_telemetry::counts::count("field_pastes_failed");
        }
    }
}

impl TextInput {
    fn revision(&self) -> Revision {
        Revision {
            text: self.text_revision,
            selection: self.selection.clone(),
            reversed: self.reversed,
            inline: self.inline.clone(),
        }
    }

    pub fn waits_for_paste(&self) -> bool {
        self.slow_paste
            .as_ref()
            .is_some_and(|paste| paste.asked_at == self.revision())
    }

    pub(super) fn end_outdated_paste(&mut self, window: &Window) {
        let focus = window.focus_generation();
        let current = |paste: &SlowPaste| paste.focus == focus && self.waits_for_paste();
        if !self.slow_paste.as_ref().is_some_and(current) {
            self.slow_paste = None;
        }
    }

    pub(super) fn paste_off_main(
        &mut self,
        mut reading: PasteboardRead,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.slow_paste = None;
        if let Some(text) = (&mut reading).now_or_never() {
            if let Some(text) = text {
                self.insert_pasted(&text, cx);
            }
            return;
        }
        let gave_up = cx.background_executor().timer(PASTE_GIVES_UP_AFTER);
        let reading = cx.spawn_in(window, async move |input, cx| {
            let text = match select(reading, gave_up).await {
                Either::Left((text, _)) => text,
                Either::Right(_) => None,
            };
            input
                .update_in(cx, |input, window, cx| {
                    input.end_outdated_paste(window);
                    if let Some(mut paste) = input.slow_paste.take()
                        && let Some(text) = text
                    {
                        paste.landed = true;
                        input.insert_pasted(&text, cx);
                    }
                })
                .ok();
        });
        self.slow_paste = Some(SlowPaste {
            asked_at: self.revision(),
            focus: window.focus_generation(),
            landed: false,
            _reading: reading,
        });
        let (id, field) = (window.window_handle().window_id(), cx.weak_entity());
        cx.default_global::<WaitingFields>().0.insert(id, field);
    }
}
