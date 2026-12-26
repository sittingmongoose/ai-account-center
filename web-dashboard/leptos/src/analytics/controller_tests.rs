use super::*;
use crate::intl::tests::NewYork;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::task::{Context, Waker};

const T0: f64 = 1_780_000_000_000.0;

type Slot = Rc<RefCell<Option<Option<Reply>>>>;

struct Sent {
    path: String,
    context: Option<String>,
    scene: bool,
    slot: Slot,
}

type Timer = (u64, f64, Option<Box<dyn FnOnce()>>);

#[derive(Default)]
struct World {
    now: Cell<f64>,
    timers: RefCell<Vec<Timer>>,
    next_timer: Cell<u64>,
    tasks: RefCell<VecDeque<LocalFuture<()>>>,
    requests: RefCell<Vec<Sent>>,
    emitted: RefCell<Vec<(String, String)>>,
    signed_out: RefCell<Vec<String>>,
    storage: RefCell<HashMap<String, String>>,
    aborted: Cell<u32>,
    reduced: Cell<bool>,
    routes: RefCell<Vec<(String, Reply)>>,
    refusals: RefCell<Vec<String>>,
    hidden: Cell<bool>,
    saves_data: Cell<bool>,
    applied_zone: RefCell<Option<String>>,
}

struct TestHost(Rc<World>);

impl Host for TestHost {
    fn now(&self) -> f64 {
        self.0.now.get()
    }
    fn get(&self, path: &str, context: Option<String>, scene: bool) -> LocalFuture<Option<Reply>> {
        let slot: Slot = Rc::new(RefCell::new(None));
        let route = self
            .0
            .routes
            .borrow()
            .iter()
            .rev()
            .find(|(p, _)| path.starts_with(p.as_str()))
            .map(|(_, r)| r.clone());
        if let Some(reply) = route {
            *slot.borrow_mut() = Some(Some(reply));
        } else if self
            .0
            .refusals
            .borrow()
            .iter()
            .any(|p| path.starts_with(p.as_str()))
        {
            *slot.borrow_mut() = Some(None);
        }
        self.0.requests.borrow_mut().push(Sent {
            path: path.into(),
            context,
            scene,
            slot: slot.clone(),
        });
        Box::pin(std::future::poll_fn(move |_| {
            match slot.borrow_mut().take() {
                Some(reply) => Poll::Ready(reply),
                None => Poll::Pending,
            }
        }))
    }
    fn later(&self, ms: f64, run: Box<dyn FnOnce()>) -> u64 {
        let id = self.0.next_timer.get() + 1;
        self.0.next_timer.set(id);
        self.0
            .timers
            .borrow_mut()
            .push((id, self.0.now.get() + ms, Some(run)));
        id
    }
    fn cancel(&self, id: u64) {
        self.0.timers.borrow_mut().retain(|(t, _, _)| *t != id);
    }
    fn spawn(&self, task: LocalFuture<()>) {
        self.0.tasks.borrow_mut().push_back(task);
    }
    fn visible(&self) -> bool {
        !self.0.hidden.get()
    }
    fn saves_data(&self) -> bool {
        self.0.saves_data.get()
    }
    fn reduced_motion(&self) -> bool {
        self.0.reduced.get()
    }
    fn emit(&self, key: &str, json: &str) {
        self.0.emitted.borrow_mut().push((key.into(), json.into()));
    }
    fn signed_out(&self, reason: &str) {
        self.0.signed_out.borrow_mut().push(reason.into());
    }
    fn load(&self, key: &str) -> Option<String> {
        self.0.storage.borrow().get(key).cloned()
    }
    fn keep(&self, key: &str, value: &str) -> bool {
        self.0.storage.borrow_mut().insert(key.into(), value.into());
        true
    }
    fn has_storage(&self) -> bool {
        true
    }
    fn abort(&self) {
        self.0.aborted.set(self.0.aborted.get() + 1);
    }
    fn wall(&self) -> &dyn Wall {
        &NewYork
    }
    fn display_zone(&self) -> String {
        self.0
            .applied_zone
            .borrow()
            .clone()
            .unwrap_or_else(|| "America/New_York".into())
    }
    fn set_display_zone(&self, zone: &str) {
        *self.0.applied_zone.borrow_mut() = Some(zone.into());
    }
    fn zone_name(&self, _now: f64) -> String {
        "EDT".into()
    }
    fn zone_facts(&self, zone: &str, _now: f64) -> Value {
        json!({"zone": zone, "from": 0, "to": 1, "offsets": [[0, -240]]})
    }
    fn probe(&self) -> Value {
        json!(["-1,234.57"])
    }
    fn chrome(&self, dashboard: &Value, _now: f64, reading: bool) -> Option<Value> {
        Some(json!({
            "statusLead": if reading { "Refreshing" } else { "Updated" },
            "statusStrong": format!("{} accounts", dashboard["accounts"].as_array().map_or(0, Vec::len)),
            "statusMore": "",
        }))
    }
}

impl World {
    fn settle(&self) {
        let mut cx = Context::from_waker(Waker::noop());
        for _ in 0..50 {
            let batch: Vec<_> = self.tasks.borrow_mut().drain(..).collect();
            if batch.is_empty() {
                return;
            }
            let mut pending = Vec::new();
            for mut task in batch {
                if task.as_mut().poll(&mut cx).is_pending() {
                    pending.push(task);
                }
            }
            let mut tasks = self.tasks.borrow_mut();
            for task in pending.into_iter().rev() {
                tasks.push_front(task);
            }
        }
    }
    fn run(&self, ms: f64) {
        let end = self.now.get() + ms;
        loop {
            self.settle();
            let next = {
                let timers = self.timers.borrow();
                timers
                    .iter()
                    .filter(|(_, at, _)| *at <= end)
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(id, at, _)| (*id, *at))
            };
            let Some((id, at)) = next else {
                break;
            };
            self.now.set(at.max(self.now.get()));
            let run = {
                let mut timers = self.timers.borrow_mut();
                let i = timers.iter().position(|(t, _, _)| *t == id).expect("timer");
                timers.remove(i).2
            };
            if let Some(run) = run {
                run();
            }
        }
        self.now.set(end);
        self.settle();
    }
    fn last(&self, key: &str) -> Option<Value> {
        self.emitted
            .borrow()
            .iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, j)| serde_json::from_str(j).unwrap_or(Value::String(j.clone())))
    }
    fn count(&self, prefix: &str) -> usize {
        self.requests
            .borrow()
            .iter()
            .filter(|r| r.path.starts_with(prefix))
            .count()
    }
    fn answer(&self, prefix: &str, reply: Reply) {
        let requests = self.requests.borrow();
        let sent = requests
            .iter()
            .find(|r| r.path.starts_with(prefix) && r.slot.borrow().is_none())
            .expect("a waiting request");
        *sent.slot.borrow_mut() = Some(Some(reply));
        drop(requests);
        self.settle();
    }
    fn route(&self, prefix: &str, reply: Reply) {
        self.routes.borrow_mut().push((prefix.into(), reply));
    }
}

fn ok(body: Value) -> Reply {
    Reply {
        status: 200,
        text: body.to_string(),
        retry_after: None,
    }
}

fn dashboard(ids: &[&str]) -> Value {
    json!({
        "schemaVersion": 1,
        "accounts": ids.iter().map(|id| json!({"id": id, "provider": "codex"})).collect::<Vec<_>>(),
        "settings": {"refreshIntervalSeconds": 60},
    })
}

fn answer(key: &str, as_of: f64, rows: &[&str]) -> Value {
    json!({
        "view": {
            "version": 7, "state": {"prov": "all"}, "rows": rows,
            "usage": {"trend": {"paths": {"totalLine": "M0 0L1 1"}}, "picker": {"label": "All providers"}},
        },
        "head": {"title": "Usage"},
        "facts": {"key": key, "updatedAt": "2026-05-28T20:00:00Z", "asOf": as_of, "readAt": as_of, "rangeFrom": as_of - 7.0 * 86_400_000.0, "activity": {"totals": {}}},
    })
}

fn make() -> (Rc<World>, Analytics) {
    let world = Rc::new(World::default());
    world.now.set(T0);
    world.route("/api/accounts/dashboard", ok(dashboard(&["codex:a"])));
    world.route(
        "/api/accounts/preferences",
        ok(json!({"timeZone": "America/New_York"})),
    );
    world.route("/api/views/analytics", ok(answer("7d", T0, &["codex:a"])));
    let controller = Analytics::new(Box::new(TestHost(world.clone())), "mac");
    (world, controller)
}

