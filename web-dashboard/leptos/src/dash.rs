//! The dashboard's data for the frame's pages that take it (Home, Accounts & Settings and Details).
//! The frame reads it itself (G5): `public/frame-dashboard.mjs` runs in this window the same server calls, timers,
//! guards and pure modules bridge.js ran (the accounts controller and the one-use remove and restore tokens), and hands the same versioned views (tests/frame-dashboard-golden.test.mjs replays what
//! bridge.js did). Analytics reads its own (analytics/feed.rs).
//!
//! `index.html` installs `window.aacLoadDashboard()` (a dynamic import, started early when the address
//! opens Home or Accounts); it resolves to the module, and the page installs its controller (`installFrameDashboard`, which
//! makes it `window.aacFrameDashboard` and numbers it) only if the page is still there. A page drives and stops only
//! the controller it installed (as analytics/feed.rs does), never one a later sign-in installed. Its views arrive as `aac-dash`
//! events (`{key, json}`) and the pages' actions go back through `aacFrameDashboard.act(kind, value)`, which runs only
//! the seam's page action kinds (`frame-seam.mjs PAGE_ACTIONS`). An action is never sent twice.
//!
//! Contract with Analytics (perf/analytics-native fix round, L2): every `dashboard` view goes to
//! `analytics::feed::dashboard_view` before Home draws it (`deliver`, `FOLLOW_DASHBOARD`). The Analytics controller
//! relies on it to notice an account hidden, shown or removed on Home or Accounts and redraw while its tab is away.
//! Bridged, the frame called it for the iframe's views; de-bridged, the views come from here.

use crate::Page;
use crate::refreshing::Done;
use leptos::prelude::*;
use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use wasm_bindgen::{JsCast, JsValue};

// The frame's accounts-changed subscription, held for this page's lifetime (its socket is the frame's one `/ws`).
// The `Subscription` is the browser's own (`Rc`), so it lives here rather than in a cleanup closure, which Leptos
// requires to be `Send + Sync`.
thread_local! {
    static ACCOUNT_HINTS: RefCell<Option<crate::hints::Subscription>> = const { RefCell::new(None) };
}

/// How many times a page asked for Details: a click outside the open panel that asked for another account swaps it
/// instead of closing it (details.rs, as bridge.js `detailsOpens` did for the canvas).
pub static DETAILS_ASKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The latest view of each key, as raw JSON (each page parses its own types). Empty until the first answer: the pages
/// show their loading state, never zeros.
#[derive(Clone, Copy)]
pub struct DashCtx {
    /// Home (v3, `set_dashboard`); a server refusal (`home-refusal`) is what Home draws when the served view was declined.
    pub dashboard: RwSignal<String>,
    /// The served Home answer's own refusal line (`Decline::refusal`): set when the answer had `view: null` and named a
    /// reason, cleared when the frame has a view to show. Empty with an empty dashboard is the preparing state.
    pub home_refusal: RwSignal<String>,
    /// Accounts & Settings v4 (`set_accounts`).
    pub accounts: RwSignal<String>,
    /// The change-password strength (`set_accounts_strength`).
    pub strength: RwSignal<String>,
    /// Details (`show_details`); empty while closed.
    pub details: RwSignal<String>,
    /// Update apps (`set_update_status`).
    pub update: RwSignal<String>,
    /// A save runs (`set_busy`).
    pub busy: RwSignal<bool>,
    /// `{"seconds": 60, "confirmed": true}` (`set_refresh_interval`).
    pub refresh_interval: RwSignal<String>,
    /// The frame header's line for Home and Accounts (`{statusLead, statusStrong, statusMore}`, view-model.mjs
    /// chromeView).
    pub chrome: RwSignal<String>,
    /// The controller has loaded and started: only then do actions go to it.
    pub(crate) live: RwSignal<bool>,
    /// The header's Refresh and Update apps, held while the controller loads (the first click counts).
    waiting: RwSignal<Vec<String>>,
    /// The held Refresh's presses, told when it has finished (refreshing.rs).
    held_done: RwSignal<Vec<Done>>,
    /// The controller could not be loaded (`failed`): nothing held will ever run, so a Refresh finishes at once
    /// (review L1). Cleared with the session.
    broken: RwSignal<bool>,
    /// The id of the controller this page installed (0 until then): every call goes to that one only.
    controller: RwSignal<u64>,
}

