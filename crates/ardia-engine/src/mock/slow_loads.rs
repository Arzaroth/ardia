use std::collections::BTreeMap;

use super::{MockBrowserEngine, MockState, origin_of, title_for};
use crate::commands::TabCommand;
use crate::events::EngineEvent;
use crate::types::{EngineTabId, NavigationEntry};

const BLANK: &str = "about:blank";

#[derive(Default)]
pub(super) struct SlowLoads {
    reports_initial: Option<bool>,
    pending: BTreeMap<EngineTabId, String>,
}

impl MockState {
    pub(super) fn open_page(&mut self, tab: EngineTabId, url: &str, out: &mut Vec<EngineEvent>) {
        match self.navigations.slow.reports_initial {
            None if url.is_empty() => {}
            None => self.finish_load(tab, out),
            Some(_) => {
                if let Some(entry) = self.tabs.get_mut(&tab) {
                    entry.history.clear();
                }
                self.start_slow_load(tab, url, out);
                if url.is_empty() {
                    self.finish_slow_load(tab, out);
                }
            }
        }
    }

    pub(super) fn restore_page(&mut self, tab: EngineTabId, url: &str, out: &mut Vec<EngineEvent>) {
        if url.is_empty() {
            return;
        }
        if self.navigations.slow.reports_initial.is_none() {
            self.finish_load(tab, out);
            return;
        }
        out.retain(|event| {
            matches!(
                event,
                EngineEvent::TabInserted { .. } | EngineEvent::TabActivated { .. }
            )
        });
        let origin = origin_of(url);
        if let Some(entry) = self.tabs.get_mut(&tab) {
            entry.info.url.clear();
            entry.info.committed_url = url.to_owned();
            entry.info.committed_origin = origin;
            entry.info.can_go_back = entry.index > 0;
            out.push(EngineEvent::NavigationStateChanged {
                tab,
                can_go_back: entry.info.can_go_back,
                can_go_forward: false,
            });
        }
        self.start_slow_load(tab, url, out);
    }

    pub(super) fn takes_slow_load(
        &mut self,
        tab: EngineTabId,
        command: &TabCommand,
        out: &mut Vec<EngineEvent>,
    ) -> bool {
        if self.navigations.slow.reports_initial.is_none() {
            return false;
        }
        match command {
            TabCommand::LoadUrl { url, .. } => {
                self.note_tab_request(tab, url);
                self.start_slow_load(tab, url, out);
            }
            TabCommand::Stop => self.stop_slow_load(tab, out),
            TabCommand::Reload | TabCommand::ReloadIgnoringCache => {
                if self.committed(tab).is_some() {
                    self.stop_slow_load(tab, out);
                    self.finish_load(tab, out);
                    self.report_initial(tab);
                }
            }
            _ => return false,
        }
        true
    }

    fn committed(&self, tab: EngineTabId) -> Option<String> {
        let entry = self.tabs.get(&tab)?;
        entry.history.get(entry.index).map(|page| page.url.clone())
    }

    fn start_slow_load(&mut self, tab: EngineTabId, url: &str, out: &mut Vec<EngineEvent>) {
        let url = if url.is_empty() { BLANK } else { url };
        self.navigations.slow.pending.insert(tab, url.to_owned());
        self.show_visible(tab, url, true, out);
        self.report_initial(tab);
    }

    fn stop_slow_load(&mut self, tab: EngineTabId, out: &mut Vec<EngineEvent>) {
        let Some(pending) = self.navigations.slow.pending.get(&tab).cloned() else {
            return;
        };
        let visible = match self.committed(tab) {
            Some(committed) => {
                self.navigations.slow.pending.remove(&tab);
                committed
            }
            None => pending,
        };
        self.show_visible(tab, &visible, false, out);
    }

    fn finish_slow_load(&mut self, tab: EngineTabId, out: &mut Vec<EngineEvent>) {
        let Some(url) = self.navigations.slow.pending.remove(&tab) else {
            return;
        };
        let reloads = self.committed(tab).as_deref() == Some(url.as_str());
        if let Some(entry) = self.tabs.get_mut(&tab).filter(|_| !reloads) {
            let keep = if entry.history.is_empty() {
                0
            } else {
                entry.index + 1
            };
            entry.history.truncate(keep);
            entry.history.push(NavigationEntry {
                title: title_for(&url),
                url,
                committed: true,
                current: true,
            });
            entry.index = keep;
        }
        self.finish_load(tab, out);
        self.report_initial(tab);
    }

    fn show_visible(
        &mut self,
        tab: EngineTabId,
        url: &str,
        loading: bool,
        out: &mut Vec<EngineEvent>,
    ) {
        let Some(entry) = self.tabs.get_mut(&tab) else {
            return;
        };
        if entry.info.loading != loading {
            entry.info.loading = loading;
            out.push(EngineEvent::LoadingChanged { tab, loading });
        }
        if entry.info.url != url {
            entry.info.url = url.to_owned();
            out.push(EngineEvent::UrlChanged {
                tab,
                url: url.to_owned(),
            });
        }
    }

    fn report_initial(&mut self, tab: EngineTabId) {
        let reports = self.navigations.slow.reports_initial == Some(true);
        if let Some(entry) = self.tabs.get_mut(&tab) {
            entry.info.committed_initial = reports && entry.history.is_empty();
        }
    }
}

impl MockBrowserEngine {
    pub fn load_slowly(&self, reports_initial: bool) {
        self.state.lock().navigations.slow.reports_initial = Some(reports_initial);
    }

    pub fn finish_slow_load_of(&self, tab: EngineTabId) {
        let mut events = Vec::new();
        self.state.lock().finish_slow_load(tab, &mut events);
        self.publish_all(events);
    }

    pub fn replace_with_another_blank_page(&self, tab: EngineTabId, owner: Option<&str>) {
        let mut state = self.state.lock();
        let reports_origin = state.navigations.slow.reports_initial == Some(true);
        if let Some(entry) = state.tabs.get_mut(&tab) {
            let owner = owner.map(str::to_owned);
            entry.info.committed_document_count += if owner.is_some() { 2 } else { 1 };
            entry.info.committed_origin = owner.filter(|_| reports_origin);
            entry.info.document_origin = entry.info.committed_origin.clone();
        }
        drop(state);
        self.bus.publish(EngineEvent::DocumentCommitted { tab });
    }

    pub fn page_address(&self, tab: EngineTabId) -> Option<String> {
        self.state.lock().committed(tab)
    }

    pub fn loading_address(&self, tab: EngineTabId) -> Option<String> {
        self.state
            .lock()
            .navigations
            .slow
            .pending
            .get(&tab)
            .cloned()
    }

    pub fn replace_target(&self, tab: EngineTabId) {
        if let Some(t) = self.state.lock().tabs.get_mut(&tab) {
            t.target += 1;
        }
    }

    pub fn set_awaiting_first_document(&self, tab: EngineTabId, awaiting: bool) {
        if let Some(t) = self.state.lock().tabs.get_mut(&tab) {
            t.info.loading = awaiting;
            t.info.committed_initial = awaiting;
            t.info.initial_document_accessed = false;
        }
    }
}
