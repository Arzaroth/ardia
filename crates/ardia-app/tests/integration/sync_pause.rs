use std::fs::File;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use ardia_app::sync_engine::store::store_root;
use ardia_app::sync_engine::ui_bridge;
use ardia_ui::UiHost;
use serde_json::json;

use super::sync_init::coordinator;
use crate::common::{poll_until, pump_until};

const KEY: &str = "sync-key-dev";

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
    app.sync_command(ardia_ui::host::SyncCommand::Refresh);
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
