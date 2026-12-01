//! Owns the signed-in dashboard's requests, actions and timers for one frame.

mod accounts;
mod opens;

use super::{DashCtx, Note, deliver, e2e, facts_call, hook_toast};
use crate::{
    Page,
    accounts::{controller as accounts_core, settings, update},
    api, page_actions, session,
    session::words::{LIFETIME_KEY, SEEN_KEY, SESSION_KEY, Transport, transport_of},
};
use leptos::prelude::*;
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque},
    future::poll_fn,
    rc::Rc,
    task::{Poll, Waker},
    time::Duration,
};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::JsFuture;

const OFFER_KEY: &str = "aac.homeServerView";
const NO_HOME_OFFER: &str =
    "Home needs the server's account view, and this server does not offer it. Reload the app.";
const PROFILES: &str = "/api/claude/desktop-profiles";

#[derive(Clone)]
pub(super) struct Dashboard(Rc<Inner>);

struct Inner {
    dash: DashCtx,
    note: Box<dyn Fn(Note)>,
    abort: Option<web_sys::AbortController>,
    state: RefCell<State>,
    platform: &'static str,
    username: String,
    host: String,
    origin: String,
    transport: Transport,
}

struct State {
    page: Page,
    stopped: bool,
    online: bool,
    busy: bool,
    check: Value,
    data: Value,
    profiles: Vec<Value>,
    antigravity: Value,
    home_offered: bool,
    offer_seen: bool,
    drawn_home: String,
    home_refusal: String,
    generation: u64,
    refreshing: bool,
    facts: Option<JsValue>,
    seconds: u32,
    interval_known: bool,
    usage_timer: Option<IntervalHandle>,
    intervals: Vec<IntervalHandle>,
    hint_timer: Option<TimeoutHandle>,
    details_id: String,
    details_open: bool,
    details_asked: u64,
    update_job: Value,
    update_revision: u64,
    update_reading: bool,
    update_retry: bool,
    update_completion: String,
    update_timer: Option<TimeoutHandle>,
    session_hours: i64,
    requests: Requests,
    accounts: accounts_core::Controller,
    accounts_queue: VecDeque<(&'static str, Value)>,
    accounts_running: bool,
    accounts_timers: HashMap<String, TimeoutHandle>,
    later: HashMap<u64, TimeoutHandle>,
    next_timer: u64,
    opens: HashMap<String, opens::Entry>,
    pushed: HashMap<&'static str, String>,
    seen_sign_in_needs: HashSet<String>,
    logging_out: bool,
    display_mode: Option<DisplayMode>,
}

type DisplayMode = (web_sys::MediaQueryList, Closure<dyn FnMut(web_sys::Event)>);

/// Session-rotating writes wait for existing calls, and hold new calls until the cookie has changed.
#[derive(Default)]
struct Requests {
    running: usize,
    rotating: bool,
    waiters: Vec<Waker>,
}

struct RequestGuard<'a> {
    dashboard: &'a Dashboard,
    rotating: bool,
    running: bool,
}

impl Drop for RequestGuard<'_> {
    fn drop(&mut self) {
        let mut state = self.dashboard.0.state.borrow_mut();
        let requests = &mut state.requests;
        if self.running {
            requests.running -= 1;
        }
        if self.rotating {
            requests.rotating = false;
        }
        for waiter in std::mem::take(&mut requests.waiters) {
            waiter.wake();
        }
    }
}

#[derive(Debug)]
struct RequestError {
    status: u16,
    payload: Value,
    network: bool,
    message: String,
}
impl RequestError {
    fn other(message: impl Into<String>) -> Self {
        Self {
            status: 0,
            payload: Value::Null,
            network: false,
            message: message.into(),
        }
    }
}

fn now() -> f64 {
    js_sys::Date::now()
}
fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}
fn storage() -> Option<web_sys::Storage> {
    window().local_storage().ok().flatten()
}
fn stored(key: &str) -> Option<String> {
    storage()?.get_item(key).ok().flatten()
}
fn store(key: &str, value: Option<&str>) {
    if let Some(storage) = storage() {
        let _ = match value {
            Some(value) => storage.set_item(key, value),
            None => storage.remove_item(key),
        };
    }
}
fn uri(value: &str) -> String {
    js_sys::encode_uri_component(value).into()
}
fn platform_name(platform: &str) -> &'static str {
    if platform == "windows" {
        "Windows"
    } else {
        "Mac"
    }
}
fn spawn(future: impl std::future::Future<Output = ()> + 'static) {
    leptos::task::spawn_local(future);
}
fn call_js(target: &JsValue, method: &str, args: &[JsValue]) -> Option<JsValue> {
    let function = js_sys::Reflect::get(target, &method.into())
        .ok()?
        .dyn_into::<js_sys::Function>()
        .ok()?;
    let list = js_sys::Array::new();
    for arg in args {
        list.push(arg);
    }
    function.apply(target, &list).ok()
}
fn valid_dashboard(data: &Value) -> bool {
    data["schemaVersion"].as_u64() == Some(1) && data["accounts"].is_array()
}
fn offers_home(data: &Value) -> bool {
    data["server"]["views"]
        .as_array()
        .is_some_and(|views| views.iter().any(|v| v == "home"))
}

