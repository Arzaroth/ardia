use std::sync::Arc;

use state::sync::SyncDoc;
use state::sync_api::s3_location_id;

use crate::SyncEngine;
use crate::commits;
use crate::store::{CommitError, Effect};

impl SyncEngine {
    pub(crate) fn move_location(
        &self,
        previous: Option<String>,
        path: &str,
    ) -> Result<(), CommitError> {
        let _changing = self.location_change.lock();
        self.move_location_from(previous, path)
    }

    fn move_location_from(&self, previous: Option<String>, path: &str) -> Result<(), CommitError> {
        if self.move_unsaved_location(&previous, path)? {
            return Ok(());
        }
        if self.doc.lock().folder != previous {
            return Err(commits::no_longer_applies());
        }
        let effects: Vec<Effect> = Effect::forget_remote(previous.as_deref())
            .into_iter()
            .collect();
        let to = path.to_owned();
        let op: commits::DocOp = Arc::new(move |doc: &mut SyncDoc| {
            if doc.enabled || doc.folder != previous {
                return false;
            }
            doc.folder = Some(to.clone());
            true
        });
        self.save_setting_with(&op, &effects)?;
        self.doc_changed();
        Ok(())
    }

    fn move_unsaved_location(
        &self,
        previous: &Option<String>,
        path: &str,
    ) -> Result<bool, CommitError> {
        {
            let inner = self.inner.lock();
            if !inner.writer.saves_nothing_before_a_setup() {
                return Ok(false);
            }
            let mut doc = inner.doc.lock();
            if doc.enabled || doc.folder != *previous {
                return Err(commits::no_longer_applies());
            }
            if s3_location_id(path).is_some()
                || previous.as_deref().and_then(s3_location_id).is_some()
            {
                self.save_s3_choice(path)
                    .map_err(|error| CommitError::Io(error.to_string()))?;
            }
            doc.folder = Some(path.to_owned());
        }
        self.forget_remote(previous.as_deref());
        if let Some(id) = previous.as_deref().and_then(s3_location_id) {
            self.discard_s3(id);
        }
        self.publish(None);
        Ok(true)
    }

    pub fn set_folder(&self, path: &str) {
        let _changing = self.location_change.lock();
        let current = {
            let doc = self.doc.lock();
            (!doc.enabled).then(|| doc.folder.clone()).flatten()
        };
        if current
            .as_deref()
            .is_some_and(|from| from != path && s3_location_id(from).is_some())
        {
            if let Err(problem) = self.move_location_from(current, path) {
                log::warn!("[sync] the new sync location couldn't be saved: {problem}");
            }
            return;
        }
        let mut previous = None;
        let changed = self.edit_doc(|doc, _| {
            if doc.enabled || doc.folder.as_deref() == Some(path) {
                return false;
            }
            previous = doc.folder.replace(path.to_owned());
            true
        });
        if changed {
            self.forget_remote(previous.as_deref());
        }
    }
}
