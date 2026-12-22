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
