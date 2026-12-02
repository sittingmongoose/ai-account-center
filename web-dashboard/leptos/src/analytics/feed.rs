//! Analytics' own data: the frame reads the served view (`POST /api/views/analytics`) through the Rust controller
//! (`controller.rs`, once `public/frame-analytics.mjs`), as Status reads `/api/status`, and the server composes it
//! (`ANALYTICS_VIEW_VERSION` 7). No block is built here.
//!
//! `start` makes the page's controller (a previous one is stopped) with the browser as its host: fetch with the
//! controller's lifetime, timers, localStorage and `Intl`. Its views land in the feed's signals and the page's
//! actions go back through `Feed::act`. A page drives and stops only the controller it made (its id): a page gone
//! after sign-out never touches the next session's (review L4). With `?e2e`, `window.__aacLastAnalytics` keeps the
//! last view and `window.aacFrameAnalytics.state()` the controller's state (the browser kit reads both).

use super::controller::{Analytics, Host, LocalFuture, Reply};
use leptos::prelude::*;
use serde::Deserialize;
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;
use wasm_bindgen::JsValue;

/// The latest of each view, as raw JSON (the page parses its own types). Empty until the first answer: the page shows
/// its loading state, never zeros.
#[derive(Clone, Copy)]
pub struct Feed {
    /// Analytics, `ANALYTICS_VIEW_VERSION` 7; `usage.trend.paths` is the shape to end on.
    pub analytics: RwSignal<String>,
    /// How the trend reaches that shape: "morph" (glide) or "static". Arrives just before `analytics`.
    pub motion: RwSignal<String>,
    /// The header between refreshes.
    pub head: RwSignal<String>,
    /// `{"loading": bool, "error": "..."}`.
    pub loading: RwSignal<String>,
    /// `{"shown", "updating", "stale", "asOf", "note"}`: whether the numbers on screen are current and whether newer ones
    /// are on their way (the page's updating strip).
    pub fresh: RwSignal<String>,
    /// The frame header's line for this tab (`{statusLead, statusStrong, statusMore}`, as the dashboard words it).
    pub chrome: RwSignal<String>,
    /// The id of the controller this page installed; 0 until then.
    pub(crate) controller: RwSignal<u64>,
}

/// The frame header's line, as the controller sends it.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ChromeLine {
    #[serde(deserialize_with = "crate::dash::nullable")]
    pub status_lead: String,
    #[serde(deserialize_with = "crate::dash::nullable")]
    pub status_strong: String,
    #[serde(deserialize_with = "crate::dash::nullable")]
    pub status_more: String,
}

impl Feed {
    pub fn new() -> Self {
        Feed {
            analytics: RwSignal::new(String::new()),
            motion: RwSignal::new(String::new()),
            head: RwSignal::new(String::new()),
            loading: RwSignal::new(String::new()),
            fresh: RwSignal::new(String::new()),
            chrome: RwSignal::new(String::new()),
            controller: RwSignal::new(0),
        }
    }

    /// One view from the controller. Unknown keys are ignored; a page already gone takes nothing.
    pub(crate) fn receive(&self, key: &str, json: String) {
        crate::ui::reconcile_overlay_focus(|| {
            let _ = match key {
                "analytics" => self.analytics.try_set(json),
                "analytics-motion" => self.motion.try_set(json),
                "analytics-head" => self.head.try_set(json),
                "analytics-loading" => self.loading.try_set(json),
                "analytics-fresh" => self.fresh.try_set(json),
                "chrome" => self.chrome.try_set(json),
                _ => None,
            };
        });
    }

    /// Runs one of the page's action kinds. False, and nothing done, when this page's controller is gone.
    pub fn act(&self, kind: &str, value: &str) -> bool {
        let id = self.controller.try_get_untracked().unwrap_or(0);
        controller_for(id).is_some_and(|c| c.act(kind, value, None))
    }

    /// The header's Refresh on this tab: `done` is told once its reads have answered or failed, or at once when this
    /// page's controller is gone and nothing ran.
    pub fn refresh_then(&self, done: crate::refreshing::Done) -> bool {
        let id = self.controller.try_get_untracked().unwrap_or(0);
        // `Done` is `Copy`: the callback holds its own copy, told once the refresh finishes
        let taken = controller_for(id).is_some_and(|c| {
            c.act(
                "analytics-refresh",
                "",
                Some(Box::new(move || done.finished())),
            )
        });
        if !taken {
            done.finished();
        }
        taken
    }

