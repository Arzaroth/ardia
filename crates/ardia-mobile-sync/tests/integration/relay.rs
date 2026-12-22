#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use crate::common::START;
use ardia_mobile_sync::relay::{RelayFolder, checked_origin};
use ardia_mobile_sync::vault::Vault;
use ardia_mobile_sync::{
    CancelToken, ChainStatus, EngineOptions, FolderError, Limits, LocalBrowsing, LocalFile,
    MemoryStore, SyncEngine, SyncError, SyncFolder, SyncKeys,
};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use ed25519_dalek::{Signature, SigningKey};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const ROOT: [u8; 32] = [7; 32];
const SEED: [u8; 32] = [19; 32];
const FIRST: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaa";
const SECOND: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbb";

struct Request {
    target: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

fn signed_request(socket: &TcpStream, device: &str) -> Request {
    socket
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut input = BufReader::new(socket);
    let mut line = String::new();
    input.read_line(&mut line).unwrap();
    let (method, rest) = line.split_once(' ').unwrap();
    let (target, _) = rest.split_once(' ').unwrap();
    let mut headers = BTreeMap::new();
    for header in input.by_ref().lines() {
        let header = header.unwrap();
        if header.is_empty() {
            break;
        }
        let (name, value) = header.split_once(": ").unwrap();
        headers.insert(name.to_lowercase(), value.to_owned());
    }
    let mut body = vec![
        0;
        headers
            .get("content-length")
            .map_or(0, |v| v.parse().unwrap())
    ];
    input.read_exact(&mut body).unwrap();
    assert_eq!(headers["x-ardia-device"], device);
    let path = target.split('?').next().unwrap();
    let timestamp = &headers["x-ardia-timestamp"];
    let hash = format!("{:x}", Sha256::digest(&body));
    let message = format!("{method}\n{path}\n{timestamp}\n{hash}");
    let signature = URL_SAFE_NO_PAD
        .decode(&headers["x-ardia-signature"])
        .unwrap();
    SigningKey::from_bytes(&SEED)
        .verifying_key()
        .verify_strict(
            message.as_bytes(),
            &Signature::from_slice(&signature).unwrap(),
        )
        .unwrap();
    Request {
        target: format!("{method} {target}"),
        headers,
        body,
    }
}

fn relay(responses: Vec<(u16, Vec<u8>)>) -> (RelayFolder, Receiver<Request>) {
    let mut responses = responses.into_iter();
    serve("test-phone", move |_| {
        (responses.next().unwrap(), responses.len() == 0)
    })
}

fn serve(
    device: &'static str,
    mut respond: impl FnMut(&Request) -> ((u16, Vec<u8>), bool) + Send + 'static,
) -> (RelayFolder, Receiver<Request>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let (send, received) = channel();
    std::thread::spawn(move || {
        loop {
            let (mut stream, _) = listener.accept().unwrap();
            let request = signed_request(&stream, device);
            let ((status, bytes), last) = respond(&request);
            send.send(request).unwrap();
            write!(
                stream,
                "HTTP/1.1 {status} Relay\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                bytes.len()
            )
            .unwrap();
            stream.write_all(&bytes).unwrap();
            if last {
                break;
            }
        }
    });
    (
        RelayFolder::new(&origin, device, &ROOT, &SEED).unwrap(),
        received,
    )
}

fn json_reply(status: u16, value: &Value) -> (u16, Vec<u8>) {
    (status, serde_json::to_vec(value).unwrap())
}

fn hello(scope: &str) -> (u16, Vec<u8>) {
    json_reply(
        200,
        &json!({
            "log_epoch": 3, "key_epoch": 4,
            "scopes": { (scope): { "device_highest_seq": 9 } },
        }),
    )
}

fn page(ops: &[Value], more: bool) -> (u16, Vec<u8>) {
    json_reply(
        200,
        &json!({
            "log_epoch": 3, "head_seq": 7, "floor_seq": 0,
            "has_more": more, "ops": ops,
        }),
    )
}

fn op(seq: u64, id: &str, body: &[u8], inline: bool) -> Value {
    json!({
        "server_seq": seq, "file_id": id, "size_bytes": body.len(),
        "sha256": format!("{:x}", Sha256::digest(body)),
        "inline_b64": inline.then(|| STANDARD.encode(body)),
    })
}

#[test]
fn signed_pages_and_entitled_writes_use_the_enrolled_chain() {
    let keys = SyncKeys::from_entropy(&ROOT).unwrap();
    let chain = keys.chain_tag();
    let scope = keys.scope_tag("app");
    let inline = keys.seal(b"desktop", &scope, FIRST).unwrap();
    let blob = keys.seal(b"laptop", &scope, SECOND).unwrap();
    let (folder, received) = relay(vec![
        hello(&scope),
        page(&[op(2, FIRST, &inline, true)], true),
        page(&[op(7, SECOND, &blob, false)], false),
        (200, blob),
        json_reply(402, &json!({"error":"entitlement_required"})),
        json_reply(200, &json!({"token":"subscribed"})),
        json_reply(201, &json!({"server_seq":9,"file_id":FIRST})),
        json_reply(200, &json!({"ok":true})),
    ]);
    folder.verify_enrollment().unwrap();
    let vault = Vault {
        folder: &folder,
        keys: &keys,
        cancel: &CancelToken::new(),
        limits: Limits::default(),
        now: 0,
    };
    let listing = vault.read("app", &[]).unwrap().listing;
    assert_eq!(
        listing.files,
        [
            (FIRST.into(), "desktop".into()),
            (SECOND.into(), "laptop".into())
        ]
    );
    let path = format!("{chain}/{scope}/{FIRST}.nns");
    assert_eq!(folder.read(&path, 1), Err(FolderError::TooLarge));
    folder.write(&path, b"sealed").unwrap();
    folder.remove(&path).unwrap();
    let requests: Vec<_> = received.try_iter().collect();
    let base = format!("/v1/chains/{chain}");
    let ops = format!("{base}/scopes/{scope}/ops");
    assert_eq!(requests.len(), 8);
    assert_eq!(requests[0].target, format!("GET {base}/hello"));
    assert_eq!(
        requests[1].target,
        format!("GET {ops}?since=0&epoch=3&limit=200")
    );
    assert_eq!(
        requests[2].target,
        format!("GET {ops}?since=2&epoch=3&limit=200")
    );
    assert_eq!(
        requests[3].target,
        format!("GET {base}/scopes/{scope}/blobs/{SECOND}")
    );
    assert_eq!(
        requests[5].target,
        format!("POST {base}/billing/entitlement")
    );
    let public = SigningKey::from_bytes(&SEED).verifying_key();
    assert_eq!(
        serde_json::from_slice::<Value>(&requests[5].body).unwrap(),
        json!({"ed25519_pub": URL_SAFE_NO_PAD.encode(public.as_bytes())})
    );
    for push in [&requests[4], &requests[6]] {
        assert_eq!(push.target, format!("POST {ops}"));
        assert_eq!(push.headers["x-ardia-client-seq"], "10");
        assert_eq!(push.headers["x-ardia-cursor-seq"], "7");
        assert_eq!(push.headers["x-ardia-key-epoch"], "4");
        assert_eq!(push.headers["x-ardia-file-id"], FIRST);
        assert_eq!(
            push.headers["x-ardia-sha256"],
            format!("{:x}", Sha256::digest(b"sealed"))
        );
        assert_eq!(push.body, b"sealed");
    }
    assert!(!requests[4].headers.contains_key("x-ardia-entitlement"));
    assert_eq!(requests[6].headers["x-ardia-entitlement"], "subscribed");
    assert_eq!(requests[7].target, format!("DELETE {ops}"));
    assert_eq!(
        serde_json::from_slice::<Value>(&requests[7].body).unwrap(),
        json!({"file_ids":[FIRST]})
    );
}

#[test]
fn failed_pages_and_missing_blobs_do_not_become_empty_or_damaged_listings() {
    let keys = SyncKeys::from_entropy(&ROOT).unwrap();
    let scope = keys.scope_tag("app");
    let (folder, received) = relay(vec![
        hello(&scope),
        page(&[op(1, FIRST, b"a", true)], true),
        page(&[], true),
        json_reply(201, &json!({"server_seq":8,"file_id":SECOND})),
        page(&[op(7, FIRST, b"a", false)], false),
        json_reply(404, &json!({"error":"not_found"})),
        json_reply(
            200,
            &json!({"log_epoch":3,"head_seq":7,"floor_seq":7,"snapshot_id":FIRST,"has_more":false,"ops":[]}),
        ),
        json_reply(503, &json!({"error":"unavailable"})),
    ]);
    let vault = Vault {
        folder: &folder,
        keys: &keys,
        cancel: &CancelToken::new(),
        limits: Limits::default(),
        now: 0,
    };
    assert!(vault.read("app", &[]).is_err());
    folder
        .write(
            &format!("{}/{scope}/{SECOND}.nns", keys.chain_tag()),
            b"sealed",
        )
        .unwrap();
    assert!(vault.read("app", &[]).is_err());
    assert!(vault.read("app", &[]).is_err());
    let requests: Vec<_> = received.try_iter().collect();
    assert_eq!(requests.len(), 8);
    assert_eq!(requests[3].headers["x-ardia-cursor-seq"], "0");
    assert!(requests[4].target.contains("since=0&"));
    assert!(requests[7].target.ends_with(&format!("/blobs/{FIRST}")));
}

#[test]
fn relay_origins_require_tls_or_loopback_and_no_extra_url_components() {
    for invalid in [
        "http://example.com",
        "https://a@b",
        "https://host/path",
        "https://host?query",
        "https://host#fragment",
        "http://localhost@evil.example",
    ] {
        assert!(checked_origin(invalid).is_err(), "{invalid}");
    }
    assert_eq!(
        checked_origin("https://relay.example/").unwrap(),
        "https://relay.example"
    );
    assert_eq!(
        checked_origin("http://127.0.0.1:48317").unwrap(),
        "http://127.0.0.1:48317"
    );
}

#[test]
fn catch_up_never_retries_without_a_cursor_and_only_a_complete_pull_advances_it() {
    let keys = SyncKeys::from_entropy(&ROOT).unwrap();
    let scope = keys.scope_tag("app");
    let dir = format!("{}/{scope}", keys.chain_tag());
    let path = format!("{dir}/{SECOND}.nns");
    let stale = json_reply(409, &json!({"error":"catch_up_required","floor_seq":8}));
    let (folder, received) = relay(vec![
        hello(&scope),
        page(&[], false),
        stale.clone(),
        stale.clone(),
        page(&[], true),
        stale,
        json_reply(
            200,
            &json!({"log_epoch":3,"head_seq":8,"floor_seq":8,"snapshot_id":FIRST,"has_more":false,"ops":[]}),
        ),
        json_reply(201, &json!({"server_seq":9,"file_id":SECOND})),
    ]);
    folder.list(&dir).unwrap();
    assert!(folder.write(&path, b"sealed").is_err());
    assert!(folder.write(&path, b"sealed").is_err());
    assert!(folder.list(&dir).is_err());
    assert!(folder.write(&path, b"sealed").is_err());
    folder.list(&dir).unwrap();
    folder.write(&path, b"sealed").unwrap();
    let cursors: Vec<_> = received
        .try_iter()
        .filter(|request| request.target.starts_with("POST "))
        .map(|request| request.headers["x-ardia-cursor-seq"].clone())
        .collect();
    assert_eq!(cursors, ["7", "7", "7", "8"]);
}

fn compacted(snapshot: &str, floor: u64, head: u64, ops: &[Value]) -> (u16, Vec<u8>) {
    json_reply(
        200,
        &json!({
            "log_epoch": 3, "head_seq": head, "floor_seq": floor, "snapshot_id": snapshot,
            "has_more": false, "ops": ops,
        }),
    )
}

#[test]
fn a_later_listing_asks_only_for_newer_changes_and_keeps_the_earlier_files() {
    let keys = SyncKeys::from_entropy(&ROOT).unwrap();
    let scope = keys.scope_tag("app");
    let dir = format!("{}/{scope}", keys.chain_tag());
    let third = "c".repeat(26);
    let newer = json_reply(
        200,
        &json!({
            "log_epoch": 3, "head_seq": 9, "floor_seq": 0, "has_more": false,
            "ops": [op(9, SECOND, b"new", true)],
        }),
    );
    let (folder, received) = relay(vec![
        hello(&scope),
        page(&[op(7, FIRST, b"old", true)], false),
        newer,
        (200, b"old".to_vec()),
        compacted(&third, 9, 9, &[]),
        compacted(&third, 9, 9, &[]),
        compacted(&third, 9, 9, &[]),
    ]);
    let names = |entries: Vec<ardia_mobile_sync::FolderEntry>| -> Vec<String> {
        entries.into_iter().map(|entry| entry.name).collect()
    };
    let file = |id: &str| format!("{id}.nns");
    assert_eq!(names(folder.list(&dir).unwrap()), [file(FIRST)]);
    assert_eq!(
        names(folder.list(&dir).unwrap()),
        [file(FIRST), file(SECOND)]
    );
    assert_eq!(
        folder
            .read(&format!("{dir}/{}", file(SECOND)), 100)
            .unwrap(),
        b"new"
    );
    assert_eq!(
        folder.read(&format!("{dir}/{}", file(FIRST)), 100).unwrap(),
        b"old"
    );
    assert_eq!(names(folder.list(&dir).unwrap()), [file(&third)]);
    assert_eq!(names(folder.list(&dir).unwrap()), [file(&third)]);
    let since: Vec<_> = received
        .try_iter()
        .filter_map(|request| Some(request.target.split_once("since=")?.1.to_owned()))
        .map(|rest| rest.split('&').next().unwrap().to_owned())
        .collect();
    assert_eq!(since, ["0", "7", "9", "0", "9"]);
}

#[expect(
    clippy::result_large_err,
    reason = "tungstenite fixes the handshake callback's error type"
)]
fn live_relay(
    sessions: Vec<Vec<&'static str>>,
) -> (
    RelayFolder,
    Receiver<BTreeMap<String, String>>,
    Receiver<()>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let (send, opened) = channel();
    let (closed, gone) = channel();
    std::thread::spawn(move || {
        for frames in sessions {
            let (stream, _) = listener.accept().unwrap();
            let mut seen = BTreeMap::new();
            let mut socket = tungstenite::accept_hdr(
                stream,
                |request: &tungstenite::handshake::server::Request, response| {
                    seen.insert("target".to_owned(), request.uri().to_string());
                    for (name, value) in request.headers() {
                        seen.insert(name.to_string(), value.to_str().unwrap().to_owned());
                    }
                    Ok(response)
                },
            )
            .unwrap();
            send.send(seen).unwrap();
            for frame in frames {
                if frame == "drop" {
                    break;
                }
                if frame == "hold" {
                    while socket.read().is_ok() {}
                    closed.send(()).unwrap();
                    break;
                }
                socket
                    .send(tungstenite::Message::Text(frame.into()))
                    .unwrap();
            }
        }
    });
    (
        RelayFolder::new(&origin, "test-phone", &ROOT, &SEED).unwrap(),
        opened,
        gone,
    )
}