impl Dashboard {
    pub(super) fn new(dash: DashCtx, page: Page, note: impl Fn(Note) + 'static) -> Self {
        let location = window().location();
        let navigator = window().navigator();
        let agent = navigator
            .user_agent()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let (check, username) = session::dashboard_session();
        Self(Rc::new(Inner {
            dash,
            note: Box::new(note),
            abort: web_sys::AbortController::new().ok(),
            platform: if agent.contains("windows") {
                "windows"
            } else {
                "mac"
            },
            username,
            host: location.host().unwrap_or_default(),
            origin: location.origin().unwrap_or_default(),
            transport: transport_of(
                &location.protocol().unwrap_or_default(),
                &location.hostname().unwrap_or_default(),
            ),
            state: RefCell::new(State {
                page,
                stopped: false,
                online: navigator.on_line(),
                busy: false,
                check,
                data: Value::Null,
                profiles: Vec::new(),
                antigravity: Value::Null,
                home_offered: stored(OFFER_KEY).as_deref() == Some("1"),
                offer_seen: false,
                drawn_home: String::new(),
                home_refusal: String::new(),
                generation: 0,
                refreshing: false,
                facts: None,
                seconds: 60,
                interval_known: false,
                usage_timer: None,
                intervals: Vec::new(),
                hint_timer: None,
                details_id: String::new(),
                details_open: false,
                details_asked: 0,
                update_job: Value::Null,
                update_revision: 0,
                update_reading: false,
                update_retry: false,
                update_completion: String::new(),
                update_timer: None,
                session_hours: stored(LIFETIME_KEY)
                    .and_then(|s| s.parse().ok())
                    .unwrap_or_default(),
                requests: Requests::default(),
                accounts: accounts_core::Controller::new(crate::accounts::view::Clock::browser(
                    now(),
                    "",
                )),
                accounts_queue: VecDeque::new(),
                accounts_running: false,
                accounts_timers: HashMap::new(),
                later: HashMap::new(),
                next_timer: 0,
                opens: HashMap::new(),
                pushed: HashMap::new(),
                seen_sign_in_needs: HashSet::new(),
                logging_out: false,
                display_mode: None,
            }),
        }))
    }

    pub(super) fn start(&self) {
        self.watch_display_mode();
        let dashboard = self.clone();
        spawn(async move { dashboard.boot().await });
    }

    async fn boot(&self) {
        let needs_check = self.0.state.borrow().check.is_null();
        if needs_check {
            self.refresh_auth_check().await;
        } else {
            let dashboard = self.clone();
            spawn(async move {
                dashboard.refresh_auth_check().await;
                dashboard.render_accounts();
            });
        }
        if self.stopped() {
            return;
        }
        if self.0.state.borrow().check["authenticated"] == true {
            let dashboard = self.clone();
            spawn(async move {
                if let Ok(setup) = dashboard.get("/api/auth/setup").await {
                    dashboard.learn_lifetime(&setup["sessionTimeoutHours"]);
                    dashboard.render_accounts();
                }
            });
        }
        if !self.open_access() {
            self.poll_updates();
        }
        self.load_settings().await;
        self.refresh(false, false).await;
        if self.stopped() {
            return;
        }
        if !self.open_access() {
            self.accounts(
                "migrate",
                json!({"storage": stored(accounts_core::LEGACY_HIDDEN_KEY)}),
            );
            if self.0.state.borrow().page == Page::Accounts {
                self.accounts("loadAll", Value::Null);
            }
        }
        let (seconds, known) = {
            let state = self.0.state.borrow();
            (state.seconds, state.interval_known)
        };
        self.apply_interval(seconds, known);
        self.interval(3_000, |d| {
            if text(&d.0.state.borrow().update_job, "state") == "running" {
                d.poll_updates();
            }
        });
        self.interval(30_000, |d| {
            if text(&d.0.state.borrow().update_job, "state") != "running" {
                d.poll_updates();
            }
        });
        self.interval(15_000, |d| {
            if !d.0.state.borrow().refreshing {
                d.render_chrome(false);
            }
        });
        self.interval(60_000, |d| {
            let quiet = {
                let state = d.0.state.borrow();
                !state.refreshing && !state.busy
            };
            if quiet {
                d.render();
            }
        });
    }

    pub(super) fn page(&self, page: Page) {
        let previous = {
            let mut state = self.0.state.borrow_mut();
            std::mem::replace(&mut state.page, page)
        };
        if previous != page && !page.reads_dashboard() {
            self.close_details(true);
        }
        if previous != page && page == Page::Accounts {
            self.render_accounts();
            if !self.open_access() {
                self.accounts("loadAll", Value::Null);
                self.poll_updates();
            }
        }
    }

    pub(super) fn act(&self, kind: &str, value: &str) -> bool {
        if self.stopped()
            || !page_actions::PAGE_ACTIONS.contains(&kind)
            || kind.starts_with("analytics-")
        {
            return false;
        }
        if kind == "details" {
            super::DETAILS_ASKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.ask_details(Some(value));
        } else if kind == "details-closed" {
            self.close_details(true);
        } else {
            self.run(kind, value, Vec::new());
        }
        true
    }

    pub(super) fn command(&self, kind: &str, done: Vec<crate::refreshing::Done>) {
        if self.stopped() || !page_actions::FRAME_COMMANDS.contains(&kind) {
            for done in done {
                done.finished();
            }
            return;
        }
        self.run(kind, "", done);
    }

    fn run(&self, kind: &str, value: &str, done: Vec<crate::refreshing::Done>) {
        if accounts_core::handles(kind) {
            self.accounts("handle", json!({"action": kind,"value": value}));
            return;
        }
        let this = self.clone();
        let (kind, value) = (kind.to_owned(), value.to_owned());
        spawn(async move {
            let result = if kind == "install-app" {
                this.prompt_install().await;
                this.render_accounts();
                Ok(())
            } else if this.stopped() || this.0.state.borrow().busy {
                Ok(())
            } else {
                this.run_action(&kind, &value).await
            };
            if let Err(error) = result {
                if kind == "refresh-interval" {
                    this.show_interval();
                }
                this.failure("That did not work", &error.message);
            }
            for done in done {
                done.finished();
            }
        });
    }