impl DashCtx {
    pub(crate) fn new() -> Self {
        DashCtx {
            dashboard: RwSignal::new(String::new()),
            home_refusal: RwSignal::new(String::new()),
            accounts: RwSignal::new(String::new()),
            strength: RwSignal::new(String::new()),
            details: RwSignal::new(String::new()),
            update: RwSignal::new(String::new()),
            busy: RwSignal::new(false),
            refresh_interval: RwSignal::new(String::new()),
            chrome: RwSignal::new(String::new()),
            live: RwSignal::new(false),
            waiting: RwSignal::new(Vec::new()),
            held_done: RwSignal::new(Vec::new()),
            broken: RwSignal::new(false),
            controller: RwSignal::new(0),
        }
    }

    /// One view from the controller. Unknown keys are ignored (Analytics' among them: it reads its own).
    pub(crate) fn receive(&self, key: &str, json: String) {
        crate::ui::reconcile_overlay_focus(|| match key {
            "dashboard" => {
                let _ = self.dashboard.try_set(json);
            }
            "home-refusal" => {
                let _ = self.home_refusal.try_set(json);
            }
            "accounts" => {
                let _ = self.accounts.try_set(json);
            }
            "accounts-strength" => {
                let _ = self.strength.try_set(json);
            }
            "details" => {
                let _ = self.details.try_set(json);
            }
            "update" => {
                let _ = self.update.try_set(json);
            }
            "busy" => {
                let _ = self.busy.try_set(json == "true");
            }
            "refresh-interval" => {
                let _ = self.refresh_interval.try_set(json);
            }
            "chrome" => {
                let _ = self.chrome.try_set(json);
            }
            _ => {}
        });
    }

    /// The session is gone (sign-out): nothing of it stays on screen.
    pub(crate) fn clear(&self) {
        for signal in [
            self.dashboard,
            self.accounts,
            self.strength,
            self.details,
            self.update,
            self.refresh_interval,
            self.chrome,
        ] {
            let _ = signal.try_set(String::new());
        }
        let _ = self.busy.try_set(false);
        let _ = self.live.try_set(false);
        let _ = self.waiting.try_set(Vec::new());
        let _ = self.controller.try_set(0);
        let _ = self.broken.try_set(false);
        // a held Refresh will not run now: its button stops spinning
        self.release_held();
    }

    /// The held Refresh's presses, finished without a refresh (the controller is gone or never loaded).
    fn release_held(&self) {
        for done in self
            .held_done
            .try_update(std::mem::take)
            .unwrap_or_default()
        {
            done.finished();
        }
    }

    /// The controller could not be loaded: the pages say so instead of waiting.
    fn failed(&self) {
        let _ = self.dashboard.try_set(NO_START.into());
        let _ = self.accounts.try_set(NO_START.into());
        let _ = self.broken.try_set(true);
        self.release_held();
    }

