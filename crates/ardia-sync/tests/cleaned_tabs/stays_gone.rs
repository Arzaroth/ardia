use super::*;

fn clean_up_with_a_list_of(listed: usize, count: usize) {
    let mut pair = Pair::new();
    let mut gone = pair.open_and_clean("older", listed);
    pair.settle();
    pair.here.assert_gone(&gone, "after the first clean-up");
    assert_eq!(pair.here.listed_as_cleaned(), listed);
    gone.extend(pair.open_and_clean("newer", count));
    pair.settle();
    let when = format!("{count} cleaned with {listed} in Recently Cleaned");
    pair.here.assert_gone(&gone, &when);
    pair.assert_still_open_there(&gone);
}

#[test]
fn with_an_empty_list() {
    clean_up_with_a_list_of(0, 6);
}

#[test]
fn with_an_almost_full_list() {
    clean_up_with_a_list_of(97, 6);
}

#[test]
fn with_a_full_list() {
    clean_up_with_a_list_of(100, 10);
}

#[test]
fn in_one_clean_up_larger_than_the_list() {
    clean_up_with_a_list_of(0, 150);
}

#[test]
fn when_one_more_tab_follows_a_larger_clean_up() {
    clean_up_with_a_list_of(150, 1);
}

#[test]
fn when_recently_cleaned_loses_its_entries() {
    let mut pair = Pair::new();
    let gone = pair.open_and_clean("page", 6);
    pair.settle();
    pair.drop_recently_cleaned();
    pair.settle();
    pair.here
        .assert_gone(&gone, "with Recently Cleaned emptied");
}

#[test]
fn after_eight_days_and_a_relaunch() {
    let mut pair = Pair::new();
    let gone = pair.open_and_clean("page", 6);
    pair.settle();
    pair.pass(8 * DAY);
    pair.settle();
    pair.here.assert_gone(&gone, "eight days later");
    pair.here.relaunch();
    pair.settle();
    pair.here.assert_gone(&gone, "eight days later, relaunched");
}

#[test]
fn when_a_week_ends_before_the_first_launch_after_the_update() {
    let mut pair = Pair::new();
    let window = pair.here.window();
    let tabs = pair.here.open_many(&window, "page", 6);
    pair.settle();
    let before_the_update = pair.here.doc.lock().clone();
    let gone = pair.here.clean(tabs);
    assert_eq!(gone.len(), 6);
    *pair.here.doc.lock() = before_the_update;
    pair.pass(8 * DAY);
    pair.here.relaunch();
    pair.settle();
    pair.here
        .assert_gone(&gone, "first launch after the update");
}

#[test]
fn after_eight_days_and_another_clean_up() {
    let mut pair = Pair::new();
    let mut gone = pair.open_and_clean("page", 6);
    pair.settle();
    pair.pass(8 * DAY);
    gone.extend(pair.open_and_clean("later", 1));
    pair.settle();
    pair.here
        .assert_gone(&gone, "eight days and one clean-up later");
}

fn rounds_of_the_timer(first: usize, other_device: bool) {
    let mut pair = Pair::new();
    pair.here.clean_up_every_day();
    let window = pair.here.window();
    let mut gone = Keys::new();
    let mut returned = Vec::new();
    for (pages, count) in [("first", first), ("second", 1)] {
        pair.here.open_many(&window, pages, count);
        pair.settle();
        pair.pass(25 * HOUR);
        gone.extend(pair.here.timer_fires());
    }
    assert_eq!(gone.len(), first + 1);
    for _ in 0..8 {
        for _ in 0..3 {
            pair.here.sync(&pair.folder);
            if other_device {
                pair.there.sync(&pair.folder);
            }
        }
        returned.push(pair.here.open_again(&gone).len());
        pair.pass(auto_clean_up::RECHECK_MS);
        pair.here.timer_fires();
    }
    assert!(
        returned.iter().all(|back| *back == 0),
        "{} tabs cleaned by the timer, open again in each half hour that followed: {returned:?}",
        gone.len()
    );
}

#[test]
fn through_eight_rounds_of_the_timer() {
    rounds_of_the_timer(60, true);
}

#[test]
fn through_eight_rounds_of_the_timer_with_more_than_the_list_holds() {
    rounds_of_the_timer(130, true);
}

#[test]
fn through_eight_rounds_of_the_timer_with_no_other_device_running() {
    rounds_of_the_timer(130, false);
}

