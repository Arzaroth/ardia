use super::*;
use crate::store::BrowserStore;

impl Tx<'_> {
    pub(super) fn note_data_to_delete(&mut self, id: &ProfileId, data: &str, unshared: bool) {
        let profile = self.s.profiles.get(id);
        let left = profile.map(|profile| profile.data_to_delete(data.to_owned()));
        let notes = &mut Arc::make_mut(&mut self.s.persisted).data_to_delete;
        notes.retain(|left| left.profile != *id);
        notes.extend(left.filter(|left| unshared || !left.containers.is_empty()));
    }

    fn data_deleted(&mut self, id: &ProfileId) {
        let notes = &self.s.persisted.data_to_delete;
        if notes.iter().any(|left| left.profile == *id) {
            let persisted = Arc::make_mut(&mut self.s.persisted);
            persisted.data_to_delete.retain_mut(|left| {
                let done = left.profile == *id;
                if done {
                    left.containers.clear();
                    left.chromium_done = true;
                }
                !done || !left.extra.is_empty()
            });
            self.out.changes.note(Topics::PROFILES, false);
        }
    }
}

impl BrowserStore {
    pub fn profile_data_deleted(&self, profile: &ProfileId) -> Result<(), ActionError> {
        self.dispatch_batch_with(|tx| {
            tx.data_deleted(profile);
            Ok(())
        })
        .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use crate::ids::IdGen;
    use crate::persistence::session::{LoadOptions, session_from_doc};
    use crate::{BrowserState, BrowserStore, ContainerId, ProfileId, actions::Action};
    use serde_json::{Value, json};

    fn reloaded(store: &BrowserStore) -> BrowserState {
        let state = store.snapshot();
        let saved: Value = serde_json::from_str(&state.session_json()).unwrap();
        assert_eq!(saved, state.to_session_value());
        let Value::Object(saved) = saved else {
            panic!("a session is an object");
        };
        let (data, dropped) = session_from_doc(saved, LoadOptions::default());
        assert_eq!(dropped, 0);
        BrowserState::from_session(data, 0)
    }

    #[test]
    fn a_deleted_profile_is_noted_with_its_containers_until_its_data_is_gone() {
        let store = BrowserStore::in_memory(BrowserState::default(), IdGen::new(1));
        let [work, side, bank] = ["work", "side", "bank"].map(ProfileId::new);
        for id in [&ProfileId::default_profile(), &work, &side, &bank] {
            let _ = store.dispatch(Action::CreateProfileAs {
                id: id.clone(),
                name: id.to_string(),
                color: None,
                icon: None,
            });
        }
        let share = |profile: &ProfileId| {
            store
                .dispatch(Action::ShareProfileData {
                    profile: profile.clone(),
                    with: work.clone(),
                })
                .unwrap();
        };
        let delete = |profile: &ProfileId| {
            store
                .dispatch(Action::DeleteProfile {
                    profile: profile.clone(),
                })
                .unwrap();
        };
        let containers = |profile: &ProfileId| -> Vec<ContainerId> {
            let state = store.snapshot();
            let own = state.profiles[profile].containers.iter();
            own.map(|container| container.id.clone()).collect()
        };
        for container in containers(&side) {
            store
                .dispatch(Action::DeleteContainer {
                    profile: side.clone(),
                    container,
                })
                .unwrap();
        }
        share(&side);
        delete(&side);
        assert!(reloaded(&store).persisted.data_to_delete.is_empty());

        let (of_bank, of_work) = (containers(&bank), containers(&work));
        assert!(!of_bank.is_empty() && !of_work.is_empty());
        share(&bank);
        delete(&bank);
        delete(&work);
        let notes = reloaded(&store).persisted.data_to_delete.clone();
        assert_eq!(notes, store.snapshot().persisted.data_to_delete);
        let noted: Vec<_> = notes
            .iter()
            .map(|left| (&left.profile, left.data.as_str(), left.containers.clone()))
            .collect();
        assert_eq!(noted, [(&bank, "work", of_bank), (&work, "work", of_work)]);

        store.profile_data_deleted(&bank).unwrap();
        store.profile_data_deleted(&bank).unwrap();
        assert_eq!(reloaded(&store).persisted.data_to_delete, notes[1..]);
    }

    #[test]
    fn a_part_only_a_newer_build_knows_stays_in_the_note_when_this_builds_part_is_done() {
        let store = BrowserStore::in_memory(BrowserState::default(), IdGen::new(1));
        let state = store.snapshot();
        let ids = ["known", "newer"].map(ProfileId::new);
        let mut saved = state.to_session_value();
        saved["profileDataToDelete"] = json!([
            { "profile": "known", "data": "known", "name": "Known", "containers": ["known-work"] },
            {
                "profile": "newer", "data": "newer", "name": "Newer", "containers": ["newer-work"],
                "webkit": { "trying": "9.9 on 99" }
            }
        ]);
        let Value::Object(doc) = saved.clone() else {
            panic!("a session is an object");
        };
        let (data, dropped) = session_from_doc(doc, LoadOptions::default());
        assert_eq!(dropped, 0);
        let store = BrowserStore::in_memory(BrowserState::from_session(data, 0), IdGen::new(1));
        let notes = || reloaded(&store).to_session_value()["profileDataToDelete"].clone();
        assert_eq!(notes(), saved["profileDataToDelete"]);

        for id in &ids {
            store.profile_data_deleted(id).unwrap();
        }
        let mut left = saved["profileDataToDelete"][1].clone();
        left["containers"] = json!([]);
        left["chromiumDone"] = json!(true);
        assert_eq!(notes(), json!([left]));
    }
}
