#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum KeyboardHolder {
    #[default]
    Ardia,
    Page,
}

#[derive(Default)]
pub(super) struct Keyboard {
    pub(super) holder: KeyboardHolder,
    answers_site_prompts: bool,
    from_page: Option<crate::site::TabFromPage>,
}

impl crate::site::PromptKeyHost for super::MockUiHost {
    fn site_prompts_answer_keys(&self) -> bool {
        self.recorded.lock().keyboard.answers_site_prompts
    }

    fn page_holds_keyboard(&self, _: gpui::AnyWindowHandle) -> bool {
        self.recorded.lock().keyboard.holder == KeyboardHolder::Page
    }

    fn tab_from_page(&self, _: &ardia_state::TabId) -> Option<crate::site::TabFromPage> {
        self.recorded.lock().keyboard.from_page
    }
}

#[cfg(test)]
impl super::MockUiHost {
    pub(crate) fn page_has_keyboard(&self) -> bool {
        self.recorded.lock().keyboard.holder == KeyboardHolder::Page
    }

    pub(crate) fn answer_site_prompts_with_keys(&self) {
        self.recorded.lock().keyboard.answers_site_prompts = true;
    }

    pub(crate) fn tab_leaves_page(&self, back: bool) {
        let keyboard = &mut self.recorded.lock().keyboard;
        let count = keyboard.from_page.map_or(1, |last| last.count + 1);
        keyboard.from_page = Some(crate::site::TabFromPage { count, back });
    }

    pub(crate) fn give_keyboard_to(&self, holder: KeyboardHolder) {
        self.recorded.lock().keyboard.holder = holder;
    }
}
