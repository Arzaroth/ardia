use super::{EngineEvent, TERMINATE_COMMANDS};

impl EngineEvent {
    pub(super) fn touches_prompts(&self) -> bool {
        use EngineEvent::*;
        matches!(
            self,
            PermissionRequested { .. }
                | PermissionDismissed { .. }
                | ExtensionInstallPrompt { .. }
                | ExtensionInstallDismissed { .. }
                | ExternalAppRequest { .. }
                | DeviceChooser { .. }
                | CastDialog { .. }
                | ConfirmCloseWithDownloads { .. }
                | TabOffered { .. }
                | DocumentCommitted { .. }
                | TabWillClose { .. }
                | WindowClosed { .. }
                | QuitCancelled
                | WillShutDown
        ) || matches!(self, MenuCommand { command, .. } if TERMINATE_COMMANDS.contains(&command.as_str()))
    }
}
