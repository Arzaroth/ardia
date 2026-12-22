use super::{
    MacWindowState, NSNormalWindowLevel, display_id_for_screen, follow_visibility, layout_writes,
};
use block2::RcBlock;
use core_graphics::display::{CGDirectDisplayID, CGDisplay};
use objc2::runtime::{AnyClass, AnyObject};
use objc2::{class, msg_send};
use objc2_app_kit::{NSEventType, NSWindow, NSWorkspace};
use objc2_foundation::{NSInteger, NSPoint, NSString};
use parking_lot::Mutex;
use std::ptr::{self, NonNull};
use std::rc::Rc;
use std::sync::Once;
use std::sync::atomic::Ordering;
use std::time::Duration;

const RECHECK: Duration = Duration::from_secs(2);

const PROBES: [(f64, f64); 9] = [
    (0.5, 0.5),
    (0.1, 0.1),
    (0.5, 0.1),
    (0.9, 0.1),
    (0.1, 0.5),
    (0.9, 0.5),
    (0.1, 0.9),
    (0.5, 0.9),
    (0.9, 0.9),
];

const WORKSPACE_SIGNS: [&str; 3] = [
    "NSWorkspaceScreensDidWakeNotification",
    "NSWorkspaceActiveSpaceDidChangeNotification",
    "NSWorkspaceSessionDidBecomeActiveNotification",
];

const UNLOCKED: &str = "com.apple.screenIsUnlocked";

#[derive(Debug, Default)]
pub(super) struct SeenOnScreen {
    trusted: bool,
    asking: bool,
    ask_again: bool,
    recheck_armed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    Unchanged,
    Shown,
    Hidden,
}

impl SeenOnScreen {
    pub(super) fn trusted(&self) -> bool {
        self.trusted
    }

    pub(super) fn system_answered(&mut self) {
        self.trusted = false;
        self.outdate_the_question();
    }

    fn outdate_the_question(&mut self) {
        self.ask_again = self.asking;
    }

    fn starts_asking(&mut self) -> bool {
        self.outdate_the_question();
        !std::mem::replace(&mut self.asking, true)
    }

    fn answered(&mut self) -> bool {
        self.asking = false;
        std::mem::take(&mut self.ask_again)
    }

    fn reconsider(&mut self, system_visible: bool, parked: bool, seen: bool) -> Verdict {
        let was_trusted = std::mem::replace(&mut self.trusted, !system_visible && seen);
        match (was_trusted, self.trusted) {
            (false, true) => Verdict::Shown,
            (true, false) if !system_visible => Verdict::Hidden,
            _ if system_visible && parked => Verdict::Shown,
            _ => Verdict::Unchanged,
        }
    }

    fn arms_a_recheck(&mut self) -> bool {
        self.trusted && !std::mem::replace(&mut self.recheck_armed, true)
    }

    fn rechecks(&mut self) -> bool {
        self.recheck_armed = false;
        self.trusted
    }
}

pub(super) fn is_press(event_type: NSEventType) -> bool {
    matches!(
        event_type,
        NSEventType::LeftMouseDown
            | NSEventType::RightMouseDown
            | NSEventType::OtherMouseDown
            | NSEventType::KeyDown
    )
}

struct Question {
    class: &'static AnyClass,
    window: NSInteger,
    display: CGDirectDisplayID,
    points: [NSPoint; PROBES.len()],
}

impl Question {
    fn about(window: &NSWindow) -> Option<Self> {
        if !window.isVisible() || window.isMiniaturized() || window.level() < NSNormalWindowLevel {
            return None;
        }
        let screen: *mut AnyObject = unsafe { msg_send![window, screen] };
        let display = display_id_for_screen(screen)?;
        let frame = window.frame();
        let object: &AnyObject = window;
        Some(Self {
            class: object.class(),
            window: window.windowNumber(),
            display,
            points: PROBES.map(|(x, y)| {
                NSPoint::new(
                    frame.origin.x + frame.size.width * x,
                    frame.origin.y + frame.size.height * y,
                )
            }),
        })
    }

    fn on_top_somewhere(&self) -> bool {
        !CGDisplay::new(self.display).is_asleep()
            && self.points.iter().any(|point| {
                let on_top: NSInteger = unsafe {
                    msg_send![
                        self.class,
                        windowNumberAtPoint: *point,
                        belowWindowWithWindowNumber: 0 as NSInteger
                    ]
                };
                on_top == self.window
            })
    }
}

