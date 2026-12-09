mod controller;

use crate::Page;
use crate::refreshing::Done;
use leptos::prelude::*;
use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};
use wasm_bindgen::JsCast;

thread_local! {
    static CURRENT: RefCell<Option<(u64, controller::Dashboard, crate::hints::Subscription)>> =
        const { RefCell::new(None) };
}

fn current(id: u64) -> Option<controller::Dashboard> {
    CURRENT.with(|slot| {
        let slot = slot.borrow();
        let (actual, dashboard, _) = slot.as_ref()?;
        (*actual == id).then(|| dashboard.clone())
    })
}

pub static DETAILS_ASKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[derive(Clone, Copy)]
pub struct DashCtx {
    pub dashboard: RwSignal<String>,
    pub home_refusal: RwSignal<String>,
    pub accounts: RwSignal<String>,
    pub strength: RwSignal<String>,
    pub details: RwSignal<String>,
    pub update: RwSignal<String>,
    pub busy: RwSignal<bool>,
    pub refresh_interval: RwSignal<String>,
    pub chrome: RwSignal<String>,
    pub(crate) live: RwSignal<bool>,
    waiting: RwSignal<Vec<String>>,
    held_done: RwSignal<Vec<Done>>,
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
            controller: RwSignal::new(0),
        }
    }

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

    pub(crate) fn clear(&self) {
        for signal in [
            self.dashboard,
            self.home_refusal,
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
        self.release_held();
    }

    fn release_held(&self) {
        for done in self
            .held_done
            .try_update(std::mem::take)
            .unwrap_or_default()
        {
            done.finished();
        }
    }

    pub fn act(&self, kind: &str, value: &str) -> bool {
        self.current()
            .is_some_and(|dashboard| dashboard.act(kind, value))
    }

    fn current(&self) -> Option<controller::Dashboard> {
        current(self.controller.try_get_untracked()?)
    }

    pub fn command(&self, action: &str) {
        self.command_then(action, None);
    }

    pub(crate) fn command_then(&self, action: &str, done: Option<Done>) {
        if let Some(dashboard) = self.current() {
            dashboard.command(action, done.into_iter().collect());
            return;
        }
        if let Some(done) = done {
            self.held_done.update(|all| all.push(done));
        }
        self.waiting.update(|all| {
            if !all.iter().any(|a| a == action) {
                all.push(action.to_string());
            }
        });
    }

    pub fn back(&self) -> bool {
        self.current()
            .is_some_and(|dashboard| dashboard.close_details(false))
    }

    pub(crate) fn sign_out(&self) -> Option<()> {
        self.current().map(|dashboard| dashboard.sign_out())
    }
}

pub(crate) enum Note {
    Toast(String, String, String, i32),
    SignedOut(String, Option<String>),
}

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

fn is_e2e(search: &str) -> bool {
    search
        .split(['?', '&'])
        .any(|part| part == "e2e" || part.starts_with("e2e="))
}

#[cfg(target_arch = "wasm32")]
fn address() -> String {
    window().location().search().unwrap_or_default()
}

#[cfg(not(target_arch = "wasm32"))]
fn address() -> String {
    String::new()
}

pub(crate) fn e2e() -> bool {
    static E2E: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *E2E.get_or_init(|| is_e2e(&address()))
}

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

pub(crate) fn chrome_line(
    lead: &str,
    strong: &str,
    more: &str,
    every_row_more: &str,
    online: bool,
    refreshing: bool,
) -> serde_json::Value {
    let offline = !online && !refreshing && lead == "Updated";
    let freshness = |word: &str| {
        if offline {
            "cached readings".to_string()
        } else {
            word.to_string()
        }
    };
    serde_json::json!({
        "statusLead": if offline { "Offline" } else { lead },
        "statusStrong": strong,
        "statusMore": freshness(more),
        "statusMoreEveryRow": freshness(every_row_more),
    })
}

