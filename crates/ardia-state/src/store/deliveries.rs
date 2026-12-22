use super::*;

impl BrowserStore {
    pub fn delivered_within(&self, wait: Duration) -> bool {
        let deadline = Instant::now() + wait;
        let newest = self.shared.published.latest().revision;
        let mut delivered = self.shared.delivered.lock();
        while *delivered < newest {
            let late = self
                .shared
                .delivery
                .wait_until(&mut delivered, deadline)
                .timed_out();
            if late && *delivered < newest {
                return false;
            }
        }
        true
    }
}
