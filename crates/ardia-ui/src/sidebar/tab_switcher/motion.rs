use ardia_theme::motion::duration;
use ardia_theme::motion::ease::{lerp, smoothstep_between};
use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::sidebar::motion_clock;

pub const OPEN_RESPONSE: f32 = 0.18;
pub const FOCUS_RESPONSE: f32 = 0.155;
pub const SCROLL_RESPONSE: f32 = 0.18;
pub const PULSE_DURATION: Duration = duration::MEDIUM;
pub const MAX_STEP_DT: f32 = 0.004;
pub const MAX_FRAME_DT: f32 = 0.05;
pub const SETTLE_POS_EPS: f32 = 0.001;
pub const SETTLE_VEL_EPS: f32 = 0.005;
pub const OPEN_START_SCALE: f32 = 0.96;
pub const OPEN_LIFT_PX: f32 = 5.0;
pub const FAST_JUMP_THRESHOLD: f32 = 6.0;
pub const MAX_FOCUS_TRAIL: f64 = 1.0;

crate::window::forget::window_state! {
    static MOTION_TRACKS: HashMap<String, MotionTrack>;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub value: f64,
    pub velocity: f64,
    pub target: f64,
}

impl Spring {
    pub const fn settled(value: f64) -> Self {
        Self {
            value,
            velocity: 0.0,
            target: value,
        }
    }

    pub const fn from_to(value: f64, target: f64) -> Self {
        Self {
            value,
            velocity: 0.0,
            target,
        }
    }

    pub fn is_settled(&self) -> bool {
        (self.value - self.target).abs() <= f64::from(SETTLE_POS_EPS)
            && self.velocity.abs() <= f64::from(SETTLE_VEL_EPS)
    }

    pub fn snap(&mut self, value: f64) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
    }

    fn trail_within(&mut self, target: f64, limit: f64) {
        let onward = (target - self.target) * (self.target - self.value) > 0.0;
        if !onward || self.is_settled() {
            return;
        }
        let direction = (target - self.target).signum();
        if (target - self.value) * direction > limit {
            self.value = target - direction * limit;
        }
    }

    fn step_focus(&mut self, dt: f32) -> bool {
        let remaining = self.target - self.value;
        if remaining * self.velocity <= 0.0 {
            self.velocity = 0.0;
        }
        let moving = self.step(dt, FOCUS_RESPONSE, 1.0);
        if (self.target - self.value) * remaining <= 0.0 {
            self.snap(self.target);
            return false;
        }
        moving
    }

    pub fn step(&mut self, dt: f32, response: f32, damping: f32) -> bool {
        if !dt.is_finite() || dt <= 0.0 || response <= 0.0 {
            return !self.is_settled();
        }
        let clamped_dt = f64::from(dt.min(MAX_FRAME_DT));
        let omega =
            std::f64::consts::TAU / ardia_theme::plugin_style::response(f64::from(response));
        let damping = ardia_theme::plugin_style::damping(f64::from(damping)) as f32;
        if (damping - 1.0).abs() <= 1e-4 {
            let e = (-omega * clamped_dt).exp();
            let x0 = self.value - self.target;
            let c2 = self.velocity + omega * x0;
            let shifted = x0 + c2 * clamped_dt;
            self.value = self.target + shifted * e;
            self.velocity = (c2 - omega * shifted) * e;
        } else {
            let stiffness = omega * omega;
            let damper = 2.0 * f64::from(damping.max(0.1)) * omega;
            let max_step = f64::from(MAX_STEP_DT);
            let mut remaining = clamped_dt;
            while remaining > 0.0 {
                let h = remaining.min(max_step);
                let displacement = self.value - self.target;
                let accel = -stiffness * displacement - damper * self.velocity;
                self.velocity += accel * h;
                self.value += self.velocity * h;
                remaining -= h;
            }
        }
        if self.is_settled() {
            self.value = self.target;
            self.velocity = 0.0;
            false
        } else {
            true
        }
    }
}

#[derive(Clone, Debug)]
pub struct MotionTrack {
    pub open: Spring,
    pub focus: Spring,
    pub scroll: Spring,
    pub last_tick: Instant,
    pub pulse_started: Instant,
    pub last_index: usize,
    pub initialized_scroll: bool,
}

