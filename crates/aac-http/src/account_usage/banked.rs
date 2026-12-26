//! The hour and the join for Antigravity banked resets.
//!
//! The list lives inside the account's own sample under `saved.banked`, never as a new top-level
//! field of an observation record: an older dashboard refuses a record whose top level carries a
//! field it does not know, and a rollback must not throw the whole account away. The hour is
//! derived from the time the list itself was read; a failed try carries its own time so that a
//! round after a failure does not ask again within the same hour.
use serde_json::{Map, Value, json};
use std::path::Path;

/// The sample field that carries the list, its read time and the last failure.
pub(crate) const SLOT: &str = "banked";
/// The first row key; the bars and the details already read `banked*resets`.
pub(crate) const ROW_KEY: &str = "banked_resets";
/// The identity kind an Antigravity account is saved under.
pub(crate) const IDENTITY_KIND: &str = "antigravity-subject";
/// The provider an Antigravity account's observation record is keyed by.
pub(crate) const PROVIDER: &str = "antigravity";
/// One read an hour for each account.
pub(crate) const DUE_MS: i64 = 3_600_000;

/// What one read answered, as the agent verb reports it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Read {
    /// The list, and the clock the read happened on.
    Ok { resets: Vec<Value>, read_at_ms: i64 },
    /// The answer carried no list, or an empty one.
    NoList { read_at_ms: i64 },
    /// The read did not happen; `code` is the agent's fixed word.
    Failed { code: &'static str },
}

impl Read {
    /// The read this agent answer describes, or `Failed` for a refused or unreadable answer.
    pub(crate) fn of(answer: &Value) -> Self {
        if answer.get("status").and_then(Value::as_str) != Some("ok")
            && answer.get("status").and_then(Value::as_str) != Some("no_list")
        {
            return Read::Failed {
                code: match answer.get("reason").and_then(Value::as_str) {
                    Some("busy") => "busy",
                    Some("timeout") => "timeout",
                    Some("start" | "spawn") => "start",
                    _ => "unavailable",
                },
            };
        }
        let read_at_ms = match answer.get("readAtMs").and_then(Value::as_i64) {
            Some(at) if at > 0 => at,
            _ => return Read::Failed { code: "shape" },
        };
        let resets = answer
            .get("resets")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if resets.is_empty() {
            return Read::NoList { read_at_ms };
        }
        let kept: Vec<Value> = resets
            .into_iter()
            .filter(|row| {
                row.get("resetId").and_then(Value::as_str).is_some()
                    && row.get("remaining").and_then(Value::as_u64).is_some()
            })
            .collect();
        if kept.is_empty() {
            return Read::NoList { read_at_ms };
        }
        Read::Ok {
            resets: kept,
            read_at_ms,
        }
    }
}

fn time(slot: Option<&Map<String, Value>>, field: &str) -> Option<i64> {
    slot?.get(field)?.as_i64().filter(|at| *at > 0)
}

fn inside_hour(slot: Option<&Map<String, Value>>, field: &str, now_ms: i64) -> bool {
    time(slot, field).is_some_and(|at| at.saturating_add(DUE_MS) > now_ms)
}

/// True when this round should ask for the list: no read yet, a read older than an hour, and no
/// failure inside the same hour.
pub(crate) fn due_at(slot: Option<&Value>, now_ms: i64) -> bool {
    let slot = slot.and_then(Value::as_object);
    if inside_hour(slot, "failedAtMs", now_ms) {
        return false;
    }
    !inside_hour(slot, "readAtMs", now_ms)
}

/// The observation record of one Antigravity account, as the dashboard saved it.
fn stored(root: &Path, identity_key: &str) -> Option<Value> {
    let name = record_name(root, identity_key);
    super::provider_caches::load(
        root,
        crate::collection_cache::OBSERVATIONS,
        Some(name.as_str()),
        true,
    )
    .ok()
    .flatten()
}

fn record_name(root: &Path, identity_key: &str) -> String {
    let identity = json!({"kind": IDENTITY_KIND, "key": identity_key});
    format!(
        "{}.json",
        super::producer::identity_key(root, PROVIDER, &identity)
    )
}

