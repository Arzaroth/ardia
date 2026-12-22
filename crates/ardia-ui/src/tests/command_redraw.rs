use std::time::{Duration, Instant};

use gpui::{STEPPED_ANIMATION_CLOCK, TestAppContext};

use super::support::Browser;

struct SteppedClock(Instant);

impl SteppedClock {
    fn start() -> Self {
        let base = Instant::now();
        STEPPED_ANIMATION_CLOCK.with(|clock| clock.set(Some((base, Duration::ZERO))));
        Self(base)
    }

    fn page_left_after_frames(&self, browser: &Browser, cx: &mut TestAppContext) -> f32 {
        for _ in 0..90 {
            STEPPED_ANIMATION_CLOCK.with(|clock| {
                let ahead = clock.get().map_or(Duration::ZERO, |(_, ahead)| ahead);
                clock.set(Some((self.0, ahead + Duration::from_millis(16))));
            });
            cx.serve_scheduled_frame(browser.handle.into());
            cx.run_until_parked();
        }
        f32::from(browser.drawn(cx, "page").origin.x)
    }
}

impl Drop for SteppedClock {
    fn drop(&mut self) {
        STEPPED_ANIMATION_CLOCK.with(|clock| clock.set(None));
    }
}

#[gpui::test]
fn hiding_the_sidebar_by_its_shortcut_reaches_the_screen_without_another_action(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let clock = SteppedClock::start();
    let shown = f32::from(browser.drawn(cx, "page").origin.x);
    browser.keys(cx, "cmd-s");
    let hidden = clock.page_left_after_frames(&browser, cx);
    let docked = browser.view(cx, |view| {
        view.dock.value(crate::sidebar::motion_clock::now())
    });
    browser.redraw(cx);
    let forced = f32::from(browser.drawn(cx, "page").origin.x);
    println!(
        "command_redraw: shown {shown}, drawn on its own {hidden}, after a forced redraw {forced}, dock {docked}"
    );
    assert!(
        hidden < shown,
        "the page takes the sidebar's place in the drawn frame: {shown} -> {hidden}"
    );
    browser.keys(cx, "cmd-s");
    let back = clock.page_left_after_frames(&browser, cx);
    assert_eq!(back, shown, "showing it again reaches the screen too");
}

#[gpui::test]
fn hiding_the_sidebar_from_the_menu_reaches_the_screen_without_another_action(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let clock = SteppedClock::start();
    let shown = f32::from(browser.drawn(cx, "page").origin.x);
    browser.run(cx, "toggleSidebar");
    let hidden = clock.page_left_after_frames(&browser, cx);
    assert!(
        hidden < shown,
        "the page takes the sidebar's place in the drawn frame: {shown} -> {hidden}"
    );
}
