use std::collections::VecDeque;
use std::ops::Range;
use std::rc::Rc;
use std::time::{Duration, Instant};

const MOST_WAITING: usize = 8;
pub(in crate::primitives::text_input) const PASTE_GIVES_UP_AFTER: Duration =
    Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::primitives::text_input) struct Seen {
    pub typed: String,
    pub selection: Range<usize>,
}

#[derive(Clone, Debug)]
struct Asked {
    text: Rc<str>,
    place: Range<usize>,
}

#[derive(Clone, Debug)]
struct Waiting {
    id: u64,
    place: Range<usize>,
    asked: Asked,
    gives_up_at: Instant,
}

#[derive(Clone, Debug)]
struct HeldReturn<K> {
    kind: K,
    seen: Seen,
}

#[derive(Clone, Debug)]
pub(in crate::primitives::text_input) struct PasteQueue<K> {
    waiting: VecDeque<Waiting>,
    left_to_right: Vec<u64>,
    held: Option<HeldReturn<K>>,
    landing: Option<u64>,
    asked: u64,
}

impl<K> Default for PasteQueue<K> {
    fn default() -> Self {
        Self {
            waiting: VecDeque::new(),
            left_to_right: Vec::new(),
            held: None,
            landing: None,
            asked: 0,
        }
    }
}

fn after_edit(place: Range<usize>, edit: &Range<usize>, inserted: usize) -> Range<usize> {
    if edit.start >= place.end {
        place
    } else if edit.end <= place.start {
        let moved = |at: usize| at - edit.len() + inserted;
        moved(place.start)..moved(place.end)
    } else if inserted == 0 {
        let kept = |at: usize| at - edit.end.min(at).saturating_sub(edit.start);
        kept(place.start)..kept(place.end)
    } else {
        let start = place.start.min(edit.start);
        start..start
    }
}

fn after_earlier_paste(
    place: Range<usize>,
    landed: &Range<usize>,
    inserted: usize,
    goes_before: bool,
) -> Range<usize> {
    let moved = |at: usize| at - landed.len() + inserted;
    let ends_before = place.end <= landed.start;
    let surrounds = place.start <= landed.start && landed.end <= place.end && place != *landed;
    if ends_before && (goes_before || place.start < landed.start) {
        place
    } else if place.start >= landed.end {
        moved(place.start)..moved(place.end)
    } else if surrounds {
        place.start..moved(place.end)
    } else {
        let end = landed.start + inserted;
        end..end
    }
}

pub(super) fn selection_after(
    selection: Range<usize>,
    place: &Range<usize>,
    landed: usize,
) -> Range<usize> {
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

fn changed_span(old: &str, new: &str) -> (Range<usize>, usize) {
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
    (head..old.len() - tail, new.len() - tail - head)
}

impl<K: Copy> PasteQueue<K> {
    pub fn is_waiting(&self) -> bool {
        !self.waiting.is_empty()
    }

    pub fn is_full(&self) -> bool {
        self.waiting.len() >= MOST_WAITING
    }

    pub fn how_many_wait(&self) -> usize {
        self.waiting.len()
    }

    pub fn has(&self, id: u64) -> bool {
        self.waiting.iter().any(|waiting| waiting.id == id)
    }

    pub fn ask(&mut self, text: &str, place: Range<usize>, now: Instant) -> Option<u64> {
        self.held = None;
        if self.is_full() {
            return None;
        }
        self.asked += 1;
        let place_of = |id: &u64| self.waiting.iter().find(|w| w.id == *id).map(|w| &w.place);
        let at = self
            .left_to_right
            .iter()
            .position(|id| {
                place_of(id).is_some_and(|other| other.start >= place.end && *other != place)
            })
            .unwrap_or(self.left_to_right.len());
        self.left_to_right.insert(at, self.asked);
        self.waiting.push_back(Waiting {
            id: self.asked,
            place: place.clone(),
            asked: Asked {
                text: text.into(),
                place,
            },
            gives_up_at: now + PASTE_GIVES_UP_AFTER,
        });
        Some(self.asked)
    }

    pub fn time_left(&self, id: u64, now: Instant) -> Duration {
        self.waiting
            .iter()
            .find(|waiting| waiting.id == id)
            .map_or(Duration::ZERO, |waiting| {
                waiting.gives_up_at.saturating_duration_since(now)
            })
    }

    pub fn person_moved(&mut self) {
        if self.landing.is_none() {
            self.held = None;
        }
    }

    pub fn edited(&mut self, edit: Range<usize>, inserted: usize) {
        if let Some(id) = self.landing {
            let order = &self.left_to_right;
            let landing = order.iter().position(|other| *other == id);
            for waiting in &mut self.waiting {
                let goes_before = order.iter().position(|other| *other == waiting.id) < landing;
                waiting.place =
                    after_earlier_paste(waiting.place.clone(), &edit, inserted, goes_before);
            }
            return;
        }
        self.held = None;
        self.refreshed(edit, inserted);
    }

    pub fn refreshed(&mut self, edit: Range<usize>, inserted: usize) {
        for waiting in &mut self.waiting {
            waiting.place = after_edit(waiting.place.clone(), &edit, inserted);
        }
        self.sort();
    }

    fn sort(&mut self) {
        let waiting = &self.waiting;
        self.left_to_right
            .retain(|id| waiting.iter().any(|w| w.id == *id));
        self.left_to_right.sort_by_key(|id| {
            waiting
                .iter()
                .find(|w| w.id == *id)
                .map_or(0, |w| w.place.start)
        });
    }

    pub fn restored(&mut self, old: &str, new: &str) {
        self.held = None;
        let (edit, inserted) = changed_span(old, new);
        for waiting in &mut self.waiting {
            waiting.place = if *waiting.asked.text == *new {
                waiting.asked.place.clone()
            } else {
                after_edit(waiting.place.clone(), &edit, inserted)
            };
        }
        self.sort();
    }

    pub fn call_off(&mut self) {
        self.waiting.clear();
        self.left_to_right.clear();
        self.held = None;
    }

    pub fn drop_return(&mut self) {
        self.held = None;
    }

    pub fn take(&mut self, id: u64) -> Option<Range<usize>> {
        let at = self.waiting.iter().position(|waiting| waiting.id == id)?;
        self.landing = Some(id);
        self.waiting.remove(at).map(|waiting| waiting.place)
    }

    pub fn hold_return(&mut self, kind: K, seen: Seen) -> bool {
        if self.waiting.is_empty() {
            return false;
        }
        if self.held.as_ref().is_none_or(|held| held.seen != seen) {
            self.held = Some(HeldReturn { kind, seen });
        }
        true
    }

    pub fn settled(&mut self, ok: bool, before: &Seen, after: Seen) -> Option<K> {
        if self.landing.take().is_some() {
            self.sort();
        }
        let held = self.held.take()?;
        if !ok || held.seen != *before {
            return None;
        }
        if self.waiting.is_empty() {
            return Some(held.kind);
        }
        self.held = Some(HeldReturn {
            kind: held.kind,
            seen: after,
        });
        None
    }
}

#[cfg(test)]
mod tests;
