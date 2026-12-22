use super::SessionFiles;
use crate::model::Millis;
use crate::persistence::{DataDir, PersistError};

impl SessionFiles {
    pub fn holds(&self, json: &str) -> bool {
        !self.keep_aside
            && !self.target_unusable
            && !self.recovery_present
            && self.premigration.is_none()
            && !self.dir.fence().is_closed()
            && self.written.holds(json.as_bytes())
    }

    pub fn write_session(&mut self, json: &str, now: Millis) -> Result<bool, PersistError> {
        if self.holds(json) {
            return Ok(false);
        }
        self.written.forget();
        if self.leaves_session_alone()? {
            let keep_aside = |dir: &DataDir, name: &str, at| dir.keep_aside(name, at);
            return self.save_to_recovery(json, now, keep_aside).map(|()| true);
        }
        self.write_session_with(
            json,
            now,
            |dir, target, at| dir.keep_aside(target, at),
            |dir, target, bytes| dir.write_atomic(target, bytes),
        )
        .map(|()| true)
    }
}
