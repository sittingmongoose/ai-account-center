//! The frame's Analytics controller, ported from `public/frame-analytics.mjs` (J-02a): the frame asks the dashboard
//! for the served view (composed by aac-views from the answer and the page's own facts) and
//! pushes it to the page, which draws it and sends its action kinds here. What stays here is the page state the page
//! owns (`page.rs`), the read scheduling, the saved answers and the freshness strip. Everything the browser does
//! (fetch, timers, storage, `Intl`) comes through [`Host`], so host tests drive the same code with a fake server.
//!
//! What it sends, through `Host::emit(key, json)`: `analytics` (the served view; `analytics-motion` "morph" or
//! "static" just before it), `analytics-head` (the header between refreshes), `analytics-loading` ({loading, error}),
//! `analytics-fresh` (the updating strip) and `chrome` (the frame header's line). `Host::signed_out(reason)` says a
//! read found the session gone.
//!
//! The last answers are kept in this browser (ANALYTICS_SAVED_KEY, cleared at sign-out), so the next visit draws them
//! at once, said to be older, while the read for current numbers runs. With nothing kept, nothing is sent until the
//! first answer but `analytics-loading`: the page shows its loading state, never zeros.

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

pub type LocalFuture<T> = Pin<Box<dyn Future<Output = T>>>;

/// One answer to a GET: its status, its body text and its `Retry-After`; `None` when the dashboard did not answer.
#[derive(Clone, Debug, Default)]
pub struct Reply {
    pub status: u16,
    pub text: String,
    pub retry_after: Option<String>,
}

/// What the controller needs from the browser.
pub trait Host {
    fn now(&self) -> f64;
    /// One GET with the page's cookie and the controller's lifetime; `context` is the composer's context JSON
    /// (sent URI-encoded as `x-aac-analytics-context`). `None`: the dashboard did not answer.
    fn get(&self, path: &str, context: Option<String>) -> LocalFuture<Option<Reply>>;
    fn later(&self, ms: f64, run: Box<dyn FnOnce()>) -> u64;
    fn cancel(&self, id: u64);
    fn spawn(&self, task: LocalFuture<()>);
    /// The document is on screen.
    fn visible(&self) -> bool;
    fn reduced_motion(&self) -> bool;
    fn emit(&self, key: &str, json: &str);
    fn signed_out(&self, reason: &str);
    /// `storage.getItem`; `None` also when there is no storage.
    fn load(&self, key: &str) -> Option<String>;
    /// `storage.setItem`; false when it threw.
    fn keep(&self, key: &str, value: &str) -> bool;
    fn has_storage(&self) -> bool;
    /// Aborts every read in flight (the lifetime ended).
    fn abort(&self);
    /// The served view, as sent (`?e2e` keeps it on `window`).
    fn on_view(&self, _view: &str) {}
    /// The display zone's wall clock.
    fn wall(&self) -> &dyn Wall;
    fn display_zone(&self) -> String;
    fn set_display_zone(&self, zone: &str);
    fn zone_name(&self, now: f64) -> String;
    fn zone_facts(&self, zone: &str, now: f64) -> Value;
    /// The en-US format probe.
    fn probe(&self) -> Value;
    /// The frame header's line for the dashboard (`aac-views::home::chrome_view`).
    fn chrome(&self, dashboard: &Value, now: f64, reading: bool) -> Option<Value>;
}

/// A failed read: its words, and what the retry and the strip read from it.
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

const TIMERS: [&str; 7] = [
    "poll", "retry", "layout", "tick", "interval", "side", "save",
];

#[derive(Clone, Copy, Debug, Default)]
struct Opts {
    silent: bool,
    poll: bool,
    side: Option<bool>,
    announce: Option<bool>,
}

