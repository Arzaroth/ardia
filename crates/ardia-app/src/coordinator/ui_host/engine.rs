use crate::coordinator::{AppCoordinator, PAGE_DRAW_STATE_SCRIPT};
use ardia_state::TabId;

impl AppCoordinator {
    pub(super) fn read_page_draw_state(
        &self,
        tab_id: TabId,
    ) -> futures::channel::oneshot::Receiver<Option<ardia_ui::host::PageDrawState>> {
        let (tx, rx) = futures::channel::oneshot::channel();
        let reply = self.evaluate_page(&tab_id, PAGE_DRAW_STATE_SCRIPT);
        self.spawn(async move {
            let drawn = reply.await.and_then(|value| {
                let list = value.as_array()?;
                Some(ardia_ui::host::PageDrawState {
                    width: list.first()?.as_f64()?,
                    height: list.get(1)?.as_f64()?,
                    full_screen: list.get(2)?.as_bool()?,
                })
            });
            let _ = tx.send(drawn);
        });
        rx
    }

    pub(super) fn run_page_engine_command(&self, command: ardia_ui::host::PageEngineCommand) {
        use ardia_ui::host::PageEngineCommand;
        match command {
            PageEngineCommand::OpenIn { tab, engine } => {
                self.open_page_in_engine(&tab, engine, Some(Some(engine)), true);
            }
            PageEngineCommand::Toggle(tab) => self.toggle_engine_of(&tab),
            PageEngineCommand::Reset(tab) => {
                let state = self.store.snapshot();
                let url = state
                    .tab(tab.as_str())
                    .map(|tab| ardia_state::engines::current_url(tab).to_owned())
                    .unwrap_or_default();
                let engine = ardia_state::engines::recommended_engine_for(&state.settings, &url);
                self.open_page_in_engine(&tab, engine, Some(None), true);
            }
            PageEngineCommand::SetMode(mode) => self.change_engine_mode(mode),
        }
    }

    pub(super) fn available_engine_controls(&self) -> ardia_ui::settings::rows::EngineControls {
        use crate::media::AppliedSwitch;
        let bridge = self.bridge.lock();
        ardia_ui::settings::rows::EngineControls {
            pip_close_unavailable: bridge.media.pip_close == AppliedSwitch::Unsupported,
            wheel_zoom_unavailable: bridge.media.wheel_zoom == AppliedSwitch::Unsupported,
        }
    }
}
