use super::{Producer, reading};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const MAX_ENTRIES: usize = 256;

#[derive(Clone, Copy)]
pub(super) struct Login<'a> {
    pub(super) computer: Option<&'a str>,
    pub(super) own: bool,
}

impl Login<'_> {
    pub(super) const OWN: Login<'static> = Login {
        computer: None,
        own: true,
    };

    fn gave(self, host: &Value) -> bool {
        match host["id"].as_str() {
            Some(id) => self.computer == Some(id),
            None => host.is_null() && self.own,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Ending<'a> {
    Refused(Login<'a>),
    SignedOut(Login<'a>),
    NoQuota { seen: Option<i64> },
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
    let asked = reading::moment(&saved["reading"]["fetchedAt"])
        .or_else(|| reading::moment(&saved["reading"]["sampledAt"]));
    let kept = saved["at"].as_i64();
    match (asked, kept) {
        (Some(asked), Some(kept)) => Some(asked.min(kept)),
        (asked, kept) => asked.or(kept),
    }
    .or_else(|| record["primaryFailure"]["refusedAt"].as_i64())
}

fn forgotten(key: &str, identity: &Value, refused_at: i64) -> Value {
    json!({
        "version":1,"key":key,
        "identity":{"kind":identity["kind"],"key":identity["key"]},
        "primary":null,"saved":null,"nextAttempt":0,
        "primaryFailure":{"refusedAt":refused_at}
    })
}

fn after(
    current: Option<&Value>,
    ending: Ending<'_>,
    key: &str,
    identity: &Value,
    at: i64,
) -> Option<Value> {
    if current.and_then(order).is_some_and(|kept| kept > at) {
        return None;
    }
    if let Ending::NoQuota { seen } = ending {
        let through = seen.into_iter().chain(sampled_through(current)).max();
        let mut record = forgotten(key, identity, at);
        record["primaryFailure"]["noQuota"] = json!({"through": through});
        return Some(record);
    }
    let kept = current.filter(|record| {
        record["saved"].is_object()
            && record["identity"]["kind"] == identity["kind"]
            && record["identity"]["key"] == identity["key"]
    })?;
    match ending {
        Ending::Refused(login) if login.gave(&kept["saved"]["host"]) => {
            Some(forgotten(key, identity, at))
        }
        Ending::SignedOut(login) if login.gave(&kept["saved"]["host"]) => {
            Some(forgotten(key, identity, order(kept).unwrap_or(at)))
        }
        Ending::Refused(login) if login.own => {
            let mut record = kept.clone();
            record["primaryFailure"] = json!({"refusedAt": at});
            Some(record)
        }
        _ => None,
    }
}

fn sampled_through(record: Option<&Value>) -> Option<i64> {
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
        if entries.len() >= MAX_ENTRIES
            && let Some(old) = entries
                .iter()
                .find(|(_, entry)| entry.written)
                .map(|(old, _)| old.clone())
        {
            entries.remove(&old);
        }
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
            let written = tokio::task::spawn_blocking(move || {
                crate::collection_cache::write(
                    &owners,
                    &root,
                    crate::collection_cache::OBSERVATIONS,
                    &name,
                    &aac_views::js_json::write(&record),
                )
            })
            .await
            .is_ok_and(|result| result.is_ok());
            if let Some(entry) = entries.get_mut(&key) {
                entry.written = written;
            }
        }
    }

    pub(super) async fn saved_observation(&self, key: &str) -> Option<Value> {
        let mut entries = self.observations.entries.lock().await;
        let mut record = self.stored(&mut entries, key).await;
        if self.saved_only
            && let Some(record) = &mut record
            && record["primaryFailure"]["refusedAt"].is_i64()
        {
            record["saved"] = Value::Null;
        }
        record
    }

    pub(super) async fn keep_observation(&self, key: String, mut record: Value) {
        if record["saved"]["reading"].is_object() {
            record["saved"]["at"] = json!(super::now_at_least(0));
        }
        let mut entries = self.observations.entries.lock().await;
        let current = self.stored(&mut entries, &key).await;
        let current = current.filter(|current| current["identity"] == record["identity"]);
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

    pub(super) async fn end_reading(
        &self,
        key: &str,
        identity: &Value,
        ending: Ending<'_>,
        at: i64,
    ) {
        let mut entries = self.observations.entries.lock().await;
        let current = self.stored(&mut entries, key).await;
        if let Some(record) = after(current.as_ref(), ending, key, identity, at) {
            entries.insert(
                key.to_owned(),
                Entry {
                    record: Some(record),
                    written: false,
                },
            );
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
    use serde_json::{Value, json};

    fn memory(key: &str, at: i64, found: Value) -> Value {
        json!({
            "version":1,"key":key,"identity":null,"primary":null,
            "saved":{"at":at,"found":found,"hosts":[]},"nextAttempt":0
        })
    }

    #[tokio::test]
    async fn memory_stays_bounded_and_the_disk_still_answers() {
        let dir = tempfile::tempdir().expect("fixture root");
        let producer = Producer::new(
            dir.path().to_path_buf(),
            super::super::tests::collection_owners(),
        );
        let key = |n: usize| format!("{n:064x}");
        for n in 0..super::MAX_ENTRIES + 20 {
            producer.saved_observation(&key(n)).await;
        }
        let held = producer.observations.entries.lock().await.len();
        assert_eq!(held, super::MAX_ENTRIES);
        let last = key(super::MAX_ENTRIES + 20);
        producer
            .keep_observation(last.clone(), memory(&last, 200, json!(["kept"])))
            .await;
        for n in 0..super::MAX_ENTRIES + 20 {
            producer.saved_observation(&key(n)).await;
        }
        let kept = producer.saved_observation(&last).await.expect("on disk");
        assert_eq!(kept["saved"]["found"], json!(["kept"]));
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