    pub(super) fn stopped(&self) -> bool {
        self.0.state.borrow().stopped
    }
    fn open_access(&self) -> bool {
        self.0.state.borrow().check["accessMode"] == "open"
    }

    pub(super) fn stop(&self) {
        let mut state = self.0.state.borrow_mut();
        if state.stopped {
            return;
        }
        state.stopped = true;
        if let Some(abort) = &self.0.abort {
            abort.abort();
        }
        for waiter in std::mem::take(&mut state.requests.waiters) {
            waiter.wake();
        }
        for timer in std::mem::take(&mut state.intervals) {
            timer.clear();
        }
        if let Some(timer) = state.usage_timer.take() {
            timer.clear();
        }
        for timer in [state.hint_timer.take(), state.update_timer.take()]
            .into_iter()
            .flatten()
        {
            timer.clear();
        }
        for (_, timer) in state.accounts_timers.drain() {
            timer.clear();
        }
        for (_, timer) in state.later.drain() {
            timer.clear();
        }
        for (_, entry) in state.opens.drain() {
            entry.clear_timer();
        }
        if let Some((query, listener)) = state.display_mode.take() {
            let _ = query
                .remove_event_listener_with_callback("change", listener.as_ref().unchecked_ref());
        }
        state.accounts_queue.clear();
        let _ = state.accounts.command("reset", &Value::Null);
        state.data = Value::Null;
    }

    pub(super) fn accounts_changed(&self) {
        if self.stopped() || self.0.state.borrow().hint_timer.is_some() {
            return;
        }
        let timer = self.after(250, |dashboard| {
            dashboard.0.state.borrow_mut().hint_timer = None;
            spawn(async move { dashboard.refresh(false, true).await });
        });
        self.0.state.borrow_mut().hint_timer = timer;
    }

    fn after(&self, ms: u32, f: impl FnOnce(Dashboard) + 'static) -> Option<TimeoutHandle> {
        let weak = Rc::downgrade(&self.0);
        set_timeout(
            move || {
                if let Some(inner) = weak.upgrade() {
                    let dashboard = Dashboard(inner);
                    if !dashboard.stopped() {
                        f(dashboard);
                    }
                }
            },
            Duration::from_millis(ms.into()),
        )
        .ok()
    }

    fn repeat(&self, ms: u32, f: impl Fn(&Dashboard) + 'static) -> Option<IntervalHandle> {
        let weak = Rc::downgrade(&self.0);
        set_interval(
            move || {
                if let Some(inner) = weak.upgrade() {
                    let dashboard = Dashboard(inner);
                    if !dashboard.stopped() {
                        f(&dashboard);
                    }
                }
            },
            Duration::from_millis(ms.into()),
        )
        .ok()
    }

    fn interval(&self, ms: u32, f: impl Fn(&Dashboard) + 'static) {
        if let Some(timer) = self.repeat(ms, f) {
            self.0.state.borrow_mut().intervals.push(timer);
        }
    }

    fn emit(&self, key: &'static str, json: String) {
        if !self.stopped() {
            deliver(&self.0.dash, key, json, super::FOLLOW_DASHBOARD);
        }
    }

    fn push(&self, key: &'static str, json: String) {
        let mut state = self.0.state.borrow_mut();
        if state.stopped || state.pushed.get(key) == Some(&json) {
            return;
        }
        state.pushed.insert(key, json.clone());
        drop(state);
        self.emit(key, json);
    }

    fn toast(&self, kind: &str, title: &str, body: &str, ms: u32) {
        if self.stopped() {
            return;
        }
        if e2e() {
            hook_toast(kind, title, body);
        }
        (self.0.note)(Note::Toast(
            kind.into(),
            title.into(),
            body.into(),
            ms as i32,
        ));
    }

    fn failure(&self, title: &str, body: &str) {
        self.toast("err", title, body, 6400);
    }

    fn busy(&self, busy: bool) {
        self.0.state.borrow_mut().busy = busy;
        self.emit("busy", busy.to_string());
    }

    async fn send(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
        headers: &[(&str, &str)],
    ) -> Result<(u16, Value), RequestError> {
        let rotates = method == "POST"
            && matches!(
                path,
                "/api/auth/password"
                    | "/api/auth/sessions/revoke-others"
                    | "/api/auth/devices/revoke-all"
            );
        let mut guard = RequestGuard {
            dashboard: self,
            rotating: false,
            running: false,
        };
        let admitted = poll_fn(|cx| {
            let mut state = self.0.state.borrow_mut();
            if state.stopped {
                return Poll::Ready(false);
            }
            let requests = &mut state.requests;
            if rotates && !requests.rotating {
                requests.rotating = true;
                guard.rotating = true;
            }
            let ready = if guard.rotating {
                requests.running == 0
            } else {
                !requests.rotating
            };
            if !ready {
                if !requests.waiters.iter().any(|w| w.will_wake(cx.waker())) {
                    requests.waiters.push(cx.waker().clone());
                }
                return Poll::Pending;
            }
            requests.running += 1;
            guard.running = true;
            Poll::Ready(true)
        })
        .await;
        if !admitted {
            return Err(RequestError::other("This page has signed out."));
        }
        let signal = self.0.abort.as_ref().map(web_sys::AbortController::signal);
        let response = api::send_dashboard(
            method,
            path,
            body.map(|v| v.to_string()),
            headers,
            signal.as_ref(),
        )
        .await;
        drop(guard);
        if self.stopped() {
            return Err(RequestError::other("This page has signed out."));
        }
        let reply = match response {
            Ok(reply) => reply,
            Err(error) => {
                let network = error == api::FetchError::Offline;
                if network {
                    self.online(false);
                }
                return Err(RequestError {
                    network,
                    ..RequestError::other(if network {
                        "The dashboard did not answer.".into()
                    } else {
                        error.sentence()
                    })
                });
            }
        };
        self.online(true);
        let payload = serde_json::from_str::<Value>(&reply.text).unwrap_or_default();
        if (200..300).contains(&reply.status) {
            return Ok((reply.status, payload));
        }
        let code = text(&payload, "code");
        if reply.status == 401
            && !self.open_access()
            && matches!(code, "" | "auth_required" | "session_revoked")
        {
            self.signed_out("expired", (code == "session_revoked").then_some("revoked"));
        }
        let message = payload["error"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| format!("Request failed ({}).", reply.status));
        Err(RequestError {
            status: reply.status,
            payload,
            network: false,
            message,
        })
    }

