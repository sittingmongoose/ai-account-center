//! The Accounts & Settings view built in Rust (`public/accounts-view.mjs` `accountsViewModel`).
//!
//! This is the composition half of wave 3: the page's own decisions (row status, action slots, footers, the inline
//! flows, the lines under rows, the trash, Update apps, Sign-in & connection, the Settings cards and the about line)
//! are built here from the dashboard answer and the page state the frame hands over. The clock is passed in — `now`
//! plus the display zone and the page's two format calls — so every age and date word is testable off the browser and
//! no word function reads `js_sys::Date` itself (the lead's call on the design step the previous seat left open).

mod flows;
mod panels;

/// The usage-log tables the Settings form's own check reads (`accounts/controller/settings.rs`):
/// `LOG_SOURCE_HOSTS`, `logSourceHostId`, `LOG_SOURCE_PATH_HINT` and `LOG_SOURCE_TOOL_LABEL`.
pub use panels::{hosts_for_tool, log_source_hint, log_source_host_id, log_source_tool_label};
mod results;
mod rows;

/// Build one Accounts & Settings view for the frame: the dashboard answer and the page state in, the view's JSON
/// out. The frame parses it, sets the one field only the browser knows (the Home-screen app row) and pushes it.
///
/// Call it inside a function, never at a module body: page modules are evaluated before the instance is bound.
#[wasm_bindgen::prelude::wasm_bindgen(js_name = accountsView)]
pub fn accounts_view(data_json: &str, ctx_json: &str) -> String {
    // An input this build cannot read is no view at all: the frame falls back to the JS builder rather than drawing
    // an empty page (its check is the view's version).
    let Ok(data) = serde_json::from_str::<Value>(data_json) else {
        return String::new();
    };
    let Ok(ctx) = serde_json::from_str::<Ctx>(ctx_json) else {
        return String::new();
    };
    let clock = Clock::browser(ctx.now, &ctx.zone);
    serde_json::to_string(&view(&data, &ctx, &clock)).unwrap_or_default()
}

use super::gates;
use super::model::*;
use crate::words;
use serde_json::{Map, Value};

/// The view-model's provider registry: `(id, label, longLabel)`, in the page's order
/// (`view-model.mjs` `PROVIDER_REGISTRY`). The card's title is the long label.
pub const PROVIDERS: &[(&str, &str, &str)] = &[
    ("claude", "Claude", "Claude"),
    ("codex", "Codex", "Codex"),
    ("antigravity", "Antigravity", "Google Antigravity CLI"),
    ("cursor", "Cursor", "Cursor"),
    ("muse", "Muse Code", "Muse Code"),
    ("kimi-code", "Kimi Code", "Kimi Code"),
    ("qwen", "Qwen Token Plan", "Qwen Token Plan"),
    ("zai", "Z.ai Coding Plan", "Z.ai Coding Plan"),
    ("opencode-go", "OpenCode Go", "OpenCode Go"),
    ("mistral", "Mistral Vibe", "Mistral Vibe"),
];

/// The providers whose own sign-in flows sit in the first column on a wide screen (`kinds::first_column`,
/// the page's `COL_A`).
pub fn first_column() -> &'static [&'static str] {
    super::kinds::first_column()
}

/// The registry's short label, else its long label, else the id itself.
pub fn provider_label(id: &str) -> String {
    PROVIDERS
        .iter()
        .find(|(provider, _, _)| *provider == id)
        .map(|(_, label, _)| (*label).to_string())
        .unwrap_or_else(|| gates::provider_name(id))
}

/// The card's title.
pub fn provider_long_label(id: &str) -> String {
    PROVIDERS
        .iter()
        .find(|(provider, _, _)| *provider == id)
        .map(|(_, _, long)| (*long).to_string())
        .unwrap_or_else(|| gates::provider_name(id))
}

/// The note a trusted local network shows, from `transport.mjs` `TRUSTED_NOTE`.
pub const TRUSTED_NOTE: &str = "Local network trusted. Passwords, keys and sign-in codes cross your home network without encryption.";

/// One `Intl.DateTimeFormat` call in the display zone: the words for an instant and an option shape.
pub type FormatFn = fn(f64, &[(&'static str, &'static str)], &str) -> String;
/// `Date.parse` as the browser answers it: `None` where JavaScript gives `NaN`.
pub type ParseFn = fn(&str) -> Option<f64>;

