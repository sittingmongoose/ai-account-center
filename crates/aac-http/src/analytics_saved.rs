use crate::compress::CachedBody;
use aac_store::{analytics_cache, engine::Engine};
use aac_views::decline::Decline;
use std::{
    collections::VecDeque,
    future::Future,
    sync::{Arc, Mutex},
};
use tokio::sync::Mutex as AsyncMutex;

mod disk;

const MAX_ENTRIES: usize = 4;
const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_RAW: usize = 16 * 1024 * 1024;
const MAX_STALE_MS: i64 = 300_000;

#[derive(Clone)]
struct Entry {
    version: String,
    at: i64,
    body: CachedBody,
    stale: CachedBody,
}
#[derive(Default)]
struct Slot {
    value: Mutex<Option<Entry>>,
    flight: Arc<AsyncMutex<()>>,
    revision: std::sync::atomic::AtomicU64,
    #[cfg(test)]
    flight_released: Arc<tokio::sync::Notify>,
}

struct FlightGuard {
    gate: Option<tokio::sync::OwnedMutexGuard<()>>,
    #[cfg(test)]
    released: Arc<tokio::sync::Notify>,
}

impl Drop for FlightGuard {
    fn drop(&mut self) {
        drop(self.gate.take());
        #[cfg(test)]
        self.released.notify_one();
    }
}

impl Slot {
    async fn lock_flight(&self) -> FlightGuard {
        let gate = self.flight.clone().lock_owned().await;
        FlightGuard {
            gate: Some(gate),
            #[cfg(test)]
            released: self.flight_released.clone(),
        }
    }

    fn try_lock_flight(&self) -> Option<FlightGuard> {
        let gate = self.flight.clone().try_lock_owned().ok()?;
        Some(FlightGuard {
            gate: Some(gate),
            #[cfg(test)]
            released: self.flight_released.clone(),
        })
    }
}
type SlotEntry = (u64, String, Arc<Slot>);

#[derive(Default)]
pub(crate) struct Saved {
    slots: Mutex<VecDeque<SlotEntry>>,
}

fn body(raw: Vec<u8>) -> CachedBody {
    let etag = crate::compress::weak_etag_sha1(&raw);
    CachedBody::from_raw_with_identity(raw, etag).0
}
fn entry(version: String, at: i64, raw: Vec<u8>) -> Result<Entry, Decline> {
    let mut value: serde_json::Value = serde_json::from_slice(&raw).map_err(|_| Decline::Shape)?;
    let map = value.as_object_mut().ok_or(Decline::Shape)?;
    map.insert("stale".into(), true.into());
    map.insert("refreshing".into(), true.into());
    if let Some(activity) = map
        .get_mut("activity")
        .and_then(serde_json::Value::as_object_mut)
    {
        activity.insert("refreshing".into(), true.into());
    }
    let stale = body(serde_json::to_vec(&value).map_err(|_| Decline::Internal)?);
    Ok(Entry {
        version,
        at,
        body: body(raw),
        stale,
    })
}
fn disk_key(filter: &str) -> String {
    let hash = aac_core::sha256_hex(filter.as_bytes());
    let slot = u8::from_str_radix(&hash[..2], 16).unwrap_or(0) % 4;
    format!("answer/analytics/v2/{slot}")
}
fn load(engine: &Engine, filter: &str) -> Option<Entry> {
    let packed = analytics_cache::get(engine, &disk_key(filter)).ok()??;
    let saved = disk::decompress(&packed, filter)?;
    entry(saved.version, saved.at, saved.raw).ok()
}
fn persist(engine: &Engine, filter: &str, version: &str, at: i64, raw: &[u8]) {
    if let Some(packed) = disk::compress(filter, version, at, raw) {
        let _ = analytics_cache::put(engine, &disk_key(filter), &packed);
    }
}

