use std::sync::Weak;
use std::time::Instant;

use ardia_engine::{BrowserEngine, EngineProfileId, ProfileCommand};
use ardia_ui::site::model::ContentBlockerCommand;
use serde_json::Value;

use crate::coordinator::AppCoordinator;

use super::hold::{Turn, turn};
use super::launch::Until;
use super::{
    LAUNCH_READ_FOR, NAVIGATION_HOLD_FOR, NAVIGATION_HOLD_REPEATED_EVERY, NOT_LOADED, OP_SECONDS,
    RETRY_AFTER, SETTLE_AFTER_LAUNCH, delay, scripts, upgrade,
};

pub(super) async fn lists_settled(
    me: &Weak<AppCoordinator>,
    profile: EngineProfileId,
    generation: Option<u64>,
) -> Result<(), String> {
    let clock = upgrade(me)?.clock();
    loop {
        let settled = {
            let coordinator = upgrade(me)?;
            let held = coordinator.bridge.lock().blocker.holds.generation(profile);
            if generation.is_none() || held != generation {
                return Ok(());
            }
            coordinator.blocker_call(profile, scripts::LISTS_SETTLED.into(), false)
        };
        let answer = settled
            .await
            .map_err(|error| format!("uBlock Origin's lists didn't finish reloading: {error}"))?;
        if !answer.is_boolean() {
            return Ok(());
        }
        clock
            .sleep("ardia-blocker-settle-again", RETRY_AFTER)
            .await
            .map_err(|_| "the wait for uBlock Origin was cancelled".to_owned())?;
    }
}

impl AppCoordinator {
    pub(super) fn hold_blocker_navigations(&self, profile: EngineProfileId) {
        if self.blocker_extension().is_none() || self.gave_up_waiting(profile) {
            return;
        }
        let Some(engine) = self.engine() else {
            return;
        };
        let clock = self.clock();
        let mut asked_at = clock.now();
        let ends = asked_at + NAVIGATION_HOLD_FOR;
        let Some(generation) = self.bridge.lock().blocker.holds.hold(profile, ends) else {
            return;
        };
        let ask = move |engine: &dyn BrowserEngine, renew| {
            engine.profile_command(
                profile,
                ProfileCommand::HoldNavigationsUntilRulesetsOf {
                    extension_id: scripts::EXTENSION_ID.into(),
                    renew,
                },
            )
        };
        let mut repeats = match ask(engine.as_ref(), false) {
            Ok(Some(true)) => true,
            Ok(None) => false,
            refused => {
                self.bridge.lock().blocker.holds.release(profile);
                log::info!(
                    "[blocker] profile {profile} can't hold pages for uBlock Origin: {refused:?}"
                );
                return;
            }
        };
        let me = self.weak();
        self.spawn(async move {
            loop {
                let next = if repeats {
                    ends.min(asked_at + NAVIGATION_HOLD_REPEATED_EVERY)
                } else {
                    ends
                };
                let slept = clock.sleep_until("ardia-blocker-hold", next).await;
                let Some(me) = me.upgrade() else {
                    return;
                };
                if me.is_shutting_down() {
                    return;
                }
                let current =
                    me.bridge.lock().blocker.holds.generation(profile) == Some(generation);
                let now = clock.now();
                let gap = now.saturating_duration_since(asked_at);
                if repeats && current && gap > NAVIGATION_HOLD_REPEATED_EVERY * 2 {
                    log::warn!(
                        "[blocker] the engine heard nothing for {} ms while pages wait",
                        gap.as_millis()
                    );
                }
                match turn(current, now >= ends, slept.is_err()) {
                    Turn::Stop => return,
                    Turn::GiveUp => {
                        me.note_gave_up_waiting(profile, true);
                        if me.bridge.lock().blocker.holds.expire(profile, generation) {
                            ardia_telemetry::counts::count(
                                "content_blocker_navigation_hold_timed_out",
                            );
                            me.send_navigation_release(
                                profile,
                                Err("uBlock Origin wasn't ready in time".into()),
                            );
                        }
                        return;
                    }
                    Turn::LetGo => {
                        me.finish_blocker_hold(
                            profile,
                            Some(generation),
                            Err("the wait for uBlock Origin was cancelled".into()),
                        );
                        return;
                    }
                    Turn::Repeat => match me.engine().map(|engine| ask(engine.as_ref(), true)) {
                        Some(Ok(Some(true))) => asked_at = now,
                        Some(Ok(None)) => repeats = false,
                        _ => {
                            log::warn!("[blocker] the engine had let waiting pages go");
                            me.finish_blocker_hold(
                                profile,
                                Some(generation),
                                Err("the engine had let the pages go".into()),
                            );
                            return;
                        }
                    },
                }
            }
        });
    }

