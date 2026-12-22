use std::collections::BTreeSet;
use std::sync::Arc;

use ardia_state::actions::Action;

use super::{default_profile, fresh_state, pin_urls, pinned_set, store_of};
use crate::growth_invariants::bookmark_tree;
use crate::tests::{Mac, mac, open_engine, open_win, tmp};

const BOOKMARK_ID: &str = "00000000-0000-4000-8000-000000000001";
const KINDS: [&str; 7] = ["pin:", "pinn:", "prof:", "pth:", "bm:", "set:", "otab:t:"];

fn chromium_has_read(m: &Mac, bookmarked: bool) {
    let read = m.store.edit(|state| {
        let mut next = state.clone();
        let engine = next.engine_profile(&default_profile());
        let nodes = bookmarked
            .then_some((
                BOOKMARK_ID,
                "bar@default",
                Some("https://kept.example/"),
                "Kept",
            ))
            .into_iter()
            .collect();
        Arc::make_mut(&mut next.bookmarks).insert(engine, Arc::new(bookmark_tree(nodes)));
        Some((next, ()))
    });
    assert!(read.is_some(), "the bookmarks weren't written");
}

fn synced(m: &Mac) -> BTreeSet<String> {
    let inner = m.engine.inner.lock();
    inner
        .scopes
        .iter()
        .flat_map(|(scope, state)| {
            state
                .records
                .iter()
                .filter(|(key, record)| {
                    !record.v.is_null() && KINDS.iter().any(|kind| key.starts_with(kind))
                })
                .map(move |(key, _)| format!("{scope} {key}"))
        })
        .collect()
}

fn pinned_folder(m: &Mac) {
    let window = open_win(
        &m.store,
        &default_profile(),
        Some("https://folder.example/"),
    );
    let tabs = m.store.snapshot().windows[&window].tab_ids.clone();
    m.store
        .dispatch(Action::GroupTabs {
            tabs,
            name: "Reading".into(),
            pinned: true,
        })
        .unwrap();
}

#[test]
fn an_empty_session_deletes_nothing_on_the_other_computer() {
    let me = default_profile();
    let (folder, mut a, b) = (tmp(), mac("lost-a"), mac("lost-b"));
    chromium_has_read(&a, true);
    chromium_has_read(&b, false);
    pin_urls(&a.store, &a.engine, &me, &["https://pin.example/"]);
    pinned_folder(&a);
    let path = a.turn_on_dir(folder.path());
    open_win(&b.store, &me, None);
    b.engine.enter_phrase(&path, &a.words()).unwrap();
    for _ in 0..3 {
        b.cycles(1);
        a.cycles(1);
    }
    let before = synced(&b);
    for kind in ["pin:t:", "pin:g:", "bm:"] {
        assert!(
            before.iter().any(|key| key.contains(kind)),
            "{kind} never reached the other computer: {before:?}"
        );
    }
    let pins = pinned_set(&b.store, &me);
    let folders = |m: &Mac| {
        m.store
            .snapshot()
            .groups
            .values()
            .filter(|group| group.pinned)
            .map(|group| group.name.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(folders(&b), ["Reading"]);

    assert!(a.engine.shutdown());
    a.store = store_of(fresh_state(), "lost-a2");
    a.engine = open_engine(a.data.path(), a.store.clone(), &a.name);
    a.cycles(1);
    b.cycles(1);
    chromium_has_read(&a, true);
    open_win(&a.store, &me, None);
    for _ in 0..3 {
        a.cycles(1);
        b.cycles(1);
    }

    let gone: Vec<_> = before.difference(&synced(&b)).cloned().collect();
    assert!(gone.is_empty(), "the empty session deleted {gone:?}");
    assert_eq!(pinned_set(&b.store, &me), pins);
    assert_eq!(folders(&b), ["Reading"]);
    let bookmarks = b.store.snapshot().bookmarks_of(&me).unwrap().clone();
    assert!(bookmarks.get(BOOKMARK_ID).is_some());
    assert_eq!(pinned_set(&a.store, &me), pins, "the pins come back here");
}
