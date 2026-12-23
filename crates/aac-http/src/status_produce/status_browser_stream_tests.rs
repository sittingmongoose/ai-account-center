use super::{Produce, read_browsers_streaming};
use crate::answers_owned::AnswersOwned;
use crate::feed::Feeds;
use crate::limits::Limits;
use crate::status_tools;
use aac_status::produce::Collected;
use aac_status::produce::browsers;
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

fn machine_row<'a>(view: &'a Json, id: &str) -> &'a Json {
    view["machines"]["rows"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["id"] == id))
        .unwrap_or(&Json::Null)
}

fn source<'a>(view: &'a Json, id: &str) -> &'a Json {
    view["sources"]
        .as_array()
        .and_then(|sources| sources.iter().find(|source| source["id"] == id))
        .unwrap_or(&Json::Null)
}

async fn read_view(produce: &Arc<Produce>, limits: &Limits, now: u64, zone: &ZoneFacts) -> Json {
    let (bytes, _) = produce
        .view_async(Some(limits), now, "UTC", zone)
        .await
        .expect("the Status view answers");
    serde_json::from_slice(&bytes).expect("the Status view parses")
}

async fn wait_for_view(
    produce: &Arc<Produce>,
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

fn browser_state(max_browsers: i64) -> status_tools::BrowserState {
    status_tools::BrowserState {
        caps: json!({"max_browsers": max_browsers, "max_recordings": 0}),
        browsers: Vec::new(),
        records: Vec::new(),
        graphics: None,
        mem_gb: Some(8.0),
        display_problem: None,
        p1000: false,
        intel: false,
    }
}

type StateReceiver = oneshot::Receiver<Result<status_tools::BrowserState, String>>;

async fn wait_for_browsers(
    produce: &Arc<Produce>,
    mut want: impl FnMut(&[aac_status::produce::browsers::BrowserMachine]) -> bool,
) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if produce
            .state()
            .browsers
            .data
            .as_deref()
            .is_some_and(|rows| want(rows))
        {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the browser state did not reach the expected reading"
        );
        tokio::task::yield_now().await;
    }
}

