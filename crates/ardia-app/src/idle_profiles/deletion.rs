use ardia_engine::EngineProfileId;
use ardia_state::windows::ToastKind;
use futures::future::Either;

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
        let deletion = match engine_profile {
            Some(profile) => Either::Left(engine.delete_profile(profile)),
            None => {
                let args = serde_json::json!({ "folder": folder }).to_string();
                let reply = engine.call_service("ac_profile_data_delete", "", &args);
                Either::Right(async move {
                    reply
                        .await
                        .map(|answer| answer["deleted"].as_bool() == Some(true))
                })
            }
        };
        let me = self.weak();
        let consent = crate::counted::token();
        self.spawn(async move {
            let result = deletion.await;
            let removed = matches!(result, Ok(true));
            ardia_telemetry::counts::add_for(
                consent.as_ref(),
                if removed {
                    "profile_data_removed"
                } else {
                    "profile_data_left"
                },
                1,
            );
            if let Err(problem) = result {
                log::warn!("the engine kept a deleted profile's data: {problem}");
            }
            if !removed && let Some(me) = me.upgrade() {
                me.notify(
                    ToastKind::Error,
                    format!("Some data of “{name}” is still on this computer"),
                );
            }
        });
        if let Some(profile) = engine_profile {
            self.release_hidden_of_profile(profile);
        }
    }
}
