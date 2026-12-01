//! Follow each accepted Claude Open without repeating its POST.

use super::*;
use aac_views::claude_open::{Operation, operation_of};
use serde_json::Map;

const PROBE_FAST_MS: u32 = 1_000;
const PROBE_SLOW_MS: u32 = 5_000;
const FAST_FOR_MS: f64 = 120_000.0;
const POLL_LIMIT_MS: f64 = 600_000.0;

pub(super) struct Entry {
    operation: Operation,
    started: f64,
    done: bool,
    timer: Option<TimeoutHandle>,
}

impl Entry {
    pub(super) fn clear_timer(self) {
        if let Some(timer) = self.timer {
            timer.clear();
        }
    }

    /// Apply a poll only to its matching job. Network failures leave the progress intact.
    fn observe(&mut self, answer: Result<Option<Operation>, ()>, at: f64) -> (bool, Option<u32>) {
        let mut changed = match answer {
            Ok(Some(operation)) if operation.id == self.operation.id => {
                let changed = self.operation != operation;
                self.operation = operation;
                changed
            }
            Ok(None) => {
                self.operation.state = "lost".into();
                self.operation.message = None;
                true
            }
            _ => false,
        };
        let delay = if self.operation.terminal() || self.operation.state == "lost" {
            None
        } else {
            poll_delay(at - self.started)
        };
        if delay.is_none() {
            if !self.operation.terminal() && self.operation.state != "lost" {
                self.operation.state = "timeout".into();
                self.operation.message = None;
            }
            self.done = true;
            changed = true;
        }
        (changed, delay)
    }
}

fn poll_delay(elapsed: f64) -> Option<u32> {
    if !(0.0..POLL_LIMIT_MS).contains(&elapsed) {
        return None;
    }
    Some(if elapsed < FAST_FOR_MS {
        PROBE_FAST_MS
    } else {
        PROBE_SLOW_MS
    })
}

