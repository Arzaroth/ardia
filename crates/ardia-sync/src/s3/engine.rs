use ardia_state::sync_api::{S3Form, S3Refusal, s3_location, s3_location_id};

use super::{Problem, S3, S3Settings, Saved, secret_account};
use crate::{COMPUTER, SECRET_STORE, SyncEngine};

impl SyncEngine {
    pub(crate) fn s3_store(&self, id: &str) -> S3 {
        match Saved::find(&self.data_dir, self.key_store.as_ref(), id) {
            Saved::Ready(settings, secret) => S3::new(settings, secret),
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

    pub fn choose_s3(&self, form: &S3Form) -> Result<String, S3Refusal> {
        if self.doc.lock().enabled {
            return Err(S3Refusal::new(
                format!("Turn off sync on this {COMPUTER} before setting up S3 storage."),
                &[],
            ));
        }
        let settings = S3Settings::from_form(form)?;
        S3::new(settings.clone(), form.secret_access_key.0.clone()).check()?;
        let id = ardia_state::sync_engine::sync_core::new_file_id()
            .map_err(|e| S3Refusal::new(e.code(), &[]))?;
        if !self
            .key_store
            .save(form.secret_access_key.0.as_bytes(), &secret_account(&id))
        {
            return Err(S3Refusal::new(SECRET_STORE, &[]));
        }
        if let Err(problem) = settings.save(&self.data_dir, &id) {
            self.key_store.delete(&secret_account(&id));
            return Err(S3Refusal::new(problem, &[]));
        }
        let chosen = s3_location(&id);
        self.set_folder(&chosen);
        ardia_telemetry::counts::count("sync_s3_connected");
        Ok(chosen)
    }

    pub(crate) fn forget_s3(&self, location: Option<&str>) {
        if let Some(id) = location.and_then(s3_location_id) {
            if let Err(problem) = S3Settings::forget(&self.data_dir, id) {
                log::warn!("[sync] the S3 settings couldn't be removed: {problem}");
            }
            self.key_store.delete(&secret_account(id));
        }
    }
}
