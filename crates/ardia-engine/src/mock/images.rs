use std::collections::HashMap;

use super::MockBrowserEngine;
use crate::ImageSource;
use crate::reply::{Reply, Responder};
use crate::types::{EngineProfileId, EngineTabId};

type HeldImage = (String, Responder<Option<Vec<u8>>>);

#[derive(Default)]
pub(super) struct MockImages {
    images: HashMap<String, Vec<u8>>,
    icon_fetches: Vec<(EngineProfileId, String)>,
    artwork_fetches: Vec<(EngineTabId, String, String)>,
    held: Option<Vec<HeldImage>>,
}

impl MockImages {
    fn image(&self, url: &str) -> Vec<u8> {
        self.images.get(url).cloned().unwrap_or_else(|| {
            b"\x89PNG\r\n\x1a\nmock"
                .iter()
                .copied()
                .chain(url.bytes())
                .collect()
        })
    }
}

impl MockBrowserEngine {
    pub fn set_icon(&self, url: &str, bytes: Vec<u8>) {
        self.state
            .lock()
            .images
            .images
            .insert(url.to_owned(), bytes);
    }

    pub fn icon_fetches(&self) -> Vec<(EngineProfileId, String)> {
        self.state.lock().images.icon_fetches.clone()
    }

    pub fn artwork_fetches(&self) -> Vec<(EngineTabId, String, String)> {
        self.state.lock().images.artwork_fetches.clone()
    }

    pub fn hold_artwork(&self) {
        self.state.lock().images.held = Some(Vec::new());
    }

    pub fn answer_held_artwork(&self) {
        let mut state = self.state.lock();
        let images = &mut state.images;
        for (url, responder) in images.held.take().unwrap_or_default() {
            responder.send(Ok(Some(images.image(&url))));
        }
    }

    pub(super) fn fetch_image(
        &self,
        profile: EngineProfileId,
        source: ImageSource<'_>,
        max_bytes: usize,
    ) -> Reply<Option<Vec<u8>>> {
        let mut state = self.state.lock();
        if let Err(error) = state.profile(profile) {
            return Reply::err(error);
        }
        let url = source.url.to_owned();
        if let Some((tab, origin)) = source.page {
            if state.tabs.get(&tab).is_none_or(|entry| entry.info.closed) {
                return Reply::ok(None);
            }
            let fetch = (tab, origin.to_owned(), url.clone());
            state.images.artwork_fetches.push(fetch);
            if let Some(held) = &mut state.images.held {
                let (responder, reply) = Reply::channel();
                held.push((url, responder));
                return reply;
            }
        } else {
            state.images.icon_fetches.push((profile, url.clone()));
        }
        let image = state.images.image(&url);
        Reply::ok((image.len() <= max_bytes).then_some(image))
    }
}