pub(crate) fn home_context(json: &str) -> String {
    #[derive(Default, serde::Deserialize)]
    #[serde(rename_all = "camelCase", default)]
    struct In {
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
    let time_zone = crate::intl::display_time_zone();
    let probe = crate::intl::home_format_probe(None);
    let zone = crate::intl::zone_facts(&time_zone, now as f64, crate::intl::HOME_ZONE_DAYS);
    if zone.is_null() {
        return String::new();
    }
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

pub(crate) struct ContextFacts<'a> {
    pub time_zone: &'a str,
    pub probe: &'a serde_json::Value,
    pub zone: &'a serde_json::Value,
}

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

#[cfg(target_arch = "wasm32")]
fn hook_accounts(json: &str) {
    let Ok(view) = js_sys::JSON::parse(json) else {
        return;
    };
    let _ = js_sys::Reflect::set(&window(), &"__aacLastAccounts".into(), &view);
}

#[cfg(not(target_arch = "wasm32"))]
fn hook_accounts(_json: &str) {}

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

pub(crate) const FOLLOW_DASHBOARD: fn(&str) = crate::analytics::feed::dashboard_view;

pub(crate) fn deliver(dash: &DashCtx, key: &str, json: String, follow: fn(&str)) {
    if key == "dashboard" {
        follow(&json);
    }
    if key == "accounts" && e2e() {
        hook_accounts(&json);
    }
    dash.receive(key, json);
}

pub(crate) fn start(dash: DashCtx, route: Signal<Page>, noted: impl Fn(Note) + 'static) {
    static IDS: AtomicU64 = AtomicU64::new(0);
    let id = IDS.fetch_add(1, Ordering::Relaxed) + 1;
    let noted = std::rc::Rc::new(noted);
    let dashboard = controller::Dashboard::new(dash, route.get_untracked(), {
        let noted = noted.clone();
        move |note| noted(note)
    });
    let hints = crate::hints::subscribe(crate::hints::ACCOUNTS, move || {
        if let Some(dashboard) = current(id) {
            dashboard.accounts_changed();
        }
    });
    CURRENT.with(|slot| {
        if let Some((_, old, _)) = slot.replace(Some((id, dashboard.clone(), hints))) {
            old.stop();
        }
    });
    let focus = window_event_listener_untyped("focus", move |_| {
        if let Some(dashboard) = current(id) {
            dashboard.poll_updates();
        }
    });
    let online = window_event_listener_untyped("online", move |_| {
        if let Some(dashboard) = current(id) {
            dashboard.online(true);
        }
    });
    let offline = window_event_listener_untyped("offline", move |_| {
        if let Some(dashboard) = current(id) {
            dashboard.online(false);
        }
    });
    let install = window_event_listener_untyped("aac-install", move |_| {
        if let Some(dashboard) = current(id) {
            dashboard.install_changed();
        }
    });
    let probe = e2e().then(|| {
        dashboard.install_test_hook(id);
        window_event_listener_untyped("aac-dash", move |event| {
            let Some(event) = event.dyn_ref::<web_sys::CustomEvent>() else {
                return;
            };
            if current(id).is_none() {
                return;
            }
            let field = |key: &str| {
                js_sys::Reflect::get(&event.detail(), &key.into())
                    .ok()
                    .and_then(|v| v.as_string())
                    .unwrap_or_default()
            };
            let key = field("key");
            let json = field("json");
            if let Some(note) = note(&key, &json) {
                if let Note::Toast(kind, title, body, _) = &note {
                    hook_toast(kind, title, body);
                }
                noted(note);
            }
        })
    });
    dash.controller.set(id);
    dash.live.set(true);
    dashboard.start();
    for action in dash.waiting.try_update(std::mem::take).unwrap_or_default() {
        let done = if action == "refresh" {
            dash.held_done
                .try_update(std::mem::take)
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        dashboard.command(&action, done);
    }
    Effect::new(move |_| {
        let page = route.get();
        if let Some(dashboard) = current(id) {
            dashboard.page(page);
        }
    });
    on_cleanup(move || {
        let owned = CURRENT.with(|slot| {
            let mut slot = slot.borrow_mut();
            if slot.as_ref().is_some_and(|(actual, _, _)| *actual == id) {
                slot.take()
            } else {
                None
            }
        });
        if let Some((_, dashboard, _)) = owned {
            dashboard.close_details(true);
            dashboard.stop();
            dash.clear();
        }
        for listener in [
            Some(focus),
            Some(online),
            Some(offline),
            Some(install),
            probe,
        ]
        .into_iter()
        .flatten()
        {
            listener.remove();
        }
    });
}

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
    fn an_offline_line_never_calls_its_retained_reading_live() {
        let offline = chrome_line("Updated", "just now", "live", "live", false, false);
        assert_eq!(offline["statusLead"], "Offline");
        assert_eq!(offline["statusMore"], "cached readings");
        assert_eq!(offline["statusMoreEveryRow"], "cached readings");
        let online = chrome_line(
            "Updated",
            "just now",
            "live",
            "cached readings",
            true,
            false,
        );
        assert_eq!(online["statusLead"], "Updated");
        assert_eq!(online["statusMore"], "live");
        assert_eq!(online["statusMoreEveryRow"], "cached readings");
        let refreshing = chrome_line("Refreshing", "3 accounts", "", "", false, true);
        assert_eq!(refreshing["statusLead"], "Refreshing");
        assert_eq!(refreshing["statusMore"], "");
        let unavailable = chrome_line("Account data unavailable", "", "", "", false, false);
        assert_eq!(unavailable["statusLead"], "Account data unavailable");
        assert_eq!(unavailable["statusMore"], "");
    }

    #[test]
    fn the_kit_hooks_are_only_for_an_e2e_address() {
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
        assert_eq!(
            dash.waiting.get_untracked(),
            vec!["update-apps".to_string(), "refresh".to_string()]
        );
        dash.clear();
        assert!(dash.waiting.get_untracked().is_empty());
    }

    #[test]
    fn the_home_context_is_aac_apis_own_shape() {
        let json = home_context_json(
            1_764_000_000_000,
            "mac",
            60,
            "dashboard-user",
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
        assert_eq!(ctx.username, "dashboard-user");
        assert_eq!(ctx.host, "nas1");
        assert_eq!(ctx.format_probe, ["-1,234.57", "1.23M"]);
        assert_eq!(ctx.zone.offsets, vec![[1_759_000_000_000, -240]]);
    }

    thread_local! {
        static FOLLOWED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    #[test]
    fn de_bridged_dashboard_views_still_reach_analytics_first() {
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
        assert!(note("signed-out", r#"{"state":"loading"}"#).is_none());
        assert!(note("signed-out", "not json").is_none());
        assert!(note("dashboard", r#"{"version":2}"#).is_none());
    }
}
