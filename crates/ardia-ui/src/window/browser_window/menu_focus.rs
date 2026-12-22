use ardia_state::windows::CommandBarPlacementState;
use gpui::{App, Context, FocusHandle, Subscription, WeakFocusHandle, Window};

use super::BrowserWindowView;
use crate::popovers::context_menu;

impl BrowserWindowView {
    pub(super) fn page_follows_root_focus(
        root: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.on_focus(root, window, |_, window, cx| {
            cx.defer_in(window, |this, window, cx| {
                this.return_focus_to_page(window, cx)
            })
        })
    }

    pub(super) fn root_takes_focus_left_on_nothing(
        root: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.on_focus_out(root, window, |_, event, window, cx| {
            cx.defer_in(window, move |_, window, cx| {
                cx.defer_in(window, move |this, window, cx| {
                    this.take_focus_left_on_nothing(&event.blurred, window, cx);
                });
            });
        })
    }

    fn take_focus_left_on_nothing(
        &mut self,
        blurred: &WeakFocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let left_on_nothing = window
            .focused(cx)
            .is_none_or(|focus| *blurred == focus && !focus.is_rendered(window));
        if left_on_nothing {
            window.focus(&self.focus, cx);
        }
    }

    pub(super) fn take_menu_focus_target(&self, window: &Window, cx: &App) -> Option<FocusHandle> {
        let (menu, back) = context_menu::take_focus_back(self.gpui_window)?;
        context_menu::gives_focus_back(&menu, window.focused(cx).as_ref(), window)
            .then(|| back.unwrap_or_else(|| self.focus.clone()))
    }

    pub(super) fn restore_menu_focus(&self, window: &mut Window, cx: &mut App) {
        if let Some(target) = self.take_menu_focus_target(window, cx) {
            window.focus(&target, cx);
        }
    }

    pub(super) fn focus_pane_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if context_menu::take_focus_back(self.gpui_window).is_some() {
            self.refocus_page(window, cx);
        }
    }

    pub(super) fn edit_pane_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        context_menu::forget_focus_back(self.gpui_window);
        let placement = CommandBarPlacementState::Centred;
        self.open_panel_placed(false, None, Some(placement), window, cx);
    }
}
