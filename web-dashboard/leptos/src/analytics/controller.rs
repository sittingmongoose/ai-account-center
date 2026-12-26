use super::page::*;
use crate::intl::Wall;
use crate::session::words::{ANALYTICS_SAVED_KEY, SEEN_KEY};
use serde_json::{Map, Value, json};
use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::rc::{Rc, Weak};
use std::task::Poll;

fn analytics_dashboard(mut dashboard: Value) -> Value {
    if let Some(accounts) = dashboard.get_mut("accounts").and_then(Value::as_array_mut) {
        for account in accounts {
            if let Some(windows) = account.get_mut("windows").and_then(Value::as_array_mut) {
                windows.retain(|window| window["key"] != aac_views::home::API_CREDITS_KEY);
            }
        }
    }
    dashboard
}

fn legacy_credit_expiry(row: &Value, dashboard: &Value) -> bool {
    if row["kind"] != "line" {
        return false;
    }
    if let Some(key) = row["window"].as_str().or_else(|| row["key"].as_str()) {
        return key == aac_views::home::API_CREDITS_KEY;
    }
    let Some(label) = row["what"]
        .as_str()
        .and_then(|what| what.strip_suffix(" expires"))
    else {
        return false;
    };
    let amount = row["now"][0]["text"].as_str().unwrap_or_default();
    for account in dashboard["accounts"].as_array().into_iter().flatten() {
        if account["provider"] != row["provider"] {
            continue;
        }
        let Some(fields) = account.as_object() else {
            continue;
        };
        if row["who"].is_string()
            && row["who"] != aac_views::home::account_name(fields, "Identity unavailable").0
        {
            continue;
        }
        for window in account["windows"].as_array().into_iter().flatten() {
            if window["label"] != label {
                continue;
            }
            let formatted = aac_views::home::windows::unit_amount(
                window["remaining"].as_f64(),
                window["unit"].as_str(),
            );
            if formatted.as_deref() == Ok(amount) {
                return window["key"] == aac_views::home::API_CREDITS_KEY;
            }
        }
    }
    label == aac_views::home::API_CREDITS_LABEL
}

fn restored_answer(candidate: &Value, dashboard: &Value) -> Value {
    let mut answer = candidate.clone();
    if let Some(view) = answer["view"].as_object_mut()
        && view.get("spatial").is_some_and(|block| {
            block["version"].as_u64() != Some(1)
                || !block["snapshot"].is_string()
                || !block["exhibits"].is_array()
        })
    {
        view.remove("spatial");
    }
    let Some(agenda) = answer["view"]
        .get_mut("agenda")
        .filter(|value| value.is_object())
    else {
        return answer;
    };
    let mut index = 0;
    for column in ["a", "b"] {
        let Some(rows) = agenda[column].as_array_mut() else {
            continue;
        };
        let mut heading = None;
        for mut row in std::mem::take(rows) {
            if !row.is_object() {
                rows.push(row);
                continue;
            }
            if row["kind"] == "day" {
                heading = Some(row);
                continue;
            }
            if legacy_credit_expiry(&row, dashboard) {
                continue;
            }
            if let Some(mut day) = heading.take() {
                day["i"] = json!(index);
                rows.push(day);
                index += 1;
            }
            row["i"] = json!(index);
            rows.push(row);
            index += 1;
        }
    }
    if agenda["a"].as_array().is_some_and(Vec::is_empty)
        && agenda["b"].as_array().is_some_and(|rows| !rows.is_empty())
    {
        agenda["a"] = agenda["b"].take();
        agenda["b"] = json!([]);
    }
    agenda["empty"] = json!(index == 0);
    answer
}

fn draws_scene(answer: &Value) -> bool {
    answer["view"].get("spatial").is_some()
}

fn selection_of(answer: &Value) -> Option<&str> {
    answer["view"]["state"]["prov"].as_str()
}

fn holds_scene(entry: &Value) -> bool {
    draws_scene(entry) || entry.get(SCENE_COPY).is_some_and(draws_scene)
}

fn scene_copy(entry: &Value) -> Option<Value> {
    if !draws_scene(entry) {
        return entry
            .get(SCENE_COPY)
            .filter(|kept| draws_scene(kept))
            .cloned();
    }
    let mut copy = entry.clone();
    copy.as_object_mut()?.remove(SCENE_COPY);
    Some(copy)
}

fn without_scene(entry: &Value) -> Value {
    let mut plain = entry.clone();
    if let Some(entry) = plain.as_object_mut() {
        entry.remove(SCENE_COPY);
    }
    if let Some(view) = plain["view"].as_object_mut() {
        view.remove("spatial");
    }
    plain
}

pub type LocalFuture<T> = Pin<Box<dyn Future<Output = T>>>;

#[derive(Clone, Debug, Default)]
pub struct Reply {
    pub status: u16,
    pub text: String,
    pub retry_after: Option<String>,
}

pub trait Host {
    fn now(&self) -> f64;
    fn get(&self, path: &str, context: Option<String>, scene: bool) -> LocalFuture<Option<Reply>>;
    fn later(&self, ms: f64, run: Box<dyn FnOnce()>) -> u64;
    fn cancel(&self, id: u64);
    fn spawn(&self, task: LocalFuture<()>);
    fn visible(&self) -> bool;
    fn saves_data(&self) -> bool;
    fn reduced_motion(&self) -> bool;
    fn emit(&self, key: &str, json: &str);
    fn signed_out(&self, reason: &str);
    fn load(&self, key: &str) -> Option<String>;
    fn keep(&self, key: &str, value: &str) -> bool;
    fn has_storage(&self) -> bool;
    fn abort(&self);
    fn on_view(&self, _view: &str) {}
    fn wall(&self) -> &dyn Wall;
    fn display_zone(&self) -> String;
    fn set_display_zone(&self, zone: &str);
    fn zone_name(&self, now: f64) -> String;
    fn zone_facts(&self, zone: &str, now: f64) -> Value;
    fn probe(&self) -> Value;
    fn chrome(&self, dashboard: &Value, now: f64, reading: bool) -> Option<Value>;
}

