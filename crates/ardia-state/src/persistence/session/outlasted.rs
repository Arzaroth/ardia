use super::{LoadReport, RECOVERY_SESSION, SessionFiles, SessionSource, usable_session};
use crate::model::Millis;
use crate::persistence::{DataDir, Limits, PersistError};

const LOCKED: &str = "locked";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum SessionLock {
    #[default]
    None,
    HeldAtLaunch,
    ClearedWithAWholeSession,
}

impl SessionLock {
    pub(super) fn at_launch(problem: &str) -> Self {
        if problem == LOCKED {
            SessionLock::HeldAtLaunch
        } else {
            SessionLock::None
        }
    }
}

pub(super) fn read_problem(dir: &DataDir, problem: &PersistError) -> &'static str {
    match problem {
        PersistError::Json(problem) => problem.code(),
        problem if dir.is_locked(problem) => LOCKED,
        _ => "unreadable",
    }
}

impl LoadReport {
    pub(crate) fn opened_another_file(&self) -> bool {
        self.problem.is_some() || matches!(self.source, SessionSource::Backup { .. })
    }
}

impl SessionFiles {
    pub(crate) fn saves_beside_the_session(&self) -> bool {
        self.lock == SessionLock::ClearedWithAWholeSession
    }

    pub(super) fn leaves_session_alone(&mut self) -> Result<bool, PersistError> {
        if self.lock == SessionLock::HeldAtLaunch {
            let whole = match self.dir.read(&self.target, Limits::SESSION.max_bytes) {
                Ok(Some(bytes)) => matches!(usable_session(&bytes), Ok(_) | Err("newer")),
                Ok(None) | Err(PersistError::Json(_)) => false,
                Err(problem) => return Err(problem),
            };
            self.lock = if whole {
                SessionLock::ClearedWithAWholeSession
            } else {
                SessionLock::None
            };
        }
        Ok(self.lock == SessionLock::ClearedWithAWholeSession)
    }

    pub(super) fn save_to_recovery<F>(
        &mut self,
        json: &str,
        now: Millis,
        keep_aside: F,
    ) -> Result<(), PersistError>
    where
        F: Fn(&DataDir, &str, Millis) -> Result<Option<String>, PersistError>,
    {
        if self.keep_recovery_aside {
            keep_aside(&self.dir, RECOVERY_SESSION, now)?;
            self.keep_recovery_aside = false;
        }
        self.dir.write_atomic(RECOVERY_SESSION, json.as_bytes())?;
        self.recovery_present = true;
        Ok(())
    }
}
