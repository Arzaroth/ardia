use super::*;

impl DesktopShared {
    pub(super) fn dialog_parent(&self, asked_from: Option<&Value>) -> Option<Value> {
        let window = match asked_from {
            Some(window) => window.as_str()?.parse::<u64>().ok()?,
            None => {
                let policy = self.policy.read().clone();
                policy.dialog_parent()?
            }
        };
        let toplevel =
            resolve_wayland_shell(window).map(|shell| (shell.toplevel as usize as u64).to_string());
        Some(json!({ "window": window.to_string(), "toplevel": toplevel }))
    }
}

impl<T: DesktopTransport> DesktopEngine<T> {
    pub(super) fn app_window_closed_now(&self, native: u64) {
        if self.on_owner().is_err() || self.transport.backend() != EngineBackend::Linux {
            return;
        }
        let hosts_pages = self
            .shared
            .state
            .lock()
            .windows
            .values()
            .any(|window| window.attached && window.native == native);
        if !hosts_pages {
            self.transport.detach_surface(native);
        }
    }
}
