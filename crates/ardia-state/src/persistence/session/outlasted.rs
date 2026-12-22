use super::{
    LoadOptions, RECOVERY_SESSION, SessionFiles, read_session, session_from_doc, upgraded,
    usable_session,
};
use crate::ids::ProfileId;
use crate::model::Millis;
use crate::persistence::{DataDir, Limits, PersistError, guard};
use crate::profiles::ProfileDataToDelete;
use std::sync::Arc;

const LOCKED: &str = "locked";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum SessionLock {
    #[default]
    None,
    HeldAtLaunch,
    ClearedWithAWholeSession(Option<DataUsed>),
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

pub(crate) type DataUsed = Arc<[(ProfileId, String)]>;

fn data_used(session: &[u8]) -> Option<DataUsed> {
    let value = guard::parse(session, Limits::SESSION).ok()?;
    let (doc, _) = upgraded(value).ok()?;
    let (data, _) = session_from_doc(doc, LoadOptions::default());
    let profiles = data.profiles.iter();
    let used = profiles.map(|(id, profile)| (id.clone(), profile.engine_profile()));
    Some(used.collect())
}

#[derive(Clone, Debug, Default)]
pub(crate) enum LeftAlone {
    #[default]
    No,
    Unread,
    Read(DataUsed),
}

pub(crate) struct DeletionsBeside {
    pub written: Millis,
    pub notes: Vec<ProfileDataToDelete>,
}

impl SessionFiles {
    pub(crate) fn left_alone(&self) -> LeftAlone {
        match &self.lock {
            SessionLock::None => LeftAlone::No,
            SessionLock::HeldAtLaunch | SessionLock::ClearedWithAWholeSession(None) => {
                LeftAlone::Unread
            }
            SessionLock::ClearedWithAWholeSession(Some(used)) => LeftAlone::Read(Arc::clone(used)),
        }
    }

    pub(crate) fn deletions_beside(&self) -> Option<DeletionsBeside> {
        if !self.keep_recovery_aside {
            return None;
        }
        let file = std::fs::metadata(self.dir.path(RECOVERY_SESSION).ok()?).ok()?;
        let written = file.modified().ok()?.duration_since(std::time::UNIX_EPOCH);
        let (mut doc, _, _) = read_session(&self.dir, RECOVERY_SESSION).ok()??;
        Some(DeletionsBeside {
            written: written.ok()?.as_millis() as Millis,
            notes: ProfileDataToDelete::rows(doc.shift_remove("profileDataToDelete")),
        })
    }

    pub(super) fn leaves_session_alone(&mut self) -> Result<bool, PersistError> {
        if self.lock == SessionLock::HeldAtLaunch {
            let whole = match self.dir.read(&self.target, Limits::SESSION.max_bytes) {
                Ok(Some(bytes)) => matches!(usable_session(&bytes), Ok(_) | Err("newer"))
                    .then(|| data_used(&bytes)),
                Ok(None) | Err(PersistError::Json(_)) => None,
                Err(problem) => return Err(problem),
            };
            self.lock = whole.map_or(SessionLock::None, SessionLock::ClearedWithAWholeSession);
        }
        Ok(self.lock != SessionLock::None)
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