    /// Runs one of the dashboard's page actions. False, and nothing run, while the controller has not started (the page
    /// has no data to act on then either) or for a kind that isn't a page action.
    pub fn act(&self, kind: &str, value: &str) -> bool {
        if !self.live.get_untracked() {
            return false;
        }
        if kind == "details" {
            DETAILS_ASKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        call_on(
            self.controller.get_untracked(),
            "act",
            &[kind.into(), value.into()],
        )
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    }

    /// The server's accounts-changed hint (`hints::ACCOUNTS`, the frame's one `/ws`): the controller re-reads so Home
    /// draws a key saved in another browser without a reload. Its own rules hold here: a burst coalesces into one read
    /// and a read in flight is superseded. Nothing runs before the controller has started (it has no data to change).
    pub fn accounts_changed(&self) {
        call_on(self.controller.get_untracked(), "accountsChanged", &[]);
    }

    /// The header's Refresh or Update apps. Held until the controller has started, then run once.
    pub fn command(&self, action: &str) {
        self.command_then(action, None);
    }

    /// `command`, telling `done` once the command has finished (the header's Refresh spins until then). Held, it is
    /// told when the held command has run.
    pub(crate) fn command_then(&self, action: &str, done: Option<Done>) {
        if self.live.get_untracked() {
            send(
                self.controller.get_untracked(),
                action,
                done.into_iter().collect(),
            );
            return;
        }
        if let Some(done) = done {
            // no controller will start to run it: it has finished, without a refresh
            if self.broken.get_untracked() {
                done.finished();
                return;
            }
            self.held_done.update(|all| all.push(done));
        }
        self.waiting.update(|all| {
            if !all.iter().any(|a| a == action) {
                all.push(action.to_string());
            }
        });
    }

    /// The frame's Back over an open Details: the controller closes it without touching history (the browser took the
    /// entry already). False when nothing is open or the controller has not started.
    pub fn back(&self) -> bool {
        call_on(self.controller.get_untracked(), "back", &[])
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    }

    /// Sign out through the controller (it words a failure). None while it has not started: the frame's session signs
    /// out itself then.
    pub(crate) fn sign_out(&self) -> Option<()> {
        if !self.live.get_untracked() {
            return None;
        }
        call_on(self.controller.get_untracked(), "signOut", &[]).map(|_| ())
    }
}

fn controller() -> Option<JsValue> {
    js_sys::Reflect::get(&window(), &"aacFrameDashboard".into())
        .ok()
        .filter(|v| v.is_object())
}

/// A controller's id (`installFrameDashboard` numbers them from 1); 0 for anything else.
fn id_of(controller: &JsValue) -> u64 {
    js_sys::Reflect::get(controller, &"id".into())
        .ok()
        .and_then(|v| v.as_f64())
        .filter(|v| *v >= 1.0 && v.fract() == 0.0)
        .map(|v| v as u64)
        .unwrap_or(0)
}

/// Calls one of the controller's methods only if it is the one with this id (this page's).
fn call_on(id: u64, method: &str, args: &[JsValue]) -> Option<JsValue> {
    let target = controller()?;
    if id == 0 || id_of(&target) != id {
        return None;
    }
    let f = js_sys::Reflect::get(&target, &method.into()).ok()?;
    let f = f.dyn_ref::<js_sys::Function>()?;
    let list = js_sys::Array::new();
    for a in args {
        list.push(a);
    }
    f.apply(&target, &list).ok()
}

/// Runs one of the frame's commands on the controller with this id. `done` are told once it has finished (the
/// controller's `done` callback), or at once when it was refused.
fn send(id: u64, action: &str, done: Vec<Done>) {
    if done.is_empty() {
        call_on(id, "command", &[action.into()]);
        return;
    }
    crate::refreshing::hand_over(done, |callback| {
        call_on(id, "command", &[action.into(), callback.clone()]).and_then(|v| v.as_bool())
            == Some(true)
    });
}

fn read_str(data: &JsValue, key: &str) -> String {
    js_sys::Reflect::get(data, &key.into())
        .ok()
        .and_then(|v| v.as_string())
        .unwrap_or_default()
}

/// What the controller says beside the views.
pub(crate) enum Note {
    /// A result or a failure: `(kind, title, body, ms)`.
    Toast(String, String, String, i32),
    /// The session ended under the page (`expired`, with the reason) or Sign out finished (`default`).
    SignedOut(String, Option<String>),
}

/// The `toast` and `signed-out` details (JSON), read as the frame acts on them.
pub(crate) fn note(key: &str, json: &str) -> Option<Note> {
    let v = serde_json::from_str::<serde_json::Value>(json).ok()?;
    let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    match key {
        "toast" => Some(Note::Toast(
            s("kind"),
            s("title"),
            s("body"),
            v.get("ms").and_then(|x| x.as_f64()).unwrap_or(4800.0) as i32,
        )),
        "signed-out" => {
            let state = s("state");
            if !matches!(state.as_str(), "expired" | "default") {
                return None;
            }
            let reason = s("reason");
            Some(Note::SignedOut(
                state,
                (!reason.is_empty()).then_some(reason),
            ))
        }
        _ => None,
    }
}

/// An `e2e` page (`?e2e`, or after another parameter): the browser kit reads the last Accounts view and every toast
/// off `window` (tests/browser/README.md, "Pages"). The hooks were the controller's until row 40's e2e half; the frame
/// sets them now, from the views and notes it already receives.
fn is_e2e(search: &str) -> bool {
    search
        .split(['?', '&'])
        .any(|part| part == "e2e" || part.starts_with("e2e="))
}

/// The page's address, as far as the hooks need it (the host builds have no window: an empty one).
#[cfg(target_arch = "wasm32")]
fn address() -> String {
    window().location().search().unwrap_or_default()
}

#[cfg(not(target_arch = "wasm32"))]
fn address() -> String {
    String::new()
}

/// Whether this page asked for the kit's hooks (read once: the address does not change in place).
pub(crate) fn e2e() -> bool {
    static E2E: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *E2E.get_or_init(|| is_e2e(&address()))
}

/// The page's `?e2e` decision, for the frame: the kit's hooks are set here, and the view annotation they read
/// (`builtBy`) is the frame's, so the frame asks this rather than reading the address a second time.
#[allow(dead_code)] // exported to the page through the seam; the browser calls it, Rust does not
#[wasm_bindgen::prelude::wasm_bindgen(js_name = e2ePage)]
pub fn e2e_page() -> bool {
    e2e()
}

/// The frame header's line (`view-model.mjs chromeView`), built in Rust (`aac-views::home::chrome_view`) from the
/// dashboard answer and the page's own context (`X-AAC-Home-Context`'s shape, `homeContext()`), plus whether a refresh
/// runs. Empty when the page's locale or zone facts are not ones this build proves: the caller keeps its last line.
///
/// Called from a function, never at a module body: page modules are evaluated before the instance is bound.
#[allow(dead_code)] // exported to the page through the seam; the browser calls it, Rust does not
#[wasm_bindgen::prelude::wasm_bindgen(js_name = chromeView)]
pub fn chrome_view(data_json: &str, ctx_json: &str, refreshing: bool) -> String {
    #[derive(Default, serde::Deserialize)]
    #[serde(rename_all = "camelCase", default)]
    struct Ctx {
        now: i64,
        username: String,
        host: String,
    }
    let Ok(data) = serde_json::from_str::<serde_json::Value>(data_json) else {
        return String::new();
    };
    let Ok(ctx) = serde_json::from_str::<Ctx>(ctx_json) else {
        return String::new();
    };
    let line = aac_views::home::chrome_view(ctx.now, &ctx.username, &ctx.host, &data, refreshing);
    serde_json::to_string(&line).unwrap_or_default()
}

/// One call into the facts module (`time-format.mjs`), as JSON: the function's answer as `JSON.stringify` writes it.
fn facts_call(module: &JsValue, name: &str, args: &[JsValue]) -> Option<serde_json::Value> {
    let function = js_sys::Reflect::get(module, &name.into())
        .ok()?
        .dyn_into::<js_sys::Function>()
        .ok()?;
    let answer = match args.len() {
        0 => function.call0(module),
        1 => function.call1(module, &args[0]),
        2 => function.call2(module, &args[0], &args[1]),
        _ => return None,
    }
    .ok()?;
    let text = js_sys::JSON::stringify(&answer).ok()?.as_string()?;
    serde_json::from_str(&text).ok()
}

/// The Home context a served Home or Details read carries (`X-AAC-Home-Context`, `aac-api` `HomeContext`), built here
/// from the page's own facts: its clock, its platform, the tab's refresh interval, the signed-in user and host, and —
/// from the page's own `time-format.mjs`, passed with each call — its display zone, its format probe and its zone
/// offsets. That module is the browser's `Intl`; the runtime's copy of the facts must be the browser's, never a second
/// implementation. Empty when the facts refuse: the caller then reads no served view rather than send a context this
/// build cannot prove.
///
/// The module travels per call on purpose: a `JsValue` handed over by the page is released when the export returns, so
/// nothing here may keep one for a later call.
///
/// Called from a function, never at a module body: page modules are evaluated before the instance is bound.
#[allow(dead_code)] // exported to the page through the seam; the browser calls it, Rust does not
#[wasm_bindgen::prelude::wasm_bindgen(js_name = homeContext)]
pub fn home_context(json: &str, module: &JsValue) -> String {
    #[derive(Default, serde::Deserialize)]
    #[serde(rename_all = "camelCase", default)]
    struct In {
        /// The page's clock (`Date.now()`): whole UTC milliseconds, as `aac-api` `HomeContext` reads it.
        now: i64,
        platform: String,
        interval_seconds: u32,
        username: String,
        host: String,
    }
    let Ok(input) = serde_json::from_str::<In>(json) else {
        return String::new();
    };
    let now = input.now;
    let Some(time_zone) =
        facts_call(module, "getDisplayTimeZone", &[]).and_then(|v| v.as_str().map(str::to_string))
    else {
        return String::new();
    };
    let Some(probe) = facts_call(module, "homeFormatProbe", &[]) else {
        return String::new();
    };
    // The page's `now` is a JS number: an `i64` becomes a BigInt on the way in, and `Date.UTC` refuses one.
    let Some(zone) = facts_call(
        module,
        "homeZoneFacts",
        &[time_zone.clone().into(), JsValue::from_f64(now as f64)],
    ) else {
        return String::new();
    };
    crate::dash::home_context_json(
        now,
        &input.platform,
        input.interval_seconds,
        &input.username,
        &input.host,
        ContextFacts {
            time_zone: &time_zone,
            probe: &probe,
            zone: &zone,
        },
    )
}

/// The browser's proven facts, as `home_context_json` writes them into `HomeContext`.
pub(crate) struct ContextFacts<'a> {
    /// The display zone (`time-format.mjs` `getDisplayTimeZone`).
    pub time_zone: &'a str,
    /// The format probe (`homeFormatProbe`).
    pub probe: &'a serde_json::Value,
    /// The zone's offsets (`homeZoneFacts`).
    pub zone: &'a serde_json::Value,
}

