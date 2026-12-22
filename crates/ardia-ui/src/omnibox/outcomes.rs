use super::{CommandPanel, Outcome, labels};

impl CommandPanel {
    pub(crate) fn held_by_paste(&self, cx: &gpui::App) -> bool {
        self.input.read(cx).waits_for_paste()
    }

    pub fn remove_selected(&self) -> Outcome {
        match labels::removable_url(self.chosen()) {
            Some(url) => Outcome::Remove(url.to_owned()),
            None => Outcome::Stay,
        }
    }

    pub fn remove_at(&self, index: usize) -> Outcome {
        match labels::removable_url(self.result.items.get(index)) {
            Some(url) => Outcome::Remove(url.to_owned()),
            None => Outcome::Stay,
        }
    }
}
