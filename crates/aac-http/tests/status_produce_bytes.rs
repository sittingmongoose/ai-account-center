//! G16c: the six fed Status generations, byte for byte against the front door's.
//!
//! The TypeScript vectors (`tests/spec/status-produce-vectors.json`, written by
//! `tests/spec/status-produce-vectors.ts`) hold the real `answerStatusFed` pushes for one fixture
//! input. This build has `serde_json`'s `preserve_order` (the service's own feature set), so the
//! source texts can be compared as bytes: the member order, every number and every string is
//! Node's. The facts are compared as JSON for the three maps (an instant outside the display
//! zone's proved window keeps no date word here, while the reference's `Intl` writes one for any
//! instant); their epochs and ranks are the whole set.

#![allow(clippy::unwrap_used)]

use aac_status::answers_engine::{HistoryEntry, StepState};
use aac_status::produce::answers_feed::AnswersFeed;
use aac_status::produce::facts::ZoneFacts;
use aac_status::produce::sources::{self, Readings};
use aac_status::produce::usage::UsageInput;
use serde_json::Value as Json;

/// The corpus is a frozen artifact: its generator (`tests/spec/status-produce-vectors.ts`) was
/// retired with `src/`, so a red comparison here cannot be settled by re-recording anything. The
/// file's sha256 is pinned, which makes "edit the vectors until Rust matches" a visible change
/// instead of the quiet one the audit found (TEST-AUDIT HD-6).
const VECTORS_SHA256: &str = "e5c466929dd00c923f0b00f67ebf261a7642d4e08a113920dd5383f2f553a835";

fn vectors() -> Json {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/spec/status-produce-vectors.json");
    let text = std::fs::read_to_string(&path).expect("status-produce-vectors.json");
    assert_eq!(
        aac_core::sha256_hex(text.as_bytes()),
        VECTORS_SHA256,
        "{} changed; its generator is gone, so say why in the commit",
        path.display()
    );
    serde_json::from_str(&text).expect("vectors parse")
}

fn entry(value: &Json) -> HistoryEntry {
    let state = |value: &Json| StepState {
        state: value["state"].as_str().unwrap_or("").to_owned(),
        at: value["at"].as_str().map(str::to_owned),
        detail: value["detail"].as_str().map(str::to_owned),
        attempts: value["attempts"].as_u64().unwrap_or(0),
    };
    HistoryEntry {
        id: value["id"].as_str().unwrap_or("").to_owned(),
        send_id: value["sendId"].as_str().map(str::to_owned),
        shared_only: value["sharedOnly"] == true,
        answer: value["answer"].clone(),
        card: value["card"].clone(),
        share: state(&value["share"]),
        doorbell: state(&value["doorbell"]),
    }
}

#[test]
fn the_six_generations_are_the_front_doors_bytes() {
    let vectors = vectors();
    let input = &vectors["input"];
    let zone = &vectors["zone"];
    let facts = ZoneFacts {
        from: zone["from"].as_i64().unwrap(),
        to: zone["to"].as_i64().unwrap(),
        offsets: zone["offsets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| [row[0].as_i64().unwrap(), row[1].as_i64().unwrap()])
            .collect(),
    };
    let (proved_from, proved_to) = (facts.from, facts.to);
    let zone = facts.zone().expect("the fixture zone proves");
    let now = vectors["now"].as_i64().unwrap();
    let answers = AnswersFeed {
        answers: input["answers"]
            .as_array()
            .unwrap()
            .iter()
            .map(entry)
            .collect(),
        sends: Vec::new(),
        problem: input["answerHistoryProblem"].as_str().map(str::to_owned),
    };
    let usage = (!input["usage"].is_null()).then(|| UsageInput::parse(&input["usage"]).unwrap());
    let built = sources::build(&Readings {
        reports: sources::Reports::Wire(&input["reports"]),
        quota: &input["quota"],
        pinned: &input["pinned"],
        registry: &input["registry"],
        machines: &input["machines"],
        browsers: &input["browsers"],
        simlock: &input["simlock"],
        usage: usage.as_ref(),
        answers: &answers,
        time_zone: vectors["timeZone"].as_str().unwrap(),
        now,
        offset_minutes: zone.offset_minutes(now).expect("offset at now"),
        zone: &zone,
    })
    .expect("the fixture builds");
    let recorded = &vectors["sources"];
    for (source, text) in [
        ("status-reports", &built.reports),
        ("status-quota", &built.quota),
        ("status-pinned", &built.pinned),
        ("status-collected", &built.collected),
        ("status-answers", &built.answers),
        ("status-facts", &built.facts_data),
    ] {
        let expected = recorded[source]["data"].as_str().unwrap();
        assert_eq!(text, expected, "{source}");
    }
    let rust_facts: Json = serde_json::from_str(&built.facts).unwrap();
    let ts_facts: Json =
        serde_json::from_str(recorded["status-facts"]["facts"].as_str().unwrap()).unwrap();
    assert_eq!(
        aac_status::share::js_text(&rust_facts["epochs"]),
        aac_status::share::js_text(&ts_facts["epochs"])
    );
    assert_eq!(
        aac_status::share::js_text(&rust_facts["order"]),
        aac_status::share::js_text(&ts_facts["order"])
    );
    let rust_dates = rust_facts["dates"].as_object().unwrap();
    let ts_dates = ts_facts["dates"].as_object().unwrap();
    assert!(!rust_dates.is_empty());
    for (at, date) in rust_dates {
        assert_eq!(Some(date), ts_dates.get(at), "date {at}");
    }
    // The other direction: a date word this build stopped emitting for an instant is a dropped
    // fact, not a difference. The one documented exception is the reference `Intl`, which writes a
    // date for any instant while this build keeps none outside the display zone's proved window
    // (TEST-AUDIT HD-3).
    let mut dropped = Vec::new();
    for at in ts_dates.keys() {
        if rust_dates.contains_key(at) {
            continue;
        }
        let instant: i64 = at.parse().expect("an epoch-milliseconds key");
        if instant < proved_from || instant > proved_to {
            continue;
        }
        dropped.push(at.clone());
    }
    assert!(
        dropped.is_empty(),
        "dates the reference has inside the proved window and this build dropped: {dropped:?}"
    );
}
