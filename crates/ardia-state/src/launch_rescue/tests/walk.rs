use super::*;

const UNFINISHED_STARTS_BEFORE_RECOVERY: u32 = 2;
const CRASHES_BEFORE_AN_EMPTY_START: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ending {
    BeforeTheApp,
    Early,
    Settles,
    QuitsNormally,
}

const ENDINGS: [Ending; 4] = [
    Ending::BeforeTheApp,
    Ending::Early,
    Ending::Settles,
    Ending::QuitsNormally,
];

trait Disk {
    fn set_aside(&mut self, stamp: String) -> bool;
    fn prepare(&mut self, note: GuardNote) -> bool;
    fn session(&self) -> Option<u32>;
    fn save(&mut self, version: u32);
    fn aside(&self) -> Vec<u32>;
    fn settle(&mut self);
    fn remembers_a_try(&self) -> bool;
}

#[derive(Default)]
struct Model {
    session: Option<u32>,
    aside: Vec<(String, u32)>,
    tried: Option<String>,
}

impl Disk for Model {
    fn set_aside(&mut self, stamp: String) -> bool {
        let moved = self.session.take();
        self.aside.extend(moved.map(|version| (stamp, version)));
        moved.is_some()
    }

    fn prepare(&mut self, note: GuardNote) -> bool {
        if note.settled_before {
            self.tried = None;
            return false;
        }
        let newest = self.aside.last().map(|(stamp, _)| stamp.as_str());
        match plan(note, self.tried.as_deref(), newest, self.session.is_some()) {
            Plan::AsUsual => false,
            Plan::LeaveUnloaded => true,
            Plan::Reopen(stamp) => {
                self.tried = Some(stamp.to_owned());
                self.session = self.aside.last().map(|(_, version)| *version);
                true
            }
        }
    }

    fn session(&self) -> Option<u32> {
        self.session
    }

    fn save(&mut self, version: u32) {
        self.session = Some(version);
    }

    fn aside(&self) -> Vec<u32> {
        self.aside.iter().map(|(_, version)| *version).collect()
    }

    fn settle(&mut self) {
        self.tried = None;
    }

    fn remembers_a_try(&self) -> bool {
        self.tried.is_some()
    }
}

struct Files(tempfile::TempDir, DataDir);

fn version_in(path: &Path) -> Option<u32> {
    fs::read_to_string(path).ok()?.parse().ok()
}

impl Disk for Files {
    fn set_aside(&mut self, stamp: String) -> bool {
        let from = self.0.path().join(SESSION);
        let folder = self.0.path().join(RECOVERY_FOLDER).join(stamp);
        fs::create_dir_all(&folder).unwrap();
        from.exists() && fs::rename(from, folder.join(SESSION)).is_ok()
    }

    fn prepare(&mut self, note: GuardNote) -> bool {
        prepare(&self.1, note).unwrap()
    }

    fn session(&self) -> Option<u32> {
        version_in(&self.0.path().join(SESSION))
    }

    fn save(&mut self, version: u32) {
        fs::write(self.0.path().join(SESSION), version.to_string()).unwrap();
    }

    fn aside(&self) -> Vec<u32> {
        let Ok(folders) = fs::read_dir(self.0.path().join(RECOVERY_FOLDER)) else {
            return Vec::new();
        };
        let mut found: Vec<_> = folders.map(|folder| folder.unwrap().path()).collect();
        found.sort();
        found
            .iter()
            .filter_map(|folder| version_in(&folder.join(SESSION)))
            .collect()
    }

    fn settle(&mut self) {
        fs::write(self.0.path().join(UNFINISHED_STARTS), "0\n").unwrap();
        forget_if_settled(&self.1).unwrap();
    }

