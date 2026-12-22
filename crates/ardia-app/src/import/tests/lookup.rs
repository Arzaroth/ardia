use std::sync::atomic::AtomicUsize;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use ardia_ui::UiHost as _;
use ardia_ui::host_data::{HostTopics, ImportBrowser, ImportBrowserProfile, UnreadReason};
use parking_lot::Mutex;

use super::super::lookup::{Heard, Look, Waits, refresh_with};
use super::*;

#[derive(Clone, Default)]
struct HandClock(Arc<Mutex<Vec<Sender<Heard>>>>);

impl HandClock {
    fn waits(&self) -> Waits {
        Waits::ByHand(Arc::clone(&self.0))
    }

    fn time_passes(&self) {
        for watcher in self.0.lock().iter() {
            let _ = watcher.send(Heard::TimeUp);
        }
    }
}

fn all_but(app: &AppCoordinator, stuck: &[&str]) {
    until(app, "the other answers", || {
        app.bridge.lock().import_lookups.still_looking() == stuck
    });
}

fn listed(browser: &BrowserDefinition) -> ImportBrowser {
    ImportBrowser {
        id: browser.id.to_owned(),
        name: browser.name.to_owned(),
        kinds: vec!["bookmarks".to_owned()],
        ..ImportBrowser::default()
    }
}

struct Stuck {
    release: Sender<()>,
    asked: Arc<AtomicUsize>,
    look: Look,
}

fn stuck_on(id: &'static str, others: &'static [&'static str]) -> Stuck {
    let (release, released) = channel::<()>();
    let released: Mutex<Receiver<()>> = Mutex::new(released);
    let asked = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&asked);
    let look = Look::StandIn(Arc::new(move |browser: &BrowserDefinition| {
        if browser.id == id {
            counted.fetch_add(1, Ordering::SeqCst);
            let _ = released.lock().recv();
            return Some(listed(browser));
        }
        others.contains(&browser.id).then(|| listed(browser))
    }));
    Stuck {
        release,
        asked,
        look,
    }
}

fn until(app: &AppCoordinator, what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < deadline, "timed out: {what}");
        app.pump();
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn ids(app: &AppCoordinator) -> Option<Vec<String>> {
    Some(app.import_browsers()?.into_iter().map(|b| b.id).collect())
}

fn unread(app: &AppCoordinator) -> Vec<(String, UnreadReason)> {
    app.unread_browsers()
        .into_iter()
        .map(|b| (b.id, b.reason))
        .collect()
}

fn told(app: &AppCoordinator) -> (Arc<AtomicUsize>, ardia_ui::host_data::HostSubscription) {
    let times = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&times);
    let subscription = app.signal.subscribe(HostTopics::IMPORT, move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
    });
    (times, subscription)
}

#[test]
fn browsers_that_answer_quickly_are_listed_together_and_in_order() {
    let app = crate::import_run::cases::coordinator(|_| {});
    let (times, _subscription) = told(&app);
    let look = Look::StandIn(Arc::new(|browser: &BrowserDefinition| {
        ["zen", "chrome", "arc"]
            .contains(&browser.id)
            .then(|| listed(browser))
    }));
    refresh_with(&app, &look, &HandClock::default().waits());
    assert_eq!(ids(&app), None, "nothing is listed before the first answer");
    until(&app, "the list", || ids(&app).is_some());
    assert_eq!(ids(&app).unwrap(), ["chrome", "arc", "zen"]);
    assert!(unread(&app).is_empty());
    assert_eq!(times.load(Ordering::SeqCst), 1, "the window draws once");
}

