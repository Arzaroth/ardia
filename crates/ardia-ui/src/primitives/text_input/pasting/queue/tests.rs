use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Paste,
    Return,
    Type,
    Left,
    End,
    SelectAll,
    Undo,
    LeaveField,
    ReplaceText,
    SlowReadAnswers,
    ReadFails,
    NothingToPaste,
    HalfTheLimitPasses,
}

const EVENTS: [Event; 13] = [
    Event::Paste,
    Event::Return,
    Event::Type,
    Event::Left,
    Event::End,
    Event::SelectAll,
    Event::Undo,
    Event::LeaveField,
    Event::ReplaceText,
    Event::SlowReadAnswers,
    Event::ReadFails,
    Event::NothingToPaste,
    Event::HalfTheLimitPasses,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ended {
    Waiting,
    Landed,
    Told,
    Nothing,
}

#[derive(Clone, Debug)]
struct Press {
    id: u64,
    before: String,
    after: String,
    earlier: Vec<(usize, bool)>,
    text_came_back: bool,
    asked_at: Duration,
    ended: Ended,
}

#[derive(Clone, Debug)]
struct Pressed {
    on: String,
    replaces: Vec<(usize, String)>,
    pastes: usize,
    disturbed: bool,
    failed: bool,
}

#[derive(Clone)]
struct Field {
    text: String,
    selection: Range<usize>,
    undo: Vec<(String, Range<usize>)>,
    queue: PasteQueue<()>,
    reads: VecDeque<usize>,
    presses: Vec<Press>,
    typed: u8,
    gone: String,
    pressed: Option<Pressed>,
    submitted: u32,
    opened: Instant,
    now: Duration,
}

impl Field {
    fn new(selection: Range<usize>) -> Self {
        Self {
            text: "abc".into(),
            selection,
            undo: Vec::new(),
            queue: PasteQueue::default(),
            reads: VecDeque::new(),
            presses: Vec::new(),
            typed: 0,
            gone: String::new(),
            pressed: None,
            submitted: 0,
            opened: crate::sidebar::motion_clock::now(),
            now: Duration::ZERO,
        }
    }

    fn clock(&self) -> Instant {
        self.opened + self.now
    }

    fn give_up_on_late_pastes(&mut self) {
        while let Some(press) = self.reads.front() {
            let id = self.presses[*press].id;
            if self.queue.has(id) && !self.queue.time_left(id, self.clock()).is_zero() {
                break;
            }
            self.answer(Ended::Told);
        }
        for press in &self.presses {
            assert!(
                press.ended != Ended::Waiting || self.now < press.asked_at + PASTE_GIVES_UP_AFTER,
                "no paste waits past its own limit"
            );
        }
    }

    fn seen(&self) -> Seen {
        Seen {
            typed: self.text.clone(),
            selection: self.selection.clone(),
        }
    }

    fn pasted(press: usize) -> String {
        let first = b'A' + 2 * press as u8;
        String::from_utf8(vec![first, first + 1]).unwrap()
    }

    fn is_pasted(letter: char) -> bool {
        letter.is_ascii_uppercase()
    }

    fn disturb(&mut self) {
        if let Some(pressed) = &mut self.pressed {
            pressed.disturbed = true;
        }
    }

    fn select(&mut self, selection: Range<usize>) {
        self.selection = selection;
        self.queue.person_moved();
        self.disturb();
    }

    fn note_removed(&mut self, old: &str) {
        let removed: String = old.chars().filter(|c| !self.text.contains(*c)).collect();
        self.gone.push_str(&removed);
    }

    fn replace(&mut self, range: Range<usize>, with: &str) {
        self.undo.push((self.text.clone(), self.selection.clone()));
        let old = self.text.clone();
        self.text.replace_range(range.clone(), with);
        let caret = range.start + with.len();
        self.selection = caret..caret;
        self.note_removed(&old);
    }

    fn places(&self) -> Vec<Range<usize>> {
        self.queue.waiting.iter().map(|w| w.place.clone()).collect()
    }

    fn apply(&mut self, event: Event) {
        match event {
            Event::Paste => self.paste(),
            Event::Return => self.press_return(),
            Event::Type => {
                let letter = char::from(b'0' + self.typed).to_string();
                self.typed += 1;
                let range = self.selection.clone();
                self.replace(range.clone(), &letter);
                self.queue.edited(range, 1);
                self.disturb();
            }
            Event::Left => {
                let at = if self.selection.is_empty() {
                    self.selection.start.saturating_sub(1)
                } else {
                    self.selection.start
                };
                self.select(at..at);
            }
            Event::End => self.select(self.text.len()..self.text.len()),
            Event::SelectAll => self.select(0..self.text.len()),
            Event::Undo => {
                if let Some((text, selection)) = self.undo.pop() {
                    let old = std::mem::replace(&mut self.text, text);
                    self.queue.restored(&old, &self.text);
                    self.selection = selection;
                    self.note_removed(&old);
                    if self.text.chars().any(|letter| self.gone.contains(letter)) {
                        for press in &mut self.presses {
                            press.text_came_back = true;
                        }
                    }
                    self.disturb();
                }
            }
            Event::LeaveField => {
                self.queue.drop_return();
                self.disturb();
            }
            Event::ReplaceText => {
                let old = std::mem::replace(&mut self.text, "xyz".into());
                self.note_removed(&old);
                self.selection = 3..3;
                self.undo.clear();
                self.queue.call_off();
                self.disturb();
            }
            Event::SlowReadAnswers => self.answer(Ended::Landed),
            Event::ReadFails => self.answer(Ended::Told),
            Event::NothingToPaste => self.answer(Ended::Nothing),
            Event::HalfTheLimitPasses => {
                self.now += PASTE_GIVES_UP_AFTER / 2;
                self.give_up_on_late_pastes();
            }
        }
        for place in self.places() {
            assert!(place.start <= place.end && place.end <= self.text.len());
        }
    }

    fn paste(&mut self) {
        let place = self.selection.clone();
        let earlier = self
            .queue
            .waiting
            .iter()
            .filter(|waiting| {
                let inside = place.start <= waiting.place.start && waiting.place.end <= place.end;
                let touches_an_end =
                    waiting.place.start >= place.end || waiting.place.end <= place.start;
                !inside || waiting.place == place || touches_an_end
            })
            .map(|waiting| {
                let press = self.presses.iter().position(|p| p.id == waiting.id);
                let follows = waiting.place.start >= place.end && waiting.place != place;
                (press.expect("a known paste"), follows)
            })
            .collect();
        let id = self
            .queue
            .ask(&self.text, place.clone(), self.clock())
            .expect("there is room");
        self.disturb();
        self.reads.push_back(self.presses.len());
        self.presses.push(Press {
            id,
            before: self.text[..place.start].to_owned(),
            after: self.text[place.end..].to_owned(),
            earlier,
            text_came_back: false,
            asked_at: self.now,
            ended: Ended::Waiting,
        });
    }

    fn press_return(&mut self) {
        let places = self.places();
        if !self.queue.hold_return((), self.seen()) {
            return;
        }
        let undisturbed = self
            .pressed
            .as_ref()
            .is_some_and(|p| !p.disturbed && !p.failed);
        if undisturbed {
            return;
        }
        let replaces = places
            .into_iter()
            .zip(&self.queue.waiting)
            .map(|(place, waiting)| {
                let press = self.presses.iter().position(|p| p.id == waiting.id);
                (press.expect("a known paste"), self.text[place].to_owned())
            })
            .collect();
        self.pressed = Some(Pressed {
            on: self.text.clone(),
            replaces,
            pastes: self.presses.len(),
            disturbed: false,
            failed: false,
        });
    }

    fn answer(&mut self, answer: Ended) {
        let Some(press) = self.reads.pop_front() else {
            return;
        };
        assert_eq!(self.presses[press].ended, Ended::Waiting);
        let before = self.seen();
        let Some(place) = self.queue.take(self.presses[press].id) else {
            self.presses[press].ended = Ended::Told;
            return;
        };
        self.presses[press].ended = answer;
        if answer == Ended::Landed {
            self.land(press, place);
        }
        let ok = answer != Ended::Told;
        if !ok && let Some(pressed) = &mut self.pressed {
            pressed.failed = true;
        }
        let after = self.seen();
        if self.queue.settled(ok, &before, after).is_some() {
            self.submit();
        } else if self.queue.waiting.is_empty()
            && let Some(pressed) = self.pressed.take()
        {
            assert!(
                pressed.disturbed || pressed.failed,
                "an undisturbed Return is never lost"
            );
        }
    }

    fn land(&mut self, press: usize, place: Range<usize>) {
        let pasted = Self::pasted(press);
        assert!(!self.text.contains(&pasted), "a paste lands once");
        let selection = self.selection.clone();
        self.replace(place.clone(), &pasted);
        self.queue.edited(place.clone(), pasted.len());
        if selection != place {
            self.selection = selection_after(selection, &place, pasted.len());
        }
        let at = self.text.find(&pasted).expect("the paste is in the text");
        let position = |letter: char| self.text.find(letter);
        let asked = &self.presses[press];
        let kept = |letter: &char| !self.gone.contains(*letter);
        for letter in asked.before.chars().filter(kept) {
            assert!(
                position(letter).is_none_or(|p| p < at),
                "{letter} stays before"
            );
        }
        for letter in asked.after.chars().filter(kept) {
            assert!(
                position(letter).is_none_or(|p| p > at),
                "{letter} stays after"
            );
        }
        for (earlier, follows) in asked
            .earlier
            .iter()
            .filter(|(earlier, _)| !asked.text_came_back && !self.presses[*earlier].text_came_back)
        {
            let letter = Self::pasted(*earlier).chars().next().unwrap();
            if let Some(p) = position(letter).filter(|_| kept(&letter)) {
                assert_eq!(p > at, *follows, "pastes keep the order they were made in");
            }
        }
    }

    fn submit(&mut self) {
        let pressed = self.pressed.take().expect("a Return was pressed");
        assert!(!pressed.failed, "a failed paste drops the Return");
        assert!(
            !pressed.disturbed,
            "a Return never outlives an edit, a caret move, a blur or a newer paste"
        );
        assert!(self.queue.waiting.is_empty());
        let later: String = (0..self.presses.len())
            .skip(pressed.pastes)
            .map(Self::pasted)
            .collect();
        let without_pastes = |text: &str| -> String {
            text.chars()
                .filter(|letter| !Self::is_pasted(*letter))
                .collect()
        };
        assert!(!self.text.chars().any(|letter| later.contains(letter)));
        let replaced: String = pressed
            .replaces
            .iter()
            .filter(|(press, _)| self.presses[*press].ended == Ended::Landed)
            .map(|(_, letters)| letters.as_str())
            .collect();
        let expected: String = pressed
            .on
            .chars()
            .filter(|letter| !replaced.contains(*letter))
            .collect();
        assert_eq!(
            without_pastes(&self.text),
            without_pastes(&expected),
            "Return submits the text it was pressed on, with its pastes"
        );
        self.submitted += 1;
    }

    fn finish(mut self) {
        while !self.reads.is_empty() {
            self.apply(Event::SlowReadAnswers);
        }
        assert!(self.queue.held.is_none(), "no Return outlives its pastes");
        for press in &self.presses {
            assert_ne!(press.ended, Ended::Waiting, "every paste ends");
        }
    }
}

fn explore(field: &Field, left: usize, path: &mut History, ends: &mut u64) {
    field.clone().finish();
    *ends += 1;
    if left == 0 {
        return;
    }
    for event in EVENTS {
        let answers = matches!(
            event,
            Event::SlowReadAnswers
                | Event::ReadFails
                | Event::NothingToPaste
                | Event::HalfTheLimitPasses
        );
        if answers && field.reads.is_empty() || event == Event::Undo && field.undo.is_empty() {
            continue;
        }
        path.0.push(event);
        let mut next = field.clone();
        next.apply(event);
        explore(&next, left - 1, path, ends);
        path.0.pop();
    }
}

struct History(Vec<Event>);

impl Drop for History {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("after {:?}", self.0);
        }
    }
}

