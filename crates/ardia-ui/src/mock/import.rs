use super::MockUiHost;
use crate::host_data::{HostTopics, ImportBrowser, UnreadBrowser};

impl MockUiHost {
    pub fn set_import_browsers(&self, browsers: Option<Vec<ImportBrowser>>) {
        self.recorded.lock().browsers = browsers;
        self.signal.emit(HostTopics::IMPORT);
    }

    pub fn set_unread_browsers(&self, unread: Vec<UnreadBrowser>) {
        self.recorded.lock().unread_browsers = unread;
        self.signal.emit(HostTopics::IMPORT);
    }
}