fn two_machine_fleet() -> Json {
    json!({"machines": [
        {"name": "vm", "label": "Ubuntu VM", "hostnames": ["vm"]},
        {"name": "mac", "label": "Mac", "hostnames": ["mac"]}
    ]})
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_healthy_second_browser_pass_stays_ok_and_a_down_computer_is_named_once() {
    let scratch = tempfile::tempdir().unwrap();
    let ccs = scratch.path().join("ccs");
    let reports = scratch.path().join("reports");
    std::fs::create_dir_all(&ccs).unwrap();
    std::fs::create_dir_all(&reports).unwrap();
    let produce = Produce::new(Feeds::new(), AnswersOwned::new(ccs.clone(), reports), ccs);
    stop_background_collects(&produce);
    let now = super::now_ms();
    let now_i64 = i64::try_from(now).unwrap_or(i64::MAX);
    let zone = zone_facts(now);
    let limits = Limits::new();
    let seed = browsers::parse_slots_with_workers(
        &json!({"rows": [
            {"machine": {"name": "vm", "label": "Ubuntu VM"}, "state": {
                "caps": {"max_browsers": 2, "max_recordings": 0},
                "browsers": 1, "recordings": 0, "sessions": []
            }},
            {"machine": {"name": "mac", "label": "Mac"}, "state": {
                "caps": {"max_browsers": 2, "max_recordings": 0},
                "browsers": 1, "recordings": 0, "sessions": []
            }}
        ]}),
        None,
    )
    .unwrap();
    {
        let mut state = produce.state();
        state.browsers = Collected::succeeded(browsers::merge_rows(None, seed, now_i64), now_i64);
        state.sources_dirty = true;
        state.sources_gen = state.sources_gen.wrapping_add(1);
    }
    *produce.browser_fleet_override.lock().unwrap() = Some(two_machine_fleet());
    let (vm_tx, vm_rx) = oneshot::channel();
    let (mac_tx, mac_rx) = oneshot::channel();
    let receivers = Arc::new(Mutex::new(HashMap::from([
        ("vm".to_owned(), vm_rx),
        ("mac".to_owned(), mac_rx),
    ])));
    *produce.browser_state_override.lock().unwrap() = Some(Arc::new(move |computer, _| {
        let receiver: Option<StateReceiver> = receivers.lock().unwrap().remove(&computer);
        Box::pin(async move {
            match receiver {
                Some(receiver) => receiver
                    .await
                    .unwrap_or_else(|_| Err("browser answer was cancelled".to_owned())),
                None => Err("extra browser answer".to_owned()),
            }
        })
    }));
    assert!(
        produce.publish(None, true),
        "the seeded healthy browser rows publish before the next pass"
    );
    let initial = read_view(&produce, &limits, now, &zone).await;
    assert_eq!(
        source(&initial, "browsers")["state"],
        json!("ok"),
        "{initial}"
    );
    let mut published = produce.published_rx.clone();
    let before = *published.borrow_and_update();
    let pass = tokio::spawn({
        let produce = Arc::clone(&produce);
        async move { read_browsers_streaming(&produce, "vm", None, None, now_i64).await }
    });
    vm_tx.send(Ok(browser_state(3))).unwrap();
    wait_for_browsers(&produce, |rows| {
        rows.iter()
            .any(|row| row.machine == "vm" && row.browsers.max == Some(3))
    })
    .await;
    assert_eq!(
        *published.borrow(),
        before,
        "a settled browser answer published early"
    );
    assert!(
        produce.publish(None, true),
        "another source publishing during the browser pass includes its rows"
    );
    let during = read_view(&produce, &limits, now, &zone).await;
    assert_eq!(
        source(&during, "browsers")["state"],
        json!("ok"),
        "{during}"
    );
    assert!(
        !source(&during, "browsers")["detail"]
            .as_str()
            .unwrap_or("")
            .contains("has not answered yet"),
        "{during}"
    );
    let after_vm_publish = *published.borrow();

    mac_tx.send(Err("ssh failed".to_owned())).unwrap();
    wait_for_browsers(&produce, |rows| {
        rows.iter()
            .any(|row| row.machine == "mac" && row.error.is_some())
    })
    .await;
    assert_eq!(
        *published.borrow(),
        after_vm_publish,
        "a settled browser failure published early"
    );
    assert!(
        produce.publish(None, true),
        "another source publishing after the down answer includes it"
    );
    let after = read_view(&produce, &limits, now, &zone).await;
    let detail = source(&after, "browsers")["detail"].as_str().unwrap_or("");
    assert!(
        detail.contains("ssh failed") && !detail.contains("has not answered yet"),
        "{after}"
    );
    assert_eq!(
        detail.matches("ssh failed").count(),
        1,
        "the down computer must be named once: {detail}"
    );
    let _ = pass
        .await
        .unwrap()
        .expect("the browser pass returns its states");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_computer_removed_from_the_browser_fleet_disappears_from_the_browser_rows() {
    let scratch = tempfile::tempdir().unwrap();
    let ccs = scratch.path().join("ccs");
    let reports = scratch.path().join("reports");
    std::fs::create_dir_all(&ccs).unwrap();
    std::fs::create_dir_all(&reports).unwrap();
    let produce = Produce::new(Feeds::new(), AnswersOwned::new(ccs.clone(), reports), ccs);
    stop_background_collects(&produce);
    let now = super::now_ms();
    let now_i64 = i64::try_from(now).unwrap_or(i64::MAX);
    let zone = zone_facts(now);
    let limits = Limits::new();
    let seed = browsers::parse_slots_with_workers(
        &json!({"rows": [
            {"machine": {"name": "vm", "label": "Ubuntu VM"}, "state": {
                "caps": {"max_browsers": 2}, "browsers": 1, "recordings": 0, "sessions": []
            }},
            {"machine": {"name": "mac", "label": "Mac"}, "state": {
                "caps": {"max_browsers": 2}, "browsers": 1, "recordings": 0, "sessions": []
            }}
        ]}),
        None,
    )
    .unwrap();
    {
        let mut state = produce.state();
        state.browsers = Collected::succeeded(browsers::merge_rows(None, seed, now_i64), now_i64);
        state.sources_dirty = true;
        state.sources_gen = state.sources_gen.wrapping_add(1);
    }
    *produce.browser_fleet_override.lock().unwrap() = Some(json!({"machines": [
        {"name": "vm", "label": "Ubuntu VM", "hostnames": ["vm"]}
    ]}));
    *produce.browser_state_override.lock().unwrap() = Some(Arc::new(|computer, _| {
        let answer = if computer == "vm" {
            Ok(browser_state(2))
        } else {
            Err("not in the fleet".to_owned())
        };
        Box::pin(async move { answer })
    }));
    read_browsers_streaming(&produce, "vm", None, None, now_i64)
        .await
        .expect("the remaining browser machine answers");
    assert!(
        produce.publish(None, true),
        "the browser fleet removal is published in the next view"
    );
    let rows = produce.state().browsers.data.clone().unwrap_or_default();
    let machines: Vec<&str> = rows.iter().map(|row| row.machine.as_str()).collect();
    assert_eq!(machines, vec!["vm"]);
    let view = read_view(&produce, &limits, now, &zone).await;
    assert_eq!(machine_row(&view, "mac")["browsers"], Json::Null, "{view}");
    assert_eq!(
        machine_row(&view, "vm")["browsers"]["max"],
        json!(2),
        "{view}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_computers_browser_reading_appears_as_it_answers_and_names_the_silent_one() {
    let scratch = tempfile::tempdir().unwrap();
    let ccs = scratch.path().join("ccs");
    let reports = scratch.path().join("reports");
    std::fs::create_dir_all(&ccs).unwrap();
    std::fs::create_dir_all(&reports).unwrap();
    let produce = Produce::new(Feeds::new(), AnswersOwned::new(ccs.clone(), reports), ccs);
    stop_background_collects(&produce);
    *produce.browser_fleet_override.lock().unwrap() = Some(json!({"machines": [
        {"name": "vm", "label": "Ubuntu VM", "hostnames": ["vm"]},
        {"name": "mac", "label": "Mac", "hostnames": ["mac"]},
    ]}));
    let (vm_tx, vm_rx) = oneshot::channel();
    let (mac_tx, mac_rx) = oneshot::channel();
    let receivers = Arc::new(Mutex::new(HashMap::from([
        ("vm".to_owned(), vm_rx),
        ("mac".to_owned(), mac_rx),
    ])));
    *produce.browser_state_override.lock().unwrap() = Some(Arc::new(move |computer, _| {
        let receiver: Option<StateReceiver> = receivers.lock().unwrap().remove(&computer);
        Box::pin(async move {
            match receiver {
                Some(receiver) => receiver
                    .await
                    .unwrap_or_else(|_| Err("browser answer was cancelled".to_owned())),
                None => Ok(browser_state(1)),
            }
        })
    }));
    let limits = Limits::new();
    let now = super::now_ms();
    let zone = zone_facts(now);
    let initial = read_view(&produce, &limits, now, &zone).await;
    assert_eq!(
        source(&initial, "browsers")["state"],
        json!("missing"),
        "{initial}"
    );
    assert_eq!(machine_row(&initial, "vm")["browsers"], Json::Null);
    assert_eq!(machine_row(&initial, "mac")["browsers"], Json::Null);

    let mut published = produce.published_rx.clone();
    published.borrow_and_update();
    let collect = tokio::spawn({
        let produce = Arc::clone(&produce);
        async move {
            read_browsers_streaming(
                &produce,
                "vm",
                None,
                None,
                i64::try_from(now).unwrap_or(i64::MAX),
            )
            .await
        }
    });
    vm_tx.send(Ok(browser_state(2))).unwrap();
    let after_vm = wait_for_view(&produce, &mut published, &limits, now, &zone, |view| {
        machine_row(view, "vm")["browsers"]["max"] == json!(2)
    })
    .await;
    assert_eq!(
        machine_row(&after_vm, "vm")["browsers"]["max"],
        json!(2),
        "{after_vm}"
    );
    assert_eq!(
        machine_row(&after_vm, "vm")["slotsSource"]["state"],
        json!("ok"),
        "{after_vm}"
    );
    assert_eq!(
        machine_row(&after_vm, "mac")["browsers"],
        Json::Null,
        "{after_vm}"
    );
    let browsers_source = source(&after_vm, "browsers");
    assert_eq!(browsers_source["state"], json!("error"), "{after_vm}");
    let detail = browsers_source["detail"].as_str().unwrap_or("");
    assert!(
        detail.contains("Mac") && detail.contains("has not answered yet"),
        "{detail}"
    );

    mac_tx.send(Err("ssh failed".to_owned())).unwrap();
    let after_mac = wait_for_view(&produce, &mut published, &limits, now, &zone, |view| {
        source(view, "browsers")["detail"]
            .as_str()
            .is_some_and(|detail| detail.contains("ssh failed"))
    })
    .await;
    assert_eq!(
        machine_row(&after_mac, "vm")["browsers"]["max"],
        json!(2),
        "{after_mac}"
    );
    assert_eq!(
        machine_row(&after_mac, "mac")["slotsSource"]["state"],
        json!("error"),
        "{after_mac}"
    );
    let detail = source(&after_mac, "browsers")["detail"]
        .as_str()
        .unwrap_or("");
    assert!(
        detail.contains("ssh failed") && !detail.contains("has not answered yet"),
        "{detail}"
    );
    let collected = collect
        .await
        .expect("the browser reader task finishes")
        .expect("the browser reader reports its rows");
    assert!(
        collected.is_some(),
        "the streamed browser pass returns its raw states"
    );
}
