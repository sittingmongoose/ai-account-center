use super::now_ms;
use super::start_fixture::{Dashboard, machine_row, source};
use aac_status::produce::machines::Sample;
use serde_json::json;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::oneshot;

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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_machines_reading_appears_as_its_probe_answers() {
    let mut dashboard = Dashboard::started(now_ms());
    let produce = Arc::clone(&dashboard.produce);
    produce
        .machine_probe_concurrency
        .store(8, std::sync::atomic::Ordering::SeqCst);
    produce
        .machine_pass_deadline_ms
        .store(60_000, std::sync::atomic::Ordering::SeqCst);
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
    let initial = dashboard.view().await;
    assert_eq!(
        machine_row(&initial, "vm")["state"],
        json!("stale"),
        "{initial}"
    );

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
    let after_vm = dashboard
        .view_where(|view| machine_row(view, "vm")["state"] == "ok")
        .await;
    assert_eq!(
        machine_row(&after_vm, "vm")["state"],
        json!("ok"),
        "{after_vm}"
    );
    assert_eq!(
        machine_row(&after_vm, "mac")["state"],
        json!("stale"),
        "the Mac has not answered yet in {after_vm}"
    );
    let machines = source(&after_vm, "machines");
    assert_eq!(machines["state"], json!("waiting"), "{after_vm}");
    assert!(
        machines["detail"]
            .as_str()
            .is_some_and(|text| text.starts_with("Waiting for ") && text.contains("Mac")),
        "{machines}"
    );

    mac_tx.send(Err("ssh failed".to_owned())).unwrap();
    let after_mac = dashboard
        .view_where(|view| machine_row(view, "mac")["state"] == "unreachable")
        .await;
    assert_eq!(
        machine_row(&after_mac, "mac")["state"],
        json!("unreachable"),
        "{after_mac}"
    );
    collect.await.unwrap();
}
