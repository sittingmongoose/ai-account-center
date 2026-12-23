use super::start_fixture::{Dashboard, pin, pin_list, pinned_ids, saved_file};
use serde_json::{Value as Json, json};

const NOW: u64 = 1_795_000_000_000;
const THREE_DAYS: u64 = 3 * 86_400_000;

fn every_list_saved_three_days_ago(only: Option<(&str, &str)>) -> Json {
    let pinned = only.map(|(machine, id)| (machine, vec![pin(id, "a0")]));
    let lists: Vec<(&str, u64, &[_])> = aac_status::computers::machine_ids()
        .into_iter()
        .map(|machine| {
            let pins = pinned
                .as_ref()
                .filter(|(only, _)| *only == machine)
                .map_or(&[][..], |(_, pins)| pins.as_slice());
            (machine, NOW - THREE_DAYS, pins)
        })
        .collect();
    saved_file(&lists)
}

fn assert_every_list_saved_three_days_ago(view: &Json) {
    let machines = aac_status::computers::machine_ids();
    assert_eq!(
        view["pinned"]["lists"].as_array().map(Vec::len),
        Some(machines.len()),
        "{view}"
    );
    for machine in machines {
        let list = pin_list(view, machine);
        assert_eq!(list["state"], json!("saved"), "{machine}: {view}");
        assert_eq!(
            list["readAtMs"],
            json!(NOW - THREE_DAYS),
            "{machine}: {view}"
        );
    }
    assert_eq!(view["pinned"]["machineProblems"], json!([]), "{view}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn first_answer_shows_saved_pins_with_true_age_and_names_unanswered_machines() {
    let read_at = NOW - 5 * 60_000;
    let saved = saved_file(&[("vm", read_at, &[pin("pin-saved-1", "a0")])]);
    let view = Dashboard::started_with(NOW, Some(&saved)).view().await;
    assert_eq!(pinned_ids(&view), vec!["pin-saved-1"], "{view}");
    assert_eq!(view["pinned"]["counts"]["pinned"], json!(1), "{view}");
    assert_eq!(
        view["pinned"]["head"],
        json!("1 pinned so far, waiting for 6 computers"),
        "a part count must not read as the whole one: {view}"
    );
    assert_eq!(
        pin_list(&view, "vm"),
        &json!({"machine": "vm", "label": "the VM", "state": "saved", "readAtMs": read_at}),
        "{view}"
    );
    assert_eq!(
        pin_list(&view, "mac"),
        &json!({"machine": "mac", "label": "the Mac", "state": "waiting"}),
        "{view}"
    );
    assert_eq!(view["pinned"]["machineProblems"], json!([]), "{view}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn saved_empty_lists_still_say_they_are_saved_and_their_true_age() {
    let saved = every_list_saved_three_days_ago(None);
    let view = Dashboard::started_with(NOW, Some(&saved)).view().await;
    assert_eq!(view["pinned"]["counts"]["pinned"], json!(0), "{view}");
    assert_eq!(view["pinned"].get("unavailable"), None, "{view}");
    assert_every_list_saved_three_days_ago(&view);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_pin_and_six_saved_empty_lists_each_say_they_are_saved() {
    let saved = every_list_saved_three_days_ago(Some(("vm", "saved-only-pin")));
    let view = Dashboard::started_with(NOW, Some(&saved)).view().await;
    assert_eq!(pinned_ids(&view), vec!["saved-only-pin"], "{view}");
    assert_eq!(view["pinned"]["head"], json!("1 pinned in T3"), "{view}");
    assert_every_list_saved_three_days_ago(&view);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_with_no_saved_pins_stays_honestly_unavailable_until_a_read_answers() {
    let view = Dashboard::started(NOW).view().await;
    assert_eq!(
        view["pinned"],
        json!({"unavailable": "the pinned threads have not been read yet"}),
        "{view}"
    );
}
