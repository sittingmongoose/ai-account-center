use super::start_fixture::{Dashboard, browser_state, machine_row, source, wait_until};
use super::{clamp_i64, now_ms, read_browsers_streaming};
use crate::status_tools::BrowserState;
use aac_status::produce::Collected;
use aac_status::produce::browsers::{self, BrowserMachine};
use serde_json::{Value as Json, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::oneshot;

type StateSender = oneshot::Sender<Result<BrowserState, String>>;

const VM_AND_MAC: &[(&str, &str)] = &[("vm", "Ubuntu VM"), ("mac", "Mac")];

fn already_read(dashboard: &Dashboard) {
    let rows: Vec<Json> = VM_AND_MAC
        .iter()
        .map(|(name, label)| {
            json!({"machine": {"name": name, "label": label}, "state": {
                "caps": {"max_browsers": 2, "max_recordings": 0},
                "browsers": 1, "recordings": 0, "sessions": []
            }})
        })
        .collect();
    let read = browsers::parse_slots_with_workers(&json!({"rows": rows}), None).unwrap();
    let now = clamp_i64(dashboard.now);
    let mut state = dashboard.produce.state();
    state.browsers = Collected::succeeded(browsers::merge_rows(None, read, now), now);
    state.sources_dirty = true;
    state.sources_gen = state.sources_gen.wrapping_add(1);
}

fn browsers_answer_when_told(
    dashboard: &Dashboard,
    fleet: &[(&str, &str)],
) -> (StateSender, StateSender) {
    let (vm, vm_answer) = oneshot::channel();
    let (mac, mac_answer) = oneshot::channel();
    let answers = Mutex::new(HashMap::from([
        ("vm".to_owned(), vm_answer),
        ("mac".to_owned(), mac_answer),
    ]));
    dashboard.browsers_answer(
        fleet,
        Arc::new(move |computer, _| {
            let answer = answers
                .lock()
                .unwrap()
                .remove(&computer)
                .expect("one controlled answer per computer");
            Box::pin(async move {
                answer
                    .await
                    .unwrap_or_else(|_| Err("browser answer was cancelled".to_owned()))
            })
        }),
    );
    (vm, mac)
}

fn read_browsers(dashboard: &Dashboard) -> tokio::task::JoinHandle<()> {
    let produce = Arc::clone(&dashboard.produce);
    let now = clamp_i64(dashboard.now);
    tokio::spawn(async move {
        let read = read_browsers_streaming(&produce, "vm", None, None, now)
            .await
            .expect("the browser pass returns its states");
        assert!(read.is_some(), "the pass returns its raw states");
    })
}

async fn held_browsers(dashboard: &Dashboard, mut want: impl FnMut(&[BrowserMachine]) -> bool) {
    wait_until(|| {
        dashboard
            .produce
            .state()
            .browsers
            .data
            .as_deref()
            .is_some_and(&mut want)
    })
    .await;
}

fn not_current(view: &Json) -> String {
    view["headline"]["strip"]["items"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|item| item["key"] == "sources")
        .map(|item| item["detail"].as_str().unwrap_or_default().to_owned())
        .unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_healthy_second_browser_pass_stays_ok_and_a_down_computer_is_named_once() {
    let dashboard = Dashboard::started(now_ms());
    already_read(&dashboard);
    let (vm, mac) = browsers_answer_when_told(&dashboard, VM_AND_MAC);
    let initial = dashboard.view().await;
    assert_eq!(source(&initial, "browsers")["state"], "ok", "{initial}");
    let before = dashboard.publishes();
    let pass = read_browsers(&dashboard);
    vm.send(Ok(browser_state(3))).unwrap();
    held_browsers(&dashboard, |rows| {
        rows.iter()
            .any(|row| row.machine == "vm" && row.browsers.max == Some(3))
    })
    .await;
    assert_eq!(
        dashboard.publishes(),
        before,
        "a settled browser answer published early"
    );
    assert!(
        dashboard.produce.publish(None, true),
        "another source publishing during the browser pass includes its rows"
    );
    let during = dashboard.view().await;
    assert_eq!(source(&during, "browsers")["state"], "ok", "{during}");
    let after_vm = dashboard.publishes();

    mac.send(Err("ssh failed".to_owned())).unwrap();
    pass.await.unwrap();
    held_browsers(&dashboard, |rows| {
        rows.iter()
            .any(|row| row.machine == "mac" && row.error.is_some())
    })
    .await;
    assert_eq!(
        dashboard.publishes(),
        after_vm,
        "a settled browser failure published early"
    );
    assert!(
        dashboard.produce.publish(None, true),
        "another source publishing after the down answer includes it"
    );
    let after = dashboard.view().await;
    let detail = source(&after, "browsers")["detail"]
        .as_str()
        .unwrap_or_default();
    assert_eq!(source(&after, "browsers")["state"], "error", "{after}");
    assert_eq!(
        detail.matches("ssh failed").count(),
        1,
        "the down computer must be named once: {detail}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_computer_removed_from_the_browser_fleet_disappears_from_the_browser_rows() {
    let dashboard = Dashboard::started(now_ms());
    already_read(&dashboard);
    let (vm, _mac) = browsers_answer_when_told(&dashboard, &VM_AND_MAC[..1]);
    vm.send(Ok(browser_state(2))).unwrap();
    read_browsers(&dashboard).await.unwrap();
    let rows = dashboard
        .produce
        .state()
        .browsers
        .data
        .clone()
        .unwrap_or_default();
    let machines: Vec<&str> = rows.iter().map(|row| row.machine.as_str()).collect();
    assert_eq!(machines, vec!["vm"]);
    let view = dashboard.view().await;
    assert_eq!(machine_row(&view, "mac")["browsers"], Json::Null, "{view}");
    assert_eq!(machine_row(&view, "vm")["browsers"]["max"], 2, "{view}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_computer_that_has_not_answered_yet_is_waited_for_and_is_no_problem() {
    let mut dashboard = Dashboard::started(now_ms());
    let (vm, mac) = browsers_answer_when_told(&dashboard, VM_AND_MAC);
    let initial = dashboard.view().await;
    assert_eq!(
        source(&initial, "browsers")["state"],
        "missing",
        "{initial}"
    );
    assert_eq!(machine_row(&initial, "vm")["browsers"], Json::Null);
    assert_eq!(machine_row(&initial, "mac")["browsers"], Json::Null);

    let pass = read_browsers(&dashboard);
    vm.send(Ok(browser_state(2))).unwrap();
    let after_vm = dashboard
        .view_where(|view| machine_row(view, "vm")["browsers"]["max"] == 2)
        .await;
    assert_eq!(
        machine_row(&after_vm, "vm")["slotsSource"]["state"],
        "ok",
        "{after_vm}"
    );
    let mac_row = machine_row(&after_vm, "mac");
    assert_eq!(mac_row["browsers"], Json::Null, "{after_vm}");
    assert_eq!(mac_row["slotsSource"]["state"], "waiting", "{after_vm}");
    assert_eq!(
        mac_row["slotsSource"]["detail"], "Waiting for the first reading.",
        "{after_vm}"
    );
    let browsers = source(&after_vm, "browsers");
    assert_eq!(browsers["state"], "waiting", "{after_vm}");
    let detail = browsers["detail"].as_str().unwrap_or_default();
    assert!(
        detail.starts_with("Waiting for Mac. The rest read "),
        "{detail}"
    );
    let behind = not_current(&after_vm);
    assert!(
        !behind.is_empty() && !behind.contains("Waiting for Mac"),
        "a computer we wait for must not be named among the sources not current: {behind}"
    );

    mac.send(Err("ssh failed".to_owned())).unwrap();
    let after_mac = dashboard
        .view_where(|view| source(view, "browsers")["state"] == "error")
        .await;
    assert_eq!(
        machine_row(&after_mac, "vm")["browsers"]["max"],
        2,
        "{after_mac}"
    );
    assert_eq!(
        machine_row(&after_mac, "mac")["slotsSource"]["state"],
        "error",
        "{after_mac}"
    );
    let detail = source(&after_mac, "browsers")["detail"]
        .as_str()
        .unwrap_or_default();
    assert!(
        detail.contains("ssh failed") && !detail.contains("Waiting for"),
        "{detail}"
    );
    assert!(
        not_current(&after_mac).contains("ssh failed"),
        "a failed computer is named among the sources not current: {after_mac}"
    );
    pass.await.unwrap();
}
