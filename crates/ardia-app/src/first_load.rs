use ardia_engine::{EngineTabId, TabInfo};
use ardia_state::TabId;
use ardia_state::actions::{Action, PageUpdate};
use ardia_state::tabs::{Tab, is_blank_address};

use crate::coordinator::AppCoordinator;

const SITE_PAGE_AND_ITS_BLANK: i32 = 2;

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct FirstLoad {
    opened_at: Option<i32>,
    stopped: Option<StoppedLoad>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StoppedLoad {
    documents: i32,
    address: String,
}

fn shows_a_blank_page(info: &TabInfo) -> bool {
    is_blank_address(&info.committed_url) && !info.discarded && !info.closed
}

fn no_page_controls_it(info: &TabInfo, opened_at: Option<i32>) -> bool {
    let unowned = |origin: &Option<String>| origin.as_deref().is_none_or(str::is_empty);
    let shown_since = opened_at.and_then(|at| info.committed_document_count.checked_sub(at));
    shown_since.is_some_and(|shown| (0..SITE_PAGE_AND_ITS_BLANK).contains(&shown))
        && !info.can_go_back
        && !info.can_go_forward
        && !info.initial_document_accessed
        && unowned(&info.committed_origin)
        && unowned(&info.document_origin)
}

fn asked_address(tab: &Tab) -> Option<&str> {
    [tab.live.navigation.as_deref(), Some(tab.url.as_str())]
        .into_iter()
        .flatten()
        .find(|url| !is_blank_address(url))
}

impl AppCoordinator {
    pub(crate) fn keeps_address(&self, page: EngineTabId, url: &str) -> bool {
        self.keeps_pin_address(page, url) || self.keeps_stopped_address(page, url)
    }

    pub(crate) fn note_opened_by_ardia(&self, tab: &TabId) {
        let info = self
            .engine_tab(tab)
            .and_then(|page| self.engine()?.tab_info(page).ok());
        if let Some(info) = info {
            let mut bridge = self.bridge.lock();
            bridge.runtime_mut(tab).engine.first_load.opened_at =
                Some(info.committed_document_count);
        }
    }

    pub(crate) fn note_stopped_load(&self, tab: &TabId) {
        let Some(info) = self.blank_page(tab) else {
            return;
        };
        let state = self.store().snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return;
        };
        let Some(asked) = asked_address(listed) else {
            return;
        };
        let opened_at = {
            let mut bridge = self.bridge.lock();
            let first_load = &mut bridge.runtime_mut(tab).engine.first_load;
            first_load.stopped = Some(StoppedLoad {
                documents: info.committed_document_count,
                address: asked.to_owned(),
            });
            first_load.opened_at
        };
        if listed.url != asked && no_page_controls_it(&info, opened_at) {
            self.show_address(tab, asked.to_owned());
        }
    }

    pub(crate) fn forget_stopped_load(&self, tab: &TabId, page: EngineTabId) {
        let Some(documents) = self.stopped_load(tab).map(|stopped| stopped.documents) else {
            return;
        };
        let Some(info) = self.engine().and_then(|engine| engine.tab_info(page).ok()) else {
            return;
        };
        if info.committed_document_count == documents {
            return;
        }
        self.bridge
            .lock()
            .runtime_mut(tab)
            .engine
            .first_load
            .stopped = None;
        if is_blank_address(&info.url) {
            self.show_address(tab, info.url);
        }
    }

    pub(crate) fn loads_asked_address_again(&self, tab: &TabId) -> bool {
        let Some(info) = self.blank_page(tab) else {
            return false;
        };
        let state = self.store().snapshot();
        let listed = state.tab(tab.as_str());
        listed
            .and_then(|listed| asked_address(listed).map(str::to_owned))
            .or_else(|| {
                self.stopped_load(tab)
                    .filter(|stopped| stopped.documents == info.committed_document_count)
                    .map(|stopped| stopped.address)
            })
            .is_some_and(|asked| self.load_into_tab(tab, &asked))
    }

    fn keeps_stopped_address(&self, page: EngineTabId, url: &str) -> bool {
        if !is_blank_address(url) {
            return false;
        }
        let Some(tab) = self.state_tab(page) else {
            return false;
        };
        let Some(stopped) = self.stopped_load(&tab) else {
            return false;
        };
        let opened_at = self.bridge.lock().runtime(&tab).engine.first_load.opened_at;
        self.blank_page(&tab).is_some_and(|info| {
            stopped.documents == info.committed_document_count
                && no_page_controls_it(&info, opened_at)
        })
    }

    fn stopped_load(&self, tab: &TabId) -> Option<StoppedLoad> {
        self.bridge
            .lock()
            .runtime(tab)
            .engine
            .first_load
            .stopped
            .clone()
    }

    fn blank_page(&self, tab: &TabId) -> Option<TabInfo> {
        if self.opened_by_page(tab) {
            return None;
        }
        let page = self.engine_tab(tab)?;
        self.engine()?
            .tab_info(page)
            .ok()
            .filter(shows_a_blank_page)
    }

    fn show_address(&self, tab: &TabId, url: String) {
        self.dispatch_quietly(Action::UpdatePage {
            tab: tab.clone(),
            update: PageUpdate {
                url: Some(url),
                ..PageUpdate::default()
            },
        });
    }
}