    fn remembers_a_try(&self) -> bool {
        self.1.exists(TRIED)
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Seen {
    rescues: usize,
    empty_starts: usize,
    empty_after_a_missed_reset: usize,
    most_crashes_in_a_row: usize,
}

fn walk(disk: &mut impl Disk, endings: &[Ending], crashing: Option<u32>, seen: &mut Seen) {
    let mut latest = 1;
    let mut unfinished = 0;
    let mut unfinished_in_a_row = 0;
    let mut crashes = 0;
    let mut quit_with_a_try = false;
    let mut missed_reset = false;
    let mut kept: Vec<u32> = Vec::new();
    disk.save(latest);
    for (start, ending) in endings.iter().enumerate() {
        let recovers = unfinished >= UNFINISHED_STARTS_BEFORE_RECOVERY;
        let note = GuardNote {
            settled_before: unfinished == 0,
            set_aside: recovers && disk.set_aside(format!("20261222-0815{start:02}")),
        };
        unfinished = if recovers { 1 } else { unfinished + 1 };
        let now_kept = disk.aside();
        assert!(now_kept.starts_with(&kept), "{endings:?} at {start}");
        kept = now_kept;
        missed_reset |= quit_with_a_try && *ending == Ending::BeforeTheApp;
        quit_with_a_try = false;
        let mut finishes = false;
        if *ending != Ending::BeforeTheApp {
            let unloaded = disk.prepare(note);
            assert_eq!(disk.aside(), kept, "{endings:?} at {start}");
            let opened = disk.session();
            seen.rescues += usize::from(unloaded);
            if opened.is_none() {
                seen.empty_starts += 1;
                let after_enough = unfinished_in_a_row >= CRASHES_BEFORE_AN_EMPTY_START;
                seen.empty_after_a_missed_reset += usize::from(!after_enough);
                assert!(
                    after_enough || missed_reset,
                    "{endings:?} opened empty at {start}"
                );
            } else {
                assert_eq!(opened, Some(latest), "{endings:?} at {start}");
                assert!(
                    unloaded || unfinished_in_a_row < 2,
                    "{endings:?} at {start}"
                );
            }
            let crashed = opened.is_some() && opened == crashing;
            crashes = if crashed { crashes + 1 } else { 0 };
            seen.most_crashes_in_a_row = seen.most_crashes_in_a_row.max(crashes);
            finishes = !crashed && *ending != Ending::Early;
        }
        assert!(
            disk.session() == Some(latest) || kept.contains(&latest),
            "{endings:?} lost the session at {start}"
        );
        if finishes {
            if *ending == Ending::Settles {
                disk.settle();
            }
            quit_with_a_try = disk.remembers_a_try();
            missed_reset = false;
            unfinished = 0;
            unfinished_in_a_row = 0;
            latest += 1;
            disk.save(latest);
        } else {
            unfinished_in_a_row += 1;
        }
    }
}

fn every_sequence(endings: &[Ending], starts: u32, mut visit: impl FnMut(&[Ending])) {
    for mut index in 0..endings.len().pow(starts) {
        let sequence: Vec<Ending> = (0..starts)
            .map(|_| {
                let ending = endings[index % endings.len()];
                index /= endings.len();
                ending
            })
            .collect();
        visit(&sequence);
    }
}

fn real_files_match_the_model(crashing: Option<u32>) {
    let mut seen = Seen::default();
    let mut modelled = Seen::default();
    every_sequence(&ENDINGS[..3], 5, |endings| {
        let (folder, dir) = data_dir();
        walk(&mut Files(folder, dir), endings, crashing, &mut seen);
        walk(&mut Model::default(), endings, crashing, &mut modelled);
    });
    assert_eq!(seen, modelled);
    assert!(seen.rescues > 0 && seen.empty_starts > 0, "{seen:?}");
}

#[test]
fn no_sequence_of_eight_starts_loses_a_fine_session() {
    let mut seen = Seen::default();
    every_sequence(&ENDINGS, 8, |endings| {
        walk(&mut Model::default(), endings, None, &mut seen);
    });
    assert!(seen.rescues > 0 && seen.empty_starts > 0, "{seen:?}");
}

#[test]
fn a_crashing_session_gets_an_empty_start_after_at_most_four_crashes() {
    for crashing in 1..=3 {
        let mut seen = Seen::default();
        every_sequence(&ENDINGS, 8, |endings| {
            walk(&mut Model::default(), endings, Some(crashing), &mut seen);
        });
        assert_eq!(seen.most_crashes_in_a_row, CRASHES_BEFORE_AN_EMPTY_START);
        assert!(seen.empty_starts > 0, "{seen:?}");
    }
}

#[test]
fn real_files_match_the_model_for_a_fine_session() {
    real_files_match_the_model(None);
}

#[test]
fn real_files_match_the_model_for_a_crashing_session() {
    real_files_match_the_model(Some(1));
}
