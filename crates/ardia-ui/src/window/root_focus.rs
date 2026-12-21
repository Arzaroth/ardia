use gpui::{App, FocusHandle, Window};

pub(crate) fn start(root: &FocusHandle, window: &mut Window, cx: &mut App) {
    window.set_dispatch_fallback(root);
    window.focus(root, cx);
}
