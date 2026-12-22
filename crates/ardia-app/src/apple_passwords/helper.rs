use std::collections::VecDeque;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use futures::channel::oneshot;
use parking_lot::Mutex;
use serde_json::{Value, json};
use zeroize::Zeroizing;

use super::session::{Pairing, PairingError, Session, object};

pub const HOST_NAME: &str = "com.apple.passwordmanager";
const ORIGIN: &str = "chrome-extension://pejdijmoenmkgeppbflobdenhhabjlaj/";
const BROWSER: &str = "Ardia";
const MANIFEST_FOLDERS: [&str; 2] = [
    "/Library/Google/Chrome/NativeMessagingHosts",
    "/System/Cryptexes/App/Library/Google/Chrome/NativeMessagingHosts",
];
const MESSAGE_MAX: usize = 1 << 20;
const ENTRIES_MAX: usize = 1000;
const SITES_MAX: usize = 100;
const TEXT_MAX: usize = 1024;
const NOT_INCLUDED: &str = "Not Included";
const NO_LOGIN: &str = "Passwords\u{a0}not\u{a0}saved";

const HELLO_WAIT: Duration = Duration::from_secs(5);
const PAIRING_WAIT: Duration = Duration::from_secs(15);
const LIST_WAIT: Duration = Duration::from_secs(10);
const PASSWORD_WAIT: Duration = Duration::from_secs(120);
const KILLED_AT_LAUNCH: Duration = Duration::from_secs(2);

const PAIR: u64 = 2;
const LIST: u64 = 4;
const PASSWORD: u64 = 5;
const PASSWORDS_OFF: u64 = 9;
const SIGN_IN_AGAIN: u64 = 10;
const HELLO: u64 = 14;
const CANCEL_PAIRING: u64 = 19;

const STATUS_OK: u64 = 0;
const STATUS_NONE: u64 = 3;
const STATUS_SESSION_OVER: u64 = 9;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub user: String,
    pub sites: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    Missing,
    Refused,
    NotConnected,
    WrongCode,
    TimedOut,
    Replaced,
    Unreadable,
}

pub enum Ask {
    ShowCode,
    CheckCode(Zeroizing<String>),
    CancelCode,
    Logins { host: String },
    Password { host: String, user: String },
}

pub enum Answer {
    Done,
    Logins(Vec<Entry>),
    Password(Zeroizing<String>),
}

type Reply = Result<Answer, Problem>;
type Asked = (Ask, oneshot::Sender<Reply>);

enum Event {
    Ask(crate::counted::Counted<Asked>),
    Heard(u64, Value),
    Ended(u64),
}

#[derive(Default)]
struct Shared {
    connected: AtomicBool,
    refused: AtomicBool,
}

#[derive(Default)]
pub struct Helper {
    worker: Mutex<Option<Sender<Event>>>,
    shared: Arc<Shared>,
}

fn manifest_program(manifest: &Value) -> Option<PathBuf> {
    let path = manifest.get("path")?.as_str()?;
    (manifest.get("name")?.as_str()? == HOST_NAME
        && manifest.get("type")?.as_str()? == "stdio"
        && manifest
            .get("allowed_origins")?
            .as_array()?
            .iter()
            .any(|origin| origin.as_str() == Some(ORIGIN))
        && path.starts_with("/System/")
        && !path.contains("/../"))
    .then(|| PathBuf::from(path))
}

pub fn system_program() -> Option<PathBuf> {
    MANIFEST_FOLDERS.iter().find_map(|folder| {
        let file = Path::new(folder).join(format!("{HOST_NAME}.json"));
        manifest_program(&serde_json::from_slice(&std::fs::read(file).ok()?).ok()?)
            .filter(|program| program.is_file())
    })
}

impl Helper {
    pub fn connected(&self) -> bool {
        self.shared.connected.load(Ordering::Acquire)
    }

    pub fn refused(&self) -> bool {
        self.shared.refused.load(Ordering::Acquire)
    }

    pub async fn ask(&self, program: PathBuf, ask: Ask) -> Reply {
        let (answer, reply) = oneshot::channel();
        {
            let mut worker = self.worker.lock();
            let sender = worker.get_or_insert_with(|| {
                let (sender, events) = channel();
                let shared = self.shared.clone();
                let back = sender.clone();
                let carried = crate::counted::carried();
                let spawned = std::thread::Builder::new()
                    .name("apple-passwords".into())
                    .spawn(move || {
                        let _counting = carried.enter();
                        Worker::new(program, back, events, shared).run();
                    });
                if let Err(problem) = spawned {
                    log::error!("the Apple Passwords thread didn't start: {problem}");
                }
                sender
            });
            if sender
                .send(Event::Ask(crate::counted::Counted::new((ask, answer))))
                .is_err()
            {
                *worker = None;
                return Err(Problem::Missing);
            }
        }
        reply.await.unwrap_or(Err(Problem::Missing))
    }
}

