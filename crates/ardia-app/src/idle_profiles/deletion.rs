use ardia_engine::EngineProfileId;
use ardia_state::windows::ToastKind;

use super::same_folder;
use crate::coordinator::AppCoordinator;

impl AppCoordinator {
    pub(crate) fn delete_engine_profile(
        &self,
        engine_profile: Option<EngineProfileId>,
        folder: &str,
        name: String,
    ) {
        if let Some(profile) = engine_profile {
            self.bridge
                .lock()
                .lifecycle
                .profiles
                .orphaned
                .retain(|_, current| *current != profile);
            self.close_blocker_for_profile(profile);
        }
        let Some(engine) = self.engine() else {
            return;
        };
        let recorded = engine_profile
            .and_then(|profile| engine.profile_info(profile).ok())
            .and_then(|info| {
                let name = std::path::Path::new(&info.path).file_name()?.to_str()?;
                same_folder(name, folder, Some(engine.as_ref())).then(|| name.to_owned())
            });
        let folder = recorded.as_deref().unwrap_or(folder);
        let args = serde_json::json!({ "folder": folder }).to_string();
        let reply = engine.call_service("ac_profile_data_delete", "", &args);
        let me = self.weak();
        let consent = crate::counted::token();
        self.spawn(async move {
            let left = match reply.await {
                Ok(answer) if answer["deleted"] == true => None,
                Ok(_) => Some((
                    ToastKind::Info,
                    format!("Some data of “{name}” will be deleted when you restart Ardia"),
                )),
                Err(problem) => {
                    log::warn!("the engine kept a deleted profile's data: {problem}");
                    Some((
                        ToastKind::Error,
                        format!(
                            "Ardia couldn't delete the data of “{name}”. It's still on this computer"
                        ),
                    ))
                }
            };
            ardia_telemetry::counts::add_for(
                consent.as_ref(),
                if left.is_none() {
                    "profile_data_removed"
                } else {
                    "profile_data_left"
                },
                1,
            );
            if let Some((kind, message)) = left
                && let Some(me) = me.upgrade()
            {
                me.notify(kind, message);
            }
        });
        if let Some(profile) = engine_profile {
            self.release_hidden_of_profile(profile);
        }
    }
}
