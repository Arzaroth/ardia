use super::{
    MacWindowState, NSNormalWindowLevel, display_id_for_screen, follow_visibility, layout_writes,
};
use block2::RcBlock;
use core_graphics::display::CGDisplay;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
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
    rechecking: bool,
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

    fn starts_rechecking(&mut self) -> bool {
        self.trusted && !std::mem::replace(&mut self.rechecking, true)
    }

    fn keeps_rechecking(&mut self, closed: bool) -> bool {
        self.rechecking = self.trusted && !closed;
        self.rechecking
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

fn on_top_somewhere(window: &NSWindow) -> bool {
    if !window.isVisible() || window.isMiniaturized() || window.level() < NSNormalWindowLevel {
        return false;
    }
    let screen: *mut AnyObject = unsafe { msg_send![window, screen] };
    if display_id_for_screen(screen).is_none_or(|display| CGDisplay::new(display).is_asleep()) {
        return false;
    }
    let frame = window.frame();
    let own = window.windowNumber();
    let object: &AnyObject = window;
    PROBES.iter().any(|(x, y)| {
        let point = NSPoint::new(
            frame.origin.x + frame.size.width * x,
            frame.origin.y + frame.size.height * y,
        );
        let on_top: NSInteger = unsafe {
            msg_send![
                object.class(),
                windowNumberAtPoint: point,
                belowWindowWithWindowNumber: 0 as NSInteger
            ]
        };
        on_top == own
    })
}

pub(super) fn note_sign(window_state: &Rc<Mutex<MacWindowState>>) {
    let (window, system_visible, parked) = {
        let Some(lock) = window_state.try_lock() else {
            return;
        };
        if lock.closed.load(Ordering::Acquire) {
            return;
        }
        let system_visible = lock.system_says_visible();
        let parked = lock.drawable_parking.is_occlusion_parked();
        if system_visible && !parked && !lock.seen_on_screen.trusted() {
            return;
        }
        (Retained::from(lock.native_window()), system_visible, parked)
    };
    let seen = !system_visible && on_top_somewhere(&window);
    let (verdict, starts_rechecking) = {
        let mut lock = window_state.lock();
        let verdict = lock.seen_on_screen.reconsider(system_visible, parked, seen);
        (verdict, lock.seen_on_screen.starts_rechecking())
    };
    if starts_rechecking {
        recheck_while_trusted(window_state);
    }
    match verdict {
        Verdict::Unchanged => {}
        Verdict::Shown => {
            follow_visibility(window_state);
            super::request_unparked_frame(window_state);
        }
        Verdict::Hidden => follow_visibility(window_state),
    }
}

fn recheck_while_trusted(window_state: &Rc<Mutex<MacWindowState>>) {
    let (foreground, background) = {
        let lock = window_state.lock();
        (
            lock.foreground_executor.clone(),
            lock.background_executor.clone(),
        )
    };
    let weak = Rc::downgrade(window_state);
    foreground
        .spawn(async move {
            loop {
                background.timer(RECHECK).await;
                layout_writes::after_callbacks().await;
                let Some(window_state) = weak.upgrade() else {
                    return;
                };
                let keeps_rechecking = {
                    let mut lock = window_state.lock();
                    let closed = lock.closed.load(Ordering::Acquire);
                    lock.seen_on_screen.keeps_rechecking(closed)
                };
                if !keeps_rechecking {
                    return;
                }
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
        Sign { system_visible: bool, seen: bool },
        System { visible: bool },
        Recheck { seen: bool },
    }

    const STEPS: [Step; 8] = [
        Step::Sign {
            system_visible: false,
            seen: false,
        },
        Step::Sign {
            system_visible: false,
            seen: true,
        },
        Step::Sign {
            system_visible: true,
            seen: false,
        },
        Step::Sign {
            system_visible: true,
            seen: true,
        },
        Step::System { visible: false },
        Step::System { visible: true },
        Step::Recheck { seen: false },
        Step::Recheck { seen: true },
    ];

    #[derive(Debug, Default)]
    struct Model {
        seen_on_screen: SeenOnScreen,
        system_visible: bool,
        drawing: bool,
        loops: usize,
    }

    impl Model {
        fn follow(&mut self) {
            self.drawing = self.system_visible || self.seen_on_screen.trusted();
        }

        fn note(&mut self, seen: bool) {
            let verdict = self
                .seen_on_screen
                .reconsider(self.system_visible, !self.drawing, seen);
            if self.seen_on_screen.starts_rechecking() {
                self.loops += 1;
            }
            if verdict != Verdict::Unchanged {
                self.follow();
            }
        }

        fn take(&mut self, step: Step) {
            match step {
                Step::Sign {
                    system_visible,
                    seen,
                } => {
                    self.system_visible = system_visible;
                    self.note(seen);
                }
                Step::System { visible } => {
                    self.system_visible = visible;
                    self.seen_on_screen.system_answered();
                    self.follow();
                }
                Step::Recheck { seen } => {
                    if self.loops > 0 {
                        if self.seen_on_screen.keeps_rechecking(false) {
                            self.note(seen);
                        } else {
                            self.loops -= 1;
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn every_order_of_signs_answers_and_rechecks_draws_exactly_what_can_be_seen() {
        const DEPTH: u32 = 6;
        for sequence in 0..STEPS.len().pow(DEPTH) {
            let mut model = Model::default();
            let mut rest = sequence;
            for _ in 0..DEPTH {
                let step = STEPS[rest % STEPS.len()];
                rest /= STEPS.len();
                let rechecked = matches!(step, Step::Recheck { .. })
                    && model.loops > 0
                    && model.seen_on_screen.trusted();
                model.take(step);
                assert_eq!(
                    model.drawing,
                    model.system_visible || model.seen_on_screen.trusted(),
                    "{sequence}: {step:?} {model:?}"
                );
                assert!(model.loops <= 1, "{sequence}: one recheck at a time");
                assert!(
                    !model.seen_on_screen.trusted() || model.loops == 1,
                    "{sequence}: nothing is trusted without a recheck to end it"
                );
                match step {
                    Step::Sign { seen, .. } => {
                        assert_eq!(model.drawing, model.system_visible || seen, "{sequence}");
                    }
                    Step::System { visible } => assert_eq!(model.drawing, visible, "{sequence}"),
                    Step::Recheck { seen } if rechecked => {
                        assert_eq!(model.drawing, model.system_visible || seen, "{sequence}");
                    }
                    Step::Recheck { .. } => {}
                }
            }
        }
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