struct Running {
    id: u64,
    child: Child,
    input: ChildStdin,
    started: Instant,
}

struct Worker {
    program: PathBuf,
    back: Sender<Event>,
    events: Receiver<Event>,
    waiting: VecDeque<crate::counted::Counted<Asked>>,
    shared: Arc<Shared>,
    running: Option<Running>,
    runs: u64,
    requests: u64,
    pairing: Option<(Pairing, String)>,
    session: Option<Session>,
}

fn read_frame(output: &mut impl Read) -> Option<Value> {
    let mut length = [0; 4];
    output.read_exact(&mut length).ok()?;
    let length = u32::from_le_bytes(length) as usize;
    if length > MESSAGE_MAX {
        return None;
    }
    let mut body = Zeroizing::new(vec![0; length]);
    output.read_exact(&mut body).ok()?;
    Some(serde_json::from_slice(&body).unwrap_or(Value::Null))
}

fn write_frame(input: &mut impl Write, message: &Value) -> std::io::Result<()> {
    let body = Zeroizing::new(message.to_string());
    let mut frame = Zeroizing::new(Vec::with_capacity(body.len() + 4));
    frame.extend((body.len() as u32).to_le_bytes());
    frame.extend(body.as_bytes());
    input.write_all(&frame)?;
    input.flush()
}

fn text(value: Option<&Value>) -> Option<&str> {
    value?
        .as_str()
        .filter(|text| text.len() <= TEXT_MAX && !text.contains('\0'))
}

fn listed(answer: &Value) -> Vec<&Value> {
    answer
        .get("Entries")
        .and_then(Value::as_array)
        .map(|entries| entries.iter().take(ENTRIES_MAX).collect())
        .unwrap_or_default()
}

fn entry_of(value: &Value) -> Option<Entry> {
    Some(Entry {
        user: text(value.get("USR"))
            .filter(|user| *user != NO_LOGIN)?
            .to_owned(),
        sites: value
            .get("sites")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(SITES_MAX)
            .filter_map(|site| text(Some(site)))
            .map(str::to_owned)
            .collect(),
    })
}

fn password_of(answer: &Value, user: &str) -> Option<Zeroizing<String>> {
    listed(answer)
        .into_iter()
        .find(|entry| text(entry.get("USR")) == Some(user))
        .and_then(|entry| text(entry.get("PWD")))
        .filter(|password| !password.is_empty() && *password != NOT_INCLUDED)
        .map(|password| Zeroizing::new(password.to_owned()))
}

impl Worker {
    fn new(
        program: PathBuf,
        back: Sender<Event>,
        events: Receiver<Event>,
        shared: Arc<Shared>,
    ) -> Self {
        Self {
            program,
            back,
            events,
            waiting: VecDeque::new(),
            shared,
            running: None,
            runs: 0,
            requests: 0,
            pairing: None,
            session: None,
        }
    }

    fn run(mut self) {
        loop {
            let next = match self.waiting.pop_front() {
                Some(next) => next,
                None => match self.events.recv() {
                    Ok(Event::Ask(request)) => request,
                    Ok(Event::Heard(run, message)) => {
                        self.pushed(run, &message);
                        continue;
                    }
                    Ok(Event::Ended(run)) => {
                        self.ended(run);
                        continue;
                    }
                    Err(_) => return self.stop(),
                },
            };
            next.run(|(ask, answer)| {
                if !answer.is_canceled() {
                    let _ = answer.send(self.answer(ask));
                }
            });
        }
    }

    fn answer(&mut self, ask: Ask) -> Reply {
        match ask {
            Ask::ShowCode => self.show_code(),
            Ask::CheckCode(code) => self.check_code(&code),
            Ask::CancelCode => {
                self.pairing = None;
                if let Some(running) = &mut self.running {
                    let _ = write_frame(&mut running.input, &json!({ "cmd": CANCEL_PAIRING }));
                }
                Ok(Answer::Done)
            }
            Ask::Logins { host } => {
                let body = json!({ "ACT": 5, "URL": host });
                let answer = self.sealed(LIST, "CmdGetLoginNames4URL", &host, &body, LIST_WAIT)?;
                Ok(Answer::Logins(
                    listed(&answer).into_iter().filter_map(entry_of).collect(),
                ))
            }
            Ask::Password { host, user } => {
                let body = json!({ "ACT": 2, "URL": host, "USR": user });
                let answer = self.sealed(
                    PASSWORD,
                    "CmdGetPassword4LoginName",
                    &host,
                    &body,
                    PASSWORD_WAIT,
                )?;
                password_of(&answer, &user)
                    .map(Answer::Password)
                    .ok_or(Problem::Unreadable)
            }
        }
    }

