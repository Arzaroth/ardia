use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ardia_state::{BrowserState, ProfileId};
use serde::{Deserialize, Serialize};

use super::{DiskOp, EventJournal, prepare_rewrite_journal};
use crate::plugins::v3::grants::GRANTS_FOLDER;

const PREFIX: &str = "journal-purge-";
const MAX_BYTES: u64 = 1024 * 1024;
const LANDING_WAIT: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Purge {
    pub empty_journal: bool,
    pub deleted_profiles: BTreeSet<String>,
}

impl Purge {
    pub fn note(
        &mut self,
        previous: &BrowserState,
        state: &BrowserState,
        history_deleted: &[ProfileId],
    ) -> bool {
        let before = self.clone();
        let gone = previous
            .profiles
            .keys()
            .filter(|id| !id.is_incognito() && !state.profiles.contains_key(*id));
        self.deleted_profiles.extend(gone.map(ToString::to_string));
        let history_shrank = previous.history.iter().any(|(engine, history)| {
            !ProfileId::new(engine.as_str()).is_incognito()
                && state.history.get(engine).map_or(0, |left| left.len()) < history.len()
        });
        self.empty_journal |= history_shrank
            || !self.deleted_profiles.is_empty()
            || history_deleted.iter().any(|id| !id.is_incognito());
        *self != before
    }

    pub fn save_later(&self, file: &Path) {
        match serde_json::to_vec(self) {
            Ok(bytes) => ardia_fs::durable::save_later(
                file.to_path_buf(),
                bytes,
                ardia_fs::durable::Options::PLAIN.private(),
            ),
            Err(problem) => {
                log::warn!(target: "ardia_app::plugins::v3", "a journal purge wasn't saved: {problem}");
            }
        }
    }
}

pub fn new_file(data_dir: &Path) -> PathBuf {
    data_dir
        .join(GRANTS_FOLDER)
        .join(format!("{PREFIX}{}.json", uuid::Uuid::new_v4().simple()))
}

pub fn on_disk_within(file: &Path, wait: Duration) -> bool {
    ardia_fs::durable::flush_path(file, wait)
}

pub(super) fn forget(files: &[PathBuf]) {
    for file in files {
        let gone = on_disk_within(file, LANDING_WAIT)
            && std::fs::remove_file(file)
                .map_or_else(|problem| problem.kind() == ErrorKind::NotFound, |()| true);
        if !gone {
            Purge::default().save_later(file);
        }
    }
}

fn is_purge(path: &Path) -> bool {
    path.extension().is_some_and(|ending| ending == "json")
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with(PREFIX))
}

#[derive(Default)]
pub struct Owed {
    files: Vec<PathBuf>,
    purge: Purge,
}

impl Owed {
    pub fn read(data_dir: &Path, still_written: Option<&Path>) -> Owed {
        let mut owed = Owed::default();
        let entries = match std::fs::read_dir(data_dir.join(GRANTS_FOLDER)) {
            Ok(entries) => entries,
            Err(problem) => {
                owed.purge.empty_journal = problem.kind() != ErrorKind::NotFound;
                return owed;
            }
        };
        for file in entries.flatten().map(|entry| entry.path()) {
            if !is_purge(&file) || Some(file.as_path()) == still_written {
                continue;
            }
            let read = crate::plugins::folders::read_regular_capped(&file, MAX_BYTES)
                .ok()
                .and_then(|text| serde_json::from_str::<Purge>(&text).ok());
            owed.purge.empty_journal |= read.as_ref().is_none_or(|purge| purge.empty_journal);
            owed.purge
                .deleted_profiles
                .extend(read.unwrap_or_default().deleted_profiles);
            owed.files.push(file);
        }
        owed
    }
}

impl EventJournal {
    pub fn hide_addresses(&self, owed: &Owed) {
        if owed.purge.empty_journal {
            let mut inner = self.inner.lock();
            inner.events.retain(|event| event.kind != "navigation");
            inner.earliest_seq = inner.events.front().map_or(inner.next_seq, |e| e.seq);
        }
    }

    pub fn settle(&self, owed: Owed, data_dir: &Path, state: &BrowserState, own: Option<PathBuf>) {
        if owed.purge.empty_journal {
            let rewrite = prepare_rewrite_journal(&mut self.inner.lock(), true);
            if let Some(rewrite) = rewrite {
                self.send_disk(rewrite);
            }
        }
        for profile in owed.purge.deleted_profiles {
            if !state
                .profiles
                .contains_key(&ProfileId::new(profile.as_str()))
            {
                self.send_disk(DiskOp::WipeProfile {
                    data_dir: data_dir.to_path_buf(),
                    profile,
                });
            }
        }
        let files: Vec<PathBuf> = owed.files.into_iter().chain(own).collect();
        if !files.is_empty() {
            self.send_disk(DiskOp::Forget(files));
        }
    }
}

#[cfg(test)]
mod tests;
