use std::fs::File;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use ardia_app::AppCoordinator;
use ardia_app::sync_engine::store::store_root;
use ardia_app::sync_engine::ui_bridge;
use ardia_ui::UiHost;
use ardia_ui::host::SyncCommand;
use ardia_ui::sync_api::{PAUSED_AFTER_CRASHES, SyncAction, SyncAnswer, SyncState};
use serde_json::json;

use super::sync_init::coordinator;
use crate::common::{poll_until, pump_until};

const KEY: &str = "sync-key-dev";
const COUNT: &str = "launch-sync.json";

fn sync_is_on(dir: &Path) {
    let doc = json!({"v": 1, "enabled": true, "folder": dir.join("not-mounted"), "deviceId": "dev",
        "profiles": {"default": {"syncId": "s1", "enabled": true}}});
    std::fs::write(dir.join("sync.json"), doc.to_string()).unwrap();
}

fn key_that_never_answers(dir: &Path) {
    let made = std::process::Command::new("mkfifo")
        .arg(dir.join(KEY))
        .status()
        .expect("mkfifo runs");
    assert!(made.success());
}

fn hold_the_load_at_its_key(dir: &Path) -> File {
    let mut held = None;
    let loading = poll_until(|| {
        held = std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(dir.join(KEY))
            .ok();
        held.is_some()
    });
    assert!(loading, "the start never began loading sync");
    held.unwrap()
}

fn copy_what_a_crash_leaves(from: &Path, to: &Path) {
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            std::fs::create_dir_all(&target).unwrap();
            copy_what_a_crash_leaves(&entry.path(), &target);
        } else if kind.is_file() {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}

#[test]
fn a_start_after_two_that_crashed_while_loading_sync_leaves_sync_alone() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let third = tempfile::tempdir().unwrap();
    sync_is_on(first.path());
    let mut crashed = Vec::new();
    for (dir, next) in [(&first, &second), (&second, &third)] {
        key_that_never_answers(dir.path());
        let app = coordinator(dir.path());
        let held = hold_the_load_at_its_key(dir.path());
        assert!(!store_root(dir.path()).exists());
        copy_what_a_crash_leaves(dir.path(), next.path());
        crashed.push((app, held));
    }
    std::fs::write(third.path().join(KEY), [7u8; 32]).unwrap();
    let saved = std::fs::read(third.path().join("sync.json")).unwrap();

    let app = coordinator(third.path());
    pump_until(&app, |app| ui_bridge::shared_folders(app).is_some());

    assert!(
        !store_root(third.path()).exists(),
        "the start after two crashed ones opened the sync store"
    );
    assert!(ui_bridge::running(&app).is_none());
    app.begin_shutdown();
    assert!(!store_root(third.path()).exists());
    assert_eq!(
        std::fs::read(third.path().join("sync.json")).unwrap(),
        saved
    );
    assert!(third.path().join(KEY).exists());
}

fn after_two_crashes(dir: &Path) {
    std::fs::write(dir.join(COUNT), json!({"unfinishedLoads": 2}).to_string()).unwrap();
}

fn unfinished(dir: &Path) -> Option<u64> {
    let saved = std::fs::read(dir.join(COUNT)).ok()?;
    serde_json::from_slice::<serde_json::Value>(&saved).unwrap()["unfinishedLoads"].as_u64()
}

fn offline_sync(dir: &Path) {
    sync_is_on(dir);
    std::fs::write(dir.join(KEY), [7u8; 32]).unwrap();
}

fn paused_start(dir: &Path) -> std::sync::Arc<AppCoordinator> {
    let app = coordinator(dir);
    pump_until(&app, |app| ui_bridge::shared_folders(app).is_some());
    assert!(ui_bridge::running(&app).is_none());
    assert_eq!(app.sync_status().engine.state, SyncState::Paused);
    app
}

fn answer(app: &AppCoordinator, action: SyncAction) -> SyncAnswer {
    let reply = std::cell::RefCell::new(app.sync_action(action));
    let got = std::cell::RefCell::new(None);
    pump_until(app, |_| {
        if let Some(answer) = reply.borrow_mut().try_recv().expect("an answer") {
            got.replace(Some(answer));
        }
        got.borrow().is_some()
    });
    got.into_inner().unwrap()
}

#[test]
fn only_a_start_that_ends_while_sync_settles_stays_counted() {
    let dir = tempfile::tempdir().unwrap();
    offline_sync(dir.path());
    for damaged in ["{not json", ""] {
        std::fs::write(dir.path().join(COUNT), damaged).unwrap();
        let app = coordinator(dir.path());
        pump_until(&app, |app| ui_bridge::running(app).is_some());
        assert_eq!(unfinished(dir.path()), Some(1));
        app.begin_shutdown();
        assert!(!dir.path().join(COUNT).exists(), "a clean quit counts");
    }
}

fn turn_on(app: &AppCoordinator, folder: &Path) {
    let folder = folder.join("Ardia Sync").to_string_lossy().into_owned();
    let answer = answer(app, SyncAction::TurnOn { folder });
    assert!(matches!(answer, SyncAnswer::Done), "{answer:?}");
}

#[test]
fn a_start_with_sync_off_leaves_no_count_and_the_next_one_counts() {
    let dir = tempfile::tempdir().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let start = || {
        let app = coordinator(dir.path());
        pump_until(&app, |app| ui_bridge::running(app).is_some());
        app
    };
    for turns_on in [false, false, true] {
        let app = start();
        assert_eq!(
            unfinished(dir.path()),
            None,
            "sync is off, so no count is left"
        );
        if turns_on {
            turn_on(&app, folder.path());
        }
        app.begin_shutdown();
        assert!(!dir.path().join(COUNT).exists());
    }
    let app = start();
    assert_eq!(unfinished(dir.path()), Some(1));
    app.begin_shutdown();
}

