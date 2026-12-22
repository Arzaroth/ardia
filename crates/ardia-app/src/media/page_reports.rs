use super::*;

impl AppCoordinator {
    pub(crate) fn reset_page_media(&self, tab: &TabId) {
        let had = {
            let mut bridge = self.bridge.lock();
            bridge.artwork.leave_page(tab);
            let frames = bridge.media.frames.get_mut(tab);
            frames.is_some_and(FrameReports::reset)
        };
        if had {
            self.set_now_playing(tab, None);
        }
    }
}
