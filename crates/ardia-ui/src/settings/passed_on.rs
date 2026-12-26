use ardia_state::WindowId;
use ardia_state::actions::Action;
use ardia_state::windows::WindowKind;
use gpui::Context;

use super::SettingsWindowView;
use crate::host::SETTINGS_WINDOW_ID;
use crate::window::WindowRegistry;
use crate::window::command_home::{id_opens_its_own_window, id_runs_without_a_window};

impl SettingsWindowView {
    pub(super) fn pass_on(&self, id: &str, cx: &mut Context<Self>) {
        let main = self.state.main_window_for(None).cloned();
        if let Some(handle) = main.and_then(|main| WindowRegistry::get(&main, cx)) {
            let _ = handle.update(cx, |view, window, cx| {
                view.run_command(id, window, cx);
                if !id_opens_its_own_window(id) {
                    window.activate_window();
                }
            });
        } else if id == "newWindow" || id == "newTab" {
            self.host.dispatch(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            });
        } else if id_runs_without_a_window(id) {
            self.host
                .run_app_command(WindowId::new(SETTINGS_WINDOW_ID), id);
        }
    }
}
