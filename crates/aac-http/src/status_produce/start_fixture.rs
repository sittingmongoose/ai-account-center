use super::{BrowserStateReader, PinReadFuture, PinRowReader, Produce, clamp_i64};
use crate::answers_owned::AnswersOwned;
use crate::feed::Feeds;
use crate::limits::Limits;
use crate::status_tools::BrowserState;
use aac_status::pins::{PinnedThread, PinsRead};
use aac_status::produce::facts::ZoneFacts;
use serde_json::{Value as Json, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{oneshot, watch};

const ANSWER_WITHIN: Duration = Duration::from_secs(30);

pub(crate) struct Dashboard {
    _scratch: tempfile::TempDir,
    pub(crate) ccs: PathBuf,
    pub(crate) reports: PathBuf,
    pub(crate) feeds: Feeds,
    pub(crate) produce: Arc<Produce>,
    pub(crate) now: u64,
    pub(crate) published: watch::Receiver<u64>,
    limits: Limits,
    zone: ZoneFacts,
}

impl Dashboard {
    pub(crate) fn started(now: u64) -> Self {
        Self::started_with(now, None)
    }

    pub(crate) fn started_with(now: u64, saved: Option<&Json>) -> Self {
        let scratch = tempfile::tempdir().unwrap();
        let ccs = scratch.path().join("ccs");
        let reports = scratch.path().join("reports");
        std::fs::create_dir_all(ccs.join("status")).unwrap();
        std::fs::create_dir_all(&reports).unwrap();
        if let Some(saved) = saved {
            aac_files::share::write_atomically(
                &ccs.join("status"),
                "pinned-threads.json",
                &serde_json::to_string(saved).unwrap(),
                0o600,
            )
            .unwrap();
        }
        let feeds = Feeds::new();
        let produce = Produce::new(
            feeds.clone(),
            AnswersOwned::new(ccs.clone(), reports.clone()),
            ccs.clone(),
        );
        stop_background_collects(&produce);
        let middle = clamp_i64(now);
        let span = 30 * 86_400_000;
        Self {
            _scratch: scratch,
            ccs,
            reports,
            feeds,
            published: produce.published_rx.clone(),
            produce,
            now,
            limits: Limits::new(),
            zone: ZoneFacts {
                from: middle - span,
                to: middle + span,
                offsets: vec![[middle - span, 0]],
            },
        }
    }

    pub(crate) async fn view(&self) -> Json {
        let (bytes, _) = self
            .produce
            .view_async(Some(&self.limits), self.now, "UTC", &self.zone)
            .await
            .expect("the Status view answers");
        serde_json::from_slice(&bytes).expect("the Status view parses")
    }

    pub(crate) async fn view_where(&mut self, want: impl Fn(&Json) -> bool) -> Json {
        loop {
            self.published.borrow_and_update();
            let view = self.view().await;
            if want(&view) {
                return view;
            }
            tokio::time::timeout(ANSWER_WITHIN, self.published.changed())
                .await
                .unwrap_or_else(|_| panic!("the wanted Status answer never came: {view}"))
                .expect("the Status publisher channel stays open");
        }
    }

    pub(crate) async fn publishes_settle(&self) {
        wait_until(|| self.produce.publish_turns.idle()).await;
    }

    pub(crate) fn publishes(&self) -> u64 {
        *self.produce.published_rx.borrow()
    }

    pub(crate) fn pins_answer(&self, reader: PinRowReader) {
        *self.produce.pin_row_override.lock().unwrap() = Some(reader);
    }

    pub(crate) fn pins_answer_when_told(&self) -> HashMap<String, PinSender> {
        let mut senders = HashMap::new();
        let mut receivers = HashMap::new();
        for machine in aac_status::computers::machine_ids() {
            let (sender, receiver) = oneshot::channel();
            senders.insert(machine.to_owned(), sender);
            receivers.insert(machine.to_owned(), receiver);
        }
        let receivers = Arc::new(Mutex::new(receivers));
        self.pins_answer(Arc::new(move |machine| -> PinReadFuture {
            let receiver: oneshot::Receiver<Result<PinsRead, String>> = receivers
                .lock()
                .unwrap()
                .remove(&machine)
                .expect("one controlled answer per computer");
            Box::pin(async move {
                receiver
                    .await
                    .unwrap_or_else(|_| Err("cancelled".to_owned()))
            })
        }));
        senders
    }

    pub(crate) fn browsers_answer(&self, fleet: &[(&str, &str)], reader: BrowserStateReader) {
        let machines: Vec<Json> = fleet
            .iter()
            .map(|(name, label)| json!({"name": name, "label": label, "hostnames": [name]}))
            .collect();
        let fleet_file = self.produce.fleet_file();
        aac_files::share::write_atomically(
            fleet_file.parent().unwrap(),
            fleet_file.file_name().unwrap().to_str().unwrap(),
            &json!({"machines": machines}).to_string(),
            0o600,
        )
        .unwrap();
        *self.produce.browser_state_override.lock().unwrap() = Some(reader);
    }

    pub(crate) fn collect_pins(&self) -> tokio::task::JoinHandle<()> {
        let produce = Arc::clone(&self.produce);
        tokio::spawn(async move { produce.collect_pins().await })
    }
}

pub(crate) type PinSender = oneshot::Sender<Result<PinsRead, String>>;

pub(crate) fn answer(
    senders: &mut HashMap<String, PinSender>,
    machine: &str,
    outcome: Result<PinsRead, String>,
) {
    senders
        .remove(machine)
        .expect("this computer has not answered before")
        .send(outcome)
        .unwrap_or_else(|_| panic!("the pin answer of {machine} was not received"));
}

pub(crate) fn browser_state(max_browsers: i64) -> BrowserState {
    BrowserState {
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

pub(crate) fn stop_background_collects(produce: &Arc<Produce>) {
    for last in [
        &produce.last_collect,
        &produce.last_machines_collect,
        &produce.last_pins_collect,
    ] {
        last.store(u64::MAX, Ordering::Relaxed);
    }
}

pub(crate) async fn wait_until(mut want: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + ANSWER_WITHIN;
    while !want() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the expected state did not arrive"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

pub(crate) fn pin(id: &str, order: &str) -> PinnedThread {
    PinnedThread {
        id: id.to_owned(),
        title: format!("Thread {id}"),
        pinned_at: json!("2026-11-28T01:00:00.000Z"),
        pin_order_key: json!(order),
    }
}

pub(crate) fn pins_read(pins: &[PinnedThread]) -> PinsRead {
    PinsRead {
        pinned: pins.to_vec(),
        not_shown: 0,
    }
}

pub(crate) fn saved_file(lists: &[(&str, u64, &[PinnedThread])]) -> Json {
    let machines: Vec<Json> = lists
        .iter()
        .map(|(machine, read_at, pinned)| {
            json!({"machine": machine, "readAtMs": read_at, "notShown": 0, "pinned": pinned})
        })
        .collect();
    json!({"version": 1, "machines": machines})
}

pub(crate) fn pinned_ids(view: &Json) -> Vec<&str> {
    let mut ids: Vec<&str> = view["pinned"]["updates"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| row["id"].as_str())
        .collect();
    ids.sort_unstable();
    ids
}

pub(crate) fn pin_list<'a>(view: &'a Json, machine: &str) -> &'a Json {
    view["pinned"]["lists"]
        .as_array()
        .and_then(|lists| lists.iter().find(|list| list["machine"] == machine))
        .unwrap_or(&Json::Null)
}

pub(crate) fn machine_row<'a>(view: &'a Json, id: &str) -> &'a Json {
    view["machines"]["rows"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["id"] == id))
        .unwrap_or(&Json::Null)
}

pub(crate) fn source<'a>(view: &'a Json, id: &str) -> &'a Json {
    view["sources"]
        .as_array()
        .and_then(|sources| sources.iter().find(|source| source["id"] == id))
        .unwrap_or(&Json::Null)
}
