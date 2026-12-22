use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::FutureExt;
use futures::future::{BoxFuture, Either, LocalBoxFuture, select};
use gpui::{App, Context, Window};

use super::{
    EngineClipboard, InlineText, Paste, SubmitKind, TextInput, clamp_to_boundary, clipboard_text,
};

mod queue;

#[cfg(test)]
pub(super) use queue::PASTE_GIVES_UP_AFTER;
use queue::selection_after;
pub(super) use queue::{PasteQueue, Seen};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteProblem {
    NoAnswer,
    ClipboardChanged,
    TooManyWaiting,
    NoReader,
    FieldGone,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PasteRead {
    Text(String),
    Nothing,
    Failed(PasteProblem),
}

#[derive(Clone)]
pub struct PasteboardLater(pub Arc<dyn Fn() -> BoxFuture<'static, PasteRead> + Send + Sync>);

impl gpui::Global for PasteboardLater {}

#[derive(Clone)]
pub struct PasteTrouble(pub Rc<TellPasteProblem>);

type TellPasteProblem = dyn Fn(PasteProblem, &mut App);

impl gpui::Global for PasteTrouble {}

fn tell(problem: PasteProblem, cx: &mut App) {
    log::info!("a paste didn't land: {problem:?}");
    if let Some(trouble) = cx.try_global::<PasteTrouble>().cloned() {
        (trouble.0)(problem, cx);
    }
}

type Reading = LocalBoxFuture<'static, Option<PasteRead>>;

#[derive(Default)]
pub(super) struct Pasting {
    pub(super) queue: PasteQueue<SubmitKind>,
    readings: VecDeque<(u64, Reading)>,
    arrived: VecDeque<(u64, Option<String>)>,
    reading: bool,
    called_off: u64,
    reports_closing: bool,
    landing: bool,
}

fn read_text(text: String) -> PasteRead {
    if text.is_empty() {
        PasteRead::Nothing
    } else {
        PasteRead::Text(text)
    }
}

impl TextInput {
    pub(super) fn paste_clipboard(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.pasting.queue.is_full() {
            self.pasting.queue.drop_return();
            tell(PasteProblem::TooManyWaiting, cx);
            return;
        }
        let mut reading: Reading = if let Some(engine) = cx.try_global::<EngineClipboard>() {
            let answer = (engine.0)();
            async move { answer.await.map(read_text) }.boxed_local()
        } else if let Some(later) = cx.try_global::<PasteboardLater>() {
            (later.0)().map(Some).boxed_local()
        } else {
            if let Some(text) = clipboard_text(cx) {
                self.insert_pasted(&text, cx);
            }
            return;
        };
        if !self.pasting.reading
            && !self.pasting.queue.is_waiting()
            && let Some(answer) = (&mut reading).now_or_never()
        {
            match Self::settled_read(answer, cx) {
                PasteRead::Text(text) => self.insert_pasted(&text, cx),
                PasteRead::Nothing => {}
                PasteRead::Failed(problem) => tell(problem, cx),
            }
            return;
        }
        let place = self.selection.clone();
        let now = cx.background_executor().now();
        let Some(id) = self.pasting.queue.ask(&self.text, place, now) else {
            return;
        };
        if !std::mem::replace(&mut self.pasting.reports_closing, true) {
            cx.on_release(|input, cx| input.report_called_off(cx))
                .detach();
        }
        self.pasting.readings.push_back((id, reading));
        if !std::mem::replace(&mut self.pasting.reading, true) {
            self.read_waiting_pastes(window, cx);
        }
    }

    fn settled_read(answer: Option<PasteRead>, cx: &mut App) -> PasteRead {
        match answer {
            Some(read) => read,
            None if cx.has_global::<EngineClipboard>() => {
                clipboard_text(cx).map_or(PasteRead::Nothing, read_text)
            }
            None => PasteRead::Nothing,
        }
    }

    fn next_reading(&mut self, called_off: u64, now: Instant) -> Option<(u64, Reading, Duration)> {
        if self.pasting.called_off != called_off {
            return None;
        }
        let next = self.pasting.readings.pop_front();
        self.pasting.reading = next.is_some();
        next.map(|(id, reading)| (id, reading, self.pasting.queue.time_left(id, now)))
    }

    fn read_waiting_pastes(&mut self, window: &Window, cx: &mut Context<Self>) {
        let called_off = self.pasting.called_off;
        cx.spawn_in(window, async move |input, cx| {
            while let Ok(Some((id, reading, left))) = input.update(cx, |input, cx| {
                input.next_reading(called_off, cx.background_executor().now())
            }) {
                let unanswered = Some(PasteRead::Failed(PasteProblem::NoAnswer));
                let answer = if left.is_zero() {
                    unanswered
                } else {
                    let gave_up = cx.background_executor().timer(left);
                    match select(reading, gave_up).await {
                        Either::Left((answer, _)) => answer,
                        Either::Right(_) => unanswered,
                    }
                };
                let settled = input.update_in(cx, |input, window, cx| {
                    input.paste_was_read(id, answer, window, cx)
                });
                if settled.is_err() {
                    input
                        .update(cx, |input, cx| {
                            if input.pasting.called_off == called_off {
                                input.call_off_pastes(cx);
                            }
                        })
                        .ok();
                    return;
                }
            }
        })
        .detach();
    }

    pub(super) fn paste_was_read(
        &mut self,
        id: u64,
        answer: Option<PasteRead>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self.pasting.queue.has(id) {
            return;
        }
        if !self.focus.is_focused(window) {
            self.pasting.queue.drop_return();
        }
        let shown = window.is_action_available_in(&Paste, &self.focus, cx);
        let read = match Self::settled_read(answer, cx) {
            PasteRead::Text(_) if !shown => PasteRead::Failed(PasteProblem::FieldGone),
            read => read,
        };
        match read {
            PasteRead::Failed(problem) => {
                let seen = self.seen();
                self.pasting.queue.take(id);
                self.pasting.queue.settled(false, &seen, seen.clone());
                tell(problem, cx);
            }
            PasteRead::Text(text) => self.pasting.arrived.push_back((id, Some(text))),
            PasteRead::Nothing => self.pasting.arrived.push_back((id, None)),
        }
        self.land_arrived_pastes(cx);
    }

    pub(super) fn land_arrived_pastes(&mut self, cx: &mut Context<Self>) {
        if self.pasting.landing {
            return;
        }
        while self.inline.marked().is_none()
            && let Some((id, text)) = self.pasting.arrived.pop_front()
        {
            let before = self.seen();
            let Some(place) = self.pasting.queue.take(id) else {
                continue;
            };
            self.pasting.landing = true;
            let landed = text.is_none_or(|text| self.insert_pasted_at(place, &text, cx));
            self.pasting.landing = false;
            let after = self.seen();
            if let Some(kind) = self.pasting.queue.settled(landed, &before, after) {
                self.press_return(kind, cx);
            }
        }
    }

    fn insert_pasted_at(
        &mut self,
        place: std::ops::Range<usize>,
        text: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.inline == InlineText::Completion && self.selection != place {
            self.text.truncate(self.selection.start);
            self.selection.end = self.selection.start;
            self.inline = InlineText::None;
            self.bump_text_revision();
        }
        let start = clamp_to_boundary(&self.text, place.start);
        let place = start..clamp_to_boundary(&self.text, place.end.max(start));
        let selection = std::mem::replace(&mut self.selection, place.clone());
        let reversed = self.reversed;
        let (length, revision) = (self.text.len(), self.text_revision);
        self.insert_pasted(text, cx);
        let landed = self.text_revision != revision;
        if selection != place || !landed {
            self.selection = if landed {
                selection_after(selection, &place, self.text.len() + place.len() - length)
            } else {
                selection
            };
            self.reversed = reversed;
            cx.notify();
        }
        landed
    }

    pub(super) fn seen(&self) -> Seen {
        Seen {
            typed: self.typed().to_owned(),
            selection: if self.has_completion() {
                self.selection.start..self.selection.start
            } else {
                self.selection.clone()
            },
        }
    }

    fn report_called_off(&self, cx: &mut App) {
        for _ in 0..self.pasting.queue.how_many_wait() {
            tell(PasteProblem::FieldGone, cx);
        }
    }

    pub(super) fn call_off_pastes(&mut self, cx: &mut Context<Self>) {
        self.report_called_off(cx);
        self.pasting.queue.call_off();
        self.pasting.called_off += 1;
        self.pasting.reading = false;
        self.pasting.readings.clear();
        self.pasting.arrived.clear();
    }
}