pub(super) fn note_sign(window_state: &Rc<Mutex<MacWindowState>>) {
    let question = {
        let Some(mut lock) = window_state.try_lock() else {
            return;
        };
        if lock.closed.load(Ordering::Acquire) {
            return;
        }
        if lock.system_says_visible() {
            if !lock.drawable_parking.is_occlusion_parked() && !lock.seen_on_screen.trusted() {
                return;
            }
            None
        } else {
            let question = Question::about(lock.native_window());
            if question.is_some() && !lock.seen_on_screen.starts_asking() {
                return;
            }
            question
        }
    };
    if question.is_none() {
        window_state.lock().seen_on_screen.outdate_the_question();
    }
    match question {
        Some(question) => ask(window_state, question),
        None => settle(window_state, false),
    }
}

fn ask(window_state: &Rc<Mutex<MacWindowState>>, question: Question) {
    let (foreground, background) = {
        let lock = window_state.lock();
        (
            lock.foreground_executor.clone(),
            lock.background_executor.clone(),
        )
    };
    let weak = Rc::downgrade(window_state);
    let answer = background.spawn(async move { question.on_top_somewhere() });
    foreground
        .spawn(async move {
            let seen = answer.await;
            layout_writes::after_callbacks().await;
            let Some(window_state) = weak.upgrade() else {
                return;
            };
            let ask_again = window_state.lock().seen_on_screen.answered();
            if ask_again {
                note_sign(&window_state);
            } else {
                settle(&window_state, seen);
            }
        })
        .detach();
}

fn settle(window_state: &Rc<Mutex<MacWindowState>>, seen: bool) {
    let verdict = {
        let mut lock = window_state.lock();
        if lock.closed.load(Ordering::Acquire) {
            return;
        }
        let system_visible = lock.system_says_visible();
        let parked = lock.drawable_parking.is_occlusion_parked();
        lock.seen_on_screen.reconsider(system_visible, parked, seen)
    };
    if verdict == Verdict::Unchanged {
        return;
    }
    log::debug!("asked whether a window is on top: {verdict:?}");
    follow_visibility(window_state);
    if verdict == Verdict::Shown {
        super::request_unparked_frame(window_state);
    }
}

pub(super) fn note_draw(window_state: &Rc<Mutex<MacWindowState>>) {
    let (foreground, background) = {
        let mut lock = window_state.lock();
        if !lock.seen_on_screen.arms_a_recheck() {
            return;
        }
        (
            lock.foreground_executor.clone(),
            lock.background_executor.clone(),
        )
    };
    let weak = Rc::downgrade(window_state);
    foreground
        .spawn(async move {
            background.timer(RECHECK).await;
            layout_writes::after_callbacks().await;
            let Some(window_state) = weak.upgrade() else {
                return;
            };
            let rechecks = window_state.lock().seen_on_screen.rechecks();
            if rechecks {
                note_sign(&window_state);
            }
        })
        .detach();
}

pub(super) fn watch_the_screen() {
    static WATCHING: Once = Once::new();
    WATCHING.call_once(|| {
        let workspace = NSWorkspace::sharedWorkspace().notificationCenter();
        let distributed: *mut AnyObject =
            unsafe { msg_send![class!(NSDistributedNotificationCenter), defaultCenter] };
        for name in WORKSPACE_SIGNS {
            observe(&workspace, name);
        }
        if let Some(distributed) = unsafe { distributed.as_ref() } {
            observe(distributed, UNLOCKED);
        }
    });
}