/// The context's JSON, from facts already read: the pure half of `home_context` (host tests build it without a
/// browser). Its keys are `aac-api` `HomeContext`'s exact names, and its zone is `HomeZone`'s shape.
pub(crate) fn home_context_json(
    now: i64,
    platform: &str,
    interval_seconds: u32,
    username: &str,
    host: &str,
    facts: ContextFacts<'_>,
) -> String {
    serde_json::json!({
        "now": now,
        "timeZone": facts.time_zone,
        "platform": platform,
        "intervalSeconds": interval_seconds,
        "username": username,
        "host": host,
        "formatProbe": facts.probe,
        "zone": facts.zone,
    })
    .to_string()
}

/// The last Accounts view, as an object (`window.__aacLastAccounts`).
#[cfg(target_arch = "wasm32")]
fn hook_accounts(json: &str) {
    let Ok(view) = js_sys::JSON::parse(json) else {
        return;
    };
    let _ = js_sys::Reflect::set(&window(), &"__aacLastAccounts".into(), &view);
}

#[cfg(not(target_arch = "wasm32"))]
fn hook_accounts(_json: &str) {}

/// One toast the controller raised (`window.__aacToasts`; the kit reads their titles).
#[cfg(target_arch = "wasm32")]
fn hook_toast(kind: &str, title: &str, body: &str) {
    let list = js_sys::Reflect::get(&window(), &"__aacToasts".into())
        .ok()
        .and_then(|v| v.dyn_into::<js_sys::Array>().ok())
        .unwrap_or_default();
    let item = js_sys::Object::new();
    for (key, value) in [("kind", kind), ("title", title), ("body", body)] {
        let _ = js_sys::Reflect::set(&item, &key.into(), &value.into());
    }
    list.push(&item);
    let _ = js_sys::Reflect::set(&window(), &"__aacToasts".into(), &list.into());
}