    async fn get(&self, path: &str) -> Result<Value, RequestError> {
        self.send("GET", path, None, &[])
            .await
            .map(|(_, payload)| payload)
    }

    pub(super) fn online(&self, online: bool) {
        let changed = {
            let mut state = self.0.state.borrow_mut();
            std::mem::replace(&mut state.online, online) != online
        };
        if changed && online {
            self.render_chrome(false);
        }
    }

    async fn facts(&self) -> Option<JsValue> {
        if let Some(facts) = self.0.state.borrow().facts.clone() {
            return Some(facts);
        }
        if self.stopped() {
            return None;
        }
        let load = call_js(window().as_ref(), "aacLoadTimeFormat", &[])?
            .dyn_into::<js_sys::Promise>()
            .ok()?;
        let module = JsFuture::from(load).await.ok()?;
        if self.stopped() {
            return None;
        }
        self.0.state.borrow_mut().facts = Some(module.clone());
        Some(module)
    }

    fn zone(&self) -> String {
        self.0
            .state
            .borrow()
            .facts
            .as_ref()
            .and_then(|facts| facts_call(facts, "getDisplayTimeZone", &[]))
            .and_then(|zone| zone.as_str().map(str::to_owned))
            .unwrap_or_else(|| "America/New_York".into())
    }

    async fn set_zone(&self, zone: &str) {
        if let Some(facts) = self.facts().await {
            call_js(&facts, "setDisplayTimeZone", &[zone.into()]);
        }
    }

    async fn view_context(&self) -> Result<String, RequestError> {
        let Some(facts) = self.facts().await else {
            return Err(RequestError::other(
                "This page could not prove its own time formats.",
            ));
        };
        let json = json!({
            "now": now() as i64, "platform": self.0.platform,
            "intervalSeconds": self.0.state.borrow().seconds,
            "username": self.0.username, "host": self.0.host,
        })
        .to_string();
        let context = super::home_context(&json, &facts);
        if context.is_empty() {
            return Err(RequestError::other(
                "This page could not prove its own time formats.",
            ));
        }
        Ok(uri(&context))
    }

    async fn refresh(&self, force: bool, restart: bool) {
        let mut restart = restart;
        let mut force = force;
        loop {
            let (generation, offered, seen) = {
                let mut state = self.0.state.borrow_mut();
                if state.stopped || (state.refreshing && !force && !restart) {
                    return;
                }
                state.generation += 1;
                state.refreshing = true;
                (state.generation, state.home_offered, state.offer_seen)
            };
            self.render_chrome(true);
            let answer = self.read_dashboard(generation, offered, force).await;
            {
                let mut state = self.0.state.borrow_mut();
                if state.stopped || generation != state.generation {
                    return;
                }
                state.refreshing = false;
            }
            let (next, profiles, antigravity, home) = match answer {
                Ok(answer) => answer,
                Err(error) => {
                    self.failure(
                        "Refresh failed",
                        &format!("{} The last received readings stay visible.", error.message),
                    );
                    self.render_chrome(false);
                    return;
                }
            };
            let offered_now = offers_home(&next);
            let served = home.is_some();
            let seconds = next["settings"]["refreshIntervalSeconds"]
                .as_u64()
                .and_then(|s| u32::try_from(s).ok());
            {
                let mut state = self.0.state.borrow_mut();
                state.home_offered = offered_now;
                state.offer_seen = true;
                state.home_refusal = home
                    .as_ref()
                    .map(|home| text(home, "decline").to_owned())
                    .unwrap_or_default();
                if let Some(home) = home {
                    state.drawn_home =
                        if home["view"]["version"] == aac_api::home::HOME_VIEW_VERSION {
                            home["view"].to_string()
                        } else {
                            String::new()
                        };
                }
                if !offered_now || !state.home_refusal.is_empty() {
                    state.drawn_home.clear();
                }
                if let Some(profiles) = profiles {
                    state.profiles = profiles;
                }
                if !antigravity.is_null() {
                    state.antigravity = antigravity;
                }
                state.data = next.clone();
                state.accounts.command("dashboard", &json!({"data": next}));
            }
            store(OFFER_KEY, offered_now.then_some("1"));
            store(SEEN_KEY, Some(&(now() as i64).to_string()));
            if let Some(seconds) = seconds {
                self.apply_interval(seconds, true);
            }
            self.render();
            if self.0.state.borrow().page == Page::Accounts && !self.open_access() {
                self.accounts("loadRegistry", Value::Null);
            }
            self.render_chrome(false);
            // The first legacy read discovers the offer. Ask once at once, without waiting for the periodic read.
            if seen || served || !offered_now {
                return;
            }
            restart = true;
            force = false;
        }
    }