#[test]
fn the_first_visit_reads_the_dashboard_then_the_view_and_draws_it() {
    let (w, c) = make();
    c.show();
    w.settle();
    assert_eq!(
        w.last("analytics-loading"),
        Some(json!({"loading": false, "error": ""}))
    );
    let order: Vec<String> = w
        .requests
        .borrow()
        .iter()
        .map(|r| r.path.split('?').next().unwrap_or("").to_string())
        .collect();
    assert_eq!(
        order,
        [
            "/api/accounts/dashboard",
            "/api/accounts/preferences",
            "/api/views/analytics"
        ]
    );
    let view = w.requests.borrow()[2].path.clone();
    assert_eq!(
        view,
        "/api/views/analytics?platform=mac&range=7d&provider=all&account=all"
    );
    let context: Value =
        serde_json::from_str(w.requests.borrow()[2].context.as_deref().unwrap()).unwrap();
    assert_eq!(context["dashboard"]["accounts"][0]["id"], "codex:a");
    assert_eq!(context["page"]["range"], "7d");
    assert_eq!(context["now"], json!(T0 as i64));
    assert_eq!(context["zoneName"], "EDT");
    assert_eq!(w.last("analytics").unwrap()["version"], 7);
    assert_eq!(w.last("analytics-head").unwrap()["read"], "just now");
    assert_eq!(w.last("chrome").unwrap()["statusStrong"], "1 accounts");
    assert_eq!(c.state()["hasPayload"], true);
    w.run(SAVE_EVERY_MS);
    let kept: Value = serde_json::from_str(&w.load_kept()).unwrap();
    assert_eq!(kept["v"], 2);
    assert_eq!(kept["views"]["7d"]["facts"]["key"], "7d");
    assert!(w.storage.borrow().contains_key(SEEN_KEY));
    c.stop();
}

impl World {
    fn load_kept(&self) -> String {
        self.storage
            .borrow()
            .get(ANALYTICS_SAVED_KEY)
            .cloned()
            .unwrap_or_default()
    }
}

fn seeded() -> (Rc<World>, Analytics) {
    let (w, c) = make();
    c.show();
    w.settle();
    c.hide();
    c.stop();
    assert!(!w.load_kept().is_empty());
    let world = Rc::new(World::default());
    world.now.set(T0 + 60_000.0);
    *world.storage.borrow_mut() = w.storage.borrow().clone();
    let controller = Analytics::new(Box::new(TestHost(world.clone())), "mac");
    (world, controller)
}

#[test]
fn api_credits_are_removed_before_the_first_offline_draw_of_a_legacy_view() {
    let (w, c) = make();
    let mut old = answer("7d", T0, &["fixture"]);
    old["view"]["agenda"] = json!({"empty":false,"a":[
        {"kind":"day","i":0,"day":"Today"},
        {"kind":"line","i":1,"provider":"claude","who":"Fixture","what":"API credits expires","now":[{"text":"$42.00"}]}],
        "b":[{"kind":"day","i":2,"day":"Tomorrow"},
        {"kind":"line","i":3,"provider":"claude","who":"Fixture","what":"Balance expires","now":[{"text":"$9.00"}]},
        {"kind":"line","i":4,"provider":"claude","who":"Fixture","what":"Credits expires","now":[{"text":"3 credits"}]}]});
    let saved = json!({"v":2,"platform":"mac","views":{"7d":old},"dashboard":{"schemaVersion":1,"accounts":[
        {"id":"fixture","provider":"claude","label":"Fixture","windows":[
            {"key":"api_credits","kind":"balance","label":"API credits","unit":"USD","remaining":42},
            {"key":"balance","kind":"balance","label":"Balance","unit":"USD","remaining":9},
            {"key":"credits","kind":"balance","label":"Credits","unit":"credits","remaining":3}
        ]}]}}).to_string();
    w.storage
        .borrow_mut()
        .insert(ANALYTICS_SAVED_KEY.into(), saved.clone());
    assert!(c.restore());
    let state = c.0.st.borrow();
    let windows = state.dashboard.as_ref().expect("saved dashboard")["accounts"][0]["windows"]
        .as_array()
        .expect("balances");
    assert_eq!(windows.len(), 2);
    assert_eq!(windows[0]["key"], "balance");
    assert_eq!(windows[1]["key"], "credits");
    drop(state);
    c.render("static");
    let first = w.last("analytics").expect("offline view");
    assert_eq!(first["usage"], old["view"]["usage"]);
    assert_eq!(first["rows"], old["view"]["rows"]);
    let agenda = &first["agenda"];
    let rows = agenda["a"]
        .as_array()
        .unwrap()
        .iter()
        .chain(agenda["b"].as_array().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["day"], "Tomorrow");
    assert_eq!(rows[1]["what"], "Balance expires");
    assert_eq!(rows[2]["what"], "Credits expires");
    assert_eq!(rows[2]["i"], 2);
    assert_eq!(agenda["empty"], false);
    assert_eq!(w.load_kept(), saved);
}

#[test]
fn api_credits_restore_handles_a_missing_dashboard_and_preserves_unrelated_expiries() {
    let (w, c) = make();
    let mut old = answer("7d", T0, &["fixture"]);
    old["view"]["agenda"] = json!({"empty":false,"a":[
        {"kind":"day","i":0,"day":"Today"},
        {"kind":"line","i":1,"what":"API credits expires","now":[{"text":"$42.00"}]},
        {"kind":"line","i":2,"what":"API credits expires","window":"balance","now":[{"text":"$9.00"}]}],"b":[]});
    let saved = json!({"v":2,"platform":"mac","views":{"7d":old}}).to_string();
    w.storage
        .borrow_mut()
        .insert(ANALYTICS_SAVED_KEY.into(), saved);
    assert!(c.restore());
    c.render("static");
    let first = w.last("analytics").expect("offline view");
    let rows = first["agenda"]["a"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1]["window"], "balance");
    assert_eq!(rows[1]["now"][0]["text"], "$9.00");
}

#[test]
fn a_kept_answer_is_drawn_at_once_and_said_to_be_older() {
    let (w, c) = seeded();
    c.show();
    w.settle();
    assert_eq!(w.last("analytics").unwrap()["version"], 7);
    let fresh = w.last("analytics-fresh").unwrap();
    assert_eq!(fresh["updating"], true);
    assert_eq!(fresh["stale"], true);
    assert_eq!(fresh["note"], "Updating · data from 1m ago");
    let other = Analytics::new(Box::new(TestHost(w.clone())), "windows");
    let before = w.emitted.borrow().len();
    other.show();
    w.settle();
    assert!(
        w.emitted.borrow()[before..]
            .iter()
            .all(|(k, _)| k != "analytics")
    );
    c.stop();
    other.stop();
}

#[test]
fn a_superseded_refresh_leaves_the_newer_refreshs_fetching_alone() {
    let (w, c) = seeded();
    c.show();
    w.settle();
    assert_eq!(w.count("/api/accounts/dashboard"), 1);
    assert!(c.act("analytics-refresh", "", None));
    w.settle();
    assert_eq!(w.count("/api/accounts/dashboard"), 2);
    w.answer_nth("/api/accounts/dashboard", 1, ok(dashboard(&["codex:a"])));
    w.answer_nth("/api/accounts/preferences", 1, ok(json!({})));
    assert_eq!(w.count("/api/views/analytics"), 1);
    w.answer_nth("/api/accounts/dashboard", 0, ok(dashboard(&["codex:a"])));
    w.answer_nth("/api/accounts/preferences", 0, ok(json!({})));
    assert_eq!(w.count("/api/views/analytics"), 1);
    w.run(HEAD_EVERY_MS);
    assert_eq!(
        w.last("analytics-fresh").unwrap()["updating"],
        true,
        "Updating stays while the newer read is out"
    );
    w.answer_nth(
        "/api/views/analytics",
        0,
        ok(answer("7d", T0 + 60_000.0, &["codex:a"])),
    );
    assert_eq!(
        w.last("analytics-loading"),
        Some(json!({"loading": false, "error": ""}))
    );
    assert_eq!(c.state()["hasPayload"], true);
    assert_eq!(w.last("analytics-fresh").unwrap()["updating"], false);
    c.stop();
}

#[test]
fn a_stale_view_response_never_ends_a_newer_fetch() {
    let (w, c) = seeded();
    c.show();
    w.settle();
    w.answer_nth("/api/accounts/dashboard", 0, ok(dashboard(&["codex:a"])));
    w.answer_nth("/api/accounts/preferences", 0, ok(json!({})));
    assert_eq!(w.count("/api/views/analytics"), 1);
    assert!(c.act("analytics-donut", "cost", None));
    w.settle();
    assert_eq!(w.count("/api/views/analytics"), 2);
    w.answer_nth(
        "/api/views/analytics",
        0,
        ok(answer("7d", T0 + 60_000.0, &["codex:a"])),
    );
    w.run(HEAD_EVERY_MS);
    assert_eq!(
        w.last("analytics-fresh").unwrap()["updating"],
        true,
        "the newer read is still out"
    );
    w.answer_nth(
        "/api/views/analytics",
        1,
        ok(answer("7d", T0 + 61_000.0, &["codex:a"])),
    );
    assert_eq!(c.state()["hasPayload"], true);
    assert_eq!(w.last("analytics-fresh").unwrap()["updating"], false);
    c.stop();
}