#[cfg(not(target_arch = "wasm32"))]
fn hook_toast(_kind: &str, _title: &str, _body: &str) {}

/// Where a `dashboard` view goes before Home draws it: Analytics' follower (the L2 contract above).
pub(crate) const FOLLOW_DASHBOARD: fn(&str) = crate::analytics::feed::dashboard_view;

/// One view from the controller: a `dashboard` view goes to `follow` first (in the frame always
/// `FOLLOW_DASHBOARD`), then every view lands in its signal.
pub(crate) fn deliver(dash: &DashCtx, key: &str, json: String, follow: fn(&str)) {
    if key == "dashboard" {
        // an account hidden, shown or removed: Analytics follows while its tab is away
        follow(&json);
    }
    if key == "accounts" && e2e() {
        hook_accounts(&json);
    }
    dash.receive(key, json);
}

/// Loads the controller and follows its views. `route` is the tab on screen (Accounts & Settings reads its own blocks
/// when it comes on screen); `noted` gets each toast and the end of the session. Everything stops with the owner
/// (sign-out).
pub(crate) fn start(dash: DashCtx, route: Signal<Page>, noted: impl Fn(Note) + 'static) {
    let ready = RwSignal::new(false);
    // Whether the page is still there, and the controller it installed: read after its signals are gone (sign-out).
    let alive = Arc::new(AtomicBool::new(true));
    let own = Arc::new(AtomicU64::new(0));
    let listener = window_event_listener_untyped("aac-dash", move |event| {
        let Some(event) = event.dyn_ref::<web_sys::CustomEvent>() else {
            return;
        };
        let detail = event.detail();
        let key = read_str(&detail, "key");
        let json = read_str(&detail, "json");
        match note(&key, &json) {
            Some(n) => {
                if matches!(n, Note::SignedOut(..)) {
                    let _ = dash.live.try_set(false);
                }
                if let Note::Toast(kind, title, body, _) = &n
                    && e2e()
                {
                    hook_toast(kind, title, body);
                }
                noted(n);
            }
            None => deliver(&dash, &key, json, FOLLOW_DASHBOARD),
        }
    });
    // The server's accounts-changed hint reaches the controller through the frame's one socket, not a second one.
    let hints = crate::hints::subscribe(crate::hints::ACCOUNTS, move || dash.accounts_changed());
    ACCOUNT_HINTS.with(|slot| {
        *slot.borrow_mut() = Some(hints);
    });
    let load = js_sys::Reflect::get(&window(), &"aacLoadDashboard".into())
        .ok()
        .and_then(|f| f.dyn_into::<js_sys::Function>().ok())
        .and_then(|f| f.call0(&JsValue::NULL).ok())
        .and_then(|p| p.dyn_into::<js_sys::Promise>().ok());
    match load {
        Some(promise) => {
            let (alive, own) = (alive.clone(), own.clone());
            leptos::task::spawn_local(async move {
                let module = wasm_bindgen_futures::JsFuture::from(promise).await;
                // signed out while it loaded: this page is gone, and it installs nothing
                if !alive.load(Ordering::Relaxed) {
                    return;
                }
                let installed = module
                    .ok()
                    .and_then(|m| js_sys::Reflect::get(&m, &"installFrameDashboard".into()).ok())
                    .and_then(|f| f.dyn_into::<js_sys::Function>().ok())
                    .and_then(|f| f.call1(&JsValue::NULL, &window()).ok())
                    .map(|c| id_of(&c))
                    .filter(|id| *id != 0);
                let Some(id) = installed else {
                    dash.failed();
                    return;
                };
                own.store(id, Ordering::Relaxed);
                let _ = dash.controller.try_set(id);
                let _ = ready.try_set(true);
            });
        }
        None => dash.failed(),
    }
    Effect::new(move |started: Option<bool>| {
        if !ready.get() {
            return false;
        }
        let id = dash.controller.get_untracked();
        call_on(id, "page", &[route.get().id().into()]);
        if started != Some(true) {
            call_on(id, "start", &[]);
            dash.live.set(true);
            for action in dash.waiting.try_update(std::mem::take).unwrap_or_default() {
                let done = if action == "refresh" {
                    dash.held_done
                        .try_update(std::mem::take)
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };
                send(id, &action, done);
            }
        }
        true
    });
    on_cleanup(move || {
        // Dropping the subscription unsubscribes, and the frame's socket stops with its last subscriber.
        ACCOUNT_HINTS.with(|slot| {
            slot.borrow_mut().take();
        });
        alive.store(false, Ordering::Relaxed);
        listener.remove();
        call_on(own.load(Ordering::Relaxed), "stop", &[]);
        dash.clear();
    });
}

