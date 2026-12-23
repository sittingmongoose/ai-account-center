use super::{Producer, reading};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicU64, Ordering},
};

const MAX_ENTRIES: usize = 256;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Asked(u64);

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
    questions: AtomicU64,
    held: tokio::sync::Mutex<Held>,
}

#[derive(Default)]
struct Held {
    entries: BTreeMap<String, Entry>,
    settled: Asked,
}

#[derive(Clone)]
struct Entry {
    record: Option<Value>,
    written: bool,
    saved: Asked,
    account_ended: Asked,
    own_refused: Option<(Asked, i64)>,
    ended: BTreeMap<String, Asked>,
}

fn refused_at(record: &mut Value, at: i64) {
    record["primaryFailure"] = json!({"refusedAt": at});
}

fn forgotten(key: &str, identity: &Value, at: i64) -> Value {
    let mut record = json!({
        "version":1,"key":key,
        "identity":{"kind":identity["kind"],"key":identity["key"]},
        "primary":null,"saved":null,"nextAttempt":0
    });
    refused_at(&mut record, at);
    record
}

fn sampled_through(record: Option<&Value>) -> Option<i64> {
    let record = record?;
    reading::moment(&record["saved"]["reading"]["sampledAt"])
        .into_iter()
        .chain(reading::no_quota_through(Some(record)).flatten())
        .max()
}

impl Entry {
    fn loaded(record: Option<Value>, settled: Asked) -> Self {
        Self {
            record,
            written: true,
            saved: settled,
            account_ended: settled,
            own_refused: None,
            ended: BTreeMap::new(),
        }
    }

    fn newest(&self) -> Asked {
        let refused = self.own_refused.map(|(asked, _)| asked);
        self.ended
            .values()
            .copied()
            .chain(refused)
            .fold(self.saved.max(self.account_ended), Asked::max)
    }

    fn before_anyone_is_asked(&self) -> Option<Value> {
        let mut record = self.record.clone()?;
        if record["primaryFailure"]["refusedAt"].is_i64() {
            record["saved"] = Value::Null;
        }
        Some(record)
    }

    fn has_reading(&self) -> bool {
        self.record
            .as_ref()
            .is_some_and(|record| record["saved"].is_object())
    }

    fn put(&mut self, record: Value) {
        self.record = Some(record);
        self.written = false;
    }

    fn keep(&mut self, mut record: Value, asked: Asked) {
        let host = record["saved"]["host"]["id"].as_str().unwrap_or_default();
        let ended = self.ended.get(host).is_some_and(|ended| asked < *ended);
        let replaced = self.has_reading() && asked < self.saved;
        if ended || replaced || asked < self.account_ended {
            return;
        }
        if let Some((refused, at)) = self.own_refused
            && asked < refused
        {
            refused_at(&mut record, at);
        }
        self.saved = asked;
        self.put(record);
    }

    fn end(&mut self, key: &str, identity: &Value, ending: Ending<'_>, asked: Asked, at: i64) {
        let newer = asked >= self.saved;
        let (login, refused) = match ending {
            Ending::NoQuota { seen } => {
                self.account_ended = self.account_ended.max(asked);
                if newer {
                    let through = seen
                        .into_iter()
                        .chain(sampled_through(self.record.as_ref()))
                        .max();
                    let mut record = forgotten(key, identity, at);
                    record["primaryFailure"]["noQuota"] = json!({"through": through});
                    self.put(record);
                }
                return;
            }
            Ending::Refused(login) => (login, login.own),
            Ending::SignedOut(login) => (login, false),
        };
        let ended = self
            .ended
            .entry(login.computer.unwrap_or_default().to_owned())
            .or_default();
        *ended = asked.max(*ended);
        if refused && self.own_refused.is_none_or(|(known, _)| known < asked) {
            self.own_refused = Some((asked, at));
        }
        let Some(kept) = self.record.as_ref().filter(|record| {
            newer
                && record["saved"].is_object()
                && record["identity"]["kind"] == identity["kind"]
                && record["identity"]["key"] == identity["key"]
        }) else {
            return;
        };
        if login.gave(&kept["saved"]["host"]) {
            self.put(forgotten(key, identity, at));
        } else if refused {
            let mut kept = kept.clone();
            refused_at(&mut kept, at);
            self.put(kept);
        }
    }
}

