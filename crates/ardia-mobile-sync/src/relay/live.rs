use std::io::{self, ErrorKind, Read, Write};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ed25519_dalek::SigningKey;
use parking_lot::{Condvar, Mutex};
use reqwest::Url;
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use serde::Deserialize;
use tungstenite::client::IntoClientRequest;
use tungstenite::http::HeaderValue;
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Message, WebSocket};

use super::http::{digest, signed};

const CONNECT_WAIT: Duration = Duration::from_secs(5);
const QUIET: Duration = Duration::from_secs(30);
const STEADY: Duration = Duration::from_secs(30);
const FIRST_RETRY: Duration = Duration::from_millis(500);
const LONGEST_RETRY: Duration = Duration::from_mins(1);
const APART: Duration = Duration::from_secs(3);
const LONGEST_MOVE: Duration = Duration::from_secs(5);
const MOST_FRAME_BYTES: usize = 1024 * 1024;

#[derive(Clone)]
pub struct LiveRelay {
    base: String,
    device_id: String,
    signing_key: SigningKey,
}

pub struct LiveWatch {
    stop: Arc<Stop>,
}

#[derive(Default)]
struct Stop {
    state: Mutex<StopState>,
    wake: Condvar,
}

#[derive(Default)]
struct StopState {
    stopped: bool,
    socket: Option<TcpStream>,
}

#[derive(Debug, PartialEq, Eq)]
enum Ended {
    Revoked,
    Moved(Duration),
    Dropped,
}

#[derive(Deserialize)]
struct Frame {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    jitter_ms: u64,
}

enum Socket {
    Plain(TcpStream),
    Tls(Box<StreamOwned<ClientConnection, TcpStream>>),
}

impl Read for Socket {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Plain(s) => s.read(buf),
            Self::Tls(s) => s.read(buf),
        }
    }
}

impl Write for Socket {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Self::Plain(s) => s.write(buf),
            Self::Tls(s) => s.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Plain(s) => s.flush(),
            Self::Tls(s) => s.flush(),
        }
    }
}

impl Stop {
    fn stop(&self) {
        let mut state = self.state.lock();
        state.stopped = true;
        if let Some(socket) = state.socket.take() {
            socket.shutdown(Shutdown::Both).ok();
        }
        self.wake.notify_all();
    }

    fn is_stopped(&self) -> bool {
        self.state.lock().stopped
    }

    fn hold(&self, socket: &TcpStream) -> io::Result<()> {
        let held = socket.try_clone()?;
        let mut state = self.state.lock();
        if state.stopped {
            return Err(ErrorKind::Interrupted.into());
        }
        state.socket = Some(held);
        Ok(())
    }

    fn release(&self) {
        self.state.lock().socket = None;
    }

    fn wait(&self, duration: Duration) {
        let deadline = Instant::now() + duration;
        let mut state = self.state.lock();
        while !state.stopped && !self.wake.wait_until(&mut state, deadline).timed_out() {}
    }
}

impl Drop for LiveWatch {
    fn drop(&mut self) {
        self.stop.stop();
    }
}

impl LiveRelay {
    pub(super) fn new(base: &str, device_id: &str, signing_key: SigningKey) -> Self {
        Self {
            base: base.to_owned(),
            device_id: device_id.to_owned(),
            signing_key,
        }
    }

    pub fn watch(&self, changed: impl Fn() + Send + 'static) -> io::Result<LiveWatch> {
        let stop = Arc::new(Stop::default());
        let watched = Arc::clone(&stop);
        let relay = self.clone();
        std::thread::Builder::new()
            .name("ardia-sync-live".into())
            .spawn(move || relay.run(&watched, &changed))?;
        Ok(LiveWatch { stop })
    }

    fn run(&self, stop: &Stop, changed: &dyn Fn()) {
        let mut retry = FIRST_RETRY;
        let mut pace = Pace::new(changed);
        while !stop.is_stopped() {
            let started = Instant::now();
            let ended = self
                .connect(stop)
                .map_or(Ended::Dropped, |(mut socket, timer)| {
                    listen(&mut socket, &timer, &mut pace)
                });
            stop.release();
            if started.elapsed() >= STEADY {
                retry = FIRST_RETRY;
            }
            let wait = match ended {
                Ended::Revoked => return,
                Ended::Moved(wait) => wait.max(retry),
                Ended::Dropped => retry,
            };
            pace.tell_if_waiting();
            stop.wait(wait);
            retry = (retry * 2).min(LONGEST_RETRY);
        }
    }

