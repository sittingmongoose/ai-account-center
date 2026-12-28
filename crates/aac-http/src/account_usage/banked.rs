//! The hour and the join for Antigravity banked resets.
//!
//! The list lives inside the account's own sample under `saved.banked`, never as a new top-level
//! field of an observation record: an older dashboard refuses a record whose top level carries a
//! field it does not know, and a rollback must not throw the whole account away. The hour is
//! derived from the time the list itself was read; a failed try carries its own time so that a
//! round after a failure does not ask again within the same hour.
use super::producer::reading::FUTURE_SLACK_MS;
use serde_json::{Map, Value, json};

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
/// The word a reset without a name of its own carries, so the row reaches `usage.json`.
const LABEL: &str = "Banked reset";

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
        let readable = resets.iter().all(|row| {
            row.get("resetId").and_then(Value::as_str).is_some()
                && row.get("remaining").and_then(Value::as_u64).is_some()
        });
        if !readable {
            return Read::Failed { code: "shape" };
        }
        Read::Ok { resets, read_at_ms }
    }
}

fn time(slot: Option<&Map<String, Value>>, field: &str) -> Option<i64> {
    slot?.get(field)?.as_i64().filter(|at| *at > 0)
}

/// Whether the clock is still in the hour that began at the time under `field`. A time further
/// ahead than the readings' own slack came from a clock that was wrong and opens no hour.
fn inside_hour(slot: Option<&Map<String, Value>>, field: &str, now_ms: i64) -> bool {
    time(slot, field)
        .is_some_and(|at| at <= now_ms + FUTURE_SLACK_MS && now_ms < at.saturating_add(DUE_MS))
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

/// Whether a list was read later than the one an account keeps.
pub(crate) fn newer(read: &Read, slot: Option<&Value>) -> bool {
    let at = match read {
        Read::Ok { read_at_ms, .. } | Read::NoList { read_at_ms } => *read_at_ms,
        Read::Failed { .. } => return false,
    };
    time(slot.and_then(Value::as_object), "readAtMs").is_none_or(|kept| kept < at)
}

/// The slot an observation record carries, if it carries one.
pub(crate) fn carried(record: Option<&Value>) -> Option<Value> {
    record?
        .get("saved")?
        .get(SLOT)
        .filter(|slot| slot.is_object())
        .cloned()
}

/// True when an account's record keeps the list and no reading beside it.
pub(crate) fn only_in(record: &Value) -> bool {
    record["saved"]
        .as_object()
        .is_some_and(|saved| saved.len() == 1 && saved.contains_key(SLOT))
}

/// Take the list out of an account's record, leaving everything else. True when there was one.
pub(crate) fn drop_from(record: &mut Value) -> bool {
    let Some(saved) = record.get_mut("saved").and_then(Value::as_object_mut) else {
        return false;
    };
    let had = saved.remove(SLOT).is_some();
    if had && saved.is_empty() {
        record["saved"] = Value::Null;
    }
    had
}

fn iso(ms: i64) -> Option<String> {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|at| at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
}

/// The record of one account that has never been saved, so a list can be kept before its usage is.
pub(crate) fn record(key: &str, identity: &Value) -> Value {
    json!({
        "version": 1,
        "key": key,
        "identity": {"kind": identity["kind"], "key": identity["key"]},
        "primary": null,
        "saved": null,
        "nextAttempt": 0
    })
}

/// Put one round's answer into the account's record. `None` means this round did not ask: the list
/// keeps its own time and is neither wiped nor made to look new. A `busy` answer is not a failed
/// try: the account stays due and nothing is written.
pub(crate) fn join(record: &mut Value, read: Option<Read>, now_ms: i64) -> bool {
    let Some(read) = read else {
        return false;
    };
    let before = carried(Some(record));
    let kept = match read {
        Read::Ok { resets, read_at_ms } => json!({"readAtMs": read_at_ms, "resets": resets}),
        Read::NoList { read_at_ms } => json!({"readAtMs": read_at_ms, "resets": []}),
        Read::Failed { code: "busy" } => return false,
        Read::Failed { code } => {
            let mut failed = match before.as_ref().and_then(Value::as_object) {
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
    let Some(object) = record.as_object_mut() else {
        return false;
    };
    match object.get_mut("saved").and_then(Value::as_object_mut) {
        Some(saved) => {
            saved.insert(SLOT.into(), kept);
        }
        None => {
            object.insert("saved".into(), json!({SLOT: kept}));
        }
    }
    true
}

/// The row's own name, or the plain word when Google gave none or gave one `usage.json` cannot
/// carry: the projection refuses a label that is empty, longer than 80 units or has a control.
fn label_of(row: &Map<String, Value>) -> String {
    row.get("label")
        .and_then(Value::as_str)
        .filter(|label| {
            let len: usize = label.chars().map(char::len_utf16).sum();
            (1..=80).contains(&len) && !label.chars().any(|c| c < '\u{20}' || c == '\u{7f}')
        })
        .map_or_else(|| LABEL.to_owned(), str::to_owned)
}

fn rows_of(slot: &Value, now_ms: i64) -> Vec<Value> {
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
        let expires_at_ms = row.get("expiresAtMs").and_then(Value::as_i64);
        if expires_at_ms.is_some_and(|at| at <= now_ms) {
            continue;
        }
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
        window.insert("label".into(), Value::String(label_of(row)));
        if let Some(buckets) = row.get("buckets").and_then(Value::as_array) {
            window.insert("clears".into(), Value::Array(buckets.clone()));
        }
        if row.get("claimable") == Some(&Value::Bool(true)) {
            window.insert("claimable".into(), Value::Bool(true));
        }
        if let Some(reason) = row.get("reason").and_then(Value::as_str) {
            window.insert("reason".into(), Value::String(reason.to_owned()));
        }
        if let Some(expires) = expires_at_ms.and_then(iso) {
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
/// other window as it is. No slot, or an entry whose expiry has passed, is not shown.
pub(crate) fn put(row: &mut Value, slot: Option<&Value>, now_ms: i64) -> bool {
    let rows = slot.map(|slot| rows_of(slot, now_ms)).unwrap_or_default();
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
    const READ_AT: i64 = 1_800_000_000_000;

    fn identity() -> Value {
        json!({"kind": IDENTITY_KIND, "key": "subject-1"})
    }

    fn list() -> Vec<Value> {
        json!([{"resetId": "one", "remaining": 2, "claimable": true, "buckets": ["weekly"],
                "label": "Weekly reset", "expiresAtMs": READ_AT + 7 * 86_400_000},
               {"resetId": "two", "remaining": 1, "claimable": false, "buckets": ["daily"],
                "reason": "usage-below-threshold"}])
        .as_array()
        .cloned()
        .unwrap_or_default()
    }

    fn recorded(read: Option<Read>, now: i64) -> Value {
        let mut record = record("k", &identity());
        join(&mut record, read, now);
        record
    }

    fn listed() -> Value {
        recorded(
            Some(Read::Ok {
                resets: list(),
                read_at_ms: READ_AT,
            }),
            READ_AT,
        )
    }

    #[test]
    fn r1agb_4a_a_list_from_a_clock_that_was_a_day_ahead_is_due_again() {
        let slot = json!({"readAtMs": READ_AT + 24 * HOUR, "resets": []});
        assert!(due_at(Some(&slot), READ_AT));
    }

    #[test]
    fn a_failed_try_from_a_clock_that_was_a_day_ahead_opens_no_hour() {
        let slot = json!({"failedAtMs": READ_AT + 24 * HOUR, "resets": []});
        assert!(due_at(Some(&slot), READ_AT));
        let slot = json!({"readAtMs": READ_AT + 20_000, "resets": []});
        assert!(
            !due_at(Some(&slot), READ_AT),
            "a list read just after its round began is this hour's list"
        );
    }

    #[test]
    fn r1agb_4b_a_list_read_a_minute_ago_is_not_due() {
        let slot = json!({"readAtMs": READ_AT - 60_000, "resets": []});
        assert!(!due_at(Some(&slot), READ_AT));
    }

    #[test]
    fn no_list_yet_asks_and_a_round_that_did_not_ask_does_nothing() {
        let now = 1_800_000_000_000;
        let mut record = record("k", &identity());
        assert!(due_at(None, now), "a fresh account asks");
        assert_eq!(carried(Some(&record)), None);
        assert!(!join(&mut record, None, now), "no read changed nothing");
        assert_eq!(record["saved"], Value::Null);
    }

    #[test]
    fn a_list_is_kept_with_the_time_it_was_read_and_waits_an_hour() {
        let mut record = listed();
        let slot = carried(Some(&record));
        assert!(
            !due_at(slot.as_ref(), READ_AT + HOUR - 1),
            "inside the hour it waits"
        );
        assert!(
            due_at(slot.as_ref(), READ_AT + HOUR),
            "after the hour it asks again"
        );
        assert_eq!(
            carried(Some(&record)).expect("slot")["resets"]
                .as_array()
                .expect("resets")
                .len(),
            2
        );
        assert!(
            !join(&mut record, None, READ_AT + 1),
            "a later round that did not ask kept it"
        );
        assert_eq!(carried(Some(&record)).expect("slot")["readAtMs"], READ_AT);
    }

    #[test]
    fn fifty_nine_rounds_without_a_read_keep_the_list_and_its_time() {
        let mut record = listed();
        for round in 1..60 {
            let now = READ_AT + i64::from(round) * 60_000;
            assert!(
                !due_at(carried(Some(&record)).as_ref(), now),
                "round {round} asked inside the hour"
            );
            join(&mut record, None, now);
            let slot = carried(Some(&record)).expect("slot");
            assert_eq!(slot["readAtMs"], READ_AT);
            assert_eq!(slot["resets"].as_array().expect("resets").len(), 2);
        }
    }

    #[test]
    fn a_failure_keeps_the_last_list_and_its_own_time_and_stops_asking() {
        let mut record = listed();
        let failed_at = READ_AT + HOUR + 1;
        join(
            &mut record,
            Some(Read::Failed { code: "timeout" }),
            failed_at,
        );
        let slot = carried(Some(&record)).expect("slot");
        assert_eq!(
            slot["resets"].as_array().expect("resets").len(),
            2,
            "a failed read wiped the list"
        );
        assert_eq!(slot["readAtMs"], READ_AT);
        assert_eq!(slot["failedAtMs"], failed_at);
        assert!(
            !due_at(Some(&slot), failed_at + HOUR - 1),
            "a failure asks again at once"
        );
        assert!(due_at(Some(&slot), failed_at + HOUR));
    }

    #[test]
    fn a_busy_answer_is_not_a_failed_try_and_the_account_stays_due() {
        let mut record = listed();
        let busy_at = READ_AT + HOUR + 1;
        assert!(
            !join(&mut record, Some(Read::Failed { code: "busy" }), busy_at),
            "a busy answer wrote a failed try"
        );
        let slot = carried(Some(&record)).expect("slot");
        assert_eq!(slot.get("failedAtMs"), None, "{slot}");
        assert!(
            due_at(Some(&slot), busy_at),
            "busy took the account out of its hour"
        );
    }

    #[test]
    fn a_read_without_a_list_takes_the_rows_away_and_remembers_the_hour() {
        let mut record = listed();
        let gone_at = READ_AT + HOUR + 1;
        assert!(join(
            &mut record,
            Some(Read::NoList {
                read_at_ms: gone_at
            }),
            gone_at
        ));
        let slot = carried(Some(&record)).expect("slot");
        assert_eq!(slot["resets"], json!([]));
        assert_eq!(slot["readAtMs"], gone_at);
        let mut row = json!({"windows": []});
        assert!(put(&mut row, Some(&slot), gone_at));
        assert_eq!(
            row["windows"],
            json!([]),
            "a list that is gone is not shown"
        );
        assert!(
            !due_at(Some(&slot), gone_at + 1),
            "the empty read still waits its hour"
        );
    }

    #[test]
    fn rows_carry_the_label_the_count_the_buckets_and_the_expiry() {
        let mut row = json!({"windows": [{"key": "gemini-5h", "usedPercent": 12.0}]});
        assert!(put(&mut row, carried(Some(&listed())).as_ref(), READ_AT));
        let windows = row["windows"].as_array().expect("windows");
        assert_eq!(windows.len(), 3);
        assert_eq!(windows[0]["key"], "gemini-5h");
        assert_eq!(windows[1]["key"], "banked_resets");
        assert_eq!(windows[1]["kind"], "balance");
        assert_eq!(windows[1]["remaining"], 2);
        assert_eq!(windows[1]["unit"], "resets");
        assert_eq!(windows[1]["label"], "Weekly reset");
        assert_eq!(windows[1]["clears"], json!(["weekly"]));
        assert_eq!(windows[1]["claimable"], true);
        assert_eq!(windows[1]["expiresAt"], "2027-01-22T08:00:00.000Z");
        assert_eq!(windows[1]["sampledAt"], iso(READ_AT).expect("iso").as_str());
        assert_eq!(windows[2]["key"], "banked_resets_2");
        assert_eq!(windows[2]["reason"], "usage-below-threshold");
    }

    #[test]
    fn a_reset_google_left_unnamed_still_carries_a_word_usage_json_keeps() {
        let long = "w".repeat(81);
        let mut record = record("k", &identity());
        join(
            &mut record,
            Some(Read::Ok {
                resets: json!([
                    {"resetId": "named", "remaining": 1, "label": "Weekly reset"},
                    {"resetId": "unnamed", "remaining": 1},
                    {"resetId": "empty", "remaining": 1, "label": ""},
                    {"resetId": "too-long", "remaining": 1, "label": long}
                ])
                .as_array()
                .cloned()
                .unwrap_or_default(),
                read_at_ms: READ_AT,
            }),
            READ_AT,
        );
        let mut row = json!({"windows": []});
        assert!(put(&mut row, carried(Some(&record)).as_ref(), READ_AT));
        let labels: Vec<&str> = row["windows"]
            .as_array()
            .expect("windows")
            .iter()
            .filter_map(|window| window["label"].as_str())
            .collect();
        assert_eq!(
            labels,
            [
                "Weekly reset",
                "Banked reset",
                "Banked reset",
                "Banked reset"
            ],
            "a row without a label of its own is dropped from usage.json: {row}"
        );
    }

    #[test]
    fn an_entry_that_expired_between_two_reads_is_gone() {
        let mut record = record("k", &identity());
        join(
            &mut record,
            Some(Read::Ok {
                resets: json!([
                    {"resetId": "old", "remaining": 1, "expiresAtMs": READ_AT},
                    {"resetId": "new", "remaining": 1, "expiresAtMs": READ_AT + HOUR}
                ])
                .as_array()
                .cloned()
                .unwrap_or_default(),
                read_at_ms: READ_AT,
            }),
            READ_AT,
        );
        let mut row = json!({"windows": []});
        assert!(put(&mut row, carried(Some(&record)).as_ref(), READ_AT));
        let keys: Vec<&str> = row["windows"]
            .as_array()
            .expect("windows")
            .iter()
            .filter_map(|window| window["key"].as_str())
            .collect();
        assert_eq!(keys, ["banked_resets_2"], "an expired entry stayed: {row}");
    }

    #[test]
    fn a_second_put_replaces_the_older_rows_instead_of_adding_more() {
        let slot = carried(Some(&listed()));
        let mut row = json!({"windows": []});
        assert!(put(&mut row, slot.as_ref(), READ_AT));
        assert!(put(&mut row, slot.as_ref(), READ_AT));
        let keys: Vec<&str> = row["windows"]
            .as_array()
            .expect("windows")
            .iter()
            .filter_map(|window| window["key"].as_str())
            .collect();
        assert_eq!(keys, ["banked_resets", "banked_resets_2"]);
        assert!(
            put(&mut row, None, READ_AT),
            "a row without a list loses its rows"
        );
        assert_eq!(row["windows"], json!([]));
    }

    #[test]
    fn the_record_carries_the_slot_and_a_record_without_one_carries_nothing() {
        let record = listed();
        assert!(carried(Some(&record)).is_some());
        assert_eq!(
            carried(Some(&json!({"saved": null}))),
            None,
            "no saved record"
        );
        assert_eq!(carried(None), None);
        assert_eq!(
            carried(Some(&json!({"saved": {(SLOT): []}}))),
            None,
            "a slot that is not a slot"
        );
    }

    #[test]
    fn a_list_saved_before_any_usage_is_kept_in_its_own_record() {
        let mut record = record("k", &identity());
        assert!(join(
            &mut record,
            Some(Read::Ok {
                resets: list(),
                read_at_ms: READ_AT
            }),
            READ_AT
        ));
        assert!(record["saved"].is_object(), "{record}");
        assert_eq!(record["saved"][SLOT]["readAtMs"], READ_AT);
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
            Read::Failed { code: "shape" }
        );
    }
}