impl Saved {
    fn slot(&self, engine: &Engine, filter: &str) -> Arc<Slot> {
        let mut slots = self.slots.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((_, _, slot)) = slots
            .iter()
            .find(|(id, key, _)| *id == engine.incarnation() && key == filter)
        {
            return slot.clone();
        }
        let slot = Arc::new(Slot::default());
        slots.push_back((engine.incarnation(), filter.to_owned(), slot.clone()));
        slot
    }
    fn trim(&self) {
        let mut slots = self.slots.lock().unwrap_or_else(|p| p.into_inner());
        let mut bytes: usize = slots
            .iter()
            .map(|(_, _, slot)| {
                slot.value
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .as_ref()
                    .map_or(0, |e| e.body.stored_len() + e.stale.stored_len())
            })
            .sum();
        let mut i = 0;
        while i < slots.len() && (slots.len() > MAX_ENTRIES || bytes > MAX_BYTES) {
            let slot = &slots[i].2;
            if Arc::strong_count(slot) == 1 && slot.flight.try_lock().is_ok() {
                if let Some(e) = slot
                    .value
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .as_ref()
                {
                    bytes = bytes.saturating_sub(e.body.stored_len() + e.stale.stored_len());
                }
                slots.remove(i);
            } else {
                i += 1;
            }
        }
    }
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn answer<F, Fut>(
        self: &Arc<Self>,
        engine: Arc<Engine>,
        filter: String,
        version: String,
        now: i64,
        reload: bool,
        build: F,
    ) -> Result<(u16, CachedBody), Decline>
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = Result<(u16, Vec<u8>), Decline>> + Send + 'static,
    {
        let slot = self.slot(&engine, &filter);
        let admitted_revision = slot.revision.load(std::sync::atomic::Ordering::Acquire);
        let current = slot.value.lock().unwrap_or_else(|p| p.into_inner()).clone();
        if !reload
            && let Some(hit) = &current
            && hit.version == version
            && now >= hit.at
            && now - hit.at < 30_000
        {
            return Ok((200, hit.body.clone()));
        }
        if !reload && let Some(hit) = current.filter(|e| now >= e.at && now - e.at < MAX_STALE_MS) {
            if let Some(guard) = slot.try_lock_flight() {
                let saved = self.clone();
                let slot = slot.clone();
                tokio::spawn(async move {
                    let _guard = guard;
                    let _ = saved
                        .build(&slot, engine, filter, version, now, build)
                        .await;
                    drop(_guard);
                    drop(slot);
                    saved.trim();
                });
            }
            return Ok((200, hit.stale));
        }
        let _guard = slot.lock_flight().await;
        if (!reload
            || slot.revision.load(std::sync::atomic::Ordering::Acquire) != admitted_revision)
            && let Some(hit) = slot
                .value
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .as_ref()
            && hit.version == version
            && now >= hit.at
            && now - hit.at < 30_000
        {
            return Ok((200, hit.body.clone()));
        }
        if !reload {
            let e = engine.clone();
            let f = filter.clone();
            if let Ok(Some(hit)) = tokio::task::spawn_blocking(move || load(&e, &f)).await
                && now >= hit.at
                && now - hit.at < MAX_STALE_MS
            {
                let fresh = hit.version == version && now - hit.at < 30_000;
                let body = if fresh {
                    hit.body.clone()
                } else {
                    hit.stale.clone()
                };
                *slot.value.lock().unwrap_or_else(|p| p.into_inner()) = Some(hit);
                if fresh {
                    drop(_guard);
                    drop(slot);
                    self.trim();
                } else {
                    let saved = self.clone();
                    tokio::spawn(async move {
                        let _ = saved
                            .build(&slot, engine, filter, version, now, build)
                            .await;
                        drop(_guard);
                        drop(slot);
                        saved.trim();
                    });
                }
                return Ok((200, body));
            }
        }
        let answer = self.build(&slot, engine, filter, version, now, build).await;
        drop(_guard);
        drop(slot);
        self.trim();
        answer
    }
    #[allow(clippy::too_many_arguments)]
    async fn build<F, Fut>(
        &self,
        slot: &Slot,
        engine: Arc<Engine>,
        filter: String,
        version: String,
        now: i64,
        build: F,
    ) -> Result<(u16, CachedBody), Decline>
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = Result<(u16, Vec<u8>), Decline>> + Send + 'static,
    {
        let (status, raw) = build().await?;
        if status != 200 || raw.len() > MAX_RAW {
            return Ok((status, body(raw)));
        }
        let hit = tokio::task::spawn_blocking(move || {
            let hit = entry(version.clone(), now, raw.clone())?;
            persist(&engine, &filter, &version, now, &raw);
            Ok::<_, Decline>(hit)
        })
        .await
        .map_err(|_| Decline::Internal)??;
        let body = hit.body.clone();
        *slot.value.lock().unwrap_or_else(|p| p.into_inner()) = Some(hit);
        slot.revision
            .fetch_add(1, std::sync::atomic::Ordering::Release);
        Ok((status, body))
    }
}