    /// The frame header's line for this tab.
    pub fn chrome_line(&self) -> Memo<ChromeLine> {
        let chrome = self.chrome;
        Memo::new(move |_| {
            chrome.with(|j| serde_json::from_str::<ChromeLine>(j).unwrap_or_default())
        })
    }
}

impl Default for Feed {
    fn default() -> Self {
        Self::new()
    }
}

/// The ids a dashboard view shows (every string `id`: accounts and providers), sorted and once each. Hiding, showing
/// or removing an account changes them; a clock tick (the view's relative times) does not.
pub(crate) fn view_ids(json: &str) -> Option<Vec<String>> {
    fn walk(v: &serde_json::Value, out: &mut Vec<String>) {
        match v {
            serde_json::Value::Array(all) => all.iter().for_each(|x| walk(x, out)),
            serde_json::Value::Object(map) => {
                for (k, x) in map {
                    if k == "id" {
                        out.extend(x.as_str().map(str::to_string));
                    }
                    walk(x, out);
                }
            }
            _ => {}
        }
    }
    let v = serde_json::from_str::<serde_json::Value>(json).ok()?;
    if !v.is_object() {
        return None;
    }
    let mut out = Vec::new();
    walk(&v, &mut out);
    out.sort();
    out.dedup();
    Some(out)
}

thread_local! {
    /// The page's controller and its id (one at a time: making one stops the previous).
    static CURRENT: RefCell<Option<(u64, Analytics)>> = const { RefCell::new(None) };
    static NEXT_ID: Cell<u64> = const { Cell::new(0) };
    /// The ids of the last dashboard view the frame was sent.
    static DASHBOARD_IDS: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
}

/// The controller with this id, if it is still the page's.
fn controller_for(id: u64) -> Option<Analytics> {
    CURRENT.with(|c| {
        c.borrow()
            .as_ref()
            .filter(|(own, _)| id != 0 && *own == id)
            .map(|(_, a)| a.clone())
    })
}

/// The dashboard sent Home and Accounts a new view (the dashboard controller). When the accounts in it changed (one
/// hidden, shown or removed), the Analytics controller reads the dashboard again while its tab is away, so it never
/// comes back with an account drawn the old way (`Analytics::dashboard_changed`); a view that only ticked reads
/// nothing.
pub(crate) fn dashboard_view(json: &str) {
    let current = CURRENT.with(|c| c.borrow().as_ref().map(|(_, a)| a.clone()));
    DASHBOARD_IDS.with(|last| follow_dashboard(&mut last.borrow_mut(), json, current.as_ref()));
}

pub(super) fn follow_dashboard(
    last: &mut Option<Vec<String>>,
    json: &str,
    controller: Option<&Analytics>,
) {
    let Some(ids) = view_ids(json) else {
        return;
    };
    let changed = last.as_ref().is_some_and(|seen| *seen != ids);
    *last = Some(ids);
    if changed && let Some(c) = controller {
        c.dashboard_changed();
    }
}

/// The browser, as the controller's host.
struct Browser {
    feed: Feed,
    ended: Box<dyn Fn(String)>,
    lifetime: Option<web_sys::AbortController>,
    timers: Rc<RefCell<HashMap<u64, TimeoutHandle>>>,
    next_timer: Cell<u64>,
    headless: bool,
    motion: Option<web_sys::MediaQueryList>,
    storage: Option<web_sys::Storage>,
    e2e: bool,
}

impl Host for Browser {
    fn now(&self) -> f64 {
        js_sys::Date::now()
    }

    fn get(&self, path: &str, context: Option<String>) -> LocalFuture<Option<Reply>> {
        let path = path.to_string();
        let signal = self.lifetime.as_ref().map(web_sys::AbortController::signal);
        Box::pin(async move {
            // The context includes the account dashboard and can exceed an HTTP header's size limit.
            let method = if context.is_some() { "POST" } else { "GET" };
            let reply = crate::api::send_dashboard(method, &path, context, &[], signal.as_ref())
                .await
                .ok()?;
            let retry_after = reply
                .headers
                .iter()
                .find(|(name, _)| name == "retry-after")
                .map(|(_, v)| v.clone());
            Some(Reply {
                status: reply.status,
                text: reply.text,
                retry_after,
            })
        })
    }

    fn later(&self, ms: f64, run: Box<dyn FnOnce()>) -> u64 {
        let id = self.next_timer.get() + 1;
        self.next_timer.set(id);
        let timers = self.timers.clone();
        let wait = Duration::from_millis(if ms.is_finite() && ms > 0.0 {
            ms as u64
        } else {
            0
        });
        if let Ok(handle) = set_timeout(
            move || {
                timers.borrow_mut().remove(&id);
                run();
            },
            wait,
        ) {
            self.timers.borrow_mut().insert(id, handle);
        }
        id
    }