#[test]
fn a_profile_that_two_browsers_name_is_listed_once_in_the_fixed_order() {
    let app = crate::import_run::cases::coordinator(|_| {});
    let home = tempfile::tempdir().unwrap();
    let folder = |name: &str| {
        let folder = home.path().join(name);
        std::fs::create_dir_all(&folder).unwrap();
        folder.to_string_lossy().into_owned()
    };
    let (shared, own) = (folder("shared"), folder("own"));
    let profile = |path: &str, kind: &str| ImportBrowserProfile {
        id: path.to_owned(),
        path: path.to_owned(),
        kinds: vec![kind.to_owned()],
        ..ImportBrowserProfile::default()
    };
    let look = Look::StandIn(Arc::new(move |browser: &BrowserDefinition| {
        let profiles = match browser.id {
            "firefox" => vec![profile(&shared, "history")],
            "zen" => vec![profile(&shared, "history"), profile(&own, "bookmarks")],
            _ => return None,
        };
        Some(ImportBrowser {
            profiles,
            kinds: vec!["history".to_owned(), "bookmarks".to_owned()],
            ..listed(browser)
        })
    }));
    refresh_with(&app, &look, &HandClock::default().waits());
    until(&app, "the list", || ids(&app).is_some());
    let browsers = app.import_browsers().unwrap();
    assert_eq!(ids(&app).unwrap(), ["firefox", "zen"]);
    assert!(browsers[0].profiles[0].path.ends_with("shared"));
    assert_eq!(browsers[1].profiles.len(), 1);
    assert!(browsers[1].profiles[0].path.ends_with("own"));
    assert_eq!(browsers[1].kinds, ["bookmarks"]);
}

#[test]
fn a_browser_that_never_answers_is_named_and_holds_up_no_other() {
    let app = crate::import_run::cases::coordinator(|_| {});
    let clock = HandClock::default();
    let stuck = stuck_on("arc", &["chrome", "zen"]);
    refresh_with(&app, &stuck.look, &clock.waits());
    all_but(&app, &["arc"]);
    assert_eq!(ids(&app), None, "a moment is left for the others");
    clock.time_passes();
    until(&app, "the others", || ids(&app).is_some());
    assert_eq!(ids(&app).unwrap(), ["chrome", "zen"]);
    assert_eq!(unread(&app), [("arc".to_owned(), UnreadReason::Looking)]);
    clock.time_passes();
    until(&app, "its name", || {
        unread(&app) == [("arc".to_owned(), UnreadReason::NoAnswer)]
    });

    refresh_with(&app, &stuck.look, &clock.waits());
    refresh_with(&app, &stuck.look, &clock.waits());
    all_but(&app, &["arc"]);
    assert_eq!(
        stuck.asked.load(Ordering::SeqCst),
        1,
        "a stuck lookup is never started twice"
    );
    assert_eq!(unread(&app)[0].1, UnreadReason::NoAnswer);

    stuck.release.send(()).unwrap();
    until(&app, "the late answer", || unread(&app).is_empty());
    assert_eq!(ids(&app).unwrap(), ["chrome", "arc", "zen"]);
    until(&app, "one fresh look", || {
        stuck.asked.load(Ordering::SeqCst) == 2
    });
    drop(stuck.release);
}

#[test]
fn a_slow_browser_joins_the_list_in_its_place_without_being_named() {
    let app = crate::import_run::cases::coordinator(|_| {});
    let clock = HandClock::default();
    let stuck = stuck_on("arc", &["chrome", "zen"]);
    refresh_with(&app, &stuck.look, &clock.waits());
    all_but(&app, &["arc"]);
    clock.time_passes();
    until(&app, "the others", || ids(&app).is_some());
    assert_eq!(unread(&app), [("arc".to_owned(), UnreadReason::Looking)]);
    stuck.release.send(()).unwrap();
    until(&app, "the slow one", || unread(&app).is_empty());
    assert_eq!(ids(&app).unwrap(), ["chrome", "arc", "zen"]);
}

#[test]
fn a_crash_in_one_lookup_is_named_and_the_next_look_can_mend_it() {
    let app = crate::import_run::cases::coordinator(|_| {});
    let crashes = Arc::new(AtomicBool::new(true));
    let crashing = Arc::clone(&crashes);
    let look = Look::StandIn(Arc::new(move |browser: &BrowserDefinition| {
        assert!(
            browser.id != "helium" || !crashing.load(Ordering::SeqCst),
            "a stand-in crash"
        );
        ["chrome", "helium"]
            .contains(&browser.id)
            .then(|| listed(browser))
    }));
    let clock = HandClock::default();
    refresh_with(&app, &look, &clock.waits());
    until(&app, "the list", || ids(&app).is_some());
    assert_eq!(ids(&app).unwrap(), ["chrome"]);
    assert_eq!(unread(&app), [("helium".to_owned(), UnreadReason::Failed)]);

    crashes.store(false, Ordering::SeqCst);
    refresh_with(&app, &look, &clock.waits());
    until(&app, "Helium", || unread(&app).is_empty());
    assert_eq!(ids(&app).unwrap(), ["chrome", "helium"]);
}

