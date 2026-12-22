mod fresh_ids;

use accesskit::{ActionHandler, ActionRequest, ActivationHandler, DeactivationHandler, TreeUpdate};
use fresh_ids::FreshIds;
use gpui::A11yCallbacks;
use parking_lot::Mutex;
use std::sync::Arc;

pub(crate) struct Adapter {
    platform: accesskit_unix::Adapter,
    ids: Arc<Mutex<FreshIds>>,
}

impl Adapter {
    pub(crate) fn new(callbacks: A11yCallbacks) -> Self {
        let ids = Arc::new(Mutex::new(FreshIds::default()));
        let platform = accesskit_unix::Adapter::new(
            Activation {
                initial_tree: callbacks.activation,
                ids: ids.clone(),
            },
            Actions {
                perform: callbacks.action,
                ids: ids.clone(),
            },
            Deactivation(callbacks.deactivation),
        );
        Self { platform, ids }
    }

    pub(crate) fn update(&mut self, whole_tree: TreeUpdate) {
        let ids = &self.ids;
        self.platform
            .update_if_active(|| ids.lock().publish(whole_tree));
    }

    pub(crate) fn update_window_focus_state(&mut self, focused: bool) {
        self.platform.update_window_focus_state(focused);
    }

    #[cfg(feature = "x11")]
    pub(crate) fn set_root_window_bounds(
        &mut self,
        outer: accesskit::Rect,
        inner: accesskit::Rect,
    ) {
        self.platform.set_root_window_bounds(outer, inner);
    }
}

struct Activation {
    initial_tree: Box<dyn Fn() -> Option<TreeUpdate> + Send + 'static>,
    ids: Arc<Mutex<FreshIds>>,
}

impl ActivationHandler for Activation {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        let tree = (self.initial_tree)()?;
        Some(self.ids.lock().publish(tree))
    }
}

struct Actions {
    perform: Box<dyn Fn(ActionRequest) + Send + 'static>,
    ids: Arc<Mutex<FreshIds>>,
}

impl ActionHandler for Actions {
    fn do_action(&mut self, request: ActionRequest) {
        let request = self.ids.lock().resolve(request);
        if let Some(request) = request {
            (self.perform)(request);
        }
    }
}

struct Deactivation(Box<dyn Fn() + Send + 'static>);

impl DeactivationHandler for Deactivation {
    fn deactivate_accessibility(&mut self) {
        (self.0)();
    }
}