impl World {
    fn answer_nth(&self, prefix: &str, n: usize, reply: Reply) {
        {
            let requests = self.requests.borrow();
            let sent = requests
                .iter()
                .filter(|r| r.path.starts_with(prefix))
                .nth(n)
                .expect("that request was sent");
            *sent.slot.borrow_mut() = Some(Some(reply));
        }
        self.settle();
    }
}

fn waiting() -> (Rc<World>, Analytics) {
    let world = Rc::new(World::default());
    world.now.set(T0);
    let controller = Analytics::new(Box::new(TestHost(world.clone())), "mac");
    (world, controller)
}

#[test]
fn a_fast_return_recomposes_with_the_dashboard_it_just_read() {
    let (w, c) = make();
    c.show();
    w.settle();
    c.hide();
    w.route(
        "/api/accounts/dashboard",
        ok(dashboard(&["codex:a", "codex:b"])),
    );
    w.route(
        "/api/views/analytics",
        ok(answer("7d", T0, &["codex:a", "codex:b"])),
    );
    w.now.set(T0 + 5_000.0);
    let dashboards = w.count("/api/accounts/dashboard");
    let views = w.count("/api/views/analytics");
    c.show();
    w.settle();
    assert_eq!(
        w.count("/api/accounts/dashboard"),
        dashboards + 1,
        "the dashboard is read once"
    );
    assert_eq!(
        w.count("/api/views/analytics"),
        views + 1,
        "and the view composed again with it"
    );
    let context: Value = serde_json::from_str(
        w.requests
            .borrow()
            .last()
            .unwrap()
            .context
            .as_deref()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        context["dashboard"]["accounts"].as_array().unwrap().len(),
        2
    );
    assert_eq!(
        w.last("analytics").unwrap()["rows"],
        json!(["codex:a", "codex:b"])
    );
    c.stop();
}

#[test]
fn a_return_within_the_interval_draws_the_held_answer_without_a_view_read() {
    let (w, c) = make();
    c.show();
    w.settle();
    c.hide();
    w.now.set(T0 + 5_000.0);
    let views = w.count("/api/views/analytics");
    c.show();
    w.settle();
    assert_eq!(w.count("/api/views/analytics"), views);
    c.stop();
}

#[test]
fn the_trend_glides_only_between_same_shaped_answers_and_never_with_reduced_motion() {
    let (w, c) = make();
    let motions = |w: &World| -> Vec<String> {
        w.emitted
            .borrow()
            .iter()
            .filter(|(k, _)| k == "analytics-motion")
            .map(|(_, j)| j.clone())
            .collect()
    };
    c.show();
    w.settle();
    assert_eq!(motions(&w), ["static"], "the first draw");
    let mut at = T0;
    let mut refresh_with = |line: &str| {
        at += 60_000.0;
        let mut next = answer("7d", at, &["codex:a"]);
        next["view"]["usage"]["trend"]["paths"]["totalLine"] = json!(line);
        w.route("/api/views/analytics", ok(next));
        w.run(60_000.0);
    };
    refresh_with("M0 1L1 0");
    assert_eq!(motions(&w), ["static", "morph"]);
    refresh_with("M0 0L1 1L2 2");
    assert_eq!(motions(&w), ["static", "morph", "static"]);
    refresh_with("M0 2L1 1L2 0");
    assert_eq!(motions(&w), ["static", "morph", "static", "morph"]);
    w.reduced.set(true);
    refresh_with("M0 0L1 2L2 1");
    assert_eq!(
        motions(&w),
        ["static", "morph", "static", "morph", "static"],
        "reduced motion never glides"
    );
    c.stop();
}

fn view_read_out() -> (Rc<World>, Analytics) {
    let (w, c) = waiting();
    c.show();
    w.settle();
    w.answer("/api/accounts/dashboard", ok(dashboard(&["codex:a"])));
    w.answer("/api/accounts/preferences", ok(json!({})));
    assert_eq!(w.count("/api/views/analytics"), 1);
    assert!(
        w.storage
            .borrow_mut()
            .remove("aac-session-seen-at")
            .is_some()
    );
    w.now.set(T0 + 5_000.0);
    (w, c)
}

#[test]
fn a_successful_view_read_records_the_session_use_at_its_own_time() {
    assert_eq!(SEEN_KEY, "aac-session-seen-at");
    let (w, c) = view_read_out();
    w.answer("/api/views/analytics", ok(answer("7d", T0, &["codex:a"])));
    assert_eq!(
        w.storage.borrow().get("aac-session-seen-at").cloned(),
        Some("1780000005000".to_string())
    );
    c.stop();
}

#[test]
fn a_refused_view_read_records_no_session_use() {
    for (status, code) in [
        (503, "analytics_unavailable"),
        (401, "auth_required"),
        (500, ""),
    ] {
        let (w, c) = view_read_out();
        w.answer(
            "/api/views/analytics",
            Reply {
                status,
                text: json!({"error": "refused", "code": code}).to_string(),
                retry_after: None,
            },
        );
        assert_eq!(
            w.storage.borrow().get("aac-session-seen-at"),
            None,
            "{status}"
        );
        c.stop();
    }
}

#[test]
fn the_tick_rewords_the_read_age_and_sends_nothing() {
    let (w, c) = make();
    w.route(
        "/api/accounts/dashboard",
        ok(json!({
            "schemaVersion": 1,
            "accounts": [{"id": "codex:a", "provider": "codex"}],
            "settings": {"refreshIntervalSeconds": 600},
        })),
    );
    c.show();
    w.settle();
    assert_eq!(w.last("analytics-head").unwrap()["read"], "just now");
    let sent = w.requests.borrow().len();
    w.run(HEAD_EVERY_MS);
    assert_eq!(w.last("analytics-head").unwrap()["read"], "15s ago");
    w.run(3.0 * HEAD_EVERY_MS);
    assert_eq!(w.last("analytics-head").unwrap()["read"], "1m ago");
    assert_eq!(w.asked(), [false, true]);
    assert_eq!(
        w.requests.borrow().len(),
        sent + 1,
        "the tick sends nothing beside the one quiet read"
    );
    c.stop();
}

#[test]
fn a_401_about_the_session_ends_it_once_and_reads_nothing_more() {
    let (w, c) = waiting();
    w.route(
        "/api/accounts/dashboard",
        Reply {
            status: 401,
            text: json!({"code": "session_revoked"}).to_string(),
            retry_after: None,
        },
    );
    w.route("/api/accounts/preferences", ok(json!({})));
    c.show();
    w.settle();
    assert_eq!(*w.signed_out.borrow(), vec!["revoked".to_string()]);
    assert!(w.aborted.get() >= 1);
    assert_eq!(
        w.count("/api/views/analytics"),
        0,
        "a session that ended sends no view read"
    );
    c.stop();
}

#[test]
fn a_503_with_retry_after_reads_again_then() {
    let (w, c) = waiting();
    w.route("/api/accounts/dashboard", ok(dashboard(&["codex:a"])));
    w.route("/api/accounts/preferences", ok(json!({})));
    w.route(
        "/api/views/analytics",
        Reply {
            status: 503,
            text: json!({"code": "analytics_unavailable", "error": "Starting."}).to_string(),
            retry_after: Some("3".into()),
        },
    );
    c.show();
    w.settle();
    assert_eq!(
        w.last("analytics-loading"),
        Some(json!({"loading": false, "error": "Starting."}))
    );
    assert_eq!(w.count("/api/views/analytics"), 1);
    w.route(
        "/api/views/analytics",
        ok(answer("7d", T0 + 3000.0, &["codex:a"])),
    );
    w.run(2_900.0);
    assert_eq!(w.count("/api/views/analytics"), 1);
    w.run(200.0);
    assert_eq!(w.count("/api/views/analytics"), 2);
    assert_eq!(c.state()["hasPayload"], true);
    c.stop();
}

#[test]
fn offline_keeps_the_numbers_and_the_strip_says_so() {
    let (w, c) = make();
    c.show();
    w.settle();
    let world = w.clone();
    world.routes.borrow_mut().clear();
    c.act("analytics-range", "30d", None);
    w.settle();
    let n = w.requests.borrow().len();
    *w.requests.borrow()[n - 1].slot.borrow_mut() = Some(None);
    w.settle();
    let fresh = w.last("analytics-fresh").unwrap();
    assert_eq!(fresh["note"], "Offline · data from a moment ago");
    assert_eq!(
        w.last("analytics-loading"),
        Some(json!({"loading": false, "error": ""}))
    );
    c.stop();
}

