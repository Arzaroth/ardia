use ardia_engine::EngineTabId;
use ardia_state::TabId;
use ardia_ui::host_data::HostTopics;
use ardia_ui::site::{PromptKeyHost, TabFromPage};

use super::{AppCoordinator, EngineBackend};

impl PromptKeyHost for AppCoordinator {
    fn site_prompts_answer_keys(&self) -> bool {
        matches!(self.backend, EngineBackend::Windows | EngineBackend::Linux)
    }

    #[cfg(windows)]
    fn page_holds_keyboard(&self, window: gpui::AnyWindowHandle) -> bool {
        crate::page_keys::page_holds_keyboard(window)
    }

    fn tab_from_page(&self, tab: &TabId) -> Option<TabFromPage> {
        self.bridge.lock().prompts.tab_from_page(tab)
    }
}

impl AppCoordinator {
    pub(crate) fn tab_left_page(&self, engine_tab: EngineTabId, back: bool) {
        let Some(tab) = self.state_tab(engine_tab) else {
            return;
        };
        self.bridge.lock().prompts.note_tab_from_page(&tab, back);
        self.signal.emit(HostTopics::SITE);
    }
}
