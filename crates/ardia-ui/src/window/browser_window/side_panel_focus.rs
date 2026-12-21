use ardia_engine::NativeViewHandle;
use ardia_state::{TabId, WindowId};
use gpui::{Context, FocusHandle, Window};

use super::BrowserWindowView;
use crate::host::UiHost;
use crate::popovers::side_panel::{PANEL_SLOT, Shown, SidePanelView};

#[derive(Default)]
pub(crate) struct PanelKeys {
    keyed: Option<(NativeViewHandle, FocusHandle)>,
    seen_open: u64,
    pending_open: Option<bool>,
    was_present: bool,
}

impl BrowserWindowView {
    pub(super) fn hand_keys_to_side_panel(
        &mut self,
        panel: Option<&SidePanelView>,
        motion: &Shown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = panel.filter(|_| motion.current);
        let keys_state = &mut self.popup_keys.panel;
        if let Some(opened) = current.map(|panel| panel.opened)
            && opened != keys_state.seen_open
        {
            keys_state.seen_open = opened;
            keys_state.pending_open = Some(!keys_state.was_present);
        }
        keys_state.was_present = motion.panel.is_some();
        let slot = TabId::new(PANEL_SLOT);
        let Some(view) = current
            .filter(|_| !motion.moving)
            .and_then(|panel| panel.view)
            .filter(|view| self.popup_natives.shows_page(&slot, Some(*view)))
        else {
            if let Some((_, keys)) = self.popup_keys.panel.keyed.take()
                && self.keys_left_with_closed_popup(&keys, window, cx)
            {
                self.refocus_page(window, cx);
            }
            return;
        };
        if self
            .popup_keys
            .panel
            .keyed
            .as_ref()
            .is_some_and(|(keyed, _)| *keyed == view)
            && self.popup_keys.panel.pending_open.is_none()
        {
            return;
        }
        let Some(keys) = self.popup_natives.focus_handle(&slot, cx) else {
            return;
        };
        let opened_fresh = self.popup_keys.panel.pending_open.take() == Some(true);
        let keyboard_in_panel = self
            .popup_keys
            .panel
            .keyed
            .replace((view, keys.clone()))
            .is_some_and(|(_, replaced)| replaced.is_focused(window))
            || keys.is_focused(window);
        if !window.is_window_active() {
            ardia_telemetry::counts::count("extension_side_panel_focus_left_inactive");
        } else if self.menu_or_prompt_holds_keys() {
            ardia_telemetry::counts::count("extension_side_panel_focus_left_with_owner");
        } else if keyboard_in_panel || (opened_fresh && self.chrome_free_for_page(window, cx)) {
            window.focus(&keys, cx);
            ardia_telemetry::counts::count("extension_side_panels_focused");
            self.focus_engine_extension_view(view, keys, window, cx, side_panel_still_shows);
        } else {
            ardia_telemetry::counts::count("extension_side_panel_focus_left_with_owner");
        }
    }
}

fn side_panel_still_shows(host: &dyn UiHost, owner: &WindowId, view: NativeViewHandle) -> bool {
    host.side_panel(owner)
        .is_some_and(|panel| panel.view == Some(view))
}