/// The clock the view reads: the page's `now`, its display zone, and the two browser calls (formatting and
/// parsing). Host tests pass stand-ins, so a view can be built and checked without a browser.
#[derive(Clone)]
pub struct Clock {
    pub now: f64,
    pub zone: String,
    pub format: FormatFn,
    pub parse: ParseFn,
}

impl Clock {
    /// The page's own clock: `now`, the saved display zone, `Date.parse` and `Intl`.
    pub fn browser(now: f64, zone: &str) -> Self {
        Self {
            now,
            zone: if zone.is_empty() {
                "America/New_York".into()
            } else {
                zone.into()
            },
            format: browser_format,
            parse: browser_parse,
        }
    }
}

/// `Date.parse(value)` as the page's browser answers it.
pub fn browser_parse(value: &str) -> Option<f64> {
    if value.is_empty() {
        return None;
    }
    let ms = js_sys::Date::parse(value);
    (!ms.is_nan()).then_some(ms)
}

/// One `Intl.DateTimeFormat` call in the display zone, through the browser's own formatter.
pub fn browser_format(ms: f64, options: &[(&'static str, &'static str)], zone: &str) -> String {
    let date = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(ms));
    let object = js_sys::Object::new();
    for (key, value) in options.iter().copied() {
        let _ = js_sys::Reflect::set(&object, &key.into(), &value.into());
    }
    let _ = js_sys::Reflect::set(&object, &"timeZone".into(), &zone.into());
    date.to_locale_string("en-US", &object).into()
}

/// The page state the frame hands over. Everything here is the frame's: the dashboard answer is separate, and the
/// controller's state (registry, flows, lines, prefs, sign-in) comes along exactly as the JS controller keeps it.
#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Ctx {
    pub now: f64,
    /// The display zone from Settings (`time-format.mjs`), `America/New_York` until one is saved.
    pub zone: String,
    pub profiles: Vec<Value>,
    pub platform: String,
    pub antigravity_inventory: Value,
    pub refresh_seconds: Option<u32>,
    pub refresh_known: bool,
    pub update_job: Value,
    pub username: String,
    pub host: String,
    pub origin: String,
    pub transport: String,
    pub session_hours: f64,
    pub signed_in_at: Option<f64>,
    pub server_version: String,
    pub registry: Value,
    pub flows: Map<String, Value>,
    pub lines: Map<String, Value>,
    pub busy_act: String,
    pub vis_pending: Vec<String>,
    pub check: Value,
    pub signin: Value,
    pub prefs: Value,
    /// A Claude Open's progress by profile id (`claude-open.mjs` `openProgress`).
    pub open_progress: Map<String, Value>,
    pub install: String,
}

impl Ctx {
    pub fn registry_accounts(&self) -> &[Value] {
        self.registry
            .get("accounts")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub fn registry_row(&self, id: &str) -> Option<&Value> {
        self.registry_accounts()
            .iter()
            .find(|row| text(row, "id") == id)
    }

    pub fn trash(&self) -> &[Value] {
        self.registry
            .get("trash")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub fn flow(&self, provider: &str) -> Option<&Value> {
        self.flows.get(provider)
    }

    pub fn line(&self, id: &str) -> Option<&Value> {
        self.lines.get(id)
    }

    /// A visibility save with this prefix is waiting (`visPending`).
    pub fn waiting(&self, prefix: &str) -> bool {
        self.vis_pending.iter().any(|key| key.starts_with(prefix))
    }

    pub fn profiles_row(&self, id: &str) -> Option<&Value> {
        self.profiles.iter().find(|row| text(row, "id") == id)
    }
}

/// The text of a field, or `""` where the page's `text()` would say the same.
pub(crate) fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

pub(crate) fn boolean(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool) == Some(true)
}

pub(crate) fn number(value: &Value, key: &str) -> Option<f64> {
    value.get(key).and_then(Value::as_f64)
}

pub(crate) fn array<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

pub(crate) fn string_list<'a>(value: &'a Value, key: &str) -> Vec<&'a str> {
    array(value, key).iter().filter_map(Value::as_str).collect()
}

