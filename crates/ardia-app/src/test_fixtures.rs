use ardia_state::ids::IdGen;
use ardia_state::persistence::session::{LoadOptions, SessionData};
use ardia_state::{BrowserState, BrowserStore};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

pub(crate) fn count_wakes_on_this_thread(app: &crate::AppCoordinator) -> Arc<AtomicUsize> {
    let wakes = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&wakes);
    let test_thread = std::thread::current().id();
    app.set_waker(move || {
        if std::thread::current().id() == test_thread {
            counted.fetch_add(1, Ordering::SeqCst);
        }
    });
    wakes.store(0, Ordering::SeqCst);
    wakes
}

pub(crate) fn fresh_store(ids: IdGen) -> BrowserStore {
    BrowserStore::in_memory(
        BrowserState::from_session(
            SessionData::fresh(LoadOptions::default()),
            1_795_000_000_000,
        ),
        ids,
    )
}
