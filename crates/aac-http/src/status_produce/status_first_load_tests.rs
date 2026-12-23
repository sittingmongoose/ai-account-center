use super::Produce;
use crate::answers_owned::AnswersOwned;
use crate::feed::Feeds;
use crate::limits::Limits;
use aac_status::produce::facts::ZoneFacts;
use serde_json::{Value as Json, json};
use std::sync::Arc;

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

fn view_pinned(bytes: &[u8]) -> Json {
    let view: Json = serde_json::from_slice(bytes).expect("the Status view parses");
    view.get("pinned")
        .cloned()
        .expect("the view carries pinned")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn first_answer_shows_saved_pins_with_true_age_and_names_unanswered_machines() {
    let scratch = tempfile::tempdir().unwrap();
    let ccs = scratch.path().join("ccs");
    let reports = scratch.path().join("reports");
    std::fs::create_dir_all(ccs.join("status")).unwrap();
    std::fs::create_dir_all(&reports).unwrap();
    let now = 1_795_000_000_000_u64;
    let saved_at = now - 5 * 60_000;
    let saved = json!({
        "version": 1,
        "machines": [{
            "machine": "vm",
            "readAtMs": saved_at,
            "notShown": 0,
            "pinned": [{
                "id": "pin-saved-1",
                "title": "Saved pinned thread",
                "pinnedAt": "2026-11-28T01:00:00.000Z",
                "pinOrderKey": "a0"
            }]
        }]
    });
    aac_files::share::write_atomically(
        &ccs.join("status"),
        "pinned-threads.json",
        &serde_json::to_string(&saved).unwrap(),
        0o600,
    )
    .unwrap();
    let produce = Produce::new(Feeds::new(), AnswersOwned::new(ccs.clone(), reports), ccs);
    stop_background_collects(&produce);
    let limits = Limits::new();
    let zone = zone_facts(now);
    let (bytes, _) = produce
        .view_async(Some(&limits), now, "UTC", &zone)
        .await
        .expect("the first answer composes");
    let pinned = view_pinned(&bytes);
    assert_eq!(pinned["counts"]["pinned"], json!(1), "{pinned}");
    assert_eq!(pinned["updates"][0]["id"], json!("pin-saved-1"), "{pinned}");
    assert_eq!(
        pinned["updates"][0]["title"],
        json!("Saved pinned thread"),
        "{pinned}"
    );
    let texts: Vec<&str> = pinned["machineProblems"]
        .as_array()
        .expect("machine problems")
        .iter()
        .filter_map(|row| row["text"].as_str())
        .collect();
    assert!(
        texts
            .iter()
            .any(|text| text.contains("on the VM") && text.contains("saved list read 5 min ago")),
        "{texts:?}"
    );
    assert!(
        texts
            .iter()
            .any(|text| text.contains("on the Mac") && text.contains("has not answered yet")),
        "{texts:?}"
    );
}

fn pin_row(id: &str, title: &str) -> Json {
    json!({
        "id": id,
        "title": title,
        "pinnedAt": "2026-11-28T01:00:00.000Z",
        "pinOrderKey": "a0"
    })
}

fn saved_empty_file(now: u64, pinned: Option<(&str, &str)>) -> Json {
    let machines: Vec<Json> = aac_status::computers::machine_ids()
        .into_iter()
        .map(|machine| {
            let rows = pinned
                .filter(|(only, _)| *only == machine)
                .map(|(_, id)| vec![pin_row(id, "Saved pin")])
                .unwrap_or_default();
            json!({
                "machine": machine,
                "readAtMs": now - 3 * 86_400_000,
                "notShown": 0,
                "pinned": rows
            })
        })
        .collect();
    json!({"version": 1, "machines": machines})
}

async fn first_view_with_saved(now: u64, saved: Json) -> Json {
    let scratch = tempfile::tempdir().unwrap();
    let ccs = scratch.path().join("ccs");
    let reports = scratch.path().join("reports");
    std::fs::create_dir_all(ccs.join("status")).unwrap();
    std::fs::create_dir_all(&reports).unwrap();
    aac_files::share::write_atomically(
        &ccs.join("status"),
        "pinned-threads.json",
        &serde_json::to_string(&saved).unwrap(),
        0o600,
    )
    .unwrap();
    let produce = Produce::new(Feeds::new(), AnswersOwned::new(ccs.clone(), reports), ccs);
    stop_background_collects(&produce);
    let limits = Limits::new();
    let zone = zone_facts(now);
    let (bytes, _) = produce
        .view_async(Some(&limits), now, "UTC", &zone)
        .await
        .expect("the first answer composes");
    view_pinned(&bytes).clone()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn saved_empty_lists_still_say_they_are_saved_and_their_true_age() {
    let now = 1_795_000_000_000_u64;
    let pinned = first_view_with_saved(now, saved_empty_file(now, None)).await;
    assert_eq!(pinned["counts"]["pinned"], json!(0), "{pinned}");
    let texts: Vec<&str> = pinned["machineProblems"]
        .as_array()
        .expect("machine problems")
        .iter()
        .filter_map(|row| row["text"].as_str())
        .collect();
    assert_eq!(
        texts.len(),
        aac_status::computers::machine_ids().len(),
        "{pinned}"
    );
    assert!(
        texts
            .iter()
            .all(|text| text.contains("saved list read 3 days ago")),
        "{texts:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_pin_and_six_saved_empty_lists_each_say_they_are_saved() {
    let now = 1_795_000_000_000_u64;
    let pinned =
        first_view_with_saved(now, saved_empty_file(now, Some(("vm", "saved-only-pin")))).await;
    assert_eq!(pinned["counts"]["pinned"], json!(1), "{pinned}");
    assert_eq!(
        pinned["updates"][0]["id"],
        json!("saved-only-pin"),
        "{pinned}"
    );
    let texts: Vec<&str> = pinned["machineProblems"]
        .as_array()
        .expect("machine problems")
        .iter()
        .filter_map(|row| row["text"].as_str())
        .collect();
    assert_eq!(
        texts.len(),
        aac_status::computers::machine_ids().len(),
        "{pinned}"
    );
    assert!(
        texts
            .iter()
            .all(|text| text.contains("saved list read 3 days ago")),
        "{texts:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_with_no_saved_pins_stays_honestly_unavailable_until_a_read_answers() {
    let scratch = tempfile::tempdir().unwrap();
    let ccs = scratch.path().join("ccs");
    let reports = scratch.path().join("reports");
    std::fs::create_dir_all(&ccs).unwrap();
    std::fs::create_dir_all(&reports).unwrap();
    let produce = Produce::new(Feeds::new(), AnswersOwned::new(ccs.clone(), reports), ccs);
    stop_background_collects(&produce);
    let limits = Limits::new();
    let now = 1_795_000_000_000_u64;
    let zone = zone_facts(now);
    let (bytes, _) = produce
        .view_async(Some(&limits), now, "UTC", &zone)
        .await
        .expect("the first answer composes");
    let pinned = view_pinned(&bytes);
    assert_eq!(
        pinned["unavailable"],
        json!("the pinned threads have not been read yet"),
        "{pinned}"
    );
}