#[derive(Clone, Debug, Default)]
struct Fail {
    message: String,
    network: bool,
    status: u16,
    payload: Value,
    retry_after: Option<String>,
}

impl Fail {
    fn dropped() -> Self {
        Fail {
            message: "This page has signed out.".into(),
            ..Fail::default()
        }
    }
    fn other(message: &str) -> Self {
        Fail {
            message: message.into(),
            ..Fail::default()
        }
    }
}

struct Asked {
    result: Result<Value, Box<Fail>>,
    range: String,
    selection: String,
    numbers: bool,
    composed_key: String,
    sizes: Value,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Out {
    Nothing,
    Undecided,
    Page,
    Numbers,
}

const SCENE_COPY: &str = "scene";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Scene {
    Closed,
    Waiting,
    Drawing,
}

const TIMERS: [&str; 9] = [
    "poll", "retry", "layout", "tick", "interval", "side", "save", "scene", "quiet",
];

#[derive(Clone, Copy, Debug, Default)]
struct Opts {
    silent: bool,
    poll: bool,
    side: Option<bool>,
    announce: Option<bool>,
    numbers: bool,
}

struct St {
    page: Page,
    answer: Option<Value>,
    dashboard: Option<Value>,
    interval_seconds: u32,
    shown: bool,
    stopped: bool,
    online: bool,
    reading: bool,
    ended: bool,
    generation: u64,
    forced: u64,
    out: Out,
    poll_fails: u32,
    last_samples: Option<usize>,
    last_size: String,
    waiting_since: Option<f64>,
    restored: bool,
    scene: Scene,
    set_aside: Option<(Value, bool)>,
    scenes_kept: HashMap<String, (String, f64)>,
    read_error: Option<String>,
    read_error_range: String,
    range_read: bool,
    dashboard_dirty: bool,
    answer_composition_key: Option<String>,
    composed_sizes: Option<Value>,
    last_saved: f64,
    timers: HashMap<&'static str, u64>,
    pushed: HashMap<String, String>,
}

struct Core {
    host: Box<dyn Host>,
    platform: String,
    st: RefCell<St>,
}

#[derive(Clone)]
pub struct Analytics(Rc<Core>);

async fn join<A, B>(a: impl Future<Output = A>, b: impl Future<Output = B>) -> (A, B) {
    let mut a = std::pin::pin!(a);
    let mut b = std::pin::pin!(b);
    let (mut ra, mut rb) = (None, None);
    std::future::poll_fn(move |cx| {
        if ra.is_none()
            && let Poll::Ready(v) = a.as_mut().poll(cx)
        {
            ra = Some(v);
        }
        if rb.is_none()
            && let Poll::Ready(v) = b.as_mut().poll(cx)
        {
            rb = Some(v);
        }
        if ra.is_some() && rb.is_some() {
            Poll::Ready((ra.take().expect("left"), rb.take().expect("right")))
        } else {
            Poll::Pending
        }
    })
    .await
}

impl Analytics {
    pub fn new(host: Box<dyn Host>, platform: &str) -> Self {
        Analytics(Rc::new(Core {
            host,
            platform: platform.to_string(),
            st: RefCell::new(St {
                page: Page::default(),
                answer: None,
                dashboard: None,
                interval_seconds: DEFAULT_INTERVAL_SECONDS,
                shown: false,
                stopped: false,
                online: true,
                reading: false,
                ended: false,
                generation: 0,
                forced: 0,
                out: Out::Nothing,
                poll_fails: 0,
                last_samples: None,
                last_size: String::new(),
                waiting_since: None,
                restored: false,
                scene: Scene::Closed,
                set_aside: None,
                scenes_kept: HashMap::new(),
                read_error: None,
                read_error_range: String::new(),
                range_read: false,
                dashboard_dirty: false,
                answer_composition_key: None,
                composed_sizes: None,
                last_saved: f64::NEG_INFINITY,
                timers: HashMap::new(),
                pushed: HashMap::new(),
            }),
        }))
    }

    fn host(&self) -> &dyn Host {
        self.0.host.as_ref()
    }
    fn now(&self) -> f64 {
        self.host().now()
    }
    fn weak(&self) -> Weak<Core> {
        Rc::downgrade(&self.0)
    }
    fn gone(&self) -> bool {
        let s = self.0.st.borrow();
        s.stopped || s.ended
    }
    fn generation(&self) -> u64 {
        self.0.st.borrow().generation
    }
    fn take_turn(&self, force: bool) -> u64 {
        let mut s = self.0.st.borrow_mut();
        s.generation += 1;
        s.out = if force { Out::Page } else { Out::Undecided };
        if force {
            s.forced = s.generation;
        }
        s.generation
    }
    fn owns(&self, turn: u64) -> bool {
        self.generation() == turn && !self.gone()
    }
    fn must_ask_again(&self, turn: u64) -> bool {
        self.0.st.borrow().forced == turn && !self.gone()
    }

