use state::sync_api::{S3Form, S3Refusal, s3_location, s3_location_id};

use super::{Problem, S3, S3Settings, Saved, secret_account};
use crate::store::CommitError;
use crate::{COMPUTER, SECRET_STORE, SyncEngine};

impl SyncEngine {
    pub(crate) fn s3_store(&self, id: &str) -> S3 {
        match Saved::find(&self.data_dir, self.key_store.as_ref(), id) {
            Saved::Ready(settings, secret) => {
                let mut store = S3::new(settings, secret);
                store.progress = self.s3_progress.clone();
                store
            }
            Saved::Unreadable | Saved::Gone => S3::without_keys(),
        }
    }

    pub(crate) fn s3_offline_text(&self, id: &str) -> String {
        if self.s3_store(id).has_keys() {
            Problem::Unavailable.to_string()
        } else {
            Problem::NoKeys.to_string()
        }
    }

    pub(crate) fn s3_removal_answer(&self, location: Option<&str>) -> Result<(), String> {
        let pending = location.and_then(s3_location_id).is_some()
            && self
                .inner
                .lock()
                .writer
                .handle()
                .is_some_and(|store| store.lock().pending_s3_cleanup());
        if pending {
            return Err("Sync is off. S3 storage cleanup is pending. Ardia tries again each time it starts.".to_owned());
        }
        Ok(())
    }

    pub(crate) fn save_s3_choice(&self, location: &str) -> std::io::Result<()> {
        let path = self.data_dir.join("sync-s3-choice");
        let id = s3_location_id(location).unwrap_or_default();
        ::fs::durable::replace_durably(
            &path,
            id.as_bytes(),
            ::fs::durable::Options::PLAIN.private(),
        )
    }

    fn mark_s3_cleanup(&self, id: &str) -> std::io::Result<()> {
        let dir = self.data_dir.join("sync-s3-cleanup");
        std::fs::create_dir_all(&dir)?;
        ::fs::durable::replace_durably(&dir.join(id), &[], ::fs::durable::Options::PLAIN.private())
    }

    pub(crate) fn finish_s3_choice(&self, location: &str) {
        if let Some(id) = s3_location_id(location) {
            let _ = std::fs::remove_file(self.data_dir.join("sync-s3-cleanup").join(id));
        }
    }

    pub(crate) fn prepare_s3(&self) {
        let _changing = self.location_change.lock();
        let choice = self.data_dir.join("sync-s3-choice");
        let oversized = self.inner.lock().writer.saves_nothing_before_a_setup();
        if oversized {
            match std::fs::read_to_string(&choice) {
                Ok(id) if state::sync_engine::sync_core::is_tag(&id) => {
                    self.doc.lock().folder = Some(s3_location(&id));
                }
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => return,
                _ => {}
            }
        } else if self.inner.lock().writer.problem().is_some() {
            return;
        } else if choice.exists() {
            let _ = std::fs::remove_file(choice);
        }
        let Ok(entries) = std::fs::read_dir(self.data_dir.join("sync-s3-cleanup")) else {
            return;
        };
        let active = self.doc.lock().folder.clone();
        for entry in entries.flatten() {
            let name = entry.file_name();
            if let Some(id) = name.to_str()
                && state::sync_engine::sync_core::is_tag(id)
            {
                if active.as_deref().and_then(s3_location_id) != Some(id) {
                    self.discard_s3(id);
                } else if !oversized {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
    }

    pub(crate) fn discard_s3(&self, id: &str) {
        if !state::sync_engine::sync_core::is_tag(id) {
            return;
        }
        let pending = self.data_dir.join("sync-s3-cleanup").join(id);
        let account = secret_account(id);
        if self.key_store.reachable(&account) {
            self.key_store.delete(&account);
        }
        if self.key_store.reachable(&account)
            && matches!(self.key_store.lookup(&account), Ok(None))
            && S3Settings::forget(&self.data_dir, id).is_ok()
        {
            let _ = std::fs::remove_file(pending);
        } else if !pending.exists()
            && let Err(problem) = self.mark_s3_cleanup(id)
        {
            log::warn!("[sync] S3 cleanup couldn't be saved: {problem}");
        }
    }

    pub fn choose_s3(&self, form: &S3Form) -> Result<String, S3Refusal> {
        let previous = {
            let doc = self.doc.lock();
            if doc.enabled {
                return Err(S3Refusal::new(
                    format!("Turn off sync on this {COMPUTER} before setting up S3 storage."),
                    &[],
                ));
            }
            doc.folder.clone()
        };
        let settings = S3Settings::from_form(form)?;
        S3::new(settings.clone(), form.secret_access_key.0.clone()).check()?;
        let id = state::sync_engine::sync_core::new_file_id()
            .map_err(|e| S3Refusal::new(e.code(), &[]))?;
        self.mark_s3_cleanup(&id)
            .map_err(|error| S3Refusal::new(error.to_string(), &[]))?;
        if !self
            .key_store
            .save(form.secret_access_key.0.as_bytes(), &secret_account(&id))
        {
            self.discard_s3(&id);
            return Err(S3Refusal::new(SECRET_STORE, &[]));
        }
        let chosen = s3_location(&id);
        let saved = settings.save(&self.data_dir, &id).and_then(|()| {
            self.move_location(previous, &chosen)
                .map_err(|problem| match problem {
                    CommitError::Invalid(_) => {
                        "Sync settings changed while Ardia checked the bucket. Try again."
                            .to_owned()
                    }
                    problem => {
                        log::warn!("[sync] the S3 location couldn't be saved: {problem}");
                        "Ardia couldn’t save this location. Try again.".to_owned()
                    }
                })
        });
        if let Err(problem) = saved {
            self.discard_s3(&id);
            return Err(S3Refusal::new(problem, &[]));
        }
        if !self.inner.lock().writer.saves_nothing_before_a_setup() {
            self.finish_s3_choice(&chosen);
        }
        telemetry::counts::count("sync_s3_connected");
        Ok(chosen)
    }
}