#[test]
fn a_stopped_controller_sends_nothing_and_takes_no_action() {
    let (w, c) = make();
    c.show();
    w.settle();
    c.stop();
    let sent = w.requests.borrow().len();
    let emitted = w.emitted.borrow().len();
    assert!(!c.act("analytics-range", "30d", None));
    w.run(120_000.0);
    assert_eq!(w.requests.borrow().len(), sent);
    assert_eq!(w.emitted.borrow().len(), emitted);
    assert!(w.timers.borrow().is_empty());
}

#[test]
fn layout_reports_compose_once_for_the_boxes_and_the_state_says_so() {
    let (w, c) = make();
    c.show();
    w.settle();
    let views = w.count("/api/views/analytics");
    assert!(c.act("analytics-layout", "trend,800,240", None));
    assert!(c.act("analytics-layout", "trend,820,240", None));
    w.run(LAYOUT_SETTLE_MS);
    assert_eq!(w.count("/api/views/analytics"), views + 1);
    let state = c.state();
    assert_eq!(state["sizes"], state["composedSizes"]);
    assert_eq!(state["sizes"]["trend"], json!({"w": 820, "h": 240}));
    c.stop();
}

#[test]
fn a_refresh_tells_its_caller_when_it_has_finished() {
    let (w, c) = make();
    c.show();
    w.settle();
    let done = Rc::new(Cell::new(false));
    let flag = done.clone();
    assert!(c.act(
        "analytics-refresh",
        "",
        Some(Box::new(move || flag.set(true)))
    ));
    w.settle();
    assert!(done.get());
    assert!(
        w.requests
            .borrow()
            .iter()
            .any(|r| r.path == "/api/accounts/dashboard?platform=mac&refresh=true")
    );
    assert!(
        w.requests.borrow().iter().any(
            |r| r.path.ends_with("&refresh=true") && r.path.starts_with("/api/views/analytics")
        )
    );
    c.stop();
}

#[test]
fn a_dashboard_change_while_away_recomposes_on_return() {
    let (w, c) = make();
    c.show();
    w.settle();
    c.hide();
    w.route("/api/accounts/dashboard", ok(dashboard(&["codex:b"])));
    c.dashboard_changed();
    c.dashboard_changed();
    w.run(SIDE_SETTLE_MS);
    let views = w.count("/api/views/analytics");
    w.now.set(T0 + 1000.0);
    c.show();
    w.settle();
    assert_eq!(w.count("/api/views/analytics"), views + 1);
    c.stop();
}

#[test]
fn polls_while_the_server_is_still_reading() {
    let (w, c) = waiting();
    w.route("/api/accounts/dashboard", ok(dashboard(&["codex:a"])));
    w.route("/api/accounts/preferences", ok(json!({})));
    let mut busy = answer("7d", T0, &["codex:a"]);
    busy["facts"]["activity"] = json!({"status": "loading"});
    w.route("/api/views/analytics", ok(busy));
    c.show();
    w.settle();
    assert_eq!(w.count("/api/views/analytics"), 1);
    w.run(2_000.0);
    assert_eq!(
        w.count("/api/views/analytics"),
        2,
        "the first 10 s read again every 2 s"
    );
    w.route(
        "/api/views/analytics",
        ok(answer("7d", T0 + 2000.0, &["codex:a"])),
    );
    w.run(2_000.0);
    let n = w.count("/api/views/analytics");
    w.run(20_000.0);
    assert_eq!(w.asked()[n..], [true], "settled: the quiet read, no poll");
    c.stop();
}

#[test]
fn each_read_waits_for_its_answer() {
    let (w, c) = waiting();
    c.show();
    w.settle();
    w.answer("/api/accounts/dashboard", ok(dashboard(&["codex:a"])));
    w.answer("/api/accounts/preferences", ok(json!({})));
    assert_eq!(w.count("/api/views/analytics"), 1);
    c.stop();
}

fn reads(w: &World) -> (usize, usize) {
    (
        w.count("/api/accounts/dashboard"),
        w.count("/api/accounts/preferences"),
    )
}

#[test]
fn the_first_dashboard_view_after_analytics_is_the_baseline_and_reads_nothing() {
    let (w, c) = make();
    c.show();
    w.settle();
    c.hide();
    let before = reads(&w);
    let mut last = None;
    let first = r#"{"sections":[{"id":"codex","cards":[{"id":"codex:a","line":"1m ago"}]}]}"#;
    let ticked = r#"{"sections":[{"id":"codex","cards":[{"id":"codex:a","line":"2m ago"}]}]}"#;
    let hidden = r#"{"sections":[{"id":"codex","cards":[]}]}"#;
    crate::analytics::feed::follow_dashboard(&mut last, first, Some(&c));
    w.run(SIDE_SETTLE_MS * 2.0);
    assert_eq!(reads(&w), before, "the first Home view reads nothing");
    crate::analytics::feed::follow_dashboard(&mut last, ticked, Some(&c));
    w.run(SIDE_SETTLE_MS * 2.0);
    assert_eq!(reads(&w), before, "a view that only ticked reads nothing");
    crate::analytics::feed::follow_dashboard(&mut last, hidden, Some(&c));
    w.run(SIDE_SETTLE_MS * 2.0);
    assert_eq!(
        reads(&w),
        (before.0 + 1, before.1 + 1),
        "a hidden account reads the dashboard once"
    );
    c.stop();
}

#[test]
fn a_return_before_the_side_read_reads_the_dashboard_once() {
    let (w, c) = make();
    c.show();
    w.settle();
    c.hide();
    w.run(1_000.0);
    w.route("/api/accounts/dashboard", ok(dashboard(&["codex:b"])));
    c.dashboard_changed();
    w.run(SIDE_SETTLE_MS / 2.0);
    let before = reads(&w);
    c.show();
    w.run(SIDE_SETTLE_MS * 2.0);
    assert_eq!(
        reads(&w),
        (before.0 + 1, before.1 + 1),
        "the return reads the dashboard and preferences once"
    );
    c.stop();
}

fn last_view_context(w: &World) -> Value {
    let requests = w.requests.borrow();
    let sent = requests
        .iter()
        .rev()
        .find(|r| r.path.starts_with("/api/views/analytics"))
        .expect("a view request");
    serde_json::from_str(sent.context.as_deref().expect("a context")).expect("json")
}

#[test]
fn an_empty_home_placeholder_does_not_set_the_baseline() {
    let (w, c) = make();
    c.show();
    w.settle();
    c.hide();
    let before = reads(&w);
    let mut last = None;
    let first = r#"{"sections":[{"id":"codex","cards":[{"id":"codex:a"}]}]}"#;
    let hidden = r#"{"sections":[{"id":"codex","cards":[]}]}"#;
    crate::analytics::feed::follow_dashboard(&mut last, "", Some(&c));
    crate::analytics::feed::follow_dashboard(&mut last, first, Some(&c));
    w.run(SIDE_SETTLE_MS * 2.0);
    assert_eq!(
        reads(&w),
        before,
        "the placeholder then the first real view read nothing"
    );
    crate::analytics::feed::follow_dashboard(&mut last, hidden, Some(&c));
    w.run(SIDE_SETTLE_MS * 2.0);
    assert_eq!(reads(&w), (before.0 + 1, before.1 + 1));
    c.stop();
}

#[test]
fn a_zone_saved_elsewhere_recomposes_on_return_with_the_new_zone() {
    let (w, c) = make();
    c.show();
    w.settle();
    assert_eq!(last_view_context(&w)["zone"]["zone"], "America/New_York");
    c.hide();
    w.route(
        "/api/accounts/preferences",
        ok(json!({"timeZone": "Europe/Paris"})),
    );
    let mut last = None;
    crate::analytics::feed::follow_dashboard(
        &mut last,
        r#"{"sections":[{"id":"codex","cards":[{"id":"codex:a"}]}]}"#,
        Some(&c),
    );
    w.run(1_000.0);
    let views = w.count("/api/views/analytics");
    c.show();
    w.settle();
    assert_eq!(
        w.count("/api/views/analytics"),
        views + 1,
        "the return composes again"
    );
    assert_eq!(last_view_context(&w)["zone"]["zone"], "Europe/Paris");
    c.stop();
}

