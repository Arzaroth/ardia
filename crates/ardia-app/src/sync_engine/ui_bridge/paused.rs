use std::sync::{Arc, Weak};
use std::time::Duration;

use ardia_sync::choices::{DRIVE_CLEANUP_PENDING, has_its_key};
use ardia_ui::host_data::{HostTopics, SyncFolderState, SyncStatus};
use ardia_ui::sync_api::{
    FolderInfo, KEPT_WHILE_PAUSED, NOT_SYNCING, PAUSED_AFTER_CRASHES, PAUSED_UNTIL_ITS_TRY,
    SyncAction, SyncAnswer, SyncReply, SyncState,
};

use super::own_try::{self, Step, StopRunning};
use super::{
    HeldChoice, SyncChoice, answer_waiters, can_build, engine, restore_choices, running,
    save_choices_then, start_shared_folders, take_choices,
};
use crate::coordinator::AppCoordinator;
use crate::shared_folders::SharedFolders;
use crate::sync_engine::SyncEngine;
use crate::sync_engine::unfinished_loads::{SETTLED_AFTER, Start, UnfinishedLoads};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Load {
    #[default]
    Undecided,
    Allowed,
    Paused,
    Resumed,
}

pub(super) fn pauses(
    app: &Weak<AppCoordinator>,
    loads: &UnfinishedLoads,
    consent: Option<ardia_telemetry::Consent>,
) -> bool {
    let start = loads.pause_or_count(&crate::cli::current_app_version());
    let paused = start != Start::Counted;
    if paused {
        log::warn!("[sync] sync stays paused: the last starts ended while it was starting");
    }
    if let Some(coordinator) = app.upgrade() {
        let wanted = {
            let mut bridge = coordinator.bridge.lock();
            bridge.sync_init.load = if paused { Load::Paused } else { Load::Allowed };
            if start == (Start::Paused { tries_itself: true }) {
                bridge.sync_init.own_try.step = Step::ToCome;
            }
            std::mem::take(&mut bridge.sync_init.status_wanted)
        };
        if wanted && !paused {
            coordinator.post_under(consent, refresh);
        }
    }
    paused
}

pub(super) fn unless_paused(
    coordinator: &AppCoordinator,
    action: SyncAction,
) -> Result<SyncAction, SyncReply> {
    let mut resumes = matches!(
        action,
        SyncAction::SyncNow | SyncAction::TurnOn { .. } | SyncAction::EnterPhrase { .. }
    );
    {
        let mut bridge = coordinator.bridge.lock();
        if bridge.sync_init.load != Load::Paused {
            return Ok(action);
        }
        resumes |= bridge.sync_status.loaded && !bridge.sync_status.enabled;
        if resumes {
            bridge.sync_init.load = Load::Resumed;
        } else if matches!(action, SyncAction::Stop { .. }) {
            bridge.sync_init.own_try.stops_running += 1;
        }
    }
    if !resumes {
        return Err(while_paused(coordinator, action));
    }
    coordinator.signal.emit(HostTopics::SYNC);
    Ok(action)
}

pub(super) fn install(coordinator: &AppCoordinator, shared: Option<Arc<SharedFolders>>) {
    let (closed, unread) = {
        let mut bridge = coordinator.bridge.lock();
        bridge.sync_init.building = false;
        (bridge.sync_init.closed, !bridge.sync_status.loaded)
    };
    if !closed && !coordinator.is_shutting_down() {
        if let Some(shared) = shared {
            start_shared_folders(coordinator, shared);
        }
        if unread {
            coordinator.set_sync_status(SyncStatus {
                loaded: true,
                enabled: true,
                ..SyncStatus::default()
            });
        }
        coordinator.signal.emit(HostTopics::SYNC);
        own_try::wait_for_the_try(coordinator);
    }
    answer_waiters(coordinator, None);
}

pub(super) fn loads_of(coordinator: &AppCoordinator) -> Option<UnfinishedLoads> {
    coordinator
        .config
        .data_dir
        .as_deref()
        .map(UnfinishedLoads::of)
}

fn settled(coordinator: &AppCoordinator, settles: impl FnOnce(Load) -> bool) -> bool {
    let mut bridge = coordinator.bridge.lock();
    let init = &mut bridge.sync_init;
    let settles = !init.closed && settles(init.load);
    if settles {
        init.load = Load::Allowed;
    }
    settles
}

