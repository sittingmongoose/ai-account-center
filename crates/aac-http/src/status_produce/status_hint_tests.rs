use super::{PinMachine, Pins, Produce, clamp_i64};
use crate::answers_owned::AnswersOwned;
use crate::feed::Feeds;
use crate::limits::Limits;
use aac_status::pins::{MergedPin, PinnedThread, PinsRead};
use aac_status::produce::facts::ZoneFacts;
use axum::body::Bytes;
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;

fn stop_background_collects(produce: &Arc<Produce>) {
    produce
        .last_collect
        .store(u64::MAX, std::sync::atomic::Ordering::Relaxed);
    produce
        .last_machines_collect
        .store(u64::MAX, std::sync::atomic::Ordering::Relaxed);
    produce
        .last_pins_collect
        .store(u64::MAX, std::sync::atomic::Ordering::Relaxed);
}

struct Fixture {
    _scratch: tempfile::TempDir,
    produce: Arc<Produce>,
    ccs: PathBuf,
    events: broadcast::Receiver<Bytes>,
}

fn setup() -> Fixture {
    let scratch = tempfile::tempdir().unwrap();
    let ccs = scratch.path().join("ccs");
    let reports = scratch.path().join("reports");
    std::fs::create_dir_all(&ccs).unwrap();
    std::fs::create_dir_all(&reports).unwrap();
    let feeds = Feeds::new();
    let events = feeds.test_events();
    let produce = Produce::new(feeds, AnswersOwned::new(ccs.clone(), reports), ccs.clone());
    stop_background_collects(&produce);
    Fixture {
        _scratch: scratch,
        produce,
        ccs,
        events,
    }
}

async fn settle() {
    for _ in 0..8 {
        tokio::task::yield_now().await;
    }
}

async fn advance(millis: u64) {
    tokio::time::advance(Duration::from_millis(millis)).await;
    settle().await;
}

fn take_status_hints(events: &mut broadcast::Receiver<Bytes>) -> Vec<Json> {
    let mut hints = Vec::new();
    while let Ok(line) = events.try_recv() {
        let Ok(value) = serde_json::from_slice::<Json>(&line) else {
            continue;
        };
        if value["event"] == "status-changed" {
            hints.push(value);
        }
    }
    hints
}

fn publish_pin(produce: &Arc<Produce>, id: &str) {
    let now_i64 = clamp_i64(super::now_ms());
    let pinned_at = json!("2026-11-28T01:00:00.000Z");
    let pin_order_key = json!("a0");
    let pin = PinnedThread {
        id: id.to_owned(),
        title: format!("Pin {id}"),
        pinned_at: pinned_at.clone(),
        pin_order_key: pin_order_key.clone(),
    };
    let read = PinsRead {
        pinned: vec![pin],
        not_shown: 0,
    };
    let pins = Pins {
        machines: BTreeMap::from([(
            "vm".to_owned(),
            PinMachine {
                last_good: Some(read),
                last_good_at: Some(now_i64),
                saved: false,
                not_shown: 0,
                failures: 0,
                problem: None,
            },
        )]),
        merged: vec![MergedPin {
            machine: "vm".to_owned(),
            id: id.to_owned(),
            title: format!("Pin {id}"),
            pinned_at,
            pin_order_key,
        }],
        problems: Vec::new(),
        collected: true,
    };
    {
        let mut state = produce.state();
        state.pins = Arc::new(pins);
        state.pinned_dirty = true;
        state.sources_dirty = true;
        state.pinned_gen = state.pinned_gen.wrapping_add(1);
        state.sources_gen = state.sources_gen.wrapping_add(1);
    }
    produce.publish_once_and_hint(true);
}

async fn page_pin(produce: &Arc<Produce>, ccs: &Path) -> Option<String> {
    let now = super::now_ms();
    let (tz_name, offsets) =
        crate::zone_facts::status_zone(ccs, clamp_i64(now)).expect("the test zone");
    let zone = ZoneFacts {
        from: offsets.from,
        to: offsets.to,
        offsets: offsets.offsets,
    };
    let limits = Limits::new();
    let (bytes, _) = produce
        .view_async(Some(&limits), now, &tz_name, &zone)
        .await
        .expect("the Status page reads");
    let view: Json = serde_json::from_slice(&bytes).expect("the Status page parses");
    view["pinned"]["updates"]
        .as_array()
        .and_then(|rows| rows.first())
        .and_then(|row| row["id"].as_str())
        .map(str::to_owned)
}

