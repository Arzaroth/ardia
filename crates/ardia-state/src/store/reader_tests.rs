use super::*;
use crate::actions::NewTab;
use crate::persistence::session::{LoadOptions, SessionData};
use crate::windows::WindowKind;
use std::sync::mpsc;

const GIVE_UP: Duration = Duration::from_secs(30);

fn open_window(store: &BrowserStore) -> WindowId {
    store
        .dispatch(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: None,
            frame: None,
        })
        .unwrap()
        .window
        .unwrap()
}

fn new_tab(window: WindowId) -> Action {
    Action::NewTab {
        window,
        tab: NewTab::default(),
    }
}

#[test]
fn a_save_finishes_while_a_commit_holds_the_store() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = BrowserStore::open(DataDir::new(dir.path()), LoadOptions::default()).unwrap();
    open_window(&store);
    let committing = store.shared.committing.lock();
    let saved = store.flush(GIVE_UP);
    drop(committing);
    assert!(saved, "the save thread waited for the commit to end");
}

#[test]
fn readers_answer_with_the_last_whole_commit_while_the_next_one_is_stuck() {
    let store = Arc::new(BrowserStore::in_memory(
        BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 1),
        IdGen::with_launch("readers"),
    ));
    let window = open_window(&store);
    let (revision, state) = store.current();
    let (entered, commit_entered) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let released = Mutex::new(released);
    store.on_commit({
        let base = Arc::clone(&state);
        move |next| {
            if next.tabs.len() > base.tabs.len() {
                let _ = entered.send(());
                let _ = released.lock().recv();
            }
        }
    });
    let committer = Arc::clone(&store);
    let commit = std::thread::spawn(move || committer.dispatch(new_tab(window)).map(|_| ()));
    commit_entered.recv_timeout(GIVE_UP).unwrap();
    let reader = Arc::clone(&store);
    let (answer, answered) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = answer.send((reader.current(), reader.snapshot(), reader.revision()));
    });
    let read = answered.recv_timeout(GIVE_UP);
    drop(release);
    commit.join().unwrap().unwrap();
    let ((seen_revision, seen), snapshot, alone) = read.expect("a reader waited for the commit");
    assert_eq!((seen_revision, alone), (revision, revision));
    assert!(Arc::ptr_eq(&seen, &state) && Arc::ptr_eq(&snapshot, &state));
    let (after, next) = store.current();
    assert_eq!(after, revision + 1);
    assert_eq!(next.tabs.len(), state.tabs.len() + 1);
}