const HELLO: &str = r#"{"type":"hello","log_epoch":3}"#;
const OP: &str = r#"{"type":"op","scope_tag":"x","server_seq":8}"#;
const LONG_ENOUGH: Duration = Duration::from_secs(10);

#[test]
fn a_live_connection_is_signed_and_reports_each_change_until_it_is_dropped() {
    let (folder, opened, gone) = live_relay(vec![vec![
        HELLO,
        r#"{"type":"pong","server_time_ms":1}"#,
        "not json",
        OP,
        OP,
        OP,
        "hold",
    ]]);
    let (send, changes) = channel();
    let watch = folder.live().watch(move || send.send(()).unwrap()).unwrap();
    let request = opened.recv_timeout(LONG_ENOUGH).unwrap();
    let chain = SyncKeys::from_entropy(&ROOT)
        .unwrap()
        .chain_tag()
        .to_owned();
    let path = format!("/v1/chains/{chain}/stream");
    assert_eq!(request["target"], format!("{path}?replace=true"));
    assert_eq!(request["x-ardia-device"], "test-phone");
    let message = format!(
        "GET\n{path}\n{}\n{:x}",
        request["x-ardia-timestamp"],
        Sha256::digest(b"")
    );
    let signature = URL_SAFE_NO_PAD
        .decode(&request["x-ardia-signature"])
        .unwrap();
    SigningKey::from_bytes(&SEED)
        .verifying_key()
        .verify_strict(
            message.as_bytes(),
            &Signature::from_slice(&signature).unwrap(),
        )
        .unwrap();
    changes.recv_timeout(LONG_ENOUGH).unwrap();
    changes.recv_timeout(LONG_ENOUGH).unwrap();
    assert!(changes.try_recv().is_err(), "a burst is one more notice");
    drop(watch);
    gone.recv_timeout(LONG_ENOUGH).unwrap();
    assert!(changes.recv_timeout(LONG_ENOUGH).is_err());
}