#[test]
fn a_same_id_sign_out_recomposes_on_return_without_the_old_quota() {
    let (w, c) = make();
    let signed_in = json!({
        "schemaVersion": 1,
        "accounts": [{"id": "codex:a", "provider": "codex", "status": "ok", "windows": [{"key": "5h", "usedPercent": 30}]}],
        "settings": {"refreshIntervalSeconds": 60},
    });
    w.route("/api/accounts/dashboard", ok(signed_in));
    w.route(
        "/api/views/analytics",
        ok(answer("7d", T0, &["codex:a 30%"])),
    );
    c.show();
    w.settle();
    assert!(
        w.last("analytics")
            .expect("a drawn view")
            .to_string()
            .contains("30%")
    );
    c.hide();
    let signed_out = json!({
        "schemaVersion": 1,
        "accounts": [{"id": "codex:a", "provider": "codex", "status": "needs_sign_in", "windows": []}],
        "settings": {"refreshIntervalSeconds": 60},
    });
    w.route("/api/accounts/dashboard", ok(signed_out));
    w.route(
        "/api/views/analytics",
        ok(answer("7d", T0 + 1_000.0, &["codex:a"])),
    );
    let mut last = None;
    crate::analytics::feed::follow_dashboard(
        &mut last,
        r#"{"sections":[{"id":"codex","cards":[{"id":"codex:a"}]}]}"#,
        Some(&c),
    );
    w.run(1_000.0);
    let views = w.count("/api/views/analytics");
    c.show();
    w.settle();
    assert_eq!(
        w.count("/api/views/analytics"),
        views + 1,
        "the return composes again"
    );
    assert_eq!(
        last_view_context(&w)["dashboard"]["accounts"][0]["status"],
        "needs_sign_in"
    );
    let drawn = w.last("analytics").expect("a drawn view").to_string();
    assert!(!drawn.contains("30%"), "the old quota is gone: {drawn}");
    c.stop();
}

fn zai(plan: &str, used: f64) -> Value {
    json!({
        "schemaVersion": 1,
        "accounts": [{"id": "zai:one", "provider": "zai", "status": "ok", "plan": plan,
            "windows": [{"key": "tokens-5h", "usedPercent": used}, {"key": "mcp-month", "usedPercent": 1}]}],
        "settings": {"refreshIntervalSeconds": 60},
    })
}

fn return_after(w: &World, c: &Analytics, next: Value) -> usize {
    c.hide();
    w.route("/api/accounts/dashboard", ok(next));
    let mut last = None;
    crate::analytics::feed::follow_dashboard(
        &mut last,
        r#"{"sections":[{"id":"zai","cards":[{"id":"zai:one"}]}]}"#,
        Some(c),
    );
    w.run(1_000.0);
    let views = w.count("/api/views/analytics");
    c.show();
    w.settle();
    w.count("/api/views/analytics") - views
}

#[test]
fn a_same_id_plan_change_with_the_same_windows_recomposes_on_return() {
    let (w, c) = make();
    w.route("/api/accounts/dashboard", ok(zai("pro", 30.0)));
    c.show();
    w.settle();
    assert_eq!(return_after(&w, &c, zai("max", 30.0)), 1);
    assert_eq!(
        last_view_context(&w)["dashboard"]["accounts"][0]["plan"],
        "max"
    );
    c.stop();
}

#[test]
fn a_reading_change_alone_redraws_the_held_answer_on_return() {
    let (w, c) = make();
    w.route("/api/accounts/dashboard", ok(zai("pro", 30.0)));
    c.show();
    w.settle();
    assert_eq!(return_after(&w, &c, zai("pro", 45.0)), 0);
    c.stop();
}

#[test]
fn optional_geometry_never_evicts_a_saveable_ordinary_range() {
    let (w, c) = make();
    let mut previous = answer("30d", T0, &["codex:a"]);
    previous["view"]["spatial"] = json!({"version": 1, "exhibits": [], "snapshot": "yesterday"});
    w.storage.borrow_mut().insert(
        ANALYTICS_SAVED_KEY.into(),
        json!({"v": 2, "platform": "mac", "views": {"30d": previous}}).to_string(),
    );
    let mut current = answer("7d", T0, &["codex:a"]);
    current["view"]["spatial"] = json!({
        "version": 1, "snapshot": "now",
        "exhibits": [{"label": "x".repeat(SAVED_MAX_CHARS)}]
    });
    c.0.st.borrow_mut().answer = Some(current);
    c.save(true);
    let record: Value = serde_json::from_str(&w.load_kept()).unwrap();
    for key in ["7d", "30d"] {
        assert!(valid_kept(&record["views"][key]));
        assert!(record["views"][key]["view"].get("spatial").is_none());
    }
    assert!(c.0.st.borrow().answer.as_ref().unwrap()["view"]["spatial"].is_object());
}

#[test]
fn restoring_optional_exhibits_never_decides_whether_the_page_can_load() {
    for (spatial, accepted) in [
        (json!(null), false),
        (json!("bad"), false),
        (
            json!({"version": 9, "snapshot": "b", "exhibits": []}),
            false,
        ),
        (json!({"version": 1, "snapshot": "a", "exhibits": []}), true),
    ] {
        let (w, c) = make();
        let mut kept = answer("7d", T0, &["codex:a"]);
        kept["view"]["spatial"] = spatial.clone();
        kept["view"]["agenda"] = json!({"empty":false, "a":[
            {"kind":"day","i":0,"day":"Today"},
            {"kind":"line","i":1,"what":"API credits expires","now":[{"text":"$42.00"}]},
            {"kind":"line","i":2,"what":"API credits expires","window":"balance","now":[{"text":"$9.00"}]}
        ], "b":[]});
        w.storage.borrow_mut().insert(
            ANALYTICS_SAVED_KEY.into(),
            json!({"v": 2, "platform": "mac", "views": {"7d": kept}}).to_string(),
        );
        assert!(c.restore());
        let st = c.0.st.borrow();
        let view = &st.answer.as_ref().unwrap()["view"];
        assert_eq!(view["version"], 7);
        assert_eq!(view.get("spatial"), accepted.then_some(&spatial));
        let rows = view["agenda"]["a"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1]["window"], "balance");
        assert_eq!(rows[1]["i"], 1);
    }
}

#[test]
fn a_save_keeps_the_current_scene_when_trimming_the_older_one_is_enough() {
    for field in ["spatial", "ordinary"] {
        let (w, c) = make();
        let mut previous = answer("30d", T0, &["codex:a"]);
        previous["view"][field] = json!({
            "version": 1, "snapshot": "a".repeat(64), "exhibits": ["x".repeat(SAVED_MAX_CHARS)]
        });
        w.storage.borrow_mut().insert(
            ANALYTICS_SAVED_KEY.into(),
            json!({"v": 2, "platform": "mac", "views": {"30d": previous}}).to_string(),
        );
        let mut current = answer("7d", T0, &["codex:a"]);
        let scene = json!({"version": 1, "snapshot": "f".repeat(64), "exhibits": []});
        current["view"]["spatial"] = scene.clone();
        c.0.st.borrow_mut().answer = Some(current);
        c.save(true);
        let record: Value = serde_json::from_str(&w.load_kept()).unwrap();
        assert_eq!(record["views"]["7d"]["view"]["spatial"], scene);
        assert_eq!(record["views"].get("30d").is_some(), field == "spatial");
        if field == "spatial" {
            assert!(record["views"]["30d"]["view"].get("spatial").is_none());
            assert_eq!(record["views"]["30d"]["view"]["version"], 7);
        }
    }
}

const VIEW: &str = "/api/views/analytics";

fn scene_answer(key: &str, as_of: f64, snapshot: &str) -> Value {
    let mut answer = answer(key, as_of, &["codex:a"]);
    answer["view"]["spatial"] = json!({"version": 1, "snapshot": snapshot, "exhibits": []});
    answer
}

fn for_codex(mut answer: Value) -> Value {
    answer["view"]["state"]["prov"] = json!("codex");
    answer["view"]["usage"]["picker"]["label"] = json!("Codex");
    answer
}

impl World {
    fn note(&self) -> Value {
        self.last("analytics-fresh").unwrap()["note"].clone()
    }
    fn kept_scene(&self) -> Value {
        let kept: Value = serde_json::from_str(&self.load_kept()).unwrap();
        let entry = &kept["views"]["7d"];
        scene_copy(entry).unwrap_or_default()["view"]["spatial"]["snapshot"].clone()
    }
    fn asked(&self) -> Vec<bool> {
        self.requests
            .borrow()
            .iter()
            .filter(|r| r.path.starts_with(VIEW))
            .map(|r| r.scene)
            .collect()
    }
    fn snapshot(&self) -> Value {
        self.last("analytics").unwrap()["spatial"]["snapshot"].clone()
    }
    fn drawn(&self) -> Option<Value> {
        self.last("analytics-scene")
    }
    fn offline(&self) {
        self.routes.borrow_mut().clear();
        for path in ["/api/accounts/dashboard", "/api/accounts/preferences", VIEW] {
            self.refusals.borrow_mut().push(path.into());
        }
    }
}