    fn cancel(&self, id: u64) {
        if let Some(handle) = self.timers.borrow_mut().remove(&id) {
            handle.clear();
        }
    }

    fn spawn(&self, task: LocalFuture<()>) {
        leptos::task::spawn_local(task);
    }

    fn visible(&self) -> bool {
        document().visibility_state() != web_sys::VisibilityState::Hidden
    }

    fn reduced_motion(&self) -> bool {
        self.headless
            || self
                .motion
                .as_ref()
                .is_some_and(web_sys::MediaQueryList::matches)
    }

    fn emit(&self, key: &str, json: &str) {
        self.feed.receive(key, json.to_string());
    }

    fn signed_out(&self, reason: &str) {
        (self.ended)(reason.to_string());
    }

    fn load(&self, key: &str) -> Option<String> {
        self.storage.as_ref()?.get_item(key).ok().flatten()
    }

    fn keep(&self, key: &str, value: &str) -> bool {
        self.storage
            .as_ref()
            .is_some_and(|s| s.set_item(key, value).is_ok())
    }

    fn has_storage(&self) -> bool {
        self.storage.is_some()
    }

    fn abort(&self) {
        if let Some(lifetime) = &self.lifetime {
            lifetime.abort();
        }
    }

    fn on_view(&self, view: &str) {
        if self.e2e
            && let Ok(view) = js_sys::JSON::parse(view)
        {
            let _ = js_sys::Reflect::set(&window(), &"__aacLastAnalytics".into(), &view);
        }
    }

    fn wall(&self) -> &dyn crate::intl::Wall {
        &crate::intl::DisplayWall
    }

    fn display_zone(&self) -> String {
        crate::intl::display_time_zone()
    }

    fn set_display_zone(&self, zone: &str) {
        crate::intl::set_display_time_zone(zone);
    }

    fn zone_name(&self, now: f64) -> String {
        crate::intl::display_zone_name(now)
    }

    fn zone_facts(&self, zone: &str, now: f64) -> Value {
        crate::intl::zone_facts(zone, now, crate::intl::ANALYTICS_ZONE_DAYS)
    }

    /// The probe and the zone name are asked for in en-US: the served view's words (aac-num) are en-US whatever the
    /// browser's locale is, and the server declines any other punctuation.
    fn probe(&self) -> Value {
        crate::intl::home_format_probe(Some("en-US"))
    }

    fn chrome(&self, dashboard: &Value, now: f64, reading: bool) -> Option<Value> {
        let ctx = serde_json::json!({"now": now as i64, "username": "", "host": ""}).to_string();
        let line = crate::dash::chrome_view(&dashboard.to_string(), &ctx, reading);
        serde_json::from_str(&line).ok()
    }
}

/// `window.aacFrameAnalytics`: the controller's id and its state, for the browser kit.
fn install_hook(id: u64, controller: &Analytics) {
    let hook = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&hook, &"id".into(), &JsValue::from_f64(id as f64));
    let held = controller.clone();
    let state = wasm_bindgen::closure::Closure::<dyn Fn() -> JsValue>::new(move || {
        js_sys::JSON::parse(&held.state().to_string()).unwrap_or(JsValue::NULL)
    });
    let _ = js_sys::Reflect::set(&hook, &"state".into(), &state.into_js_value());
    let _ = js_sys::Reflect::set(&window(), &"aacFrameAnalytics".into(), &hook);
}