    fn show_code(&mut self) -> Reply {
        self.disconnect();
        let hello = self.exchange(json!({ "cmd": HELLO }), HELLO, None, HELLO_WAIT)?;
        let base64 = hello
            .pointer("/capabilities/shouldUseBase64")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let pairing = Pairing::new(base64);
        let sent = json!({ "QID": "m0", "PAKE": pairing.hello(), "HSTBRSR": BROWSER }).to_string();
        let reply = self.pair(sent)?;
        self.pairing = Some((pairing, reply));
        Ok(Answer::Done)
    }

    fn check_code(&mut self, code: &str) -> Reply {
        let (pairing, reply) = self.pairing.take().ok_or(Problem::NotConnected)?;
        let problem = |error| match error {
            PairingError::WrongCode => Problem::WrongCode,
            PairingError::Refused => Problem::Refused,
            PairingError::Unexpected => Problem::Unreadable,
        };
        let (sent, verifying) = pairing.answer(&reply, code).map_err(problem)?;
        let reply = self.pair(json!({ "QID": "m2", "PAKE": sent }).to_string())?;
        self.session = Some(verifying.finish(&reply).map_err(problem)?);
        self.shared.connected.store(true, Ordering::Release);
        Ok(Answer::Done)
    }

    fn pair(&mut self, message: String) -> Result<String, Problem> {
        let reply = self.exchange(
            json!({ "cmd": PAIR, "msg": message }),
            PAIR,
            None,
            PAIRING_WAIT,
        )?;
        reply
            .get("payload")
            .and_then(object)
            .and_then(|payload| payload.get("PAKE")?.as_str().map(str::to_owned))
            .ok_or(Problem::Unreadable)
    }

    fn sealed(
        &mut self,
        cmd: u64,
        name: &str,
        host: &str,
        body: &Value,
        wait: Duration,
    ) -> Result<Value, Problem> {
        let sealed = self
            .session
            .as_ref()
            .ok_or(Problem::NotConnected)?
            .seal(body)
            .ok_or(Problem::Unreadable)?;
        self.requests += 1;
        let request = self.requests;
        let message = json!({
            "cmd": cmd,
            "tabId": request,
            "frameId": 0,
            "url": host,
            "payload": json!({ "QID": name, "SMSG": sealed }).to_string(),
        });
        let reply = self.exchange(message, cmd, Some(request), wait)?;
        let payload = reply
            .get("payload")
            .and_then(object)
            .ok_or(Problem::Unreadable)?;
        let answer = self
            .session
            .as_ref()
            .ok_or(Problem::NotConnected)?
            .open(payload.get("SMSG").ok_or(Problem::Unreadable)?)
            .ok_or(Problem::Unreadable)?;
        match answer.get("STATUS").and_then(Value::as_u64) {
            Some(STATUS_OK | STATUS_NONE) => Ok(answer),
            Some(STATUS_SESSION_OVER) => {
                self.disconnect();
                Err(Problem::NotConnected)
            }
            _ => Err(Problem::Refused),
        }
    }

    fn exchange(
        &mut self,
        message: Value,
        cmd: u64,
        request: Option<u64>,
        wait: Duration,
    ) -> Result<Value, Problem> {
        self.start()?;
        let running = self.running.as_mut().ok_or(Problem::Missing)?;
        let run = running.id;
        if let Err(problem) = write_frame(&mut running.input, &message) {
            log::debug!("Apple's Passwords helper didn't take a request: {problem}");
        }
        let deadline = Instant::now() + wait;
        loop {
            match self
                .events
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                Ok(Event::Ask(next)) => {
                    self.waiting.push_back(next);
                    if request.is_some() {
                        return Err(Problem::Replaced);
                    }
                }
                Ok(Event::Heard(from, heard)) if from == run => {
                    if self.pushed(from, &heard) {
                        return Err(Problem::NotConnected);
                    }
                    let same_request = request.is_none()
                        || heard
                            .get("tabId")
                            .and_then(Value::as_u64)
                            .is_none_or(|tab| Some(tab) == request);
                    if heard.get("cmd").and_then(Value::as_u64) == Some(cmd) && same_request {
                        return Ok(heard);
                    }
                }
                Ok(Event::Heard(..)) => {}
                Ok(Event::Ended(from)) => {
                    self.ended(from);
                    if from == run {
                        return Err(if self.shared.refused.load(Ordering::Acquire) {
                            Problem::Refused
                        } else {
                            Problem::NotConnected
                        });
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    if request.is_none() {
                        self.stop();
                    }
                    return Err(Problem::TimedOut);
                }
                Err(RecvTimeoutError::Disconnected) => {
                    self.stop();
                    return Err(Problem::Missing);
                }
            }
        }
    }

