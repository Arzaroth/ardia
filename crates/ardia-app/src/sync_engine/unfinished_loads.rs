use std::path::Path;
use std::time::Duration;

use ardia_state::DataDir;
use ardia_state::persistence::Limits;
use serde_json::json;

const FILE: &str = "launch-sync.json";
pub(super) const SETTLED_AFTER: Duration = Duration::from_secs(120);
const UNFINISHED: &str = "unfinishedLoads";
const PAUSES_AT: u64 = 2;

#[derive(Clone, Debug)]
pub(super) struct UnfinishedLoads(DataDir);

impl UnfinishedLoads {
    pub(super) fn of(data_dir: &Path) -> Self {
        Self(DataDir::new(data_dir))
    }

    pub(super) fn pause_or_count(&self) -> bool {
        let unfinished = self
            .0
            .read_json(FILE, Limits::DOCUMENT)
            .ok()
            .flatten()
            .and_then(|saved| saved.get(UNFINISHED)?.as_u64())
            .unwrap_or(0);
        if unfinished >= PAUSES_AT {
            return true;
        }
        let saved = json!({ UNFINISHED: unfinished + 1 });
        if let Err(problem) = self.0.write_atomic(FILE, saved.to_string().as_bytes()) {
            log::warn!("[sync] this load of sync couldn't be counted: {problem}");
        }
        false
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

    #[test]
    fn two_loads_that_never_ended_pause_sync_until_they_are_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let loads = UnfinishedLoads::of(dir.path());
        assert_eq!([loads.pause_or_count(), loads.pause_or_count()], [false; 2]);
        for _ in 0..3 {
            assert!(UnfinishedLoads::of(dir.path()).pause_or_count());
        }
        loads.forget();
        loads.forget();
        assert!(!dir.path().join(FILE).exists());
        assert!(!loads.pause_or_count());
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
        ] {
            std::fs::write(dir.path().join(FILE), damaged).unwrap();
            let paused = [(); 3].map(|()| loads.pause_or_count());
            assert_eq!(paused, [false, false, true], "{damaged:?}");
        }
        loads.forget();
        std::fs::create_dir(dir.path().join(FILE)).unwrap();
        assert_eq!([(); 3].map(|()| loads.pause_or_count()), [false; 3]);
    }
}
