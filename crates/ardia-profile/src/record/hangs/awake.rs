#[cfg_attr(windows, path = "awake/platform/windows.rs")]
#[cfg_attr(not(windows), path = "awake/platform/steady.rs")]
mod platform;
#[cfg(test)]
mod tests;

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use crate::record::now_ns;

pub(super) const CLOCK_NOISE_NS: u64 = 50_000_000;
static SLEPT_BEFORE_TURN_NS: AtomicU64 = AtomicU64::new(u64::MAX);
#[cfg(test)]
static TEST_SLEPT_NS: AtomicU64 = AtomicU64::new(0);

pub(crate) fn slept_ns() -> u64 {
    let slept = platform::slept_ns();
    #[cfg(test)]
    let slept = slept + TEST_SLEPT_NS.load(Relaxed);
    slept
}

pub(super) fn turn_began() {
    SLEPT_BEFORE_TURN_NS.store(slept_ns(), Relaxed);
}

pub(crate) fn slept_since_ns(before_ns: u64) -> u64 {
    let slept = slept_ns().saturating_sub(before_ns);
    if slept < CLOCK_NOISE_NS { 0 } else { slept }
}

pub(super) fn slept_this_turn_ns() -> u64 {
    slept_since_ns(SLEPT_BEFORE_TURN_NS.load(Relaxed))
}

pub(crate) fn turn_now_ns() -> u64 {
    now_ns().saturating_sub(slept_this_turn_ns())
}

pub(super) const fn slept_inside_ns(length_ns: u64, slept_ns: u64) -> u64 {
    if slept_ns > length_ns.saturating_add(CLOCK_NOISE_NS) {
        0
    } else if slept_ns > length_ns {
        length_ns
    } else {
        slept_ns
    }
}

#[cfg(any(test, kani))]
fn check_sleep_inside(awake_ns: u64, slept_ns: u64, noise_ns: u64) {
    let length_ns = awake_ns.saturating_add(slept_ns);
    let measured_ns = slept_ns.saturating_add(noise_ns);
    let inside = slept_inside_ns(length_ns, measured_ns);
    assert!(inside <= length_ns);
    if noise_ns <= CLOCK_NOISE_NS && length_ns < u64::MAX {
        assert!(length_ns - inside <= awake_ns);
        assert!(length_ns - inside >= awake_ns.saturating_sub(noise_ns));
    }
}

#[cfg(kani)]
#[kani::proof]
fn a_sleep_inside_a_stretch_never_adds_to_it() {
    check_sleep_inside(kani::any(), kani::any(), kani::any());
}

#[cfg(test)]
pub(crate) fn slept_for_tests(ns: u64) {
    TEST_SLEPT_NS.fetch_add(ns, Relaxed);
}

#[cfg(test)]
pub(super) fn reset_for_tests() {
    TEST_SLEPT_NS.store(0, Relaxed);
    SLEPT_BEFORE_TURN_NS.store(u64::MAX, Relaxed);
}