pub(crate) fn object<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value.get(key).filter(|value| value.is_object())
}

/// The page's `article(word)`.
pub(crate) fn article(word: &str) -> &'static str {
    match word.chars().next() {
        Some(first) if "aeiouAEIOU".contains(first) => "an",
        _ => "a",
    }
}

/// A submitted caption's option shape: the day and the clock, in the display zone.
pub(crate) const DATE_TIME: &[(&str, &str)] = &[
    ("month", "short"),
    ("day", "numeric"),
    ("hour", "numeric"),
    ("minute", "2-digit"),
];
/// The day alone.
pub(crate) const DAY: &[(&str, &str)] = &[("month", "short"), ("day", "numeric")];
/// The clock alone.
pub(crate) const CLOCK: &[(&str, &str)] = &[("hour", "numeric"), ("minute", "2-digit")];

pub(crate) fn parsed(clock: &Clock, value: &str) -> Option<f64> {
    (clock.parse)(value)
}

pub(crate) fn valid_date(clock: &Clock, value: &Value) -> Option<f64> {
    value.as_str().and_then(|value| parsed(clock, value))
}

pub(crate) fn at(clock: &Clock, iso: &str) -> Option<f64> {
    parsed(clock, iso)
}

pub(crate) fn date_time(clock: &Clock, iso: &str) -> String {
    match at(clock, iso) {
        Some(ms) => format_ms(clock, ms, DATE_TIME),
        None => String::new(),
    }
}

/// One instant's words in the display zone with an option shape the caller names.
pub(crate) fn format_ms(
    clock: &Clock,
    ms: f64,
    options: &[(&'static str, &'static str)],
) -> String {
    (clock.format)(ms, options, &clock.zone)
}

pub(crate) fn day_word(clock: &Clock, iso: &str) -> String {
    match at(clock, iso) {
        Some(ms) => (clock.format)(ms, DAY, &clock.zone),
        None => String::new(),
    }
}

pub(crate) fn clock_word(clock: &Clock, iso: &str) -> String {
    match at(clock, iso) {
        Some(ms) => (clock.format)(ms, CLOCK, &clock.zone),
        None => String::new(),
    }
}

/// `relative(value, now)` against the page's clock.
pub(crate) fn relative(clock: &Clock, iso: &str) -> String {
    match at(clock, iso) {
        Some(ms) => words::relative_ms((clock.now - ms) as i64),
        None => String::new(),
    }
}

/// A page run (the seam's `Run`: text, emphasis, tone).
pub(crate) fn run(text: impl Into<String>, strong: bool, tone: &str) -> crate::api::Run {
    crate::api::Run {
        text: text.into(),
        strong,
        tone: Some(tone.to_string()),
    }
}

/// The words one row's source column carries.
pub fn source_lines(provider: &str, account: &Value, registry: Option<&Value>) -> (String, String) {
    let lines = rows::source_lines(provider, account, registry);
    (
        lines.first().cloned().unwrap_or_default(),
        lines.get(1).cloned().unwrap_or_default(),
    )
}

/// The trusted-network note the flow panels carry.
pub(crate) fn trust_note(ctx: &Ctx) -> String {
    let network = ctx.signin.get("network").filter(|value| value.is_object());
    let trusted = match network
        .and_then(|network| network.get("trustLocalNetwork"))
        .and_then(Value::as_bool)
    {
        Some(_) => {
            network
                .and_then(|network| network.get("connection"))
                .and_then(|connection| connection.get("trusted"))
                .and_then(Value::as_bool)
                == Some(true)
        }
        None => {
            ctx.check
                .get("connection")
                .and_then(|connection| connection.get("trusted"))
                .and_then(Value::as_bool)
                == Some(true)
        }
    };
    if trusted {
        TRUSTED_NOTE.to_string()
    } else {
        String::new()
    }
}