#[tokio::test(start_paused = true)]
async fn a_last_answer_at_three_seconds_reaches_the_open_page_at_five() {
    let mut fixture = setup();
    fixture.produce.hint();
    settle().await;
    assert_eq!(take_status_hints(&mut fixture.events).len(), 1);

    advance(3_000).await;
    publish_pin(&fixture.produce, "pin-3");
    settle().await;
    assert!(
        take_status_hints(&mut fixture.events).is_empty(),
        "a hint inside the five second gap must wait for the gap to end"
    );

    advance(2_000).await;
    let hints = take_status_hints(&mut fixture.events);
    assert_eq!(
        hints.len(),
        1,
        "the page must get one trailing hint at the end of the gap"
    );
    assert_eq!(
        page_pin(&fixture.produce, &fixture.ccs).await.as_deref(),
        Some("pin-3")
    );

    advance(10_000).await;
    assert!(
        take_status_hints(&mut fixture.events).is_empty(),
        "one answer must not send another hint into the next gap"
    );
}

#[tokio::test(start_paused = true)]
async fn a_last_answer_at_twenty_eight_seconds_is_seen_within_five_seconds() {
    let mut fixture = setup();
    fixture.produce.hint();
    settle().await;
    assert_eq!(take_status_hints(&mut fixture.events).len(), 1);

    advance(3_000).await;
    publish_pin(&fixture.produce, "pin-early");
    settle().await;
    assert!(take_status_hints(&mut fixture.events).is_empty());

    advance(2_000).await;
    assert_eq!(
        take_status_hints(&mut fixture.events).len(),
        1,
        "early answers must not wait for the slow answer at 28 s"
    );
    assert_eq!(
        page_pin(&fixture.produce, &fixture.ccs).await.as_deref(),
        Some("pin-early")
    );

    advance(23_000).await;
    publish_pin(&fixture.produce, "pin-last");
    settle().await;
    assert_eq!(
        take_status_hints(&mut fixture.events).len(),
        1,
        "an answer outside the gap publishes its hint immediately"
    );
    assert_eq!(
        page_pin(&fixture.produce, &fixture.ccs).await.as_deref(),
        Some("pin-last")
    );
}

#[tokio::test(start_paused = true)]
async fn answers_at_twenty_seven_and_twenty_eight_seconds_keep_the_later_one() {
    let mut fixture = setup();
    fixture.produce.hint();
    settle().await;
    assert_eq!(take_status_hints(&mut fixture.events).len(), 1);

    advance(27_000).await;
    publish_pin(&fixture.produce, "pin-27");
    settle().await;
    assert_eq!(take_status_hints(&mut fixture.events).len(), 1);
    assert_eq!(
        page_pin(&fixture.produce, &fixture.ccs).await.as_deref(),
        Some("pin-27")
    );

    advance(1_000).await;
    publish_pin(&fixture.produce, "pin-28");
    settle().await;
    assert!(
        take_status_hints(&mut fixture.events).is_empty(),
        "the answer at 28 s is inside the hint gap from 27 s"
    );

    advance(4_000).await;
    let hints = take_status_hints(&mut fixture.events);
    assert_eq!(
        hints.len(),
        1,
        "the answer at 28 s must arrive when the gap ends at 32 s"
    );
    assert_eq!(
        page_pin(&fixture.produce, &fixture.ccs).await.as_deref(),
        Some("pin-28"),
        "the page must read the later answer, not the 27 s one"
    );
}

#[tokio::test(start_paused = true)]
async fn a_burst_inside_the_gap_sends_one_hint_and_an_unchanged_publish_sends_none() {
    let mut fixture = setup();
    fixture.produce.hint();
    settle().await;
    assert_eq!(take_status_hints(&mut fixture.events).len(), 1);

    advance(500).await;
    publish_pin(&fixture.produce, "pin-a");
    advance(500).await;
    publish_pin(&fixture.produce, "pin-b");
    advance(1_000).await;
    publish_pin(&fixture.produce, "pin-c");
    settle().await;
    assert!(take_status_hints(&mut fixture.events).is_empty());

    advance(3_000).await;
    assert_eq!(
        take_status_hints(&mut fixture.events).len(),
        1,
        "three changed publishes inside the gap must send one hint"
    );
    assert_eq!(
        page_pin(&fixture.produce, &fixture.ccs).await.as_deref(),
        Some("pin-c")
    );

    advance(10_000).await;
    assert!(take_status_hints(&mut fixture.events).is_empty());
    assert!(
        !fixture.produce.publish(None, true),
        "an unchanged publish must not report a change"
    );
    advance(6_000).await;
    assert!(
        take_status_hints(&mut fixture.events).is_empty(),
        "an unchanged publish must send no hint"
    );
}