#[test]
fn dia_is_only_asked_for_when_it_left_data() {
    let home = tempfile::tempdir().unwrap();
    let places = Places::on(Platform::Mac, home.path());
    let asked = std::cell::Cell::new(0);
    let installed = |_: &[&str]| {
        asked.set(asked.get() + 1);
        true
    };
    assert!(
        detect_browsers_at(&places, &installed).is_empty(),
        "Dia without data isn't listed, installed or not"
    );
    assert_eq!(asked.get(), 0, "macOS isn't asked about apps for nothing");
    let profile = definition("dia")
        .unwrap()
        .data_dir_in(&places)
        .unwrap()
        .join("Default");
    std::fs::create_dir_all(&profile).unwrap();
    std::fs::write(profile.join("Bookmarks"), "{}").unwrap();
    let found = detect_browsers_at(&places, &installed);
    assert_eq!(found.len(), 1);
    assert_eq!(
        (found[0].id.as_str(), found[0].name.as_str()),
        ("dia", "Dia")
    );
    assert!(found[0].asks_app_for_tabs);
    assert_eq!(found[0].kinds, ["bookmarks", "tabs", "pinnedTabs"]);
    assert!(!found[0].profiles[0].tabs_need_key);
    assert_eq!(asked.get(), 1);

    let without_app = detect_browsers_at(&places, &|_| false);
    assert_eq!(without_app.len(), 1, "its data alone lists Dia");
    assert!(!without_app[0].asks_app_for_tabs);
    assert_eq!(without_app[0].kinds, ["bookmarks"]);
}

#[test]
fn a_stuck_lookup_never_holds_up_quitting_or_keeps_the_app_alive() {
    let app = crate::import_run::cases::coordinator(|_| {});
    let stuck = stuck_on("arc", &["chrome"]);
    let clock = HandClock::default();
    refresh_with(&app, &stuck.look, &clock.waits());
    all_but(&app, &["arc"]);
    clock.time_passes();
    clock.time_passes();
    until(&app, "the notice", || {
        unread(&app) == [("arc".to_owned(), UnreadReason::NoAnswer)]
    });
    let (quit, quitting) = channel::<()>();
    let release = stuck.release;
    let watchdog = std::thread::spawn(move || {
        let in_time = quitting.recv_timeout(Duration::from_secs(20)).is_ok();
        let _ = release.send(());
        in_time
    });
    app.begin_shutdown();
    let gone = Arc::downgrade(&app);
    drop(app);
    assert!(gone.upgrade().is_none(), "the stuck lookup lets the app go");
    let _ = quit.send(());
    assert!(watchdog.join().unwrap(), "quitting waited for the lookup");
}

#[gpui::test]
fn the_import_window_gets_every_answer_from_the_real_app(cx: &mut gpui::TestAppContext) {
    let shows =
        |window: gpui::AnyWindowHandle, cx: &mut gpui::TestAppContext, selector: &'static str| {
            let mut visual = gpui::VisualTestContext::from_window(window, cx);
            visual.run_until_parked();
            visual.debug_bounds(selector).is_some()
        };
    cx.update(ardia_ui::bind_global_keybindings);
    let app = crate::import_run::cases::coordinator(|_| {});
    let clock = HandClock::default();
    let stuck = stuck_on("arc", &["chrome"]);
    app.bridge.lock().import_lookups.stand_in = Some((stuck.look.clone(), clock.waits()));
    let host: Arc<dyn ardia_ui::UiHost> = app.clone();
    let window = cx
        .update(|cx| ardia_ui::open_import_window(host, cx))
        .expect("the window opens");
    assert!(!shows(window, cx, "import-source:chrome"));
    all_but(&app, &["arc"]);
    clock.time_passes();
    until(&app, "Chrome", || ids(&app).is_some());
    assert!(shows(window, cx, "import-source:chrome"));
    assert!(shows(window, cx, "import-still-looking"));
    clock.time_passes();
    until(&app, "the notice", || {
        unread(&app) == [("arc".to_owned(), UnreadReason::NoAnswer)]
    });
    assert!(shows(window, cx, "import-unread"));
    assert!(!shows(window, cx, "import-source:arc"));

    stuck.release.send(()).unwrap();
    until(&app, "Arc", || unread(&app).is_empty());
    assert!(shows(window, cx, "import-source:arc"));
    assert!(shows(window, cx, "import-source:chrome"));
    assert!(!shows(window, cx, "import-unread"));
}