struct St {
    page: Page,
    /// The served answer on screen: {view, head, facts}, or None before the first one.
    answer: Option<Value>,
    dashboard: Option<Value>,
    interval_seconds: u32,
    shown: bool,
    stopped: bool,
    online: bool,
    reading: bool,
    ended: bool,
    generation: u64,
    poll_fails: u32,
    last_samples: Option<usize>,
    last_size: String,
    /// When the page first got an answer without numbers, or one the server kept from before the read.
    waiting_since: Option<f64>,
    /// The numbers on screen came from this browser's kept answers; no answer from the server yet.
    restored: bool,
    /// An analytics read is out.
    fetching: bool,
    /// The last analytics read failed (not offline): what it said, and for which range.
    read_error: Option<String>,
    read_error_range: String,
    /// A read is out for a range the answer on screen was not read for: the strip says "Updating".
    range_read: bool,
    /// The dashboard changed while the tab was away.
    dashboard_dirty: bool,
    /// The dashboard inputs the answer on screen was composed with, or None before the first one.
    answer_composition_key: Option<String>,
    /// The chart boxes the answer on screen was composed for.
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

/// The controller; clones share it.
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
    /// A controller for `platform` ("mac" or "windows", as the user agent says).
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
                poll_fails: 0,
                last_samples: None,
                last_size: String::new(),
                waiting_since: None,
                restored: false,
                fetching: false,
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

    fn clear(&self, name: &'static str) {
        let id = self.0.st.borrow_mut().timers.remove(name).unwrap_or(0);
        if id != 0 {
            self.host().cancel(id);
        }
    }
    fn timer(&self, name: &'static str) -> bool {
        self.0.st.borrow().timers.get(name).copied().unwrap_or(0) != 0
    }
    /// Arms timer `name`: `run` gets the controller if it is still there.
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

    /// One read: the payload, or the failure (`network` offline). Its own 401 ends the session.
    async fn read(&self, path: &str, context: Option<String>) -> Result<Value, Box<Fail>> {
        if self.gone() {
            return Err(Box::new(Fail::dropped()));
        }
        let reply = self.host().get(path, context).await;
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
            // a 401 about the session ends it (signed out elsewhere, a password change); the frame's sign-in says why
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
        // the server accepted the session just now: a later sign-out within its lifetime ended early
        if self.host().has_storage() {
            self.host().keep(SEEN_KEY, &js_text(self.now()));
        }
        Ok(body)
    }

    /// What the page reads beside the analytics: the dashboard (hidden accounts and providers, the refresh interval
    /// and the chrome line) and the display time zone. A failed read keeps what was read before. `announce`: a real
    /// refresh, which the header says ("Refreshing").
    async fn read_side(&self, force: bool, announce: bool) {
        if announce {
            self.0.st.borrow_mut().reading = true;
            self.render_chrome();
        }
        let platform = self.0.platform.clone();
        let dash_path = format!("/api/accounts/dashboard?platform={platform}&refresh={force}");
        let (next, prefs) = join(
            self.read(&dash_path, None),
            self.read("/api/accounts/preferences", None),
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
            s.dashboard = Some(next);
        }
        if let Ok(prefs) = prefs
            && let Some(zone) = prefs["timeZone"].as_str()
        {
            self.host().set_display_zone(zone);
        }
        self.render_chrome();
    }