    fn clear(&self, name: &'static str) {
        let id = self.0.st.borrow_mut().timers.remove(name).unwrap_or(0);
        if id != 0 {
            self.host().cancel(id);
        }
    }
    fn timer(&self, name: &'static str) -> bool {
        self.0.st.borrow().timers.get(name).copied().unwrap_or(0) != 0
    }
    fn arm(&self, name: &'static str, ms: f64, run: impl FnOnce(Analytics) + 'static) {
        let weak = self.weak();
        let id = self.host().later(
            ms,
            Box::new(move || {
                if let Some(core) = weak.upgrade() {
                    let me = Analytics(core);
                    me.0.st.borrow_mut().timers.remove(name);
                    run(me);
                }
            }),
        );
        self.0.st.borrow_mut().timers.insert(name, id);
    }
    fn spawn(&self, task: impl Future<Output = ()> + 'static) {
        self.host().spawn(Box::pin(task));
    }

    fn push(&self, key: &str, json: String) -> bool {
        {
            let mut s = self.0.st.borrow_mut();
            if s.stopped || s.pushed.get(key) == Some(&json) {
                return false;
            }
            s.pushed.insert(key.to_string(), json.clone());
        }
        self.host().emit(key, &json);
        true
    }

    async fn read(
        &self,
        path: &str,
        context: Option<String>,
        scene: bool,
    ) -> Result<Value, Box<Fail>> {
        if self.gone() {
            return Err(Box::new(Fail::dropped()));
        }
        let reply = self.host().get(path, context, scene).await;
        if self.gone() {
            return Err(Box::new(Fail::dropped()));
        }
        let Some(reply) = reply else {
            self.0.st.borrow_mut().online = false;
            return Err(Box::new(Fail {
                network: true,
                ..Fail::other("The dashboard did not answer.")
            }));
        };
        self.0.st.borrow_mut().online = true;
        let body: Value = if reply.status == 204 {
            Value::Null
        } else {
            serde_json::from_str(&reply.text).unwrap_or(Value::Null)
        };
        if !(200..300).contains(&reply.status) {
            let code = body["code"].as_str().unwrap_or("");
            let ends = reply.status == 401
                && !self.gone()
                && matches!(code, "" | "auth_required" | "session_revoked");
            if ends {
                self.0.st.borrow_mut().ended = true;
                self.host().abort();
                self.host().signed_out(if code == "session_revoked" {
                    "revoked"
                } else {
                    ""
                });
            }
            let message = body["error"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("Request failed ({}).", reply.status));
            return Err(Box::new(Fail {
                message,
                network: false,
                status: reply.status,
                payload: body,
                retry_after: reply.retry_after,
            }));
        }
        if self.host().has_storage() {
            self.host().keep(SEEN_KEY, &js_text(self.now()));
        }
        Ok(body)
    }

    async fn read_side(&self, force: bool, announce: bool) {
        if announce {
            self.0.st.borrow_mut().reading = true;
            self.render_chrome();
        }
        let platform = self.0.platform.clone();
        let dash_path = format!("/api/accounts/dashboard?platform={platform}&refresh={force}");
        let (next, prefs) = join(
            self.read(&dash_path, None, false),
            self.read("/api/accounts/preferences", None, false),
        )
        .await;
        self.0.st.borrow_mut().reading = false;
        if self.gone() {
            return;
        }
        if let Ok(next) = next
            && next["schemaVersion"].as_u64() == Some(1)
            && next["accounts"].is_array()
        {
            let seconds = next["settings"]["refreshIntervalSeconds"].as_f64();
            let mut s = self.0.st.borrow_mut();
            if let Some(seconds) = seconds
                && seconds.fract() == 0.0
                && (30.0..=3600.0).contains(&seconds)
            {
                s.interval_seconds = seconds as u32;
            }
            s.dashboard = Some(analytics_dashboard(next));
        }
        if let Ok(prefs) = prefs
            && let Some(zone) = prefs["timeZone"].as_str()
        {
            self.host().set_display_zone(zone);
        }
        self.render_chrome();
    }

    fn render_chrome(&self) {
        let (dashboard, reading, online) = {
            let s = self.0.st.borrow();
            (s.dashboard.clone(), s.reading, s.online)
        };
        if dashboard.is_none() && !reading {
            return;
        }
        let Some(chrome) = self.host().chrome(
            dashboard.as_ref().unwrap_or(&Value::Null),
            self.now(),
            reading,
        ) else {
            return;
        };
        let word = |key: &str| chrome[key].as_str().unwrap_or("").to_string();
        let line = crate::dash::chrome_line(
            &word("statusLead"),
            &word("statusStrong"),
            &word("statusMore"),
            &word("statusMore"),
            online,
            reading,
        );
        self.push("chrome", line.to_string());
    }

    fn loading(&self, is_loading: bool, error: &str) {
        self.push(
            "analytics-loading",
            json!({"loading": is_loading, "error": error}).to_string(),
        );
    }

    fn render_fresh(&self) {
        let fresh = {
            let s = self.0.st.borrow();
            let Some(answer) = s.answer.as_ref() else {
                return;
            };
            if s.stopped {
                return;
            }
            let other_selection = selection_of(answer)
                .filter(|selection| *selection != s.page.prov)
                .map(|id| {
                    answer["view"]["usage"]["picker"]["label"]
                        .as_str()
                        .unwrap_or(id)
                });
            fresh(&FreshInputs {
                answer,
                now: self.now(),
                other_selection,
                restored: s.restored,
                fetching: s.out != Out::Nothing,
                range_read: s.range_read,
                online: s.online,
                read_error: s.read_error.as_deref(),
            })
        };
        self.push("analytics-fresh", fresh.to_string());
    }