impl MotionTrack {
    pub fn start(now: Instant, initial_index: usize, reduced_motion: bool) -> Self {
        let open = if reduced_motion {
            Spring::settled(1.0)
        } else {
            Spring::from_to(0.0, 1.0)
        };
        Self {
            open,
            focus: Spring::settled(initial_index as f64),
            scroll: Spring::settled(0.0),
            last_tick: now,
            pulse_started: now,
            last_index: initial_index,
            initialized_scroll: false,
        }
    }

    pub fn tick(
        &mut self,
        now: Instant,
        target_index: usize,
        target_focus: f32,
        target_scroll: f32,
        track_scroll: bool,
        reduced_motion: bool,
    ) -> bool {
        let dt = now
            .saturating_duration_since(self.last_tick)
            .as_secs_f32()
            .clamp(0.0, MAX_FRAME_DT);
        self.last_tick = now;

        if target_index != self.last_index {
            self.last_index = target_index;
            self.pulse_started = now;
        }

        let target_focus = f64::from(target_focus);
        let target_scroll = f64::from(target_scroll);

        if reduced_motion {
            self.pulse_started = now.checked_sub(PULSE_DURATION).unwrap_or(now);
            self.open.snap(1.0);
            self.focus.snap(target_focus);
            self.scroll.snap(target_scroll);
            self.initialized_scroll = true;
            return false;
        }

        if !self.initialized_scroll {
            self.scroll.snap(target_scroll);
            self.initialized_scroll = true;
        } else if (target_focus - self.focus.value).abs() > f64::from(FAST_JUMP_THRESHOLD) {
            self.focus.snap(target_focus);
            self.scroll.snap(target_scroll);
        } else {
            self.focus.trail_within(target_focus, MAX_FOCUS_TRAIL);
            if track_scroll {
                self.scroll.target = target_scroll;
            }
        }

        self.open.target = 1.0;
        self.focus.target = target_focus;

        let open_moving = !self.open.is_settled() && self.open.step(dt, OPEN_RESPONSE, 1.0);
        let focus_moving = !self.focus.is_settled() && self.focus.step_focus(dt);
        let scroll_moving =
            track_scroll && !self.scroll.is_settled() && self.scroll.step(dt, SCROLL_RESPONSE, 1.0);
        let pulsing = now.saturating_duration_since(self.pulse_started) < PULSE_DURATION;

        open_moving || focus_moving || scroll_moving || pulsing
    }

    pub fn pulse_progress(&self, now: Instant) -> f32 {
        let elapsed = now
            .saturating_duration_since(self.pulse_started)
            .as_secs_f32();
        let span = PULSE_DURATION.as_secs_f32();
        let raw = (elapsed / span).clamp(0.0, 1.0);
        1.0 - (1.0 - raw).powi(3)
    }
}

pub fn begin_track(window: &str, index: usize) {
    let now = motion_clock::now();
    let reduced = motion_clock::still();
    MOTION_TRACKS.with(|tracks| {
        tracks
            .borrow_mut()
            .insert(window.to_owned(), MotionTrack::start(now, index, reduced));
    });
}

pub fn clear_track(window: &str) {
    MOTION_TRACKS.with(|tracks| {
        tracks.borrow_mut().remove(window);
    });
}

#[derive(Clone, Copy, Debug)]
pub struct FrameSample {
    pub open_t: f32,
    pub focus_pos: f32,
    pub scroll_offset: f32,
    pub pulse_t: f32,
    pub animating: bool,
}

pub fn sample_frame(
    window: &str,
    target_index: usize,
    target_focus: f32,
    target_scroll: f32,
    track_scroll: bool,
    reduced_motion: bool,
) -> FrameSample {
    let now = motion_clock::now();
    MOTION_TRACKS.with(|tracks| {
        let mut tracks = tracks.borrow_mut();
        if !tracks.contains_key(window) {
            tracks.insert(
                window.to_owned(),
                MotionTrack::start(now, target_index, reduced_motion),
            );
        }
        let track = tracks.get_mut(window).expect("inserted motion track");
        let animating = track.tick(
            now,
            target_index,
            target_focus,
            target_scroll,
            track_scroll,
            reduced_motion,
        );
        FrameSample {
            open_t: (track.open.value as f32).clamp(0.0, 1.0),
            focus_pos: track.focus.value as f32,
            scroll_offset: track.scroll.value as f32,
            pulse_t: track.pulse_progress(now),
            animating,
        }
    })
}

