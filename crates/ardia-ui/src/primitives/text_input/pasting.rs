use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use futures::FutureExt;
use futures::future::{BoxFuture, Either, LocalBoxFuture, select};
use gpui::{App, AsyncApp, Context, Window};

use super::{
    EngineClipboard, InlineText, Paste, SubmitKind, TextInput, clamp_to_boundary, clipboard_text,
};

mod queue;

use queue::selection_after;
pub(super) use queue::{PasteQueue, Seen};

pub(super) const PASTE_GIVES_UP_AFTER: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteProblem {
    NoAnswer,
    ClipboardChanged,
    TooManyWaiting,
    NoReader,
    FieldGone,
}

impl PasteProblem {
    pub fn message(self) -> &'static str {
        match self {
            Self::NoAnswer => "Couldn't paste. The app you copied from didn't answer.",
            Self::ClipboardChanged => "Couldn't paste. Something else was copied first.",
            Self::TooManyWaiting => "Couldn't paste. Earlier pastes are still waiting.",
            Self::NoReader => "Couldn't paste. Try again.",
            Self::FieldGone => "Couldn't paste. The text field closed or changed first.",
        }
    }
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
        let Some(id) = self.pasting.queue.ask(&self.text, place) else {
            tell(PasteProblem::TooManyWaiting, cx);
            return;
        };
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

    fn next_reading(&mut self) -> Option<(u64, Reading)> {
        let next = self.pasting.readings.pop_front();
        self.pasting.reading = next.is_some();
        next
    }

    fn read_waiting_pastes(&mut self, window: &Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |input, cx| {
            while let Ok(Some((id, reading))) = input.update(cx, |input, _| input.next_reading()) {
                let gave_up = cx.background_executor().timer(PASTE_GIVES_UP_AFTER);
                let answer = match select(reading, gave_up).await {
                    Either::Left((answer, _)) => answer,
                    Either::Right(_) => Some(PasteRead::Failed(PasteProblem::NoAnswer)),
                };
                let settled = input.update_in(cx, |input, window, cx| {
                    let shown = window.is_action_available_in(&Paste, &input.focus, cx);
                    input.paste_was_read(id, answer, shown, cx)
                });
                if settled.is_err() {
                    let app: &mut AsyncApp = cx;
                    app.update(|cx| tell(PasteProblem::FieldGone, cx));
                }
            }
        })
        .detach();
    }

    fn paste_was_read(
        &mut self,
        id: u64,
        answer: Option<PasteRead>,
        shown: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.pasting.queue.has(id) {
            return;
        }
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

    pub(super) fn call_off_pastes(&mut self, cx: &mut Context<Self>) {
        if self.pasting.queue.is_waiting() {
            tell(PasteProblem::FieldGone, cx);
        }
        self.pasting.queue.call_off();
        self.pasting.readings.clear();
        self.pasting.arrived.clear();
    }
}