fn on_the_page() -> (Rc<World>, Analytics) {
    let (w, c) = make();
    c.show();
    w.settle();
    w.routes.borrow_mut().retain(|(path, _)| path != VIEW);
    assert_eq!(
        w.asked(),
        [false],
        "the page alone asks for no scene numbers"
    );
    (w, c)
}

#[test]
fn only_an_open_scene_asks_for_its_numbers() {
    let (w, c) = on_the_page();
    c.scene(true);
    w.settle();
    assert_eq!(w.asked(), [false, true], "the tap asks at once");
    assert_eq!(w.drawn(), Some(json!(false)), "and waits for the answer");
    w.answer_nth(VIEW, 1, ok(scene_answer("7d", T0, "tap")));
    assert_eq!(w.snapshot(), "tap");
    assert_eq!(w.drawn(), Some(json!(true)));
    assert!(c.act("analytics-split", "true", None));
    w.settle();
    w.answer_nth(VIEW, 2, ok(scene_answer("7d", T0, "filter")));
    assert_eq!(w.snapshot(), "filter", "a filter keeps the scene's numbers");
    w.run(60_000.0);
    w.answer_nth(VIEW, 3, ok(scene_answer("7d", T0 + 60_000.0, "interval")));
    assert_eq!(w.snapshot(), "interval", "so does the next refresh");
    c.scene(false);
    w.run(60_000.0);
    w.answer_nth(VIEW, 4, ok(answer("7d", T0 + 120_000.0, &["codex:a"])));
    assert_eq!(w.asked(), [false, true, true, true, false]);
    assert_eq!(w.snapshot(), Value::Null, "a closed scene asks for nothing");
    c.stop();
}

#[test]
fn a_scene_opened_again_before_the_next_refresh_draws_at_once() {
    let (w, c) = on_the_page();
    c.scene(true);
    w.settle();
    w.answer_nth(VIEW, 1, ok(scene_answer("7d", T0, "tap")));
    c.scene(false);
    assert_eq!(w.drawn(), Some(json!(false)));
    c.scene(true);
    assert_eq!(w.drawn(), Some(json!(true)));
    assert_eq!(w.asked().len(), 2);
    c.stop();
}

#[test]
fn a_scene_opened_during_a_refresh_neither_cancels_it_nor_loses_its_numbers() {
    let (w, c) = on_the_page();
    let done = Rc::new(Cell::new(false));
    let told = done.clone();
    c.act(
        "analytics-refresh",
        "",
        Some(Box::new(move || told.set(true))),
    );
    w.settle();
    assert_eq!(w.asked(), [false, false], "the refresh is out");
    c.scene(true);
    w.settle();
    w.answer_nth(VIEW, 2, ok(scene_answer("7d", T0, "tap")));
    assert_eq!(w.drawn(), Some(json!(true)));
    assert_eq!(
        w.snapshot(),
        "tap",
        "the scene does not wait for the refresh"
    );
    assert!(!done.get());
    w.answer_nth(VIEW, 1, ok(answer("7d", T0 + 1_000.0, &["codex:a"])));
    assert_eq!(
        w.snapshot(),
        "tap",
        "an answer without numbers is not drawn"
    );
    assert_eq!(w.asked(), [false, false, true, true]);
    w.answer_nth(VIEW, 3, ok(scene_answer("7d", T0 + 1_000.0, "refreshed")));
    assert_eq!(w.snapshot(), "refreshed");
    assert!(done.get());
    c.stop();
}

#[test]
fn a_server_without_scene_numbers_is_asked_once_per_read_and_still_answers() {
    let (w, c) = on_the_page();
    c.scene(true);
    w.settle();
    w.answer_nth(VIEW, 1, ok(answer("7d", T0, &["older"])));
    w.settle();
    assert_eq!(w.drawn(), Some(json!(true)));
    assert_eq!(w.last("analytics").unwrap()["rows"], json!(["older"]));
    assert_eq!(w.asked(), [false, true]);
    c.stop();
}

#[test]
fn a_filter_changed_while_the_scene_waits_is_the_one_it_opens_with() {
    let (w, c) = on_the_page();
    c.scene(true);
    w.settle();
    assert!(c.act("analytics-split", "true", None));
    w.settle();
    w.answer_nth(VIEW, 1, ok(scene_answer("7d", T0, "before the filter")));
    assert_eq!(w.drawn(), Some(json!(false)));
    w.answer_nth(VIEW, 2, ok(scene_answer("7d", T0, "after the filter")));
    assert_eq!(w.drawn(), Some(json!(true)));
    assert_eq!(w.snapshot(), "after the filter");
    assert_eq!(w.asked(), [false, true, true], "one read for each choice");
    c.stop();
}

#[test]
fn a_scene_opened_again_shows_and_keeps_the_newest_opening() {
    for order in [["older", "newer"], ["newer", "older"]] {
        let (w, c) = on_the_page();
        c.scene(true);
        w.settle();
        c.scene(false);
        c.act("analytics-refresh", "", None);
        w.settle();
        c.scene(true);
        w.settle();
        assert_eq!(w.asked(), [false, true, false, true]);
        for name in order {
            let n = if name == "older" { 1 } else { 3 };
            w.answer_nth(VIEW, n, ok(scene_answer("7d", T0 + n as f64, name)));
        }
        assert_eq!(w.snapshot(), "newer", "{order:?}");
        w.run(SAVE_EVERY_MS);
        assert_eq!(w.kept_scene(), "newer", "{order:?}");
        w.answer_nth(VIEW, 2, ok(answer("7d", T0 + 2.0, &["pressed"])));
        assert_eq!(w.snapshot(), "newer", "{order:?}");
        w.answer_nth(VIEW, 4, ok(scene_answer("7d", T0 + 4.0, "pressed")));
        assert_eq!(w.snapshot(), "pressed", "the pressed refresh still counts");
        c.stop();
    }
}

#[test]
fn a_pressed_refresh_that_a_filter_overtook_still_brings_its_readings() {
    let (w, c) = on_the_page();
    c.act("analytics-refresh", "", None);
    w.settle();
    assert!(c.act("analytics-split", "true", None));
    w.settle();
    w.answer_nth(VIEW, 2, ok(answer("7d", T0, &["filter"])));
    assert_eq!(w.last("analytics").unwrap()["rows"], json!(["filter"]));
    w.answer_nth(VIEW, 1, ok(answer("7d", T0, &["before the filter"])));
    assert_eq!(w.last("analytics").unwrap()["rows"], json!(["filter"]));
    w.answer_nth(VIEW, 3, ok(answer("7d", T0, &["pressed"])));
    assert_eq!(w.last("analytics").unwrap()["rows"], json!(["pressed"]));
    assert_eq!(w.asked(), [false; 4]);
    c.stop();
}

#[test]
fn a_range_chosen_back_while_another_is_read_stays() {
    for back in [true, false] {
        let (w, c) = on_the_page();
        c.act("analytics-range", "30d", None);
        w.settle();
        if back {
            c.act("analytics-range", "7d", None);
            w.settle();
        }
        w.answer_nth(VIEW, 1, ok(answer("30d", T0, &["month"])));
        if back {
            w.answer_nth(VIEW, 2, ok(answer("7d", T0, &["week"])));
        }
        let rows = if back { "week" } else { "month" };
        assert_eq!(w.last("analytics").unwrap()["rows"], json!([rows]));
        assert_eq!(w.asked().len(), if back { 3 } else { 2 });
        c.stop();
    }
}

#[test]
fn a_scene_opened_while_the_page_still_reads_its_accounts_shares_that_read() {
    let (w, c) = seeded();
    c.show();
    w.settle();
    c.scene(true);
    c.scene(false);
    c.scene(true);
    w.settle();
    w.answer_nth("/api/accounts/dashboard", 0, ok(dashboard(&["codex:a"])));
    w.answer_nth("/api/accounts/preferences", 0, ok(json!({})));
    assert_eq!(w.count("/api/accounts/dashboard"), 1);
    assert_eq!(w.asked(), [true]);
    w.answer_nth(VIEW, 0, ok(scene_answer("7d", w.now.get(), "shared")));
    assert_eq!(w.snapshot(), "shared");
    c.stop();
}

#[test]
fn a_poll_leaves_an_opening_that_is_still_out_its_answer() {
    let (w, c) = make();
    let mut busy = answer("7d", T0, &["codex:a"]);
    busy["facts"]["activity"] = json!({"status": "loading"});
    w.route(VIEW, ok(busy));
    c.show();
    w.settle();
    w.routes.borrow_mut().retain(|(path, _)| path != VIEW);
    c.scene(true);
    w.run(4_000.0);
    assert_eq!(w.asked(), [false, true]);
    w.answer_nth(VIEW, 1, ok(scene_answer("7d", w.now.get(), "slow")));
    assert_eq!(w.snapshot(), "slow");
    c.stop();
}

