use ardia_engine::EngineTabId;
use ardia_state::Action;

use crate::coordinator::AppCoordinator;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ZoomReport {
    Event { user: bool },
    Resync,
}

impl AppCoordinator {
    pub(crate) fn note_engine_zoom(
        &self,
        engine_tab: EngineTabId,
        engine_zoom: f64,
        report: ZoomReport,
    ) {
        let Some(tab) = self.state_tab(engine_tab) else {
            return;
        };
        let tab_zoom = self
            .store
            .snapshot()
            .tab(tab.as_str())
            .map(|listed| listed.zoom);
        let adopted = {
            let mut bridge = self.bridge.lock();
            let applied = &mut bridge.runtime_mut(&tab).applied_mut().zoom;
            match report {
                ZoomReport::Event { .. } => {
                    ardia_state::zoom::reported(applied, tab_zoom, engine_zoom)
                }
                ZoomReport::Resync => ardia_state::zoom::resynced(applied, tab_zoom, engine_zoom),
            }
        };
        if let Some(zoom) = adopted {
            self.dispatch_quietly(Action::SetZoom {
                tab: tab.clone(),
                zoom,
            });
            if report == (ZoomReport::Event { user: true }) {
                crate::scroll_zoom::note_engine_user_zoom(self, tab);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ardia_engine::{BrowserEngine, MockBrowserEngine};
    use ardia_state::actions::{Action, NewTab};

    use super::ZoomReport;
    use crate::coordinator::AppCoordinator;
    use crate::scroll_zoom::take_user_zooms;

    #[test]
    fn a_page_zoom_the_engine_reports_as_the_users_opens_the_bubble_only_for_the_shown_tab() {
        let _queue = crate::scroll_zoom::USER_ZOOM_TESTS.lock();
        let store = Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("engine-user-zoom"),
        ));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        app.set_waker(|| {});
        app.start();
        let pump = || {
            for _ in 0..12 {
                app.poll_parked();
                if app.pump().rounds == 0 && app.poll_parked() == 0 {
                    break;
                }
            }
        };
        pump();
        let window = app.store().snapshot().window_order[0].clone();
        let open = |url: &str| {
            let tab = app
                .dispatch_action(Action::NewTab {
                    window: window.clone(),
                    tab: NewTab {
                        url: Some(url.into()),
                        ..NewTab::default()
                    },
                })
                .unwrap()
                .tab
                .unwrap();
            pump();
            tab
        };
        let hidden = open("https://hidden.example/");
        let shown = open("https://shown.example/");
        app.dispatch_action(Action::ActivateTab { tab: shown.clone() })
            .unwrap();
        pump();
        let engine_tab = |tab| app.engine_tab(tab).expect("live tab");
        let zooms = || take_user_zooms(&app.store().snapshot(), &window);
        zooms();

        app.note_engine_zoom(engine_tab(&shown), 1.5, ZoomReport::Event { user: false });
        assert!(
            zooms().is_empty(),
            "a zoom the user did not make stays quiet"
        );
        app.note_engine_zoom(engine_tab(&shown), 1.75, ZoomReport::Event { user: true });
        assert_eq!(zooms(), vec![shown.clone()]);
        app.note_engine_zoom(engine_tab(&shown), 1.75, ZoomReport::Event { user: true });
        assert!(zooms().is_empty(), "an echo of the same level stays quiet");
        app.note_engine_zoom(engine_tab(&hidden), 1.5, ZoomReport::Event { user: true });
        assert!(
            zooms().is_empty(),
            "a background tab following its host's zoom stays quiet"
        );
        app.note_engine_zoom(engine_tab(&shown), 2.0, ZoomReport::Resync);
        assert!(zooms().is_empty(), "a resync stays quiet");
        assert_eq!(
            app.store()
                .snapshot()
                .tab(shown.as_str())
                .map(|listed| listed.zoom),
            Some(2.0)
        );
    }
}
