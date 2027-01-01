use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use parking_lot::Mutex;
use state::sync_api::{S3Form, S3Secret};
use state::sync_engine::Transport;
use state::sync_engine::scope::TransportError;
use state::sync_engine::sync_core::SyncKeys;
use zeroize::Zeroizing;

use super::super::vault::Vault;
use super::listing::{error_code, parse_page};
use super::sign::{EMPTY_PAYLOAD_SHA256, Request, Signer, hex, hmac_sha256};
use super::*;

const KEY_ID: &str = "ardia-test-key";
const SECRET: &str = "ardia-test-secret";
const BUCKET: &str = "sync-bucket";

#[derive(Default)]
pub(super) struct Bucket {
    pub(super) objects: Mutex<BTreeMap<String, Vec<u8>>>,
    page_size: AtomicUsize,
    pub(super) failing_lists: AtomicBool,
    pub(super) refusing_deletes: AtomicBool,
    pub(super) ignoring_prefixes: AtomicBool,
    pub(super) uploading_late: AtomicBool,
    pub(super) on_list: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    on_put: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    leave_on_delete: Mutex<Option<Arc<Access>>>,
    requests: Mutex<Vec<String>>,
}

pub(super) fn serve() -> (Arc<Bucket>, String) {
    let bucket = Arc::new(Bucket::default());
    bucket.page_size.store(2, Ordering::SeqCst);
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let endpoint = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let shared = bucket.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let bucket = shared.clone();
            std::thread::spawn(move || connection(stream, &bucket));
        }
    });
    (bucket, endpoint)
}