fn observe(center: &AnyObject, name: &str) {
    let block = RcBlock::new(|_: NonNull<AnyObject>| {
        if crate::main_thread_marker().is_some() {
            for window_state in super::all_window_states() {
                note_sign(&window_state);
            }
        }
    });
    let name = NSString::from_str(name);
    let _: *mut AnyObject = unsafe {
        msg_send![
            center,
            addObserverForName: &*name,
            object: ptr::null::<AnyObject>(),
            queue: ptr::null::<AnyObject>(),
            usingBlock: &*block
        ]
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, Debug)]
    enum Step {
        Sign,
        SystemSays { visible: bool },
        SystemSilentlyHides,
        Covered(bool),
        Answer,
        Draw,
        RecheckTimer,
    }

    const STEPS: [Step; 9] = [
        Step::Sign,
        Step::SystemSays { visible: false },
        Step::SystemSays { visible: true },
        Step::SystemSilentlyHides,
        Step::Covered(false),
        Step::Covered(true),
        Step::Answer,
        Step::Draw,
        Step::RecheckTimer,
    ];

    #[derive(Debug, Default)]
    struct Model {
        seen_on_screen: SeenOnScreen,
        system_visible: bool,
        covered: bool,
        shown: bool,
        in_flight: Option<bool>,
        timers: usize,
        asked: usize,
    }

    impl Model {
        fn follow(&mut self) {
            self.shown = self.system_visible || self.seen_on_screen.trusted();
        }

        fn settle(&mut self, seen: bool) {
            let verdict = self
                .seen_on_screen
                .reconsider(self.system_visible, !self.shown, seen);
            if verdict != Verdict::Unchanged {
                self.follow();
            }
        }

        fn sign(&mut self) {
            if self.system_visible {
                self.seen_on_screen.outdate_the_question();
                self.settle(false);
            } else if self.seen_on_screen.starts_asking() {
                assert!(self.in_flight.is_none(), "one question at a time");
                self.in_flight = Some(!self.covered);
                self.asked += 1;
            }
        }

        fn take(&mut self, step: Step) {
            match step {
                Step::Sign => self.sign(),
                Step::SystemSays { visible } => {
                    self.system_visible = visible;
                    self.seen_on_screen.system_answered();
                    self.follow();
                }
                Step::SystemSilentlyHides => {
                    if self.system_visible {
                        self.system_visible = false;
                        self.shown = false;
                    }
                }
                Step::Covered(covered) => self.covered = covered,
                Step::Answer => {
                    if let Some(seen) = self.in_flight.take() {
                        if self.seen_on_screen.answered() {
                            self.sign();
                        } else {
                            self.settle(seen);
                        }
                    }
                }
                Step::Draw => {
                    if self.shown && self.seen_on_screen.arms_a_recheck() {
                        self.timers += 1;
                    }
                }
                Step::RecheckTimer => {
                    if self.timers > 0 {
                        self.timers -= 1;
                        if self.seen_on_screen.rechecks() {
                            self.sign();
                        }
                    }
                }
            }
        }

        fn finish_asking(&mut self) {
            for _ in 0..2 {
                self.take(Step::Answer);
            }
            assert!(self.in_flight.is_none(), "asking ends: {self:?}");
        }
    }

    fn every_sequence(depth: u32, mut check: impl FnMut(Model, usize)) {
        for sequence in 0..STEPS.len().pow(depth) {
            let mut model = Model::default();
            let mut rest = sequence;
            for _ in 0..depth {
                model.take(STEPS[rest % STEPS.len()]);
                rest /= STEPS.len();
                assert_eq!(
                    model.shown,
                    model.system_visible || model.seen_on_screen.trusted(),
                    "{sequence}: {model:?}"
                );
                assert!(model.timers <= 1, "{sequence}: one timer at a time");
            }
            check(model, sequence);
        }
    }

    #[test]
    fn a_sign_after_any_history_shows_exactly_what_can_be_seen() {
        every_sequence(6, |mut model, sequence| {
            model.take(Step::Sign);
            model.finish_asking();
            assert_eq!(
                model.shown,
                model.system_visible || !model.covered,
                "{sequence}: {model:?}"
            );
        });
    }

    #[test]
    fn a_covered_window_goes_quiet_after_a_draw_and_an_idle_one_never_asks() {
        every_sequence(6, |mut model, sequence| {
            model.finish_asking();
            model.take(Step::RecheckTimer);
            model.finish_asking();
            let asked = model.asked;
            for _ in 0..3 {
                model.take(Step::RecheckTimer);
            }
            assert_eq!(model.asked, asked, "{sequence}: nothing drew, nothing asks");

            model.take(Step::Covered(true));
            model.take(Step::Draw);
            model.take(Step::RecheckTimer);
            model.finish_asking();
            assert_eq!(model.shown, model.system_visible, "{sequence}: {model:?}");
            let asked = model.asked;
            for _ in 0..3 {
                model.take(Step::Draw);
                model.take(Step::RecheckTimer);
            }
            assert_eq!(model.asked, asked, "{sequence}: a quiet window never asks");
        });
    }

    #[test]
    fn only_presses_are_signs() {
        for press in [
            NSEventType::LeftMouseDown,
            NSEventType::RightMouseDown,
            NSEventType::OtherMouseDown,
            NSEventType::KeyDown,
        ] {
            assert!(is_press(press));
        }
        for other in [
            NSEventType::MouseMoved,
            NSEventType::ScrollWheel,
            NSEventType::LeftMouseUp,
            NSEventType::KeyUp,
            NSEventType::FlagsChanged,
        ] {
            assert!(!is_press(other));
        }
    }
}