pub(super) fn forget(app: &Weak<AppCoordinator>) {
    let Some(coordinator) = app.upgrade() else {
        return;
    };
    let drain_save = coordinator.bridge.lock().sync_init.drain_save.clone();
    let _serial = drain_save.lock();
    if let Some(loads) = loads_of(&coordinator) {
        loads.forget();
    }
}

fn stayed_alive(coordinator: &AppCoordinator) {
    if settled(coordinator, |load| {
        matches!(load, Load::Allowed | Load::Resumed)
    }) {
        forget(&coordinator.weak());
    }
}

pub(super) fn note_round(coordinator: &AppCoordinator, engine: &SyncEngine) {
    let settles = match engine.status().state {
        SyncState::Off => true,
        SyncState::Updated => !own_try::note_round_done(coordinator),
        _ => false,
    };
    if settles && settled(coordinator, |load| load == Load::Resumed) {
        let me = coordinator.weak();
        crate::counted::schedule_under("sync resumed", Duration::ZERO, move || forget(&me));
    }
}

pub(super) fn after_a_while(
    coordinator: &AppCoordinator,
    name: &'static str,
    then: fn(&AppCoordinator),
) {
    let slept = coordinator.clock().sleep(name, SETTLED_AFTER);
    let me = coordinator.weak();
    coordinator.spawn(async move {
        if slept.await.is_err() {
            return;
        }
        let started = crate::counted::thread_under(name, crate::counted::token(), move || {
            if let Some(coordinator) = me.upgrade() {
                then(&coordinator);
            }
        });
        if let Err(problem) = started {
            log::warn!("[sync] {name} couldn't start: {problem}");
        }
    });
}

pub(super) fn settle_after_a_while(coordinator: &AppCoordinator) {
    after_a_while(coordinator, "ardia-sync-settled", stayed_alive);
}

pub(super) fn note_clean_quit(coordinator: &AppCoordinator) {
    let (load, step) = {
        let bridge = coordinator.bridge.lock();
        (bridge.sync_init.load, bridge.sync_init.own_try.step)
    };
    let Some(loads) = loads_of(coordinator) else {
        return;
    };
    match (load, step) {
        (Load::Allowed, _) | (Load::Resumed, Step::RoundDone) => loads.forget(),
        (Load::Resumed, Step::Running) => loads.take_back_try(),
        _ => {}
    }
}

pub fn refresh(coordinator: &AppCoordinator) {
    if running(coordinator).is_none() {
        coordinator.post(|coordinator| {
            engine(coordinator);
        });
    }
    coordinator.bridge.lock().sync_folder_probe.mark_stale();
    coordinator.refresh_sync();
}

pub fn first_refresh(coordinator: &AppCoordinator) {
    let load = {
        let mut bridge = coordinator.bridge.lock();
        let init = &mut bridge.sync_init;
        init.status_wanted = init.load == Load::Undecided;
        init.load
    };
    match load {
        Load::Undecided if can_build(coordinator) => coordinator.post(|coordinator| {
            engine(coordinator);
        }),
        Load::Paused => {}
        _ => refresh(coordinator),
    }
}

fn preview_choices(coordinator: &AppCoordinator, status: &mut SyncStatus) {
    for held in &coordinator.bridge.lock().sync_init.choices {
        match &held.choice {
            SyncChoice::Type(data_type, on) => {
                status.data_types.insert(data_type.clone(), *on);
            }
            SyncChoice::Profile(profile, on) => {
                if let Some(link) = status
                    .profiles
                    .iter_mut()
                    .find(|link| link.profile_id == *profile)
                {
                    link.enabled = *on;
                }
            }
            SyncChoice::OpenTabs(..) => {}
            SyncChoice::Stop { .. } => {
                status.enabled = false;
                status.folder_state = SyncFolderState::Unset;
            }
        }
    }
}

pub(super) fn show_before_engine(coordinator: &AppCoordinator, status: &mut SyncStatus) {
    preview_choices(coordinator, status);
    let (load, step) = {
        let bridge = coordinator.bridge.lock();
        (bridge.sync_init.load, bridge.sync_init.own_try.step)
    };
    let engine = &mut status.engine;
    match load {
        Load::Paused => {
            engine.state = SyncState::Paused;
            let why = match step {
                Step::ToCome => PAUSED_UNTIL_ITS_TRY,
                _ => PAUSED_AFTER_CRASHES,
            };
            engine.error = Some(why.to_owned());
            engine.folder_info = status.folder.clone().map(|path| FolderInfo {
                path,
                exists: status.folder_exists,
                icloud_available: true,
                ..FolderInfo::default()
            });
        }
        Load::Resumed => engine.state = SyncState::Starting,
        Load::Undecided | Load::Allowed => {}
    }
}