    fn range_key(&self) -> String {
        let page = self.0.st.borrow().page.clone();
        api_range_for(self.host().wall(), &page, self.now())
    }

    fn kept_answer(&self, pick: fn(&Value) -> Option<Value>) -> Option<(Value, Value)> {
        if !self.host().has_storage() {
            return None;
        }
        let mut kept: Value = serde_json::from_str(&self.host().load(ANALYTICS_SAVED_KEY)?).ok()?;
        if kept["v"].as_u64() != Some(2)
            || kept["platform"].as_str() != Some(self.0.platform.as_str())
        {
            return None;
        }
        let candidate = pick(kept["views"].get(self.range_key())?).filter(valid_kept)?;
        let now = self.now();
        let at = finite(candidate["facts"].get("asOf"))?;
        if now - at > SAVED_MAX_AGE_MS || at - now > 60_000.0 {
            return None;
        }
        Some((
            restored_answer(&candidate, &kept["dashboard"]),
            kept["dashboard"].take(),
        ))
    }

    fn restore(&self) -> bool {
        if self.0.st.borrow().answer.is_some() {
            return false;
        }
        let Some((mut answer, dashboard)) = self.kept_answer(|entry| Some(entry.clone())) else {
            return false;
        };
        if let Some(answer) = answer.as_object_mut() {
            answer.remove(SCENE_COPY);
        }
        let mut s = self.0.st.borrow_mut();
        if s.scene == Scene::Drawing && !draws_scene(&answer) {
            s.scene = Scene::Waiting;
        }
        s.answer = Some(answer);
        s.restored = true;
        if s.dashboard.is_none()
            && dashboard["schemaVersion"].as_u64() == Some(1)
            && dashboard["accounts"].is_array()
        {
            s.dashboard = Some(analytics_dashboard(dashboard));
        }
        true
    }

    fn restore_scene(&self) {
        {
            let s = self.0.st.borrow();
            if s.scene != Scene::Waiting || s.answer.as_ref().is_none_or(draws_scene) {
                return;
            }
        }
        let Some((answer, _)) = self.kept_answer(scene_copy).filter(|(a, _)| draws_scene(a)) else {
            return;
        };
        {
            let mut s = self.0.st.borrow_mut();
            let restored = std::mem::replace(&mut s.restored, true);
            s.set_aside = s.answer.replace(answer).map(|held| (held, restored));
        }
        self.render_head();
    }

    fn push_scene(&self, scene: Scene) {
        self.clear("scene");
        self.0.st.borrow_mut().scene = scene;
        self.push("analytics-scene", (scene == Scene::Drawing).to_string());
    }

    fn scene_answered(&self) {
        if self.0.st.borrow().scene == Scene::Waiting {
            self.push_scene(Scene::Drawing);
        }
    }

    fn draw_what_is_kept(&self) {
        self.restore_scene();
        self.render("static");
        self.scene_answered();
    }

    pub fn scene(&self, open: bool) {
        let (scene, draws, restored, unread, out) = {
            let s = self.0.st.borrow();
            if s.stopped {
                return;
            }
            (
                s.scene,
                s.answer.as_ref().is_none_or(draws_scene),
                s.restored,
                s.restored || s.dashboard.is_none(),
                s.out,
            )
        };
        if open == (scene != Scene::Closed) {
            return;
        }
        if !open {
            self.push_scene(Scene::Closed);
            self.put_back();
            return;
        }
        if draws {
            self.push_scene(Scene::Drawing);
        } else {
            self.push_scene(Scene::Waiting);
            if restored {
                self.draw_what_is_kept();
            } else {
                self.arm("scene", SCENE_WAIT_MS, |me| me.draw_what_is_kept());
            }
        }
        let brings_numbers = match out {
            Out::Nothing => draws,
            Out::Undecided | Out::Numbers => true,
            Out::Page => false,
        };
        if !brings_numbers {
            self.spawn_refresh(
                false,
                "static",
                Opts {
                    side: Some(unread),
                    silent: true,
                    numbers: true,
                    ..Opts::default()
                },
            );
        }
    }

    fn put_back(&self) {
        let put_back = {
            let mut s = self.0.st.borrow_mut();
            let held = s.set_aside.take();
            let put_back = held.is_some();
            if let Some((answer, restored)) = held {
                s.answer = Some(answer);
                s.restored = restored;
            }
            put_back
        };
        if put_back {
            self.render_head();
            self.render("static");
        }
    }

    fn read_scene_when_quiet(&self) {
        self.clear("quiet");
        self.arm("quiet", SCENE_QUIET_MS, |me| {
            let quiet = {
                let s = me.0.st.borrow();
                s.shown && s.out == Out::Nothing && !s.reading && s.scene == Scene::Closed
            };
            let host = me.host();
            let free = quiet && host.visible() && host.has_storage() && !host.saves_data();
            if free && !me.keeps_a_recent_scene() {
                me.spawn_refresh(
                    false,
                    "morph",
                    Opts {
                        poll: true,
                        numbers: true,
                        ..Opts::default()
                    },
                );
            }
        });
    }

