use gpui::{Context, Window};

use super::OnboardingWindowView;

impl OnboardingWindowView {
    pub(super) fn refresh_look(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.look.refresh(&self.state, "", window.appearance()) {
            self.restyle_setup_code(cx);
            self.backdrop.aim(
                self.look.backdrop(crate::window::looks_active(window)),
                true,
                crate::sidebar::motion_clock::now(),
            );
        }
    }
}
