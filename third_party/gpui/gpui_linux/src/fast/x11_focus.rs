//! Keeps the window active while keyboard focus moves into or out of one of
//! its child windows, such as a native WebView embedded in it.
//!
//! X11 reports such moves as `FocusOut`/`FocusIn` with detail
//! `NotifyInferior`; the keyboard never leaves the window, so treating them
//! as deactivation (as upstream does) blurs the window while the child has
//! focus.

use std::cell::Cell;
use x11rb::protocol::xproto::NotifyDetail;

/// Whether a focus event only moves focus between the window and a child.
pub(crate) fn is_inferior(detail: NotifyDetail) -> bool {
    detail == NotifyDetail::INFERIOR
}

pub(crate) fn follows_the_pointer(detail: NotifyDetail) -> bool {
    detail == NotifyDetail::POINTER
}

#[derive(Default)]
pub(crate) struct KeyboardClaim {
    taken_at: Cell<u64>,
}

impl KeyboardClaim {
    pub(crate) fn taken(&self, sequence: u64) {
        self.taken_at.set(sequence);
    }

    pub(crate) fn outdates(&self, event: u16, now: u64) -> bool {
        let age = (now as u16).wrapping_sub(event);
        now.saturating_sub(u64::from(age)) < self.taken_at.get()
    }
}