fn depth() -> usize {
    option_env!("PASTE_MODEL_DEPTH").map_or(5, |depth| depth.parse().unwrap())
}

#[test]
fn every_paste_ends_once_in_its_place_and_return_submits_only_what_it_was_pressed_on() {
    let mut ends = 0;
    for selection in [3..3, 1..1, 0..2] {
        let mut path = History(Vec::new());
        explore(&Field::new(selection), depth(), &mut path, &mut ends);
    }
    assert!(ends > 10_000, "{ends} histories");
}

#[test]
fn a_return_waits_for_its_paste_and_then_submits_once() {
    let mut field = Field::new(3..3);
    for event in [
        Event::Paste,
        Event::Return,
        Event::Return,
        Event::SlowReadAnswers,
    ] {
        field.apply(event);
    }
    assert_eq!((field.text.as_str(), field.submitted), ("abcAB", 1));
}

#[test]
fn a_newer_paste_takes_the_return_away_and_both_pastes_land_in_order() {
    let mut field = Field::new(0..2);
    let events = [
        Event::Paste,
        Event::Return,
        Event::Paste,
        Event::SlowReadAnswers,
        Event::SlowReadAnswers,
    ];
    for event in events {
        field.apply(event);
    }
    assert_eq!((field.text.as_str(), field.submitted), ("ABCDc", 0));
}

