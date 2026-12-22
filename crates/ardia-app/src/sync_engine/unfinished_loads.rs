use std::path::Path;
use std::time::Duration;

use ardia_state::DataDir;
use ardia_state::persistence::Limits;
use serde_json::json;

const FILE: &str = "launch-sync.json";
pub(super) const SETTLED_AFTER: Duration = Duration::from_secs(120);
const UNFINISHED: &str = "unfinishedLoads";
const TRIED_BY: &str = "triedBy";
const PAUSES_AT: u64 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Start {
    Counted,
    Paused { tries_itself: bool },
}

#[derive(Clone, Debug)]
pub(super) struct UnfinishedLoads(DataDir);

impl UnfinishedLoads {
    pub(super) fn of(data_dir: &Path) -> Self {
        Self(DataDir::new(data_dir))
    }

    fn saved(&self) -> (u64, Option<String>) {
        let saved = self.0.read_json(FILE, Limits::DOCUMENT).ok().flatten();
        let unfinished = saved
            .as_ref()
            .and_then(|saved| saved.get(UNFINISHED)?.as_u64());
        let tried_by = saved
            .as_ref()
            .and_then(|saved| saved.get(TRIED_BY)?.as_str());
        (unfinished.unwrap_or(0), tried_by.map(str::to_owned))
    }

    fn save(&self, saved: &serde_json::Value) -> bool {
        self.0
            .write_atomic(FILE, saved.to_string().as_bytes())
            .inspect_err(|problem| {
                log::warn!("[sync] the count of unfinished sync loads wasn't saved: {problem}");
            })
            .is_ok()
    }

    pub(super) fn pause_or_count(&self, version: &str) -> Start {
        let (unfinished, tried_by) = self.saved();
        if unfinished >= PAUSES_AT {
            let tries_itself = tried_by.as_deref() != Some(version);
            return Start::Paused { tries_itself };
        }
        self.save(&json!({ UNFINISHED: unfinished + 1 }));
        Start::Counted
    }

    pub(super) fn note_try(&self, version: &str) -> bool {
        let unfinished = self.saved().0.max(PAUSES_AT);
        self.save(&json!({ UNFINISHED: unfinished, TRIED_BY: version }))
    }

    pub(super) fn take_back_try(&self) {
        if let (unfinished, Some(_)) = self.saved() {
            self.save(&json!({ UNFINISHED: unfinished }));
        }
    }

    pub(super) fn forget(&self) {
        if let Err(problem) = self.0.remove(FILE) {
            log::warn!("[sync] the count of unfinished sync loads couldn't be cleared: {problem}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pauses(loads: &UnfinishedLoads) -> bool {
        loads.pause_or_count("1.0") != Start::Counted
    }

    #[test]
    fn two_loads_that_never_ended_pause_sync_until_they_are_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let loads = UnfinishedLoads::of(dir.path());
        assert_eq!([pauses(&loads), pauses(&loads)], [false; 2]);
        for _ in 0..3 {
            assert!(pauses(&UnfinishedLoads::of(dir.path())));
        }
        loads.forget();
        loads.forget();
        assert!(!dir.path().join(FILE).exists());
        assert!(!pauses(&loads));
    }

    #[test]
    fn each_version_tries_once_unless_its_note_is_taken_back() {
        let dir = tempfile::tempdir().unwrap();
        let loads = UnfinishedLoads::of(dir.path());
        let tries = |version| loads.pause_or_count(version) == Start::Paused { tries_itself: true };
        std::fs::write(dir.path().join(FILE), r#"{"unfinishedLoads":2}"#).unwrap();
        assert!(tries("1.0"), "a count without a version was never tried");
        loads.take_back_try();
        assert!(tries("1.0"));
        for version in ["1.0", "1.1"] {
            assert!(loads.note_try(version));
            assert!(!tries(version));
        }
        assert!(tries("1.2"));
        loads.take_back_try();
        assert!(tries("1.1"));
        assert_eq!(loads.saved(), (2, None), "the count stays");
        loads.forget();
        loads.take_back_try();
        assert!(!dir.path().join(FILE).exists());
    }

    #[test]
    fn a_damaged_count_is_no_count_and_an_unwritable_one_stops_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let loads = UnfinishedLoads::of(dir.path());
        for damaged in [
            "",
            "{not json",
            "[]",
            "7",
            r#"{"unfinishedLoads":"9"}"#,
            r#"{"unfinishedLoads":-4}"#,
            r#"{"triedBy":"1.0"}"#,
        ] {
            std::fs::write(dir.path().join(FILE), damaged).unwrap();
            let paused = [(); 3].map(|()| pauses(&loads));
            assert_eq!(paused, [false, false, true], "{damaged:?}");
        }
        loads.forget();
        std::fs::create_dir(dir.path().join(FILE)).unwrap();
        assert_eq!([(); 3].map(|()| pauses(&loads)), [false; 3]);
        assert!(!loads.note_try("1.0"));
    }
}