impl Held {
    fn make_room(&mut self) {
        if self.entries.len() < MAX_ENTRIES {
            return;
        }
        let written = self.entries.iter().find(|(_, entry)| entry.written);
        if let Some(old) = written.map(|(old, _)| old.clone())
            && let Some(entry) = self.entries.remove(&old)
        {
            self.settled = self.settled.max(entry.newest());
        }
    }
}

#[cfg(test)]
impl Observations {
    pub(super) fn busy(&self) -> bool {
        self.held.try_lock().is_err()
    }

    pub(super) async fn busy_during<T>(&self, work: impl Future<Output = T>) -> T {
        let _held = self.held.lock().await;
        work.await
    }
}

impl Producer {
    pub(super) fn asked(&self) -> Asked {
        Asked(self.observations.questions.fetch_add(1, Ordering::Relaxed) + 1)
    }

    async fn stored<'a>(&self, held: &'a mut Held, key: &str) -> &'a mut Entry {
        if !held.entries.contains_key(key) {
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
            held.make_room();
            held.entries
                .insert(key.to_owned(), Entry::loaded(record, held.settled));
        }
        held.entries.get_mut(key).expect("entry just ensured")
    }

    async fn write_pending(&self, held: &mut Held) {
        let pending: Vec<(String, Value)> = held
            .entries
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
            if let Some(entry) = held.entries.get_mut(&key) {
                entry.written = written;
            }
        }
    }

    pub(super) async fn saved_observation(&self, key: &str) -> Option<Value> {
        let mut held = self.observations.held.lock().await;
        let entry = self.stored(&mut held, key).await;
        if self.saved_only.is_some() {
            entry.before_anyone_is_asked()
        } else {
            entry.record.clone()
        }
    }

    pub(super) async fn keep_observation(&self, key: String, mut record: Value, asked: Asked) {
        if record["saved"]["reading"].is_object() {
            record["saved"]["at"] = json!(super::now_at_least(0));
        }
        let mut held = self.observations.held.lock().await;
        self.stored(&mut held, &key).await.keep(record, asked);
        self.write_pending(&mut held).await;
    }

    pub(super) async fn end_reading(
        &self,
        key: &str,
        identity: &Value,
        ending: Ending<'_>,
        asked: Asked,
    ) {
        let mut held = self.observations.held.lock().await;
        let at = super::now_at_least(0);
        self.stored(&mut held, key)
            .await
            .end(key, identity, ending, asked, at);
        self.write_pending(&mut held).await;
    }

    pub(super) async fn retry_observations(&self) {
        if self.saved_only.is_some() {
            return;
        }
        let mut held = self.observations.held.lock().await;
        self.write_pending(&mut held).await;
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::Producer;
    use super::{Asked, Ending, Entry, Login, reading};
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
        let held = producer.observations.held.lock().await.entries.len();
        assert_eq!(held, super::MAX_ENTRIES);
        let last = key(super::MAX_ENTRIES + 20);
        producer
            .keep_observation(
                last.clone(),
                memory(&last, 200, json!(["kept"])),
                producer.asked(),
            )
            .await;
        for n in 0..super::MAX_ENTRIES + 20 {
            producer.saved_observation(&key(n)).await;
        }
        let kept = producer.saved_observation(&last).await.expect("on disk");
        assert_eq!(kept["saved"]["found"], json!(["kept"]));
    }

    #[tokio::test]
    async fn an_answer_that_comes_late_never_replaces_a_newer_one() {
        let dir = tempfile::tempdir().expect("fixture root");
        let owners = super::super::tests::collection_owners();
        let key = "c".repeat(64);
        let producer = Producer::new(dir.path().to_path_buf(), owners.clone());
        let (first, second) = (producer.asked(), producer.asked());
        producer
            .keep_observation(key.clone(), memory(&key, 100, json!(["newer"])), second)
            .await;
        producer
            .keep_observation(key.clone(), memory(&key, 200, json!(["late"])), first)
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
            .keep_observation(
                key.clone(),
                memory(&key, 50, json!(["latest"])),
                restarted.asked(),
            )
            .await;
        assert_eq!(
            saved(restarted.saved_observation(&key).await),
            json!(["latest"]),
            "whatever a file says, a question asked after the start is newer"
        );
    }

    #[tokio::test]
    async fn an_account_that_left_memory_takes_no_answer_from_before() {
        let dir = tempfile::tempdir().expect("fixture root");
        let producer = Producer::new(
            dir.path().to_path_buf(),
            super::super::tests::collection_owners(),
        );
        let key = |n: usize| format!("{n:064x}");
        let (early, ended, after) = (producer.asked(), producer.asked(), producer.asked());
        producer
            .end_reading(
                &key(0),
                &json!({"kind":"fixture","key":"a"}),
                Ending::NoQuota { seen: None },
                ended,
            )
            .await;
        for n in 1..=super::MAX_ENTRIES {
            producer.saved_observation(&key(n)).await;
        }
        for (asked, kept) in [(early, false), (after, true)] {
            producer
                .keep_observation(key(0), memory(&key(0), 200, json!(["kept"])), asked)
                .await;
            let record = producer.saved_observation(&key(0)).await.expect("on disk");
            assert_eq!(record["saved"].is_object(), kept, "{record}");
        }
    }

    pub(in crate::account_usage::producer) const OWN: &str = "";

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub(in crate::account_usage::producer) enum Answer {
        Reading { used: u32 },
        Refused,
        SignedOut,
        NoQuota,
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub(in crate::account_usage::producer) struct Reading {
        login: &'static str,
        asked: u64,
        pub(in crate::account_usage::producer) used: u32,
    }

    #[derive(Clone, Default)]
    pub(in crate::account_usage::producer) struct Model {
        endings: Vec<(Option<&'static str>, u64)>,
        pub(in crate::account_usage::producer) kept: Option<Reading>,
        newest: u64,
        own_refused: u64,
        pub(in crate::account_usage::producer) no_quota: bool,
    }

    impl Model {
        pub(in crate::account_usage::producer) fn hear(
            &mut self,
            login: &'static str,
            answer: Answer,
            asked: u64,
        ) {
            match answer {
                Answer::Reading { used } => {
                    let ended = self.endings.iter().any(|(whose, ended)| {
                        whose.is_none_or(|whose| whose == login) && *ended > asked
                    });
                    if !ended && self.kept.is_none_or(|kept| kept.asked < asked) {
                        self.kept = Some(Reading { login, asked, used });
                        self.newest = asked;
                        self.no_quota = false;
                    }
                }
                Answer::NoQuota => {
                    self.endings.push((None, asked));
                    if asked > self.newest {
                        self.kept = None;
                        self.no_quota = true;
                    }
                }
                Answer::Refused | Answer::SignedOut => {
                    self.endings.push((Some(login), asked));
                    if answer == Answer::Refused && login == OWN {
                        self.own_refused = self.own_refused.max(asked);
                    }
                    self.kept = self
                        .kept
                        .filter(|kept| kept.login != login || kept.asked > asked);
                }
            }
        }

        pub(in crate::account_usage::producer) fn before_anyone_is_asked(&self) -> Option<Reading> {
            self.kept.filter(|kept| kept.asked > self.own_refused)
        }
    }

    const KEY: &str = "k";

    fn record_of(login: &str, used: u32, answered_at: i64) -> Value {
        let at = aac_num::ecma::to_iso_string(answered_at).expect("fixture time");
        let host = (login != OWN).then_some((login, login));
        reading::saved_record(
            KEY,
            &json!({"kind":"fixture","key":"a"}),
            &json!({"status":"ok","fetchedAt":at,"sampledAt":at}),
            json!(used),
            host,
        )
    }

    fn tell(entry: &mut Entry, login: &str, answer: Answer, asked: u64, answered_at: i64) {
        let asked = Asked(asked);
        let whose = Login {
            computer: (login != OWN).then_some(login),
            own: login == OWN,
        };
        let ending = match answer {
            Answer::Reading { used } => {
                return entry.keep(record_of(login, used, answered_at), asked);
            }
            Answer::Refused => Ending::Refused(whose),
            Answer::SignedOut => Ending::SignedOut(whose),
            Answer::NoQuota => Ending::NoQuota { seen: None },
        };
        let identity = json!({"kind":"fixture","key":"a"});
        entry.end(KEY, &identity, ending, asked, answered_at);
    }

    fn shown(record: Option<Value>) -> (Option<u64>, bool) {
        let record = record.as_ref();
        (
            record.and_then(|record| record["saved"]["shown"].as_u64()),
            reading::no_quota_through(record).is_some(),
        )
    }

    fn assert_kept(entry: &Entry, model: &Model, when: &str, past: &[Step]) {
        let expected = |kept: Option<Reading>| {
            let used = kept.map(|kept| u64::from(kept.used));
            (used, model.no_quota)
        };
        assert_eq!(
            shown(entry.record.clone()),
            expected(model.kept),
            "{when}, after {past:?}"
        );
        assert_eq!(
            shown(entry.before_anyone_is_asked()),
            expected(model.before_anyone_is_asked()),
            "{when}, before anyone is asked, after {past:?}"
        );
    }

    #[derive(Clone, Copy, Debug)]
    enum Step {
        Restart,
        Hear {
            login: &'static str,
            answer: Answer,
            clock: i64,
            late: bool,
        },
    }

    fn steps() -> Vec<Step> {
        let mut steps = vec![Step::Restart];
        for late in [false, true] {
            for login in [OWN, "nas1", "1070ti"] {
                for (answer, clock) in [
                    (Answer::Reading { used: 0 }, -3_000),
                    (Answer::Reading { used: 0 }, 3_000),
                    (Answer::Refused, 0),
                    (Answer::SignedOut, 0),
                ] {
                    steps.push(Step::Hear {
                        login,
                        answer,
                        clock,
                        late,
                    });
                }
            }
            steps.push(Step::Hear {
                login: OWN,
                answer: Answer::NoQuota,
                clock: 0,
                late,
            });
        }
        steps
    }

    const WALK: usize = 4;

    fn walk(entry: &Entry, model: &Model, steps: &[Step], past: &mut Vec<Step>, seen: &mut usize) {
        if past.len() == WALK {
            return;
        }
        let turn = past.len() as u64 + 1;
        for step in steps {
            let (mut entry, mut model) = (entry.clone(), model.clone());
            match *step {
                Step::Restart => {
                    entry = Entry::loaded(entry.record, Asked::default());
                }
                Step::Hear { late: true, .. }
                    if !matches!(past.last(), Some(Step::Hear { .. })) =>
                {
                    continue;
                }
                Step::Hear {
                    login,
                    answer,
                    clock,
                    late,
                } => {
                    let asked = if late { 2 * turn - 3 } else { 2 * turn };
                    let answer = match answer {
                        Answer::Reading { .. } => Answer::Reading { used: turn as u32 },
                        ending => ending,
                    };
                    let answered_at = 1_795_600_000_000 + 1_000 * asked as i64 + clock;
                    tell(&mut entry, login, answer, asked, answered_at);
                    model.hear(login, answer, asked);
                }
            }
            past.push(*step);
            *seen += 1;
            assert_kept(&entry, &model, "now", past);
            let mut restarted = entry.clone();
            for when in ["one restart later", "two restarts later"] {
                restarted = Entry::loaded(restarted.record, Asked::default());
                assert_kept(&restarted, &model, when, past);
            }
            walk(&entry, &model, steps, past, seen);
            past.pop();
        }
    }

    #[test]
    fn every_order_of_answers_endings_and_restarts_keeps_the_rule() {
        let mut seen = 0;
        walk(
            &Entry::loaded(None, Asked::default()),
            &Model::default(),
            &steps(),
            &mut Vec::new(),
            &mut seen,
        );
        assert_eq!(seen, 266_478, "sequences");
    }
}