pub fn shift_focus(window: &str, by: f32) {
    MOTION_TRACKS.with(|tracks| {
        if let Some(track) = tracks.borrow_mut().get_mut(window) {
            track.focus.value += f64::from(by);
            track.focus.target += f64::from(by);
        }
    });
}

pub fn focus_settled(window: &str) -> bool {
    MOTION_TRACKS.with(|tracks| {
        tracks
            .borrow()
            .get(window)
            .is_none_or(|track| track.focus.is_settled())
    })
}

#[cfg(test)]
pub fn track(window: &str) -> Option<MotionTrack> {
    MOTION_TRACKS.with(|tracks| tracks.borrow().get(window).cloned())
}

pub fn snap_scroll(window: &str, scroll: f32) {
    MOTION_TRACKS.with(|tracks| {
        if let Some(track) = tracks.borrow_mut().get_mut(window) {
            track.scroll.snap(f64::from(scroll));
            track.initialized_scroll = true;
        }
    });
}

pub fn snap_focus(window: &str, focus: f32) {
    MOTION_TRACKS.with(|tracks| {
        if let Some(track) = tracks.borrow_mut().get_mut(window) {
            track.focus.snap(f64::from(focus));
        }
    });
}

pub fn focus_proximity(index: usize, focus_pos: f32, radius: f32) -> f32 {
    let dist = (index as f32 - focus_pos).abs();
    1.0 - smoothstep_between(0.0, radius.max(0.001), dist)
}

pub fn entrance_scale(open_t: f32, reduced_motion: bool) -> f32 {
    if reduced_motion {
        1.0
    } else {
        lerp(OPEN_START_SCALE, 1.0, open_t)
    }
}