    async fn read_dashboard(
        &self,
        generation: u64,
        offered: bool,
        force: bool,
    ) -> Result<DashboardAnswer, RequestError> {
        let query = format!("platform={}&refresh={force}", self.0.platform);
        if offered {
            let context = self.view_context().await?;
            let answer = self
                .send(
                    "GET",
                    &format!("/api/views/home?{query}"),
                    None,
                    &[("X-AAC-Home-Context", &context)],
                )
                .await;
            match answer {
                Ok((_, home)) => {
                    let dashboard = &home["dashboard"];
                    if home["schemaVersion"] != 1 || !valid_dashboard(dashboard) {
                        return Err(RequestError::other(
                            "Unsupported account dashboard response.",
                        ));
                    }
                    return Ok((
                        dashboard.clone(),
                        home["profiles"].as_array().cloned(),
                        home["antigravity"].clone(),
                        Some(home),
                    ));
                }
                Err(error) if self.stopped() || error.network || error.status == 401 => {
                    return Err(error);
                }
                Err(_) => {
                    let mut state = self.0.state.borrow_mut();
                    if state.generation == generation {
                        state.home_offered = false;
                        store(OFFER_KEY, None);
                    }
                }
            }
        }
        let dashboard_path = format!("/api/accounts/dashboard?{query}");
        let (dashboard, (profiles, antigravity)) = join(
            self.get(&dashboard_path),
            join(self.get(PROFILES), self.get("/api/antigravity/profiles")),
        )
        .await;
        let dashboard = dashboard?;
        if !valid_dashboard(&dashboard) {
            return Err(RequestError::other(
                "Unsupported account dashboard response.",
            ));
        }
        Ok((
            dashboard,
            profiles
                .ok()
                .and_then(|list| list["profiles"].as_array().cloned()),
            antigravity.unwrap_or_default(),
            None,
        ))
    }

    fn render(&self) {
        let (notices, refusal, home) = {
            let mut state = self.0.state.borrow_mut();
            if state.stopped || state.data.is_null() {
                return;
            }
            let notices =
                aac_views::home::details::sign_in_notices(&state.data).collect::<Vec<_>>();
            let notices = notices
                .into_iter()
                .filter(|(id, _, _)| state.seen_sign_in_needs.insert(id.clone()))
                .collect::<Vec<_>>();
            let refusal =
                if state.offer_seen && !state.home_offered && state.home_refusal.is_empty() {
                    NO_HOME_OFFER.to_owned()
                } else {
                    state.home_refusal.clone()
                };
            (notices, refusal, state.drawn_home.clone())
        };
        for (_, title, body) in notices {
            self.toast("err", &title, &body, 20_000);
        }
        batch(|| {
            self.push("home-refusal", refusal);
            self.push("dashboard", home);
        });
        self.ask_details(None);
        self.render_accounts();
    }

    fn render_chrome(&self, refreshing: bool) {
        let state = self.0.state.borrow();
        if state.stopped || (state.data.is_null() && !refreshing) {
            return;
        }
        let mut chrome = aac_views::home::chrome_view(
            now() as i64,
            &self.0.username,
            &self.0.host,
            &state.data,
            refreshing,
        );
        if !state.online && !refreshing && chrome.status_lead == "Updated" {
            chrome.status_lead = "Offline".into();
        }
        drop(state);
        self.push("chrome", json!({
            "statusLead": chrome.status_lead, "statusStrong": chrome.status_strong, "statusMore": chrome.status_more
        }).to_string());
    }

    fn ask_details(&self, id: Option<&str>) {
        let initial = id.is_some();
        let (id, at, asked) = {
            let mut state = self.0.state.borrow_mut();
            if let Some(id) = id {
                state.details_id = id.into();
            }
            if state.stopped || state.details_id.is_empty() {
                return;
            }
            state.details_asked += 1;
            (
                state.details_id.clone(),
                text(&state.data, "updatedAt").to_owned(),
                state.details_asked,
            )
        };
        let this = self.clone();
        spawn(async move {
            let reply = this.read_details(&id, &at).await;
            let first = {
                let mut state = this.0.state.borrow_mut();
                if state.stopped
                    || asked != state.details_asked
                    || state.details_id != id
                    || text(&state.data, "updatedAt") != at
                {
                    return;
                }
                match &reply {
                    Ok(_) => !std::mem::replace(&mut state.details_open, true),
                    Err(_) => false,
                }
            };
            match reply {
                Ok(view) => {
                    if first {
                        crate::overlay_history::push();
                    }
                    this.emit("details", view);
                }
                Err(error) if initial => {
                    this.close_details(true);
                    this.failure("Details unavailable", &error.message);
                }
                Err(_) => {}
            }
        });
    }

    async fn read_details(&self, id: &str, at: &str) -> Result<String, RequestError> {
        if at.is_empty() {
            return Err(RequestError::other(
                "Refresh to read this account's Details.",
            ));
        }
        let context = self.view_context().await?;
        let path = format!(
            "/api/views/details?platform={}&id={}&at={}",
            self.0.platform,
            uri(id),
            uri(at)
        );
        let (_, view) = self
            .send("GET", &path, None, &[("X-AAC-Home-Context", &context)])
            .await?;
        let json = view.to_string();
        if crate::details::parse(&json).is_some_and(|v| v.id == id) {
            Ok(json)
        } else {
            Err(RequestError::other(
                "The dashboard could not provide this account's Details. Refresh to try again.",
            ))
        }
    }

