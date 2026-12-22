use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, ElementId, IntoElement, KeyDownEvent, KeyUpEvent, RenderOnce, Window,
    prelude::*,
};

use crate::msg::{Emit, Msg};
use crate::primitives::controls::{FirstFocus, PagePanel, presses_focused_button};
use crate::primitives::presence::Showing;
use crate::primitives::sheets::{PromptOpening, PromptScope, prompt_focus};
use crate::sidebar::motion_clock;
use crate::site::model::PROMPT_INPUT_GUARD_MS;
use crate::window::chrome::Chrome;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabFromPage {
    pub count: u64,
    pub back: bool,
}

pub trait PromptKeyHost {
    fn site_prompts_answer_keys(&self) -> bool {
        false
    }

    fn page_holds_keyboard(&self, _window: gpui::AnyWindowHandle) -> bool {
        false
    }

    fn tab_from_page(&self, _tab: &ardia_state::TabId) -> Option<TabFromPage> {
        None
    }
}

#[derive(Default)]
pub(super) struct Keys {
    pub takes_page_keys: bool,
    pub start: Option<FirstFocus>,
    pub close: FirstFocus,
    pub row: Vec<FirstFocus>,
    pub arrows_move_in_row: bool,
    pub escape: Vec<Msg>,
    pub enter: Vec<Msg>,
}

impl Keys {
    pub fn slots<const N: usize>() -> [FirstFocus; N] {
        std::array::from_fn(|_| FirstFocus::default())
    }
}

pub(super) fn prompts_answer_keys(c: &Chrome) -> bool {
    c.host.site_prompts_answer_keys()
}

pub(super) fn with_keys(
    c: &Chrome,
    id: &'static str,
    panel: PagePanel,
    keys: Keys,
    from_page: Option<TabFromPage>,
    showing: Showing,
) -> AnyElement {
    if !prompts_answer_keys(c) {
        return panel.into_any_element();
    }
    KeyedPrompt {
        id: ElementId::NamedChild(std::sync::Arc::new(id.into()), "keys".into()),
        panel,
        keys,
        from_page,
        leaving: showing.leaving,
        emit: c.emit.clone(),
        host: c.host.clone(),
    }
    .into_any_element()
}

fn send_all(emit: &Emit, msgs: &[Msg], window: &mut Window, cx: &mut App) {
    for msg in msgs.iter().cloned() {
        emit.send(msg, window, cx);
    }
}

#[derive(IntoElement)]
struct KeyedPrompt {
    id: ElementId,
    panel: PagePanel,
    keys: Keys,
    from_page: Option<TabFromPage>,
    leaving: bool,
    emit: Emit,
    host: std::sync::Arc<dyn crate::host::UiHost>,
}

impl RenderOnce for KeyedPrompt {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Keys {
            takes_page_keys,
            start,
            close,
            row,
            arrows_move_in_row,
            escape,
            enter,
        } = self.keys;
        let opening = if takes_page_keys {
            PromptOpening::TakesPageKeys(start.clone().unwrap_or_default())
        } else {
            PromptOpening::WaitsForClick
        };
        let emit = self.emit.clone();
        let host = self.host;
        let surface = prompt_focus(
            &self.id,
            PromptScope {
                opening,
                first_tab: close.clone(),
                leaving: self.leaving,
                dismiss: Rc::new(move |window: &mut Window, cx: &mut App| {
                    send_all(&emit, &escape, window, cx)
                }),
            },
            move |window| {
                window.is_window_active() || host.page_holds_keyboard(window.window_handle())
            },
            window,
            cx,
        );
        if let Some(start) = start.filter(|_| surface.is_focused(window)) {
            window.defer(cx, move |window, cx| {
                if let Some(start) = start.get() {
                    window.focus(&start, cx);
                }
            });
        }
        let from_page = self.from_page;
        let entered = window.use_keyed_state(
            ElementId::NamedChild(std::sync::Arc::new(self.id.clone()), "from-page".into()),
            cx,
            move |_, _| EnteredFromPage(from_page),
        );
        if entered.update(cx, |entered, _| entered.is_new(from_page)) && !self.leaving {
            let back = from_page.is_some_and(|from| from.back);
            let surface = surface.clone();
            let row = if back { row.clone() } else { vec![close] };
            window.defer(cx, move |window, cx| match pressable(&row).pop() {
                Some(target) => window.focus(&target, cx),
                None => {
                    window.focus(&surface, cx);
                    window.focus_next_in(&surface, cx);
                }
            });
        }
        let guard = window.use_keyed_state(
            ElementId::NamedChild(std::sync::Arc::new(self.id), "guard".into()),
            cx,
            |_, _| PressGuard::opened(motion_clock::now()),
        );
        let emit = self.emit;
        let released = guard.clone();
        self.panel
            .track_focus(&surface)
            .capture_key_down(move |event: &KeyDownEvent, _, cx| {
                let now = motion_clock::now();
                if presses_focused_button(&event.keystroke)
                    && !guard.update(cx, |guard, _| {
                        guard.pressed(&event.keystroke.key, now, event.is_held)
                    })
                {
                    cx.stop_propagation();
                }
            })
            .capture_key_up(move |event: &KeyUpEvent, _, cx| {
                let now = motion_clock::now();
                if presses_focused_button(&event.keystroke)
                    && !released.update(cx, |guard, _| guard.released(&event.keystroke.key, now))
                {
                    cx.stop_propagation();
                }
            })
            .on_key_down(move |event, window, cx| {
                if arrows_move_in_row
                    && !event.keystroke.modifiers.modified()
                    && let Some(back) = arrow_back(&event.keystroke.key)
                    && let Some(next) = neighbour(&row, back, window)
                {
                    cx.stop_propagation();
                    window.focus(&next, cx);
                    return;
                }
                if event.keystroke.key == "enter"
                    && !event.keystroke.modifiers.modified()
                    && !enter.is_empty()
                {
                    cx.stop_propagation();
                    send_all(&emit, &enter, window, cx);
                }
            })
    }
}

