use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_engine::mock::MockCall;
use ardia_engine::{EngineEvent, GlobalCommand, MockBrowserEngine};
use ardia_state::persistence::session::LoadOptions;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, BrowserStore, DataDir};

use crate::coordinator::{AppCoordinator, CoordinatorConfig};

const GIVE_UP: Duration = Duration::from_secs(30);

fn answers(mock: &MockBrowserEngine) -> usize {
    mock.calls()
        .iter()
        .filter(|call| {
            matches!(
                call,
                MockCall::Global(GlobalCommand::AnswerTerminate { quit: true, .. })
            )
        })
        .count()
}

fn open_window(app: &AppCoordinator) {
    app.dispatch_action(Action::OpenWindow {
        kind: WindowKind::Main,
        profile: None,
        url: None,
        frame: None,
    })
    .unwrap();
}

#[test]
fn a_system_quit_behind_a_stuck_save_leaves_the_main_thread_free_and_answers_once_saved() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = BrowserStore::open(DataDir::new(dir.path()), LoadOptions::default()).unwrap();
    let store = Arc::new(store);
    let mock = Arc::new(MockBrowserEngine::started());
    let app = AppCoordinator::new(store.clone(), mock.clone(), CoordinatorConfig::default());
    app.start();
    app.pump();
    assert!(store.flush(GIVE_UP));
    let (reached, resume) = ardia_state::persistence::pause_next_admitted_rename_in(dir.path());
    open_window(&app);
    store.flush_soon();
    reached.recv_timeout(GIVE_UP).unwrap();

    mock.emit(EngineEvent::MenuCommand {
        command: "terminateRequested".into(),
        arg: None,
    });
    app.pump();
    assert!(app.is_shutting_down());
    assert_eq!(answers(&mock), 0, "the main thread waited for the save");
    let windows = store.snapshot().windows.len();
    open_window(&app);
    assert_eq!(store.snapshot().windows.len(), windows + 1);
    assert_eq!(answers(&mock), 0);

    resume.send(()).unwrap();
    let limit = Instant::now() + GIVE_UP;
    while answers(&mock) == 0 {
        assert!(Instant::now() < limit, "the quit was never answered");
        app.pump();
        std::thread::yield_now();
    }
    app.pump();
    assert_eq!(answers(&mock), 1);
}