    fn keeps_a_recent_scene(&self) -> bool {
        let range = self.range_key();
        let selection = self.0.st.borrow().page.prov.clone();
        let recent = |at: f64| self.now() - at <= SCENE_RECENT_MS;
        let known = self.0.st.borrow().scenes_kept.get(&range).cloned();
        if known.is_some_and(|(kept, at)| kept == selection && recent(at)) {
            return true;
        }
        let saved = self
            .kept_answer(scene_copy)
            .filter(|(copy, _)| draws_scene(copy) && selection_of(copy) == Some(selection.as_str()))
            .and_then(|(copy, _)| finite(copy["facts"].get("asOf")))
            .filter(|at| recent(*at));
        if let Some(at) = saved {
            self.remember_scene(range, selection, at);
        }
        saved.is_some()
    }

    fn remember_scene(&self, range: String, selection: String, at: f64) {
        let mut s = self.0.st.borrow_mut();
        s.scenes_kept.insert(range, (selection, at));
    }

    fn adopt(&self, answer: Value, composed_key: String, sizes: Value, mode: &str) {
        let zone = self.host().display_zone();
        let drops_scene = self.0.st.borrow().answer.as_ref().is_some_and(|shown| {
            let same_range = shown["facts"]["key"] == answer["facts"]["key"];
            draws_scene(shown) && !(same_range && draws_scene(&answer))
        });
        if drops_scene && self.timer("save") {
            self.save(true);
        }
        {
            let mut s = self.0.st.borrow_mut();
            s.answer = Some(answer);
            s.restored = false;
            s.set_aside = None;
            s.dashboard_dirty = composition_key(s.dashboard.as_ref(), &zone) != composed_key;
            s.answer_composition_key = Some(composed_key);
            s.composed_sizes = Some(sizes);
            s.read_error = None;
        }
        self.render_head();
        self.render(mode);
    }

    fn save(&self, force: bool) {
        let (answer, dashboard, last_saved) = {
            let s = self.0.st.borrow();
            if !self.host().has_storage()
                || s.answer.is_none()
                || s.restored
                || s.stopped
                || s.ended
            {
                return;
            }
            (
                s.answer.clone().unwrap_or_default(),
                s.dashboard.clone(),
                s.last_saved,
            )
        };
        let wait = last_saved + SAVE_EVERY_MS - self.now();
        if !force && wait > 0.0 {
            if !self.timer("save") {
                self.arm("save", wait, |me| me.save(true));
            }
            return;
        }
        self.clear("save");
        let Some(preset) = answer["facts"]["key"]
            .as_str()
            .filter(|k| !k.is_empty())
            .map(str::to_string)
        else {
            return;
        };
        let kept = self
            .host()
            .load(ANALYTICS_SAVED_KEY)
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .filter(|kept| {
                kept["v"].as_u64() == Some(2)
                    && kept["platform"].as_str() == Some(self.0.platform.as_str())
            })
            .unwrap_or_default();
        let mut current = answer;
        if !draws_scene(&current)
            && let Some(copy) = scene_copy(&kept["views"][&preset])
        {
            current[SCENE_COPY] = copy;
        }
        let older = kept["views"].as_object().and_then(|views| {
            let (key, value) = views
                .iter()
                .find(|(key, value)| **key != preset && valid_kept(value))?;
            Some((key.clone(), restored_answer(value, &kept["dashboard"])))
        });
        let keep = |current: &Value, older: Option<&(String, Value)>| {
            let mut views = Map::new();
            if let Some((key, value)) = older {
                views.insert(key.clone(), value.clone());
            }
            views.insert(preset.clone(), current.clone());
            let mut record = json!({"v": 2, "platform": self.0.platform, "views": views});
            if let Some(d) = &dashboard {
                record["dashboard"] = d.clone();
            }
            let json = record.to_string();
            if json.encode_utf16().count() <= SAVED_MAX_CHARS
                && self.host().keep(ANALYTICS_SAVED_KEY, &json)
            {
                let mut s = self.0.st.borrow_mut();
                s.last_saved = self.now();
                s.scenes_kept
                    .retain(|range, _| *range == preset || holds_scene(&record["views"][range]));
                return true;
            }
            false
        };
        if keep(&current, older.as_ref()) {
            return;
        }
        let plain = without_scene(&current);
        let older_plain = older
            .as_ref()
            .map(|(key, value)| (key.clone(), without_scene(value)));
        let mut attempts = vec![
            (&current, older.as_ref()),
            (&current, older_plain.as_ref()),
            (&plain, older_plain.as_ref()),
            (&current, None),
            (&plain, None),
        ];
        attempts.dedup();
        attempts
            .into_iter()
            .skip(1)
            .any(|(current, older)| keep(current, older));
    }

    fn render(&self, mode: &str) {
        let (view, trend) = {
            let s = self.0.st.borrow();
            let Some(view) = s
                .answer
                .as_ref()
                .and_then(|a| a.get("view"))
                .filter(|v| truthy(Some(v)))
                .cloned()
            else {
                return;
            };
            if s.stopped {
                return;
            }
            (view, s.page.sizes.trend)
        };
        let json = view.to_string();
        self.host().on_view(&json);
        let samples = samples_of(&view["usage"]["trend"]["paths"]["totalLine"]);
        let side = |v: Option<f64>| v.map(js_text).unwrap_or_else(|| "undefined".into());
        let size = format!(
            "{}x{}",
            side(trend.and_then(|t| t.w)),
            side(trend.and_then(|t| t.h))
        );
        let changed = self.0.st.borrow().pushed.get("analytics") != Some(&json);
        if changed {
            let morph = {
                let s = self.0.st.borrow();
                mode == "morph" && s.last_samples == Some(samples) && s.last_size == size
            } && !self.host().reduced_motion();
            self.push(
                "analytics-motion",
                if morph { "morph" } else { "static" }.into(),
            );
            self.push("analytics", json);
        }
        {
            let mut s = self.0.st.borrow_mut();
            s.last_samples = Some(samples);
            s.last_size = size;
        }
        self.render_fresh();
        self.schedule_poll();
    }

