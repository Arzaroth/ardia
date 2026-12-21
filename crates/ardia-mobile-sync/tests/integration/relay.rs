#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use ardia_mobile_sync::relay::{RelayFolder, checked_origin};
use ardia_mobile_sync::vault::Vault;
use ardia_mobile_sync::{CancelToken, FolderError, Limits, SyncFolder, SyncKeys};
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

fn signed_request(socket: &TcpStream) -> Request {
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
    assert_eq!(headers["x-ardia-device"], "test-phone");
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
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let (send, received) = channel();
    std::thread::spawn(move || {
        for (status, bytes) in responses {
            let (mut stream, _) = listener.accept().unwrap();
            send.send(signed_request(&stream)).unwrap();
            write!(
                stream,
                "HTTP/1.1 {status} Relay\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                bytes.len()
            )
            .unwrap();
            stream.write_all(&bytes).unwrap();
        }
    });
    (
        RelayFolder::new(&origin, "test-phone", &ROOT, &SEED).unwrap(),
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
    assert!(!requests[3].headers.contains_key("x-ardia-cursor-seq"));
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