/// The whole view: every card, in the page's registry order, split into the first column and the rest.
pub fn view(data: &Value, ctx: &Ctx, clock: &Clock) -> AccountsView {
    let accounts = array(data, "accounts");
    let settings = data.get("settings").cloned().unwrap_or(Value::Null);
    let hidden_providers: Vec<&str> = string_list(&settings, "hiddenProviders");
    let tray_known = settings
        .get("trayHiddenProviders")
        .is_some_and(Value::is_array);
    let tray_hidden: Vec<&str> = string_list(&settings, "trayHiddenProviders");
    let ids_known = settings
        .get("hiddenAccountIds")
        .is_some_and(Value::is_array);
    let hidden_ids: Vec<&str> = string_list(&settings, "hiddenAccountIds");
    let tray_ids_known = settings
        .get("trayHiddenAccountIds")
        .is_some_and(Value::is_array);
    let tray_ids: Vec<&str> = string_list(&settings, "trayHiddenAccountIds");
    let visibility_ok = settings.get("visibilityAvailable").and_then(Value::as_bool) != Some(false);
    let trust = trust_note(ctx);

    let mut providers = Vec::new();
    for (id, label, _long_label) in PROVIDERS {
        let Some(def) = super::kinds::account_kind(id) else {
            continue;
        };
        let server = gates::provider_entry(data, id);
        let mut mine: Vec<Value> = accounts
            .iter()
            .filter(|account| text(account, "provider") == *id)
            .cloned()
            .collect();
        // Accounts the registry lists that the dashboard has no row for yet (a profile created a moment ago). A
        // discover or stored-key entry is never a stand-in: the server shows it only through its own rows.
        for reg in ctx.registry_accounts() {
            if text(reg, "provider") != *id {
                continue;
            }
            let credential = reg.get("credential");
            let kind = credential.map(|credential| text(credential, "kind"));
            if matches!(kind, Some("discover") | Some("stored-key")) {
                continue;
            }
            if mine
                .iter()
                .any(|account| text(account, "id") == text(reg, "id"))
            {
                continue;
            }
            mine.push(serde_json::json!({
                "id": text(reg, "id"),
                "provider": text(reg, "provider"),
                "email": text(reg, "email"),
                "label": text(reg, "label"),
                "plan": null,
                "platform": text(reg, "platform"),
                "status": "needs_sign_in",
                "windows": [],
                "capabilities": {},
                "lifecycle": reg.get("lifecycle").cloned().unwrap_or(Value::Null),
            }));
        }

        let hidden_server = hidden_providers.contains(id);
        let tray_provider_hidden = tray_known && tray_hidden.contains(id);
        let mut built_rows = Vec::with_capacity(mine.len());
        for account in &mine {
            built_rows.push(build_row(
                id,
                account,
                data,
                ctx,
                clock,
                &hidden_ids,
                ids_known,
                &tray_ids,
                tray_ids_known,
                visibility_ok,
                hidden_server,
                tray_provider_hidden,
            ));
        }

        let add_gate = gates::gate(server, gates::GateKind::Add, id);
        let ws_cap = gates::has_web_session_cap(server);
        let needs = if *id == "antigravity" && !add_gate.live {
            format!("Needs setup: {}", add_gate.reason)
        } else {
            String::new()
        };
        let kind_label = if ws_cap && *id == "qwen" {
            "Pasted console session".to_string()
        } else {
            def.kind_label.to_string()
        };
        let how = if !needs.is_empty() {
            needs.clone()
        } else if ws_cap && *id == "qwen" {
            "Paste a Qwen console Cookie header once on a trusted connection; the dashboard reads usage directly over HTTPS.".into()
        } else if ws_cap && *id == "muse" {
            "Paste a dev.meta.ai Cookie header once on a trusted connection for portal quota; never paste a dca: CLI token.".into()
        } else if ws_cap && *id == "opencode-go" {
            "API keys for Go usage; paste an opencode.ai/console Cookie header on a key\u{2019}s row once for its Zen prepaid wallet.".into()
        } else {
            def.how.to_string()
        };
        let count = built_rows.len() as u32;
        let flow = flows::flow_view(id, ctx.flow(id), ctx, clock, &trust, data);
        let trash = if *id == "claude" {
            flows::trash_rows(ctx.trash(), ctx, clock)
        } else {
            Vec::new()
        };
        providers.push(Provider {
            id: (*id).to_string(),
            label: provider_long_label(id),
            kind_label,
            kind_icon: def.icon.to_string(),
            count,
            count_text: format!("{count} {}", if count == 1 { "account" } else { "accounts" }),
            visible: !hidden_server,
            hidden_note: if hidden_server {
                "Hidden on the dashboard".into()
            } else {
                String::new()
            },
            toggle_enabled: visibility_ok && !ctx.waiting("show:"),
            toggle_tip: if visibility_ok {
                "Saved on the dashboard: every browser follows this choice.".into()
            } else {
                "The saved choices could not be read safely, so changing them waits for the next refresh.".into()
            },
            tray_visible: !tray_known || !tray_hidden.contains(id),
            tray_enabled: tray_known && visibility_ok && !ctx.waiting("tray:"),
            tray_coming: !tray_known,
            tray_tip: if tray_known {
                "Saved on the dashboard: the Mac and Windows trays follow this choice.".into()
            } else {
                "Showing or hiding a provider in the trays is not on this server yet.".into()
            },
            slots: def.slots as u32,
            how,
            needs: !needs.is_empty(),
            foot: rows::foot_actions(id, &mine, data, ctx, clock),
            empty: if count == 0 {
                format!("No {label} accounts yet.")
            } else {
                String::new()
            },
            flow,
            trash,
            rows: built_rows,
        });
    }

    let col_a = providers
        .iter()
        .filter(|provider| first_column().contains(&provider.id.as_str()))
        .cloned()
        .collect();
    let col_b = providers
        .iter()
        .filter(|provider| !first_column().contains(&provider.id.as_str()))
        .cloned()
        .collect();
    let access_open = text(&ctx.check, "accessMode") == "open";
    AccountsView {
        version: super::model::ACCOUNTS_VIEW_VERSION,
        logins_step3: boolean(data, "loginsStep3"),
        access_message: if access_open {
            "Accounts & Settings needs dashboard sign-in: run `ai-account-center dashboard auth setup` on the dashboard computer.".into()
        } else {
            String::new()
        },
        col_a,
        col_b,
        install: if ctx.install.is_empty() {
            "hidden".into()
        } else {
            ctx.install.clone()
        },
        refresh: Refresh {
            seconds: ctx.refresh_seconds.unwrap_or(60),
            known: ctx.refresh_known,
        },
        timezone: panels::timezone_view(&ctx.prefs),
        cleanup: panels::cleanup_view(&ctx.prefs),
        log_sources: panels::log_sources_view(&ctx.prefs),
        update: results::update_results(&ctx.update_job, clock),
        signin: panels::signin_facts(ctx, clock),
        connection: panels::connection_facts(ctx),
        about: About {
            version: if ctx.server_version.is_empty() {
                "Daylight Atlas dashboard".into()
            } else {
                format!("Version {}", ctx.server_version)
            },
        },
    }
}