#[cfg(test)]
mod tests {
    use super::KeyboardClaim;
    use std::collections::VecDeque;

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Holder {
        TopLevel,
        Keyboard,
        Page,
        PageContainer,
        OtherApp,
        Nobody,
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Manager {
        LeavesThePage,
        RefusesThePage,
        RefusesThePageThroughNobody,
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Step {
        GpuiAsksForThePage,
        GpuiTakesTheKeyboard,
        EngineFocusesThePage,
        ManagerFocusesTheTopLevel,
        OtherAppTakesOver,
        PageIsDestroyed,
        GpuiHearsOneEvent,
    }

    const STEPS: [Step; 7] = [
        Step::GpuiAsksForThePage,
        Step::GpuiTakesTheKeyboard,
        Step::EngineFocusesThePage,
        Step::ManagerFocusesTheTopLevel,
        Step::OtherAppTakesOver,
        Step::PageIsDestroyed,
        Step::GpuiHearsOneEvent,
    ];

    enum Heard {
        TopLevelFocused,
        PageFocused(u16),
        PageDestroyed,
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Rule {
        Shipped,
        PageAlwaysReturns,
        LateEventsCount,
    }

    struct Desktop {
        manager: Manager,
        rule: Rule,
        claim: KeyboardClaim,
        holder: Holder,
        active: Holder,
        events: VecDeque<Heard>,
        sequence: u64,
        focus_requests: usize,
        gpui_wants_the_page: bool,
        gpui_knows_the_page: bool,
        page_exists: bool,
    }

    impl Desktop {
        fn new(manager: Manager, rule: Rule, sequence: u64) -> Self {
            Self {
                manager,
                rule,
                claim: KeyboardClaim::default(),
                holder: Holder::Keyboard,
                active: Holder::TopLevel,
                events: VecDeque::new(),
                sequence,
                focus_requests: 0,
                gpui_wants_the_page: false,
                gpui_knows_the_page: true,
                page_exists: true,
            }
        }

        fn focus_moves_to(&mut self, holder: Holder) {
            if self.holder == holder {
                return;
            }
            self.holder = holder;
            match holder {
                Holder::TopLevel => self.events.push_back(Heard::TopLevelFocused),
                Holder::Page => {
                    self.events
                        .push_back(Heard::PageFocused(self.sequence as u16));
                    match self.manager {
                        Manager::LeavesThePage => self.active = Holder::TopLevel,
                        Manager::RefusesThePage => self.focus_moves_to(self.active),
                        Manager::RefusesThePageThroughNobody => {
                            self.focus_moves_to(Holder::Nobody);
                            self.focus_moves_to(self.active);
                        }
                    }
                }
                _ => {}
            }
        }

        fn request_focus(&mut self, holder: Holder) {
            self.sequence += 1;
            self.focus_requests += 1;
            if holder != Holder::Page || self.page_exists {
                self.focus_moves_to(holder);
            }
        }

        fn take_keyboard(&mut self) {
            if matches!(
                self.holder,
                Holder::TopLevel | Holder::Page | Holder::PageContainer
            ) {
                self.request_focus(Holder::Keyboard);
            }
        }

        fn gpui_focuses(&mut self, page: bool) {
            self.gpui_wants_the_page = page;
            if page {
                if self.gpui_knows_the_page {
                    self.request_focus(Holder::Page);
                }
            } else {
                self.take_keyboard();
                self.sequence += 1;
                if self.rule != Rule::LateEventsCount {
                    self.claim.taken(self.sequence);
                }
            }
        }

        fn hear_one_event(&mut self) {
            match self.events.pop_front() {
                Some(Heard::TopLevelFocused) if self.holder == Holder::TopLevel => {
                    if !self.gpui_wants_the_page {
                        self.request_focus(Holder::Keyboard);
                    } else if self.rule == Rule::PageAlwaysReturns && self.gpui_knows_the_page {
                        self.request_focus(Holder::Page);
                    }
                }
                Some(Heard::PageFocused(event))
                    if self.gpui_knows_the_page && !self.gpui_wants_the_page =>
                {
                    self.sequence += 1;
                    if !self.claim.outdates(event, self.sequence) {
                        self.gpui_wants_the_page = true;
                        self.request_focus(Holder::Page);
                    }
                }
                Some(Heard::PageDestroyed) => {
                    self.gpui_knows_the_page = false;
                    if self.holder == Holder::PageContainer {
                        self.focus_moves_to(Holder::TopLevel);
                    }
                }
                _ => {}
            }
        }

        fn take(&mut self, step: Step) {
            match step {
                Step::GpuiAsksForThePage => self.gpui_focuses(true),
                Step::GpuiTakesTheKeyboard => self.gpui_focuses(false),
                Step::EngineFocusesThePage => {
                    if self.engine_can_focus_the_page() {
                        self.focus_moves_to(Holder::Page);
                    }
                }
                Step::ManagerFocusesTheTopLevel => {
                    self.active = Holder::TopLevel;
                    self.focus_moves_to(Holder::TopLevel);
                }
                Step::OtherAppTakesOver => {
                    self.active = Holder::OtherApp;
                    self.focus_moves_to(Holder::OtherApp);
                }
                Step::PageIsDestroyed => {
                    if std::mem::take(&mut self.page_exists) {
                        if self.holder == Holder::Page {
                            self.holder = Holder::PageContainer;
                        }
                        self.events.push_back(Heard::PageDestroyed);
                    }
                }
                Step::GpuiHearsOneEvent => self.hear_one_event(),
            }
        }

        fn engine_can_focus_the_page(&self) -> bool {
            self.page_exists && self.holder != Holder::OtherApp
        }
    }

    fn outcome(manager: Manager, rule: Rule, start: u64, steps: &[Step]) -> Result<(), String> {
        let mut desktop = Desktop::new(manager, rule, start);
        let mut last_request = None;
        let mut refocused_since = 0;
        for &step in steps {
            match step {
                Step::GpuiAsksForThePage | Step::GpuiTakesTheKeyboard => {
                    last_request = Some(step);
                    refocused_since = 0;
                }
                Step::EngineFocusesThePage if desktop.engine_can_focus_the_page() => {
                    last_request = None;
                }
                Step::ManagerFocusesTheTopLevel => refocused_since += 1,
                Step::OtherAppTakesOver => refocused_since = usize::MAX / 2,
                _ => {}
            }
            desktop.take(step);
        }
        let limit = 2 * steps.len();
        while !desktop.events.is_empty() && desktop.focus_requests <= limit {
            desktop.hear_one_event();
        }
        if desktop.focus_requests > limit {
            return Err(format!("more than {limit} focus changes"));
        }
        let gpui_has_the_keys = last_request == Some(Step::GpuiTakesTheKeyboard);
        let expected = if desktop.active == Holder::OtherApp {
            gpui_has_the_keys.then_some(Holder::OtherApp)
        } else if gpui_has_the_keys {
            Some(Holder::Keyboard)
        } else {
            (manager == Manager::LeavesThePage
                && last_request == Some(Step::GpuiAsksForThePage)
                && desktop.page_exists
                && refocused_since == 0)
                .then_some(Holder::Page)
        };
        match expected {
            Some(expected) if desktop.holder != expected => Err(format!(
                "{:?} has the keyboard, not {expected:?}",
                desktop.holder
            )),
            _ => Ok(()),
        }
    }

    fn failures(manager: Manager, rule: Rule, length: u32, start: u64) -> Vec<String> {
        (0..STEPS.len().pow(length))
            .filter_map(|mut order| {
                let steps: Vec<Step> = (0..length)
                    .map(|_| {
                        let step = STEPS[order % STEPS.len()];
                        order /= STEPS.len();
                        step
                    })
                    .collect();
                outcome(manager, rule, start, &steps)
                    .err()
                    .map(|why| format!("{manager:?}, {steps:?}: {why}"))
            })
            .collect()
    }

    const MANAGERS: [Manager; 3] = [
        Manager::LeavesThePage,
        Manager::RefusesThePage,
        Manager::RefusesThePageThroughNobody,
    ];
    const JUST_BEFORE_SEQUENCES_WRAP: u64 = 0x1_fffd;

    #[test]
    fn every_order_of_focus_changes_ends_with_the_keyboard_where_it_belongs() {
        for manager in MANAGERS {
            for length in 1..=6 {
                let failures = failures(manager, Rule::Shipped, length, 0);
                assert!(failures.is_empty(), "{:#?}", &failures[..1]);
            }
            let failures = failures(manager, Rule::Shipped, 5, JUST_BEFORE_SEQUENCES_WRAP);
            assert!(failures.is_empty(), "{:#?}", &failures[..1]);
        }
    }

    #[test]
    fn a_page_that_always_gets_the_keyboard_back_loops_with_a_manager_that_refuses_it() {
        let rule = Rule::PageAlwaysReturns;
        assert!(failures(Manager::LeavesThePage, rule, 4, 0).is_empty());
        for manager in [
            Manager::RefusesThePage,
            Manager::RefusesThePageThroughNobody,
        ] {
            assert!(
                failures(manager, rule, 4, 0)
                    .iter()
                    .any(|failure| failure.ends_with("focus changes"))
            );
        }
    }

    #[test]
    fn a_page_focus_heard_late_would_take_the_keyboard_from_gpui() {
        for manager in MANAGERS {
            assert!(!failures(manager, Rule::LateEventsCount, 2, 0).is_empty());
        }
    }

    #[test]
    fn a_click_into_the_page_that_closes_the_bar_leaves_the_page_the_keyboard() {
        const CLICK: [Step; 3] = [
            Step::EngineFocusesThePage,
            Step::GpuiTakesTheKeyboard,
            Step::GpuiAsksForThePage,
        ];
        for heard in 0..27 {
            let mut desktop = Desktop::new(Manager::LeavesThePage, Rule::Shipped, 0);
            desktop.take(Step::GpuiAsksForThePage);
            desktop.take(Step::GpuiTakesTheKeyboard);
            for (step, times) in CLICK.into_iter().zip([heard % 3, heard / 3 % 3, heard / 9]) {
                desktop.take(step);
                for _ in 0..times {
                    desktop.hear_one_event();
                }
            }
            while !desktop.events.is_empty() {
                desktop.hear_one_event();
            }
            assert_eq!(desktop.holder, Holder::Page, "events heard: {heard}");
            assert!(desktop.gpui_wants_the_page);
        }
    }

    #[test]
    fn a_page_focused_long_after_gpui_took_the_keyboard_still_counts() {
        let claim = KeyboardClaim::default();
        claim.taken(1_000);
        for (sent, now, counts) in [
            (999_u64, 1_010, false),
            (1_000, 1_010, true),
            (41_000, 41_010, true),
            (70_000, 70_000, true),
            (131_071, 131_080, true),
        ] {
            assert_eq!(
                claim.outdates(sent as u16, now),
                !counts,
                "sent at {sent}, heard at {now}"
            );
        }
    }
}
