use std::ops::Range;

use gpui::{App, Context, Window};

use super::{
    EngineClipboard, InlineText, PASTE_HOLDS_RETURN_FOR, PasteboardLater, SubmitKind, TextInput,
    clamp_to_boundary, clipboard_text, engine_answer_or,
};

#[derive(Default)]
pub(super) struct PasteSession {
    pub(super) generation: u64,
    pub(super) held_returns: Option<Vec<SubmitKind>>,
    place: Option<Range<usize>>,
    arrived: Option<String>,
}

fn place_after(place: Range<usize>, edit: Range<usize>, inserted: usize) -> Range<usize> {
    if edit.start >= place.end {
        place
    } else if edit.end <= place.start {
        let moved = |at: usize| at - edit.len() + inserted;
        moved(place.start)..moved(place.end)
    } else {
        let start = place.start.min(edit.start);
        start..start
    }
}

fn selection_after(selection: Range<usize>, place: &Range<usize>, landed: usize) -> Range<usize> {
    let moved = |at: usize| {
        if at >= place.end {
            at - place.len() + landed
        } else {
            at.min(place.start)
        }
    };
    let end = if selection.end <= place.start && !selection.is_empty() {
        selection.end
    } else {
        moved(selection.end)
    };
    moved(selection.start).min(end)..end
}

impl PasteSession {
    pub(super) fn begin(&mut self, place: Range<usize>) -> u64 {
        self.generation += 1;
        self.held_returns.get_or_insert_default();
        self.place = Some(place);
        self.arrived = None;
        self.generation
    }

    pub(super) fn cancel(&mut self) {
        self.generation += 1;
        self.held_returns = None;
        self.place = None;
        self.arrived = None;
    }

    pub(super) fn drop_returns(&mut self) {
        self.held_returns = None;
    }

    pub(super) fn edited(&mut self, edit: Range<usize>, inserted: usize) {
        if let Some(place) = self.place.take() {
            self.place = Some(place_after(place, edit, inserted));
        }
    }

    pub(super) fn text_replaced(&mut self, old: &str, new: &str) {
        let (old, new) = (old.as_bytes(), new.as_bytes());
        let shorter = old.len().min(new.len());
        let head = old.iter().zip(new).take_while(|(a, b)| a == b).count();
        let tail = old
            .iter()
            .rev()
            .zip(new.iter().rev())
            .take(shorter - head)
            .take_while(|(a, b)| a == b)
            .count();
        self.edited(head..old.len() - tail, new.len() - tail - head);
    }
}

impl TextInput {
    pub(super) fn paste_clipboard(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(engine) = cx.try_global::<EngineClipboard>().cloned() else {
            let later = cx
                .try_global::<PasteboardLater>()
                .and_then(|later| (later.0)());
            if let Some(reading) = later {
                self.paste_when_ready(reading, None, window, cx);
            } else if let Some(text) = clipboard_text(cx) {
                self.paste.cancel();
                self.insert_pasted(&text, cx);
            }
            return;
        };
        self.paste_when_ready((engine.0)(), Some(clipboard_text), window, cx);
    }

    pub(super) fn paste_when_ready(
        &mut self,
        mut reading: futures::future::LocalBoxFuture<'static, Option<String>>,
        fallback: Option<fn(&mut App) -> Option<String>>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let text_of =
            move |answer, cx: &mut App| engine_answer_or(answer, || fallback.and_then(|f| f(cx)));
        if let Some(answer) = futures::FutureExt::now_or_never(&mut reading) {
            self.paste.cancel();
            if let Some(text) = text_of(answer, cx) {
                self.insert_pasted(&text, cx);
            }
            return;
        }
        let engine_paste = fallback.is_some();
        let session = self.paste.begin(self.selection.clone());
        cx.spawn_in(window, async move |input, cx| {
            let answer = reading.await;
            input
                .update_in(cx, |input, window, cx| {
                    if input.paste.generation != session {
                        return;
                    }
                    let revision = input.text_revision;
                    input.paste.arrived = text_of(answer, cx);
                    input.land_arrived_paste(cx);
                    let landed = input.text_revision != revision;
                    let replay = input.focus.is_focused(window) && (engine_paste || landed);
                    input.release_held_returns(replay, cx);
                })
                .ok();
        })
        .detach();
        cx.spawn_in(window, async move |input, cx| {
            cx.background_executor().timer(PASTE_HOLDS_RETURN_FOR).await;
            input
                .update_in(cx, |input, window, cx| {
                    if input.paste.generation != session {
                        return;
                    }
                    let held = input.paste.held_returns.as_ref();
                    let submits = engine_paste && held.is_some_and(|held| !held.is_empty());
                    let replay = submits && input.focus.is_focused(window);
                    if replay {
                        input.paste.place = None;
                        input.paste.generation += 1;
                    }
                    input.release_held_returns(replay, cx);
                })
                .ok();
        })
        .detach();
    }