fn while_paused(coordinator: &AppCoordinator, action: SyncAction) -> SyncReply {
    let (sender, reply) = futures::channel::oneshot::channel();
    let me = coordinator.weak();
    let store = coordinator.store.clone();
    let carried = crate::counted::carried();
    let stops = matches!(action, SyncAction::Stop { .. }).then(|| StopRunning(me.clone()));
    let spawned = std::thread::Builder::new()
        .name("ardia-sync-action".into())
        .spawn(move || {
            let _counting = carried.enter();
            let _stops = stops;
            let answer = match action {
                SyncAction::Stop { delete_data } => me.upgrade().map_or_else(
                    || SyncAnswer::Failed(NOT_SYNCING.to_owned()),
                    |coordinator| stop_while_paused(&coordinator, delete_data),
                ),
                action => crate::sync_engine::actions::run(
                    &crate::sync_engine::actions::ActionContext::paused(store, me),
                    action,
                ),
            };
            let _ = sender.send(answer);
        });
    if let Err(problem) = spawned {
        log::warn!("[sync] the sync action couldn't start: {problem}");
    }
    reply
}

fn finds_the_key(coordinator: &AppCoordinator) -> bool {
    let scratch = coordinator.config.scratch;
    coordinator.config.data_dir.as_deref().is_some_and(|dir| {
        has_its_key(
            crate::sync_engine::keys::store_for(dir, scratch).as_ref(),
            dir,
        )
    })
}

fn stop_while_paused(coordinator: &AppCoordinator, delete_data: bool) -> SyncAnswer {
    if delete_data && !finds_the_key(coordinator) {
        log::warn!("[sync] the sync data can't be deleted without its key, so nothing changed");
        return SyncAnswer::Failed(KEPT_WHILE_PAUSED.to_owned());
    }
    let drain_save = coordinator.bridge.lock().sync_init.drain_save.clone();
    let saved = {
        let _serial = drain_save.lock();
        let mut held = take_choices(coordinator);
        held.push(HeldChoice {
            choice: SyncChoice::Stop { delete_data },
            ack: None,
        });
        let mut saved = save_choices_then(coordinator, held, false);
        let unsaved = std::mem::take(&mut saved.remaining);
        restore_choices(
            coordinator,
            unsaved
                .into_iter()
                .filter(|held| !matches!(held.choice, SyncChoice::Stop { .. }))
                .collect(),
        );
        saved
    };
    if !saved.ok {
        return SyncAnswer::Failed("Sync couldn't be turned off.".to_owned());
    }
    if let Some(loads) = loads_of(coordinator) {
        loads.forget();
    }
    coordinator.bridge.lock().sync_init.load = Load::Undecided;
    coordinator.post(|coordinator| {
        coordinator.refresh_sync();
        engine(coordinator);
    });
    if saved.drive_cleanup_pending {
        return SyncAnswer::Failed(DRIVE_CLEANUP_PENDING.to_owned());
    }
    SyncAnswer::Done
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_state::IdGen;

    #[test]
    fn two_minutes_alive_ends_a_resumed_load_but_never_a_pause() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let data = tempfile::tempdir().unwrap();
        let app = AppCoordinator::new(
            Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(
                "sync-alive",
            ))),
            Arc::new(ardia_engine::MockBrowserEngine::started()),
            crate::CoordinatorConfig {
                data_dir: Some(data.path().to_owned()),
                scratch: true,
                ..Default::default()
            },
        );
        let loads = UnfinishedLoads::of(data.path());
        let pauses = || loads.pause_or_count("1") != Start::Counted;
        for (load, quitting, still_paused) in [
            (Load::Undecided, false, true),
            (Load::Paused, false, true),
            (Load::Resumed, true, true),
            (Load::Resumed, false, false),
            (Load::Allowed, false, false),
        ] {
            assert_eq!([pauses(), pauses()], [false; 2]);
            {
                let mut bridge = app.bridge.lock();
                bridge.sync_init.load = load;
                bridge.sync_init.closed = quitting;
            }
            stayed_alive(&app);
            assert_eq!(pauses(), still_paused, "{load:?} {quitting}");
            loads.forget();
        }
    }
}
