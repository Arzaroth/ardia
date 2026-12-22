use ardia_engine::{BrowserEngine, EngineBackend, EngineError, GlobalCommand};
use ardia_state::BrowserState;

use crate::coordinator::AppCoordinator;

impl AppCoordinator {
    pub(crate) fn apply_notification_block(
        &self,
        state: &BrowserState,
        engine: &dyn BrowserEngine,
    ) {
        if !matches!(
            engine.backend(),
            EngineBackend::Linux | EngineBackend::Windows
        ) {
            return;
        }
        let enabled = state.settings.block_notification_requests;
        if self.bridge.lock().notification_block_applied == Some(enabled) {
            return;
        }
        match engine.global(GlobalCommand::SetBlockNotificationRequests { enabled }) {
            Ok(()) | Err(EngineError::Unsupported(_) | EngineError::Service { .. }) => {
                self.bridge.lock().notification_block_applied = Some(enabled);
            }
            Err(problem) => {
                log::debug!("the engine didn't take the notification setting: {problem}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ardia_engine::MockBrowserEngine;
    use ardia_engine::mock::MockCall;
    use ardia_state::Action;

    use super::*;

    fn settings_sent(backend: EngineBackend) -> Vec<bool> {
        let store = Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("notification-block"),
        ));
        let engine = Arc::new(MockBrowserEngine::started().reporting(backend));
        let shared: Arc<dyn BrowserEngine> = engine.clone();
        let app = AppCoordinator::new(store, shared, crate::CoordinatorConfig::default());
        app.set_waker(|| {});
        app.start();
        let settle = || {
            for _ in 0..12 {
                app.poll_parked();
                if app.pump().rounds == 0 && app.poll_parked() == 0 {
                    break;
                }
            }
        };
        settle();
        for (key, on) in [
            ("blockNotificationRequests", true),
            ("autoPictureInPicture", false),
            ("blockNotificationRequests", false),
        ] {
            app.dispatch_action(Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new().set(key, on),
                from_sync: false,
            })
            .expect("settings");
            settle();
        }
        engine
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                MockCall::Global(GlobalCommand::SetBlockNotificationRequests { enabled }) => {
                    Some(enabled)
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn linux_and_windows_engines_hear_the_notification_setting_once_per_change() {
        for backend in [EngineBackend::Linux, EngineBackend::Windows] {
            assert_eq!(settings_sent(backend), [false, true, false], "{backend:?}");
        }
    }

    #[test]
    fn the_mac_engine_is_left_to_the_apps_own_answer() {
        assert!(settings_sent(EngineBackend::Mac).is_empty());
    }
}
