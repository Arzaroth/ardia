pub const WEBKIT_ERROR_DOMAIN: &str = "WebKitErrorDomain";
pub const RESTRICTED_PORT: i64 = 103;

const RESTRICTED_PORTS: &[u16] = &[
    0, 1, 7, 9, 11, 13, 15, 17, 19, 20, 21, 22, 23, 25, 37, 42, 43, 53, 69, 77, 79, 87, 95, 101,
    102, 103, 104, 109, 110, 111, 113, 115, 117, 119, 123, 135, 137, 139, 143, 161, 179, 389, 427,
    465, 512, 513, 514, 515, 526, 530, 531, 532, 540, 548, 554, 556, 563, 587, 601, 636, 989, 990,
    993, 995, 1719, 1720, 1723, 2049, 3659, 4045, 4190, 5060, 5061, 6000, 6566, 6665, 6666, 6667,
    6668, 6669, 6679, 6697, 10080,
];

pub fn is_restricted_port(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| {
        matches!(u.scheme(), "http" | "https")
            && u.port()
                .is_some_and(|port| RESTRICTED_PORTS.contains(&port))
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BlockPage {
    RestrictedPort,
    Strict,
}

struct Pending<N> {
    navigation: N,
    url: String,
    kind: BlockPage,
}

pub struct PendingBlockPages<N> {
    pages: Vec<Pending<N>>,
    fallback_available: bool,
}

impl<N> Default for PendingBlockPages<N> {
    fn default() -> Self {
        Self {
            pages: Vec::new(),
            fallback_available: false,
        }
    }
}

impl<N: std::ops::Deref> PendingBlockPages<N> {
    pub fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }

    pub fn sent(&mut self, navigation: N, url: &str, kind: BlockPage) {
        self.pages.push(Pending {
            navigation,
            url: url.to_owned(),
            kind,
        });
        self.fallback_available = true;
    }

    fn matches(&self, navigation: Option<*const N::Target>, url: &str) -> bool {
        match navigation {
            Some(id) => self.pages.iter().any(|p| std::ptr::eq(&*p.navigation, id)),
            None => self.fallback_available && self.pages.last().is_some_and(|p| p.url == url),
        }
    }

    pub fn allows(&mut self, navigation: Option<*const N::Target>, url: &str) -> bool {
        let allowed = self.matches(navigation, url);
        self.fallback_available = false;
        allowed
    }

    pub fn failed(&mut self, navigation: &N::Target) {
        if self
            .pages
            .last()
            .is_some_and(|p| std::ptr::eq(&*p.navigation, navigation))
        {
            self.fallback_available = false;
        }
        self.pages
            .retain(|p| !std::ptr::eq(&*p.navigation, navigation));
    }

    pub fn committed_strict_url(&mut self, navigation: Option<&N::Target>) -> Option<String> {
        self.fallback_available = false;
        self.pages.drain(..).find_map(|page| {
            let committed = navigation.is_some_and(|n| std::ptr::eq(&*page.navigation, n));
            (page.kind == BlockPage::Strict && committed).then_some(page.url)
        })
    }

    pub fn clear(&mut self) {
        self.pages.clear();
        self.fallback_available = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_page_passes_belong_to_live_navigations() {
        let url = "http://127.0.0.1:1/";
        let ids = [0u8; 6];
        for mut sequence in 0..7usize.pow(5) {
            let mut pages = PendingBlockPages::default();
            let mut live = [false; 5];
            for step in 0..5 {
                let event = sequence % 7;
                sequence /= 7;
                let oldest = live.iter().position(|&sent| sent).unwrap_or(step);
                let newest = live.iter().rposition(|&sent| sent).unwrap_or(step);
                match event {
                    0 => {
                        pages.sent(&ids[step], url, BlockPage::RestrictedPort);
                        live[step] = true;
                    }
                    1 | 2 => {
                        let id = if event == 1 { oldest } else { newest };
                        assert_eq!(pages.allows(Some(&ids[id]), url), live[id]);
                    }
                    3 => assert!(!pages.allows(Some(&ids[5]), url)),
                    4 => {
                        assert_eq!(pages.committed_strict_url(Some(&ids[newest])), None);
                        live.fill(false);
                    }
                    5 => {
                        pages.clear();
                        live.fill(false);
                    }
                    _ => {
                        pages.failed(&ids[oldest]);
                        live[oldest] = false;
                    }
                }
                assert_eq!(pages.is_empty(), !live.contains(&true));
                for (id, &expected) in live.iter().enumerate() {
                    assert_eq!(pages.matches(Some(&ids[id]), url), expected);
                }
            }
        }

        let mut pages = PendingBlockPages::default();
        pages.sent(&ids[0], url, BlockPage::RestrictedPort);
        assert!(pages.allows(None, url));
        assert!(!pages.allows(None, url));
        pages.sent(&ids[1], "https://blocked.example/", BlockPage::Strict);
        assert!(!pages.allows(None, url));
        assert!(pages.allows(Some(&ids[1]), "https://blocked.example/"));
        assert_eq!(
            pages.committed_strict_url(Some(&ids[1])).as_deref(),
            Some("https://blocked.example/")
        );
        assert!(pages.is_empty());
    }
}
