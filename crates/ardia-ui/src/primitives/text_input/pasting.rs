use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use futures::FutureExt;
use futures::future::{BoxFuture, Either, LocalBoxFuture, select};
use gpui::{Context, Window};

use super::{EngineClipboard, TextInput, clamp_to_boundary, clipboard_text};

pub(super) const PASTE_GIVES_UP_AFTER: Duration = Duration::from_secs(10);
pub(super) const WAITING_CONTEXT: &str = "TextInput WaitsForPaste";

pub type PasteRead = Result<String, &'static str>;

#[derive(Clone)]
pub struct PasteboardLater(pub Arc<dyn Fn() -> BoxFuture<'static, PasteRead> + Send + Sync>);

impl gpui::Global for PasteboardLater {}

pub fn waits_for_paste(window: &Window) -> bool {
    window
        .context_stack()
        .iter()
        .any(|context| context.contains("WaitsForPaste"))
}

#[derive(Default)]
pub(super) struct Pasting {
    asked: u64,
    pub(super) waiting: Option<WaitingPaste>,
}

pub(super) struct WaitingPaste {
    id: u64,
    typed: String,
    place: Range<usize>,
    lost: Option<&'static str>,
}

impl Drop for WaitingPaste {
    fn drop(&mut self) {
        if let Some(why) = self.lost {
            log::info!("a paste didn't land: {why}");
            ardia_telemetry::counts::count("field_pastes_failed");
        }
    }
}

impl TextInput {
    pub(super) fn paste_clipboard(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.pasting.waiting = None;
        let reading: LocalBoxFuture<'static, Option<PasteRead>> =
            if let Some(engine) = cx.try_global::<EngineClipboard>() {
                let answer = (engine.0)();
                async move { answer.await.map(Ok) }.boxed_local()
            } else if let Some(later) = cx.try_global::<PasteboardLater>() {
                (later.0)().map(Some).boxed_local()
            } else {
                if let Some(text) = clipboard_text(cx) {
                    self.insert_pasted(&text, cx);
                }
                return;
            };
        self.pasting.asked += 1;
        let id = self.pasting.asked;
        self.pasting.waiting = Some(WaitingPaste {
            id,
            typed: self.typed().to_owned(),
            place: self.selection.clone(),
            lost: Some("the field changed or was left first"),
        });
        cx.notify();
        let gave_up = cx.background_executor().timer(PASTE_GIVES_UP_AFTER);
        cx.spawn_in(window, async move |input, cx| {
            let answer = match select(reading, gave_up).await {
                Either::Left((answer, _)) => answer,
                Either::Right(_) => Some(Err("the clipboard didn't answer in time")),
            };
            input
                .update_in(cx, |input, window, cx| {
                    let read = answer.unwrap_or_else(|| Ok(clipboard_text(cx).unwrap_or_default()));
                    input.finish_paste(id, read, window, cx);
                })
                .ok();
        })
        .detach();
    }

    pub(super) fn finish_paste(
        &mut self,
        id: u64,
        read: PasteRead,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut paste) = self.pasting.waiting.take_if(|paste| paste.id == id) else {
            return;
        };
        cx.notify();
        match read {
            Err(why) => paste.lost = Some(why),
            Ok(text) if text.is_empty() => paste.lost = None,
            Ok(text) if self.focus.is_focused(window) && self.typed() == paste.typed => {
                paste.lost = None;
                self.land_paste(paste.place.clone(), &text, cx);
            }
            Ok(_) => {}
        }
    }

    fn land_paste(&mut self, place: Range<usize>, text: &str, cx: &mut Context<Self>) {
        let place = if self.has_completion() {
            self.selection.clone()
        } else {
            place.start..clamp_to_boundary(&self.text, place.end)
        };
        let caret = std::mem::replace(&mut self.selection, place.clone());
        let before = self.text.len();
        self.insert_pasted(text, cx);
        if caret != place {
            let landed = self.text.len() + place.len() - before;
            let after = |at: usize| match at.checked_sub(place.end) {
                Some(past) => place.start + landed + past,
                None => at.min(place.start),
            };
            self.selection = after(caret.start)..after(caret.end);
            cx.notify();
        }
    }
}