pub fn entrance_offset_y(open_t: f32, reduced_motion: bool) -> f32 {
    if reduced_motion {
        0.0
    } else {
        OPEN_LIFT_PX * (1.0 - open_t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn critically_damped_spring_reaches_target_without_overshoot() {
        let mut spring = Spring::from_to(0.0, 1.0);
        let mut max_seen = 0.0f64;
        for _ in 0..120 {
            spring.step(1.0 / 60.0, FOCUS_RESPONSE, 1.0);
            max_seen = max_seen.max(spring.value);
        }
        assert!(spring.is_settled());
        assert!((spring.value - 1.0).abs() < 1e-4);
        assert!(max_seen <= 1.001, "overshot to {max_seen}");
    }

    #[test]
    fn focus_does_not_pass_its_target_or_continue_away_after_retargeting() {
        let mut spring = Spring::from_to(0., 2.);
        spring.step_focus(1. / 60.);
        assert!(spring.velocity > 0.);
        spring.target = 0.;
        let mut previous = spring.value;
        for _ in 0..120 {
            spring.step_focus(1. / 60.);
            assert!((0.0..=previous).contains(&spring.value));
            previous = spring.value;
        }
        assert_eq!(spring.value, 0.);
        spring.target = 1.;
        spring.velocity = 500.;
        assert!(!spring.step_focus(1. / 60.));
        assert_eq!(spring.value, 1.);
        assert_eq!(spring.velocity, 0.);
    }

    #[test]
    fn large_list_scroll_offset_settles_without_precision_stall() {
        let mut spring = Spring::from_to(15640.0, 15680.0);
        let mut animating = true;
        for _ in 0..120 {
            animating = spring.step(1.0 / 60.0, SCROLL_RESPONSE, 1.0);
            if !animating {
                break;
            }
        }
        assert!(
            !animating && spring.is_settled(),
            "large scroll offset must settle cleanly, got value={} vel={}",
            spring.value,
            spring.velocity
        );
        assert_eq!(spring.value, 15680.0);
    }

    #[test]
    fn reduced_motion_track_snaps_immediately() {
        let now = motion_clock::now();
        let mut track = MotionTrack::start(now, 0, true);
        let moving = track.tick(now + Duration::from_millis(16), 3, 3.0, 240.0, true, true);
        assert!(!moving);
        assert_eq!(track.open.value, 1.0);
        assert_eq!(track.focus.value, 3.0);
        assert_eq!(track.scroll.value, 240.0);
    }

    #[test]
    fn reduced_motion_focus_change_leaves_no_glint_behind() {
        let now = motion_clock::now();
        let mut track = MotionTrack::start(now, 0, true);
        let later = now + Duration::from_millis(16);
        assert!(!track.tick(later, 3, 3.0, 0.0, false, true));
        assert_eq!(track.pulse_progress(later), 1.0);
    }

    fn pick(track: &mut MotionTrack, start: Instant, millis: u64, index: usize) {
        track.tick(
            start + Duration::from_millis(millis),
            index,
            index as f32,
            0.0,
            false,
            false,
        );
    }

    #[test]
    fn rapid_steps_finish_the_previous_glide_before_starting_the_next() {
        let now = motion_clock::now();
        let mut track = MotionTrack::start(now, 0, false);
        pick(&mut track, now, 16, 1);
        let mid_glide = track.focus.value;
        assert!(mid_glide > 0.0 && mid_glide < 1.0);
        pick(&mut track, now, 32, 2);
        assert!(
            (1.0..2.0).contains(&track.focus.value),
            "the deck trails near {}",
            track.focus.value
        );
    }

    #[test]
    fn a_quick_reversal_turns_back_without_jumping_forward() {
        let now = motion_clock::now();
        let mut track = MotionTrack::start(now, 0, false);
        pick(&mut track, now, 16, 1);
        pick(&mut track, now, 32, 2);
        let mid_glide = track.focus.value;
        pick(&mut track, now, 48, 1);
        assert!(
            track.focus.value <= mid_glide,
            "the deck jumped forward from {mid_glide} to {}",
            track.focus.value
        );
        let mut previous = track.focus.value;
        for frame in 4..40 {
            pick(&mut track, now, frame * 16, 1);
            assert!(track.focus.value <= previous + 1e-9);
            previous = track.focus.value;
        }
        assert_eq!(track.focus.value, 1.0);
    }

    #[test]
    fn presses_landing_in_one_frame_leave_the_deck_a_card_behind_at_most() {
        let now = motion_clock::now();
        let mut track = MotionTrack::start(now, 0, false);
        pick(&mut track, now, 16, 1);
        pick(&mut track, now, 32, 4);
        assert!(
            track.focus.value >= 3.0,
            "the deck trails near {} for a pick at 4",
            track.focus.value
        );
    }

    #[test]
    fn twelve_fast_presses_keep_the_deck_within_a_card_of_the_pick() {
        let now = motion_clock::now();
        let mut track = MotionTrack::start(now, 0, false);
        let mut worst = 0.0f64;
        for frame in 1..=120u64 {
            let at = frame * 16;
            let index = (at / 33).min(12) as usize;
            pick(&mut track, now, at, index);
            worst = worst.max(index as f64 - track.focus.value);
        }
        assert!(worst <= 1.0, "the deck trailed the pick by {worst} cards");
        assert_eq!(track.focus.value, 12.0);
    }

    #[test]
    fn a_jump_from_rest_still_glides_the_whole_way() {
        let now = motion_clock::now();
        let mut track = MotionTrack::start(now, 0, false);
        pick(&mut track, now, 16, 3);
        assert!(
            track.focus.value > 0.0 && track.focus.value < 1.0,
            "the jump started at {}",
            track.focus.value
        );
    }

    #[test]
    fn a_background_close_shifts_the_deck_without_snapping_it() {
        let now = motion_clock::now();
        let mut track = MotionTrack::start(now, 3, false);
        pick(&mut track, now, 16, 4);
        let mid_glide = track.focus.value;
        track.focus.value -= 1.0;
        track.focus.target -= 1.0;
        pick(&mut track, now, 32, 3);
        assert!(track.focus.value > mid_glide - 1.0 && track.focus.value < 3.0);
    }

    #[test]
    fn large_jumps_snap_focus_instead_of_blurring_hundreds_of_cards() {
        let now = motion_clock::now();
        let mut track = MotionTrack::start(now, 0, false);
        track.tick(now, 0, 0.0, 0.0, false, false);
        track.tick(
            now + Duration::from_millis(16),
            200,
            200.0,
            0.0,
            false,
            false,
        );
        assert!((track.focus.value - 200.0).abs() < 1e-3);
    }
}