    fn connect(&self, stop: &Stop) -> Option<(WebSocket<Socket>, TcpStream)> {
        let mut url = Url::parse(&format!("{}/stream", self.base)).ok()?;
        let secure = url.scheme() == "https";
        let host = url.host_str()?.to_owned();
        let port = url.port_or_known_default()?;
        let tcp = (host.trim_matches(['[', ']']), port)
            .to_socket_addrs()
            .ok()?
            .find_map(|address| TcpStream::connect_timeout(&address, CONNECT_WAIT).ok())?;
        stop.hold(&tcp).ok()?;
        tcp.set_nodelay(true).ok()?;
        tcp.set_read_timeout(Some(CONNECT_WAIT)).ok()?;
        tcp.set_write_timeout(Some(CONNECT_WAIT)).ok()?;
        let timer = tcp.try_clone().ok()?;
        let (timestamp, signature) =
            signed(&self.signing_key, "GET", url.path(), &digest(&[])).ok()?;
        url.set_query(Some("replace=true"));
        url.set_scheme(if secure { "wss" } else { "ws" }).ok()?;
        let mut request = url.as_str().into_client_request().ok()?;
        for (name, value) in [
            ("x-ardia-device", &self.device_id),
            ("x-ardia-timestamp", &timestamp),
            ("x-ardia-signature", &signature),
        ] {
            request
                .headers_mut()
                .insert(name, HeaderValue::from_str(value).ok()?);
        }
        let socket = if secure {
            Socket::Tls(Box::new(encrypted(&host, tcp)?))
        } else {
            Socket::Plain(tcp)
        };
        let config = WebSocketConfig::default()
            .max_message_size(Some(MOST_FRAME_BYTES))
            .max_frame_size(Some(MOST_FRAME_BYTES));
        let (socket, _) =
            tungstenite::client::client_with_config(request, socket, Some(config)).ok()?;
        Some((socket, timer))
    }
}

#[expect(
    deprecated,
    reason = "reqwest already ships ring in the phone apps, and a second provider would only add size"
)]
fn encrypted(host: &str, tcp: TcpStream) -> Option<StreamOwned<ClientConnection, TcpStream>> {
    let roots = RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let config =
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .ok()?
            .with_root_certificates(roots)
            .with_no_client_auth();
    let name = ServerName::try_from(host.to_owned()).ok()?;
    let connection = ClientConnection::new(Arc::new(config), name).ok()?;
    Some(StreamOwned::new(connection, tcp))
}

struct Pace<'a> {
    changed: &'a dyn Fn(),
    told: Option<Instant>,
    waiting: bool,
}

impl<'a> Pace<'a> {
    fn new(changed: &'a dyn Fn()) -> Self {
        Self {
            changed,
            told: None,
            waiting: false,
        }
    }

    fn change(&mut self) {
        self.waiting = true;
        self.tell_if_due();
    }

    fn tell_if_due(&mut self) {
        if self.due_in().is_some_and(|wait| wait.is_zero()) {
            self.tell_if_waiting();
        }
    }

    fn tell_if_waiting(&mut self) {
        if self.waiting {
            self.waiting = false;
            self.told = Some(Instant::now());
            (self.changed)();
        }
    }

    fn due_in(&self) -> Option<Duration> {
        self.waiting.then(|| {
            self.told
                .map_or(Duration::ZERO, |told| APART.saturating_sub(told.elapsed()))
        })
    }
}

fn listen(socket: &mut WebSocket<Socket>, timer: &TcpStream, pace: &mut Pace) -> Ended {
    let mut asked = false;
    loop {
        pace.tell_if_due();
        let due = pace.due_in();
        let wait = due.unwrap_or(QUIET).max(Duration::from_millis(1));
        if timer.set_read_timeout(Some(wait)).is_err() {
            return Ended::Dropped;
        }
        match socket.read() {
            Ok(Message::Text(text)) => {
                asked = false;
                let Ok(frame) = serde_json::from_str::<Frame>(text.as_str()) else {
                    continue;
                };
                match frame.kind.as_str() {
                    "hello" | "op" | "compacted" | "key_rotated" => pace.change(),
                    "revoked" => {
                        (pace.changed)();
                        return Ended::Revoked;
                    }
                    "goaway" => {
                        let wait = Duration::from_millis(frame.jitter_ms).min(LONGEST_MOVE);
                        return Ended::Moved(wait);
                    }
                    _ => {}
                }
            }
            Ok(Message::Close(_)) => return Ended::Dropped,
            Ok(_) => asked = false,
            Err(tungstenite::Error::Io(error))
                if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
            {
                if due.is_some() {
                    continue;
                }
                let ping = Message::Text(r#"{"type":"ping"}"#.into());
                if asked || socket.send(ping).is_err() {
                    return Ended::Dropped;
                }
                asked = true;
            }
            Err(_) => return Ended::Dropped,
        }
    }
}