/// One account row: its name and email, plan, status, source column, action slots and its two switches.
#[allow(clippy::too_many_arguments)]
fn build_row(
    provider: &str,
    account: &Value,
    data: &Value,
    ctx: &Ctx,
    clock: &Clock,
    hidden_ids: &[&str],
    ids_known: bool,
    tray_ids: &[&str],
    tray_ids_known: bool,
    visibility_ok: bool,
    provider_dash_hidden: bool,
    provider_tray_hidden: bool,
) -> Row {
    let id = text(account, "id");
    let email = text(account, "email");
    let owner_email = text(account, "ownerEmail");
    let label = text(account, "label");
    let registry = ctx.registry_row(id);
    let (home_profile, _, _) = home_row(provider, account, ctx);
    let stored = if registry.is_none() {
        stored_key_entry(account, ctx)
    } else {
        None
    };
    let (src, src_sub) = if registry.is_none() && stored.is_some() {
        (
            format!("Key stored on {}", rows::host_label(account)),
            String::new(),
        )
    } else {
        source_lines(provider, account, registry)
    };
    let (status, mut sampled, mut sampled_tip) =
        rows::row_status(provider, account, registry, clock);
    // A Claude Open in progress takes the "sampled" line while it runs.
    if provider == "claude"
        && let Some(opening) = ctx
            .open_progress
            .get(&home_profile)
            .and_then(|opening| opening.get("text"))
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
    {
        sampled = opening.to_string();
        sampled_tip = opening.to_string();
    }
    let provider_label = text(account, "providerLabel");
    let (heading, sub_email) = words::account_name(
        email,
        owner_email,
        label,
        provider_label,
        "Account identity unavailable",
    );
    let named = !sub_email.is_empty();
    let plan = text(account, "plan");
    let can_email = registry.is_some()
        && email.is_empty()
        && !matches!(provider, "claude" | "codex" | "antigravity");
    let can_rename = (provider == "claude"
        && id == format!("claude:{home_profile}")
        && !home_profile.is_empty())
        || provider == "codex"
        || registry.is_some()
        || (provider == "antigravity" && !text_cap(account, "antigravityProfileId").is_empty());
    let actions = rows::row_actions(provider, account, data, ctx, clock);
    let line = flows::line_view(id, &heading, ctx.line(id), false);
    let gone = line.kind == "removing";
    let (shown_dash, shown_tray, dash_enabled, tray_acct_enabled) = switches(
        id,
        hidden_ids,
        ids_known,
        tray_ids,
        tray_ids_known,
        visibility_ok,
        ctx,
        provider_dash_hidden,
        provider_tray_hidden,
    );
    let with_provider = "Hidden with its provider. Turn the provider's switch on first.";
    Row {
        id: id.to_string(),
        provider: provider.to_string(),
        email: heading,
        sub_email,
        meta: words::plan_label(plan, provider),
        status,
        sampled,
        sampled_tip,
        src,
        src_sub,
        profile: home_profile.clone(),
        label: if named {
            label.to_string()
        } else {
            String::new()
        },
        can_rename,
        can_email,
        owner_email: if email.is_empty() {
            owner_email.to_string()
        } else {
            String::new()
        },
        actions,
        line,
        gone,
        shown_dash,
        shown_tray,
        dash_enabled,
        tray_acct_enabled,
        dash_tip: if !visibility_ok {
            "The saved choices could not be read safely, so changing them waits for the next refresh.".into()
        } else if provider_dash_hidden {
            with_provider.into()
        } else {
            "Show this account on the dashboard. The trays keep their own switch.".into()
        },
        tray_acct_tip: if !tray_ids_known {
            "Hiding one account in the trays is not on this server yet.".into()
        } else if !visibility_ok {
            "The saved choices could not be read safely, so changing them waits for the next refresh.".into()
        } else if provider_tray_hidden {
            with_provider.into()
        } else {
            "Show this account in the Mac and Windows trays. The dashboard keeps its own switch."
                .into()
        },
    }
}