    fn render_head(&self) {
        let (head, at) = {
            let s = self.0.st.borrow();
            let Some(answer) = s.answer.as_ref() else {
                return;
            };
            if !truthy(answer.get("head")) || s.stopped {
                return;
            }
            (
                answer["head"].clone(),
                finite(answer["facts"].get("readAt")),
            )
        };
        let now = self.now();
        let read = match at {
            Some(at) if now - at < 10_000.0 => "just now".to_string(),
            Some(at) => rel_txt(at, now),
            None => "not read yet".to_string(),
        };
        let mut out = head.as_object().cloned().unwrap_or_default();
        out.insert("read".into(), json!(read));
        self.push("analytics-head", Value::Object(out).to_string());
    }

    fn schedule_poll(&self) {
        self.clear("poll");
        let now = self.now();
        let (ms, shown) = {
            let mut s = self.0.st.borrow_mut();
            let Some(answer) = s.answer.clone() else {
                return;
            };
            let facts = &answer["facts"];
            if truthy(facts["activity"].get("totals"))
                && facts.get("stale") != Some(&Value::Bool(true))
            {
                s.waiting_since = None;
            } else if s.waiting_since.is_none() {
                s.waiting_since = Some(now);
            }
            let waited = s.waiting_since.map(|w| now - w).unwrap_or(f64::INFINITY);
            (poll_delay(&answer, waited), s.shown)
        };
        if !shown || ms <= 0.0 {
            return;
        }
        self.arm("poll", ms, |me| {
            let unread = {
                let s = me.0.st.borrow();
                s.shown && s.out == Out::Nothing
            };
            if unread {
                me.spawn_refresh(
                    false,
                    "morph",
                    Opts {
                        poll: true,
                        ..Opts::default()
                    },
                );
            }
        });
    }

    async fn read_view(&self, force: bool, scene: bool) -> Result<Value, Box<Fail>> {
        let now = self.now();
        let (page, dashboard) = {
            let s = self.0.st.borrow();
            (s.page.clone(), s.dashboard.clone())
        };
        let wall = self.host().wall();
        let key = api_range_for(wall, &page, now);
        let mut query = vec![("platform", self.0.platform.clone())];
        query.extend(api_query_for(&key));
        query.push(("provider", "all".into()));
        query.push(("account", "all".into()));
        if force {
            query.push(("refresh", "true".into()));
        }
        let query = query
            .iter()
            .map(|(k, v)| format!("{k}={}", form_encode(v)))
            .collect::<Vec<_>>()
            .join("&");
        let (state, sizes) = page_context(&page);
        let zone = self.host().display_zone();
        let mut context = json!({
            "probe": self.host().probe(),
            "zone": self.host().zone_facts(&zone, now),
            "zoneName": self.host().zone_name(now),
            "now": num(now),
            "page": state,
            "sizes": sizes,
        });
        if let Some(d) = dashboard {
            context["dashboard"] = d;
        }
        let r = self
            .read(
                &format!("/api/views/analytics?{query}"),
                Some(context.to_string()),
                scene,
            )
            .await?;
        if r.as_object().is_some_and(|o| o.contains_key("head")) {
            Ok(r)
        } else {
            Err(Box::new(Fail::other("Unsupported analytics response.")))
        }
    }

    fn scene_open(&self) -> bool {
        self.0.st.borrow().scene != Scene::Closed
    }

    fn spawn_refresh(&self, force: bool, mode: &'static str, opts: Opts) {
        let me = self.clone();
        self.spawn(async move { me.refresh(force, mode, opts).await });
    }

    async fn ask(&self, turn: u64, force: bool, quiet: bool, numbers: bool) -> Asked {
        let range = self.range_key();
        let (composed_key, sizes, selection) = {
            let mut s = self.0.st.borrow_mut();
            s.out = if numbers { Out::Numbers } else { Out::Page };
            s.range_read = (!quiet || s.range_read)
                && s.answer
                    .as_ref()
                    .is_some_and(|a| a["facts"]["key"].as_str() != Some(range.as_str()));
            (
                composition_key(s.dashboard.as_ref(), &self.host().display_zone()),
                s.page.sizes.json(),
                s.page.prov.clone(),
            )
        };
        self.render_fresh();
        let result = self.read_view(force, numbers).await;
        let mut s = self.0.st.borrow_mut();
        if s.generation == turn {
            s.out = Out::Nothing;
            s.range_read = false;
        }
        Asked {
            result,
            range,
            selection,
            numbers,
            composed_key,
            sizes,
        }
    }