#[test]
fn when_the_timer_sweeps_a_second_window_after_a_larger_first_one() {
    let mut pair = Pair::new();
    pair.here.clean_up_every_day();
    let first = pair.here.window();
    let second = pair.here.open_window();
    pair.here.open_many(&first, "first", 150);
    pair.here.open_many(&second, "second", 10);
    pair.settle();
    pair.pass(25 * HOUR);
    let gone = pair.here.timer_fires();
    assert_eq!(gone.len(), 160);
    pair.settle();
    pair.here.assert_gone(&gone, "one sweep of two windows");
}

#[test]
fn undo_brings_cleaned_tabs_back_once() {
    let mut pair = Pair::new();
    pair.open_and_clean("older", 100);
    let cleaned = pair.open_and_clean("newer", 6);
    pair.settle();
    pair.here.undo_clean_up(&cleaned);
    pair.here.assert_open_once(&cleaned, "right after Undo");
    pair.settle();
    pair.here
        .assert_open_once(&cleaned, "after Undo and a sync");
    let pages: Vec<String> = pair
        .here
        .state()
        .tabs
        .values()
        .filter(|t| t.url.starts_with("https://newer"))
        .map(|t| t.url.clone())
        .collect();
    assert_eq!(pages.len(), 6, "{pages:?}");
}

#[test]
fn tabs_closed_by_hand_stay_closed_everywhere_and_undo_restores_them_once() {
    let mut pair = Pair::new();
    let window = pair.here.window();
    pair.here.open_many(&window, "page", 40);
    pair.settle();
    let gone: Keys = pair.here.keys().into_iter().collect();
    assert_eq!(gone.len(), 40);
    pair.here.act(Action::ClearUnpinned {
        window: window.clone(),
    });
    pair.here.assert_gone(&gone, "right after Clear");
    pair.settle();
    pair.here.assert_gone(&gone, "after Clear and a sync");
    pair.there.assert_gone(&gone, "after Clear and a sync");
    pair.here.act(Action::UndoClear { window });
    pair.settle();
    pair.here.assert_open_once(&gone, "after Undo and a sync");
    pair.there.assert_open_once(&gone, "after Undo and a sync");
    let tabs = gone.iter().map(|key| TabId::new(key.as_str())).collect();
    pair.here.act(Action::CloseTabs {
        tabs,
        last_closes_window: false,
    });
    pair.settle();
    pair.pass(8 * DAY);
    pair.here.relaunch();
    pair.there.relaunch();
    pair.settle();
    pair.here
        .assert_gone(&gone, "eight days after closing them");
    pair.there
        .assert_gone(&gone, "eight days after closing them");
}

#[test]
fn after_a_hundred_and_one_single_clean_ups() {
    let mut pair = Pair::new();
    let window = pair.here.window();
    let tabs = pair.here.open_many(&window, "single", 101);
    pair.settle();
    let gone: Keys = tabs
        .into_iter()
        .flat_map(|tab| pair.here.clean(vec![tab]))
        .collect();
    assert_eq!(gone.len(), 101);
    pair.settle();
    pair.here.assert_gone(&gone, "101 clean-ups of one tab");
    pair.assert_still_open_there(&gone);
}

#[test]
fn undo_then_closing_by_hand_closes_the_tab_everywhere() {
    let mut pair = Pair::new();
    let cleaned = pair.open_and_clean("page", 1);
    pair.settle();
    pair.here.undo_clean_up(&cleaned);
    pair.settle();
    pair.here.assert_open_once(&cleaned, "after Undo");
    pair.assert_still_open_there(&cleaned);
    pair.here.show_home();
    let tabs = pair.here.state().tabs.values().cloned().collect::<Vec<_>>();
    let tabs = tabs
        .iter()
        .filter(|t| cleaned.contains(t.pin_key()))
        .map(|t| t.id.clone())
        .collect();
    pair.here.act(Action::CloseTabs {
        tabs,
        last_closes_window: false,
    });
    pair.settle();
    pair.here.assert_gone(&cleaned, "closed by hand after Undo");
    pair.there
        .assert_gone(&cleaned, "closed by hand after Undo");
}

#[test]
fn a_tab_deleted_and_brought_back_elsewhere_opens_here_again() {
    let mut pair = Pair::new();
    let cleaned = pair.open_and_clean("page", 1);
    pair.settle();
    let window = pair.there.window();
    pair.there.act(Action::ClearUnpinned {
        window: window.clone(),
    });
    pair.settle();
    pair.there.assert_gone(&cleaned, "after Clear");
    pair.drop_recently_cleaned();
    pair.settle();
    pair.there.act(Action::UndoClear { window });
    pair.settle();
    pair.there.assert_open_once(&cleaned, "after Undo of Clear");
    pair.here
        .assert_open_once(&cleaned, "deleted, then brought back elsewhere");
}