fn saved_scene_then_a_plain_answer() -> (Rc<World>, Analytics) {
    let (w, c) = on_the_page();
    c.scene(true);
    w.settle();
    w.answer_nth(VIEW, 1, ok(scene_answer("7d", T0, "kept")));
    c.scene(false);
    w.run(60_000.0);
    w.answer_nth(VIEW, 2, ok(answer("7d", T0 + 60_000.0, &["later"])));
    w.run(SAVE_EVERY_MS);
    let kept: Value = serde_json::from_str(&w.load_kept()).unwrap();
    assert_eq!(kept["views"]["7d"]["view"]["rows"], json!(["later"]));
    assert!(kept["views"]["7d"]["view"].get("spatial").is_none());
    (w, c)
}

#[test]
fn a_scene_opened_offline_draws_its_last_numbers_and_gives_the_page_back() {
    let (w, c) = saved_scene_then_a_plain_answer();
    w.offline();
    c.scene(true);
    w.settle();
    assert_eq!(w.drawn(), Some(json!(true)));
    assert_eq!(w.snapshot(), "kept");
    let fresh = w.last("analytics-fresh").unwrap();
    assert_eq!(fresh["stale"], true, "{fresh}");
    assert!(
        fresh["note"].as_str().unwrap().contains("1m ago"),
        "{fresh}"
    );
    c.scene(false);
    assert_eq!(w.last("analytics").unwrap()["rows"], json!(["later"]));
    c.stop();
}

#[test]
fn a_scene_drawn_from_another_selection_says_which_one_it_is() {
    for (offline, page, note) in [
        (
            true,
            "codex",
            "Offline · data for All providers from 1m ago",
        ),
        (
            false,
            "codex",
            "Updating · data for All providers from 1m ago",
        ),
        (true, "all", "Offline · data from 1m ago"),
        (false, "all", "Updating · data from 1m ago"),
    ] {
        let (w, c) = saved_scene_then_a_plain_answer();
        w.saves_data.set(true);
        let on_page = |rows: &str| {
            let plain = answer("7d", w.now.get(), &[rows]);
            if page == "codex" {
                for_codex(plain)
            } else {
                plain
            }
        };
        c.act("analytics-provider", page, None);
        c.act("analytics-split", "true", None);
        w.settle();
        w.answer_nth(VIEW, w.asked().len() - 1, ok(on_page("page")));
        assert_eq!(w.note(), "", "{page}");
        if offline {
            w.offline();
        }
        c.scene(true);
        w.run(SCENE_WAIT_MS);
        assert_eq!(w.drawn(), Some(json!(true)));
        assert_eq!(w.snapshot(), "kept", "the saved charts stay");
        assert_eq!(w.note(), note);
        if !offline {
            let mut own = on_page("scene");
            own["view"]["spatial"] = json!({"version": 1, "snapshot": "own", "exhibits": []});
            w.answer_nth(VIEW, w.asked().len() - 1, ok(own));
            assert_eq!(w.snapshot(), "own");
            assert_eq!(w.note(), "");
        }
        c.scene(false);
        let rows = if offline { "page" } else { "scene" };
        assert_eq!(w.last("analytics").unwrap()["rows"], json!([rows]));
        assert!(!w.note().as_str().unwrap().contains("All providers"));
        c.stop();
    }
}

#[test]
fn a_page_loaded_offline_draws_the_saved_scene_without_waiting_for_the_network() {
    let (w, c) = saved_scene_then_a_plain_answer();
    c.stop();
    let world = Rc::new(World::default());
    world.now.set(w.now.get());
    *world.storage.borrow_mut() = w.storage.borrow().clone();
    let c = Analytics::new(Box::new(TestHost(world.clone())), "mac");
    c.show();
    world.settle();
    assert_eq!(world.last("analytics").unwrap()["rows"], json!(["later"]));
    c.scene(true);
    assert_eq!(world.drawn(), Some(json!(true)));
    assert_eq!(world.snapshot(), "kept");
    c.scene(false);
    assert_eq!(world.last("analytics").unwrap()["rows"], json!(["later"]));
    c.stop();
}

#[test]
fn a_scene_opened_before_its_page_starts_draws_the_same_kept_numbers() {
    let (before, c) = saved_scene_then_a_plain_answer();
    c.stop();
    for scene_first in [true, false] {
        let w = Rc::new(World::default());
        w.now.set(before.now.get());
        *w.storage.borrow_mut() = before.storage.borrow().clone();
        w.offline();
        let c = Analytics::new(Box::new(TestHost(w.clone())), "mac");
        if scene_first {
            c.scene(true);
            c.show();
        } else {
            c.show();
            c.scene(true);
        }
        w.settle();
        assert_eq!(w.drawn(), Some(json!(true)), "scene first: {scene_first}");
        assert_eq!(w.snapshot(), "kept", "scene first: {scene_first}");
        c.scene(false);
        assert_eq!(w.last("analytics").unwrap()["rows"], json!(["later"]));
        c.stop();
    }
}

#[test]
fn a_silent_network_does_not_keep_a_scene_waiting() {
    let (w, c) = saved_scene_then_a_plain_answer();
    c.scene(true);
    w.run(SCENE_WAIT_MS - 1.0);
    assert_eq!(w.drawn(), Some(json!(false)));
    w.run(1.0);
    assert_eq!(w.drawn(), Some(json!(true)));
    assert_eq!(w.snapshot(), "kept");
    assert_eq!(w.asked(), [false, true, false, true]);
    w.answer_nth(VIEW, 3, ok(scene_answer("7d", w.now.get(), "late")));
    assert_eq!(w.snapshot(), "late", "a late answer is still drawn");
    c.scene(false);
    assert_eq!(w.snapshot(), "late", "and stays until the next refresh");
    c.stop();
}

fn reopened_offline(before: &World) -> (Rc<World>, Analytics) {
    let world = Rc::new(World::default());
    world.now.set(before.now.get());
    *world.storage.borrow_mut() = before.storage.borrow().clone();
    let controller = Analytics::new(Box::new(TestHost(world.clone())), "mac");
    world.offline();
    controller.show();
    world.settle();
    (world, controller)
}

#[test]
fn a_page_that_never_opened_a_scene_still_draws_its_charts_offline() {
    let (w, c) = on_the_page();
    w.run(SCENE_QUIET_MS - 1.0);
    assert_eq!(w.asked(), [false], "nothing beside the page's own read");
    w.run(1.0);
    assert_eq!(w.asked(), [false, true], "one read once the page is quiet");
    w.answer_nth(VIEW, 1, ok(scene_answer("7d", w.now.get(), "quiet")));
    c.stop();
    let (w, c) = reopened_offline(&w);
    c.scene(true);
    assert_eq!(w.drawn(), Some(json!(true)));
    assert_eq!(w.snapshot(), "quiet");
    c.stop();
}

#[test]
fn a_first_scene_opened_during_the_quiet_read_takes_its_answer() {
    let (w, c) = on_the_page();
    w.run(SCENE_QUIET_MS);
    c.scene(true);
    w.settle();
    assert_eq!(w.drawn(), Some(json!(false)));
    assert_eq!(w.asked(), [false, true], "the read already out serves it");
    w.answer_nth(VIEW, 1, ok(scene_answer("7d", w.now.get(), "quiet")));
    assert_eq!(w.drawn(), Some(json!(true)));
    assert_eq!(w.snapshot(), "quiet");
    w.run(SAVE_EVERY_MS);
    assert_eq!(w.kept_scene(), "quiet");
    c.scene(false);
    c.scene(true);
    assert_eq!(w.drawn(), Some(json!(true)));
    assert_eq!(w.asked(), [false, true]);
    c.stop();
}

#[test]
fn a_failed_quiet_read_says_nothing() {
    let (w, c) = on_the_page();
    w.run(SCENE_QUIET_MS);
    let refused = Reply {
        status: 500,
        text: json!({"error": "Busy."}).to_string(),
        retry_after: None,
    };
    w.answer_nth(VIEW, 1, refused);
    assert_eq!(w.last("analytics-fresh").unwrap()["shown"], false);
    assert_eq!(
        w.last("analytics-loading"),
        Some(json!({"loading": false, "error": ""}))
    );
    assert_eq!(w.last("analytics").unwrap()["rows"], json!(["codex:a"]));
    c.stop();
}

#[test]
fn the_data_saver_stops_the_quiet_read_and_no_opening() {
    let (w, c) = on_the_page();
    w.saves_data.set(true);
    w.run(SCENE_QUIET_MS);
    assert_eq!(w.asked(), [false]);
    c.scene(true);
    w.settle();
    assert_eq!(w.asked(), [false, true]);
    w.answer_nth(VIEW, 1, ok(scene_answer("7d", w.now.get(), "tap")));
    assert_eq!(w.drawn(), Some(json!(true)));
    c.stop();
}

