use std::path::Path;
use std::sync::Arc;

use ardia_engine::{BrowserEngine, EngineError};
use ardia_telemetry::Consent;
use serde_json::{Value, json};

use super::{
    CONTROL_KEY, ControlFailure, ControlStopKind, ControlWrites, ProgramControlBook, Queued,
};
use crate::coordinator::AppCoordinator;

const ENGINE_FOLDERS: [&str; 2] = ["Chromium", "User Data"];
const MAX_ENGINE_STATE_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Default)]
pub(super) struct Restore {
    wanted: bool,
    off_since_launch: bool,
    statuses_before: u64,
}

impl Restore {
    pub(super) fn committed(&mut self, on: bool, first: bool) {
        self.off_since_launch |= !on && !first;
    }
}

impl ControlWrites {
    fn ask_to_stop_unless_on(&mut self, consent: Option<Consent>) {
        if self.applied_on == Some(true) {
            return;
        }
        self.latest_request += 1;
        self.queue.push_back(Queued {
            request: self.latest_request,
            on: false,
            first: false,
            consent,
        });
    }
}

impl ProgramControlBook {
    fn want_restore(&mut self, updated: bool) -> bool {
        let restore = &mut self.writes.lock().restore;
        restore.wanted = updated || !restore.off_since_launch;
        restore.wanted
    }

    fn take_restore(&mut self) -> bool {
        let statuses_before = self.statuses_applied();
        let restore = &mut self.writes.lock().restore;
        restore.statuses_before = statuses_before;
        std::mem::take(&mut restore.wanted)
    }

    fn server_taken_since_asking(&self) -> bool {
        self.statuses_applied() > self.writes.lock().restore.statuses_before
            && matches!(
                self.failure(),
                Some(ControlFailure::Policy | ControlFailure::Stopped)
            )
    }
}

pub(crate) fn remote_debugging_on(data_dir: &Path) -> bool {
    ENGINE_FOLDERS.iter().any(|folder| {
        let path = data_dir.join(folder).join(crate::cli::ENGINE_STATE_FILE);
        crate::plugins::folders::read_regular_capped(&path, MAX_ENGINE_STATE_BYTES)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .is_some_and(|state| state["devtools"]["remote_debugging"]["user-enabled"] == true)
    })
}

fn refused_or_taken(status: &Value) -> bool {
    status
        .get("reason")
        .and_then(Value::as_str)
        .is_some_and(|reason| {
            matches!(
                ControlStopKind::of(reason),
                ControlStopKind::Policy | ControlStopKind::Stopped
            )
        })
}

impl AppCoordinator {
    pub(crate) fn restore_migrated_control(&self) -> Result<(), String> {
        self.restore_control(None)
    }

    pub(super) fn restore_control(&self, request: Option<u64>) -> Result<(), String> {
        if !self.program_control_on() {
            let writes = self.bridge.lock().program_control.writes();
            self.store()
                .dispatch_if(
                    ardia_state::Action::InferSettings {
                        patch: ardia_state::settings::SettingsPatch::new().set(CONTROL_KEY, true),
                    },
                    |state| {
                        !state.settings.cli_control
                            && !state.settings_meta.chosen_here(CONTROL_KEY)
                            && request.is_none_or(|id| writes.lock().latest_request == id)
                    },
                )
                .map_err(|problem| problem.to_string())?;
        }
        if self.program_control_on() {
            self.sync_control_server();
        } else {
            log::info!("Command Line: control is off. Turn on Command Line in Settings › Plugins.");
        }
        Ok(())
    }

    pub(crate) fn restore_control_after_failure(&self, updated: bool) {
        let wanted = self.bridge.lock().program_control.want_restore(updated);
        if wanted {
            self.sync_control_server();
        }
    }

    pub(super) fn ask_before_restoring(&self, engine: &Arc<dyn BrowserEngine>) {
        if !self.bridge.lock().program_control.take_restore() {
            return;
        }
        let state = self.store().snapshot();
        if state.settings.cli_control || state.settings_meta.chosen_here(CONTROL_KEY) {
            return;
        }
        let call = engine.call_service("ac_cli_control", "", &json!({ "on": true }).to_string());
        let weak = self.weak();
        self.spawn(async move {
            let answer = call.await;
            let Some(coordinator) = weak.upgrade() else {
                return;
            };
            match answer {
                Err(EngineError::Cancelled) => {}
                Ok(status) if refused_or_taken(&status) => {
                    log::info!("control: stays off, the engine refused it or gave its server away");
                }
                _ => coordinator.check_again_before_restoring(),
            }
        });
    }

    fn check_again_before_restoring(&self) {
        let checking = self
            .plugins_v3()
            .is_some_and(|manager| manager.finish_control_restore_in_background());
        if !checking {
            self.finish_control_restore(false);
        }
    }

    pub(crate) fn finish_control_restore(&self, approved: bool) {
        let taken = self
            .bridge
            .lock()
            .program_control
            .server_taken_since_asking();
        if !approved || taken {
            log::info!(
                "Command Line: control stays off, something changed while the engine answered"
            );
        } else if let Err(problem) = self.restore_migrated_control() {
            log::warn!("Command Line: couldn't restore control: {problem}");
        }
        let consent = ardia_telemetry::counts::consent_in_scope();
        let writes = self.bridge.lock().program_control.writes();
        writes.lock().ask_to_stop_unless_on(consent);
        self.sync_control_server();
    }
}