#[allow(clippy::too_many_arguments)]
fn switches(
    id: &str,
    hidden_ids: &[&str],
    ids_known: bool,
    tray_ids: &[&str],
    tray_ids_known: bool,
    visibility_ok: bool,
    ctx: &Ctx,
    provider_dash_hidden: bool,
    provider_tray_hidden: bool,
) -> (bool, bool, bool, bool) {
    let shown_dash = !hidden_ids.contains(&id);
    let shown_tray = !tray_ids_known || !tray_ids.contains(&id);
    (
        shown_dash,
        shown_tray,
        ids_known && visibility_ok && !provider_dash_hidden && !ctx.waiting("acct-show:"),
        tray_ids_known && visibility_ok && !provider_tray_hidden && !ctx.waiting("acct-tray:"),
    )
}

fn text_cap(account: &Value, key: &str) -> String {
    account
        .get("capabilities")
        .map(|capabilities| text(capabilities, key).to_string())
        .unwrap_or_default()
}

/// The home row facts a Claude Open needs: the profile id and whether each computer can open it.
fn home_row(provider: &str, account: &Value, ctx: &Ctx) -> (String, bool, bool) {
    let profile = match provider {
        "claude" => text_cap(account, "claudeProfileId"),
        "codex" => text_cap(account, "codexProfile"),
        "antigravity" => text_cap(account, "antigravityProfileId"),
        _ => String::new(),
    };
    if provider != "claude" || profile.is_empty() {
        return (profile, false, false);
    }
    let Some(launcher) = ctx.profiles_row(&profile) else {
        return (profile, false, false);
    };
    let can = |target: &str| {
        launcher
            .get(target)
            .map(|launcher| boolean(launcher, "canOpen"))
            .unwrap_or(false)
    };
    let windows_uri = launcher
        .get("windows")
        .map(|windows| text(windows, "launchUri"))
        .unwrap_or_default();
    (
        profile,
        can("mac"),
        can("windows") || (ctx.platform == "windows" && !windows_uri.is_empty()),
    )
}

