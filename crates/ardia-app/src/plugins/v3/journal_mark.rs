use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use ardia_state::{BrowserState, BrowserStore, Interest, ProfileId, Subscription, Topics};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use super::grants::GRANTS_FOLDER;

const PREFIX: &str = "journal-mark-";
const MAX_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Mark {
    pub empty_journal: bool,
    pub deleted_profiles: BTreeSet<String>,
}

impl Mark {
    fn save_later(&self, file: &Path) {
        match serde_json::to_vec(self) {
            Ok(bytes) => ardia_fs::durable::save_later(
                file.to_path_buf(),
                bytes,
                ardia_fs::durable::Options::PLAIN.private(),
            ),
            Err(problem) => {
                log::warn!(target: "ardia_app::plugins::v3", "a deletion wasn't marked for the plugin journal: {problem}");
            }
        }
    }
}

struct Noted {
    last: Arc<BrowserState>,
    mark: Mark,
    deletions: u64,
    settled: u64,
}

pub struct JournalMark {
    file: PathBuf,
    noted: Mutex<Noted>,
}

impl JournalMark {
    pub fn watch(store: &BrowserStore, data_dir: &Path) -> (Arc<JournalMark>, Subscription) {
        let name = format!("{PREFIX}{}.json", uuid::Uuid::new_v4().simple());
        let marks = Arc::new(JournalMark {
            file: data_dir.join(GRANTS_FOLDER).join(name),
            noted: Mutex::new(Noted {
                last: store.snapshot(),
                mark: Mark::default(),
                deletions: 0,
                settled: 0,
            }),
        });
        let noting = Arc::clone(&marks);
        let watch = store.subscribe(
            Interest::Topics(Topics::PROFILES | Topics::HISTORY),
            move |update| noting.note(&update.state, &update.changes.history_deleted_profiles),
        );
        marks.note(&store.snapshot(), &[]);
        (marks, watch)
    }

    pub fn file(&self) -> &Path {
        &self.file
    }

    fn note(&self, state: &Arc<BrowserState>, history_deleted: &[ProfileId]) {
        let mut noted = self.noted.lock();
        let last = std::mem::replace(&mut noted.last, Arc::clone(state));
        let gone: Vec<String> = last
            .profiles
            .keys()
            .filter(|id| !id.is_incognito() && !state.profiles.contains_key(*id))
            .map(ToString::to_string)
            .collect();
        let history_shrank = last.history.iter().any(|(engine, history)| {
            !ProfileId::new(engine.as_str()).is_incognito()
                && state.history.get(engine).map_or(0, |left| left.len()) < history.len()
        });
        let deleted = history_deleted.iter().any(|id| !id.is_incognito());
        if gone.is_empty() && !history_shrank && !deleted {
            return;
        }
        noted.deletions += 1;
        let before = noted.mark.clone();
        noted.mark.empty_journal = true;
        noted.mark.deleted_profiles.extend(gone);
        if noted.mark != before {
            noted.mark.save_later(&self.file);
        }
    }

    pub fn deletions(&self) -> u64 {
        self.noted.lock().deletions
    }

    pub fn deleted_profiles(&self) -> BTreeSet<String> {
        self.noted.lock().mark.deleted_profiles.clone()
    }

    pub fn owed(&self) -> Option<u64> {
        let noted = self.noted.lock();
        (noted.deletions > noted.settled).then_some(noted.deletions)
    }

    pub fn finished(&self, deletion: u64) {
        let mut noted = self.noted.lock();
        if noted.deletions == deletion && noted.settled < deletion {
            noted.settled = deletion;
            noted.mark = Mark::default();
            noted.mark.save_later(&self.file);
        }
    }

    pub fn saved_within(&self, wait: Duration) -> bool {
        ardia_fs::durable::flush_path(&self.file, wait)
    }
}

fn is_mark(path: &Path) -> bool {
    path.extension().is_some_and(|ending| ending == "json")
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with(PREFIX))
}

#[derive(Default)]
pub struct Earlier {
    pub files: Vec<PathBuf>,
    pub mark: Mark,
}

impl Earlier {
    pub fn read(data_dir: &Path, own: Option<&Path>) -> Earlier {
        let mut earlier = Earlier::default();
        let entries = match std::fs::read_dir(data_dir.join(GRANTS_FOLDER)) {
            Ok(entries) => entries,
            Err(problem) => {
                earlier.mark.empty_journal = problem.kind() != ErrorKind::NotFound;
                return earlier;
            }
        };
        for entry in entries {
            let Ok(entry) = entry else {
                earlier.mark.empty_journal = true;
                continue;
            };
            let file = entry.path();
            if !is_mark(&file) || Some(file.as_path()) == own {
                continue;
            }
            let read = crate::plugins::folders::read_regular_capped(&file, MAX_BYTES)
                .ok()
                .and_then(|text| serde_json::from_str::<Mark>(&text).ok());
            earlier.mark.empty_journal |= read.as_ref().is_none_or(|mark| mark.empty_journal);
            earlier
                .mark
                .deleted_profiles
                .extend(read.unwrap_or_default().deleted_profiles);
            earlier.files.push(file);
        }
        earlier
    }
}

pub fn remove(files: &[PathBuf]) {
    for file in files {
        let gone = std::fs::remove_file(file)
            .map_or_else(|problem| problem.kind() == ErrorKind::NotFound, |()| true);
        if !gone {
            Mark::default().save_later(file);
        }
    }
}

#[cfg(test)]
mod tests;
