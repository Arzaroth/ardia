use super::*;
use serde_json::Value;

const RECOVERY: &str = "session-recovery.json";

#[cfg(windows)]
fn lock(session: &Path) -> Option<Box<dyn FnOnce()>> {
    use std::os::windows::fs::OpenOptionsExt;
    let mut options = std::fs::OpenOptions::new();
    let file = options.read(true).share_mode(0).open(session).unwrap();
    Some(Box::new(move || drop(file)))
}

#[cfg(windows)]
fn is_locked(problem: &std::io::Error) -> bool {
    problem.raw_os_error() == Some(32)
}

#[cfg(unix)]
fn lock(session: &Path) -> Option<Box<dyn FnOnce()>> {
    use std::os::unix::fs::PermissionsExt;
    let allow = |session: &Path, mode| {
        std::fs::set_permissions(session, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    allow(session, 0o000);
    let session = session.to_path_buf();
    if std::fs::File::open(&session).is_ok() {
        allow(&session, 0o600);
        return None;
    }
    Some(Box::new(move || allow(&session, 0o600)))
}

#[cfg(unix)]
fn is_locked(problem: &std::io::Error) -> bool {
    problem.kind() == std::io::ErrorKind::PermissionDenied
}

fn work() -> ProfileId {
    ProfileId::new("work")
}

impl Computer {
    fn with_a_newer_session(change: impl FnOnce(&BrowserStore), shared: bool) -> Self {
        let computer = Self::new(shared);
        let folder = computer.path("Ardia");
        let session = std::fs::read_to_string(folder.join(SESSION)).unwrap();
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis();
        let backup = format!("{{\"backupAt\":{now},\"session\":{session}}}");
        std::fs::write(folder.join("session-backup-99.json"), backup).unwrap();
        let store = computer.open();
        change(&store);
        assert!(store.flush(WAIT));
        drop(store);
        computer
    }

    fn launch_while_locked(&self, life: &Life) -> Option<Run> {
        let release = lock(&self.path("Ardia").join(SESSION))?;
        let dir = DataDir::without_lock_waits(self.path("Ardia"), is_locked);
        let store = BrowserStore::open(dir, LoadOptions::default()).unwrap().0;
        release();
        Some(self.launch_with(Arc::new(store), life))
    }

    fn delete_while_locked(&self, profile: ProfileId) -> bool {
        let forever = Life::of(FOREVER);
        let Some(run) = self.launch_while_locked(&forever) else {
            return false;
        };
        run.app
            .dispatch_action(Action::DeleteProfile { profile })
            .unwrap();
        run.live(self, &forever);
        assert_eq!(run.toasts(), Vec::<String>::new());
        run.die();
        true
    }

    fn start_and_quit(&self) {
        let forever = Life::of(FOREVER);
        let run = self.launch(&forever);
        run.live(self, &forever);
        run.die();
    }

    fn document(&self, name: &str) -> Value {
        let text = std::fs::read(self.path("Ardia").join(name)).unwrap_or_default();
        serde_json::from_slice(&text).unwrap_or_default()
    }

    fn lists(&self, profile: &ProfileId) -> bool {
        self.document(SESSION)["profiles"]
            .get(profile.as_str())
            .is_some()
    }

    fn noted_beside(&self) -> bool {
        self.document(RECOVERY)["profileDataToDelete"]
            .as_array()
            .is_some_and(|notes| notes.iter().any(|note| note["profile"] == "side"))
    }
}

fn add_profile(store: &BrowserStore, id: &str) {
    store
        .dispatch(Action::CreateProfileAs {
            id: ProfileId::new(id),
            name: id.into(),
            color: None,
            icon: None,
        })
        .unwrap();
}

#[test]
fn a_profile_deleted_beside_a_locked_session_stays_deleted_after_a_kill_at_any_step() {
    let _scope = ControlScope::isolated();
    let forever = Life::of(FOREVER);
    let newest = ProfileId::new("newest");
    let (mut kept, mut gone) = (0, 0);
    for shared in shared_or_not() {
        for locked_twice in [false, true] {
            for first in 0.. {
                let mut first_ended = false;
                for second in 0.. {
                    let case = format!("{shared} {locked_twice} {first} {second}");
                    let computer = Computer::with_a_newer_session(
                        |store| add_profile(store, "newest"),
                        shared,
                    );
                    let life = Life::of(first);
                    let Some(run) = computer.launch_while_locked(&life) else {
                        return;
                    };
                    assert!(!run.app.store().snapshot().profiles.contains_key(&newest));
                    run.delete();
                    run.live(&computer, &life);
                    run.die();
                    first_ended = !life.over();
                    let deleted = computer.noted_beside();
                    assert!(
                        computer.lists(&side()),
                        "{case}: the session was left alone"
                    );
                    assert!(deleted || computer.is_whole(), "{case}: data went first");
                    assert!(!first_ended || computer.is_gone(), "{case}: data waited");

                    if locked_twice {
                        let run = computer.launch_while_locked(&forever).unwrap();
                        run.live(&computer, &forever);
                        run.die();
                        assert_eq!(computer.noted_beside(), deleted, "{case}");
                    }

                    let life = Life::of(second);
                    let run = computer.launch(&life);
                    let listed = run.app.store().snapshot().profiles.contains_key(&side());
                    assert_eq!(listed, !deleted, "{case}: before any page opens");
                    run.live(&computer, &life);
                    run.die();
                    let safe = computer.is_whole() || computer.noted_beside();
                    assert!(safe || !computer.lists(&side()), "{case}");

                    let run = computer.launch(&forever);
                    run.live(&computer, &forever);
                    assert_eq!(run.toasts(), Vec::<String>::new(), "{case}");
                    run.die();
                    assert_eq!(computer.lists(&side()), !deleted, "{case}");
                    assert_eq!(computer.is_whole(), !deleted, "{case}");
                    assert_eq!(computer.is_gone(), deleted, "{case}");
                    assert!(computer.lists(&newest) && computer.lists(&work()), "{case}");
                    assert!(!computer.path("Ardia").join(RECOVERY).exists(), "{case}");
                    if deleted {
                        gone += 1;
                    } else {
                        kept += 1;
                    }
                    if !life.over() {
                        break;
                    }
                }
                if first_ended {
                    break;
                }
            }
        }
    }
    assert!(kept > 0 && gone > 0, "{kept} {gone}");
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Rare {
    TheNoteIsUnreadable,
    TheClockWasSetBack,
    ItIsTheOnlyProfile,
}

impl Rare {
    fn before_the_lock(self, store: &BrowserStore) {
        match self {
            Self::TheNoteIsUnreadable => {}
            Self::TheClockWasSetBack => {
                let mut state = (*store.snapshot()).clone();
                for profile in Arc::make_mut(&mut state.profiles).values_mut() {
                    Arc::make_mut(profile).created_at += 24 * 60 * 60 * 1000;
                }
                store.replace(state);
            }
            Self::ItIsTheOnlyProfile => {
                for profile in [ProfileId::default_profile(), work()] {
                    store.dispatch(Action::DeleteProfile { profile }).unwrap();
                }
                for note in store.snapshot().persisted.data_to_delete.clone() {
                    store.profile_data_deleted(&note).unwrap();
                }
            }
        }
    }

    fn after_the_lock(self, computer: &Computer) {
        if self == Self::TheNoteIsUnreadable {
            std::fs::write(computer.path("Ardia").join(RECOVERY), "{ cut").unwrap();
        }
    }
}

#[test]
fn a_deleted_profile_that_comes_back_in_a_rare_case_has_no_data_left() {
    let _scope = ControlScope::isolated();
    for rare in [
        Rare::TheNoteIsUnreadable,
        Rare::TheClockWasSetBack,
        Rare::ItIsTheOnlyProfile,
    ] {
        let computer = Computer::with_a_newer_session(|store| rare.before_the_lock(store), false);
        if !computer.delete_while_locked(side()) {
            return;
        }
        assert!(computer.is_gone(), "{rare:?}: gone before the next start");
        rare.after_the_lock(&computer);
        for _ in 0..2 {
            computer.start_and_quit();
            assert!(computer.lists(&side()), "{rare:?}");
            assert!(computer.is_gone(), "{rare:?}: it came back with data");
            assert!(computer.path("Chromium/Profile work").exists(), "{rare:?}");
            let others = rare != Rare::ItIsTheOnlyProfile;
            assert_eq!(computer.lists(&work()), others, "{rare:?}");
        }
    }
}

fn share_side_with_work(store: &BrowserStore) {
    store
        .dispatch(Action::ShareProfileData {
            profile: side(),
            with: work(),
        })
        .unwrap();
}

#[test]
fn data_shared_since_the_backup_stays_with_the_profile_that_nobody_deleted() {
    let _scope = ControlScope::isolated();
    for (deleted, other) in [(side(), work()), (work(), side())] {
        let computer = Computer::with_a_newer_session(share_side_with_work, false);
        let sign_ins = computer.path("Chromium/Profile work/sign-ins");
        std::fs::write(&sign_ins, "ana").unwrap();
        if !computer.delete_while_locked(deleted.clone()) {
            return;
        }
        assert!(sign_ins.exists(), "{deleted}: after the locked run");
        let forever = Life::of(FOREVER);
        let run = computer.launch_while_locked(&forever).unwrap();
        run.live(&computer, &forever);
        run.die();
        assert!(sign_ins.exists(), "{deleted}: after a second one");
        for _ in 0..2 {
            computer.start_and_quit();
            assert!(sign_ins.exists(), "{deleted}: after the next start");
            assert!(
                !computer.lists(&deleted) && computer.lists(&other),
                "{deleted}"
            );
        }
    }
}

#[test]
fn a_profile_with_shared_data_comes_back_signed_in_when_its_note_cant_be_used() {
    let _scope = ControlScope::isolated();
    for rare in [Rare::TheNoteIsUnreadable, Rare::TheClockWasSetBack] {
        let change = |store: &BrowserStore| {
            share_side_with_work(store);
            rare.before_the_lock(store);
        };
        let computer = Computer::with_a_newer_session(change, false);
        let sign_ins = computer.path("Chromium/Profile work/sign-ins");
        std::fs::write(&sign_ins, "ana").unwrap();
        if !computer.delete_while_locked(work()) {
            return;
        }
        rare.after_the_lock(&computer);
        computer.start_and_quit();
        assert!(
            computer.lists(&work()) && computer.lists(&side()),
            "{rare:?}"
        );
        assert!(sign_ins.exists(), "{rare:?}");
    }
}
