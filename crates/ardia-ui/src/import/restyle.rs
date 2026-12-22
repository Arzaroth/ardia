use gpui::{Context, Window};

use super::ImportWindowView;
use crate::sidebar::motion_clock;

impl ImportWindowView {
    pub(super) fn restyle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        crate::scale::sync(&self.state, cx);
        if self.look.refresh(&self.state, "", window.appearance()) {
            self.backdrop.aim(
                self.look.backdrop(crate::window::looks_active(window)),
                false,
                motion_clock::now(),
            );
        }
        self.backdrop.apply(window, motion_clock::now());
    }
}
