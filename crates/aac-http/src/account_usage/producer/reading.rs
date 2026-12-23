use super::rows;
use aac_views::antigravity::display_text;
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Grade {
    Failed,
    Rejected,
    Refused,
    Stale,
    Fresh,
}

const PASSING_FAILURES: &[&str] = &[
    "rate_limited",
    "network_error",
    "provider_error",
    "busy",
    "unavailable",
    "invalid_response",
    "error",
    "local_storage_error",
    "source_changed",
];

const REFUSALS: &[&str] = &["needs_sign_in", "no_quota"];

const ENDINGS: &[&str] = &[
    "needs_sign_in",
    "account_mismatch",
    "identity_mismatch",
    "plan_mismatch",
    "team_mismatch",
    "inactive_subscription",
];

const STILL_READING: &str =
    "The first usage read after the start is still running; showing the last saved reading.";
const FIRST_READ_FAILED: &str =
    "The first usage read after the start failed; showing the last saved reading.";

const FUTURE_SLACK_MS: i64 = 5 * 60_000;

pub(super) fn moment(value: &Value) -> Option<i64> {
    rows::stamp(value).and_then(|iso| aac_views::js::parse_date(&iso).ok().flatten())
}

pub(super) fn grade(sample: Option<&Value>, failure: Option<&str>) -> Grade {
    let status = sample.and_then(|reading| reading["status"].as_str());
    let measured = sample.is_some_and(|reading| {
        rows::stamp(&reading["sampledAt"]).is_some()
            && !rows::windows(&reading["windows"], 256).is_empty()
    });
    let unbound = sample.is_some_and(|reading| reading["statusReason"] == "identity_unbound");
    if failure == Some("needs_sign_in") || status.is_some_and(|s| REFUSALS.contains(&s)) || unbound
    {
        Grade::Refused
    } else if failure.is_none() && status == Some("ok") && measured {
        Grade::Fresh
    } else if matches!(status, Some("ok" | "cached")) && measured {
        Grade::Stale
    } else if failure.is_none_or(|code| PASSING_FAILURES.contains(&code)) {
        Grade::Failed
    } else {
        Grade::Rejected
    }
}

pub(super) fn login_refused(sample: Option<&Value>, failure: Option<&str>) -> bool {
    grade(sample, failure) == Grade::Refused || failure.is_some_and(|code| ENDINGS.contains(&code))
}

pub(super) fn not_asked_yet(row: &mut Value) {
    if row["status"] == "ok" {
        row["status"] = json!("cached");
        row["cacheReason"] = json!("refresh_pending");
        row["message"] = json!(STILL_READING);
    }
}

pub(in crate::account_usage) fn first_read_failed(row: &mut Value) -> bool {
    let waiting = row["message"] == STILL_READING;
    if waiting {
        row["cacheReason"] = json!("read_failed");
        row["message"] = json!(FIRST_READ_FAILED);
    }
    waiting
}

pub(super) fn screened(
    sample: Option<Value>,
    failure: Option<String>,
    candidate: &Value,
    now: i64,
) -> (Option<Value>, Option<String>) {
    let Some(mut sample) = sample else {
        return (None, failure);
    };
    if !matches!(sample["status"].as_str(), Some("ok" | "cached")) {
        return (Some(sample), failure);
    }
    let Some(parsed) = super::super::contract::parse_reading(&sample, now as f64) else {
        return (
            None,
            failure.or_else(|| Some("invalid_response".to_owned())),
        );
    };
    let expected = candidate["email"].as_str();
    let other_account = parsed
        .email
        .as_deref()
        .zip(expected)
        .is_some_and(|(actual, expected)| !actual.eq_ignore_ascii_case(expected));
    if other_account {
        return (None, Some("account_mismatch".to_owned()));
    }
    sample["windows"] = Value::Array(parsed.windows);
    sample["sampledAt"] = json!(parsed.sampled_at);
    sample["fetchedAt"] = json!(parsed.fetched_at);
    (Some(sample), failure)
}

pub(super) fn no_quota_through(record: Option<&Value>) -> Option<Option<i64>> {
    let refusal = &record?["primaryFailure"]["noQuota"];
    refusal.is_object().then(|| refusal["through"].as_i64())
}

pub(super) struct Saved {
    pub(super) reading: Value,
    pub(super) shown: Value,
    pub(super) host: Option<(String, String)>,
}

pub(super) fn saved_record(
    key: &str,
    identity: &Value,
    reading: &Value,
    shown: Value,
    host: Option<(&str, &str)>,
) -> Value {
    json!({
        "version":1,"key":key,
        "identity":{"kind":identity["kind"],"key":identity["key"]},
        "primary":null,
        "saved":{
            "reading":reading,
            "shown":shown,
            "host":host.map(|(id, label)| json!({"id":id,"label":label}))
        },
        "nextAttempt":0
    })
}

pub(super) fn saved(record: Option<Value>, key: &str, identity: &Value, now: i64) -> Option<Saved> {
    let record = record?;
    let saved = &record["saved"];
    let matches = record["version"] == 1
        && record["key"] == key
        && identity["kind"].is_string()
        && identity["key"].is_string()
        && record["identity"]["kind"] == identity["kind"]
        && record["identity"]["key"] == identity["key"]
        && grade(Some(&saved["reading"]), None) == Grade::Fresh
        && moment(&saved["reading"]["sampledAt"]).is_some_and(|at| at <= now + FUTURE_SLACK_MS);
    if !matches {
        return None;
    }
    let host = match &saved["host"] {
        Value::Null => None,
        host => Some((
            display_text(Some(&host["id"]), 64)?,
            display_text(Some(&host["label"]), 96)?,
        )),
    };
    let mut reading = saved["reading"].clone();
    reading["status"] = json!("cached");
    Some(Saved {
        reading,
        shown: saved["shown"].clone(),
        host,
    })
}