#[test]
fn only_so_many_pastes_wait_in_one_field() {
    let now = crate::sidebar::motion_clock::now();
    let mut queue = PasteQueue::<()>::default();
    for _ in 0..MOST_WAITING {
        assert!(queue.ask("", 0..0, now).is_some());
    }
    assert!(queue.ask("", 0..0, now).is_none());
    queue.take(1).unwrap();
    assert!(queue.ask("", 0..0, now).is_some());
}

#[test]
fn a_return_is_dropped_when_the_caret_leaves_and_comes_back() {
    let mut field = Field::new(3..3);
    for event in [
        Event::Paste,
        Event::Return,
        Event::Left,
        Event::End,
        Event::SlowReadAnswers,
    ] {
        field.apply(event);
    }
    assert_eq!((field.text.as_str(), field.submitted), ("abcAB", 0));
}

#[test]
fn queued_pastes_give_up_together_when_their_own_time_is_over() {
    let mut field = Field::new(3..3);
    for event in [
        Event::Paste,
        Event::Paste,
        Event::Return,
        Event::HalfTheLimitPasses,
        Event::Paste,
        Event::HalfTheLimitPasses,
    ] {
        field.apply(event);
    }
    let ended: Vec<Ended> = field.presses.iter().map(|press| press.ended).collect();
    assert_eq!(ended, [Ended::Told, Ended::Told, Ended::Waiting]);
    assert_eq!(field.submitted, 0);
}