    pub(super) fn close_details(&self, consume: bool) -> bool {
        let was_open = {
            let mut state = self.0.state.borrow_mut();
            state.details_id.clear();
            std::mem::take(&mut state.details_open)
        };
        if was_open {
            self.emit("details", String::new());
            if consume {
                crate::overlay_history::consume();
            }
        }
        was_open
    }

    fn show_interval(&self) {
        let state = self.0.state.borrow();
        let value =
            json!({"seconds": state.seconds, "confirmed": state.interval_known}).to_string();
        drop(state);
        self.emit("refresh-interval", value);
    }

    fn apply_interval(&self, seconds: u32, confirmed: bool) {
        if !(30..=3600).contains(&seconds) || self.stopped() {
            return;
        }
        let prior_timer = {
            let mut state = self.0.state.borrow_mut();
            state.seconds = seconds;
            state.interval_known = confirmed;
            state.usage_timer.take()
        };
        if let Some(timer) = prior_timer {
            timer.clear();
        }
        self.show_interval();
        self.render_accounts();
        let timer = self.repeat(seconds * 1000, |d| {
            if !d.0.state.borrow().busy {
                let d = d.clone();
                spawn(async move {
                    d.refresh(false, false).await;
                });
            }
        });
        self.0.state.borrow_mut().usage_timer = timer;
    }

    async fn load_settings(&self) {
        if self.open_access() {
            return;
        }
        let (settings, prefs) = join(
            self.get("/api/accounts/settings"),
            self.get("/api/accounts/preferences"),
        )
        .await;
        if self.stopped() {
            return;
        }
        if let Some(seconds) = settings
            .ok()
            .and_then(|s| s["refreshIntervalSeconds"].as_u64())
            .and_then(|s| u32::try_from(s).ok())
        {
            self.apply_interval(seconds, true);
        }
        if let Ok(prefs) = prefs
            && let Some(zone) = prefs["timeZone"].as_str()
        {
            self.set_zone(zone).await;
        }
    }

    fn learn_lifetime(&self, hours: &Value) {
        if let Some(hours) = hours.as_i64().filter(|hours| *hours > 0) {
            self.0.state.borrow_mut().session_hours = hours;
            session::learn_dashboard_lifetime(hours);
        }
    }

    async fn refresh_auth_check(&self) {
        if let Ok(check) = self.get("/api/auth/check").await
            && check.is_object()
        {
            self.0.state.borrow_mut().check = check;
        }
    }

    fn signed_out(&self, state: &str, reason: Option<&str>) {
        if self.stopped() {
            return;
        }
        self.close_details(true);
        self.stop();
        let _ = self.0.dash.live.try_set(false);
        (self.0.note)(Note::SignedOut(state.into(), reason.map(str::to_owned)));
    }

    pub(super) fn sign_out(&self) {
        {
            let mut state = self.0.state.borrow_mut();
            if state.logging_out || state.stopped {
                return;
            }
            state.logging_out = true;
        }
        self.accounts("signinBusy", json!({"busy":"logout"}));
        let this = self.clone();
        spawn(async move {
            let result = this
                .send("POST", "/api/auth/logout", Some(json!({})), &[])
                .await;
            if this.stopped() {
                return;
            }
            this.0.state.borrow_mut().logging_out = false;
            match result {
                Ok(_) => this.signed_out("default", None),
                Err(error) if error.payload["code"] == "session_revoked" => {
                    this.signed_out("default", None)
                }
                Err(error) => {
                    this.accounts("signinBusy", json!({"busy":""}));
                    let banner = session::words::sign_out_failure(
                        error.network,
                        (error.status != 0).then_some(error.status),
                        error.payload["code"].as_str(),
                    );
                    this.failure(&banner.title, &banner.body);
                }
            }
        });
    }

    fn show_update(&self, done: bool) {
        let value = json!({"job": self.0.state.borrow().update_job, "done": done}).to_string();
        self.emit("update", value);
        self.render_accounts();
    }

    pub(super) fn poll_updates(&self) {
        let (revision, running_id) = {
            let mut state = self.0.state.borrow_mut();
            if state.stopped || state.update_reading || state.check["accessMode"] == "open" {
                return;
            }
            state.update_reading = true;
            let job = &state.update_job;
            let running = (job["state"] == "running").then(|| text(job, "id").to_owned());
            (state.update_revision, running)
        };
        let this = self.clone();
        spawn(async move {
            let result = this.get("/api/app-updates/status").await;
            let done = {
                let mut state = this.0.state.borrow_mut();
                state.update_reading = false;
                if state.stopped || revision != state.update_revision {
                    return;
                }
                let Ok(result) = result else {
                    return;
                };
                state.update_job = result["job"].clone();
                let id = running_id.filter(|id| {
                    !id.is_empty()
                        && state.update_job["id"] == *id
                        && state.update_job["state"] != "running"
                        && state.update_completion != *id
                });
                id.map(|id| {
                    state.update_completion = id;
                    state.update_job.clone()
                })
            };
            if let Some(job) = done {
                let (kind, title, body) = update_notice(&job);
                this.toast(kind, title, &body, 7000);
                if let Some(timer) = this.0.state.borrow_mut().update_timer.take() {
                    timer.clear();
                }
                this.show_update(true);
                let timer = this.after(2000, |d| {
                    d.0.state.borrow_mut().update_timer = None;
                    d.show_update(false);
                });
                this.0.state.borrow_mut().update_timer = timer;
            } else if this.0.state.borrow().update_timer.is_none() {
                this.show_update(false);
            }
        });
    }