    fn start(&mut self) -> Result<(), Problem> {
        if self.running.is_some() {
            return Ok(());
        }
        let mut child = Command::new(&self.program)
            .arg(ORIGIN)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|problem| {
                log::warn!("Apple's Passwords helper didn't start: {problem}");
                Problem::Missing
            })?;
        let (Some(input), Some(mut output)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(Problem::Missing);
        };
        self.runs += 1;
        let id = self.runs;
        let back = self.back.clone();
        let carried = crate::counted::carried();
        let reader = std::thread::Builder::new()
            .name("apple-passwords-read".into())
            .spawn(move || {
                let _counting = carried.enter();
                while let Some(message) = read_frame(&mut output) {
                    if back.send(Event::Heard(id, message)).is_err() {
                        return;
                    }
                }
                let _ = back.send(Event::Ended(id));
            });
        self.running = Some(Running {
            id,
            child,
            input,
            started: Instant::now(),
        });
        if reader.is_err() {
            self.stop();
            return Err(Problem::Missing);
        }
        Ok(())
    }

    fn pushed(&mut self, run: u64, message: &Value) -> bool {
        let over = self.running.as_ref().is_some_and(|now| now.id == run)
            && matches!(
                message.get("cmd").and_then(Value::as_u64),
                Some(PASSWORDS_OFF | SIGN_IN_AGAIN)
            );
        if over {
            self.disconnect();
        }
        over
    }

    fn ended(&mut self, run: u64) {
        if self.running.as_ref().is_none_or(|now| now.id != run) {
            return;
        }
        let Some(mut running) = self.running.take() else {
            return;
        };
        self.disconnect();
        let _ = running.child.kill();
        let status = running.child.wait().ok();
        if running.started.elapsed() < KILLED_AT_LAUNCH && status.is_some_and(killed) {
            log::warn!("macOS doesn't let this copy start Apple's Passwords helper");
            self.shared.refused.store(true, Ordering::Release);
        }
    }

    fn disconnect(&mut self) {
        self.session = None;
        self.pairing = None;
        self.shared.connected.store(false, Ordering::Release);
    }

    fn stop(&mut self) {
        self.disconnect();
        if let Some(mut running) = self.running.take() {
            let _ = running.child.kill();
            let _ = running.child.wait();
        }
    }
}

#[cfg(unix)]
fn killed(status: std::process::ExitStatus) -> bool {
    use std::os::unix::process::ExitStatusExt as _;
    status.signal() == Some(libc::SIGKILL)
}

#[cfg(not(unix))]
fn killed(_: std::process::ExitStatus) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(path: &str, origin: &str) -> Value {
        json!({
            "name": HOST_NAME, "type": "stdio", "path": path, "allowed_origins": [origin],
        })
    }

    #[test]
    fn only_apples_own_helper_for_its_own_extension_is_started() {
        let program = "/System/Library/CoreServices/Helper";
        assert_eq!(
            manifest_program(&manifest(program, ORIGIN)),
            Some(PathBuf::from(program))
        );
        for (path, origin) in [
            ("/tmp/Helper", ORIGIN),
            ("/System/../tmp/Helper", ORIGIN),
            (program, "chrome-extension://other/"),
        ] {
            assert_eq!(manifest_program(&manifest(path, origin)), None);
        }
    }

    #[test]
    fn frames_survive_the_round_trip_and_oversized_ones_end_the_stream() {
        let message = json!({ "cmd": 14, "text": "é" });
        let mut wire = Vec::new();
        write_frame(&mut wire, &message).unwrap();
        assert_eq!(read_frame(&mut wire.as_slice()), Some(message));
        let huge = (MESSAGE_MAX as u32 + 1).to_le_bytes();
        assert_eq!(read_frame(&mut huge.as_slice()), None);
        assert_eq!(read_frame(&mut [1, 0].as_slice()), None);
    }

    #[test]
    fn answers_keep_real_logins_and_never_a_placeholder_password() {
        let answer = json!({ "Entries": [
            { "USR": "ann", "sites": ["a.example", 3], "PWD": "secret" },
            { "USR": NO_LOGIN, "sites": [] },
            { "USR": "bob", "sites": [], "PWD": NOT_INCLUDED },
            { "sites": [] },
        ]});
        let users: Vec<Entry> = listed(&answer).into_iter().filter_map(entry_of).collect();
        assert_eq!(users.len(), 2);
        assert_eq!(users[0].sites, vec!["a.example".to_owned()]);
        assert_eq!(
            password_of(&answer, "ann").as_deref().map(String::as_str),
            Some("secret")
        );
        assert_eq!(password_of(&answer, "bob"), None);
        assert_eq!(password_of(&answer, "eve"), None);
    }
}