fn connection(stream: TcpStream, bucket: &Bucket) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut writer = stream;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let mut headers = BTreeMap::new();
        loop {
            let mut header = String::new();
            reader.read_line(&mut header).unwrap();
            let header = header.trim_end();
            if header.is_empty() {
                break;
            }
            if let Some((name, value)) = header.split_once(':') {
                headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
            }
        }
        let length = headers
            .get("content-length")
            .and_then(|len| len.parse().ok())
            .unwrap_or(0);
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        let mut parts = line.split_whitespace();
        let method = parts.next().unwrap_or_default().to_owned();
        let target = parts.next().unwrap_or_default().to_owned();
        bucket.requests.lock().push(format!("{method} {target}"));
        let (status, reply) = answer(bucket, &method, &target, &headers, body);
        let head = method == "HEAD";
        let text = format!(
            "HTTP/1.1 {status} X\r\ncontent-length: {}\r\n\r\n",
            if head { 0 } else { reply.len() }
        );
        writer.write_all(text.as_bytes()).unwrap();
        if !head {
            writer.write_all(&reply).unwrap();
        }
    }
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() + 1 {
            out.push(u8::from_str_radix(&text[i + 1..i + 3], 16).unwrap());
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

fn error(status: u16, code: &str) -> (u16, Vec<u8>) {
    (
        status,
        format!("<?xml version=\"1.0\"?><Error><Code>{code}</Code></Error>").into_bytes(),
    )
}

fn answer(
    bucket: &Bucket,
    method: &str,
    target: &str,
    headers: &BTreeMap<String, String>,
    body: Vec<u8>,
) -> (u16, Vec<u8>) {
    let signed_by_us = headers
        .get("authorization")
        .is_some_and(|auth| auth.contains(&format!("Credential={KEY_ID}/")));
    if !signed_by_us {
        return error(403, "InvalidAccessKeyId");
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut segments = path.trim_start_matches('/').splitn(2, '/');
    if segments.next() != Some(BUCKET) {
        return error(404, "NoSuchBucket");
    }
    let key = segments.next().map(decode).unwrap_or_default();
    let query: BTreeMap<String, String> = query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .filter_map(|pair| pair.split_once('='))
        .map(|(name, value)| (decode(name), decode(value)))
        .collect();
    if method == "PUT" {
        let hook = bucket.on_put.lock().take();
        if let Some(hook) = hook {
            hook();
        }
    }
    let mut objects = bucket.objects.lock();
    match method {
        "PUT" => {
            objects.insert(key, body);
            (200, Vec::new())
        }
        "HEAD" | "GET" if !key.is_empty() => match objects.get(&key) {
            Some(data) => (
                200,
                if method == "GET" {
                    data.clone()
                } else {
                    Vec::new()
                },
            ),
            None => error(404, "NoSuchKey"),
        },
        "DELETE" if bucket.refusing_deletes.load(Ordering::SeqCst) => error(403, "AccessDenied"),
        "DELETE" => {
            if bucket.uploading_late.swap(false, Ordering::SeqCst) {
                objects.insert(format!("{key}-late"), b"sealed".to_vec());
            }
            objects.remove(&key);
            if let Some(access) = bucket.leave_on_delete.lock().take() {
                access.leave();
            }
            (204, Vec::new())
        }
        "GET" => {
            let meanwhile = bucket.on_list.lock().take();
            if let Some(meanwhile) = meanwhile {
                meanwhile();
            }
            if bucket.failing_lists.load(Ordering::SeqCst) {
                return error(500, "InternalError");
            }
            let ignoring = bucket.ignoring_prefixes.load(Ordering::SeqCst);
            let prefix = query
                .get("prefix")
                .filter(|_| !ignoring)
                .cloned()
                .unwrap_or_default();
            let after = query.get("continuation-token").cloned().unwrap_or_default();
            let folders = query.contains_key("delimiter");
            let mut keys = Vec::new();
            let mut prefixes = Vec::new();
            for key in objects.keys().filter(|k| k.starts_with(&prefix)) {
                if folders && let Some(slash) = key[prefix.len()..].find('/') {
                    let folder = key[..prefix.len() + slash + 1].to_owned();
                    if !prefixes.contains(&folder) {
                        prefixes.push(folder);
                    }
                } else if key.as_str() > after.as_str() {
                    keys.push(key.clone());
                }
            }
            let page_size = bucket.page_size.load(Ordering::SeqCst);
            let truncated = keys.len() > page_size;
            keys.truncate(page_size);
            let contents: String = keys
                .iter()
                .map(|key| {
                    format!(
                        "<Contents><Key>{}</Key><LastModified>2026-12-01T10:00:00.000Z</LastModified><Size>{}</Size></Contents>",
                        key.replace('&', "&amp;"),
                        objects[key].len()
                    )
                })
                .collect();
            let common: String = prefixes
                .iter()
                .map(|p| format!("<CommonPrefixes><Prefix>{p}</Prefix></CommonPrefixes>"))
                .collect();
            let next = if truncated {
                format!(
                    "<NextContinuationToken>{}</NextContinuationToken>",
                    keys.last().unwrap()
                )
            } else {
                String::new()
            };
            (
                200,
                format!(
                    "<?xml version=\"1.0\"?><ListBucketResult><IsTruncated>{truncated}</IsTruncated>{contents}{common}{next}</ListBucketResult>"
                )
                .into_bytes(),
            )
        }
        _ => error(405, "MethodNotAllowed"),
    }
}

pub(super) fn form(endpoint: &str) -> S3Form {
    S3Form {
        endpoint: endpoint.to_owned(),
        region: "auto".into(),
        bucket: BUCKET.into(),
        prefix: "/laptops/".into(),
        access_key_id: KEY_ID.into(),
        secret_access_key: S3Secret(Zeroizing::new(SECRET.into())),
    }
}

fn store(endpoint: &str) -> S3 {
    S3::new(
        S3Settings::from_form(&form(endpoint)).unwrap(),
        Zeroizing::new(SECRET.into()),
    )
}

#[test]
fn hmac_matches_rfc_4231() {
    assert_eq!(
        hex(&hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    );
    assert_eq!(
        hex(&hmac_sha256(
            &[0xaa; 131],
            b"Test Using Larger Than Block-Size Key - Hash Key First"
        )),
        "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
    );
}

#[test]
fn signatures_match_the_aws_signature_v4_examples() {
    let signer = Signer {
        access_key_id: "AKIAIOSFODNN7EXAMPLE",
        secret_access_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
        region: "us-east-1",
        amz_date: "20130524T000000Z",
    };
    let object = signer.authorization(&Request {
        method: "GET",
        canonical_uri: "/test.txt",
        query: &[],
        headers: &[
            ("Host".into(), "examplebucket.s3.amazonaws.com".into()),
            ("Range".into(), "bytes=0-9".into()),
            ("x-amz-content-sha256".into(), EMPTY_PAYLOAD_SHA256.into()),
            ("x-amz-date".into(), "20130524T000000Z".into()),
        ],
        payload_sha256: EMPTY_PAYLOAD_SHA256,
    });
    assert_eq!(
        object,
        "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, \
         SignedHeaders=host;range;x-amz-content-sha256;x-amz-date, \
         Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
    );
    let listing = signer.authorization(&Request {
        method: "GET",
        canonical_uri: "/",
        query: &[
            ("prefix".into(), "J".into()),
            ("max-keys".into(), "2".into()),
        ],
        headers: &[
            ("host".into(), "examplebucket.s3.amazonaws.com".into()),
            ("x-amz-content-sha256".into(), EMPTY_PAYLOAD_SHA256.into()),
            ("x-amz-date".into(), "20130524T000000Z".into()),
        ],
        payload_sha256: EMPTY_PAYLOAD_SHA256,
    });
    assert!(
        listing.ends_with(
            "Signature=34b48302e7b5fa45bde8084f4b7868a86f0a534bc59db6670ed5711ef69dc6f7"
        )
    );
}

#[test]
fn a_truncated_listing_without_a_token_is_never_read_as_complete() {
    let truncated = "<ListBucketResult><IsTruncated>true</IsTruncated></ListBucketResult>";
    assert_eq!(parse_page(truncated), None);
    assert_eq!(parse_page("<html>captive portal</html>"), None);
    for cut_off in [
        "<ListBucketResult><IsTruncated>false</IsTruncated>",
        "<ListBucketResult><IsTruncated>false</IsTruncated><Contents>",
        "<ListBucketResult><IsTruncated>false</IsTruncated><Contents></ListBucketResult>",
        "<ListBucketResult><CommonPrefixes><Prefix>a/</Prefix></ListBucketResult>",
        "<ListBucketResult><IsTruncated>true</ListBucketResult>",
        "<ListBucketResult><IsTruncated>true&</IsTruncated></ListBucketResult>",
    ] {
        assert_eq!(parse_page(cut_off), None, "{cut_off}");
    }
    assert_eq!(
        parse_page("<ListBucketResult><IsTruncated>false</IsTruncated></ListBucketResult>\n"),
        Some(Default::default())
    );
    let page = parse_page(
        "<ListBucketResult><IsTruncated>false</IsTruncated><Contents><Key>a&amp;b&#x2F;c</Key>\
         <LastModified>2026-12-01T10:00:00.000Z</LastModified><Size>3</Size></Contents>\
         </ListBucketResult>",
    )
    .unwrap();
    assert_eq!(page.objects[0].key, "a&b/c");
    assert_eq!(page.next, None);
    assert_eq!(
        error_code("<Error><Code>NoSuchBucket</Code></Error>").as_deref(),
        Some("NoSuchBucket")
    );
}

#[test]
fn the_form_accepts_only_safe_endpoints_and_names() {
    let mut good = form("https://abc.r2.cloudflarestorage.com/");
    let settings = S3Settings::from_form(&good).unwrap();
    assert_eq!(settings.endpoint, "https://abc.r2.cloudflarestorage.com");
    assert_eq!(settings.prefix, "laptops/");
    assert!(S3Settings::from_form(&form("http://localhost:9000")).is_ok());
    assert!(S3Settings::from_form(&form("http://nas.lan:9000")).is_err());
    assert!(S3Settings::from_form(&form("https://user:pw@host")).is_err());
    good.bucket = "Bad_Bucket".into();
    assert!(S3Settings::from_form(&good).is_err());
    assert_eq!(
        S3Settings::from_form(&good).unwrap_err().fields,
        [S3Field::Bucket]
    );
    let mut climbing = form("https://host");
    climbing.prefix = "a/../b".into();
    assert!(S3Settings::from_form(&climbing).is_err());
    let mut blank = form("https://host");
    blank.secret_access_key = S3Secret(Zeroizing::new("  ".into()));
    assert!(S3Settings::from_form(&blank).is_err());
}

#[test]
fn oversized_records_are_reported_for_both_remote_stores() {
    use state::sync::SyncDoc;
    use state::sync_api::{google_drive_location, s3_location};
    use state::sync_engine::{ScopeState, SyncRecord, format_hlc};

    let mut scope = ScopeState::default();
    let stamp = format_hlc(1, 0, "local");
    scope.put_record(
        "tabs:local",
        SyncRecord {
            h: stamp.clone(),
            v: serde_json::json!([]),
            o: ("local".into(), 1),
        },
    );
    scope.skipped_oversized.insert("tabs:local".into(), stamp);
    let scopes = crate::Scopes::from([(crate::APP_SCOPE.into(), scope)]);
    for (folder, count) in [
        (google_drive_location("account"), Some(1)),
        (s3_location("bucket"), Some(1)),
        ("local".into(), None),
    ] {
        let doc = SyncDoc {
            enabled: true,
            folder: Some(folder.clone()),
            ..SyncDoc::default()
        };
        let skipped = crate::summary::oversized_by_kind(&doc, &scopes);
        assert_eq!(skipped.get("tab list").copied(), count, "{folder}");
    }
}

#[test]
fn records_round_trip_through_a_bucket_and_the_chain_cleans_up() {
    let (bucket, endpoint) = serve();
    let keys = Arc::new(SyncKeys::new(&[7; 32]));
    let vault = Vault::remote(keys.clone(), Box::new(store(&endpoint)));
    assert!(!vault.chain_exists());
    vault.create_chain().unwrap();
    assert!(vault.chain_exists());
    let ids: Vec<String> = (0..3)
        .map(|n| vault.write("app", &format!("{{\"n\":{n}}}")).unwrap())
        .collect();
    let listing = vault.read("app", &[]).unwrap();
    assert_eq!(listing.files.len(), 3);
    assert!(listing.damaged.is_empty() && listing.pending.is_empty());
    assert!(
        bucket
            .objects
            .lock()
            .keys()
            .all(|key| key.starts_with("laptops/ardia-sync-v1/"))
    );
    assert!(
        bucket
            .requests
            .lock()
            .iter()
            .any(|request| request.contains("continuation-token="))
    );
    vault.remove("app", &ids[..1]).unwrap();
    assert_eq!(vault.read("app", &[]).unwrap().present.len(), 2);
    let again = Vault::remote(keys, Box::new(store(&endpoint)));
    assert_eq!(again.read("app", &ids[1..]).unwrap().files.len(), 0);
    assert_eq!(store(&endpoint).chains().unwrap().len(), 1);
    vault.delete_chain().unwrap();
    assert!(bucket.objects.lock().is_empty());
}

#[test]
fn quitting_before_a_bucket_write_leaves_the_marker_alone() {
    let (bucket, endpoint) = serve();
    let vault = Vault::remote(
        Arc::new(SyncKeys::new(&[7; 32])),
        Box::new(store(&endpoint)),
    );
    vault.create_chain().unwrap();
    let before = bucket.objects.lock().clone();
    let access = Access::default();
    access.leave();
    let result = vault.write_while(&access, "app", "{}");
    assert_eq!(*bucket.objects.lock(), before);
    assert!(matches!(result, Err(TransportError::Cancelled)));
}

#[test]
fn quitting_during_a_bucket_delete_stops_before_the_next_one() {
    let (bucket, endpoint) = serve();
    let vault = Vault::remote(
        Arc::new(SyncKeys::new(&[7; 32])),
        Box::new(store(&endpoint)),
    );
    vault.create_chain().unwrap();
    let ids = [
        vault.write("app", "{}").unwrap(),
        vault.write("app", "{}").unwrap(),
    ];
    let access = Arc::new(Access::default());
    *bucket.leave_on_delete.lock() = Some(access.clone());
    let result = vault.remove_while(&access, "app", &ids);
    assert_eq!(vault.read("app", &[]).unwrap().present.len(), 1);
    assert!(matches!(result, Err(TransportError::Cancelled)));
}

#[test]
fn a_read_that_runs_out_of_time_leaves_the_rest_for_the_next_cycle() {
    let (_, endpoint) = serve();
    let keys = Arc::new(SyncKeys::new(&[7; 32]));
    let vault = |time: Duration| {
        let mut store = store(&endpoint);
        store.at = Instant::now() + time;
        Vault::remote(keys.clone(), Box::new(store))
    };
    let whole = vault(CYCLE_LIMIT);
    whole.create_chain().unwrap();
    for n in 0..5 {
        whole.write("app", &format!("{{\"n\":{n}}}")).unwrap();
    }
    let late = vault(READ_RESERVE).read("app", &[]).unwrap();
    assert_eq!((late.files.len(), late.pending.len()), (0, 5));
    assert_eq!((late.present.len(), late.damaged.len()), (5, 0));
    let next = vault(CYCLE_LIMIT).read("app", &[]).unwrap();
    assert_eq!((next.files.len(), next.pending.len()), (5, 0));
}

#[test]
fn a_failed_listing_is_an_error_and_never_an_empty_scope() {
    let (bucket, endpoint) = serve();
    let vault = Vault::remote(
        Arc::new(SyncKeys::new(&[7; 32])),
        Box::new(store(&endpoint)),
    );
    vault.create_chain().unwrap();
    vault.write("app", "{}").unwrap();
    bucket.failing_lists.store(true, Ordering::SeqCst);
    assert!(matches!(
        vault.read("app", &[]),
        Err(TransportError::Unreadable(_))
    ));
}

#[test]
fn wrong_keys_and_missing_buckets_say_so() {
    let (_, endpoint) = serve();
    assert_eq!(store(&endpoint).check(), Ok(()));
    let mut stranger = S3Settings::from_form(&form(&endpoint)).unwrap();
    stranger.access_key_id = "someone-else".into();
    assert_eq!(
        S3::new(stranger, Zeroizing::new(SECRET.into())).check(),
        Err(Problem::Access)
    );
    assert_eq!(S3Refusal::from(Problem::NoBucket).fields, [S3Field::Bucket]);
    assert_eq!(
        S3Refusal::from(Problem::WrongRegion).fields,
        [S3Field::Region]
    );
    assert!(S3Refusal::from(Problem::Unavailable).fields.is_empty());
    let mut elsewhere = S3Settings::from_form(&form(&endpoint)).unwrap();
    elsewhere.bucket = "another-bucket".into();
    assert_eq!(
        S3::new(elsewhere, Zeroizing::new(SECRET.into())).check(),
        Err(Problem::NoBucket)
    );
}

#[test]
fn choosing_s3_keeps_its_settings_until_another_location_replaces_them() {
    use state::sync_api::s3_location_id;
    let (bucket, endpoint) = serve();
    let machine = crate::tests::mac("S3 Choice");
    let saved = |id: &str| S3Settings::load(machine.data.path(), id).unwrap().is_some();
    let mut stranger = form(&endpoint);
    stranger.access_key_id = "someone-else".into();
    assert_eq!(
        machine.engine.choose_s3(&stranger),
        Err(S3Refusal::new(
            Problem::Access.to_string(),
            &[S3Field::AccessKeyId, S3Field::SecretAccessKey]
        ))
    );
    let first = machine.engine.choose_s3(&form(&endpoint)).unwrap();
    let first_id = s3_location_id(&first).unwrap().to_owned();
    assert!(saved(&first_id));
    let second = machine.engine.choose_s3(&form(&endpoint)).unwrap();
    let second_id = s3_location_id(&second).unwrap().to_owned();
    assert!(!saved(&first_id) && saved(&second_id));
    let info = machine.engine.folder_info(Some(&second));
    assert!(info.exists && info.writable && !info.has_sync_data);
    machine.engine.turn_on(&second).unwrap();
    assert!(
        bucket
            .objects
            .lock()
            .keys()
            .any(|key| key.ends_with("/chain"))
    );
    assert!(machine.engine.folder_info(Some(&second)).has_sync_data);
}

fn s3_files(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.contains("s3-") && name != "sync-s3-cleanup")
        .collect();
    if let Ok(pending) = std::fs::read_dir(dir.join("sync-s3-cleanup")) {
        names.extend(pending.map(|entry| entry.unwrap().file_name().into_string().unwrap()));
    }
    names.sort();
    names
}

#[test]
fn a_location_chosen_during_the_bucket_check_wins_over_s3() {
    let (bucket, endpoint) = serve();
    let machine = crate::tests::mac("S3 Late");
    let elsewhere = crate::tests::tmp();
    let folder = elsewhere.path().to_str().unwrap().to_owned();
    let (engine, picked) = (machine.engine.clone(), folder.clone());
    *bucket.on_list.lock() = Some(Box::new(move || engine.set_folder(&picked)));
    let refusal = machine.engine.choose_s3(&form(&endpoint)).unwrap_err();
    assert!(refusal.message.contains("changed"), "{}", refusal.message);
    assert_eq!(machine.engine.published().folder, Some(folder));
    assert_eq!(s3_files(machine.data.path()), Vec::<String>::new());
}

#[test]
fn a_location_still_being_saved_wins_over_s3() {
    let (bucket, endpoint) = serve();
    let machine = crate::tests::mac("S3 Unsaved");
    let engine = machine.engine.clone();
    *bucket.on_list.lock() = Some(Box::new(move || {
        engine.doc.lock().folder = Some("/unsaved/elsewhere".into());
    }));
    let refusal = machine.engine.choose_s3(&form(&endpoint)).unwrap_err();
    assert!(refusal.message.contains("changed"), "{}", refusal.message);
    let folder = machine.engine.doc.lock().folder.clone();
    assert_eq!(folder.as_deref(), Some("/unsaved/elsewhere"));
    assert_eq!(s3_files(machine.data.path()), Vec::<String>::new());
}

#[test]
fn the_previous_location_keeps_its_keys_until_the_disk_confirms_the_new_one() {
    use state::sync_api::{google_drive_location, s3_location_id};
    let (_bucket, endpoint) = serve();
    let disk = Arc::new(crate::crash_tests::FaultFs::default());
    let machine = crate::tests::mac_with_fs("S3 Unconfirmed", disk.clone());
    let engine = &machine.engine;
    let saved = |id: &str| S3Settings::load(machine.data.path(), id).unwrap().is_some();
    let first = engine.choose_s3(&form(&endpoint)).unwrap();
    disk.failing_dirs.store(true, Ordering::SeqCst);
    let second = engine.choose_s3(&form(&endpoint)).unwrap();
    let ids = [&first, &second].map(|location| s3_location_id(location).unwrap());
    assert!(ids.into_iter().all(saved));
    disk.failing_dirs.store(false, Ordering::SeqCst);
    engine.set_folder(&google_drive_location("someone"));
    assert!(!ids.into_iter().any(saved));
    disk.failing_dirs.store(true, Ordering::SeqCst);
    engine.choose_s3(&form(&endpoint)).unwrap();
    assert_eq!(engine.pending_drive_cleanup().as_deref(), Some("someone"));
}

#[test]
fn an_s3_location_that_cannot_be_saved_leaves_the_previous_one_alone() {
    let (_bucket, endpoint) = serve();
    let disk = Arc::new(crate::crash_tests::FaultFs::default());
    let machine = crate::tests::mac_with_fs("S3 Full Disk", disk.clone());
    let first = machine.engine.choose_s3(&form(&endpoint)).unwrap();
    let before = s3_files(machine.data.path());
    assert!(!before.is_empty());
    disk.fail(true);
    assert!(machine.engine.choose_s3(&form(&endpoint)).is_err());
    machine.engine.set_folder("/somewhere/else");
    disk.fail(false);
    assert_eq!(machine.engine.published().folder, Some(first));
    assert_eq!(s3_files(machine.data.path()), before);
}

#[test]
fn local_files_stay_out_of_a_bucket() {
    use crate::local_files::{LocalFiles, Received, Refusal};
    let (bucket, endpoint) = serve();
    let [home, data, folder] = std::array::from_fn(|_| crate::tests::tmp());
    let notes = home.path().join("notes.txt");
    std::fs::write(&notes, b"plain words").unwrap();
    let url = url::Url::from_file_path(&notes).unwrap().to_string();
    let keys = Arc::new(SyncKeys::new(&[7; 32]));
    let plain = Arc::new(crate::vault::PlainFolders);
    let local = Vault::new(folder.path(), keys.clone(), plain);
    let remote = Vault::remote(keys, Box::new(store(&endpoint)));
    let [in_folder, in_bucket] = [&local, &remote].map(|vault| {
        vault.create_chain().unwrap();
        LocalFiles {
            vault,
            data_dir: data.path(),
            home: Some(home.path().to_owned()),
        }
    });
    let record = in_folder.send("p:one", &url).unwrap();
    let before = bucket.objects.lock().len();
    assert_eq!(in_bucket.send("p:one", &url), Err(Refusal::TryLater));
    assert_eq!(bucket.objects.lock().len(), before);
    assert!(matches!(
        in_bucket.receive("p:one", &record),
        Received::Waiting
    ));
}

#[test]
fn turning_on_never_starts_beside_bucket_data_that_was_not_shown() {
    let chains = |bucket: &Bucket| {
        let objects = bucket.objects.lock();
        objects.keys().filter(|key| key.ends_with("/chain")).count()
    };
    for (case, data_shown, refused) in [
        ("holds data", false, Some("recovery phrase")),
        ("is down", false, Some("")),
        ("is empty", false, None),
        ("holds a deleted sync", false, None),
        ("was shown with data", true, None),
    ] {
        let (bucket, endpoint) = serve();
        let other = Vault::remote(
            Arc::new(SyncKeys::new(&[7; 32])),
            Box::new(store(&endpoint)),
        );
        if case != "is empty" {
            other.create_chain().unwrap();
        }
        if case == "holds a deleted sync" {
            other.delete_chain().unwrap();
        }
        let machine = crate::tests::mac(case);
        let location = machine.engine.choose_s3(&form(&endpoint)).unwrap();
        bucket
            .failing_lists
            .store(case == "is down", Ordering::SeqCst);
        let before = chains(&bucket);
        let answer = if data_shown {
            machine.engine.turn_on(&location)
        } else {
            machine.engine.turn_on_in_empty(&location)
        };
        match refused {
            None => assert_eq!(answer, Ok(()), "{case}"),
            Some(why) => {
                let said = answer.expect_err(case).text();
                assert!(said.contains(why), "{case}: {said}");
            }
        }
        let started = refused.is_none();
        assert_eq!(chains(&bucket), before + usize::from(started), "{case}");
        assert_eq!(machine.engine.enabled(), started, "{case}");
        assert_eq!(machine.engine.recovery_words().is_some(), started, "{case}");
    }
}

#[test]
fn changing_location_during_chain_creation_cannot_enable_the_old_bucket() {
    let (bucket, endpoint) = serve();
    let machine = crate::tests::mac("S3 setup");
    let engine = machine.engine.clone();
    let location = engine.choose_s3(&form(&endpoint)).unwrap();
    *bucket.on_put.lock() = Some(Box::new(move || engine.set_folder("/other")));
    assert!(machine.engine.turn_on(&location).is_err());
    assert!(!machine.engine.enabled());
    assert_eq!(machine.engine.doc.lock().folder.as_deref(), Some("/other"));
    assert!(bucket.objects.lock().is_empty());
}

#[test]
fn saving_settings_needs_a_durable_directory_entry() {
    let dir = crate::tests::tmp();
    let id = state::sync_engine::sync_core::new_file_id().unwrap();
    let path = S3Settings::path(dir.path(), &id).unwrap();
    let _fail = ::fs::durable::refuse_folder_sync_after_writing(&path);
    assert!(S3Settings::default().save(dir.path(), &id).is_err());
}

#[test]
fn redirects_and_clock_errors_do_not_blame_credentials() {
    for (status, code, word) in [
        (301, "PermanentRedirect", "endpoint"),
        (403, "RequestTimeTooSkewed", "clock"),
    ] {
        let reply = Reply {
            status: StatusCode::from_u16(status).unwrap(),
            body: error(status, code).1,
        };
        let refusal = S3Refusal::from(failure(&reply));
        assert!(refusal.message.contains(word), "{}", refusal.message);
        assert!(!refusal.fields.contains(&S3Field::SecretAccessKey));
    }
}

#[test]
fn slow_listings_let_each_scope_read_and_move_past_damage() {
    let (_, endpoint) = serve();
    let machine = crate::tests::mac("S3 slow");
    let location = machine.engine.choose_s3(&form(&endpoint)).unwrap();
    let id = state::sync_api::s3_location_id(&location).unwrap();
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..7 {
        let mut s3 = machine.engine.s3_store(id);
        s3.at = Instant::now() + READ_RESERVE;
        for scope in ["app", "first", "last"] {
            s3.begin_read();
            let files = ["bad", "good"].map(|name| (name.to_owned(), Vec::new()));
            for (file, _) in s3.prioritize(scope, files.into()) {
                if s3.admit_read(scope, &file, 42) {
                    seen.insert((scope, file));
                }
            }
            s3.finish_read(scope);
        }
    }
    assert_eq!(seen.len(), 6);
}

#[test]
fn reads_share_a_byte_limit_across_scopes() {
    let s3 = store("http://localhost");
    s3.begin_read();
    assert!(s3.admit_read("app", "a", SEALED_LIMIT as u64));
    s3.finish_read("app");
    s3.begin_read();
    assert!(!s3.admit_read("profile", "b", 1));
}

#[test]
fn transfer_allowance_covers_large_objects_and_is_bounded_per_cycle() {
    let mut budget = Budget::default();
    let mib = 1024 * 1024;
    assert_eq!(budget.allowance(0), Duration::ZERO);
    let extra = budget.allowance(16 * mib);
    assert_eq!(extra, Duration::from_secs(16));
    budget.spent(Duration::from_secs(3), extra);
    assert_eq!(budget.extra(), Duration::from_secs(3));
    let rest = budget.allowance(SEALED_LIMIT);
    assert_eq!(rest, Duration::from_secs(61));
    budget.spent(Duration::from_secs(75), rest);
    assert_eq!(budget.allowance(mib), Duration::ZERO);
}