/// Makes the page's controller and follows its views. `shown` says whether the Analytics tab is on screen (reads
/// and timers run only then); `ended` runs when a read found the session gone (its reason: revoked, or empty).
/// Everything stops with the owner (sign-out).
pub fn start(shown: Signal<bool>, ended: impl Fn(String) + 'static) -> Feed {
    let feed = Feed::new();
    // a previous controller is stopped
    if let Some((_, old)) = CURRENT.with(|c| c.borrow_mut().take()) {
        old.stop();
    }
    let search = window().location().search().unwrap_or_default();
    let agent = window().navigator().user_agent().unwrap_or_default();
    let motion = window()
        .match_media("(prefers-reduced-motion: reduce)")
        .ok()
        .flatten();
    let host = Browser {
        feed,
        ended: Box::new(ended),
        lifetime: web_sys::AbortController::new().ok(),
        timers: Rc::new(RefCell::new(HashMap::new())),
        next_timer: Cell::new(0),
        headless: agent.contains("HeadlessChrome") && !has_flag(&search, "motion"),
        motion,
        storage: window().local_storage().ok().flatten(),
        e2e: has_flag(&search, "e2e"),
    };
    let platform = if agent.to_ascii_lowercase().contains("windows") {
        "windows"
    } else {
        "mac"
    };
    let controller = Analytics::new(Box::new(host), platform);
    let id = NEXT_ID.with(|n| {
        n.set(n.get() + 1);
        n.get()
    });
    CURRENT.with(|c| *c.borrow_mut() = Some((id, controller.clone())));
    install_hook(id, &controller);
    feed.controller.set(id);
    let visibility = window_event_listener_untyped("visibilitychange", move |_| {
        if let Some(c) = controller_for(id) {
            if document().visibility_state() == web_sys::VisibilityState::Visible {
                c.resumed();
            } else {
                c.suspended();
            }
        }
    });
    Effect::new(move |_| {
        let on = shown.get();
        if let Some(c) = controller_for(id) {
            if on {
                c.show();
            } else {
                c.hide();
            }
        }
    });
    on_cleanup(move || {
        visibility.remove();
        let own = CURRENT.with(|c| {
            let mut c = c.borrow_mut();
            if c.as_ref().is_some_and(|(o, _)| *o == id) {
                c.take().map(|(_, a)| a)
            } else {
                None
            }
        });
        if let Some(c) = own {
            c.stop();
        }
    });
    feed
}

/// `/[?&]name\b/` over the address's search.
fn has_flag(search: &str, name: &str) -> bool {
    search.match_indices(name).any(|(at, _)| {
        let before = search[..at].chars().last();
        let after = search[at + name.len()..].chars().next();
        matches!(before, Some('?') | Some('&'))
            && !after.is_some_and(|c| c.is_alphanumeric() || c == '_')
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn views_land_in_their_signal() {
        let owner = Owner::new();
        owner.set();
        let feed = Feed::new();
        feed.receive("analytics", "{\"version\":7}".into());
        feed.receive("analytics-motion", "morph".into());
        feed.receive(
            "analytics-loading",
            "{\"loading\":true,\"error\":\"\"}".into(),
        );
        feed.receive(
            "chrome",
            "{\"statusLead\":\"Updated\",\"statusStrong\":\"1m ago\",\"statusMore\":\"live\"}"
                .into(),
        );
        feed.receive("analytics-fresh", "{\"shown\":true}".into());
        feed.receive("unknown", "x".into());
        assert_eq!(feed.analytics.get_untracked(), "{\"version\":7}");
        assert_eq!(feed.fresh.get_untracked(), "{\"shown\":true}");
        assert_eq!(feed.motion.get_untracked(), "morph");
        assert!(feed.head.get_untracked().is_empty());
        let line = feed.chrome_line();
        assert_eq!(line.get_untracked().status_strong, "1m ago");
        assert_eq!(line.get_untracked().status_more, "live");
    }

    #[test]
    fn a_chrome_line_with_nulls_or_garbage_reads_empty() {
        let owner = Owner::new();
        owner.set();
        let feed = Feed::new();
        feed.receive("chrome", "{\"statusLead\":null}".into());
        assert_eq!(feed.chrome_line().get_untracked(), ChromeLine::default());
        feed.receive("chrome", "not json".into());
        assert_eq!(feed.chrome_line().get_untracked(), ChromeLine::default());
    }

    #[test]
    fn a_dashboard_view_changes_its_ids_only_when_its_accounts_change() {
        let a = r#"{"sections":[{"id":"codex","cards":[{"id":"codex:one","line":"1m ago"},{"id":"codex:two"}]}]}"#;
        let ticked = r#"{"sections":[{"id":"codex","cards":[{"id":"codex:two"},{"id":"codex:one","line":"2m ago"}]}]}"#;
        let hidden =
            r#"{"sections":[{"id":"codex","cards":[{"id":"codex:two","line":"2m ago"}]}]}"#;
        assert_eq!(
            view_ids(a),
            Some(vec!["codex".into(), "codex:one".into(), "codex:two".into()])
        );
        assert_eq!(view_ids(a), view_ids(ticked));
        assert_ne!(view_ids(a), view_ids(hidden));
        assert!(view_ids("").is_none() && view_ids("not json").is_none());
        assert_eq!(view_ids(r#"{"sections":[]}"#), Some(vec![]));
    }

    #[test]
    fn address_flags_match_the_word() {
        assert!(has_flag("?e2e", "e2e"));
        assert!(has_flag("?x=1&e2e&y", "e2e"));
        assert!(!has_flag("?e2ex", "e2e"));
        assert!(!has_flag("?xe2e", "e2e"));
        assert!(has_flag("?motion=1", "motion"));
    }
}