#[test]
fn the_sidebar_gets_its_first_status_while_sync_is_still_loading() {
    for asks_before_the_start in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        sync_is_on(dir.path());
        key_that_never_answers(dir.path());
        let app = AppCoordinator::new(
            std::sync::Arc::new(crate::common::fresh_store("syncfirst")),
            std::sync::Arc::new(ardia_engine::MockBrowserEngine::started()),
            ardia_app::CoordinatorConfig {
                data_dir: Some(dir.path().to_path_buf()),
                scratch: true,
                ..ardia_app::CoordinatorConfig::default()
            },
        );
        if asks_before_the_start {
            app.sync_command(SyncCommand::FirstRefresh);
            assert!(!app.sync_status().loaded);
        }
        app.start();
        app.pump();
        let held = hold_the_load_at_its_key(dir.path());
        if !asks_before_the_start {
            app.sync_command(SyncCommand::FirstRefresh);
        }
        pump_until(&app, |app| app.sync_status().loaded);
        assert!(app.sync_status().folder.is_some());
        assert!(ui_bridge::running(&app).is_none(), "sync is still loading");
        assert_eq!(unfinished(dir.path()), Some(1), "counted before it is read");
        drop(held);
        app.begin_shutdown();
    }
}

#[test]
fn a_paused_start_says_why_and_only_settings_reads_the_document() {
    let dir = tempfile::tempdir().unwrap();
    offline_sync(dir.path());
    after_two_crashes(dir.path());
    let app = paused_start(dir.path());
    app.sync_command(SyncCommand::FirstRefresh);
    for _ in 0..60 {
        app.pump();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let status = app.sync_status();
    assert!(status.loaded && status.enabled);
    assert_eq!(status.engine.state, SyncState::Paused);
    assert_eq!(status.engine.error.as_deref(), Some(PAUSED_AFTER_CRASHES));
    assert_eq!(status.folder, None, "the sidebar never reads the document");

    app.sync_command(SyncCommand::Refresh);
    pump_until(&app, |app| app.sync_status().folder.is_some());
    let status = app.sync_status();
    assert_eq!(status.data_types.get("bookmarks"), Some(&true));
    assert_eq!(status.engine.state, SyncState::Paused);
    assert!(status.engine.folder_info.is_some());
    assert!(matches!(
        answer(&app, SyncAction::RecoveryWords),
        SyncAnswer::Failed(why) if why == PAUSED_AFTER_CRASHES
    ));
    assert!(ui_bridge::running(&app).is_none());
    app.begin_shutdown();
    assert!(!store_root(dir.path()).exists());
    assert_eq!(unfinished(dir.path()), Some(2));
}

#[test]
fn sync_now_that_never_finishes_a_round_leaves_the_next_start_paused() {
    let dir = tempfile::tempdir().unwrap();
    offline_sync(dir.path());
    after_two_crashes(dir.path());
    let app = paused_start(dir.path());
    assert!(matches!(
        answer(&app, SyncAction::SyncNow),
        SyncAnswer::Flag(true)
    ));
    assert!(ui_bridge::running(&app).is_some());
    pump_until(&app, |app| {
        app.sync_status().engine.state == SyncState::Offline
    });
    assert_eq!(unfinished(dir.path()), Some(2));
    app.begin_shutdown();
    assert_eq!(unfinished(dir.path()), Some(2));
    paused_start(dir.path()).begin_shutdown();
}

#[test]
fn sync_now_ends_the_pause_after_one_full_round() {
    let dir = tempfile::tempdir().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let updated = |app: &AppCoordinator| app.sync_status().engine.state == SyncState::Updated;
    let app = coordinator(dir.path());
    pump_until(&app, |app| ui_bridge::running(app).is_some());
    turn_on(&app, folder.path());
    pump_until(&app, updated);
    app.begin_shutdown();
    after_two_crashes(dir.path());

    let app = paused_start(dir.path());
    assert!(matches!(
        answer(&app, SyncAction::SyncNow),
        SyncAnswer::Flag(true)
    ));
    pump_until(&app, updated);
    pump_until(&app, |_| !dir.path().join(COUNT).exists());
    app.begin_shutdown();
    let app = coordinator(dir.path());
    pump_until(&app, |app| ui_bridge::running(app).is_some());
    app.begin_shutdown();
}

#[test]
fn stop_syncing_while_paused_turns_sync_off_without_its_key() {
    let dir = tempfile::tempdir().unwrap();
    sync_is_on(dir.path());
    after_two_crashes(dir.path());
    let app = paused_start(dir.path());
    let refused = answer(&app, SyncAction::Stop { delete_data: true });
    assert!(matches!(refused, SyncAnswer::Failed(_)), "{refused:?}");
    assert_eq!(app.sync_status().engine.state, SyncState::Paused);
    let stopped = answer(&app, SyncAction::Stop { delete_data: false });
    assert!(matches!(stopped, SyncAnswer::Done), "{stopped:?}");
    pump_until(&app, |app| ui_bridge::running(app).is_some());
    assert!(!app.sync_status().enabled);
    assert_eq!(unfinished(dir.path()), None);
    app.begin_shutdown();
}
