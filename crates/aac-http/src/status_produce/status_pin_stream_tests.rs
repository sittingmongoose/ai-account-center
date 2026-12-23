use super::Produce;
use crate::answers_owned::AnswersOwned;
use crate::feed::Feeds;
use crate::limits::Limits;
use aac_status::pins::{PinnedThread, PinsRead};
use aac_status::produce::facts::ZoneFacts;
use serde_json::{Value as Json, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::oneshot;

fn zone_facts(now: u64) -> ZoneFacts {
    let now_i64 = i64::try_from(now).unwrap_or(i64::MAX);
    let span = 30 * 86_400_000;
    ZoneFacts {
        from: now_i64 - span,
        to: now_i64 + span,
        offsets: vec![[now_i64 - span, 0]],
    }
}

fn stop_background_collects(produce: &Arc<super::Produce>) {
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

fn pin(id: &str, title: &str, order: &str) -> PinnedThread {
    PinnedThread {
        id: id.to_owned(),
        title: title.to_owned(),
        pinned_at: json!("2026-11-28T01:00:00.000Z"),
        pin_order_key: json!(order),
    }
}

fn saved_file(now: u64) -> Json {
    json!({
        "version": 1,
        "machines": [
            {
                "machine": "vm",
                "readAtMs": now - 120_000,
                "notShown": 0,
                "pinned": [
                    pin("pin-keep", "Keep this pin", "a0"),
                    pin("pin-drop", "Drop this pin", "a1"),
                ],
            },
            {
                "machine": "mac",
                "readAtMs": now - 180_000,
                "notShown": 0,
                "pinned": [pin("mac-pin", "Mac pin", "a2")],
            }
        ]
    })
}

fn pinned_ids(view: &Json) -> Vec<String> {
    view["pinned"]["updates"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|row| row["id"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn machine_problem_texts(view: &Json) -> Vec<String> {
    view["pinned"]["machineProblems"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|row| row["text"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

async fn read_view(
    produce: &Arc<super::Produce>,
    limits: &Limits,
    now: u64,
    zone: &ZoneFacts,
) -> Json {
    let (bytes, _) = produce
        .view_async(Some(limits), now, "UTC", zone)
        .await
        .expect("the Status view answers");
    serde_json::from_slice(&bytes).expect("the Status view parses")
}

async fn wait_for_view(
    produce: &Arc<super::Produce>,
    published: &mut tokio::sync::watch::Receiver<u64>,
    limits: &Limits,
    now: u64,
    zone: &ZoneFacts,
    want: impl Fn(&Json) -> bool,
) -> Json {
    loop {
        published.borrow_and_update();
        let view = read_view(produce, limits, now, zone).await;
        if want(&view) {
            return view;
        }
        tokio::time::timeout(Duration::from_secs(5), published.changed())
            .await
            .expect("a published Status answer arrived")
            .expect("the Status publisher channel stays open");
    }
}

type PinReceiver = oneshot::Receiver<Result<PinsRead, String>>;

async fn wait_until(mut want: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if want() {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the expected state did not arrive"
        );
        tokio::task::yield_now().await;
    }
}

fn row_reader(receivers: Arc<Mutex<HashMap<String, PinReceiver>>>) -> super::PinRowReader {
    Arc::new(move |machine| -> super::PinReadFuture {
        let receiver = receivers
            .lock()
            .unwrap()
            .remove(&machine)
            .expect("one controlled answer per machine");
        Box::pin(async move {
            match receiver.await {
                Ok(outcome) => outcome,
                Err(_) => Err("cancelled".to_owned()),
            }
        })
    })
}

fn two_rows() -> Vec<(String, String, Option<String>)> {
    let rows = super::computers_rows();
    vec![
        rows.iter()
            .find(|(machine, _, _)| machine == "vm")
            .unwrap()
            .clone(),
        rows.iter()
            .find(|(machine, _, _)| machine == "mac")
            .unwrap()
            .clone(),
    ]
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_machines_pins_appear_as_it_answers_and_an_unpinned_thread_stays_gone() {
    let scratch = tempfile::tempdir().unwrap();
    let ccs = scratch.path().join("ccs");
    let reports = scratch.path().join("reports");
    std::fs::create_dir_all(ccs.join("status")).unwrap();
    std::fs::create_dir_all(&reports).unwrap();
    let now = super::now_ms();
    aac_files::share::write_atomically(
        &ccs.join("status"),
        "pinned-threads.json",
        &serde_json::to_string(&saved_file(now)).unwrap(),
        0o600,
    )
    .unwrap();
    let produce = Produce::new(
        Feeds::new(),
        AnswersOwned::new(ccs.clone(), reports),
        ccs.clone(),
    );
    stop_background_collects(&produce);
    let limits = Limits::new();
    let zone = zone_facts(now);
    let first = read_view(&produce, &limits, now, &zone).await;
    let mut ids = pinned_ids(&first);
    ids.sort();
    assert_eq!(ids, vec!["mac-pin", "pin-drop", "pin-keep"], "{first}");
    assert!(
        machine_problem_texts(&first)
            .iter()
            .any(|text| text.contains("saved list")),
        "{first}"
    );

    let (vm_tx, vm_rx) = oneshot::channel();
    let (mac_tx, mac_rx) = oneshot::channel();
    let receivers = Arc::new(Mutex::new(HashMap::from([
        ("vm".to_owned(), vm_rx),
        ("mac".to_owned(), mac_rx),
    ])));
    *produce
        .pin_row_override
        .lock()
        .unwrap_or_else(|p| p.into_inner()) = Some(row_reader(receivers));
    let rows = two_rows();
    let mut published = produce.published_rx.clone();
    published.borrow_and_update();
    let collect = {
        let produce = Arc::clone(&produce);
        let rows = rows.clone();
        tokio::spawn(async move {
            produce.collect_pins_locked(&rows, "vm", now).await;
        })
    };

    vm_tx
        .send(Ok(PinsRead {
            pinned: vec![pin("pin-keep", "Keep this pin", "a0")],
            not_shown: 0,
        }))
        .unwrap();
    let after_vm = wait_for_view(&produce, &mut published, &limits, now, &zone, |view| {
        let mut ids = pinned_ids(view);
        ids.sort();
        ids == vec!["mac-pin", "pin-keep"]
    })
    .await;
    let mut ids = pinned_ids(&after_vm);
    ids.sort();
    assert_eq!(ids, vec!["mac-pin", "pin-keep"], "{after_vm}");
    assert!(
        machine_problem_texts(&after_vm)
            .iter()
            .any(|text| text.contains("on the Mac") && text.contains("saved list")),
        "{after_vm}"
    );
    assert!(
        !machine_problem_texts(&after_vm)
            .iter()
            .any(|text| text.contains("on the VM") && text.contains("saved list")),
        "{after_vm}"
    );

    mac_tx
        .send(Ok(PinsRead {
            pinned: Vec::new(),
            not_shown: 0,
        }))
        .unwrap();
    let after_mac = wait_for_view(&produce, &mut published, &limits, now, &zone, |view| {
        pinned_ids(view) == vec!["pin-keep"]
    })
    .await;
    assert_eq!(pinned_ids(&after_mac), vec!["pin-keep"], "{after_mac}");
    collect.await.unwrap();

    let saved: Json = serde_json::from_slice(
        &aac_files::read_bounded(&ccs.join("status/pinned-threads.json"), 16 * 1024 * 1024)
            .unwrap(),
    )
    .unwrap();
    let machines = saved["machines"].as_array().unwrap();
    let saved_ids: Vec<&str> = machines
        .iter()
        .flat_map(|machine| machine["pinned"].as_array().unwrap())
        .filter_map(|row| row["id"].as_str())
        .collect();
    assert_eq!(saved_ids, vec!["pin-keep"]);

    let restarted = Produce::new(
        Feeds::new(),
        AnswersOwned::new(ccs.clone(), ccs.join("reports")),
        ccs,
    );
    stop_background_collects(&restarted);
    let restarted_view = read_view(&restarted, &limits, now, &zone).await;
    assert_eq!(
        pinned_ids(&restarted_view),
        vec!["pin-keep"],
        "{restarted_view}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_settled_pin_pass_publishes_at_the_end_and_writes_its_cache_once() {
    let scratch = tempfile::tempdir().unwrap();
    let ccs = scratch.path().join("ccs");
    let reports = scratch.path().join("reports");
    std::fs::create_dir_all(&ccs).unwrap();
    std::fs::create_dir_all(&reports).unwrap();
    let produce = Produce::new(Feeds::new(), AnswersOwned::new(ccs.clone(), reports), ccs);
    stop_background_collects(&produce);
    let immediate: super::PinRowReader = Arc::new(|machine| -> super::PinReadFuture {
        Box::pin(async move {
            Ok(PinsRead {
                pinned: vec![pin(&format!("pin-{machine}"), "Settled", "a0")],
                not_shown: 0,
            })
        })
    });
    *produce
        .pin_row_override
        .lock()
        .unwrap_or_else(|p| p.into_inner()) = Some(immediate);
    produce.collect_pins().await;
    wait_until(|| {
        !produce
            .publish_running
            .load(std::sync::atomic::Ordering::Acquire)
            && !produce
                .publish_requested
                .load(std::sync::atomic::Ordering::Acquire)
    })
    .await;
    let after_first_cache = produce
        .pin_cache_writes
        .load(std::sync::atomic::Ordering::Relaxed);
    assert_eq!(
        after_first_cache, 1,
        "the first pin pass wrote its cache once"
    );
    let mut published = produce.published_rx.clone();
    let before = *published.borrow_and_update();

    let rows = super::computers_rows();
    let mut senders = HashMap::new();
    let mut receivers = HashMap::new();
    for (machine, _, _) in &rows {
        let (sender, receiver) = oneshot::channel();
        senders.insert(machine.clone(), sender);
        receivers.insert(machine.clone(), receiver);
    }
    *produce
        .pin_row_override
        .lock()
        .unwrap_or_else(|p| p.into_inner()) = Some(row_reader(Arc::new(Mutex::new(receivers))));
    let collect = {
        let produce = Arc::clone(&produce);
        tokio::spawn(async move {
            produce.collect_pins().await;
        })
    };
    let first_machine = rows[0].0.clone();
    senders
        .remove(&first_machine)
        .unwrap()
        .send(Ok(PinsRead {
            pinned: vec![pin("pin-new", "New on one computer", "a0")],
            not_shown: 0,
        }))
        .unwrap();
    wait_until(|| {
        produce
            .state()
            .pins
            .merged
            .iter()
            .any(|row| row.id == "pin-new")
    })
    .await;
    assert_eq!(
        *published.borrow(),
        before,
        "a settled computer's pin answer must wait for the end of the pass"
    );
    for (machine, sender) in senders {
        sender
            .send(Ok(PinsRead {
                pinned: Vec::new(),
                not_shown: 0,
            }))
            .unwrap_or_else(|_| panic!("the pin answer for {machine} was not received"));
    }
    collect.await.expect("the pin pass finishes");
    let after = *published.borrow();
    assert_eq!(after, before + 1, "a regular pin pass publishes once");
    assert_eq!(
        produce
            .pin_cache_writes
            .load(std::sync::atomic::Ordering::Relaxed),
        after_first_cache + 1,
        "a regular pin pass writes pinned-threads.json once, not once per answer"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_machine_that_never_answered_with_nothing_saved_is_named_not_shown_as_complete() {
    let scratch = tempfile::tempdir().unwrap();
    let ccs = scratch.path().join("ccs");
    let reports = scratch.path().join("reports");
    std::fs::create_dir_all(&ccs).unwrap();
    std::fs::create_dir_all(&reports).unwrap();
    let produce = Produce::new(
        Feeds::new(),
        AnswersOwned::new(ccs.clone(), reports),
        ccs.clone(),
    );
    stop_background_collects(&produce);
    let limits = Limits::new();
    let now = super::now_ms();
    let zone = zone_facts(now);
    let initial = read_view(&produce, &limits, now, &zone).await;
    assert_eq!(
        initial["pinned"]["unavailable"],
        json!("the pinned threads have not been read yet"),
        "{initial}"
    );

    let (vm_tx, vm_rx) = oneshot::channel();
    let (mac_tx, mac_rx) = oneshot::channel();
    let receivers = Arc::new(Mutex::new(HashMap::from([
        ("vm".to_owned(), vm_rx),
        ("mac".to_owned(), mac_rx),
    ])));
    *produce
        .pin_row_override
        .lock()
        .unwrap_or_else(|p| p.into_inner()) = Some(row_reader(receivers));
    let rows = two_rows();
    let mut published = produce.published_rx.clone();
    published.borrow_and_update();
    let collect = {
        let produce = Arc::clone(&produce);
        let rows = rows.clone();
        tokio::spawn(async move {
            produce.collect_pins_locked(&rows, "vm", now).await;
        })
    };

    vm_tx
        .send(Ok(PinsRead {
            pinned: Vec::new(),
            not_shown: 0,
        }))
        .unwrap();
    let after_vm = wait_for_view(&produce, &mut published, &limits, now, &zone, |view| {
        machine_problem_texts(view)
            .iter()
            .any(|text| text.contains("on the Mac"))
    })
    .await;
    let texts = machine_problem_texts(&after_vm);
    assert!(
        texts
            .iter()
            .any(|text| text.contains("on the Mac") && text.contains("has not answered yet")),
        "{after_vm}"
    );

    mac_tx.send(Err("did_not_answer".to_owned())).unwrap();
    let after_mac = wait_for_view(&produce, &mut published, &limits, now, &zone, |view| {
        machine_problem_texts(view)
            .iter()
            .any(|text| text.contains("on the Mac") && text.contains("did not answer"))
    })
    .await;
    let texts = machine_problem_texts(&after_mac);
    assert!(
        texts
            .iter()
            .any(|text| text.contains("on the Mac") && text.contains("did not answer")),
        "{after_mac}"
    );
    collect.await.unwrap();
}