    async fn refresh(&self, force: bool, mode: &'static str, opts: Opts) {
        if self.gone() {
            return;
        }
        self.clear("retry");
        let side = opts.side.unwrap_or(!(opts.silent || opts.poll));
        let announce = opts.announce.unwrap_or(force);
        let quiet = (opts.silent || opts.poll) && !force;
        let mut turn = self.take_turn(force);
        if !quiet {
            self.loading(true, "");
            let range = self.range_key();
            let mut s = self.0.st.borrow_mut();
            if s.read_error.is_some() && s.read_error_range != range {
                s.read_error = None;
            }
        }
        if force || side {
            self.render_fresh();
            self.read_side(force, force || announce).await;
            if !self.owns(turn) {
                if !self.must_ask_again(turn) {
                    return;
                }
                turn = self.take_turn(force);
            }
        }
        let numbers = opts.numbers || self.scene_open();
        let mut asked = self.ask(turn, force, quiet, numbers).await;
        while !self.owns(turn) {
            if !self.must_ask_again(turn) {
                return;
            }
            turn = self.take_turn(force);
            asked = self.ask(turn, false, quiet, self.scene_open()).await;
        }
        let Asked {
            result,
            range,
            selection,
            numbers,
            composed_key,
            sizes,
        } = asked;
        self.arm_interval();
        let zone = self.host().display_zone();
        match result {
            Ok(r) if valid_answer(&r) => {
                if numbers || draws_scene(&r) {
                    self.remember_scene(range, selection, self.now());
                }
                self.adopt(r, composed_key, sizes, mode);
                if !opts.numbers {
                    self.save(false);
                } else if !self.scene_open() {
                    self.save(true);
                } else if !self.timer("save") {
                    self.arm("save", SAVE_EVERY_MS, |me| me.save(true));
                }
                self.scene_answered();
                self.read_scene_when_quiet();
                self.0.st.borrow_mut().poll_fails = 0;
                self.loading(false, "");
                return;
            }
            _ => {}
        }
        let error = match result {
            Err(e) => e,
            Ok(_) => Box::new(Fail::other("Unsupported analytics response.")),
        };
        {
            let mut s = self.0.st.borrow_mut();
            if s.answer.is_some()
                && Some(composition_key(s.dashboard.as_ref(), &zone)) != s.answer_composition_key
            {
                s.dashboard_dirty = true;
            }
        }
        self.draw_what_is_kept();
        let code = error.payload["code"].as_str().unwrap_or("");
        let after = error.retry_after.clone().unwrap_or_default();
        let retry = error.status == 503
            && (code == "analytics_unavailable" || code == "analytics_view_unavailable")
            && !after.is_empty()
            && after.bytes().all(|b| b.is_ascii_digit());
        let shown = self.0.st.borrow().shown;
        if retry && shown && self.host().visible() {
            self.clear("poll");
            self.clear("interval");
            let delay = after.parse::<f64>().unwrap_or(1.0).clamp(1.0, 3600.0) * 1000.0;
            self.arm("retry", delay, move |me| {
                let ok = {
                    let s = me.0.st.borrow();
                    s.generation == turn && s.shown
                } && me.host().visible()
                    && !me.gone();
                if ok {
                    me.spawn_refresh(
                        false,
                        "morph",
                        Opts {
                            side: Some(false),
                            ..Opts::default()
                        },
                    );
                }
            });
        }
        if !retry && opts.poll {
            let fails = {
                let mut s = self.0.st.borrow_mut();
                s.poll_fails += 1;
                s.poll_fails
            };
            if fails < 2 {
                self.render_fresh();
                return;
            }
        }
        let has_answer = {
            let mut s = self.0.st.borrow_mut();
            s.poll_fails = 0;
            if !error.network {
                s.read_error = Some(if error.message.is_empty() {
                    "Unable to load account analytics.".into()
                } else {
                    error.message.clone()
                });
                s.read_error_range = range;
            }
            s.answer.is_some()
        };
        self.render_fresh();
        let message = if error.message.is_empty() {
            "Unable to load account analytics."
        } else {
            error.message.as_str()
        };
        self.loading(false, if has_answer { "" } else { message });
    }

    fn enter(&self) {
        let (has, restored, dirty) = {
            let s = self.0.st.borrow();
            (s.answer.is_some(), s.restored, s.dashboard_dirty)
        };
        if has && !restored && dirty {
            self.spawn_refresh(false, "static", Opts::default());
            return;
        }
        if !has && self.restore() {
            self.render_head();
            self.draw_what_is_kept();
            self.spawn_refresh(false, "morph", Opts::default());
            return;
        }
        let now = self.now();
        let fresh_enough = {
            let s = self.0.st.borrow();
            match s.answer.as_ref() {
                Some(answer) => {
                    let age = now - finite(answer["facts"].get("asOf")).unwrap_or(f64::NAN);
                    !s.restored
                        && s.read_error.is_none()
                        && answer["facts"].get("stale") != Some(&Value::Bool(true))
                        && age.is_finite()
                        && age >= 0.0
                        && age < s.interval_seconds as f64 * 1000.0
                        && analytics_covers(self.host().wall(), answer, &s.page, now)
                }
                None => false,
            }
        };
        if fresh_enough {
            let turn = self.generation();
            let me = self.clone();
            self.spawn(async move {
                me.read_side(false, false).await;
                let (current, shown, stopped) = {
                    let s = me.0.st.borrow();
                    (s.generation == turn, s.shown, s.stopped)
                };
                if !current || !shown || stopped {
                    return;
                }
                let recompose = {
                    let s = me.0.st.borrow();
                    s.dashboard_dirty
                        || Some(composition_key(
                            s.dashboard.as_ref(),
                            &me.host().display_zone(),
                        )) != s.answer_composition_key
                };
                if recompose {
                    me.refresh(
                        false,
                        "static",
                        Opts {
                            side: Some(false),
                            ..Opts::default()
                        },
                    )
                    .await;
                    return;
                }
                me.render("static");
                me.render_chrome();
            });
            return;
        }
        self.spawn_refresh(false, "static", Opts::default());
    }

