use super::{Producer, reading};
use crate::account_usage::banked;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Mutex, OnceLock};

/// One writer of an account's record for the whole process: the saved copy and this writer's copy
/// are read, compared and written as one step, so a later write never puts an older copy back.
fn one_writer() -> &'static Mutex<()> {
    static WRITER: OnceLock<Mutex<()>> = OnceLock::new();
    WRITER.get_or_init(|| Mutex::new(()))
}

/// Keep the newer of the saved record and `record`, join `record`'s list into the one kept, and
/// write it. `None` means the write failed.
fn write_newer(
    owners: &aac_files::registry::Owners,
    root: &Path,
    key: &str,
    record: Value,
) -> Option<Value> {
    let _one = one_writer()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let name = format!("{key}.json");
    let saved = super::super::provider_caches::load(
        root,
        crate::collection_cache::OBSERVATIONS,
        Some(&name),
        true,
    )
    .ok()
    .flatten();
    let mut kept = record;
    if let Some(saved) = saved {
        let mine = kept["saved"]
            .get(banked::SLOT)
            .filter(|slot| slot.is_object())
            .cloned();
        let born_with_the_list = order(&kept).is_none() && banked::only_in(&kept);
        if (born_with_the_list && !banked::only_in(&saved))
            || order(&saved).unwrap_or(i64::MIN) > order(&kept).unwrap_or(i64::MIN)
        {
            kept = saved;
        }
        if let Some(slot) = mine
            && kept["saved"].get(banked::SLOT).is_none()
        {
            if kept["saved"].is_object() {
                kept["saved"][banked::SLOT] = slot;
            } else {
                kept["saved"] = json!({banked::SLOT: slot});
            }
        }
    }
    crate::collection_cache::write(
        owners,
        root,
        crate::collection_cache::OBSERVATIONS,
        key,
        &aac_views::js_json::write(&kept),
    )
    .ok()
    .map(|()| kept)
}

#[derive(Default)]
pub(super) struct Observations {
    entries: tokio::sync::Mutex<BTreeMap<String, Entry>>,
}

struct Entry {
    record: Option<Value>,
    written: bool,
}

fn order(record: &Value) -> Option<i64> {
    let saved = &record["saved"];
    let sampled = reading::moment(&saved["reading"]["sampledAt"]);
    let kept = saved["at"].as_i64();
    match (sampled, kept) {
        (Some(sampled), Some(kept)) => Some(sampled.min(kept)),
        (sampled, kept) => sampled.or(kept),
    }
    .or_else(|| record["primaryFailure"]["refusedAt"].as_i64())
}

/// The record of an account whose usage was refused: its reading goes, its banked list stays.
fn forgotten(key: &str, identity: &Value, refused_at: i64, before: Option<&Value>) -> Value {
    let list = banked::carried(before).map(|slot| json!({banked::SLOT: slot}));
    json!({
        "version":1,"key":key,
        "identity":{"kind":identity["kind"],"key":identity["key"]},
        "primary":null,"saved":list,"nextAttempt":0,
        "primaryFailure":{"refusedAt":refused_at}
    })
}

pub(super) fn sampled_through(record: Option<&Value>) -> Option<i64> {
    let record = record?;
    reading::moment(&record["saved"]["reading"]["sampledAt"])
        .into_iter()
        .chain(reading::no_quota_through(Some(record)).flatten())
        .max()
}

impl Producer {
    async fn stored(&self, entries: &mut BTreeMap<String, Entry>, key: &str) -> Option<Value> {
        if let Some(entry) = entries.get(key) {
            return entry.record.clone();
        }
        let root = self.root.clone();
        let file = format!("{key}.json");
        let record = tokio::task::spawn_blocking(move || {
            super::super::provider_caches::load(
                &root,
                crate::collection_cache::OBSERVATIONS,
                Some(&file),
                true,
            )
            .ok()
            .flatten()
        })
        .await
        .ok()
        .flatten();
        entries.insert(
            key.to_owned(),
            Entry {
                record: record.clone(),
                written: true,
            },
        );
        record
    }