struct EnteredFromPage(Option<TabFromPage>);

impl EnteredFromPage {
    fn is_new(&mut self, from_page: Option<TabFromPage>) -> bool {
        std::mem::replace(&mut self.0, from_page) != from_page && from_page.is_some()
    }
}

fn arrow_back(key: &str) -> Option<bool> {
    match key {
        "left" | "up" => Some(true),
        "right" | "down" => Some(false),
        _ => None,
    }
}

fn pressable(row: &[FirstFocus]) -> smallvec::SmallVec<[gpui::FocusHandle; 3]> {
    row.iter()
        .filter_map(FirstFocus::get)
        .filter(|button| button.tab_stop)
        .collect()
}

fn neighbour(row: &[FirstFocus], back: bool, window: &Window) -> Option<gpui::FocusHandle> {
    let mut row = pressable(row);
    let at = row.iter().position(|button| button.is_focused(window))?;
    let step = if back { row.len() - 1 } else { 1 };
    let next = (at + step) % row.len();
    Some(row.swap_remove(next))
}

struct PressGuard {
    quiet_since: Instant,
    armed: bool,
    down: Option<String>,
    up: Option<(String, Instant)>,
}

const KEY_REPEAT_WINDOW_MS: u64 = 10;

impl PressGuard {
    fn opened(at: Instant) -> Self {
        PressGuard {
            quiet_since: at + crate::primitives::tokens::duration::base(),
            armed: false,
            down: None,
            up: None,
        }
    }

    fn pressed(&mut self, key: &str, now: Instant, held: bool) -> bool {
        let held = held
            || self.up.as_ref().is_some_and(|(up, at)| {
                up == key
                    && now.saturating_duration_since(*at)
                        < Duration::from_millis(KEY_REPEAT_WINDOW_MS)
            });
        let quiet = now.saturating_duration_since(self.quiet_since);
        self.armed |= !held && quiet >= Duration::from_millis(PROMPT_INPUT_GUARD_MS);
        self.quiet_since = self.quiet_since.max(now);
        if held || !self.armed {
            return false;
        }
        self.down = Some(key.to_owned());
        true
    }

    fn released(&mut self, key: &str, now: Instant) -> bool {
        self.up = Some((key.to_owned(), now));
        self.down.take_if(|down| down == key).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPEAT: Duration = Duration::from_millis(30);

    fn opened() -> (PressGuard, Instant) {
        let at = Instant::now();
        (PressGuard::opened(at), at)
    }

    fn settled(at: Instant) -> Instant {
        at + crate::primitives::tokens::duration::base()
            + Duration::from_millis(PROMPT_INPUT_GUARD_MS)
    }

    #[test]
    fn a_press_as_the_prompt_opens_answers_nothing() {
        let (mut guard, at) = opened();
        assert!(!guard.pressed("enter", at, false));
        assert!(!guard.pressed("enter", settled(at), false));
    }

    #[test]
    fn a_press_after_a_quiet_moment_answers() {
        let (mut guard, at) = opened();
        assert!(guard.pressed("enter", settled(at), false));
        assert!(guard.pressed("enter", settled(at) + REPEAT, false));
    }

    #[test]
    fn a_key_held_since_before_the_prompt_never_answers() {
        for marked in [true, false] {
            let (mut guard, at) = opened();
            let mut now = at;
            while now < at + Duration::from_secs(5) {
                assert!(
                    !guard.pressed("enter", now, marked),
                    "held, marked {marked}"
                );
                now += REPEAT;
            }
        }
    }

    #[test]
    fn a_marked_repeat_never_answers_even_long_after_opening() {
        let (mut guard, at) = opened();
        assert!(!guard.pressed("enter", at + Duration::from_secs(5), true));
    }

    #[test]
    fn letting_go_counts_only_for_the_key_that_was_pressed_here() {
        let (mut guard, at) = opened();
        for key in ["enter", "space"] {
            assert!(
                !guard.released(key, at),
                "{key} went down before the prompt"
            );
        }
        assert!(guard.pressed("space", settled(at), false));
        assert!(!guard.released("enter", settled(at)));
        assert!(guard.released("space", settled(at)));
        assert!(
            !guard.released("space", settled(at)),
            "one press answers once"
        );
    }

    #[test]
    fn a_release_and_press_with_no_gap_is_a_held_key_whatever_the_repeat_delay() {
        let (mut guard, at) = opened();
        let mut now = settled(at) + Duration::from_secs(2);
        for _ in 0..50 {
            assert!(!guard.released("enter", now));
            assert!(!guard.pressed("enter", now, false));
            now += REPEAT;
        }
        now += Duration::from_secs(1);
        assert!(guard.pressed("enter", now, false));
        assert!(guard.released("enter", now + REPEAT));
    }
}