    fn folder_of(&self, profile: EngineProfileId) -> Option<String> {
        Some(self.engine()?.profile_info(profile).ok()?.path)
    }

    pub(super) fn gave_up_waiting(&self, profile: EngineProfileId) -> bool {
        self.folder_of(profile)
            .is_some_and(|folder| self.bridge.lock().blocker.gave_up.contains(&folder))
    }

    pub(super) fn note_gave_up_waiting(&self, profile: EngineProfileId, gave_up: bool) {
        let Some(folder) = self.folder_of(profile) else {
            return;
        };
        let marks = &mut self.bridge.lock().blocker.gave_up;
        if gave_up {
            marks.insert(folder);
        } else {
            marks.remove(&folder);
        }
    }

    pub(super) fn note_switched_off(&self, off: bool) {
        self.bridge.lock().blocker.holds.switch_off(off);
        if off {
            self.end_blocker_holds();
        }
    }

    pub(super) fn note_switching(&self, command: &ContentBlockerCommand) -> bool {
        let ContentBlockerCommand::SetEnabled(on) = command else {
            return false;
        };
        self.note_switched_off(!on);
        true
    }

    pub(super) fn note_blocker_answer(&self, profile: EngineProfileId, off: Option<bool>) {
        let Some(off) = off else {
            return;
        };
        self.note_gave_up_waiting(profile, false);
        if self.configured_default_profile() == Some(profile) {
            self.note_switched_off(off);
        }
    }

    pub(super) fn note_settings_copied(
        &self,
        profile: EngineProfileId,
        generation: Option<u64>,
        error: Option<&str>,
    ) -> bool {
        let loaded = self.bridge.lock().blocker.loaded.contains_key(&profile);
        if !loaded || error.is_none_or(|error| error.ends_with(NOT_LOADED)) {
            let outcome = error.map_or(Ok(()), |error| Err(error.to_owned()));
            self.finish_blocker_hold(profile, generation, outcome);
        }
        loaded
    }

    fn end_blocker_holds(&self) {
        let held = self.bridge.lock().blocker.holds.profiles();
        for profile in held {
            self.release_blocker_navigations(profile, Ok(()));
        }
    }

    pub(super) fn release_blocker_navigations(
        &self,
        profile: EngineProfileId,
        outcome: Result<(), String>,
    ) {
        if self.bridge.lock().blocker.holds.release(profile) {
            self.send_navigation_release(profile, outcome);
        }
    }

    pub(super) fn finish_blocker_hold(
        &self,
        profile: EngineProfileId,
        generation: Option<u64>,
        outcome: Result<(), String>,
    ) {
        if outcome.is_ok() {
            self.note_gave_up_waiting(profile, false);
        }
        let Some(generation) = generation else {
            return;
        };
        if self.bridge.lock().blocker.holds.expire(profile, generation) {
            self.send_navigation_release(profile, outcome);
        }
    }

    fn send_navigation_release(&self, profile: EngineProfileId, outcome: Result<(), String>) {
        let Some(engine) = self.engine() else {
            return;
        };
        let command = match outcome {
            Ok(()) => ProfileCommand::ReleaseNavigationHoldReady,
            Err(reason) => ProfileCommand::ReleaseNavigationHold { reason },
        };
        let _ = engine.profile_command(profile, command);
    }

