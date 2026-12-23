use super::*;
use crate::ids::ProfileId;
use crate::persistence::session::outlasted::DeletionsBeside;
use crate::profiles::ProfileDataToDelete;

impl BrowserState {
    fn delete_noting(
        &self,
        note: ProfileDataToDelete,
        now: Millis,
        ids: &IdGen,
    ) -> Result<(BrowserState, Outcome), ActionError> {
        let profile = note.profile.clone();
        let (mut next, done) = self.reduce(Action::DeleteProfile { profile }, now, ids)?;
        let before = self.persisted.data_to_delete.clone();
        Arc::make_mut(&mut next.persisted).data_to_delete = before;
        next.note_deletion(note);
        Ok((next, done))
    }

    pub(super) fn with_deletions_beside(
        mut self,
        beside: DeletionsBeside,
        now: Millis,
        ids: &IdGen,
    ) -> (BrowserState, Dirty) {
        let mut dirty = Dirty::default();
        for saved in beside.notes {
            let known = self.profiles.get(&saved.profile);
            let Some(mut note) = known
                .filter(|profile| profile.created_at <= beside.written)
                .and_then(|_| self.data_to_delete_with(&saved.profile))
            else {
                continue;
            };
            if note.is_same_deletion(&saved) {
                note.whole_folder &= saved.whole_folder;
            }
            self.note_deletion(saved);
            if let Ok((next, done)) = self.delete_noting(note, now, ids) {
                self = next;
                dirty = dirty.union(Dirty::of(&done.changes));
            }
        }
        (self, dirty)
    }
}

impl BrowserStore {
    pub fn data_in_the_session_left_alone(&self, except: &ProfileId) -> Option<Vec<String>> {
        match &*self.shared.session_left_alone.lock() {
            LeftAlone::No => Some(Vec::new()),
            LeftAlone::Unread => None,
            LeftAlone::Read(used) => {
                let others = used.iter().filter(|(profile, _)| profile != except);
                Some(others.map(|(_, data)| data.clone()).collect())
            }
        }
    }

    pub(crate) fn keeps_finished_deletions(&self) -> bool {
        !matches!(*self.shared.session_left_alone.lock(), LeftAlone::No)
    }

    pub fn delete_profile_noting(&self, note: ProfileDataToDelete) -> Result<Outcome, ActionError> {
        let now = (self.clock)();
        self.commit_if(|_| true, |state, ids| state.delete_noting(note, now, ids))
            .map(Option::unwrap_or_default)
    }
}