fn valid_profile(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.as_bytes()[0].is_ascii_alphanumeric()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub(super) fn progress(entries: &HashMap<String, Entry>, profiles: &[Value]) -> Map<String, Value> {
    let view = |op: &Operation, done| json!({"platform":op.platform,"state":op.state,"text":op.text(),"done":done});
    let mut out: Map<_, _> = entries
        .iter()
        .map(|(id, entry)| (id.clone(), view(&entry.operation, entry.done)))
        .collect();
    for profile in profiles {
        let Some(id) = profile["id"].as_str() else {
            continue;
        };
        if let Some(op) = Operation::parse(&profile["openOperation"]).filter(|op| !op.terminal()) {
            out.entry(id.to_owned()).or_insert_with(|| view(&op, false));
        }
    }
    out
}

impl Dashboard {
    pub(super) async fn launch(&self, value: &str) -> Result<(), RequestError> {
        let (id, target) = value
            .split_once(':')
            .filter(|(id, target)| valid_profile(id) && matches!(*target, "mac" | "windows"))
            .ok_or_else(|| RequestError::other("Unknown Claude profile."))?;
        let profile = self
            .0
            .state
            .borrow()
            .profiles
            .iter()
            .find(|p| p["id"] == id)
            .cloned()
            .ok_or_else(|| RequestError::other("Unknown Claude profile."))?;
        let launcher = &profile[target];
        if target == "windows" && launcher["canOpen"] != true {
            let uri = format!("ccs-claude://launch/{id}");
            if self.0.platform == "windows" && launcher["launchUri"] == uri {
                let _ = window().location().set_href(&uri);
                return Ok(());
            }
            return Err(RequestError::other(
                "Remote Windows launcher is unavailable.",
            ));
        }
        let already = self
            .0
            .state
            .borrow()
            .opens
            .get(id)
            .is_some_and(|entry| !entry.done)
            || Operation::parse(&profile["openOperation"]).is_some_and(|op| !op.terminal());
        if already {
            self.toast(
                "info",
                "Claude is already opening",
                "Its progress shows on the row.",
                4800,
            );
            return Ok(());
        }
        if let Some(previous) = self.0.state.borrow_mut().opens.remove(id) {
            previous.clear_timer();
        }
        let path = format!("{PROFILES}/{}/open", uri(id));
        self.busy(true);
        let response = self
            .send(
                "POST",
                &path,
                Some(json!({"platform":target})),
                &[("Prefer", "respond-async")],
            )
            .await;
        self.busy(false);
        let (status, payload) = response?;
        if status == 202 {
            let initial = json!({"id":payload["operationId"],"platform":payload["platform"],"state":payload["state"]});
            if let Some(operation) = Operation::parse(&initial).filter(|op| !op.terminal()) {
                let job = operation.id.clone();
                self.0.state.borrow_mut().opens.insert(
                    id.into(),
                    Entry {
                        operation,
                        started: now(),
                        done: false,
                        timer: None,
                    },
                );
                self.render();
                self.schedule_open_poll(id.into(), job, PROBE_FAST_MS);
                return Ok(());
            }
            self.render();
        }
        self.toast(
            "info",
            &format!("Opening Claude on {}", platform_name(target)),
            "It opens in its own desktop profile.",
            4800,
        );
        Ok(())
    }

    fn schedule_open_poll(&self, id: String, job: String, delay: u32) {
        let profile = id.clone();
        let timer = self.after(delay, move |this| {
            spawn(async move {
                this.poll_open(profile, job).await;
            });
        });
        if let Some(entry) = self.0.state.borrow_mut().opens.get_mut(&id) {
            entry.timer = timer;
        }
    }

    async fn poll_open(&self, id: String, job: String) {
        let current = |entry: &&mut Entry| !entry.done && entry.operation.id == job;
        let payload = self
            .get(PROFILES)
            .await
            .ok()
            .filter(|value| !value.is_null());
        let (op, changed, delay) = {
            let mut state = self.0.state.borrow_mut();
            if state.stopped {
                return;
            }
            let reported = payload.as_ref().and_then(|body| {
                if let Some(profiles) = body["profiles"].as_array() {
                    state.profiles.clone_from(profiles);
                    operation_of(profiles, &id)
                } else {
                    None
                }
            });
            let Some(entry) = state.opens.get_mut(&id).filter(current) else {
                return;
            };
            entry.timer = None;
            let (changed, delay) = entry.observe(payload.ok_or(()).map(|_| reported), now());
            (entry.operation.clone(), changed, delay)
        };
        if changed {
            self.render();
        }
        if let Some(delay) = delay {
            self.schedule_open_poll(id, job, delay);
            return;
        }
        let place = platform_name(&op.platform);
        let (kind, title, body, ms, hold) = match op.state.as_str() {
            "opened" => (
                "ok",
                format!("Claude opened on {place}"),
                "It opened in its own desktop profile.".into(),
                4800,
                6000,
            ),
            "failed" | "blocked_uncertain" => (
                "err",
                format!("Claude did not open on {place}"),
                op.text(),
                6400,
                12000,
            ),
            _ => (
                "info",
                format!("Opening Claude on {place}"),
                op.text(),
                7000,
                12000,
            ),
        };
        self.toast(kind, &title, &body, ms);
        let profile = id.clone();
        let timer = self.after(hold, move |d| {
            let matches =
                d.0.state
                    .borrow()
                    .opens
                    .get(&profile)
                    .is_some_and(|entry| entry.operation.id == job && entry.done);
            if matches {
                d.0.state.borrow_mut().opens.remove(&profile);
                d.render();
            }
        });
        if let Some(entry) = self.0.state.borrow_mut().opens.get_mut(&id) {
            entry.timer = timer;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polling_backs_off_and_stops_at_the_deadline() {
        assert_eq!(poll_delay(0.0), Some(1_000));
        assert_eq!(poll_delay(119_999.0), Some(1_000));
        assert_eq!(poll_delay(120_000.0), Some(5_000));
        assert_eq!(poll_delay(599_999.0), Some(5_000));
        assert_eq!(poll_delay(600_000.0), None);
        assert_eq!(poll_delay(-1.0), None);
    }

    fn opening() -> Entry {
        Entry {
            operation: Operation::parse(&json!({"id":"one","platform":"mac","state":"opening"}))
                .unwrap(),
            started: 0.0,
            done: false,
            timer: None,
        }
    }

    #[test]
    fn a_failed_read_or_another_operations_status_does_not_finish_the_job() {
        let mut entry = opening();
        let other = Operation {
            id: "two".into(),
            state: "opened".into(),
            ..entry.operation.clone()
        };
        assert_eq!(entry.observe(Err(()), 1_000.0), (false, Some(1_000)));
        assert_eq!(
            entry.observe(Ok(Some(other)), 2_000.0),
            (false, Some(1_000))
        );
        assert_eq!(entry.operation.state, "opening");
        let opened = Operation {
            state: "opened".into(),
            ..entry.operation.clone()
        };
        assert_eq!(entry.observe(Ok(Some(opened)), 3_000.0), (true, None));
        assert!(entry.done);
        assert_eq!(entry.operation.text(), "Opened on Mac");
    }

    #[test]
    fn a_missing_operation_or_timeout_ends_polling_with_its_own_reason() {
        let mut lost = opening();
        assert_eq!(lost.observe(Ok(None), 1_000.0), (true, None));
        assert_eq!(lost.operation.state, "lost");
        let mut timeout = opening();
        assert_eq!(timeout.observe(Err(()), POLL_LIMIT_MS), (true, None));
        assert_eq!(timeout.operation.state, "timeout");
    }

    #[test]
    fn a_finished_untracked_open_does_not_reappear() {
        let profiles = [
            json!({"id":"old","openOperation":{"id":"1","platform":"mac","state":"failed"}}),
            json!({"id":"new","openOperation":{"id":"2","platform":"windows","state":"opening"}}),
        ];
        let view = progress(&HashMap::new(), &profiles);
        assert!(view.get("old").is_none());
        assert_eq!(view["new"]["text"], "Opening on Windows");
    }
}