    async fn write_pending(&self, entries: &mut BTreeMap<String, Entry>) {
        let pending: Vec<(String, Value)> = entries
            .iter()
            .filter(|(_, entry)| !entry.written)
            .filter_map(|(key, entry)| Some((key.clone(), entry.record.clone()?)))
            .collect();
        for (key, record) in pending {
            let owners = self.owners.clone();
            let root = self.root.clone();
            let name = key.clone();
            let kept =
                tokio::task::spawn_blocking(move || write_newer(&owners, &root, &name, record))
                    .await
                    .ok()
                    .flatten();
            if let Some(entry) = entries.get_mut(&key) {
                if let Some(kept) = kept {
                    entry.record = Some(kept);
                    entry.written = true;
                } else {
                    entry.written = false;
                }
            }
        }
    }

    pub(super) async fn saved_observation(&self, key: &str) -> Option<Value> {
        let mut entries = self.observations.entries.lock().await;
        self.stored(&mut entries, key).await
    }

    pub(super) async fn keep_observation(&self, key: String, mut record: Value) {
        if record["saved"]["reading"].is_object() {
            record["saved"]["at"] = json!(super::now_at_least(0));
        }
        let mut entries = self.observations.entries.lock().await;
        let current = self.stored(&mut entries, &key).await;
        if record["saved"].is_object()
            && record["saved"].get(banked::SLOT).is_none()
            && let Some(slot) = banked::carried(current.as_ref())
        {
            record["saved"][banked::SLOT] = slot;
        }
        let newer = match (order(&record), current.as_ref().and_then(order)) {
            (Some(new), Some(old)) => new >= old,
            (new, _) => new.is_some(),
        };
        if newer {
            entries.insert(
                key,
                Entry {
                    record: Some(record),
                    written: false,
                },
            );
        }
        self.write_pending(&mut entries).await;
    }

    /// Keep one read of the list in the account's own record. The list is an addition, so the
    /// account's newer saved copy is the one it joins.
    pub(super) async fn keep_banked(&self, identity_key: &str, read: banked::Read, now: i64) {
        let identity = json!({
            "kind": banked::IDENTITY_KIND,
            "key": identity_key
        });
        let key = super::identity_key(&self.root, banked::PROVIDER, &identity);
        let mut entries = self.observations.entries.lock().await;
        let mut record = self
            .stored(&mut entries, &key)
            .await
            .unwrap_or_else(|| banked::record(&key, &identity));
        if !banked::join(&mut record, Some(read), now) {
            return;
        }
        entries.insert(
            key,
            Entry {
                record: Some(record),
                written: false,
            },
        );
        self.write_pending(&mut entries).await;
    }

    pub(super) async fn forget_observation(
        &self,
        key: String,
        identity: &Value,
        refused_at: i64,
        from: impl Fn(&Value) -> bool,
    ) {
        let refused_at = super::now_at_least(refused_at);
        let mut entries = self.observations.entries.lock().await;
        let current = self.stored(&mut entries, &key).await;
        let forget = current.as_ref().is_some_and(|record| {
            record["saved"].is_object()
                && !banked::only_in(record)
                && from(&record["saved"]["host"])
                && order(record).is_some_and(|at| at <= refused_at)
        });
        if forget {
            let record = forgotten(&key, identity, refused_at, current.as_ref());
            entries.insert(
                key,
                Entry {
                    record: Some(record),
                    written: false,
                },
            );
        }
        self.write_pending(&mut entries).await;
    }

    pub(super) async fn refuse_account(
        &self,
        key: String,
        identity: &Value,
        refused_at: i64,
        seen: Option<i64>,
    ) {
        let refused_at = super::now_at_least(refused_at);
        let mut entries = self.observations.entries.lock().await;
        let current = self.stored(&mut entries, &key).await;
        if current
            .as_ref()
            .and_then(order)
            .is_none_or(|at| at <= refused_at)
        {
            let through = seen
                .into_iter()
                .chain(sampled_through(current.as_ref()))
                .max();
            let mut record = forgotten(&key, identity, refused_at, current.as_ref());
            record["primaryFailure"]["noQuota"] = json!({"through": through});
            entries.insert(
                key,
                Entry {
                    record: Some(record),
                    written: false,
                },
            );
        }
        self.write_pending(&mut entries).await;
    }