#[test]
fn a_later_visit_reads_for_offline_only_what_it_does_not_keep() {
    for (away, page, read_again) in [
        (1_000.0, "all", false),
        (SCENE_RECENT_MS / 2.0, "all", false),
        (SCENE_RECENT_MS + 1_000.0, "all", true),
        (1_000.0, "codex", true),
    ] {
        let (w, c) = on_the_page();
        w.run(SCENE_QUIET_MS);
        w.answer_nth(VIEW, 1, ok(scene_answer("7d", w.now.get(), "first visit")));
        c.stop();
        let (later, c) = make();
        later.now.set(w.now.get() + away);
        *later.storage.borrow_mut() = w.storage.borrow().clone();
        let plain = answer("7d", later.now.get(), &["later visit"]);
        let plain = if page == "codex" {
            for_codex(plain)
        } else {
            plain
        };
        later.route(VIEW, ok(plain));
        c.show();
        c.act("analytics-provider", page, None);
        later.settle();
        let page_reads = later.asked().len();
        later.run(SCENE_QUIET_MS);
        assert_eq!(
            later.asked()[page_reads..],
            [true][..usize::from(read_again)],
            "{away} {page}"
        );
        later.run(SAVE_EVERY_MS);
        assert_eq!(later.kept_scene(), "first visit", "{away} {page}");
        c.stop();
    }
}

#[test]
fn the_quiet_read_is_made_once_per_range_while_its_numbers_are_kept() {
    let (w, c) = on_the_page();
    let quiet_reads = |range: &str, expected: usize| {
        let before = w.asked().iter().filter(|scene| **scene).count();
        for _ in 0..2 {
            w.run(SCENE_QUIET_MS);
            let at = w.asked().len() - 1;
            if w.asked()[at] {
                w.answer_nth(VIEW, at, ok(scene_answer(range, w.now.get(), range)));
            }
            c.act("analytics-refresh", "", None);
            w.settle();
            w.answer_nth(VIEW, at + 1, ok(answer(range, w.now.get(), &[])));
        }
        let after = w.asked().iter().filter(|scene| **scene).count();
        assert_eq!(after - before, expected, "{range}");
    };
    let choose = |range: &str| {
        c.act("analytics-range", range, None);
        w.settle();
        let at = w.asked().len() - 1;
        w.answer_nth(VIEW, at, ok(answer(range, w.now.get(), &[])));
    };
    quiet_reads("7d", 1);
    choose("30d");
    quiet_reads("30d", 1);
    choose("7d");
    quiet_reads("7d", 0);
    choose("24h");
    quiet_reads("24h", 1);
    choose("30d");
    quiet_reads("30d", 1);
    c.stop();
}

#[test]
fn the_quiet_read_leaves_a_hidden_page_an_open_scene_and_a_running_read_alone() {
    let (w, c) = on_the_page();
    w.hidden.set(true);
    w.run(SCENE_QUIET_MS);
    assert_eq!(w.asked(), [false], "hidden");
    w.hidden.set(false);

    c.act("analytics-refresh", "", None);
    w.settle();
    w.answer_nth(VIEW, 1, ok(answer("7d", w.now.get(), &["codex:a"])));
    w.run(SCENE_QUIET_MS - 1.0);
    assert!(c.act("analytics-split", "true", None));
    w.run(1.0);
    assert_eq!(w.asked(), [false, false, false], "another read is out");
    w.answer_nth(VIEW, 2, ok(answer("7d", w.now.get(), &["codex:a"])));

    c.scene(true);
    w.run(SCENE_QUIET_MS);
    assert_eq!(w.asked(), [false, false, false, true], "a scene is open");
    c.stop();
}

#[test]
fn a_quiet_read_that_a_newer_read_overtook_is_made_again() {
    let (w, c) = on_the_page();
    w.run(SCENE_QUIET_MS);
    assert!(c.act("analytics-split", "true", None));
    w.settle();
    w.answer_nth(VIEW, 1, ok(scene_answer("7d", w.now.get(), "before")));
    assert_eq!(w.snapshot(), Value::Null, "the older filter is not drawn");
    c.save(true);
    assert_eq!(w.kept_scene(), Value::Null, "nor kept");
    w.answer_nth(VIEW, 2, ok(answer("7d", w.now.get(), &["codex:a"])));
    w.run(SCENE_QUIET_MS);
    assert_eq!(w.asked(), [false, true, false, true]);
    c.stop();
}

#[test]
fn a_range_whose_numbers_gave_way_to_another_is_read_again_on_return() {
    for (chars, read_again) in [(10, false), (SAVED_MAX_CHARS * 2 / 3, true)] {
        let (w, c) = on_the_page();
        let quiet_read = |range: &str| {
            w.run(SCENE_QUIET_MS);
            let mut full = scene_answer(range, w.now.get(), range);
            full["view"]["spatial"]["exhibits"] = json!(["x".repeat(chars)]);
            w.answer_nth(VIEW, w.asked().len() - 1, ok(full));
        };
        let choose = |range: &str| {
            c.act("analytics-range", range, None);
            w.settle();
            let plain = answer(range, w.now.get(), &[]);
            w.answer_nth(VIEW, w.asked().len() - 1, ok(plain));
        };
        quiet_read("7d");
        choose("30d");
        quiet_read("30d");
        choose("7d");
        w.run(SCENE_QUIET_MS);
        assert_eq!(w.asked()[..5], [false, true, false, true, false]);
        assert_eq!(w.asked().get(5), read_again.then_some(&true), "{chars}");
        c.stop();
    }
}

#[test]
fn a_server_without_scene_numbers_gets_one_quiet_read() {
    let (w, c) = on_the_page();
    w.route(VIEW, ok(answer("7d", T0, &["codex:a"])));
    w.run(SCENE_QUIET_MS);
    c.act("analytics-refresh", "", None);
    w.run(SCENE_QUIET_MS);
    assert_eq!(w.asked(), [false, true, false]);
    c.stop();
}

#[test]
fn a_scene_never_opened_before_shows_the_text_view_offline() {
    let (w, c) = on_the_page();
    w.offline();
    c.scene(true);
    w.settle();
    assert_eq!(w.drawn(), Some(json!(true)));
    assert_eq!(w.last("analytics").unwrap()["rows"], json!(["codex:a"]));
    c.stop();
}

#[test]
fn a_scene_replaced_before_its_save_is_still_kept_for_offline() {
    let (w, c) = on_the_page();
    c.scene(true);
    w.settle();
    w.answer_nth(VIEW, 1, ok(scene_answer("7d", T0, "kept")));
    c.scene(false);
    c.act("analytics-refresh", "", None);
    w.settle();
    w.answer_nth(VIEW, 2, ok(answer("7d", T0, &["later"])));
    w.offline();
    c.scene(true);
    w.settle();
    assert_eq!(w.snapshot(), "kept");
    c.stop();
}

#[test]
fn a_scene_left_for_another_range_before_its_save_is_still_kept_for_offline() {
    let (w, c) = on_the_page();
    c.scene(true);
    w.settle();
    w.answer_nth(VIEW, 1, ok(scene_answer("7d", T0, "kept")));
    c.act("analytics-range", "90d", None);
    w.settle();
    w.answer_nth(VIEW, 2, ok(scene_answer("90d", T0, "longer")));
    assert_eq!(w.snapshot(), "longer");
    c.scene(false);
    c.act("analytics-range", "7d", None);
    w.settle();
    w.answer_nth(VIEW, 3, ok(answer("7d", T0, &["later"])));
    w.offline();
    c.scene(true);
    w.settle();
    assert_eq!(w.snapshot(), "kept");
    c.stop();
}

#[test]
fn a_kept_scene_gives_way_before_an_ordinary_range_does() {
    for (scene_chars, kept) in [(10, true), (SAVED_MAX_CHARS, false)] {
        let (w, c) = make();
        let mut old = scene_answer("7d", T0, "old");
        old["view"]["spatial"]["exhibits"] = json!(["x".repeat(scene_chars)]);
        w.storage.borrow_mut().insert(
            ANALYTICS_SAVED_KEY.into(),
            json!({"v": 2, "platform": "mac", "views": {
                "7d": old, "30d": answer("30d", T0, &["month"])
            }})
            .to_string(),
        );
        c.0.st.borrow_mut().answer = Some(answer("7d", T0, &["now"]));
        c.save(true);
        let record: Value = serde_json::from_str(&w.load_kept()).unwrap();
        assert_eq!(record["views"]["7d"]["view"]["rows"], json!(["now"]));
        assert_eq!(record["views"]["30d"]["view"]["rows"], json!(["month"]));
        let copy = &record["views"]["7d"][SCENE_COPY]["view"]["spatial"]["snapshot"];
        assert_eq!(copy == "old", kept, "{scene_chars}");
    }
}