    pub fn dashboard_changed(&self) {
        {
            let s = self.0.st.borrow();
            if s.stopped || s.shown || s.answer.is_none() {
                return;
            }
        }
        self.clear("side");
        self.arm("side", SIDE_SETTLE_MS, |me| {
            let turn = me.generation();
            let task = me.clone();
            me.spawn(async move {
                task.read_side(false, false).await;
                let mut s = task.0.st.borrow_mut();
                if s.generation == turn && !s.stopped {
                    s.dashboard_dirty = true;
                }
            });
        });
    }

    async fn change_range(&self) {
        let retrying = self.timer("retry");
        self.clear("retry");
        let key = self.range_key();
        let held = self
            .0
            .st
            .borrow()
            .answer
            .as_ref()
            .and_then(|a| a["facts"]["key"].as_str().map(str::to_string));
        let reading = self.0.st.borrow().out != Out::Nothing;
        if retrying || reading || held.as_deref() != Some(key.as_str()) {
            self.refresh(
                false,
                "morph",
                Opts {
                    side: Some(false),
                    ..Opts::default()
                },
            )
            .await;
        }
    }

    fn arm_tick(&self) {
        self.clear("tick");
        if !self.0.st.borrow().shown {
            return;
        }
        self.arm("tick", HEAD_EVERY_MS, |me| {
            me.render_chrome();
            me.render_head();
            me.render_fresh();
            me.arm_tick();
        });
    }

    fn arm_interval(&self) {
        self.clear("interval");
        let (shown, seconds) = {
            let s = self.0.st.borrow();
            (s.shown, s.interval_seconds)
        };
        if !shown {
            return;
        }
        self.arm("interval", seconds as f64 * 1000.0, |me| {
            if me.0.st.borrow().shown && me.host().visible() {
                me.spawn_refresh(
                    false,
                    "morph",
                    Opts {
                        announce: Some(true),
                        ..Opts::default()
                    },
                );
            } else {
                me.arm_interval();
            }
        });
    }

    pub fn show(&self) {
        {
            let mut s = self.0.st.borrow_mut();
            if s.stopped || s.shown {
                return;
            }
            s.shown = true;
        }
        self.clear("side");
        self.enter();
        self.arm_tick();
        self.arm_interval();
    }

    pub fn hide(&self) {
        self.0.st.borrow_mut().shown = false;
        if self.timer("save") {
            self.save(true);
        }
        for name in TIMERS {
            self.clear(name);
        }
    }

    pub fn resumed(&self) {
        let go = {
            let s = self.0.st.borrow();
            s.shown && !s.stopped
        };
        if go {
            self.enter();
        }
    }

    pub fn suspended(&self) {
        self.clear("retry");
    }

    pub fn act(&self, kind: &str, value: &str, done: Option<Box<dyn FnOnce()>>) -> bool {
        if self.0.st.borrow().stopped {
            return false;
        }
        if kind == "analytics-layout" {
            let changed = apply_layout(&mut self.0.st.borrow_mut().page, value);
            if changed {
                self.clear("layout");
                self.arm("layout", LAYOUT_SETTLE_MS, |me| {
                    let go = {
                        let s = me.0.st.borrow();
                        s.shown && !s.stopped
                    };
                    if go {
                        me.spawn_refresh(
                            false,
                            "static",
                            Opts {
                                side: Some(false),
                                silent: true,
                                ..Opts::default()
                            },
                        );
                    }
                });
            }
            return true;
        }
        if kind == "analytics-refresh" {
            let me = self.clone();
            self.spawn(async move {
                me.refresh(true, "static", Opts::default()).await;
                if let Some(done) = done {
                    done();
                }
            });
            return true;
        }
        let now = self.now();
        let step = {
            let mut s = self.0.st.borrow_mut();
            let St {
                page,
                answer,
                dashboard,
                ..
            } = &mut *s;
            let known = |id: &str| {
                answer
                    .as_ref()
                    .and_then(|a| a["facts"]["accountIds"].as_array())
                    .is_some_and(|ids| ids.iter().any(|v| v.as_str() == Some(id)))
                    || dashboard
                        .as_ref()
                        .and_then(|d| d["accounts"].as_array())
                        .is_some_and(|all| all.iter().any(|a| a["id"].as_str() == Some(id)))
            };
            let oldest = answer
                .as_ref()
                .and_then(|a| finite(a["facts"].get("availableFrom")))
                .unwrap_or(f64::NAN);
            apply_action(self.host().wall(), page, kind, value, &known, now, oldest)
        };
        match step {
            None => return false,
            Some(Step::Range) => {
                let me = self.clone();
                self.spawn(async move { me.change_range().await });
            }
            Some(Step::Render(mode)) => self.spawn_refresh(
                false,
                mode,
                Opts {
                    side: Some(false),
                    silent: true,
                    ..Opts::default()
                },
            ),
            Some(Step::Nothing) => {}
        }
        true
    }

    pub fn stop(&self) {
        {
            let mut s = self.0.st.borrow_mut();
            s.stopped = true;
            s.generation += 1;
            s.shown = false;
        }
        self.host().abort();
        for name in TIMERS {
            self.clear(name);
        }
    }

    pub fn state(&self) -> Value {
        let s = self.0.st.borrow();
        json!({
            "range": s.page.range, "prov": s.page.prov, "shown": s.shown, "stopped": s.stopped,
            "hasPayload": s.answer.is_some(), "intervalSeconds": s.interval_seconds,
            "sizes": s.page.sizes.json(),
            "composedSizes": s.composed_sizes.clone().unwrap_or(Value::Null),
        })
    }
}

fn form_encode(value: &str) -> String {
    let mut out = String::new();
    for b in value.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
#[path = "controller_tests.rs"]
mod tests;
