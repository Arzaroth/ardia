use parking_lot::Mutex;

const WINDOW_NS: u64 = 60_000_000_000;
const PER_WINDOW: usize = 6;
static LIMITS: Mutex<[ReportLimit; 2]> = Mutex::new([ReportLimit::EMPTY; 2]);

#[derive(Clone, Copy)]
struct ReportLimit {
    at_ns: [u64; PER_WINDOW],
    next: usize,
    filled: usize,
    skipped: u64,
}

impl ReportLimit {
    const EMPTY: Self = Self {
        at_ns: [0; PER_WINDOW],
        next: 0,
        filled: 0,
        skipped: 0,
    };

    fn admit(&mut self, at_ns: u64) -> Option<u64> {
        if self.filled == PER_WINDOW && at_ns.saturating_sub(self.at_ns[self.next]) < WINDOW_NS {
            self.skipped = self.skipped.saturating_add(1);
            return None;
        }
        self.at_ns[self.next] = at_ns;
        self.next = (self.next + 1) % PER_WINDOW;
        self.filled = (self.filled + 1).min(PER_WINDOW);
        Some(std::mem::take(&mut self.skipped))
    }
}

pub(super) fn admit(missed_refresh: bool, at_ns: u64) -> Option<u64> {
    LIMITS.lock()[usize::from(missed_refresh)].admit(at_ns)
}

pub(super) fn reset() {
    *LIMITS.lock() = [ReportLimit::EMPTY; 2];
}

pub(super) fn bytes() -> usize {
    std::mem::size_of_val(&LIMITS)
}
