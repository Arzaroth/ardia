use std::io::{self, Write};

use serde_json::{Value, json};

pub const TRANSPORT_LOSS: &str = "Ardia.transportLoss";
const TRACE_DONE: &str = "Tracing.tracingComplete";

#[derive(Clone, Copy)]
pub struct Limits {
    pub events: usize,
    pub bytes: usize,
    pub kept_for_trace_end: usize,
}

pub const INSPECTION: Limits = Limits {
    events: 20_000,
    bytes: 64 * 1024 * 1024,
    kept_for_trace_end: 4 * 1024,
};

struct HeldEvent {
    method: Box<str>,
    params: Box<str>,
}

pub struct HeldEvents {
    limits: Limits,
    events: Vec<HeldEvent>,
    bytes: usize,
    lost: bool,
}

impl Default for HeldEvents {
    fn default() -> Self {
        Self::within(INSPECTION)
    }
}

impl HeldEvents {
    pub fn within(limits: Limits) -> Self {
        Self {
            limits,
            events: Vec::new(),
            bytes: 0,
            lost: false,
        }
    }

    pub fn lose(&mut self) {
        self.lost = true;
    }

    pub fn hold(&mut self, method: &str, params: &Value) {
        let (slots, bytes) = if method == TRACE_DONE {
            (self.limits.events, self.limits.bytes)
        } else {
            (
                self.limits.events - 1,
                self.limits.bytes - self.limits.kept_for_trace_end,
            )
        };
        let envelope = std::mem::size_of::<HeldEvent>() + method.len();
        let written = bytes
            .checked_sub(self.bytes + envelope)
            .filter(|_| self.events.len() < slots)
            .and_then(|room| written_within(params, room));
        let Some(params) = written else {
            self.lost = true;
            return;
        };
        self.bytes += envelope + params.len();
        self.events.push(HeldEvent {
            method: method.into(),
            params,
        });
    }

    pub fn take(&mut self) -> Taken {
        Taken(std::mem::replace(self, Self::within(self.limits)))
    }
}

pub type Events = Vec<(String, Value)>;

#[must_use]
pub struct Taken(HeldEvents);

impl Taken {
    pub async fn read(self) -> Events {
        self.read_with(parsed).await
    }

    async fn read_with(self, parse: fn(HeldEvents) -> Events) -> Events {
        let held = self.0;
        if held.events.is_empty() {
            return if held.lost { vec![loss()] } else { Vec::new() };
        }
        let (send, receive) = futures::channel::oneshot::channel();
        let job = move || {
            let _ = send.send(parse(held));
        };
        let token = crate::counted::token();
        if let Err(problem) = crate::counted::thread_under("ardia-devtools-events", token, job) {
            log::warn!("held DevTools events couldn't be read: {problem}");
        }
        receive.await.unwrap_or_else(|_| vec![loss()])
    }
}

fn loss() -> (String, Value) {
    (TRANSPORT_LOSS.to_owned(), json!({}))
}

fn parsed(held: HeldEvents) -> Events {
    let mut lost = held.lost;
    let mut events = Vec::with_capacity(held.events.len() + 1);
    for HeldEvent { method, params } in held.events {
        match serde_json::from_str(&params) {
            Ok(params) => events.push((method.into(), params)),
            Err(_) => lost = true,
        }
    }
    if lost {
        events.push(loss());
    }
    events
}

struct Room {
    text: Vec<u8>,
    left: usize,
}

impl Write for Room {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.left = self
            .left
            .checked_sub(bytes.len())
            .ok_or(io::ErrorKind::StorageFull)?;
        self.text.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn written_within(value: &Value, left: usize) -> Option<Box<str>> {
    let mut room = Room {
        text: Vec::new(),
        left,
    };
    serde_json::to_writer(&mut room, value).ok()?;
    String::from_utf8(room.text)
        .ok()
        .map(String::into_boxed_str)
}

#[cfg(test)]
mod tests;
