use ardia_sync_relay::blobs::BlobStore;
use ardia_sync_relay::config::RelayConfig;
use ardia_sync_relay::store::{CompactInput, PairConfirmInput, PushInput, RelayStore, StoreError};

fn postgres_url() -> Option<String> {
    let socket = std::env::var("ARDIA_RELAY_TEST_PG_SOCKET").ok()?;
    assert!(socket.starts_with('/') && !socket.contains([' ', '\n', '\t', '\r', '\'', '\\']));
    Some(format!("host={socket} dbname=postgres"))
}

async fn store() -> (RelayStore, String) {
    let config = RelayConfig::for_tests("http://127.0.0.1:4321".to_owned());
    let blobs = BlobStore::memory();
    let chain = uuid::Uuid::new_v4().to_string();
    let store = match postgres_url() {
        Some(url) => {
            static MIGRATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
            let _migration = MIGRATE.lock().await;
            RelayStore::postgres(&url, blobs, config, chain.clone())
                .await
                .unwrap()
        }
        None => RelayStore::memory(blobs, config),
    };
    store
        .bootstrap_chain(&chain, "owner", "key", "recovery", None, Some(16))
        .await
        .unwrap();
    (store, chain)
}

#[tokio::test]
async fn failed_enrollment_leaves_the_join_available_for_retry() {
    let (store, chain) = store().await;
    let slot = store
        .pair_open(&chain, "owner", "offer".into(), 120_000)
        .await
        .unwrap();
    store
        .pair_join(
            &slot.code,
            "phone".into(),
            "phone-key".into(),
            "answer".into(),
        )
        .await
        .unwrap();
    let mut confirmation = PairConfirmInput {
        chain_tag: chain.clone(),
        opener_device_id: "owner".into(),
        slot_id: slot.slot_id.clone(),
        new_device_id: "phone".into(),
        confirm_bundle: "unavailable".into(),
        wrapped_cdk: None,
        max_devices_override: Some(1),
    };
    assert!(matches!(
        store.pair_confirm(confirmation.clone()).await,
        Err(StoreError::QuotaExceeded)
    ));
    let waiting = store.pair_poll(&slot.slot_id, true).await.unwrap();
    assert_eq!(waiting.status, "joined");
    assert!(waiting.confirm_bundle.is_none());
    assert!(store.device_public_key(&chain, "phone").await.is_err());
    confirmation.max_devices_override = Some(2);
    confirmation.confirm_bundle = "ready".into();
    store.pair_confirm(confirmation.clone()).await.unwrap();
    confirmation.max_devices_override = Some(3);
    confirmation.new_device_id = "duplicate".into();
    confirmation.confirm_bundle = "overwritten".into();
    assert!(matches!(
        store.pair_confirm(confirmation).await,
        Err(StoreError::Conflict(_))
    ));
    assert!(store.device_public_key(&chain, "duplicate").await.is_err());
    let confirmed = store.pair_poll(&slot.slot_id, true).await.unwrap();
    assert_eq!(confirmed.confirm_bundle.as_deref(), Some("ready"));
    assert_eq!(
        store.device_public_key(&chain, "phone").await.unwrap(),
        "phone-key"
    );
}

#[tokio::test]
async fn compaction_charges_only_the_latest_snapshot_and_live_operations() {
    let (store, chain) = store().await;
    let push = |scope: &str, seq, bytes| {
        store.push_op(PushInput {
            chain_tag: chain.clone(),
            scope_tag: scope.into(),
            device_id: "owner".into(),
            file_id: format!("op-{seq}"),
            client_seq: seq,
            expected_prev_seq: Some(seq - 1),
            cursor_seq: Some(seq - 1),
            key_epoch: 1,
            sha256: format!("hash-{seq}"),
            bytes: vec![0; bytes],
            quota_override: None,
        })
    };
    push("other", 1, 2).await.unwrap();
    for (seq, size) in [(1, 9), (2, 4), (3, 11)] {
        if seq == 2
            && let Some(url) = postgres_url()
        {
            let (client, connection) = tokio_postgres::connect(&url, tokio_postgres::NoTls)
                .await
                .unwrap();
            tokio::spawn(connection);
            client.execute("UPDATE scopes SET snapshot_size_bytes = NULL WHERE chain_tag = $1 AND scope_tag = 'scope'", &[&chain]).await.unwrap();
            client
                .execute(
                    "UPDATE chains SET used_bytes = used_bytes + 1 WHERE chain_tag = $1",
                    &[&chain],
                )
                .await
                .unwrap();
        }
        push("scope", seq, 3).await.unwrap();
        let id = format!("snap-{seq}");
        store
            .compact(CompactInput {
                chain_tag: chain.clone(),
                scope_tag: "scope".into(),
                device_id: "owner".into(),
                expected_floor: seq - 1,
                new_floor: seq,
                snapshot_file_id: id.clone(),
                cutoff_hlc: None,
                key_epoch: 1,
                sha256: format!("hash-snap-{seq}"),
                bytes: vec![1; size],
                quota_override: None,
            })
            .await
            .unwrap();
        assert_eq!(
            store.hello(&chain, "owner").await.unwrap().used_bytes,
            size as i64 + 2
        );
        assert_eq!(
            store.get_blob(&chain, "scope", &id).await.unwrap(),
            vec![1; size]
        );
    }
    push("scope", 4, 3).await.unwrap();
    assert!(matches!(
        push("scope", 5, 1).await,
        Err(StoreError::QuotaExceeded)
    ));
}