#[test]
fn a_live_connection_reconnects_after_a_drop_and_ends_once_the_phone_is_removed() {
    let (folder, opened, _gone) = live_relay(vec![
        vec![HELLO, "drop"],
        vec![HELLO, r#"{"type":"goaway","jitter_ms":1}"#],
        vec![r#"{"type":"revoked"}"#],
    ]);
    let (send, changes) = channel();
    let _watch = folder.live().watch(move || send.send(()).unwrap()).unwrap();
    for _ in 0..3 {
        opened.recv_timeout(LONG_ENOUGH).unwrap();
        changes.recv_timeout(LONG_ENOUGH).unwrap();
    }
    assert_eq!(
        changes.recv_timeout(LONG_ENOUGH),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
    );
}

const PROFILE: &str = "personalaaaaaaaaaaaaaaaa";

fn retirement_relay(
    device: &'static str,
    mut intercept: impl FnMut(&Request) -> Option<((u16, Vec<u8>), bool)> + Send + 'static,
) -> (RelayFolder, Receiver<Request>) {
    let keys = SyncKeys::from_entropy(&ROOT).unwrap();
    let app = keys.scope_tag("app");
    let profile = keys.scope_tag(&format!("p:{PROFILE}"));
    let mac = "macaaaaaaaaaaaaaaaaaaaaaaa";
    let data = json!({
        "v":1, "kind":"log", "device":mac, "seq":1, "at":START,
        "ops":[{"k":format!("prof:{PROFILE}"),"h":format!("0muorpc00.0001.{mac}"),"v":{"n":"Personal","d":true}}]
    });
    let sealed = keys.seal(data.to_string().as_bytes(), &app, FIRST).unwrap();
    let mut scopes = BTreeMap::from([(app.clone(), vec![op(1, FIRST, &sealed, true)])]);
    let mut leaves = [
        json_reply(503, &json!({"error":"unavailable"})),
        json_reply(401, &json!({"error":"invalid_signature"})),
        json_reply(200, &json!({"ok":true,"enrolled_children":[]})),
        json_reply(401, &json!({"error":"unauthorized"})),
    ]
    .into_iter();
    let mut conflict = true;
    serve(device, move |request| {
        if let Some(reply) = intercept(request) {
            return reply;
        }
        if request.target.ends_with("/hello") {
            return (hello(&app), false);
        }
        if request.target.starts_with("DELETE ") {
            return (leaves.next().unwrap(), leaves.len() == 0);
        }
        let (_, rest) = request.target.split_once("/scopes/").unwrap();
        let (scope, _) = rest.split_once('/').unwrap();
        let ops = scopes.entry(scope.to_owned()).or_default();
        if request.target.starts_with("GET ") {
            let since: usize = request
                .target
                .split_once("since=")
                .and_then(|(_, rest)| rest.split('&').next()?.parse().ok())
                .unwrap();
            let newer = json!({
                "log_epoch": 3, "head_seq": ops.len(), "floor_seq": 0,
                "has_more": false, "ops": ops.get(since..).unwrap_or_default(),
            });
            return (json_reply(200, &newer), false);
        }
        let id = &request.headers["x-ardia-file-id"];
        if scope == profile && conflict {
            conflict = false;
            return (
                json_reply(409, &json!({"error":"catch_up_required"})),
                false,
            );
        }
        let seq = ops.len() as u64 + 1;
        ops.push(op(seq, id, &request.body, true));
        (
            json_reply(201, &json!({"server_seq":seq,"file_id":id})),
            false,
        )
    })
}

fn open_phone(device: &str, folder: RelayFolder) -> (impl Fn() -> SyncEngine, Arc<MemoryStore>) {
    let folder = Arc::new(folder);
    let store = Arc::new(MemoryStore::new());
    SyncEngine::prepare_fresh(&*store, device, &[]).unwrap();
    let files = store.clone();
    let open = move || {
        SyncEngine::new(
            device,
            &ROOT,
            folder.clone(),
            "relay:test",
            files.clone(),
            EngineOptions {
                now: Arc::new(|| START),
                ..EngineOptions::default()
            },
        )
        .unwrap()
    };
    (open, store)
}

#[test]
fn stop_treats_only_confirmed_revocation_as_already_gone() {
    let device = "revoked-phone";
    let (deny, denials) = channel();
    let (folder, received) = retirement_relay(device, move |_| {
        let (code, last) = denials.try_recv().ok()?;
        Some((json_reply(401, &json!({"error":code})), last))
    });
    let (open, store) = open_phone(device, folder);
    let local = LocalBrowsing::default();
    let mut engine = open();
    engine.cycle(&local, false, None).unwrap();
    engine
        .add_bookmark("https://queued.example/", "Saved", PROFILE)
        .unwrap();
    let snapshot = store.raw(LocalFile::Snapshot.name()).unwrap();
    deny.send(("unauthorized", false)).unwrap();
    assert_eq!(
        engine.cycle(&local, false, None).unwrap().status,
        ChainStatus::Unavailable
    );
    deny.send(("invalid_signature", false)).unwrap();
    assert!(!engine.stop(&local, None).unwrap());
    deny.send(("unauthorized", true)).unwrap();
    assert!(engine.stop(&local, None).unwrap());
    assert!(engine.stop(&local, None).unwrap());
    assert_eq!(store.raw(LocalFile::Snapshot.name()), Some(snapshot));
    assert!(store.raw(LocalFile::State.name()).is_some());
    assert!(
        received
            .try_iter()
            .all(|r| !r.target.starts_with("DELETE "))
    );
}

#[test]
fn stop_after_refused_upload_retries_only_the_signed_delete() {
    for code in ["payment_required", "entitlement_required"] {
        let device = "expired-phone";
        let (deny, denials) = channel();
        let mut leaves = 0;
        let (folder, received) = retirement_relay(device, move |request| {
            if request.target.ends_with("/billing/entitlement") {
                return Some((
                    json_reply(200, &json!({"active":false,"token":null})),
                    false,
                ));
            }
            if request.target.starts_with("DELETE ") {
                leaves += 1;
                return Some(if leaves == 1 {
                    (json_reply(503, &json!({"error":"unavailable"})), false)
                } else {
                    (json_reply(200, &json!({"ok":true})), true)
                });
            }
            if request.target.starts_with("POST ") && denials.try_recv().is_ok() {
                return Some((json_reply(402, &json!({"error":code})), false));
            }
            None
        });
        let (open, store) = open_phone(device, folder);
        let local = LocalBrowsing::default();
        let mut engine = open();
        engine.cycle(&local, false, None).unwrap();
        engine
            .add_bookmark("https://queued.example/", "Saved", PROFILE)
            .unwrap();
        let snapshot = store.raw(LocalFile::Snapshot.name()).unwrap();
        deny.send(()).unwrap();
        assert!(engine.stop(&local, None).is_err());
        assert_eq!(
            engine.cycle(&local, false, None).unwrap_err(),
            SyncError::Retired
        );
        drop(engine);
        assert!(open().stop(&local, None).unwrap());
        assert_eq!(store.raw(LocalFile::Snapshot.name()), Some(snapshot));
        assert!(store.raw(LocalFile::State.name()).is_some());
        let keys = SyncKeys::from_entropy(&ROOT).unwrap();
        let leave = format!("DELETE /v1/chains/{}/devices/{device}", keys.chain_tag());
        let requests: Vec<_> = received.try_iter().map(|r| r.target).collect();
        let (sync, deletes) = requests.split_at(requests.len() - 2);
        assert_eq!(deletes, [leave.clone(), leave]);
        assert_eq!(
            sync.last().unwrap().ends_with("/billing/entitlement"),
            code == "entitlement_required"
        );
    }
}

#[test]
fn stop_publishes_edits_and_retirement_then_retries_only_signed_leave_after_restart() {
    let (folder, received) = retirement_relay("test-phone", |_| None);
    let (open, store) = open_phone("test-phone", folder);
    let local = LocalBrowsing::default();
    let mut engine = open();
    engine.cycle(&local, false, None).unwrap();
    engine
        .add_bookmark("https://queued.example/", "Saved", PROFILE)
        .unwrap();
    engine
        .send(
            "https://sent.example/",
            "Sent",
            "desktop",
            PROFILE,
            "queued",
            None,
        )
        .unwrap();
    assert!(engine.stop(&local, None).is_err());
    assert!(store.raw(LocalFile::Journal.name()).is_some());
    assert!(engine.stop(&local, None).is_err());
    assert!(store.raw(LocalFile::State.name()).is_some());
    assert_eq!(
        engine.cycle(&local, false, None).unwrap_err(),
        SyncError::Retired
    );
    drop(engine);
    let mut resumed = open();
    assert!(resumed.stop(&local, None).is_err());
    assert!(store.raw(LocalFile::State.name()).is_some());
    assert!(resumed.stop(&local, None).unwrap());
    assert!(resumed.stop(&local, None).unwrap());
    assert!(store.raw(LocalFile::State.name()).is_some());
    drop(resumed);
    assert!(open().stop(&local, None).unwrap());
    let keys = SyncKeys::from_entropy(&ROOT).unwrap();
    let requests: Vec<_> = received.try_iter().collect();
    let (sync, leaves) = requests.split_at(requests.len() - 4);
    for request in leaves {
        assert_eq!(
            request.target,
            format!("DELETE /v1/chains/{}/devices/test-phone", keys.chain_tag())
        );
        assert_eq!(request.body, Vec::<u8>::new());
    }
    let mut written = BTreeMap::new();
    let profile = keys.scope_tag(&format!("p:{PROFILE}"));
    let mut rejected = false;
    for request in sync.iter().filter(|r| r.target.starts_with("POST ")) {
        let scope = request
            .target
            .split("/scopes/")
            .nth(1)
            .unwrap()
            .split('/')
            .next()
            .unwrap();
        if scope == profile && !rejected {
            rejected = true;
            continue;
        }
        let data = keys
            .open(&request.body, scope, &request.headers["x-ardia-file-id"])
            .unwrap();
        let log: ardia_sync_merge::LogFile = serde_json::from_slice(&data).unwrap();
        for op in log.ops {
            written.insert(op.k, op.v);
        }
    }
    assert!(written["dev:test-phone"].is_null());
    assert!(
        written
            .iter()
            .any(|(k, v)| k.starts_with("bm:") && v["u"] == "https://queued.example/")
    );
    assert_eq!(written["send:queued"]["u"], "https://sent.example/");
}