/// The discover entry a per-key row comes from (`storedKeyEntry`): the parent's id, when the row id ends in eight
/// hex digits and the parent is the OpenCode Go discover entry for the same provider.
pub(crate) fn stored_key_entry(account: &Value, ctx: &Ctx) -> Option<String> {
    let id = text(account, "id");
    let (parent_id, suffix) = id.rsplit_once(':')?;
    if suffix.len() != 8
        || !suffix
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    {
        return None;
    }
    let parent = ctx.registry_row(parent_id)?;
    let discover = parent
        .get("credential")
        .map(|credential| text(credential, "kind") == "discover")
        .unwrap_or(false);
    (discover && text(parent, "provider") == text(account, "provider"))
        .then(|| parent_id.to_string())
}

/// The count of accounts a discover entry stands for, by parent id.
pub(crate) fn stored_key_count(parent: &str, data: &Value, ctx: &Ctx) -> usize {
    array(data, "accounts")
        .iter()
        .filter(|account| stored_key_entry(account, ctx).as_deref() == Some(parent))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const PAGE_VIEW: &str = include_str!("../../../../public/accounts-view.mjs");
    const PAGE_MODEL: &str = include_str!("../../../../public/view-model.mjs");

    fn stub_parse(value: &str) -> Option<f64> {
        match value {
            "" => None,
            "2026-11-14T12:00:00Z" => Some(1_763_121_600_000.0),
            "2026-11-14T11:55:00Z" => Some(1_763_121_540_000.0),
            "2026-11-01T00:00:00Z" => Some(1_761_955_200_000.0),
            "2026-12-01T00:00:00Z" => Some(1_764_547_200_000.0),
            "2026-11-20T00:00:00Z" => Some(1_763_596_800_000.0),
            _ => None,
        }
    }

    fn stub_format(ms: f64, options: &[(&'static str, &'static str)], _zone: &str) -> String {
        // The stand-in words are the epoch and the shape; the logic under test is which word is asked for where.
        let shape: Vec<&str> = options.iter().map(|(key, _)| *key).collect();
        format!("{ms:.0}[{}]", shape.join(","))
    }

    fn clock(now: f64) -> Clock {
        Clock {
            now,
            zone: "America/New_York".into(),
            format: stub_format,
            parse: stub_parse,
        }
    }

    fn ctx() -> Ctx {
        Ctx {
            now: 1_763_121_600_000.0,
            zone: "America/New_York".into(),
            ..Ctx::default()
        }
    }

    #[test]
    fn the_provider_registry_is_the_pages_own_order_and_labels() {
        let ids: Vec<&str> = PROVIDERS.iter().map(|(id, _, _)| *id).collect();
        assert_eq!(
            ids,
            [
                "claude",
                "codex",
                "antigravity",
                "cursor",
                "muse",
                "kimi-code",
                "qwen",
                "zai",
                "opencode-go",
                "mistral"
            ]
        );
        for (id, label, long) in PROVIDERS {
            let row = format!("id: '{id}',\n    label: '{label}',\n    longLabel: '{long}',");
            assert!(PAGE_MODEL.contains(&row), "{id}: {row}");
        }
        assert!(PAGE_VIEW.contains("const COL_A = ['claude', 'codex', 'antigravity'];"));
        assert_eq!(first_column(), &["claude", "codex", "antigravity"]);
        assert_eq!(provider_long_label("antigravity"), "Google Antigravity CLI");
        assert_eq!(provider_label("qwen"), "Qwen Token Plan");
    }

    #[test]
    fn the_versioned_view_carries_every_card_and_the_first_column_is_the_pages() {
        let data = json!({ "accounts": [], "providers": [], "settings": {} });
        let view = view(&data, &ctx(), &clock(1_763_121_600_000.0));
        assert_eq!(view.version, 4);
        assert_eq!(view.col_a.len(), 3);
        assert_eq!(view.col_b.len(), 7);
        assert_eq!(view.col_a[0].id, "claude");
        assert_eq!(view.col_a[2].id, "antigravity");
        assert_eq!(view.col_b[0].id, "cursor");
        assert_eq!(view.col_a[0].label, "Claude");
        assert_eq!(view.col_a[2].label, "Google Antigravity CLI");
        assert_eq!(view.col_a[0].count_text, "0 accounts");
        assert_eq!(view.col_a[0].empty, "No Claude accounts yet.");
        assert_eq!(view.refresh.seconds, 60);
        assert!(!view.refresh.known);
        assert_eq!(view.install, "hidden");
        assert_eq!(view.about.version, "Daylight Atlas dashboard");
        // Every card keeps its kind line and slots from the table.
        assert_eq!(view.col_a[0].kind_label, "Desktop profile");
        assert_eq!(view.col_a[0].slots, 3);
    }

    #[test]
    fn a_row_reads_its_name_email_plan_status_and_source() {
        let data = json!({
            "accounts": [{
                "id": "codex:work", "provider": "codex", "email": "work@example.com",
                "label": "Work", "plan": "pro", "status": "ok",
                "sampledAt": "2026-11-14T11:55:00Z", "platform": "windows",
                "capabilities": { "codexProfile": "work" }
            }],
            "providers": [{ "id": "codex", "capabilities": { "add": true, "signInAgain": true, "remove": true }, "accountCount": 1 }],
            "settings": { "hiddenProviders": [], "trayHiddenProviders": [] },
        });
        let view = view(&data, &ctx(), &clock(1_763_121_600_000.0));
        let row = &view.col_a[1].rows[0];
        assert_eq!(row.email, "Work");
        assert_eq!(row.sub_email, "work@example.com");
        assert_eq!(row.meta, "Pro");
        assert_eq!(row.status, "");
        assert_eq!(row.sampled, "sampled 1m ago");
        assert_eq!(
            (row.src.as_str(), row.src_sub.as_str()),
            ("Codex CLI device login", "Windows")
        );
        assert!(row.can_rename);
        assert!(!row.can_email);
        assert_eq!(row.label, "Work");
    }

    #[test]
    fn the_switches_read_the_two_lists_separately_and_the_provider_wins() {
        let data = json!({
            "accounts": [{ "id": "zai:acct:0123abcd", "provider": "zai", "email": "me@example.com", "platform": "mac" }],
            "providers": [{ "id": "zai", "capabilities": {} }],
            "settings": {
                "hiddenProviders": ["zai"],
                "hiddenAccountIds": ["zai:acct:0123abcd"],
                "trayHiddenProviders": ["zai"],
                "trayHiddenAccountIds": [],
                "visibilityAvailable": true
            },
        });
        let view = view(&data, &ctx(), &clock(1_763_121_600_000.0));
        let provider = &view.col_b[4];
        assert_eq!(provider.id, "zai");
        assert!(!provider.visible && !provider.tray_visible);
        let row = &provider.rows[0];
        assert!(!row.shown_dash);
        assert!(row.shown_tray, "the tray list's own value is kept");
        // The provider's own switch wins on each surface; the account's switch is drawn flat with its value kept.
        assert!(!row.dash_enabled);
        assert!(!row.tray_acct_enabled);
        assert!(row.tray_acct_tip.starts_with("Hidden with its provider."));
        assert!(provider.hidden_note.contains("Hidden on the dashboard"));
    }

    #[test]
    fn a_stored_key_parent_is_found_only_from_its_eight_hex_digits() {
        let mut context = ctx();
        context.registry = json!({ "accounts": [{
            "id": "opencode-go:discover", "provider": "opencode-go",
            "credential": { "kind": "discover" }
        }] });
        assert_eq!(
            stored_key_entry(
                &json!({ "id": "opencode-go:discover:0123abcd", "provider": "opencode-go" }),
                &context
            ),
            Some("opencode-go:discover".to_string())
        );
        assert_eq!(
            stored_key_entry(
                &json!({ "id": "opencode-go:discover:0123ABCD", "provider": "opencode-go" }),
                &context
            ),
            None
        );
        assert_eq!(
            stored_key_count(
                "opencode-go:discover",
                &json!({
                    "accounts": [
                        { "id": "opencode-go:discover:0123abcd", "provider": "opencode-go" },
                        { "id": "opencode-go:discover:4567cdef", "provider": "opencode-go" },
                        { "id": "zai:acct:1", "provider": "zai" }
                    ]
                }),
                &context
            ),
            2
        );
    }
}