    /// The header's line is the runtime's (`aac-views::home::chrome_view`), as on Home.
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
        let mut lead = chrome["statusLead"].clone();
        // the connection dropped: the readings stay on screen and the status line says so
        if !online && !reading && lead == "Updated" {
            lead = json!("Offline");
        }
        self.push(
            "chrome",
            json!({"statusLead": lead, "statusStrong": chrome["statusStrong"], "statusMore": chrome["statusMore"]}).to_string(),
        );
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
            fresh(&FreshInputs {
                answer,
                now: self.now(),
                restored: s.restored,
                fetching: s.fetching,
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

    /// The kept answer for the page's range, drawn at once on a visit with nothing read yet.
    fn restore(&self) -> bool {
        if self.0.st.borrow().answer.is_some() || !self.host().has_storage() {
            return false;
        }
        let Ok(kept) = serde_json::from_str::<Value>(
            &self
                .host()
                .load(ANALYTICS_SAVED_KEY)
                .unwrap_or_else(|| "null".into()),
        ) else {
            return false;
        };
        if kept["v"].as_u64() != Some(2)
            || kept["platform"].as_str() != Some(self.0.platform.as_str())
            || !kept["views"].is_object()
        {
            return false;
        }
        let key = self.range_key();
        let candidate = &kept["views"][key.as_str()];
        if !valid_kept(candidate) {
            return false;
        }
        let now = self.now();
        let Some(at) = finite(candidate["facts"].get("asOf")) else {
            return false;
        };
        if now - at > SAVED_MAX_AGE_MS || at - now > 60_000.0 {
            return false;
        }
        let mut s = self.0.st.borrow_mut();
        s.answer = Some(candidate.clone());
        s.restored = true;
        // the account list it was drawn with (hidden accounts stay hidden) until the dashboard is read
        if s.dashboard.is_none()
            && kept["dashboard"]["schemaVersion"].as_u64() == Some(1)
            && kept["dashboard"]["accounts"].is_array()
        {
            s.dashboard = Some(kept["dashboard"].clone());
        }
        true
    }

    /// Keeps the newest answer (at most every SAVE_EVERY_MS; `force` when the page leaves the screen).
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
        let mut views = Map::new();
        if let Some(kept) = self.host().load(ANALYTICS_SAVED_KEY).and_then(|t| serde_json::from_str::<Value>(&t).ok())
            && kept["v"].as_u64() == Some(2)
            && kept["platform"].as_str() == Some(self.0.platform.as_str())
            && let Some(old) = kept["views"].as_object()
            // one other range is kept beside it (the one a person switches back to)
            && let Some((key, value)) = old.iter().find(|(key, value)| **key != preset && valid_kept(value))
        {
            views.insert(key.clone(), value.clone());
        }
        views.insert(preset.clone(), answer.clone());
        let with = |views: Map<String, Value>| {
            let mut out = Map::new();
            out.insert("v".into(), json!(2));
            out.insert("platform".into(), json!(self.0.platform));
            out.insert("views".into(), Value::Object(views));
            if let Some(d) = &dashboard {
                out.insert("dashboard".into(), d.clone());
            }
            Value::Object(out).to_string()
        };
        let chars = |s: &str| s.encode_utf16().count();
        let mut json = with(views);
        if chars(&json) > SAVED_MAX_CHARS {
            let mut only = Map::new();
            only.insert(preset, answer);
            json = with(only);
        }
        if chars(&json) > SAVED_MAX_CHARS {
            return;
        }
        if self.host().keep(ANALYTICS_SAVED_KEY, &json) {
            self.0.st.borrow_mut().last_saved = self.now();
        }
    }

    /// `mode` "morph" lets the page glide the usage trend from the shape on screen to the new one.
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
        // the answer's shape is what the page now holds, whether or not its bytes moved (the trend box may have)
        {
            let mut s = self.0.st.borrow_mut();
            s.last_samples = Some(samples);
            s.last_size = size;
        }
        self.render_fresh();
        self.schedule_poll();
    }

    /// The header line: its words are served; only the relative "read 2m ago" moves between answers.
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

    /// While the server is still reading, the page reads again (`poll_delay`).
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
            if me.0.st.borrow().shown {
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

    /// The served answer for the page's state.
    async fn read_view(&self, force: bool) -> Result<Value, Box<Fail>> {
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
            )
            .await?;
        if r.as_object().is_some_and(|o| o.contains_key("head")) {
            Ok(r)
        } else {
            Err(Box::new(Fail::other("Unsupported analytics response.")))
        }
    }

    fn spawn_refresh(&self, force: bool, mode: &'static str, opts: Opts) {
        let me = self.clone();
        self.spawn(async move { me.refresh(force, mode, opts).await });
    }

