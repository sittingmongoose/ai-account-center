use super::Produce;
use crate::answers_owned::AnswersOwned;
use crate::feed::Feeds;
use crate::limits::Limits;
use aac_status::produce::facts::ZoneFacts;
use aac_status::produce::machines::Sample;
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

type SampleReceiver = oneshot::Receiver<Result<Sample, String>>;

fn machine_probe(
    receivers: Arc<Mutex<HashMap<String, SampleReceiver>>>,
) -> super::MachineProbeOverride {
    Arc::new(move |machine, _, _, _, _| {
        let receiver = receivers.lock().unwrap().remove(&machine);
        Box::pin(async move {
            if let Some(receiver) = receiver {
                match receiver.await {
                    Ok(outcome) => outcome,
                    Err(_) => Err("cancelled".to_owned()),
                }
            } else {
                Ok(Sample::default())
            }
        })
    })
}

fn machine_row(view: &Json, id: &str) -> Option<Json> {
    view["machines"]["rows"]
        .as_array()?
        .iter()
        .find(|row| row["id"] == id)
        .cloned()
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_machines_reading_appears_as_its_probe_answers() {
    let scratch = tempfile::tempdir().unwrap();
    let ccs = scratch.path().join("ccs");
    let reports = scratch.path().join("reports");
    std::fs::create_dir_all(&ccs).unwrap();
    std::fs::create_dir_all(&reports).unwrap();
    let produce = Produce::new(Feeds::new(), AnswersOwned::new(ccs.clone(), reports), ccs);
    stop_background_collects(&produce);
    produce
        .machine_probe_concurrency
        .store(8, std::sync::atomic::Ordering::SeqCst);
    produce
        .machine_pass_deadline_ms
        .store(5_000, std::sync::atomic::Ordering::SeqCst);
    let (vm_tx, vm_rx) = oneshot::channel();
    let (mac_tx, mac_rx) = oneshot::channel();
    let receivers = Arc::new(Mutex::new(HashMap::from([
        ("vm".to_owned(), vm_rx),
        ("mac".to_owned(), mac_rx),
    ])));
    *produce
        .machine_probe_override
        .lock()
        .unwrap_or_else(|p| p.into_inner()) = Some(machine_probe(receivers));
    let limits = Limits::new();
    let now = super::now_ms();
    let zone = zone_facts(now);
    let initial = read_view(&produce, &limits, now, &zone).await;
    assert_eq!(
        machine_row(&initial, "vm").unwrap()["state"],
        json!("stale"),
        "{initial}"
    );

    let mut published = produce.published_rx.clone();
    published.borrow_and_update();
    let collect = {
        let produce = Arc::clone(&produce);
        tokio::spawn(async move {
            produce.collect_machines_running().await;
        })
    };
    vm_tx
        .send(Ok(Sample {
            cores: Some(2),
            busy_pct: Some(10),
            ..Sample::default()
        }))
        .unwrap();
    let after_vm = wait_for_view(&produce, &mut published, &limits, now, &zone, |view| {
        machine_row(view, "vm").is_some_and(|row| row["state"] == "ok")
    })
    .await;
    assert_eq!(
        machine_row(&after_vm, "vm").unwrap()["state"],
        json!("ok"),
        "{after_vm}"
    );
    assert_eq!(
        machine_row(&after_vm, "mac").unwrap()["state"],
        json!("stale"),
        "the Mac has not answered yet in {after_vm}"
    );

    mac_tx.send(Err("ssh failed".to_owned())).unwrap();
    let after_mac = wait_for_view(&produce, &mut published, &limits, now, &zone, |view| {
        machine_row(view, "mac").is_some_and(|row| row["state"] == "unreachable")
    })
    .await;
    assert_eq!(
        machine_row(&after_mac, "mac").unwrap()["state"],
        json!("unreachable"),
        "{after_mac}"
    );
    collect.await.unwrap();
}
