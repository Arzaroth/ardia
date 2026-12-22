use ardia_ui::site::PromptKeyHost;

use super::{AppCoordinator, EngineBackend};

impl PromptKeyHost for AppCoordinator {
    fn site_prompts_answer_keys(&self) -> bool {
        matches!(self.backend, EngineBackend::Windows | EngineBackend::Linux)
    }

    #[cfg(windows)]
    fn page_holds_keyboard(&self, window: gpui::AnyWindowHandle) -> bool {
        crate::page_keys::page_holds_keyboard(window)
    }
}