    /// The analytics read of one refresh (`turn`): `fetching` is cleared when it lands only while `turn` still owns
    /// it, so a stale response never ends a newer fetch (R25 L2).
    async fn analytics_read(
        &self,
        turn: u64,
        force: bool,
        quiet: bool,
        range: &str,
        composed_key: &mut String,
    ) -> Result<Value, Box<Fail>> {
        {
            let mut s = self.0.st.borrow_mut();
            s.fetching = true;
            *composed_key = composition_key(s.dashboard.as_ref(), &self.host().display_zone());
            s.range_read = !quiet
                && s.answer
                    .as_ref()
                    .is_some_and(|a| a["facts"]["key"].as_str() != Some(range));
        }
        self.render_fresh();
        let result = self.read_view(force).await;
        let mut s = self.0.st.borrow_mut();
        if s.generation == turn {
            s.fetching = false;
            s.range_read = false;
        }
        result
    }

    /// Reads the served analytics view (and beside it the dashboard). A refresh (`force`) asks every provider first,
    /// then reads the view afresh. `silent`: a page-state read, no loading state; `poll`: a background poll, which
    /// keeps the words on a single failure; `side: false` reads the view only; `announce`: the header says
    /// "Refreshing".
    async fn refresh(&self, force: bool, mode: &'static str, opts: Opts) {
        if self.gone() {
            return;
        }
        self.clear("retry");
        let side = opts.side.unwrap_or(!(opts.silent || opts.poll));
        let announce = opts.announce.unwrap_or(force);
        let quiet = (opts.silent || opts.poll) && !force;
        let turn = {
            let mut s = self.0.st.borrow_mut();
            s.generation += 1;
            s.generation
        };
        if !quiet {
            self.loading(true, "");
        }
        let range = self.range_key();
        let sizes_at_read = {
            let mut s = self.0.st.borrow_mut();
            // another range's read failed: this range's read is under way, so the strip says "Updating"
            if !quiet && s.read_error.is_some() && s.read_error_range != range {
                s.read_error = None;
            }
            s.page.sizes.json()
        };
        let mut composed_key = String::new();
        // a refresh that reads the dashboard first is already after newer numbers: the strip says so from the start
        if force || side {
            self.0.st.borrow_mut().fetching = true;
            self.render_fresh();
        }
        // Superseded (or gone) while the dashboard read was in flight: this refresh's view request would only be
        // discarded by the generation check below, so it is never sent (Neon L2). `fetching` is cleared only when
        // this generation still owns it (gone, not superseded): the newer refresh set it for its own read (R25 L2).
        let stale = |me: &Analytics| me.generation() != turn || me.gone();
        let drop_stale = |me: &Analytics| {
            let mut s = me.0.st.borrow_mut();
            if s.generation == turn {
                s.fetching = false;
            }
        };
        let result = if force || side {
            // The view is composed with the dashboard (its hidden accounts and providers), so its read lands first:
            // composing beside it would send the previous dashboard and draw its rows (M4).
            self.read_side(force, if force { true } else { announce })
                .await;
            if stale(self) {
                drop_stale(self);
                return;
            }
            self.analytics_read(turn, force, quiet, &range, &mut composed_key)
                .await
        } else {
            self.analytics_read(turn, force, quiet, &range, &mut composed_key)
                .await
        };
        if self.generation() != turn || self.gone() {
            return;
        }
        self.arm_interval();
        let zone = self.host().display_zone();
        match result {
            Ok(r) if valid_answer(&r) => {
                {
                    let mut s = self.0.st.borrow_mut();
                    s.answer = Some(r);
                    s.restored = false;
                    // a dashboard read that landed while this view composed leaves the new answer already behind it
                    s.dashboard_dirty =
                        composition_key(s.dashboard.as_ref(), &zone) != composed_key;
                    s.answer_composition_key = Some(composed_key);
                    s.composed_sizes = Some(sizes_at_read);
                    s.read_error = None;
                }
                self.render_head();
                self.render(mode);
                self.save(false);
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
            // the held answer stays, now behind a dashboard read beside the failed composition
            let mut s = self.0.st.borrow_mut();
            if s.answer.is_some()
                && Some(composition_key(s.dashboard.as_ref(), &zone)) != s.answer_composition_key
            {
                s.dashboard_dirty = true;
            }
        }
        self.render("static");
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
        // numbers on screen: the strip says it could not update; with nothing on screen, the banner does
        let message = if error.message.is_empty() {
            "Unable to load account analytics."
        } else {
            error.message.as_str()
        };
        self.loading(false, if has_answer { "" } else { message });
    }

    /// The page comes on screen. A response that still covers the range and is younger than the refresh interval is
    /// drawn as it is; otherwise it is read now. Either way the dashboard beside it is read again first.
    fn enter(&self) {
        let (has, restored, dirty) = {
            let s = self.0.st.borrow();
            (s.answer.is_some(), s.restored, s.dashboard_dirty)
        };
        if has && !restored && dirty {
            self.spawn_refresh(false, "static", Opts::default());
            return;
        }
        // a first visit with answers kept in this browser draws them at once, said to be older, while it reads
        if !has && self.restore() {
            self.render_head();
            self.render("static");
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
                // the dashboard just read hides or shows accounts the held answer was not composed with: compose
                // again instead of redrawing its rows (M4), with the dashboard just read beside it (Neon L2)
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

    /// The dashboard changed elsewhere in the frame (an account hidden, shown or removed). While this tab is away, the
    /// dashboard is read again (once for a burst) so the page is current before it comes back on screen.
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
        // The served view holds one range: a different one is read, never re-drawn from the answer on screen.
        let held = self
            .0
            .st
            .borrow()
            .answer
            .as_ref()
            .and_then(|a| a["facts"]["key"].as_str().map(str::to_string));
        if retrying || held.as_deref() != Some(key.as_str()) {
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

    /// The dashboard's refresh interval: while the page is shown and the window is on screen, read again.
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

    /// The Analytics tab is on screen.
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

    /// Another tab is on screen: no reads or timers until it comes back (the newest answer is kept first).
    pub fn hide(&self) {
        self.0.st.borrow_mut().shown = false;
        if self.timer("save") {
            self.save(true);
        }
        for name in TIMERS {
            self.clear(name);
        }
    }

    /// The window came back on screen (an app resumed): read now if what is shown is old.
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

    /// One of the page's action kinds; false for one that isn't the page's. `done`, for a refresh, is called once its
    /// reads have answered or failed (the header's Refresh stops spinning then).
    pub fn act(&self, kind: &str, value: &str, done: Option<Box<dyn FnOnce()>>) -> bool {
        if self.0.st.borrow().stopped {
            return false;
        }
        if kind == "analytics-layout" {
            let changed = apply_layout(&mut self.0.st.borrow_mut().page, value);
            if changed {
                self.clear("layout");
                self.arm("layout", LAYOUT_SETTLE_MS, |me| {
                    // the charts are laid out in these pixels: the view's paths, focus charts and labels are composed
                    // for them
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
            // Every page-state change moves the composed view (blocks, words, paths): the server composes it again.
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

    /// Signed out (the page is gone): nothing more is read or sent.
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

    /// For tests and the kit: the page state and what is held.
    pub fn state(&self) -> Value {
        let s = self.0.st.borrow();
        json!({
            "range": s.page.range, "prov": s.page.prov, "shown": s.shown, "stopped": s.stopped,
            "hasPayload": s.answer.is_some(), "intervalSeconds": s.interval_seconds,
            // the chart boxes the page reported, and the ones the answer on screen was composed for (the kit waits
            // for the two to agree before it measures a chart)
            "sizes": s.page.sizes.json(),
            "composedSizes": s.composed_sizes.clone().unwrap_or(Value::Null),
        })
    }
}

/// `URLSearchParams`' value encoding for the few words a query here carries.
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
