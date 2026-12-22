use std::collections::{HashMap, VecDeque};
use std::io::Cursor;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_engine::{ImageSource, PageMessage};
use ardia_state::{ProfileId, TabId};
use gpui::{Image, ImageFormat};

use crate::coordinator::AppCoordinator;
use crate::favicons;

pub const MAX_ARTWORK_BYTES: usize = 2 * 1024 * 1024;
pub const ARTWORK_SIDE: u32 = 256;
pub const MAX_CACHED_ARTWORK: usize = 32;
pub const MAX_ARTWORK_FETCHES: usize = 4;
pub const MAX_FAILED_ARTWORK: usize = 256;
pub const RETRY_ARTWORK_AFTER: Duration = Duration::from_secs(120);

pub type ArtworkKey = (ProfileId, String);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ArtworkPage {
    pub tab: TabId,
    pub visit: u64,
    pub origin: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ArtworkRequest {
    pub art: ArtworkKey,
    pub page: ArtworkPage,
}

struct PageVisit {
    visit: u64,
    origins: HashMap<String, String>,
}

#[derive(Default)]
pub struct ArtworkCache {
    ready: HashMap<ArtworkKey, Arc<Image>>,
    order: VecDeque<ArtworkKey>,
    loading: HashMap<ArtworkRequest, bool>,
    resting: HashMap<(ArtworkKey, Option<ArtworkPage>), Instant>,
    pages: HashMap<TabId, PageVisit>,
    last_visit: u64,
}

impl ArtworkCache {
    fn visit(&mut self, tab: &TabId) -> &mut PageVisit {
        self.pages.entry(tab.clone()).or_insert_with(|| {
            self.last_visit += 1;
            PageVisit {
                visit: self.last_visit,
                origins: HashMap::new(),
            }
        })
    }

    pub fn reported(&mut self, tab: &TabId, message: &PageMessage) {
        let web_origin = message.origin.clone().filter(|o| favicons::is_remote(o));
        let origin = web_origin.unwrap_or_default();
        let origins = &mut self.visit(tab).origins;
        origins.insert(message.frame_id.clone(), origin);
    }

    pub fn page(&mut self, tab: &TabId, frame: &str) -> ArtworkPage {
        let page = self.visit(tab);
        ArtworkPage {
            tab: tab.clone(),
            visit: page.visit,
            origin: page.origins.get(frame).cloned().unwrap_or_default(),
        }
    }

    fn forget_failures(&mut self, tab: &TabId) -> bool {
        let before = self.resting.len();
        self.resting
            .retain(|(_, page), _| page.as_ref().is_none_or(|page| page.tab != *tab));
        self.resting.len() < before
    }

    pub fn leave_page(&mut self, tab: &TabId) {
        self.pages.remove(tab);
        self.forget_failures(tab);
    }

    pub fn load_ended(&mut self, tab: &TabId) -> bool {
        for (request, early) in &mut self.loading {
            *early |= request.page.tab == *tab;
        }
        self.forget_failures(tab)
    }

    pub fn get(&mut self, key: &ArtworkKey) -> Option<Arc<Image>> {
        let image = self.ready.get(key).cloned()?;
        if self.order.back() != Some(key)
            && let Some(at) = self.order.iter().position(|kept| kept == key)
            && let Some(used) = self.order.remove(at)
        {
            self.order.push_back(used);
        }
        Some(image)
    }

    fn is_resting(&self, art: &ArtworkKey, page: Option<&ArtworkPage>, now: Instant) -> bool {
        self.resting
            .get(&(art.clone(), page.cloned()))
            .is_some_and(|at| now.saturating_duration_since(*at) < RETRY_ARTWORK_AFTER)
    }

    pub fn begin(&mut self, request: &ArtworkRequest, now: Instant) -> bool {
        let ArtworkRequest { art, page } = request;
        if self.ready.contains_key(art)
            || self.loading.contains_key(request)
            || self.is_resting(art, None, now)
            || self.is_resting(art, Some(page), now)
            || self.loading.len() >= MAX_ARTWORK_FETCHES
        {
            return false;
        }
        self.loading.insert(request.clone(), false).is_none()
    }

    pub fn abandon(&mut self, request: &ArtworkRequest) {
        self.loading.remove(request);
    }

    pub fn settle(&mut self, request: ArtworkRequest, image: Option<Arc<Image>>, now: Instant) {
        let load_ended_since = self.loading.remove(&request).unwrap_or(false);
        let ArtworkRequest { art, page } = request;
        if self.pages.get(&page.tab).map(|open| open.visit) != Some(page.visit) {
            return;
        }
        match image {
            Some(image) => {
                if self.ready.insert(art.clone(), image).is_none() {
                    self.order.push_back(art);
                }
                while self.order.len() > MAX_CACHED_ARTWORK {
                    if let Some(oldest) = self.order.pop_front() {
                        self.ready.remove(&oldest);
                        self.rest((oldest, None), now);
                    }
                }
            }
            None if load_ended_since => {}
            None => self.rest((art, Some(page)), now),
        }
    }

    fn rest(&mut self, key: (ArtworkKey, Option<ArtworkPage>), now: Instant) {
        if self.resting.len() >= MAX_FAILED_ARTWORK {
            self.resting
                .retain(|_, at| now.saturating_duration_since(*at) < RETRY_ARTWORK_AFTER);
        }
        if self.resting.len() >= MAX_FAILED_ARTWORK
            && let Some(oldest) = self
                .resting
                .iter()
                .min_by_key(|(_, at)| **at)
                .map(|(key, _)| key.clone())
        {
            self.resting.remove(&oldest);
        }
        self.resting.insert(key, now);
    }

    pub fn len(&self) -> usize {
        self.ready.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ready.is_empty()
    }
}

fn is_artwork_format(bytes: &[u8]) -> bool {
    match favicons::sniff(bytes) {
        Some(ImageFormat::Svg) => false,
        Some(_) => true,
        None => favicons::is_avif(bytes),
    }
}

pub fn decode_artwork(bytes: &[u8]) -> Option<Arc<Image>> {
    if bytes.is_empty() || bytes.len() > MAX_ARTWORK_BYTES || !is_artwork_format(bytes) {
        return None;
    }
    let raster = ardia_ui::primitives::web_image::thumbnail(bytes, ARTWORK_SIDE)?;
    if raster.width() == 0 || raster.height() == 0 {
        return None;
    }
    let mut png = Cursor::new(Vec::new());
    raster.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(Arc::new(Image::from_bytes(
        ImageFormat::Png,
        png.into_inner(),
    )))
}

impl AppCoordinator {
    pub fn media_artwork(&self, tab: &TabId, url: &str) -> Option<Arc<Image>> {
        let state = self.store.snapshot();
        self.artwork_of(&state.tab(tab.as_str())?.profile_id, tab, url)
    }

    fn artwork_of(&self, profile: &ProfileId, tab: &TabId, url: &str) -> Option<Arc<Image>> {
        if !favicons::is_remote(url) {
            return None;
        }
        let art = (profile.clone(), url.to_owned());
        let request = {
            let mut bridge = self.bridge.lock();
            if let Some(image) = bridge.artwork.get(&art) {
                return Some(image);
            }
            let frames = bridge.media.frames.get(tab);
            let frame = frames.map_or_else(String::new, |f| f.selected_frame().to_owned());
            let page = bridge.artwork.page(tab, &frame);
            let request = ArtworkRequest { art, page };
            if !bridge.artwork.begin(&request, Instant::now()) {
                return None;
            }
            request
        };
        self.post(move |coordinator| coordinator.fetch_artwork(request));
        None
    }

    fn fetch_artwork(&self, request: ArtworkRequest) {
        let (profile, url) = &request.art;
        let page = self
            .engine_tab(&request.page.tab)
            .map(|tab| (tab, request.page.origin.as_str()));
        let (Some(engine), Some(engine_profile)) = (self.engine(), self.engine_profile(profile))
        else {
            self.bridge.lock().artwork.abandon(&request);
            return;
        };
        if page.is_none() && !self.is_webkit_page(&request.page.tab) {
            self.bridge.lock().artwork.abandon(&request);
            return;
        }
        let source = ImageSource { url, page };
        let reply = engine.fetch_icon(engine_profile, source, MAX_ARTWORK_BYTES);
        let me = self.weak();
        self.spawn(async move {
            let bytes = reply.await.ok().flatten().filter(|bytes| !bytes.is_empty());
            let Some(me) = me.upgrade() else {
                return;
            };
            match bytes {
                Some(bytes) => me.decode_artwork_off_main(request, bytes),
                None => me.settle_artwork(request, None),
            }
        });
    }

    fn decode_artwork_off_main(&self, request: ArtworkRequest, bytes: Vec<u8>) {
        let me = self.weak();
        let worker_request = request.clone();
        let started = crate::counted::thread_under(
            "ardia-media-artwork",
            crate::counted::token(),
            move || {
                let image = decode_artwork(&bytes);
                if let Some(me) = me.upgrade() {
                    me.post(move |coordinator| coordinator.settle_artwork(worker_request, image));
                }
            },
        );
        if started.is_err() {
            self.settle_artwork(request, None);
        }
    }

    pub(crate) fn artwork_load_changed(&self, tab: &TabId, loading: bool) {
        if !loading && self.bridge.lock().artwork.load_ended(tab) {
            self.artwork_settled();
        }
    }

    fn settle_artwork(&self, request: ArtworkRequest, image: Option<Arc<Image>>) {
        ardia_telemetry::counts::count(if image.is_some() {
            "media_artwork_loads"
        } else {
            "media_artwork_failures"
        });
        self.bridge
            .lock()
            .artwork
            .settle(request, image, Instant::now());
        self.artwork_settled();
    }

    fn artwork_settled(&self) {
        self.signal.emit(ardia_ui::host_data::HostTopics::PAGE);
        for window in self.store.snapshot().window_order.iter() {
            self.touch(window.clone());
        }
        self.wake();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tab_lifecycle::tests::World;

    fn request(url: &str) -> ArtworkRequest {
        ArtworkRequest {
            art: (ProfileId::new("p"), url.to_owned()),
            page: ArtworkPage {
                tab: TabId::new("t"),
                visit: 1,
                origin: "https://page.example".into(),
            },
        }
    }

    fn says(kind: &str, json: &str, origin: &str) -> PageMessage {
        PageMessage {
            kind: kind.into(),
            json: json.into(),
            frame_id: "frame".into(),
            main_frame: true,
            origin: Some(origin.into()),
        }
    }

    fn cache_with_a_page() -> ArtworkCache {
        let mut cache = ArtworkCache::default();
        let page = request("https://a/0").page;
        cache.reported(&page.tab, &says("nowPlaying", "{}", &page.origin));
        assert_eq!(cache.page(&page.tab, "frame"), page);
        cache
    }

    fn encoded(width: u32, height: u32, format: image::ImageFormat) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            width,
            height,
            image::Rgba([200, 30, 30, 255]),
        ))
        .write_to(&mut out, format)
        .expect("encode");
        out.into_inner()
    }

    fn side_of(image: &Image) -> (u32, u32) {
        let decoded = image::load_from_memory(&image.bytes).expect("a png");
        (decoded.width(), decoded.height())
    }

    #[test]
    fn artwork_keeps_far_more_detail_than_a_favicon() {
        let image = decode_artwork(&encoded(1280, 720, image::ImageFormat::Png)).expect("art");
        let (width, height) = side_of(&image);
        assert_eq!(width, ARTWORK_SIDE);
        assert!(height >= 140, "a 16:9 thumbnail keeps its shape: {height}");
        let small = decode_artwork(&encoded(96, 96, image::ImageFormat::Png)).expect("art");
        assert_eq!(side_of(&small), (96, 96), "small art is never upscaled");
    }

    #[test]
    fn hostile_artwork_bytes_are_refused() {
        assert!(decode_artwork(&[]).is_none());
        assert!(decode_artwork(b"not an image at all").is_none());
        assert!(decode_artwork(&vec![0u8; MAX_ARTWORK_BYTES + 1]).is_none());
        assert!(decode_artwork(b"<svg xmlns='http://www.w3.org/2000/svg'><rect/></svg>").is_none());
        let tiff = [b"II*\0".as_slice(), &[8, 0, 0, 0], &[0u8; 64]].concat();
        assert!(decode_artwork(&tiff).is_none());
        assert!(decode_artwork(b"%PDF-1.7 not an artwork").is_none());
        let mut truncated = encoded(64, 64, image::ImageFormat::Png);
        truncated.truncate(40);
        assert!(decode_artwork(&truncated).is_none());
    }

    #[test]
    fn each_artwork_loads_once_and_failures_wait_before_retrying() {
        let mut cache = cache_with_a_page();
        let t0 = Instant::now();
        let art = request("https://i.ytimg.com/vi/a/hqdefault.jpg");
        assert!(cache.begin(&art, t0));
        assert!(!cache.begin(&art, t0), "one fetch at a time per artwork");
        cache.settle(art.clone(), None, t0);
        assert!(!cache.begin(&art, t0 + Duration::from_secs(5)));
        assert!(cache.begin(&art, t0 + RETRY_ARTWORK_AFTER));
        let image = decode_artwork(&encoded(8, 8, image::ImageFormat::Png)).expect("art");
        cache.settle(art.clone(), Some(image), t0);
        assert!(cache.get(&art.art).is_some());
        assert!(
            !cache.begin(&art, t0),
            "a loaded artwork is never fetched again"
        );
        assert!(
            cache.get(&(ProfileId::new("q"), art.art.1)).is_none(),
            "another profile never shows it"
        );
    }

    #[test]
    fn a_refusal_belongs_to_the_page_that_asked() {
        let mut cache = cache_with_a_page();
        let t0 = Instant::now();
        let refused = request(COVER);
        assert!(cache.begin(&refused, t0));
        let mut others = [refused.clone(), refused.clone()];
        others[0].page.tab = TabId::new("other");
        others[1].page.origin = "http://nas".into();
        assert!(cache.begin(&others[0], t0), "each page asks for itself");
        cache.settle(refused.clone(), None, t0);
        assert!(!cache.begin(&refused, t0));
        assert!(cache.begin(&others[1], t0));
    }

    #[test]
    fn a_page_that_left_keeps_what_had_loaded_and_drops_what_had_not() {
        let mut cache = cache_with_a_page();
        let t0 = Instant::now();
        let image = decode_artwork(&encoded(4, 4, image::ImageFormat::Png)).expect("art");
        let [loaded, waiting, refused] =
            ["loaded", "waiting", "refused"].map(|name| request(&format!("http://nas/{name}.png")));
        for asked in [&loaded, &waiting, &refused] {
            assert!(cache.begin(asked, t0));
        }
        cache.settle(loaded.clone(), Some(Arc::clone(&image)), t0);
        cache.settle(refused.clone(), None, t0);

        cache.leave_page(&loaded.page.tab);
        cache.reported(
            &loaded.page.tab,
            &says("nowPlaying", "{}", &loaded.page.origin),
        );
        cache.settle(waiting.clone(), Some(image), t0);
        assert!(cache.get(&loaded.art).is_some());
        assert!(cache.get(&waiting.art).is_none());
        let page = cache.page(&loaded.page.tab, "frame");
        assert_ne!(page, loaded.page, "the same site is a new page");
        for art in [waiting.art, refused.art] {
            let page = page.clone();
            assert!(cache.begin(&ArtworkRequest { art, page }, t0));
        }
    }

    #[test]
    fn a_finished_page_load_asks_again_for_the_artwork_it_was_refused() {
        let mut cache = cache_with_a_page();
        let t0 = Instant::now();
        let art = request(COVER);
        assert!(cache.begin(&art, t0));
        cache.settle(art.clone(), None, t0);
        assert!(!cache.load_ended(&TabId::new("other")) && !cache.begin(&art, t0));
        assert!(cache.load_ended(&art.page.tab) && cache.begin(&art, t0));
    }

    const COVER: &str = "http://nas/cover.png";
    const PLAYING: &str = r#"{"title":"Song","playbackState":"playing","controllable":true,"artwork":"http://nas/cover.png"}"#;

    fn page_says(world: &World, kind: &str, json: &str, origin: &str) {
        world.engine.emit(ardia_engine::EngineEvent::PageMessage {
            tab: world.engine_tab(&world.hidden[0]),
            message: says(kind, json, origin),
        });
        world.pump();
    }

    fn shown(world: &World) -> Option<Arc<Image>> {
        let shown = world.app.media_artwork(&world.hidden[0], COVER);
        world.pump();
        shown
    }

    fn page_loads(world: &World, loading: bool) {
        world
            .engine
            .emit(ardia_engine::EngineEvent::LoadingChanged {
                tab: world.engine_tab(&world.hidden[0]),
                loading,
            });
        world.pump();
    }

    fn set_cover(world: &World) {
        let cover = encoded(4, 4, image::ImageFormat::Png);
        world.engine.set_icon(COVER, cover);
    }

    fn wait_for_answers(world: &World) {
        let waits = || !world.app.bridge.lock().artwork.loading.is_empty();
        for _ in 0..500 {
            world.app.poll_parked();
            world.pump();
            if !waits() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!waits(), "the answer has arrived");
    }

    #[test]
    fn a_late_answer_is_dropped_when_the_page_has_navigated_and_nothing_is_asked_again() {
        for stopped_first in [false, true] {
            let world = World::new(1);
            set_cover(&world);
            world.engine.hold_artwork();
            page_says(&world, "nowPlaying", PLAYING, "http://nas");
            assert!(shown(&world).is_none());
            let tab = world.engine_tab(&world.hidden[0]);
            let asked = vec![(tab, "http://nas".to_owned(), COVER.to_owned())];
            assert_eq!(world.engine.artwork_fetches(), asked);

            if stopped_first {
                page_says(&world, "nowPlaying", "null", "http://nas");
            }
            page_says(&world, "hello", "{}", "https://public.example");
            world.engine.answer_held_artwork();
            wait_for_answers(&world);
            assert!(world.app.bridge.lock().artwork.is_empty());
            assert_eq!(world.engine.artwork_fetches(), asked);
            assert!(world.engine.icon_fetches().is_empty());
        }
    }

    #[test]
    fn a_loaded_cover_shows_at_once_after_a_reload_and_in_a_second_tab() {
        let world = World::new(2);
        set_cover(&world);
        page_says(&world, "nowPlaying", PLAYING, "http://nas");
        assert!(shown(&world).is_none());
        wait_for_answers(&world);
        page_says(&world, "hello", "{}", "http://nas");
        page_says(&world, "nowPlaying", PLAYING, "http://nas");
        assert!(shown(&world).is_some());
        assert!(world.app.media_artwork(&world.hidden[1], COVER).is_some());
        world.pump();
        assert_eq!(world.engine.artwork_fetches().len(), 1);
    }

    #[test]
    fn a_refusal_that_arrives_just_after_loading_ends_is_asked_once_more() {
        let world = World::new(1);
        page_loads(&world, true);
        world.engine.set_icon(COVER, Vec::new());
        world.engine.hold_artwork();
        page_says(&world, "nowPlaying", PLAYING, "http://nas");
        assert!(shown(&world).is_none());
        page_loads(&world, false);
        world.engine.answer_held_artwork();
        wait_for_answers(&world);

        assert!(shown(&world).is_none());
        wait_for_answers(&world);
        assert_eq!(world.engine.artwork_fetches().len(), 2);
        assert!(shown(&world).is_none());
        assert_eq!(world.engine.artwork_fetches().len(), 2, "only once more");
    }

    #[test]
    fn a_page_that_stops_and_plays_again_is_still_the_same_page() {
        let world = World::new(1);
        set_cover(&world);
        world.engine.hold_artwork();
        page_says(&world, "nowPlaying", PLAYING, "http://nas");
        assert!(shown(&world).is_none());
        page_says(&world, "nowPlaying", "null", "http://nas");
        page_says(&world, "nowPlaying", PLAYING, "http://nas");
        assert!(shown(&world).is_none());
        world.engine.answer_held_artwork();
        wait_for_answers(&world);
        assert!(shown(&world).is_some());

        page_says(&world, "nowPlaying", "null", "http://nas");
        page_says(&world, "nowPlaying", PLAYING, "http://nas");
        assert!(shown(&world).is_some());
        assert_eq!(world.engine.artwork_fetches().len(), 1);
    }

    #[test]
    fn a_page_without_a_web_origin_asks_as_a_page_with_no_origin() {
        for origin in ["file://", "null", "chrome-extension://id"] {
            let world = World::new(1);
            set_cover(&world);
            page_says(&world, "nowPlaying", PLAYING, origin);
            assert!(shown(&world).is_none());
            let tab = world.engine_tab(&world.hidden[0]);
            let asked = vec![(tab, String::new(), COVER.to_owned())];
            assert_eq!(world.engine.artwork_fetches(), asked, "{origin}");
        }
    }

    #[test]
    fn a_closed_tab_asks_for_no_artwork_at_all() {
        let world = World::new(1);
        let id = world.hidden[0].clone();
        page_says(&world, "nowPlaying", PLAYING, "http://nas");
        let snapshot = world.app.store().snapshot();
        let profile = snapshot
            .tab(id.as_str())
            .expect("the tab")
            .profile_id
            .clone();
        let close = ardia_state::actions::Action::CloseTabs {
            tabs: vec![id.clone()],
            last_closes_window: false,
        };
        world.app.dispatch_quietly(close);
        world.pump();
        assert!(world.app.engine_tab(&id).is_none());
        assert!(world.app.artwork_of(&profile, &id, COVER).is_none());
        world.pump();
        assert!(world.engine.artwork_fetches().is_empty());
        assert!(world.engine.icon_fetches().is_empty());
    }

    #[test]
    fn artwork_asked_before_its_profile_has_an_engine_is_asked_again_later() {
        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_ui::mock::fresh_state(),
            ardia_state::ids::IdGen::with_launch("media-artwork"),
        ));
        let app = AppCoordinator::new(
            store,
            Arc::new(ardia_engine::MockBrowserEngine::started()),
            crate::coordinator::CoordinatorConfig::default(),
        );
        let profile = ProfileId::new("not-loaded-yet");
        let url = "https://i.ytimg.com/vi/a/hqdefault.jpg";
        let tab = TabId::new("t");
        assert!(app.artwork_of(&profile, &tab, url).is_none());
        app.pump();
        let mut bridge = app.bridge.lock();
        let art = (profile, url.to_owned());
        let page = bridge.artwork.page(&tab, "");
        assert!(
            bridge.artwork.resting.is_empty(),
            "no engine yet is not a failed artwork"
        );
        assert!(
            bridge
                .artwork
                .begin(&ArtworkRequest { art, page }, Instant::now()),
            "the next frame asks again"
        );
    }

    #[test]
    fn more_artwork_on_screen_than_the_cache_holds_is_not_fetched_every_repaint() {
        let mut cache = cache_with_a_page();
        let t0 = Instant::now();
        let image = decode_artwork(&encoded(4, 4, image::ImageFormat::Png)).expect("art");
        let shown: Vec<ArtworkRequest> = (0..=MAX_CACHED_ARTWORK)
            .map(|n| request(&format!("https://e/{n}")))
            .collect();
        let mut repaint = |now: Instant| {
            let mut fetches = 0;
            for art in &shown {
                if cache.get(&art.art).is_none() && cache.begin(art, now) {
                    fetches += 1;
                    cache.settle(art.clone(), Some(Arc::clone(&image)), now);
                }
            }
            fetches
        };
        assert_eq!(repaint(t0), shown.len(), "each artwork loads once");
        for frame in 1..10 {
            assert_eq!(
                repaint(t0 + Duration::from_millis(16 * frame)),
                0,
                "an artwork pushed out of the cache waits before it is fetched again"
            );
        }
        assert!(
            repaint(t0 + RETRY_ARTWORK_AFTER) > 0,
            "it is fetched again once the wait is over"
        );
    }

    #[test]
    fn the_cache_and_its_fetches_stay_bounded() {
        let mut cache = cache_with_a_page();
        let t0 = Instant::now();
        let started = (0..MAX_ARTWORK_FETCHES + 3)
            .filter(|n| cache.begin(&request(&format!("https://a/{n}")), t0))
            .count();
        assert_eq!(started, MAX_ARTWORK_FETCHES);
        let image = decode_artwork(&encoded(4, 4, image::ImageFormat::Png)).expect("art");
        for n in 0..MAX_CACHED_ARTWORK * 2 {
            cache.settle(
                request(&format!("https://b/{n}")),
                Some(Arc::clone(&image)),
                t0,
            );
        }
        assert_eq!(cache.len(), MAX_CACHED_ARTWORK);
        assert!(
            cache.get(&request("https://b/0").art).is_none(),
            "oldest goes first"
        );
        let shown = request(&format!("https://b/{MAX_CACHED_ARTWORK}"));
        for n in 0..MAX_CACHED_ARTWORK * 2 {
            assert!(
                cache.get(&shown.art).is_some(),
                "art on screen stays cached"
            );
            cache.settle(
                request(&format!("https://d/{n}")),
                Some(Arc::clone(&image)),
                t0,
            );
        }
        assert_eq!(cache.len(), MAX_CACHED_ARTWORK);
        for n in 0..MAX_FAILED_ARTWORK * 3 {
            cache.settle(request(&format!("https://c/{n}")), None, t0);
        }
        assert!(cache.resting.len() <= MAX_FAILED_ARTWORK);
        let recent = request(&format!("https://c/{}", MAX_FAILED_ARTWORK * 3 - 1));
        assert!(
            !cache.begin(&recent, t0),
            "a full failure list keeps the newest backoffs"
        );
    }
}