pub(crate) fn keys(
    engine: &Engine,
    root: &std::path::Path,
    query: Option<&str>,
    inputs: &str,
    refreshing: bool,
    now: i64,
) -> Result<(String, String), Decline> {
    let mut settings = Vec::new();
    for name in [
        "account-visibility.json",
        "dashboard-preferences.json",
        "analytics-capture.json",
        "models-dev-registry-cache.json",
    ] {
        let stamp = std::fs::symlink_metadata(root.join(name)).ok().map(|m| {
            #[cfg(unix)]
            let identity = {
                use std::os::unix::fs::MetadataExt;
                format!(
                    "{}:{}:{}:{}:{}:{}",
                    m.dev(),
                    m.ino(),
                    m.mode(),
                    m.uid(),
                    m.ctime(),
                    m.ctime_nsec()
                )
            };
            #[cfg(not(unix))]
            let identity = format!("{:?}", m.created());
            format!(
                "{}:{:?}:{}:{}:{identity}",
                m.len(),
                m.modified(),
                m.permissions().readonly(),
                m.file_type().is_symlink()
            )
        });
        settings.push(format!("{name}:{stamp:?}"));
    }
    let filter =
        aac_core::sha256_hex(format!("v1:{query:?}:{inputs}:{refreshing}:{settings:?}").as_bytes());
    let generation = analytics_cache::answer_generation(engine).map_err(|_| Decline::Internal)?;
    Ok((filter, format!("{generation}:{}", now.div_euclid(30_000))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    fn engine(root: &std::path::Path) -> Arc<Engine> {
        Arc::new(
            aac_store::ops::open_engine(root.join("store").to_str().expect("fixture"), None, None)
                .expect("fixture"),
        )
    }
    fn raw() -> Vec<u8> {
        br#"{"updatedAt":"fixed","stale":false,"refreshing":false,"activity":{}}"#.to_vec()
    }

    #[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
    struct LegacyDisk {
        filter: String,
        version: String,
        at: i64,
        raw: Vec<u8>,
    }

    #[test]
    fn streamed_saved_answers_remain_canonical_and_readable_on_rollback() {
        for (len, at) in [
            (0, i64::MIN),
            (15, -33),
            (16, 127),
            (256, 128),
            (65_535, 100),
            (65_536, i64::MAX),
        ] {
            let fixture = LegacyDisk {
                filter: "filter".repeat(6),
                version: "v".repeat(256),
                at,
                raw: (0..=255).cycle().take(len).collect(),
            };
            let canonical = aac_store::msgpack::to_bytes(&fixture).expect("old encoding");
            let packed = disk::compress(&fixture.filter, &fixture.version, at, &fixture.raw)
                .expect("new encoding");
            let unpacked = zstd::stream::decode_all(packed.as_slice()).expect("unpack new answer");
            assert_eq!(unpacked, canonical);
            let rollback: LegacyDisk = aac_store::msgpack::from_bytes(&unpacked)
                .expect("old reader can load the new answer");
            assert_eq!(rollback, fixture);

            let old_packed = zstd::stream::encode_all(canonical.as_slice(), 1).expect("old answer");
            let loaded = disk::decompress(&old_packed, &fixture.filter).expect("load old answer");
            assert_eq!(loaded.at, at);
            assert_eq!(loaded.version, fixture.version);
            assert_eq!(loaded.raw, fixture.raw);
        }
    }

    #[test]
    fn streamed_saved_answers_refuse_a_wrong_filter_and_invalid_frames() {
        let valid = disk::compress("q", "v", 100, &[1]).expect("valid answer");
        assert!(disk::decompress(&valid, "other").is_none());
        assert!(disk::decompress(&valid[..valid.len() - 1], "q").is_none());

        let bytes = zstd::stream::decode_all(valid.as_slice()).expect("unpack answer");
        let array = bytes
            .windows(6)
            .position(|part| part == b"\xa3raw\x91\x01")
            .expect("v1 raw array")
            + 4;
        let assert_invalid = |bytes: &[u8]| {
            let packed = zstd::stream::encode_all(bytes, 1).expect("pack fixture");
            assert!(disk::decompress(&packed, "q").is_none());
        };
        let mut noncanonical = bytes.clone();
        noncanonical.insert(array + 1, 0xcc);
        assert_invalid(&noncanonical);

        let mut oversized = bytes.clone();
        let length = u32::try_from(MAX_RAW + 1).expect("array length");
        oversized.splice(
            array..array + 1,
            [0xdd].into_iter().chain(length.to_be_bytes()),
        );
        assert_invalid(&oversized);

        let mut trailing = bytes;
        trailing.push(0);
        assert_invalid(&trailing);
    }

    #[cfg(feature = "memory-twin")]
    #[test]
    fn saved_answer_cold_write_and_restart_read_bound_heap_growth() {
        use crate::analytics_writers::memory_twin::heap_growth;

        const MIB: usize = 1 << 20;
        let root = tempfile::tempdir().expect("fixture");
        let store = engine(root.path());
        let raw = serde_json::to_vec(&serde_json::json!({"padding": "x".repeat(4 * MIB)}))
            .expect("fixture");
        let digest = aac_core::sha256_hex(&raw);
        let save_peak = heap_growth(|| persist(&store, "large", "v", 100, &raw));
        drop(raw);
        store.close().expect("close fixture");
        drop(store);

        let store = engine(root.path());
        let load_peak = heap_growth(|| {
            let hit = load(&store, "large").expect("load saved answer after reopen");
            let (bytes, _) = hit.body.serve(false).expect("serve saved answer");
            assert_eq!(aac_core::sha256_hex(&bytes), digest);
        });
        eprintln!("cold save peak {save_peak} bytes, restart load peak {load_peak} bytes");
        assert!(save_peak < 16 * MIB && load_peak < 32 * MIB);
    }
    #[tokio::test]
    async fn api_credits_in_a_legacy_saved_answer_are_recomposed_before_first_use() {
        let root = tempfile::tempdir().expect("fixture");
        let store = engine(root.path());
        let filter = "same-query";
        let slot = u8::from_str_radix(&aac_core::sha256_hex(filter.as_bytes())[..2], 16)
            .expect("slot")
            % 4;
        let old_key = format!("answer/analytics/v1/{slot}");
        let old = serde_json::json!({"accounts":[{"windows":[{"key":"api_credits","remaining":42},{"key":"balance","remaining":9}]}],
            "history":{"sampleCount":2},"activity":{"totals":{"requests":7}}});
        let packed = disk::compress(
            filter,
            "old",
            100,
            &serde_json::to_vec(&old).expect("old answer"),
        )
        .expect("old entry");
        analytics_cache::put(&store, &old_key, &packed).expect("seed cache");
        store.close().expect("close");
        drop(store);
        let store = engine(root.path());
        let fresh = serde_json::json!({"accounts":[{"windows":[{"key":"balance","remaining":9}]}],
            "history":{"sampleCount":1},"activity":{"totals":{"requests":7}}});
        let bytes = serde_json::to_vec(&fresh).expect("fresh answer");
        let (_, answer) = Arc::new(Saved::default())
            .answer(
                store.clone(),
                filter.into(),
                "current".into(),
                60_100,
                false,
                || async move { Ok((200, bytes)) },
            )
            .await
            .expect("first read");
        let result: serde_json::Value =
            serde_json::from_slice(&answer.serve(false).expect("body").0).expect("result");
        assert_eq!(result, fresh);
        assert_eq!(
            analytics_cache::get(&store, &old_key)
                .expect("cache")
                .expect("saved bytes"),
            packed
        );
    }

    #[tokio::test]
    async fn saved_reuses_exact_bytes_and_survives_memory_eviction() {
        let root = tempfile::tempdir().expect("fixture");
        let engine = engine(root.path());
        let calls = Arc::new(AtomicUsize::new(0));
        for _ in 0..2 {
            let saved = Arc::new(Saved::default());
            for _ in 0..2 {
                let calls = calls.clone();
                let (_, body) = saved
                    .answer(
                        engine.clone(),
                        "q".into(),
                        "v".into(),
                        100,
                        false,
                        move || async move {
                            calls.fetch_add(1, Ordering::SeqCst);
                            Ok((200, raw()))
                        },
                    )
                    .await
                    .expect("fixture");
                assert_eq!(&body.serve(false).expect("fixture").0[..], raw());
            }
        }
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "one compose including persistent hits"
        );
    }
    #[tokio::test]
    async fn saved_answer_survives_engine_reopen_and_corrupt_bytes_recompose() {
        let root = tempfile::tempdir().expect("fixture");
        let first = engine(root.path());
        let (filter, version) =
            keys(&first, root.path(), None, "accounts", false, 100).expect("keys");
        Arc::new(Saved::default())
            .answer(
                first.clone(),
                filter.clone(),
                version.clone(),
                100,
                false,
                || async { Ok((200, raw())) },
            )
            .await
            .expect("first");
        first.close().expect("close");
        drop(first);
        let reopened = engine(root.path());
        let key = keys(&reopened, root.path(), None, "accounts", false, 101).expect("keys");
        assert_eq!(key.0, filter);
        assert_ne!(key.1, version);
        let saved = Arc::new(Saved::default());
        let gate = Arc::new(tokio::sync::Notify::new());
        let wait = gate.clone();
        let (_, hit) = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            saved.answer(
                reopened.clone(),
                filter.clone(),
                key.1.clone(),
                101,
                false,
                move || async move {
                    wait.notified().await;
                    Ok((200, raw()))
                },
            ),
        )
        .await
        .expect("persistent stale answers before rebuild")
        .expect("reopened response");
        let value: serde_json::Value =
            serde_json::from_slice(&hit.serve(false).expect("bytes").0).expect("JSON");
        assert_eq!(value["updatedAt"], "fixed");
        assert_eq!(value["stale"], true);
        assert_eq!(value["refreshing"], true);
        gate.notify_one();
        let slot = saved.slot(&reopened, &filter);
        let guard = slot.flight.lock().await;
        drop(guard);
        let version = key.1;
        analytics_cache::put(&reopened, &disk_key(&filter), b"corrupt").expect("corrupt fixture");
        let (_, rebuilt) = Arc::new(Saved::default())
            .answer(reopened, filter, version, 101, false, || async {
                Ok((200, raw()))
            })
            .await
            .expect("honest recomposition");
        assert_eq!(&rebuilt.serve(false).expect("bytes").0[..], raw());
    }
    #[tokio::test]
    async fn cold_concurrent_reads_compose_once() {
        let root = tempfile::tempdir().expect("fixture");
        let engine = engine(root.path());
        let saved = Arc::new(Saved::default());
        let calls = Arc::new(AtomicUsize::new(0));
        let mut tasks = Vec::new();
        for _ in 0..12 {
            let saved = saved.clone();
            let engine = engine.clone();
            let calls = calls.clone();
            tasks.push(tokio::spawn(async move {
                saved
                    .answer(
                        engine,
                        "q".into(),
                        "v".into(),
                        100,
                        false,
                        move || async move {
                            calls.fetch_add(1, Ordering::SeqCst);
                            tokio::task::yield_now().await;
                            Ok((200, raw()))
                        },
                    )
                    .await
                    .expect("fixture")
            }));
        }
        for task in tasks {
            task.await.expect("fixture");
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
    #[tokio::test]
    async fn failed_refresh_keeps_honest_stale_and_policy_change_does_not_reuse_it() {
        let root = tempfile::tempdir().expect("fixture");
        let engine = engine(root.path());
        let saved = Arc::new(Saved::default());
        saved
            .answer(
                engine.clone(),
                "q".into(),
                "one".into(),
                100,
                false,
                || async { Ok((200, raw())) },
            )
            .await
            .expect("fixture");
        let (_, stale) = saved
            .answer(
                engine.clone(),
                "q".into(),
                "two".into(),
                200,
                false,
                || async { Err(Decline::Busy) },
            )
            .await
            .expect("fixture");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&stale.serve(false).expect("fixture").0)
                .expect("fixture")["stale"],
            true
        );
        let other = saved
            .answer(
                engine,
                "changed-policy".into(),
                "two".into(),
                200,
                false,
                || async { Err(Decline::Busy) },
            )
            .await;
        assert!(matches!(other, Err(Decline::Busy)));
    }
    #[test]
    fn keys_track_clock_preferences_and_store_without_cache_write_feedback() {
        let root = tempfile::tempdir().expect("fixture");
        let engine = engine(root.path());
        let key = keys(
            &engine,
            root.path(),
            Some("range=7d"),
            "accounts",
            false,
            100,
        )
        .expect("fixture");
        analytics_cache::put(&engine, "unrelated-cache", b"bytes").expect("fixture");
        assert_eq!(
            keys(
                &engine,
                root.path(),
                Some("range=7d"),
                "accounts",
                false,
                101
            )
            .expect("fixture"),
            key
        );
        let clock = keys(
            &engine,
            root.path(),
            Some("range=7d"),
            "accounts",
            false,
            30_000,
        )
        .expect("fixture");
        assert_eq!(clock.0, key.0);
        assert_ne!(clock.1, key.1);
        std::fs::write(
            root.path().join("analytics-capture.json"),
            br#"{"cwd":false}"#,
        )
        .expect("fixture");
        assert_ne!(
            keys(
                &engine,
                root.path(),
                Some("range=7d"),
                "accounts",
                false,
                100
            )
            .expect("fixture")
            .0,
            key.0
        );
        engine
            .set_meta("activity_recovery_epoch", "2")
            .expect("fixture");
        assert_ne!(
            analytics_cache::answer_generation(&engine).expect("fixture"),
            key.1.split(':').next().expect("fixture")
        );
    }
    #[tokio::test]
    async fn compressed_large_answer_has_identical_digest_and_bounded_cache() {
        let root = tempfile::tempdir().expect("fixture");
        let engine = engine(root.path());
        let saved = Arc::new(Saved::default());
        let raw = serde_json::to_vec(
            &serde_json::json!({"activity":{}, "padding":"chart point ".repeat(350_000)}),
        )
        .expect("fixture");
        let digest = aac_core::sha256_hex(&raw);
        let build_raw = raw.clone();
        let (_, first) = saved
            .answer(
                engine.clone(),
                "large".into(),
                "v".into(),
                100,
                false,
                move || async { Ok((200, build_raw)) },
            )
            .await
            .expect("fixture");
        assert_eq!(
            aac_core::sha256_hex(&first.serve(false).expect("fixture").0),
            digest
        );
        let start = std::time::Instant::now();
        for _ in 0..100 {
            let (_, hit) = saved
                .answer(
                    engine.clone(),
                    "large".into(),
                    "v".into(),
                    101,
                    false,
                    || async { panic!("warm compose") },
                )
                .await
                .expect("fixture");
            assert_eq!(
                hit.serve(true).expect("fixture").0,
                first.serve(true).expect("fixture").0
            );
        }
        eprintln!(
            "4 MiB saved-answer warm gzip mean: {:?}",
            start.elapsed() / 100
        );
        for i in 0..12 {
            saved
                .answer(
                    engine.clone(),
                    format!("filter-{i}"),
                    "v".into(),
                    100,
                    false,
                    || async { Ok((200, super::tests::raw())) },
                )
                .await
                .expect("fixture");
        }
        assert!(saved.slots.lock().expect("fixture").len() <= MAX_ENTRIES);
    }
    #[tokio::test]
    async fn cancelled_cold_composer_releases_singleflight() {
        let root = tempfile::tempdir().expect("fixture");
        let engine = engine(root.path());
        let saved = Arc::new(Saved::default());
        let entered = Arc::new(tokio::sync::Notify::new());
        let s = saved.clone();
        let e = engine.clone();
        let signal = entered.clone();
        let task = tokio::spawn(async move {
            s.answer(e, "q".into(), "v".into(), 100, false, move || async move {
                signal.notify_one();
                std::future::pending().await
            })
            .await
        });
        let slot = saved.slot(&engine, "q");
        let released = slot.flight_released.notified();
        entered.notified().await;
        task.abort();
        let _ = task.await;
        released.await;
        let (status, body) = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            saved.answer(engine, "q".into(), "v".into(), 100, false, || async {
                Ok((200, raw()))
            }),
        )
        .await
        .expect("fixture")
        .expect("fixture");
        assert_eq!(status, 200);
        assert_eq!(&body.serve(false).expect("fixture").0[..], raw());
    }
    #[tokio::test]
    async fn changed_generation_serves_marked_stale_then_replaces_it() {
        let root = tempfile::tempdir().expect("fixture");
        let engine = engine(root.path());
        let saved = Arc::new(Saved::default());
        saved
            .answer(
                engine.clone(),
                "q".into(),
                "one".into(),
                100,
                false,
                || async { Ok((200, raw())) },
            )
            .await
            .expect("fixture");
        let gate = Arc::new(tokio::sync::Notify::new());
        let wait = gate.clone();
        let answer = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            saved.answer(
                engine.clone(),
                "q".into(),
                "two".into(),
                200,
                false,
                move || async move {
                    wait.notified().await;
                    Ok((200, raw()))
                },
            ),
        )
        .await
        .expect("stale must answer while rebuild is blocked")
        .expect("fixture");
        let stale: serde_json::Value =
            serde_json::from_slice(&answer.1.serve(false).expect("fixture").0).expect("fixture");
        assert_eq!(stale["stale"], true);
        assert_eq!(stale["refreshing"], true);
        gate.notify_one();
    }
    #[tokio::test]
    async fn stopped_collection_swr_reply_is_rejected_by_memory_gate() {
        let root = tempfile::tempdir().expect("fixture root");
        let engine = engine(root.path());
        let now: i64 = 1_795_046_400_000;
        let hour: i64 = 3_600_000;
        let day: i64 = 24 * hour;
        let accounts = vec![serde_json::json!({
            "id": "claude:synth-01",
            "provider": "claude",
            "providerLabel": "Claude",
            "email": "synth-01@example.test",
            "label": "synth-01",
            "status": "ok",
            "source": "cli",
            "host": "ubuntu",
            "platform": "mac",
            "isActive": true,
            "sampledAt": aac_store::usage::iso(now - hour),
            "fetchedAt": aac_store::usage::iso(now - hour),
            "windows": [{
                "key": "five_hour",
                "label": "5-hour limit",
                "kind": "rate_limit",
                "usedPercent": 24.5,
                "windowMinutes": 300,
                "resetAt": aac_store::usage::iso(now + 4 * hour),
            }],
        })];
        aac_store::sampler::record_sample(&engine, &accounts, now - hour)
            .expect("record quota sample");
        let ingested = aac_store::ops::call(
            &engine,
            "activityIngest",
            &serde_json::json!({"reports": [{
                "schema": "aac.usage-report.v1",
                "computer": "ubuntu",
                "tool": "claude",
                "readAt": aac_store::usage::iso(now),
                "state": "ok",
                "complete": true,
                "coverFrom": aac_store::usage::iso(now - 30 * day),
                "cells": [{
                    "hour": aac_store::usage::iso(now - day),
                    "sessionKey": serde_json::Value::Null,
                    "route": "",
                    "modelRaw": "claude-sonnet-4-5",
                    "inputTokens": 120_000,
                    "outputTokens": 4_000,
                    "cacheCreationTokens": 0,
                    "cacheReadTokens": 0,
                    "costUsd": 0.42,
                    "fallbackCostUsd": 0.42,
                    "events": 2,
                }],
            }]})
            .to_string(),
        )
        .expect("ingest activity cell");
        assert_eq!(ingested["put"], 1, "{ingested}");

        let dashboard = serde_json::json!({
            "dashboards": [{"platform": "mac", "dashboard": {"accounts": accounts}}]
        });
        let live = Arc::new(crate::analytics_live::Live::default());
        live.set_collection_stopped(true);

        let query = "platform=mac&range=7d&provider=all&account=all&tz=UTC";
        let url = url::Url::parse(&format!("http://127.0.0.1/api/accounts/analytics?{query}"))
            .expect("analytics url");
        let saved = Arc::new(Saved::default());

        let cold_engine = Arc::clone(&engine);
        let cold_root = root.path().to_path_buf();
        let cold_dashboard = dashboard.clone();
        let cold_live = Arc::clone(&live);
        let (cold_status, cold_body) = saved
            .answer(
                Arc::clone(&engine),
                "witness-filter".into(),
                "v1".into(),
                now,
                false,
                move || async move {
                    crate::analytics_route::encode(
                        crate::analytics_route::compose(
                            cold_engine,
                            &cold_root,
                            Some(&cold_dashboard),
                            &cold_live,
                            Some(query),
                            now,
                        ),
                        Some(query),
                    )
                },
            )
            .await
            .expect("cold product answer");
        assert_eq!(cold_status, 200);
        let cold_payload: serde_json::Value =
            serde_json::from_slice(&cold_body.serve(false).expect("cold bytes").0)
                .expect("cold json");
        assert_eq!(cold_payload["stale"], false);
        assert_eq!(cold_payload["history"]["status"], "ok");
        assert!(
            cold_payload["history"]["sampleCount"]
                .as_u64()
                .is_some_and(|count| count >= 1),
            "{cold_payload}"
        );
        assert_eq!(cold_payload["activity"]["status"], "ok");
        assert!(
            cold_payload["activity"]["byDay"]
                .as_array()
                .is_some_and(|days| !days.is_empty()),
            "{cold_payload}"
        );
        let expected_err = cold_payload["refreshError"]
            .as_str()
            .expect("stopped collection sets refreshError");
        assert!(!expected_err.trim().is_empty());
        let cold_err = aac_xtask::perf::budget::verify_analytics_payload(&url, &cold_payload)
            .expect_err("fresh reply with refreshError must be rejected")
            .to_string();
        assert!(
            cold_err.contains(expected_err),
            "expected {expected_err:?} in {cold_err:?}"
        );

        let gate = Arc::new(tokio::sync::Notify::new());
        let wait = Arc::clone(&gate);
        let rebuild_engine = Arc::clone(&engine);
        let rebuild_root = root.path().to_path_buf();
        let rebuild_dashboard = dashboard;
        let rebuild_live = live;
        let (swr_status, swr_body) = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            saved.answer(
                engine,
                "witness-filter".into(),
                "v2".into(),
                now + 60_000,
                false,
                move || async move {
                    wait.notified().await;
                    crate::analytics_route::encode(
                        crate::analytics_route::compose(
                            rebuild_engine,
                            &rebuild_root,
                            Some(&rebuild_dashboard),
                            &rebuild_live,
                            Some(query),
                            now + 60_000,
                        ),
                        Some(query),
                    )
                },
            ),
        )
        .await
        .expect("swr reply must return while background rebuild waits")
        .expect("swr product answer");
        assert_eq!(swr_status, 200);
        let swr_payload: serde_json::Value =
            serde_json::from_slice(&swr_body.serve(false).expect("swr bytes").0).expect("swr json");
        assert_eq!(swr_payload["stale"], true);
        assert_eq!(swr_payload["refreshing"], true);
        assert_eq!(swr_payload["history"]["status"], "ok");
        assert!(
            swr_payload["history"]["sampleCount"]
                .as_u64()
                .is_some_and(|count| count >= 1),
            "{swr_payload}"
        );
        assert_eq!(swr_payload["activity"]["status"], "ok");
        assert!(
            swr_payload["activity"]["byDay"]
                .as_array()
                .is_some_and(|days| !days.is_empty()),
            "{swr_payload}"
        );
        assert_eq!(swr_payload["refreshError"], expected_err);
        let swr_err = aac_xtask::perf::budget::verify_analytics_payload(&url, &swr_payload)
            .expect_err("swr reply with refreshError must be rejected")
            .to_string();
        assert!(
            swr_err.contains(expected_err),
            "expected {expected_err:?} in {swr_err:?}"
        );
        gate.notify_one();
    }
}