#[test]
fn a_list_with_no_record_behind_it_survives_syncs_and_a_reload() {
    let mut pair = Pair::new();
    let list = serde_json::json!({ "default": ["not-loaded-yet"] });
    pair.here.doc.lock().extra.insert(LIST.into(), list.clone());
    pair.settle();
    let written = pair.here.doc.lock().to_value();
    let read = SyncDoc::from_value(&written);
    *pair.here.doc.lock() = read;
    pair.here.relaunch();
    pair.settle();
    assert_eq!(pair.here.doc.lock().extra.get(LIST), Some(&list));
}

fn still_listed_after(marker: Option<(bool, i64)>) -> bool {
    const DELETED_AT: i64 = START;
    let mut pair = Pair::new();
    pair.settle();
    let record = |at: i64, v: Value| SyncRecord {
        h: format_hlc(at, 0, "other"),
        v,
        o: ("other".into(), 1),
    };
    let key = format!("{OPEN_TAB}deleted");
    let here = &mut pair.here;
    here.scope.put_record(&key, record(DELETED_AT, Value::Null));
    match marker {
        Some((on, at)) => {
            let value = serde_json::json!({ "on": on });
            here.scope.put_record(OPEN_TABS_ON, record(at, value));
        }
        None => here.scope.drop_record(OPEN_TABS_ON),
    }
    let list = serde_json::json!({ "default": ["deleted"] });
    here.doc.lock().extra.insert(LIST.into(), list);
    here.sync(&pair.folder);
    let doc = pair.here.doc.lock();
    let list = doc.extra.get(LIST).map(Value::to_string);
    list.is_some_and(|list| list.contains("\"deleted\""))
}

#[test]
fn only_a_deletion_newer_than_the_switch_being_on_takes_a_tab_off_the_list() {
    let older = START - 1;
    let newer = START + 1;
    assert!(still_listed_after(None), "no switch record");
    assert!(still_listed_after(Some((false, older))), "switched off");
    assert!(still_listed_after(Some((true, START))), "equal stamps");
    assert!(still_listed_after(Some((true, newer))), "on again later");
    assert!(!still_listed_after(Some((true, older))), "a real close");
}

#[test]
fn a_clean_up_changes_nothing_that_is_shared() {
    let mut pair = Pair::new();
    pair.here.open_many(&pair.here.window(), "page", 6);
    pair.settle();
    pair.pass(13 * HOUR);
    pair.settle();
    let before = pair.folder.files.lock().clone();
    let cleaned = pair.here.clean_by_hand();
    assert_eq!(cleaned.len(), 6);
    pair.settle();
    let remembered = pair.here.doc.lock().extra.contains_key(LIST);
    assert!(remembered, "only this computer remembers it");
    assert_eq!(*pair.folder.files.lock(), before);
}

#[test]
fn undo_counts_even_if_the_window_closes_before_the_next_sync() {
    let mut pair = Pair::new();
    let cleaned = pair.open_and_clean("page", 1);
    pair.settle();
    pair.here.undo_clean_up(&cleaned);
    pair.here.assert_open_once(&cleaned, "right after Undo");
    let window = pair.here.window();
    pair.here.act(Action::CloseWindow { window });
    pair.here.open_window();
    pair.settle();
    pair.here.assert_open_once(&cleaned, "in a new window");
}

#[test]
fn a_late_deletion_never_closes_the_tab_on_the_other_computer() {
    let mut pair = Pair::new();
    let cleaned = pair.open_and_clean("page", 1);
    pair.settle();
    pair.drop_recently_cleaned();
    let key = cleaned.first().unwrap();
    let stamp = format_hlc(pair.here.now() + 1, 0, "late");
    let late = serde_json::json!({
        "v": 1, "kind": "log", "device": "late", "seq": 1, "at": pair.here.now(),
        "ops": [{ "k": format!("{OPEN_TAB}{key}"), "h": stamp, "v": null }],
    });
    pair.folder.write("p:shared", &late.to_string()).unwrap();
    pair.here.sync(&pair.folder);
    let mut next = (*pair.there.state()).clone();
    let id = TabId::new(key.as_str());
    let tab = Arc::make_mut(&mut next.tabs).get_mut(&id).unwrap();
    Arc::make_mut(tab).title = "Still in use".into();
    pair.there.store.replace(next);
    pair.settle();
    pair.there.assert_open_once(&cleaned, "a late deletion");
    let here = pair.here.keys().iter().filter(|k| *k == key).count();
    assert!(here <= 1, "open {here} times here");
}
