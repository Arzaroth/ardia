use ardia_mobile_store::{SettingKey, SettingValue};

use super::*;
use crate::Core;
use crate::tests::config;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_eviction_rebuild_never_exposes_a_partial_patch() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open(config(dir.path(), None)).await.unwrap();
    let inner = &core.inner;
    {
        let _build = inner.omnibox.lock_build();
        let urls: Vec<_> = (0..INDEXED_HISTORY)
            .map(|n| format!("https://page{n}.example/"))
            .collect();
        let index = IncrementalIndex::build(
            urls.iter().map(|url| PageRow {
                url,
                title: "",
                favicon: None,
                visits: 1,
                last_visit: 1,
            }),
            [],
        );
        drop(installed(inner, index));
        let conn = rusqlite::Connection::open(
            dir.path()
                .join("Core")
                .join(ardia_mobile_store::DATABASE_FILE),
        )
        .unwrap();
        conn.execute_batch("DROP TABLE bookmarks").unwrap();
        assert!(patched(inner, &urls[..2]).is_err());
        let slot = inner.omnibox.index.read();
        assert!(
            slot.is_none(),
            "a reader can still see {} pages after the first deletion",
            slot.as_ref().unwrap().ranking.len()
        );
    }
    core.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reload_holds_the_engines_before_it_reads_which_one_is_chosen() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open(config(dir.path(), None)).await.unwrap();
    let inner = &core.inner;
    std::thread::scope(|scope| {
        let choosing = inner.store.update_setting(SettingKey::SearchEngine, |_| {
            scope.spawn(|| inner.reload_engines().unwrap());
            let give_up = Instant::now() + std::time::Duration::from_secs(10);
            while inner.omnibox.config.try_read().is_some() {
                assert!(Instant::now() < give_up, "the reload read the choice first");
                std::thread::yield_now();
            }
            Ok((Some(SettingValue::Text("duckduckgo".into())), ()))
        });
        choosing.unwrap();
    });
    assert_eq!(core.omnibox().current_engine().id, "duckduckgo");
    core.close().await.unwrap();
}
