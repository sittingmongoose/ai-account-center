use super::start_fixture::{
    Dashboard, answer, browser_state, pin, pin_list, pinned_ids, pins_read, saved_file, wait_until,
};
use super::{PinReadFuture, PinRowReader, SavedPinsFile, now_ms};
use aac_status::pins::PinsRead;
use aac_status::produce::machines::Sample;
use aac_status::produce::pin_lists::PinLists;
use serde_json::{Value as Json, json};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

fn everyone_answers(outcome: fn(&str) -> Result<PinsRead, String>) -> PinRowReader {
    Arc::new(move |machine| -> PinReadFuture {
        let answered = outcome(&machine);
        Box::pin(async move { answered })
    })
}

fn one_pin_each(machine: &str) -> Result<PinsRead, String> {
    Ok(pins_read(&[pin(&format!("pin-{machine}"), "a0")]))
}

fn saved_on_disk(ccs: &Path) -> SavedPinsFile {
    super::read_saved_pins(ccs).expect("the saved pin lists read back")
}

fn head(view: &Json) -> &str {
    view["pinned"]["head"].as_str().unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_machines_pins_appear_as_it_answers_and_an_unpinned_thread_stays_gone() {
    let now = now_ms();
    let saved = saved_file(&[
        (
            "vm",
            now - 120_000,
            &[pin("pin-keep", "a0"), pin("pin-drop", "a1")],
        ),
        ("mac", now - 180_000, &[pin("mac-pin", "a2")]),
    ]);
    let mut dashboard = Dashboard::started_with(now, Some(&saved));
    let first = dashboard.view().await;
    assert_eq!(
        pinned_ids(&first),
        vec!["mac-pin", "pin-drop", "pin-keep"],
        "{first}"
    );
    assert_eq!(pin_list(&first, "vm")["state"], "saved", "{first}");

    let mut senders = dashboard.pins_answer_when_told();
    let pass = dashboard.collect_pins();
    answer(&mut senders, "vm", Ok(pins_read(&[pin("pin-keep", "a0")])));
    let after_vm = dashboard
        .view_where(|view| pinned_ids(view) == vec!["mac-pin", "pin-keep"])
        .await;
    assert_eq!(pin_list(&after_vm, "vm"), &Json::Null, "{after_vm}");
    assert_eq!(
        pin_list(&after_vm, "mac")["readAtMs"],
        json!(now - 180_000),
        "{after_vm}"
    );

    for machine in senders.keys().cloned().collect::<Vec<_>>() {
        answer(&mut senders, &machine, Ok(pins_read(&[])));
    }
    pass.await.unwrap();
    let settled = dashboard.view().await;
    assert_eq!(pinned_ids(&settled), vec!["pin-keep"], "{settled}");
    assert_eq!(head(&settled), "1 pinned in T3", "{settled}");
    assert_eq!(settled["pinned"].get("lists"), None, "{settled}");

    let on_disk = saved_on_disk(&dashboard.ccs);
    let saved_ids: Vec<&str> = on_disk
        .machines
        .iter()
        .flat_map(|machine| machine.pinned.iter().map(|row| row.id.as_str()))
        .collect();
    assert_eq!(saved_ids, vec!["pin-keep"]);
    let restarted = Dashboard::started_with(now, Some(&serde_json::to_value(&on_disk).unwrap()));
    let view = restarted.view().await;
    assert_eq!(pinned_ids(&view), vec!["pin-keep"], "{view}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_is_called_unpinned_while_a_computer_has_no_list() {
    let mut dashboard = Dashboard::started(now_ms());
    let mut senders = dashboard.pins_answer_when_told();
    let pass = dashboard.collect_pins();

    answer(&mut senders, "vm", Ok(pins_read(&[])));
    let one_empty = dashboard
        .view_where(|view| pin_list(view, "mac")["state"] == "waiting")
        .await;
    assert_eq!(
        one_empty["pinned"]["unavailable"],
        json!("waiting for 6 computers; the others have no pinned threads"),
        "{one_empty}"
    );
    for counted in ["counts", "head", "updates", "asOfMs"] {
        assert_eq!(
            one_empty["pinned"].get(counted),
            None,
            "{counted}: {one_empty}"
        );
    }

    answer(&mut senders, "mac", Err("did_not_answer".to_owned()));
    let mac_failed = dashboard
        .view_where(|view| pin_list(view, "mac")["state"] == "failed")
        .await;
    assert_eq!(
        mac_failed["pinned"]["unavailable"],
        json!("waiting for 5 computers, the Mac not read; the others have no pinned threads"),
        "{mac_failed}"
    );
    let problem = mac_failed["pinned"]["machineProblems"][0]["text"]
        .as_str()
        .unwrap_or_default();
    assert!(
        problem.starts_with("Pinned threads unavailable on the Mac: it did not answer (since ")
            && problem.ends_with(")."),
        "a failed computer says why and since when: {problem}"
    );

    answer(
        &mut senders,
        "nas1",
        Ok(pins_read(&[pin("pin-nas1", "a0")])),
    );
    let one_pin = dashboard
        .view_where(|view| pinned_ids(view) == vec!["pin-nas1"])
        .await;
    assert_eq!(
        head(&one_pin),
        "1 pinned so far, waiting for 4 computers, the Mac not read",
        "{one_pin}"
    );

    for machine in senders.keys().cloned().collect::<Vec<_>>() {
        answer(&mut senders, &machine, Ok(pins_read(&[])));
    }
    pass.await.unwrap();
    let last = dashboard.view().await;
    assert_eq!(head(&last), "1 pinned, the Mac not read", "{last}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_pinned_is_said_once_every_computer_has_answered() {
    let dashboard = Dashboard::started(now_ms());
    dashboard.pins_answer(everyone_answers(|_| Ok(pins_read(&[]))));
    dashboard.produce.collect_pins().await;
    let view = dashboard.view().await;
    assert_eq!(view["pinned"]["counts"]["pinned"], json!(0), "{view}");
    assert_eq!(head(&view), "0 pinned in T3", "{view}");
    assert_eq!(view["pinned"].get("unavailable"), None, "{view}");
    assert_eq!(view["pinned"].get("lists"), None, "{view}");
}

async fn publishes_of_a_later_minute(off: &'static [&'static str]) -> u64 {
    let dashboard = Dashboard::started(now_ms());
    let is_off = move |machine: &str| off.contains(&machine);
    dashboard.pins_answer(Arc::new(move |machine| -> PinReadFuture {
        let answered = if is_off(&machine) {
            Err("did_not_answer".to_owned())
        } else {
            one_pin_each(&machine)
        };
        Box::pin(async move { answered })
    }));
    dashboard.browsers_answer(
        &[
            ("vm", "Ubuntu VM"),
            ("mac", "Mac"),
            ("nas1", "Nas1"),
            ("odroid", "Odroid"),
        ],
        Arc::new(move |machine, _| {
            let answered = if is_off(&machine) {
                Err("ssh failed".to_owned())
            } else {
                Ok(browser_state(2))
            };
            Box::pin(async move { answered })
        }),
    );
    let produce = Arc::clone(&dashboard.produce);
    *produce.machine_probe_override.lock().unwrap() = Some(Arc::new(move |machine, _, _, _, _| {
        let answered = if is_off(&machine) {
            Err("ssh failed".to_owned())
        } else {
            Ok(Sample::default())
        };
        Box::pin(async move { answered })
    }));
    *produce.simlock_override.lock().unwrap() = Some(Arc::new(|| {
        Box::pin(async { Err(("Simlock is not on this computer.".to_owned(), false)) })
    }));
    let mut before = 0;
    for _ in 0..4 {
        before = dashboard.publishes();
        produce.collect_machines_running().await;
        dashboard.publishes_settle().await;
        produce.collecting.store(true, Ordering::Release);
        produce.collect_running().await;
        dashboard.publishes_settle().await;
    }
    dashboard.publishes() - before
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_later_minute_with_two_computers_off_publishes_twice_as_with_every_computer_on() {
    assert_eq!(publishes_of_a_later_minute(&[]).await, 2);
    assert_eq!(publishes_of_a_later_minute(&["mac", "nas1"]).await, 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pass_no_computer_answers_publishes_once_and_keeps_every_saved_list() {
    let now = now_ms();
    let lists: Vec<(&str, u64, &[_])> = aac_status::computers::machine_ids()
        .into_iter()
        .map(|machine| (machine, now - 3_600_000, &[][..]))
        .collect();
    let dashboard = Dashboard::started_with(now, Some(&saved_file(&lists)));
    dashboard.view().await;
    dashboard.pins_answer(everyone_answers(|_| Err("did_not_answer".to_owned())));
    let before = dashboard.publishes();
    dashboard.produce.collect_pins().await;
    dashboard.publishes_settle().await;
    assert_eq!(dashboard.publishes() - before, 1);
    let view = dashboard.view().await;
    assert_eq!(pin_list(&view, "mac")["state"], "saved", "{view}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_settled_pin_pass_publishes_at_the_end_and_writes_its_cache_only_when_a_list_changed() {
    let dashboard = Dashboard::started(now_ms());
    let writes = || dashboard.produce.pin_cache_writes.load(Ordering::Relaxed);
    dashboard.pins_answer(everyone_answers(one_pin_each));
    dashboard.produce.collect_pins().await;
    dashboard.publishes_settle().await;
    assert_eq!(writes(), 1, "the first pin pass wrote its cache once");
    dashboard.produce.collect_pins().await;
    dashboard.publishes_settle().await;
    assert_eq!(writes(), 1, "an unchanged pass must not rewrite the cache");

    let before = dashboard.publishes();
    let mut senders = dashboard.pins_answer_when_told();
    let pass = dashboard.collect_pins();
    answer(&mut senders, "vm", Ok(pins_read(&[pin("pin-new", "a0")])));
    wait_until(|| {
        let state = dashboard.produce.state();
        state.pins.merged().iter().any(|row| row.id == "pin-new")
    })
    .await;
    assert_eq!(
        dashboard.publishes(),
        before,
        "a settled computer's pin answer must wait for the end of the pass"
    );
    for machine in senders.keys().cloned().collect::<Vec<_>>() {
        let same = one_pin_each(&machine);
        answer(&mut senders, &machine, same);
    }
    pass.await.expect("the pin pass finishes");
    assert_eq!(
        dashboard.publishes(),
        before + 1,
        "a regular pin pass publishes once"
    );
    assert_eq!(writes(), 2, "one changed list writes the cache once");
}

#[tokio::test]
async fn the_saved_age_stays_true_while_nothing_changes() {
    let dashboard = Dashboard::started(now_ms());
    let read_at = |minutes: i64| 1_795_000_000_000 + minutes * 60_000;
    let answered = |at: i64| {
        let mut lists = PinLists::not_answered(["vm"]);
        lists.answer("vm", Ok(pins_read(&[pin("pin-vm", "a0")])), at);
        lists
    };
    let on_disk = || saved_on_disk(&dashboard.ccs).machines[0].read_at_ms;
    dashboard.produce.save_pins(&answered(read_at(0)));
    assert_eq!(on_disk(), read_at(0));
    dashboard.produce.save_pins(&answered(read_at(9)));
    assert_eq!(on_disk(), read_at(0));
    dashboard.produce.save_pins(&answered(read_at(10)));
    assert_eq!(on_disk(), read_at(10));
}