/// Handed to Home and Accounts when the controller could not be loaded at all: each page refuses a view it can't
/// read with its own sentence ("... could not be read. Reload the app."), never zeros.
const NO_START: &str = "unavailable";

/// Text that may arrive as `null` (NOTES.md: `default` is not enough for null).
pub fn nullable<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + serde::Deserialize<'de>,
{
    use serde::Deserialize;
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kit_hooks_are_only_for_an_e2e_address() {
        // the whole parameter, as the kit writes it; the JS regex's `\b` also read `?e2e-ish` as a hook, which nothing
        // used, and this does not.
        for (search, e2e) in [
            ("", false),
            ("?page=home", false),
            ("?fleece", false),
            ("?e2e-ish", false),
            ("?e2e", true),
            ("?e2e=1", true),
            ("?tab=home&e2e", true),
        ] {
            assert_eq!(is_e2e(search), e2e, "{search}");
        }
    }

    #[test]
    fn views_land_in_their_signal_and_a_sign_out_clears_them() {
        let owner = Owner::new();
        owner.set();
        let dash = DashCtx::new();
        dash.receive("accounts", "{\"version\":3}".into());
        dash.receive("details", "{\"id\":\"a\"}".into());
        dash.receive("busy", "true".into());
        dash.receive("refresh-interval", "{\"seconds\":60}".into());
        dash.receive("chrome", "{\"statusLead\":\"Updated\"}".into());
        dash.receive("unknown", "x".into());
        assert_eq!(dash.accounts.get_untracked(), "{\"version\":3}");
        assert!(dash.busy.get_untracked());
        assert_eq!(dash.chrome.get_untracked(), "{\"statusLead\":\"Updated\"}");
        dash.clear();
        assert!(dash.accounts.get_untracked().is_empty());
        assert!(dash.details.get_untracked().is_empty());
        assert!(dash.refresh_interval.get_untracked().is_empty());
        assert!(!dash.busy.get_untracked());
    }

    #[test]
    fn analytics_views_are_dropped() {
        // Analytics reads its own data (analytics/feed.rs): a view with its keys must not land anywhere
        let owner = Owner::new();
        owner.set();
        let dash = DashCtx::new();
        for key in [
            "analytics",
            "analytics-motion",
            "analytics-head",
            "analytics-loading",
        ] {
            dash.receive(key, "{\"version\":7}".into());
        }
        assert!(
            dash.dashboard.get_untracked().is_empty() && dash.accounts.get_untracked().is_empty()
        );
    }

    #[test]
    fn nothing_is_run_before_the_controller_has_started_and_commands_wait() {
        let owner = Owner::new();
        owner.set();
        let dash = DashCtx::new();
        assert!(!dash.act("remove", "claude:a"));
        assert!(dash.sign_out().is_none());
        dash.command("update-apps");
        dash.command("refresh");
        dash.command("update-apps");
        // the first click counts, once
        assert_eq!(
            dash.waiting.get_untracked(),
            vec!["update-apps".to_string(), "refresh".to_string()]
        );
        dash.clear();
        assert!(dash.waiting.get_untracked().is_empty());
    }

    #[test]
    fn a_controller_that_never_loads_is_refused_in_words() {
        let owner = Owner::new();
        owner.set();
        let dash = DashCtx::new();
        dash.failed();
        assert!(matches!(
            crate::home::parse(
                &dash.dashboard.get_untracked(),
                &dash.home_refusal.get_untracked(),
            ),
            crate::home::HomeState::Refused(_)
        ));
        assert!(crate::accounts::model::parse(&dash.accounts.get_untracked()).is_err());
    }

    #[test]
    fn a_refresh_pressed_after_the_controller_failed_to_load_finishes_at_once() {
        use crate::refreshing::{self, CAP_MS, MIN_MS, Refreshing, test_clock};
        let owner = Owner::new();
        owner.set();
        test_clock::NOW.with(|n| n.set(0.0));
        // loading: the press is held, and spins until the controller runs it (the cap is all that is armed)
        let dash = DashCtx::new();
        let state = RwSignal::new(Refreshing::default());
        dash.command_then("refresh", refreshing::press(state));
        assert_eq!(state.get_untracked().ends_at(), Some(CAP_MS));
        assert_eq!(dash.held_done.get_untracked().len(), 1);
        // the controller fails to load: the held press finishes (after the minimum)
        dash.failed();
        assert_eq!(state.get_untracked().ends_at(), Some(MIN_MS));
        assert!(dash.held_done.get_untracked().is_empty());
        // review L1: a press after that finishes at once too, never held for the 60 s cap
        let later = RwSignal::new(Refreshing::default());
        dash.command_then("refresh", refreshing::press(later));
        assert_eq!(later.get_untracked().ends_at(), Some(MIN_MS));
        assert!(dash.held_done.get_untracked().is_empty());
        // a new session starts clean: a press is held again while its controller loads
        dash.clear();
        let next = RwSignal::new(Refreshing::default());
        dash.command_then("refresh", refreshing::press(next));
        assert_eq!(next.get_untracked().ends_at(), Some(CAP_MS));
    }

    #[test]
    fn the_home_context_is_aac_apis_own_shape() {
        // The page's facts become the exact JSON `aac-api` `HomeContext` parses (the header the served reads carry):
        // same names, a whole-millisecond clock and the zone's `[start, minutes]` segments.
        let json = home_context_json(
            1_764_000_000_000,
            "mac",
            60,
            "jared",
            "nas1",
            ContextFacts {
                time_zone: "America/New_York",
                probe: &serde_json::json!(["-1,234.57", "1.23M"]),
                zone: &serde_json::json!({ "from": 1_759_000_000_000i64, "to": 1_765_000_000_000i64, "offsets": [[1_759_000_000_000i64, -240]] }),
            },
        );
        let ctx: aac_api::home::HomeContext =
            serde_json::from_str(&json).expect("HomeContext reads the runtime's context");
        assert_eq!(ctx.now, 1_764_000_000_000);
        assert_eq!(ctx.time_zone, "America/New_York");
        assert_eq!(ctx.platform, "mac");
        assert_eq!(ctx.interval_seconds, 60);
        assert_eq!(ctx.username, "jared");
        assert_eq!(ctx.host, "nas1");
        assert_eq!(ctx.format_probe, ["-1,234.57", "1.23M"]);
        assert_eq!(ctx.zone.offsets, vec![[1_759_000_000_000, -240]]);
    }

    thread_local! {
        static FOLLOWED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    #[test]
    fn de_bridged_dashboard_views_still_reach_analytics_first() {
        // The L2 contract: the frame's own dashboard views (Home and Accounts no longer bridged) go to
        // analytics::feed::dashboard_view, as the iframe's did, and only `dashboard` views do.
        assert!(std::ptr::fn_addr_eq(
            FOLLOW_DASHBOARD,
            crate::analytics::feed::dashboard_view as fn(&str)
        ));
        let owner = Owner::new();
        owner.set();
        let dash = DashCtx::new();
        fn record(json: &str) {
            FOLLOWED.with(|f| f.borrow_mut().push(json.to_string()));
        }
        let home = r#"{"version":2,"sections":[{"id":"codex","rows":[{"id":"codex:one"}]}]}"#;
        deliver(&dash, "accounts", "{\"version\":3}".into(), record);
        deliver(&dash, "details", "{\"id\":\"codex:one\"}".into(), record);
        deliver(&dash, "dashboard", home.into(), record);
        FOLLOWED.with(|f| assert_eq!(*f.borrow(), vec![home.to_string()]));
        // and Home still draws it
        assert_eq!(dash.dashboard.get_untracked(), home);
        assert_eq!(dash.accounts.get_untracked(), "{\"version\":3}");
    }

    #[test]
    fn toasts_and_the_end_of_a_session_are_read_from_their_json() {
        match note(
            "toast",
            r#"{"kind":"ok","title":"Codex account added","body":"b","ms":7000}"#,
        ) {
            Some(Note::Toast(kind, title, body, ms)) => {
                assert_eq!(
                    (kind.as_str(), title.as_str(), body.as_str(), ms),
                    ("ok", "Codex account added", "b", 7000)
                );
            }
            _ => panic!("a toast"),
        }
        match note("signed-out", r#"{"state":"expired","reason":"revoked"}"#) {
            Some(Note::SignedOut(state, reason)) => {
                assert_eq!(state, "expired");
                assert_eq!(reason.as_deref(), Some("revoked"));
            }
            _ => panic!("an ended session"),
        }
        match note("signed-out", r#"{"state":"default","reason":""}"#) {
            Some(Note::SignedOut(state, reason)) => {
                assert_eq!(state, "default");
                assert!(reason.is_none());
            }
            _ => panic!("a sign-out"),
        }
        // anything else is a view (or nothing): never a sign-out
        assert!(note("signed-out", r#"{"state":"loading"}"#).is_none());
        assert!(note("signed-out", "not json").is_none());
        assert!(note("dashboard", r#"{"version":2}"#).is_none());
    }
}