/// True when this account's saved list is older than an hour, absent, or its last try failed
/// longer than an hour ago.
pub(crate) fn due(root: &Path, identity_key: &str, now_ms: i64) -> bool {
    due_at(carried(stored(root, identity_key).as_ref()).as_ref(), now_ms)
}

/// The slot an observation record carries, if it carries one.
pub(crate) fn carried(record: Option<&Value>) -> Option<Value> {
    record?
        .get("saved")?
        .get(SLOT)
        .filter(|slot| slot.is_object())
        .cloned()
}

fn iso(ms: i64) -> Option<String> {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|at| at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

/// Put one round's answer into the sample. `None` means this round did not ask: the list keeps its
/// own time and is neither wiped nor made to look new.
pub(crate) fn join(sample: &mut Value, read: Option<Read>, now_ms: i64) -> bool {
    let Some(read) = read else {
        return false;
    };
    let before = sample.get(SLOT).cloned();
    let kept = match read {
        Read::Ok {
            resets,
            read_at_ms,
        } => json!({"readAtMs": read_at_ms, "resets": resets}),
        Read::NoList { read_at_ms } => json!({"readAtMs": read_at_ms, "resets": []}),
        Read::Failed { code } => {
            let mut failed = match before.as_ref().and_then(|slot| slot.as_object()) {
                Some(slot) => slot.clone(),
                None => Map::new(),
            };
            failed.insert("failedAtMs".into(), Value::from(now_ms));
            failed.insert("failedCode".into(), Value::String(code.to_owned()));
            if !failed.contains_key("resets") {
                failed.insert("resets".into(), Value::Array(Vec::new()));
            }
            Value::Object(failed)
        }
    };
    if let Some(object) = sample.as_object_mut() {
        object.insert(SLOT.into(), kept);
        return true;
    }
    false
}

/// The slot this round's read produced, joined into the sample the agent built.
pub(crate) fn attach(sample: &mut Value, answer: &Value, now_ms: i64) -> bool {
    join(sample, Some(Read::of(answer)), now_ms)
}

fn rows_of(slot: &Value) -> Vec<Value> {
    let resets = slot
        .get("resets")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let read_at_ms = slot.get("readAtMs").and_then(Value::as_i64);
    let sampled = read_at_ms.and_then(iso);
    let mut rows = Vec::with_capacity(resets.len());
    for (index, reset) in resets.iter().take(32).enumerate() {
        let Some(row) = reset.as_object() else {
            continue;
        };
        let Some(remaining) = row.get("remaining").and_then(Value::as_u64) else {
            continue;
        };
        let mut window = Map::new();
        window.insert(
            "key".into(),
            Value::String(if index == 0 {
                ROW_KEY.to_owned()
            } else {
                format!("{ROW_KEY}_{}", index + 1)
            }),
        );
        window.insert("kind".into(), Value::String("balance".into()));
        window.insert("remaining".into(), Value::from(remaining));
        window.insert("unit".into(), Value::String("resets".into()));
        if let Some(label) = row.get("label").and_then(Value::as_str) {
            window.insert("label".into(), Value::String(label.to_owned()));
        }
        if let Some(buckets) = row.get("buckets").and_then(Value::as_array) {
            window.insert("clears".into(), Value::Array(buckets.clone()));
        }
        if row.get("claimable") == Some(&Value::Bool(true)) {
            window.insert("claimable".into(), Value::Bool(true));
        }
        if let Some(reason) = row.get("reason").and_then(Value::as_str) {
            window.insert("reason".into(), Value::String(reason.to_owned()));
        }
        if let Some(expires_at_ms) = row.get("expiresAtMs").and_then(Value::as_i64)
            && let Some(expires) = iso(expires_at_ms)
        {
            window.insert("expiresAt".into(), Value::String(expires));
        }
        if let Some(sampled) = &sampled {
            window.insert("sampledAt".into(), Value::String(sampled.clone()));
        }
        rows.push(Value::Object(window));
    }
    rows
}

fn banked_key(window: &Value) -> bool {
    window
        .get("key")
        .and_then(Value::as_str)
        .is_some_and(|key| key == ROW_KEY || key.starts_with(&format!("{ROW_KEY}_")))
}

/// The row's windows with this account's banked rows in place of any older ones, keeping every
/// other window as it is. No slot takes the banked rows away.
pub(crate) fn put(row: &mut Value, slot: Option<&Value>) -> bool {
    let rows = slot.map(rows_of).unwrap_or_default();
    let Some(object) = row.as_object_mut() else {
        return false;
    };
    let Some(windows) = object.get_mut("windows").and_then(Value::as_array_mut) else {
        return false;
    };
    windows.retain(|window| !banked_key(window));
    windows.extend(rows);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3_600_000;

    fn list() -> Vec<Value> {
        json!([{"resetId": "one", "remaining": 2, "claimable": true, "buckets": ["weekly"],
                "label": "Weekly reset", "expiresAtMs": 1_799_107_200_000i64},
               {"resetId": "two", "remaining": 1, "claimable": false, "buckets": ["daily"],
                "reason": "usage-below-threshold"}])
            .as_array()
            .cloned()
            .unwrap_or_default()
    }

    fn sample_with(read: Option<Read>, now: i64) -> Value {
        let mut sample = json!({"windows": []});
        join(&mut sample, read, now);
        sample
    }

    fn listed(read_at: i64) -> Value {
        sample_with(
            Some(Read::Ok {
                resets: list(),
                read_at_ms: read_at,
            }),
            read_at,
        )
    }

    fn record(sample: &Value) -> Value {
        json!({"version": 1, "key": "k", "identity": null, "primary": null,
               "saved": {"reading": {"status": "ok"}, "shown": null, "host": null,
                         (SLOT): sample[SLOT].clone()},
               "nextAttempt": 0})
    }

    #[test]
    fn no_list_yet_asks_and_a_round_that_did_not_ask_does_nothing() {
        let now = 1_800_000_000_000;
        let mut sample = json!({"windows": []});
        assert!(due_at(None, now), "a fresh account asks");
        assert!(!join(&mut sample, None, now), "no read changed nothing");
        assert_eq!(sample, json!({"windows": []}));
    }

    #[test]
    fn a_list_is_kept_with_the_time_it_was_read_and_waits_an_hour() {
        let read_at = 1_800_000_000_000;
        let mut sample = listed(read_at);
        assert!(!due_at(sample.get(SLOT), read_at + HOUR - 1), "inside the hour it waits");
        assert!(due_at(sample.get(SLOT), read_at + HOUR), "after the hour it asks again");
        assert_eq!(sample[SLOT]["resets"].as_array().unwrap().len(), 2);
        assert!(!join(&mut sample, None, read_at + 1), "a later round that did not ask kept it");
        assert_eq!(sample[SLOT]["readAtMs"], read_at);
    }

    #[test]
    fn fifty_nine_rounds_without_a_read_keep_the_list_and_its_time() {
        let read_at = 1_800_000_000_000;
        let mut sample = listed(read_at);
        for round in 1..60 {
            let now = read_at + i64::from(round) * 60_000;
            assert!(!due_at(sample.get(SLOT), now), "round {round} asked inside the hour");
            join(&mut sample, None, now);
            assert_eq!(sample[SLOT]["readAtMs"], read_at);
            assert_eq!(sample[SLOT]["resets"].as_array().unwrap().len(), 2);
        }
    }

    #[test]
    fn a_failure_keeps_the_last_list_and_its_own_time_and_stops_asking() {
        let read_at = 1_800_000_000_000;
        let mut sample = listed(read_at);
        let failed_at = read_at + HOUR + 1;
        join(&mut sample, Some(Read::Failed { code: "busy" }), failed_at);
        assert_eq!(
            sample[SLOT]["resets"].as_array().unwrap().len(),
            2,
            "a failed read wiped the list"
        );
        assert_eq!(sample[SLOT]["readAtMs"], read_at);
        assert_eq!(sample[SLOT]["failedAtMs"], failed_at);
        assert!(
            !due_at(sample.get(SLOT), failed_at + HOUR - 1),
            "a failure asks again at once"
        );
        assert!(due_at(sample.get(SLOT), failed_at + HOUR));
    }

    #[test]
    fn a_read_without_a_list_takes_the_rows_away_and_remembers_the_hour() {
        let read_at = 1_800_000_000_000;
        let mut sample = listed(read_at);
        let gone_at = read_at + HOUR + 1;
        assert!(join(
            &mut sample,
            Some(Read::NoList {
                read_at_ms: gone_at
            }),
            gone_at
        ));
        assert_eq!(sample[SLOT]["resets"], json!([]));
        assert_eq!(sample[SLOT]["readAtMs"], gone_at);
        let mut row = json!({"windows": []});
        assert!(put(&mut row, sample.get(SLOT)));
        assert_eq!(row["windows"], json!([]), "a list that is gone is not shown");
        assert!(!due_at(sample.get(SLOT), gone_at + 1), "the empty read still waits its hour");
    }

    #[test]
    fn rows_carry_the_label_the_count_the_buckets_and_the_expiry() {
        let read_at = 1_800_000_000_000;
        let sample = listed(read_at);
        let mut row = json!({"windows": [{"key": "gemini-5h", "usedPercent": 12.0}]});
        assert!(put(&mut row, sample.get(SLOT)));
        let windows = row["windows"].as_array().unwrap();
        assert_eq!(windows.len(), 3);
        assert_eq!(windows[0]["key"], "gemini-5h");
        assert_eq!(windows[1]["key"], "banked_resets");
        assert_eq!(windows[1]["kind"], "balance");
        assert_eq!(windows[1]["remaining"], 2);
        assert_eq!(windows[1]["unit"], "resets");
        assert_eq!(windows[1]["label"], "Weekly reset");
        assert_eq!(windows[1]["clears"], json!(["weekly"]));
        assert_eq!(windows[1]["claimable"], true);
        assert_eq!(windows[1]["expiresAt"], "2027-01-05T00:00:00Z");
        assert_eq!(windows[1]["sampledAt"], "2027-01-15T08:00:00Z");
        assert_eq!(windows[2]["key"], "banked_resets_2");
        assert_eq!(windows[2]["reason"], "usage-below-threshold");
    }

    #[test]
    fn a_second_put_replaces_the_older_rows_instead_of_adding_more() {
        let read_at = 1_800_000_000_000;
        let sample = listed(read_at);
        let mut row = json!({"windows": []});
        assert!(put(&mut row, sample.get(SLOT)));
        assert!(put(&mut row, sample.get(SLOT)));
        let keys: Vec<&str> = row["windows"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|window| window["key"].as_str())
            .collect();
        assert_eq!(keys, ["banked_resets", "banked_resets_2"]);
        assert!(put(&mut row, None), "a row without a list loses its rows");
        assert_eq!(row["windows"], json!([]));
    }

    #[test]
    fn the_record_carries_the_slot_and_a_record_without_one_carries_nothing() {
        let sample = listed(1_800_000_000_000);
        let record = record(&sample);
        assert_eq!(carried(Some(&record)), Some(sample[SLOT].clone()));
        assert_eq!(carried(Some(&json!({"saved": null}))), None, "no saved record");
        assert_eq!(carried(None), None);
        assert_eq!(
            carried(Some(&json!({"saved": {(SLOT): []}}))),
            None,
            "a slot that is not a slot"
        );
    }

    #[test]
    fn an_agent_answer_is_read_as_a_list_a_no_list_or_a_failure() {
        assert_eq!(
            Read::of(&json!({"status": "ok", "readAtMs": 7, "resets": list()})),
            Read::Ok {
                resets: list(),
                read_at_ms: 7,
            }
        );
        assert_eq!(
            Read::of(&json!({"status": "no_list", "readAtMs": 7, "resets": []})),
            Read::NoList { read_at_ms: 7 }
        );
        assert_eq!(
            Read::of(&json!({"status": "unavailable", "reason": "busy", "resets": []})),
            Read::Failed { code: "busy" }
        );
        assert_eq!(
            Read::of(&json!({"status": "ok", "resets": []})),
            Read::Failed { code: "shape" }
        );
        assert_eq!(
            Read::of(&json!({"status": "ok", "readAtMs": 7, "resets": [{"resetId": "a"}]})),
            Read::NoList { read_at_ms: 7 }
        );
    }

    #[test]
    fn the_verb_answer_is_attached_to_the_sample_it_answered_for() {
        let mut sample = json!({"windows": []});
        let answer = json!({"status": "ok", "readAtMs": 9, "resets": list()});
        assert!(attach(&mut sample, &answer, 9));
        assert_eq!(sample[SLOT]["readAtMs"], 9);
        assert_eq!(sample[SLOT]["resets"].as_array().unwrap().len(), 2);
    }
}
