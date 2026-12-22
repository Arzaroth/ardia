use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, TrySendError};
use std::sync::{Arc, Weak};
use std::time::Duration;

use serde_json::{Map, Value};

use super::{CaptureOptions, Client, Consent, Msg};

#[derive(Default)]
pub(super) struct History {
    generation: u64,
    last_identity_reset: u64,
    clearing: usize,
}

pub(crate) struct Reset<'a>(&'a Client);

impl Reset<'_> {
    pub(crate) fn replace_install_id(&self) -> String {
        self.0.rotate_install_id()
    }
}

impl Drop for Reset<'_> {
    fn drop(&mut self) {
        self.0.history.write().clearing -= 1;
    }
}

impl Client {
    pub fn clear_local(&self) {
        if let Some(done) = self.enqueue_local_clear() {
            let _ = done.recv_timeout(Duration::from_secs(2));
        }
    }

    pub(super) fn enqueue_local_clear(&self) -> Option<mpsc::Receiver<()>> {
        let _pause = self.changing_history(false);
        let (ack, done) = mpsc::sync_channel(1);
        match self.tx.try_send(Msg::ClearLocal(ack.clone())) {
            Ok(()) => {}
            Err(TrySendError::Disconnected(_)) => return None,
            Err(TrySendError::Full(clear)) => {
                let tx = self.tx.clone();
                let on_their_way = self.clears_on_their_way.clone();
                on_their_way.fetch_add(1, Ordering::AcqRel);
                let handed_over = std::thread::Builder::new()
                    .name("ardia-telemetry-clear".into())
                    .spawn(move || {
                        if tx.send(clear).is_ok() {
                            on_their_way.fetch_sub(1, Ordering::AcqRel);
                        }
                    });
                if handed_over.is_err() {
                    self.tx.send(Msg::ClearLocal(ack)).ok()?;
                    self.clears_on_their_way.fetch_sub(1, Ordering::AcqRel);
                }
            }
        }
        Some(done)
    }

    pub fn replace_install_id(&self) -> String {
        self.resetting_identity().replace_install_id()
    }

    pub(crate) fn resetting_identity(&self) -> Reset<'_> {
        self.changing_history(true)
    }

    fn changing_history(&self, reset_identity: bool) -> Reset<'_> {
        let mut history = self.history.write();
        history.generation += 1;
        if reset_identity {
            history.last_identity_reset = history.generation;
        }
        history.clearing += 1;
        Reset(self)
    }

    pub(super) fn event_delivery(
        &self,
        deferred: Option<Delivery>,
        sharing: bool,
    ) -> (Option<String>, Delivery) {
        let saved = self.saved.lock();
        let mut delivery = deferred.unwrap_or_else(|| Delivery {
            local: true,
            watch: saved.watch_report_now(crate::ids::now_ms()),
        });
        if !sharing {
            delivery.watch = None;
        }
        (saved.install_id(), delivery)
    }
}

impl super::Worker {
    pub(super) fn clear_if_still_owed(&mut self) {
        if self.client.clears_on_their_way.load(Ordering::Acquire) > 0 {
            self.local.clear();
        }
    }
}

pub(super) struct Delivery {
    pub(super) local: bool,
    pub(super) watch: Option<String>,
}

pub struct DeferredCapture {
    client: Weak<Client>,
    generation: u64,
    consent: Option<Consent>,
}

impl DeferredCapture {
    pub fn try_current() -> Option<Self> {
        crate::scope::here(|scope| {
            let current = scope.client.try_read()?;
            let client = current.as_ref()?;
            let history = client.history.try_read()?;
            if history.clearing != 0 {
                return None;
            }
            Some(Self {
                client: Arc::downgrade(client),
                generation: history.generation,
                consent: crate::consent::try_consent_now(),
            })
        })
    }

    pub fn at_frame(self, at: i64) -> impl FnOnce(&'static str, &Map<String, Value>) + Send {
        let watch = self.client.upgrade().and_then(|client| {
            let saved = client.saved.try_lock()?;
            if saved.number("watchStartedAt")? > at
                || saved.epoch().as_deref() != Some(self.consent.as_ref()?.epoch())
            {
                return None;
            }
            saved.watch_report_now(at)
        });
        move |event, props| self.capture(event, props, at, watch)
    }

    fn capture(
        self,
        event: &'static str,
        props: &Map<String, Value>,
        at: i64,
        watch: Option<String>,
    ) {
        let Some(client) = self.client.upgrade() else {
            return;
        };
        let history = client.history.read();
        if self.generation < history.last_identity_reset {
            return;
        }
        client.scope.run(|| {
            client.capture_event(
                event,
                props,
                self.consent.as_ref(),
                CaptureOptions {
                    at: Some(at),
                    ..Default::default()
                },
                Some(Delivery {
                    local: self.generation == history.generation,
                    watch,
                }),
            );
        });
    }
}