    pub(super) fn warm_blocker(&self, profile: EngineProfileId) {
        let me = self.weak();
        let clock = self.clock();
        let (launch_ends, pages_wait, held) = {
            let now = clock.now();
            let mut bridge = self.bridge.lock();
            let blocker = &mut bridge.blocker;
            let launch_ends = if blocker.launch.settled() {
                blocker.launch_deadline
            } else {
                Some(*blocker.launch_deadline.get_or_insert(now + LAUNCH_READ_FOR))
            };
            (
                launch_ends,
                blocker.holds.any(),
                blocker.holds.current(profile),
            )
        };
        let until = match (held, launch_ends) {
            (Some((_, ends)), _) => Until::HoldEnds(ends),
            (None, Some(ends)) => Until::LaunchEnds(ends),
            (None, None) => Until::Usual,
        };
        if let Some(ends) = launch_ends {
            self.settle_the_launch_at(ends);
        }
        let ends = held
            .map(|(_, ends)| ends)
            .or(launch_ends)
            .unwrap_or_else(|| clock.now() + OP_SECONDS);
        let mut warm = self.lists_ready(profile, until);
        self.spawn(async move {
            if !pages_wait {
                let _ = delay(SETTLE_AFTER_LAUNCH).await;
            }
            loop {
                let warmed = warm.await;
                let Some(coordinator) = me.upgrade() else {
                    return;
                };
                let looks_at_requests = matches!(&warmed, Ok(answer) if !answer.is_boolean());
                let no_filters_yet = matches!(&warmed, Ok(Value::Bool(false)));
                let pause = if warmed.is_ok() {
                    RETRY_AFTER
                } else {
                    NAVIGATION_HOLD_REPEATED_EVERY
                };
                let not_loaded = warmed.is_err_and(|error| error == NOT_LOADED);
                let generation = held.map(|(generation, _)| generation);
                if looks_at_requests {
                    coordinator.finish_blocker_hold(profile, generation, Ok(()));
                } else if not_loaded {
                    let reason = format!("uBlock Origin didn't start: {NOT_LOADED}");
                    coordinator.finish_blocker_hold(profile, generation, Err(reason));
                }
                if !no_filters_yet {
                    coordinator.blocker_default_settled();
                    coordinator.follow_after_a_stand_in(profile);
                }
                let asks_again = held.is_some() || no_filters_yet;
                if looks_at_requests || not_loaded || !asks_again {
                    return;
                }
                drop(coordinator);
                let next = ends.min(clock.now() + pause);
                if clock
                    .sleep_until("ardia-blocker-warm-again", next)
                    .await
                    .is_err()
                {
                    return;
                }
                let Some(coordinator) = me.upgrade() else {
                    return;
                };
                let still_waits =
                    coordinator.bridge.lock().blocker.holds.generation(profile) == generation;
                if !still_waits || clock.now() >= ends {
                    coordinator.blocker_default_settled();
                    coordinator.follow_after_a_stand_in(profile);
                    return;
                }
                warm = coordinator.lists_ready(profile, until);
            }
        });
    }

    fn lists_ready(
        &self,
        profile: EngineProfileId,
        until: Until,
    ) -> impl std::future::Future<Output = Result<Value, String>> + 'static + use<> {
        self.blocker_call_with_submission(profile, scripts::LISTS_SETTLED.into(), true, None, until)
    }

    fn settle_the_launch_at(&self, ends: Instant) {
        let me = self.weak();
        let clock = self.clock();
        self.spawn(async move {
            if clock
                .sleep_until("ardia-blocker-launch", ends)
                .await
                .is_ok()
                && let Some(me) = me.upgrade()
            {
                me.blocker_default_settled();
            }
        });
    }

    fn follow_after_a_stand_in(&self, warmed: EngineProfileId) {
        if self.configured_default_profile() != Some(warmed)
            || !std::mem::take(&mut self.bridge.lock().blocker.stand_in)
        {
            return;
        }
        self.refresh_content_blocker();
        let follow = self.follow_default(None);
        self.spawn(async move {
            if let Err(error) = follow.await {
                log::warn!("[blocker] the other profiles didn't take the default profile's settings: {error}");
            }
        });
    }
}