    async fn run_action(&self, action: &str, value: &str) -> Result<(), RequestError> {
        match action {
            "refresh" => self.refresh(true, false).await,
            "launch" => self.launch(value).await?,
            "refresh-interval" => {
                let Some(seconds) = parse_interval(value).filter(|s| (30..=3600).contains(s))
                else {
                    return Ok(());
                };
                self.busy(true);
                let result = self
                    .send(
                        "PUT",
                        "/api/accounts/settings",
                        Some(json!({"refreshIntervalSeconds": seconds})),
                        &[],
                    )
                    .await;
                self.busy(false);
                if let Some(saved) = result?.1["refreshIntervalSeconds"]
                    .as_u64()
                    .and_then(|s| u32::try_from(s).ok())
                {
                    self.apply_interval(saved, true);
                    self.toast(
                        "ok",
                        "Refresh interval saved",
                        &format!("Usage refreshes every {}.", settings::interval_label(saved)),
                        4800,
                    );
                }
            }
            "update-apps" | "update-retry" | "update-cancel" => {
                let retry = action == "update-retry";
                if retry && self.0.state.borrow().update_retry {
                    return Ok(());
                }
                if retry {
                    self.0.state.borrow_mut().update_retry = true;
                    self.busy(true);
                }
                let path = match action {
                    "update-apps" => "/api/app-updates/start",
                    "update-retry" => "/api/app-updates/retry",
                    _ => "/api/app-updates/cancel",
                };
                let result = self.send("POST", path, Some(json!({})), &[]).await;
                if retry {
                    self.0.state.borrow_mut().update_retry = false;
                    self.busy(false);
                }
                let job = match result {
                    Ok((_, body)) => body["job"].clone(),
                    Err(error)
                        if action != "update-cancel"
                            && error.status == 409
                            && accept_update_conflict(&error.payload["job"], retry) =>
                    {
                        error.payload["job"].clone()
                    }
                    Err(error) => return Err(error),
                };
                {
                    let mut state = self.0.state.borrow_mut();
                    state.update_revision += 1;
                    state.update_job = job;
                }
                self.show_update(false);
            }
            _ => {}
        }
        Ok(())
    }

    fn install_row(&self) -> &'static str {
        let navigator = window().navigator();
        let agent = navigator
            .user_agent()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let standalone = self
            .0
            .state
            .borrow()
            .display_mode
            .as_ref()
            .is_some_and(|(q, _)| q.matches())
            || js_sys::Reflect::get(navigator.as_ref(), &"standalone".into())
                .ok()
                .and_then(|v| v.as_bool())
                == Some(true);
        let deferred = js_sys::Reflect::get(window().as_ref(), &"__aacInstallPrompt".into())
            .is_ok_and(|v| v.is_object());
        install_row(standalone, deferred, &agent, navigator.max_touch_points())
    }

    fn watch_display_mode(&self) {
        let Some(query) = window()
            .match_media("(display-mode: standalone)")
            .ok()
            .flatten()
        else {
            return;
        };
        let weak = Rc::downgrade(&self.0);
        let listener = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
            if let Some(inner) = weak.upgrade() {
                Dashboard(inner).render_accounts();
            }
        });
        if query
            .add_event_listener_with_callback("change", listener.as_ref().unchecked_ref())
            .is_ok()
        {
            self.0.state.borrow_mut().display_mode = Some((query, listener));
        }
    }

    pub(super) fn install_changed(&self) {
        self.render_accounts();
    }

    async fn prompt_install(&self) {
        if self.stopped() {
            return;
        }
        let win = window();
        let key = JsValue::from_str("__aacInstallPrompt");
        if let Ok(prompt) = js_sys::Reflect::get(&win, &key) {
            let _ = js_sys::Reflect::set(&win, &key, &JsValue::NULL);
            if let Some(promise) =
                call_js(&prompt, "prompt", &[]).and_then(|v| v.dyn_into::<js_sys::Promise>().ok())
            {
                let _ = JsFuture::from(promise).await;
            }
        }
    }

    /// A kit hook for lifecycle and action assertions, only installed on an e2e address.
    pub(super) fn install_test_hook(&self, id: u64) {
        let api = js_sys::Object::new();
        let weak = Rc::downgrade(&self.0);
        let state = Closure::<dyn Fn() -> JsValue>::new(move || {
            let view = weak.upgrade().map(|inner| {
                let state = inner.state.borrow();
                json!({"started": true, "stopped": state.stopped, "authenticated": !state.stopped,
                    "busy": state.busy, "currentPage": state.page.id(), "openDetailsId": state.details_id,
                    "refreshIntervalSeconds": state.seconds, "hasData": !state.data.is_null()})
            }).unwrap_or_else(|| json!({"started":true,"stopped":true,"authenticated":false}));
            js_sys::JSON::parse(&view.to_string()).unwrap_or(JsValue::NULL)
        });
        let weak = Rc::downgrade(&self.0);
        let act =
            Closure::<dyn Fn(String, String) -> bool>::new(move |kind: String, value: String| {
                weak.upgrade()
                    .is_some_and(|inner| Dashboard(inner).act(&kind, &value))
            });
        let weak = Rc::downgrade(&self.0);
        let changed = Closure::<dyn Fn()>::new(move || {
            if let Some(inner) = weak.upgrade() {
                Dashboard(inner).accounts_changed();
            }
        });
        for (key, value) in [
            ("id", JsValue::from_f64(id as f64)),
            ("state", state.into_js_value()),
            ("act", act.into_js_value()),
            ("accountsChanged", changed.into_js_value()),
        ] {
            let _ = js_sys::Reflect::set(&api, &key.into(), &value);
        }
        let _ = js_sys::Reflect::set(&window(), &"aacFrameDashboard".into(), &api);
    }
}