    pub(super) fn land_arrived_paste(&mut self, cx: &mut Context<Self>) {
        if self.inline.marked().is_some() {
            return;
        }
        let Some(text) = self.paste.arrived.take() else {
            return;
        };
        let Some(place) = self.paste.place.take() else {
            return;
        };
        if self.inline == InlineText::Completion && self.selection != place {
            self.text.truncate(self.selection.start);
            self.selection.end = self.selection.start;
            self.inline = InlineText::None;
            self.bump_text_revision();
        }
        let start = clamp_to_boundary(&self.text, place.start);
        let place = start..clamp_to_boundary(&self.text, place.end.max(start));
        if self.selection == place {
            self.insert_pasted(&text, cx);
            return;
        }
        let selection = std::mem::replace(&mut self.selection, place.clone());
        let reversed = self.reversed;
        let (length, revision) = (self.text.len(), self.text_revision);
        self.insert_pasted(&text, cx);
        self.selection = if self.text_revision == revision {
            selection
        } else {
            selection_after(selection, &place, self.text.len() + place.len() - length)
        };
        self.reversed = reversed;
        cx.notify();
    }

    pub(super) fn release_held_returns(&mut self, replay: bool, cx: &mut Context<Self>) {
        if let Some(held) = self.paste.held_returns.take()
            && replay
        {
            for kind in held {
                self.press_return(kind, cx);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LATER: u32 = u32::MAX;

    fn edits(length: usize) -> impl Iterator<Item = (Range<usize>, usize)> {
        (0..=length).flat_map(move |start| {
            (start..=length)
                .flat_map(move |end| (0..=2).map(move |inserted| (start..end, inserted)))
        })
    }

    fn check(letters: &[u32], place: &Range<usize>, asked: &Range<usize>) {
        assert!(place.start <= place.end && place.end <= letters.len());
        assert!(
            letters[place.clone()].iter().all(|&letter| letter != LATER),
            "a paste never replaces text typed after it"
        );
        for (at, &letter) in letters.iter().enumerate().filter(|(_, l)| **l != LATER) {
            let letter = letter as usize;
            if letter < asked.start {
                assert!(at < place.start, "text before the paste stays before it");
            } else if letter >= asked.end {
                assert!(at >= place.end, "text after the paste stays after it");
            }
        }
    }

    #[test]
    fn a_waiting_paste_keeps_its_place_through_every_pair_of_edits() {
        const LENGTH: usize = 4;
        for start in 0..=LENGTH {
            for end in start..=LENGTH {
                let asked = start..end;
                for (first, first_inserted) in edits(LENGTH) {
                    let mut letters: Vec<u32> = (0..LENGTH as u32).collect();
                    letters.splice(first.clone(), std::iter::repeat_n(LATER, first_inserted));
                    let place = place_after(asked.clone(), first, first_inserted);
                    check(&letters, &place, &asked);
                    for (second, second_inserted) in edits(letters.len()) {
                        let mut letters = letters.clone();
                        letters.splice(second.clone(), std::iter::repeat_n(LATER, second_inserted));
                        let place = place_after(place.clone(), second, second_inserted);
                        check(&letters, &place, &asked);
                    }
                }
            }
        }
    }

    #[test]
    fn the_selection_keeps_its_text_when_a_paste_lands_elsewhere() {
        assert_eq!(selection_after(5..5, &(0..0), 3), 8..8);
        assert_eq!(selection_after(1..1, &(4..6), 3), 1..1);
        assert_eq!(selection_after(2..4, &(2..2), 3), 5..7);
        assert_eq!(selection_after(0..4, &(4..4), 3), 0..4);
        assert_eq!(selection_after(0..6, &(2..4), 1), 0..5);
        assert_eq!(selection_after(3..3, &(2..5), 1), 2..2);
    }

    #[test]
    fn undo_moves_the_place_by_what_changed() {
        let mut paste = PasteSession::default();
        paste.begin(5..5);
        paste.text_replaced("ab xy", "ab");
        assert_eq!(paste.place, Some(2..2));
        paste.text_replaced("ab", "__ab");
        assert_eq!(paste.place, Some(4..4));
        paste.text_replaced("__ab", "__ab");
        assert_eq!(paste.place, Some(4..4));
    }
}
