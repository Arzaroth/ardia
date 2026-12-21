use super::{LocalBrowsing, SyncEngine, SyncJournal};
use crate::relay::RelayRefusal;
use crate::{ChainStatus, FolderError, LocalFile, SyncError};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Lifecycle {
    Active,
    Retired,
    Stopped,
}

impl SyncEngine {
    pub(super) fn leave_pending(&self) -> bool {
        self.companion
            .state()
            .is_some_and(|state| state.relay_leave_pending)
    }

    fn prepare_leave(&mut self, refusal: Option<RelayRefusal>) -> Result<(), SyncError> {
        let state = self.companion.state().ok_or(SyncError::StateUnavailable)?;
        if refusal.is_none()
            && (state.has_pending_edits() || !self.journal.borrow().entries.is_empty())
        {
            return Err(SyncError::Sync("Changes are still waiting to send.".into()));
        }
        let (saved, _) = self.with_host(|companion, host, _| {
            let Some(state) = companion.loaded.as_mut() else {
                return false;
            };
            state.relay_leave_pending = true;
            if companion.save(true, host) {
                return true;
            }
            if let Some(state) = companion.loaded.as_mut() {
                state.relay_leave_pending = false;
            }
            false
        });
        if saved {
            Ok(())
        } else {
            Err(SyncError::CouldNotSave)
        }
    }

    pub fn stop(
        &mut self,
        local: &LocalBrowsing,
        deadline: Option<Instant>,
    ) -> Result<bool, SyncError> {
        self.stop_with_drain(local, deadline, |_| Ok(true))
    }

    pub fn stop_with_drain<E: From<SyncError>>(
        &mut self,
        local: &LocalBrowsing,
        deadline: Option<Instant>,
        mut drain: impl FnMut(&mut Self) -> Result<bool, E>,
    ) -> Result<bool, E> {
        if self.lifecycle == Lifecycle::Stopped {
            return Ok(true);
        }
        self.check_live()?;
        self.load_for_stop()?;
        let relay = self.folder.relay().is_some();
        if !self.leave_pending() {
            if relay {
                drain(self)?;
            }
            let outcome = match self.cycle(local, true, deadline) {
                Err(SyncError::Cancelled) => {
                    if !relay {
                        self.retire();
                    }
                    return Ok(false);
                }
                Err(SyncError::Folder(FolderError::Relay(reason))) if relay => {
                    if self.cancel.is_cancelled() {
                        return Ok(false);
                    }
                    return self.finish_stop(Some(reason)).map_err(E::from);
                }
                other => other?,
            };
            if relay {
                if outcome.status != ChainStatus::Ok
                    || outcome.pending != 0
                    || self.cancel.is_cancelled()
                    || !drain(self)?
                {
                    return Ok(false);
                }
            } else {
                if outcome.status == ChainStatus::Unavailable {
                    self.retire();
                    return Ok(false);
                }
                if self
                    .companion
                    .state()
                    .is_some_and(|state| state.pending_history().next().is_some())
                {
                    return Err(SyncError::Sync("history is still waiting to send".into()).into());
                }
            }
        }
        self.finish_stop(None).map_err(E::from)
    }

    fn finish_stop(&mut self, refusal: Option<RelayRefusal>) -> Result<bool, SyncError> {
        if self.folder.relay().is_some() && !self.leave_pending() {
            self.prepare_leave(refusal)?;
        }
        if self.leave_pending() {
            let folder = self.folder.relay().ok_or(SyncError::StateUnavailable)?;
            if refusal != Some(RelayRefusal::Revoked) {
                folder.leave()?;
            }
            self.retire();
        } else {
            self.forget();
        }
        self.lifecycle = Lifecycle::Stopped;
        Ok(true)
    }

    pub fn forget(&mut self) {
        self.retire();
        for file in [
            LocalFile::State,
            LocalFile::Journal,
            LocalFile::Snapshot,
            LocalFile::Fresh,
        ] {
            self.store.remove(file).ok();
        }
        *self.journal.borrow_mut() = SyncJournal::default();
    }

    pub fn set_aside(&mut self, reason: &str) {
        self.retire();
        self.set_aside_files(reason, true, true);
    }

    pub fn retire(&mut self) {
        if self.lifecycle != Lifecycle::Active {
            return;
        }
        self.lifecycle = Lifecycle::Retired;
        self.cancel.cancel();
        self.companion.unload();
        self.loaded = false;
        self.release();
    }
}