fn install_row(standalone: bool, deferred: bool, agent: &str, points: i32) -> &'static str {
    if standalone {
        "hidden"
    } else if deferred {
        "chromium"
    } else if ["iphone", "ipad", "ipod"]
        .iter()
        .any(|word| agent.contains(word))
        || (agent.contains("macintosh") && points > 1)
    {
        "ios"
    } else {
        "hidden"
    }
}

type DashboardAnswer = (Value, Option<Vec<Value>>, Value, Option<Value>);

/// Poll independent reads together without imposing a dependency between their answers.
async fn join<A, B>(left: impl Future<Output = A>, right: impl Future<Output = B>) -> (A, B) {
    let (mut left, mut right) = (std::pin::pin!(left), std::pin::pin!(right));
    let (mut a, mut b) = (None, None);
    poll_fn(|cx| {
        if a.is_none()
            && let Poll::Ready(value) = left.as_mut().poll(cx)
        {
            a = Some(value);
        }
        if b.is_none()
            && let Poll::Ready(value) = right.as_mut().poll(cx)
        {
            b = Some(value);
        }
        if a.is_some() && b.is_some() {
            Poll::Ready((a.take().unwrap(), b.take().unwrap()))
        } else {
            Poll::Pending
        }
    })
    .await
}

fn parse_interval(value: &str) -> Option<u32> {
    let value = value.trim();
    let Some((minutes, seconds)) = value.split_once("min") else {
        return value.trim_end_matches('s').trim().parse().ok();
    };
    let minutes = minutes.trim().parse::<u32>().ok()?.checked_mul(60)?;
    let seconds = if seconds.trim().is_empty() {
        0
    } else {
        seconds.trim().strip_suffix('s')?.trim().parse().ok()?
    };
    minutes.checked_add(seconds)
}

fn accept_update_conflict(job: &Value, retry: bool) -> bool {
    let id = text(job, "id");
    let uuid = id.len() == 36
        && id.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        });
    let state = text(job, "state");
    uuid && (state == "running" || (retry && matches!(state, "completed" | "failed")))
        && crate::accounts::view::browser_parse(text(job, "startedAt")).is_some()
        && job["results"]
            .as_array()
            .is_some_and(|rows| rows.len() <= if retry { 84 } else { 40 })
}

fn update_notice(job: &Value) -> (&'static str, &'static str, String) {
    let results = job["results"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let count = |status| results.iter().filter(|row| row["status"] == status).count();
    let updated = count("updated");
    let failed = count("failed") + count("restart_failed");
    let unknown = count("unknown");
    let catalog = results
        .iter()
        .filter(|row| update::is_catalog_pending(row))
        .count();
    let incomplete = job["state"] == "failed" || failed > 0 || unknown > 0;
    let (kind, title) = if incomplete {
        ("err", "App updates finished with issues")
    } else if updated > 0 {
        ("ok", "App updates finished")
    } else {
        ("ok", "App checks finished")
    };
    let mut words = vec![format!("{updated} updated")];
    if catalog > 0 {
        words.push(format!(
            "{catalog} model{} not yet registered",
            if catalog == 1 { "" } else { "s" }
        ));
    }
    words.extend([
        format!("{failed} failed"),
        format!("{unknown} unknown"),
        format!("{} held", count("held")),
        format!("{} already current", count("current")),
        format!("{} not installed", count("not_installed")),
    ]);
    for (status, suffix) in [("action_required", "need action"), ("skipped", "skipped")] {
        let n = count(status);
        if n > 0 {
            words.push(format!("{n} {suffix}"));
        }
    }
    (
        kind,
        title,
        format!("{}. Details under Accounts & Settings.", words.join(", ")),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interval_words_and_seconds_agree() {
        for seconds in [30, 59, 60, 61, 150, 3600] {
            assert_eq!(
                parse_interval(&settings::interval_label(seconds)),
                Some(seconds)
            );
        }
        assert_eq!(parse_interval("3600"), Some(3600));
        assert_eq!(parse_interval("5 min 12 hours"), None);
        assert_eq!(parse_interval("4294967295 min"), None);
    }

    #[test]
    fn home_is_offered_only_when_the_dashboard_explicitly_names_it() {
        assert!(!offers_home(&json!({"server":{"views":"home"}})));
        assert!(!offers_home(&json!({"server":{"views":["analytics"]}})));
        assert!(!offers_home(&json!({})));
        assert!(offers_home(
            &json!({"server":{"views":["analytics","home"]}})
        ));
    }

    #[test]
    fn install_hint_follows_display_mode_and_device() {
        assert_eq!(install_row(true, true, "iphone", 3), "hidden");
        assert_eq!(install_row(false, true, "iphone", 3), "chromium");
        assert_eq!(install_row(false, false, "iphone", 0), "ios");
        assert_eq!(install_row(false, false, "ipad", 0), "ios");
        assert_eq!(install_row(false, false, "macintosh", 5), "ios");
        assert_eq!(install_row(false, false, "macintosh", 0), "hidden");
        assert_eq!(install_row(false, false, "linux android", 5), "hidden");
    }

    #[test]
    fn an_update_with_unknown_results_is_not_reported_as_complete() {
        let notice = update_notice(&json!({"state":"completed","results":[
            {"status":"updated"},{"status":"unknown"},{"status":"restart_failed"}
        ]}));
        assert_eq!(notice.0, "err");
        assert_eq!(notice.1, "App updates finished with issues");
        assert!(notice.2.contains("1 updated, 1 failed, 1 unknown"));
    }
}