    /// Take the list out of the record of every account that `held` no longer names: it was read with
    /// a login that is gone.
    pub(super) async fn forget_removed_lists(&self, held: &BTreeSet<&str>) {
        let mut entries = self.observations.entries.lock().await;
        for entry in entries.values_mut() {
            let Some(record) = entry.record.as_mut() else {
                continue;
            };
            let gone = record["identity"]["kind"] == banked::IDENTITY_KIND
                && record["identity"]["key"]
                    .as_str()
                    .is_some_and(|key| !held.contains(key));
            if gone && banked::drop_from(record) {
                entry.written = false;
            }
        }
        self.write_pending(&mut entries).await;
    }

    pub(super) async fn retry_observations(&self) {
        let mut entries = self.observations.entries.lock().await;
        self.write_pending(&mut entries).await;
    }
}

#[cfg(test)]
mod tests {
    use super::super::Producer;
    use aac_test_support::tempfile;
    use serde_json::{Value, json};

    fn memory(key: &str, at: i64, found: Value) -> Value {
        json!({
            "version":1,"key":key,"identity":null,"primary":null,
            "saved":{"at":at,"found":found,"hosts":[]},"nextAttempt":0
        })
    }

    #[tokio::test]
    async fn an_older_record_never_replaces_a_newer_saved_one() {
        let dir = tempfile::tempdir().expect("fixture root");
        let owners = super::super::tests::collection_owners();
        let key = "d".repeat(64);
        let first = Producer::new(dir.path().to_path_buf(), owners.clone());
        first
            .keep_observation(key.clone(), memory(&key, 200, json!(["newer"])))
            .await;
        let second = Producer::new(dir.path().to_path_buf(), owners.clone());
        second
            .keep_observation(key.clone(), memory(&key, 100, json!(["older"])))
            .await;
        let read_back = Producer::new(dir.path().to_path_buf(), owners)
            .saved_observation(&key)
            .await
            .expect("saved");
        assert_eq!(
            read_back["saved"]["found"],
            json!(["newer"]),
            "a later writer put an older copy back: {read_back}"
        );
    }

    #[tokio::test]
    async fn a_pending_older_copy_never_replaces_a_newer_saved_one() {
        let dir = tempfile::tempdir().expect("fixture root");
        let owners = super::super::tests::collection_owners();
        let key = "e".repeat(64);
        let producer = Producer::new(dir.path().to_path_buf(), owners.clone());
        producer
            .keep_observation(key.clone(), memory(&key, 200, json!(["newer"])))
            .await;
        {
            let mut entries = producer.observations.entries.lock().await;
            entries.insert(
                key.clone(),
                super::Entry {
                    record: Some(memory(&key, 100, json!(["older"]))),
                    written: false,
                },
            );
            producer.write_pending(&mut entries).await;
        }
        let read_back = Producer::new(dir.path().to_path_buf(), owners)
            .saved_observation(&key)
            .await
            .expect("saved");
        assert_eq!(
            read_back["saved"]["found"],
            json!(["newer"]),
            "the later writer's older copy won: {read_back}"
        );
    }

    #[tokio::test]
    async fn an_older_result_never_replaces_a_newer_one() {
        let dir = tempfile::tempdir().expect("fixture root");
        let owners = super::super::tests::collection_owners();
        let key = "c".repeat(64);
        let producer = Producer::new(dir.path().to_path_buf(), owners.clone());
        producer
            .keep_observation(key.clone(), memory(&key, 200, json!(["newer"])))
            .await;
        producer
            .keep_observation(key.clone(), memory(&key, 100, json!(["older"])))
            .await;
        let saved = |record: Option<Value>| record.expect("saved")["saved"]["found"].clone();
        assert_eq!(
            saved(producer.saved_observation(&key).await),
            json!(["newer"])
        );
        let restarted = Producer::new(dir.path().to_path_buf(), owners.clone());
        assert_eq!(
            saved(restarted.saved_observation(&key).await),
            json!(["newer"])
        );
        restarted
            .keep_observation(key.clone(), memory(&key, 300, json!(["latest"])))
            .await;
        assert_eq!(
            saved(restarted.saved_observation(&key).await),
            json!(["latest"])
        );
    }
}
