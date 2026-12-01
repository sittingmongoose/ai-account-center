//! The Accounts & Settings controller in Rust (`public/accounts-controller.mjs`): the state behind every sign-in and
//! sign-out control — the registry, "Show on dashboard" and "Show in tray", the inline flows and the sign-in jobs that
//! poll, the lines under rows, the trash, remove and restore approvals, the typed confirmations, the password change,
//! the paired trays, the trusted local network, the Settings saves and the usage log sources.
//!
//! The page's JavaScript controller awaited `call()` and its other dependencies. This one does not await: it returns
//! **effects** — a request to send, a toast, a redraw, a timer — and the frame runs them and hands the answers back
//! (`answer`, `timer`, `copied`, `networked`). That keeps one owner of the state (this module), makes every decision
//! testable off the browser (the tests drive a fake server through the same effects), and leaves the frame with the
//! browser's own work: fetch, toasts, storage, timers, the clipboard.
//!
//! The state is JSON in exactly the shape the view reads (`view::Ctx`: `registry`, `flows`, `lines`, `busyAct`,
//! `visPending`, `signin`, `prefs`), so the view is untouched by the move and a flow or a line is one object here.
//!
//! One concern at a time, as the wave's rule asks: `flows.rs` (the inline flows and job polling), `guarded.rs` (remove,
//! restore, the trash and the typed confirmations), `settings.rs` (the Dashboard sign-in block, the Settings saves, the
//! password and the devices). Every approval the page asked for is still asked for here, and every request still goes
//! through `routes.rs` — the server's own guards are unchanged.

mod flows;
mod guarded;
mod seam;
mod settings;

use super::checks;
use super::refusals::{self, Ctx as RefusalCtx, Failure};
use super::routes::{self, Request};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet, VecDeque};

/// A sign-in job is read again this often while it runs (the page's `JOB_POLL_MS`).
pub const JOB_POLL_MS: u32 = 2_000;
/// The Antigravity terminal watch: read the inventory this often (the page's `TERMINAL_POLL_MS`).
pub const TERMINAL_POLL_MS: u32 = 5_000;
/// …and give up after this long; the CLI itself times out at 15 minutes (`TERMINAL_WATCH_MS`).
pub const TERMINAL_WATCH_MS: f64 = 15.0 * 60_000.0;
/// The old browser-local "Show on dashboard" list, moved to the server once (`LEGACY_HIDDEN_KEY`).
pub const LEGACY_HIDDEN_KEY: &str = "aac-hidden-providers";

/// The providers the page lists, in its order (`view::PROVIDERS`).
pub fn providers() -> impl Iterator<Item = &'static str> {
    super::view::PROVIDERS.iter().map(|(id, _, _)| *id)
}

/// A provider is one the page knows.
pub fn is_provider(id: &str) -> bool {
    providers().any(|provider| provider == id)
}

/// The providers whose own key the page can store or replace.
pub const KEY_PROVIDERS: &[&str] = &["kimi-code", "zai", "opencode-go", "mistral"];

/// The provider surfaces that take a pasted web session.
pub fn web_session_surface(provider: &str) -> Option<&'static str> {
    match provider {
        "qwen" => Some("qwen"),
        "opencode-go" => Some("opencode-wallet"),
        "muse" => Some("muse"),
        _ => None,
    }
}

/// The provider's name, as the controller says it: the registry's label, else "This provider".
pub fn provider_word(provider: &str) -> String {
    super::view::PROVIDERS
        .iter()
        .find(|(id, _, _)| *id == provider)
        .map(|(_, label, _)| (*label).to_string())
        .unwrap_or_else(|| "This provider".into())
}

/// The refusal codes that open a line under the row instead of a toast (`REFUSALS`).
pub const REFUSAL_CODES: &[&str] = &[
    "account_active",
    "account_default",
    "account_protected",
    "last_account",
    "activation_running",
    "signin_running",
    "app_running",
    "app_state_unknown",
];

/// A refusal the page shows under the row rather than as a toast.
pub fn is_refusal(code: &str) -> bool {
    REFUSAL_CODES.contains(&code)
}

/// The actions that send a change; the local ones (open or close a flow, copy the code, type, cancel) are not among
/// them (`MUTATING_ACTIONS`, 33 kinds).
pub const MUTATING_ACTIONS: &[&str] = &[
    "accounts-show",
    "accounts-tray",
    "account-show",
    "account-tray",
    "account-rename",
    "signin-again",
    "signin",
    "session-signin",
    "recheck",
    "flow-submit",
    "flow-retry",
    "flow-open-app",
    "flow-recheck",
    "web-session-pick",
    "remove-wallet",
    "claude-host",
    "remove",
    "remove-commit",
    "restore",
    "restore-commit",
    "purge",
    "others-out",
    "network-off",
    "network-on",
    "pw-submit",
    "device-revoke",
    "devices-revoke-all",
    "session-lifetime",
    "time-zone",
    "cleanup-auto",
    "cleanup-now",
    "logsource-add",
    "logsource-remove",
];

/// Whether an action sends a change.
pub fn is_mutating(action: &str) -> bool {
    MUTATING_ACTIONS.contains(&action)
}

/// Every action kind `handle` answers, in the page's own order (`frame-seam.test.mjs`'s last test, in Rust): each is
/// a page action, so no row control the view draws is dropped by the frame's allowlist.
pub const HANDLED_ACTIONS: &[&str] = &[
    "accounts-show",
    "accounts-tray",
    "account-show",
    "account-tray",
    "account-rename",
    "add",
    "add-key",
    "replace-key",
    "paste-session",
    "remove-wallet",
    "web-session-region",
    "web-session-pick",
    "signin-again",
    "signin",
    "session-signin",
    "recheck",
    "flow-submit",
    "flow-cancel",
    "flow-done",
    "flow-retry",
    "flow-copy",
    "flow-open-url",
    "flow-open-app",
    "flow-recheck",
    "claude-host",
    "claude-open",
    "remove",
    "refuse",
    "line-cancel",
    "remove-commit",
    "restore",
    "restore-commit",
    "purge",
    "others-out",
    "network-off",
    "network-on",
    "session-lifetime",
    "time-zone",
    "cleanup-auto",
    "cleanup-now",
    "logsource-add",
    "logsource-remove",
    "pw-toggle",
    "pw-typing",
    "pw-submit",
    "device-revoke",
    "devices-revoke-all",
];

/// Whether `handle` answers this kind.
pub fn handles(action: &str) -> bool {
    HANDLED_ACTIONS.contains(&action)
}

/// What a job state ends a sign-in (`jobFinished`).
pub fn job_finished(job: &Value) -> bool {
    matches!(
        text(job, "state"),
        "succeeded" | "failed" | "expired" | "cancelled"
    )
}

/// The only fallback command the page shows for an Antigravity sign-in (`terminalCommand`).
pub fn terminal_command(payload: &Value) -> String {
    let Some(fallback) = payload
        .get("fallback")
        .filter(|fallback| fallback.is_object())
    else {
        return String::new();
    };
    let kind = text(fallback, "kind");
    let host = text(fallback, "host");
    let command = text(fallback, "command");
    let rest = command
        .strip_prefix("ai-account-center antigravity signin ")
        .unwrap_or("");
    let named = {
        let bytes = rest.as_bytes();
        !bytes.is_empty()
            && bytes[0].is_ascii_lowercase()
            && bytes.len() <= 48
            && bytes[1..].iter().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'_' || *byte == b'-'
            })
    };
    if kind == "terminal" && host == "ubuntu" && named {
        command.to_string()
    } else {
        String::new()
    }
}

/// `1 tray`, `2 trays`.
pub fn plural(n: i64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// `Mac tray and Windows tray`, `a, b and c`.
pub fn names(list: &[String]) -> String {
    match list {
        [] => String::new(),
        [only] => only.clone(),
        _ => format!(
            "{} and {}",
            list[..list.len() - 1].join(", "),
            list[list.len() - 1]
        ),
    }
}

/// `passwordChangedToast`: "Password changed. Mac tray and Windows tray stay signed in."
pub fn password_changed_toast(result: &Value, devices: &[Value]) -> (String, String) {
    let unavailable = result
        .get("pairedDevices")
        .map(|value| value.is_null())
        .unwrap_or(false);
    let listed: Vec<String> = if unavailable {
        Vec::new()
    } else {
        devices
            .iter()
            .map(|device| {
                let name = text(device, "name");
                if !name.is_empty() {
                    name.to_string()
                } else {
                    match text(device, "platform") {
                        "mac" => "Mac tray".into(),
                        "windows" => "Windows tray".into(),
                        _ => "A tray".into(),
                    }
                }
            })
            .collect()
    };
    let count = result
        .get("pairedDevices")
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite())
        .map(|n| n as i64)
        .unwrap_or(listed.len() as i64);
    let mut title = "Password changed.".to_string();
    if listed.len() == 1 {
        title = format!("Password changed. {} stays signed in.", listed[0]);
    } else if listed.len() > 1 {
        title = format!("Password changed. {} stay signed in.", names(&listed));
    } else if count > 0 {
        title = format!(
            "Password changed. {} signed in.",
            plural(count, "paired tray stays", "paired trays stay")
        );
    }
    let others = result
        .get("signedOutBrowsers")
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite())
        .map(|n| n as i64)
        .unwrap_or(0);
    let mut body = if others > 0 {
        format!(
            "{} signed out; this one stays signed in.",
            plural(others, "other browser was", "other browsers were")
        )
    } else {
        "This browser stays signed in.".to_string()
    };
    if unavailable {
        body.push_str(" Paired device count is unavailable.");
    }
    if text(result, "code") == "session_rotation_failed" {
        body.push_str(" If the page asks, sign in again with the new password.");
    }
    (title, body)
}

/// `revokeAllToast`: "Signed out all devices".
pub fn revoke_all_toast(result: &Value) -> (String, String) {
    let trays = result
        .get("revokedDevices")
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite())
        .map(|n| n as i64)
        .unwrap_or(0);
    let browsers = result
        .get("signedOutBrowsers")
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite())
        .map(|n| n as i64)
        .unwrap_or(0);
    let parts = [
        if trays > 0 {
            format!(
                "{} the pairing screen",
                plural(trays, "tray shows", "trays show")
            )
        } else {
            "No trays were paired".to_string()
        },
        if browsers > 0 {
            format!(
                "{} signed out",
                plural(browsers, "other browser was", "other browsers were")
            )
        } else {
            String::new()
        },
    ];
    let kept: Vec<&str> = parts
        .iter()
        .map(String::as_str)
        .filter(|part| !part.is_empty())
        .collect();
    (
        "Signed out all devices".into(),
        format!("{}. This browser stays signed in.", kept.join("; ")),
    )
}

/// One thing the frame does for the controller. Everything the browser owns — the network, the clipboard, the timers,
/// the storage, the toasts — is an effect, so the controller never touches them itself.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// Send one request; the frame answers with `answer`.
    Call { id: u32, request: Request },
    Toast {
        kind: &'static str,
        title: String,
        body: String,
        ms: u32,
    },
    /// The state changed: draw Accounts & Settings again.
    Changed,
    /// Replace the frame's dashboard response (a visibility save's own lists, a renamed row).
    SetData(Value),
    /// The change-password strength hint, one keystroke.
    Strength(Value),
    /// Copy a code or a command; the frame answers with `copied`.
    Copy { text: String, code: bool },
    /// Open the verification page.
    Open(String),
    /// Re-read the dashboard, then the registry (`reload`).
    Reload,
    /// Read a sign-in job again after this many milliseconds.
    Schedule { provider: String, ms: u32 },
    /// Stop the provider's timer.
    Cancel { provider: String },
    /// The local network trust was saved: the frame's copy of `GET /api/auth/check` follows it.
    NetworkChanged(Value),
    /// Drop the old browser-local "Show on dashboard" list.
    StorageRemove,
    /// The display time zone a saved preference names (`setDisplayTimeZone`).
    SetZone(String),
    /// One of the page's own waits (`schedule`): the frame calls `later` with this kind after `ms`.
    Later { kind: &'static str, ms: u32 },
}

impl Effect {
    pub fn json(&self) -> Value {
        match self {
            Effect::Call { id, request } => json!({
                "type": "call",
                "id": id,
                "method": request.method,
                "path": request.path,
                "body": request.body.clone().unwrap_or(Value::Null),
                "hasBody": request.body.is_some(),
            }),
            Effect::Toast {
                kind,
                title,
                body,
                ms,
            } => json!({ "type": "toast", "kind": kind, "title": title, "body": body, "ms": ms }),
            Effect::Changed => json!({ "type": "changed" }),
            Effect::SetData(data) => json!({ "type": "setData", "data": data }),
            Effect::Strength(view) => json!({ "type": "strength", "view": view }),
            Effect::Copy { text, code } => json!({ "type": "copy", "text": text, "code": code }),
            Effect::Open(url) => json!({ "type": "open", "url": url }),
            Effect::Reload => json!({ "type": "reload" }),
            Effect::Schedule { provider, ms } => {
                json!({ "type": "schedule", "provider": provider, "ms": ms })
            }
            Effect::Cancel { provider } => json!({ "type": "cancel", "provider": provider }),
            Effect::NetworkChanged(network) => {
                json!({ "type": "networkChanged", "network": network })
            }
            Effect::StorageRemove => json!({ "type": "storageRemove", "key": LEGACY_HIDDEN_KEY }),
            Effect::SetZone(zone) => json!({ "type": "setZone", "zone": zone }),
            Effect::Later { kind, ms } => json!({ "type": "later", "kind": kind, "ms": ms }),
        }
    }
}

/// The effects' JSON, the seam's answer.
pub fn effects(fx: Vec<Effect>) -> String {
    serde_json::to_string(&fx.iter().map(Effect::json).collect::<Vec<_>>()).unwrap_or_default()
}

/// The page's state every card reads, in the shape `view::Ctx` parses.
#[derive(Clone, Debug)]
pub struct State {
    pub registry: Value,
    pub flows: Map<String, Value>,
    pub lines: Map<String, Value>,
    pub busy_act: String,
    pub vis_pending: Vec<String>,
    pub signin: Value,
    pub prefs: Value,
}

/// An empty password form (`blankPassword`).
pub fn blank_password() -> Value {
    json!({ "open": false, "busy": false, "done": false, "field": "", "error": "", "nonce": 0, "strength": Value::Null })
}

/// The sign-in block before its first read.
pub fn blank_signin() -> Value {
    json!({ "session": Value::Null, "devices": Value::Null, "devicesError": false, "network": Value::Null, "pw": blank_password(), "busy": "" })
}

/// The Settings block before its first read.
pub fn blank_prefs() -> Value {
    json!({ "data": Value::Null, "busy": "", "cleanupBusy": false, "cleanupNote": "", "logSourcesError": "", "logSourcesNonce": 0 })
}

impl Default for State {
    fn default() -> Self {
        State {
            registry: Value::Null,
            flows: Map::new(),
            lines: Map::new(),
            busy_act: String::new(),
            vis_pending: Vec::new(),
            signin: blank_signin(),
            prefs: blank_prefs(),
        }
    }
}

impl State {
    /// The state as the view's context reads it (`registry`, `flows`, `lines`, `busyAct`, `visPending`, `signin`,
    /// `prefs`).
    pub fn json(&self) -> Value {
        json!({
            "registry": self.registry,
            "flows": self.flows,
            "lines": self.lines,
            "busyAct": self.busy_act,
            "visPending": self.vis_pending,
            "signin": self.signin,
            "prefs": self.prefs,
        })
    }
}

/// One visibility save waiting its turn: its key (`show:<p>`, `tray:<p>`, `acct-show:<id>`, `acct-tray:<id>`), and
/// what it saves.
#[derive(Clone, Debug)]
enum VisJob {
    Show(String, bool),
    Tray(String, bool),
    AccountShow(String, bool),
    AccountTray(String, bool),
    /// The one-time move of the old local list; `keys` is the key it waits under (none: it takes the chain only).
    Migrate(Vec<String>),
}

/// A request whose answer is still to come: what to do with it.
#[derive(Clone, Debug)]
enum Pending {
    Registry,
    Vis {
        job: VisJob,
    },
    Rename {
        id: String,
        next: String,
        with_email: bool,
        mail: String,
        renamed: bool,
        mail_changed: bool,
    },
    SigninAgain {
        id: String,
        base: Value,
    },
    Session {
        provider: String,
    },
    Job {
        provider: String,
        job: Value,
        serial: i64,
    },
    CancelJob {
        provider: String,
        job: Value,
        close: bool,
    },
    Follow {
        provider: String,
        base: Value,
    },
    Adopt {
        provider: String,
    },
    Code {
        provider: String,
    },
    Key {
        provider: String,
        replace: bool,
        serial: i64,
        account: String,
    },
    WebSession {
        provider: String,
        surface: String,
        cookie: String,
        body: Value,
        choose: bool,
    },
    Agy {
        provider: String,
        serial: i64,
        started: f64,
        baseline: bool,
    },
    Recheck {
        id: String,
        in_flow: bool,
    },
    OpenApp {
        provider: String,
        platform: String,
    },
    ClaudeAdd {
        id: String,
        host: String,
    },
    ClaudeOpen {
        creating: bool,
        host: String,
    },
    RemoveAsk {
        id: String,
    },
    RemoveCommit {
        id: String,
    },
    RestoreAsk {
        key: String,
        trash: String,
    },
    RestoreCommit {
        key: String,
        trash: String,
        label: String,
    },
    PurgeAsk {
        trash: String,
    },
    /// One typed confirmation's commit: the purge flow, or a default Claude profile's removal.
    Purge {
        provider: String,
        serial: i64,
        purge: bool,
    },
    Section {
        which: &'static str,
    },
    Wallet {
        provider: String,
    },
    Others,
    NetworkSet {
        on: bool,
    },
    Lifetime {
        days: i64,
    },
    SavePrefs {
        note: String,
        then: Option<Box<AfterSave>>,
    },
    Cleanup,
    Password,
    Revoke {
        id: String,
    },
    RevokeAll,
}

/// What follows a successful preference save (`savePrefs(next, note)`'s callers).
#[derive(Clone, Debug)]
enum AfterSave {
    /// The usage log sources: bump the form's nonce so it starts empty.
    LogSourceAdded,
}

/// The controller: one owner of the page's state.
pub struct Controller {
    pub state: State,
    /// The dashboard response, as last received (the frame pushes it after every read).
    dash: Value,
    /// The two browser calls the words need (`Date.parse` and `Intl`), and `now`; injected, so host tests run.
    clock: super::view::Clock,
    serial: i64,
    /// Sign-in jobs the page closed: a registry read never opens them again.
    dismissed: HashSet<String>,
    /// Flows cancelled while their Add was in flight.
    cancelled: HashSet<i64>,
    /// Pasted cookies held in memory while a workspace or team is chosen, never in the state.
    secrets: HashMap<String, String>,
    migrated: bool,
    /// Visibility saves, one at a time, each reading the lists the one before it saved.
    vis: VecDeque<VisJob>,
    vis_busy: bool,
    pending: HashMap<u32, Pending>,
    next_id: u32,
    /// What the last `Copy` copied: the code (true) or the terminal command (false).
    copied_code: bool,
}

impl Controller {
    /// A controller with an empty state and the page's own clock.
    pub fn new(clock: super::view::Clock) -> Self {
        Controller {
            state: State::default(),
            dash: Value::Null,
            clock,
            serial: 0,
            dismissed: HashSet::new(),
            cancelled: HashSet::new(),
            secrets: HashMap::new(),
            migrated: false,
            vis: VecDeque::new(),
            vis_busy: false,
            pending: HashMap::new(),
            next_id: 0,
            copied_code: true,
        }
    }

    /// The page's state, for the seam (`accountsState`).
    pub fn state_json(&self) -> String {
        serde_json::to_string(&self.state.json()).unwrap_or_default()
    }

    /// The dashboard response as last received.
    pub fn dashboard(&self) -> &Value {
        &self.dash
    }

    // ------------------------------------------------------------------ the frame's entries
    /// One command from the frame: `name`, its argument, and the page's clock.
    pub fn command(&mut self, name: &str, arg: &Value) -> Vec<Effect> {
        if let Some(now) = arg.get("now").and_then(Value::as_f64) {
            self.clock.now = now;
        }
        if let Some(zone) = arg.get("zone").and_then(Value::as_str)
            && !zone.is_empty()
        {
            self.clock.zone = zone.to_string();
        }
        match name {
            "dashboard" => {
                self.dash = arg.get("data").cloned().unwrap_or(Value::Null);
                Vec::new()
            }
            "loadRegistry" => self.load_registry(),
            "loadSignin" => self.load_signin(),
            "loadPrefs" => self.load_prefs(),
            "loadAll" => {
                let mut fx = self.load_registry();
                fx.extend(self.load_signin());
                fx.extend(self.load_prefs());
                fx
            }
            "migrate" => self.migrate_local_hidden(arg),
            "reset" => self.reset(),
            "handle" => {
                let action = arg.get("action").and_then(Value::as_str).unwrap_or("");
                let value = arg.get("value").and_then(Value::as_str).unwrap_or("");
                self.handle(action, value)
            }
            "signinBusy" => {
                let busy = arg.get("busy").and_then(Value::as_str).unwrap_or("");
                self.set_signin_busy(busy);
                vec![Effect::Changed]
            }
            "answer" => {
                let id = arg.get("id").and_then(Value::as_u64).unwrap_or(0) as u32;
                let ok = arg.get("ok").and_then(Value::as_bool).unwrap_or(false);
                let status = arg.get("status").and_then(Value::as_u64).unwrap_or(0) as u16;
                let payload = arg.get("payload").cloned().unwrap_or(Value::Null);
                let network = arg.get("network").and_then(Value::as_bool).unwrap_or(false);
                let answer = if ok {
                    Ok((status, payload))
                } else {
                    Err(ErrAnswer {
                        status,
                        payload,
                        network,
                    })
                };
                self.answer(id, answer)
            }
            "timer" => {
                let provider = arg.get("provider").and_then(Value::as_str).unwrap_or("");
                self.poll_job(provider)
            }
            "copied" => {
                let ok = arg.get("ok").and_then(Value::as_bool).unwrap_or(false);
                self.copied(ok)
            }
            "networked" => self.networked(),
            "later" => {
                let kind = arg.get("kind").and_then(Value::as_str).unwrap_or("");
                match kind {
                    "pw-reset" => self.password_reset(),
                    _ => Vec::new(),
                }
            }
            _ => Vec::new(),
        }
    }

    /// The answer to a request, by its id.
    fn answer(&mut self, id: u32, result: Result<(u16, Value), ErrAnswer>) -> Vec<Effect> {
        let Some(pending) = self.pending.remove(&id) else {
            return Vec::new();
        };
        match pending {
            Pending::Registry => self.on_registry(result),
            Pending::Vis { job } => self.on_visibility(job, result),
            Pending::Rename {
                id,
                next,
                with_email,
                mail,
                renamed,
                mail_changed,
            } => self.on_rename(id, next, with_email, mail, renamed, mail_changed, result),
            Pending::SigninAgain { id, base } => self.on_signin_again(id, base, result),
            Pending::Session { provider } => self.on_session(provider, result),
            Pending::Job {
                provider,
                job,
                serial,
            } => self.on_job(provider, job, serial, result),
            Pending::CancelJob {
                provider,
                job,
                close,
            } => self.on_cancel_job(provider, job, close, result),
            Pending::Follow { provider, base } => self.on_follow(provider, base, result),
            Pending::Adopt { provider } => self.on_adopt(provider, result),
            Pending::Code { provider } => self.on_code(provider, result),
            Pending::Key {
                provider,
                replace,
                serial,
                account,
            } => self.on_key(provider, replace, serial, account, result),
            Pending::WebSession {
                provider,
                surface,
                cookie,
                body,
                choose,
            } => self.on_web_session(provider, surface, cookie, body, choose, result),
            Pending::Agy {
                provider,
                serial,
                started,
                baseline,
            } => self.on_agy(provider, serial, started, baseline, result),
            Pending::Recheck { id, in_flow } => self.on_recheck(id, in_flow, result),
            Pending::OpenApp { provider, platform } => self.on_open_app(provider, platform, result),
            Pending::ClaudeAdd { id, host } => self.on_claude_add(id, host, result),
            Pending::ClaudeOpen { creating, host } => self.on_claude_open(creating, host, result),
            Pending::RemoveAsk { id } => self.on_remove_ask(id, result),
            Pending::RemoveCommit { id } => self.on_remove_commit(id, result),
            Pending::RestoreAsk { key, trash } => self.on_restore_ask(key, trash, result),
            Pending::RestoreCommit { key, trash, label } => {
                self.on_restore_commit(key, trash, label, result)
            }
            Pending::PurgeAsk { trash } => self.on_purge_ask(trash, result),
            Pending::Purge {
                provider,
                serial,
                purge,
            } => self.on_purge_commit(provider, serial, purge, result),
            Pending::Section { which } => self.on_section(which, result),
            Pending::Wallet { provider } => self.on_wallet(provider, result),
            Pending::Others => self.on_others(result),
            Pending::NetworkSet { on } => self.on_network_set(on, result),
            Pending::Lifetime { days } => self.on_lifetime(days, result),
            Pending::SavePrefs { note, then } => self.on_save_prefs(note, then, result),
            Pending::Cleanup => self.on_cleanup(result),
            Pending::Password => self.on_password(result),
            Pending::Revoke { id } => self.on_revoke(id, result),
            Pending::RevokeAll => self.on_revoke_all(result),
        }
    }

    /// One request out; its id is what `answer` matches.
    fn call(&mut self, request: Request, pending: Pending) -> Effect {
        self.next_id += 1;
        let id = self.next_id;
        self.pending.insert(id, pending);
        Effect::Call { id, request }
    }

    /// The refusal words for a failure, and the toast that says them (`fail`).
    fn fail(
        &self,
        error: &ErrAnswer,
        ctx: RefusalCtx<'_>,
        kind: &'static str,
    ) -> (Effect, refusals::Refusal) {
        let refusal = error.words(ctx);
        (
            Effect::Toast {
                kind,
                title: refusal.title.clone(),
                body: refusal.body.clone(),
                ms: 6400,
            },
            refusal,
        )
    }

    /// The refusal words alone, for a line under a row.
    fn words(&self, error: &ErrAnswer, ctx: RefusalCtx<'_>) -> refusals::Refusal {
        error.words(ctx)
    }

    // ------------------------------------------------------------------ reads
    fn load_registry(&mut self) -> Vec<Effect> {
        let call = self.call(routes::registry(), Pending::Registry);
        vec![call]
    }

    fn on_registry(&mut self, result: Result<(u16, Value), ErrAnswer>) -> Vec<Effect> {
        match result {
            Ok((_, payload)) => self.state.registry = payload,
            Err(error) => {
                // an older server has no registry: the page then draws only what the dashboard response says
                if error.status != 404 {
                    let kept = std::mem::replace(&mut self.state.registry, Value::Null);
                    self.state.registry = kept;
                }
            }
        }
        let mut fx = self.resume_jobs();
        fx.push(Effect::Changed);
        fx
    }

    fn load_signin(&mut self) -> Vec<Effect> {
        vec![
            self.call(routes::session(), Pending::Section { which: "session" }),
            self.call(routes::devices(), Pending::Section { which: "devices" }),
            self.call(routes::network(), Pending::Section { which: "network" }),
        ]
    }

    fn load_prefs(&mut self) -> Vec<Effect> {
        vec![self.call(
            routes::preferences(),
            Pending::SavePrefs {
                note: String::new(),
                then: None,
            },
        )]
    }

    /// After a saved change: the dashboard response, then the registry (`reload`).
    fn reload(&self) -> Vec<Effect> {
        vec![Effect::Reload]
    }

    /// The whole page's reads (`loadAll`).
    pub fn reset(&mut self) -> Vec<Effect> {
        let providers: Vec<String> = self.state.flows.keys().cloned().collect();
        let mut fx: Vec<Effect> = providers
            .into_iter()
            .map(|provider| Effect::Cancel { provider })
            .collect();
        self.dismissed.clear();
        self.cancelled.clear();
        self.secrets.clear();
        self.state.registry = Value::Null;
        self.state.flows.clear();
        self.state.lines.clear();
        self.state.busy_act.clear();
        self.state.vis_pending.clear();
        self.state.signin = blank_signin();
        self.state.prefs = blank_prefs();
        self.vis.clear();
        self.vis_busy = false;
        self.pending.clear();
        fx.push(Effect::Changed);
        fx
    }

    // ------------------------------------------------------------------ the dashboard's own reads
    /// `data()?.settings`, as the page sees it.
    fn settings(&self) -> Value {
        self.dash
            .get("settings")
            .filter(|settings| settings.is_object())
            .cloned()
            .unwrap_or_else(|| json!({}))
    }

    fn account_of(&self, id: &str) -> Option<Value> {
        let in_dash = self
            .dash
            .get("accounts")
            .and_then(Value::as_array)
            .and_then(|accounts| accounts.iter().find(|account| text(account, "id") == id))
            .cloned();
        in_dash.or_else(|| {
            self.state
                .registry
                .get("accounts")
                .and_then(Value::as_array)
                .and_then(|accounts| accounts.iter().find(|account| text(account, "id") == id))
                .cloned()
        })
    }

    fn accounts_of(&self, provider: &str) -> Vec<Value> {
        self.dash
            .get("accounts")
            .and_then(Value::as_array)
            .map(|accounts| {
                accounts
                    .iter()
                    .filter(|account| text(account, "provider") == provider)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    fn provider_of(&self, id: &str) -> String {
        if let Some(account) = self.account_of(id) {
            let provider = text(&account, "provider");
            if !provider.is_empty() {
                return provider.to_string();
            }
        }
        if id.contains(':') {
            return id.split(':').next().unwrap_or("").to_string();
        }
        if id.starts_with("plan-opencode-go-console-") {
            return "opencode-go".into();
        }
        String::new()
    }

    fn name_of(&self, id: &str) -> String {
        let Some(account) = self.account_of(id) else {
            return "this account".into();
        };
        let email = text(&account, "email");
        if !email.is_empty() {
            return email.to_string();
        }
        let label = text(&account, "label");
        if !label.is_empty() {
            return label.to_string();
        }
        "this account".into()
    }

    /// The accounts a provider already has (the dashboard's rows, then the registry's), by profile or label.
    fn taken_profiles(&self, provider: &str) -> Vec<String> {
        let mut taken: Vec<String> = self
            .accounts_of(provider)
            .iter()
            .map(|account| {
                let profile = text(
                    account.get("capabilities").unwrap_or(&Value::Null),
                    "codexProfile",
                );
                if profile.is_empty() {
                    text(account, "label").to_string()
                } else {
                    profile.to_string()
                }
            })
            .collect();
        if let Some(accounts) = self
            .state
            .registry
            .get("accounts")
            .and_then(Value::as_array)
        {
            taken.extend(
                accounts
                    .iter()
                    .filter(|account| text(account, "provider") == provider)
                    .map(|account| text(account, "label").to_string()),
            );
        }
        taken
    }

    fn taken_claude(&self) -> Vec<String> {
        let mut taken: Vec<String> = self
            .accounts_of("claude")
            .iter()
            .filter_map(|account| {
                let capabilities = account.get("capabilities");
                let id = capabilities
                    .map(|caps| text(caps, "claudeProfileId"))
                    .unwrap_or("");
                (!id.is_empty()).then(|| id.to_string())
            })
            .collect();
        if let Some(trash) = self.state.registry.get("trash").and_then(Value::as_array) {
            taken.extend(trash.iter().map(|entry| text(entry, "label").to_string()));
        }
        taken
    }

    // ------------------------------------------------------------------ "Show on dashboard" and "Show in tray"
    fn lists(&self) -> (Vec<String>, Vec<String>) {
        let settings = self.settings();
        (
            strings(settings.get("hiddenProviders")),
            strings(settings.get("hiddenAccountIds")),
        )
    }

    /// Patch the dashboard the pages draw with a save's own lists (`applyVisibility`).
    fn apply_visibility(&mut self, saved: &Value) -> Vec<Effect> {
        if self.dash.is_null() || !saved.is_object() {
            return Vec::new();
        }
        let mut current = self.dash.clone();
        let mut settings = self.settings();
        for key in [
            "hiddenProviders",
            "hiddenAccountIds",
            "trayHiddenProviders",
            "trayHiddenAccountIds",
        ] {
            if saved.get(key).map(Value::is_array) == Some(true) {
                settings[key] = saved[key].clone();
            }
        }
        let hidden: HashSet<String> = strings(settings.get("hiddenProviders"))
            .into_iter()
            .collect();
        let tray: HashSet<String> = strings(settings.get("trayHiddenProviders"))
            .into_iter()
            .collect();
        let hidden_ids: HashSet<String> = strings(settings.get("hiddenAccountIds"))
            .into_iter()
            .collect();
        let tray_ids: HashSet<String> = strings(settings.get("trayHiddenAccountIds"))
            .into_iter()
            .collect();
        let tray_known = settings.get("trayHiddenProviders").map(Value::is_array) == Some(true)
            || settings.get("trayHiddenAccountIds").map(Value::is_array) == Some(true);
        if let Some(providers) = current.get_mut("providers").and_then(Value::as_array_mut) {
            for provider in providers.iter_mut() {
                let id = text(provider, "id").to_string();
                let had_tray = provider.get("trayVisible").is_some();
                provider["visible"] = Value::Bool(!hidden.contains(&id));
                if had_tray
                    || settings.get("trayHiddenProviders").map(Value::is_array) == Some(true)
                {
                    provider["trayVisible"] = Value::Bool(!tray.contains(&id));
                }
            }
        }
        if let Some(accounts) = current.get_mut("accounts").and_then(Value::as_array_mut) {
            for account in accounts.iter_mut() {
                let provider = text(account, "provider").to_string();
                let id = text(account, "id").to_string();
                let had_tray = account.get("trayHidden").is_some();
                account["hidden"] =
                    Value::Bool(hidden.contains(&provider) || hidden_ids.contains(&id));
                if had_tray || tray_known {
                    account["trayHidden"] =
                        Value::Bool(tray.contains(&provider) || tray_ids.contains(&id));
                }
            }
        }
        current["settings"] = settings;
        self.dash = current.clone();
        vec![Effect::SetData(current)]
    }

    /// The pending key a save waits under (none for the one-time migration).
    fn vis_key(job: &VisJob) -> Option<String> {
        match job {
            VisJob::Show(provider, _) => Some(format!("show:{provider}")),
            VisJob::Tray(provider, _) => Some(format!("tray:{provider}")),
            VisJob::AccountShow(id, _) => Some(format!("acct-show:{id}")),
            VisJob::AccountTray(id, _) => Some(format!("acct-tray:{id}")),
            VisJob::Migrate(_) => None,
        }
    }

    /// Queue one toggle's save; its key stays in `visPending` until the save is done (`queueVisibility`).
    fn queue_visibility(&mut self, job: VisJob) -> Vec<Effect> {
        if let Some(key) = Self::vis_key(&job) {
            self.state.vis_pending.push(key);
        }
        self.vis.push_back(job);
        let mut fx = vec![Effect::Changed];
        fx.extend(self.pump_visibility());
        fx
    }

    /// Start the next save when none runs (`serialVisibility` + `queueVisibility`).
    fn pump_visibility(&mut self) -> Vec<Effect> {
        if self.vis_busy {
            return Vec::new();
        }
        let Some(job) = self.vis.pop_front() else {
            return Vec::new();
        };
        self.vis_busy = true;
        match self.visibility_request(&job) {
            Some(request) => vec![self.call(request, Pending::Vis { job })],
            None => self.finish_visibility(job),
        }
    }

    /// The one request a save sends, or nothing when the server has no list for it (`bounds` in the page).
    fn visibility_request(&self, job: &VisJob) -> Option<Request> {
        let tray_known = |key: &str| self.settings().get(key).map(Value::is_array) == Some(true);
        match job {
            VisJob::Show(provider, show) => is_provider(provider).then(|| {
                routes::visibility_delta(
                    "hiddenProviders",
                    if *show {
                        &[]
                    } else {
                        std::slice::from_ref(provider)
                    },
                    if *show {
                        std::slice::from_ref(provider)
                    } else {
                        &[]
                    },
                )
            }),
            VisJob::Tray(provider, show) => {
                (is_provider(provider) && tray_known("trayHiddenProviders")).then(|| {
                    routes::visibility_delta(
                        "trayHiddenProviders",
                        if *show {
                            &[]
                        } else {
                            std::slice::from_ref(provider)
                        },
                        if *show {
                            std::slice::from_ref(provider)
                        } else {
                            &[]
                        },
                    )
                })
            }
            VisJob::AccountShow(id, show) => (account_id_ok(id) && tray_known("hiddenAccountIds"))
                .then(|| {
                    routes::visibility_delta(
                        "hiddenAccountIds",
                        if *show { &[] } else { std::slice::from_ref(id) },
                        if *show { std::slice::from_ref(id) } else { &[] },
                    )
                }),
            VisJob::AccountTray(id, show) => {
                (account_id_ok(id) && tray_known("trayHiddenAccountIds")).then(|| {
                    routes::visibility_delta(
                        "trayHiddenAccountIds",
                        if *show { &[] } else { std::slice::from_ref(id) },
                        if *show { std::slice::from_ref(id) } else { &[] },
                    )
                })
            }
            VisJob::Migrate(local) => {
                let (hidden, _) = self.lists();
                let mut union = hidden.clone();
                for id in local {
                    if !union.contains(id) {
                        union.push(id.clone());
                    }
                }
                (union.len() != hidden.len())
                    .then(|| routes::visibility_delta("hiddenProviders", local, &[]))
            }
        }
    }

    /// A save's turn ended: release its key (if it had one) and start the next.
    fn finish_visibility(&mut self, job: VisJob) -> Vec<Effect> {
        if let Some(key) = Self::vis_key(&job)
            && let Some(at) = self.state.vis_pending.iter().position(|k| *k == key)
        {
            self.state.vis_pending.remove(at);
        }
        self.vis_busy = false;
        let mut fx = vec![Effect::Changed];
        fx.extend(self.pump_visibility());
        fx
    }

    fn on_visibility(
        &mut self,
        job: VisJob,
        result: Result<(u16, Value), ErrAnswer>,
    ) -> Vec<Effect> {
        let mut fx = Vec::new();
        match result {
            Ok((_, payload)) => {
                fx.extend(self.apply_visibility(&payload));
                match &job {
                    VisJob::Migrate(_) => fx.push(Effect::StorageRemove),
                    VisJob::Show(provider, show) => {
                        let word = provider_word(provider);
                        fx.push(self.info(
                            if *show {
                                format!("{word} shown on the dashboard")
                            } else {
                                format!("{word} hidden from the dashboard")
                            },
                            "Saved on the dashboard: every browser follows this choice.",
                        ));
                    }
                    VisJob::Tray(provider, show) => {
                        let word = provider_word(provider);
                        fx.push(self.info(
                            if *show { format!("{word} shown in the trays") } else { format!("{word} hidden from the trays") },
                            "Saved on the dashboard: the Mac and Windows trays follow on their next refresh.",
                        ));
                    }
                    VisJob::AccountShow(id, show) => {
                        let who = self.name_of(id);
                        fx.push(self.info(
                            if *show { format!("{who} shown on the dashboard") } else { format!("{who} hidden from the dashboard") },
                            "Saved on the dashboard: every browser follows this choice. The trays keep their own switch.",
                        ));
                    }
                    VisJob::AccountTray(id, show) => {
                        let who = self.name_of(id);
                        fx.push(self.info(
                            if *show { format!("{who} shown in the trays") } else { format!("{who} hidden from the trays") },
                            "Saved on the dashboard: the Mac and Windows trays follow on their next refresh. The dashboard keeps its own switch.",
                        ));
                    }
                }
            }
            Err(error) => {
                if let VisJob::Migrate(_) = job {
                    // nothing was moved: the next open tries again
                    self.migrated = false;
                } else {
                    let provider = match &job {
                        VisJob::Show(provider, _) | VisJob::Tray(provider, _) => provider.clone(),
                        VisJob::AccountShow(id, _) | VisJob::AccountTray(id, _) => {
                            self.provider_of(id)
                        }
                        VisJob::Migrate(_) => String::new(),
                    };
                    let (toast, _) = self.fail(
                        &error,
                        RefusalCtx {
                            provider: &provider,
                            ..Default::default()
                        },
                        "err",
                    );
                    fx.push(toast);
                }
            }
        }
        fx.extend(self.finish_visibility(job));
        fx
    }

    fn set_shown(&mut self, provider: &str, show: bool) -> Vec<Effect> {
        if !is_provider(provider) {
            return Vec::new();
        }
        self.queue_visibility(VisJob::Show(provider.to_string(), show))
    }

    fn set_tray_shown(&mut self, provider: &str, show: bool) -> Vec<Effect> {
        if !is_provider(provider)
            || self
                .settings()
                .get("trayHiddenProviders")
                .map(Value::is_array)
                != Some(true)
        {
            return Vec::new();
        }
        self.queue_visibility(VisJob::Tray(provider.to_string(), show))
    }

    fn set_account_shown(&mut self, id: &str, show: bool) -> Vec<Effect> {
        if !account_id_ok(id)
            || self.settings().get("hiddenAccountIds").map(Value::is_array) != Some(true)
        {
            return Vec::new();
        }
        self.queue_visibility(VisJob::AccountShow(id.to_string(), show))
    }

    fn set_account_tray_shown(&mut self, id: &str, show: bool) -> Vec<Effect> {
        if !account_id_ok(id)
            || self
                .settings()
                .get("trayHiddenAccountIds")
                .map(Value::is_array)
                != Some(true)
        {
            return Vec::new();
        }
        self.queue_visibility(VisJob::AccountTray(id.to_string(), show))
    }

    /// Once: a "Show on dashboard" choice an older build saved in this browser moves to the server
    /// (`migrateLocalHidden`). `arg.storage` is `localStorage.getItem(LEGACY_HIDDEN_KEY)`, read by the frame.
    fn migrate_local_hidden(&mut self, arg: &Value) -> Vec<Effect> {
        if self.migrated {
            return Vec::new();
        }
        let raw = arg.get("storage").cloned();
        let Some(raw) = raw else {
            return Vec::new();
        };
        let local: Vec<String> = match raw {
            Value::String(raw) => serde_json::from_str::<Value>(&raw)
                .ok()
                .map(|parsed| strings(Some(&parsed)))
                .map(|ids| ids.into_iter().filter(|id| is_provider(id)).collect())
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        let settings = self.settings();
        if settings.is_null()
            || settings.get("visibilityAvailable").and_then(Value::as_bool) == Some(false)
        {
            return Vec::new();
        }
        self.migrated = true;
        if local.is_empty() {
            return vec![Effect::StorageRemove];
        }
        self.vis.push_back(VisJob::Migrate(local));
        let mut fx = vec![Effect::Changed];
        fx.extend(self.pump_visibility());
        // the outcome is `on_visibility`'s; a failure clears `migrated` there.
        fx
    }

    /// The row a save answers with names the account at once (`nameSaved`).
    fn name_saved(&mut self, id: &str, label: &str, owner_email: Option<&str>) -> Vec<Effect> {
        if self.dash.is_null() || label.is_empty() {
            return Vec::new();
        }
        let mut current = self.dash.clone();
        let Some(accounts) = current.get_mut("accounts").and_then(Value::as_array_mut) else {
            return Vec::new();
        };
        let mut found = false;
        for account in accounts.iter_mut() {
            if text(account, "id") != id {
                continue;
            }
            found = true;
            account["label"] = Value::String(label.to_string());
            if !text(account, "email").is_empty() {
                continue;
            }
            match owner_email {
                None => {}
                Some(mail) if !mail.is_empty() => {
                    account["ownerEmail"] = Value::String(mail.to_string());
                }
                Some(_) => {
                    if let Some(object) = account.as_object_mut() {
                        object.remove("ownerEmail");
                    }
                }
            }
        }
        if found {
            self.dash = current.clone();
            vec![Effect::SetData(current)]
        } else {
            Vec::new()
        }
    }

    /// One account's display name: `"<id>\n<new label>"`, or with the field, `"<id>\n<new label>\n<email>"`
    /// (empty clears it); the id never changes (`renameAccount`).
    fn rename_account(&mut self, value: &str) -> Vec<Effect> {
        let mut parts = value.split('\n');
        let id = parts.next().unwrap_or("").to_string();
        let raw = parts.next().unwrap_or("").to_string();
        let rest: Vec<&str> = parts.collect();
        let with_email = !rest.is_empty();
        let next = raw.trim().to_string();
        let mail = if with_email {
            rest.join("").trim().to_string()
        } else {
            String::new()
        };
        let problem = checks::label_problem(&next)
            .or_else(|| with_email.then(|| checks::email_problem(&mail)).flatten());
        if id.is_empty() || problem.is_some() {
            let mut fx = Vec::new();
            if !id.is_empty() {
                self.line(
                    &id,
                    json!({ "kind": "rename", "title": problem.unwrap_or_default(), "body": "" }),
                );
                fx.push(Effect::Changed);
            }
            return fx;
        }
        let before = self.account_of(&id);
        let renamed = next
            != before
                .as_ref()
                .map(|a| text(a, "label").trim().to_string())
                .unwrap_or_default();
        let mail_changed = with_email
            && mail
                != before
                    .as_ref()
                    .map(|a| text(a, "ownerEmail").to_string())
                    .unwrap_or_default();
        self.state.lines.remove(&id);
        let request = routes::rename_account(
            &id,
            &next,
            if !with_email {
                routes::Email::Absent
            } else if mail.is_empty() {
                routes::Email::Clear
            } else {
                routes::Email::Set(&mail)
            },
        );
        let call = self.call(
            request,
            Pending::Rename {
                id,
                next,
                with_email,
                mail,
                renamed,
                mail_changed,
            },
        );
        vec![Effect::Changed, call]
    }

    #[allow(clippy::too_many_arguments)]
    fn on_rename(
        &mut self,
        id: String,
        next: String,
        with_email: bool,
        mail: String,
        renamed: bool,
        mail_changed: bool,
        result: Result<(u16, Value), ErrAnswer>,
    ) -> Vec<Effect> {
        let mut fx = Vec::new();
        match result {
            Ok((_, payload)) => {
                self.state.lines.remove(&id);
                let saved = payload.get("account").cloned().unwrap_or_else(|| json!({}));
                let owner = if !with_email {
                    None
                } else if saved.get("ownerEmail").is_some() {
                    Some(text(&saved, "ownerEmail").to_string())
                } else {
                    Some(mail.clone())
                };
                fx.extend(self.name_saved(&id, &next, owner.as_deref()));
                fx.push(if !renamed && mail_changed {
                    if !mail.is_empty() {
                        self.ok(
                            format!("Email saved for {next}"),
                            format!("{mail} shows under the name."),
                        )
                    } else {
                        self.ok(
                            format!("Email removed from {next}"),
                            "Only the name shows now.".into(),
                        )
                    }
                } else if mail_changed {
                    if !mail.is_empty() {
                        self.ok(
                            format!("Renamed to {next}"),
                            format!("{mail} shows under the name."),
                        )
                    } else {
                        self.ok(
                            format!("Renamed to {next}"),
                            "The email under it was removed.".into(),
                        )
                    }
                } else {
                    self.ok(
                        format!("Renamed to {next}"),
                        "It shows under that name everywhere.".into(),
                    )
                });
                fx.extend(self.reload());
            }
            Err(error) => {
                if error.code() == "unknown_account" {
                    self.state.lines.remove(&id);
                    fx.push(
                        self.info(
                            "Account not found".into(),
                            "It may have been removed in another browser. The list is refreshed."
                                .to_string(),
                        ),
                    );
                    fx.extend(self.reload());
                } else {
                    let provider = self.provider_of(&id);
                    let refusal = self.words(
                        &error,
                        RefusalCtx {
                            provider: &provider,
                            ..Default::default()
                        },
                    );
                    self.line(
                        &id,
                        json!({ "kind": "rename", "title": refusal.title, "body": refusal.body }),
                    );
                }
            }
        }
        fx.push(Effect::Changed);
        fx
    }

    // ------------------------------------------------------------------ the action seam
    /// One action, by kind and value; `true` when it was this controller's (the frame tries its own list next).
    pub fn handle(&mut self, action: &str, value: &str) -> Vec<Effect> {
        let v = value.to_string();
        match action {
            "accounts-show" => {
                let (p, mode) = split2(&v, ':');
                if mode == "show" || mode == "hide" {
                    self.set_shown(&p, mode == "show")
                } else {
                    Vec::new()
                }
            }
            "accounts-tray" => {
                let (p, mode) = split2(&v, ':');
                if mode == "show" || mode == "hide" {
                    self.set_tray_shown(&p, mode == "show")
                } else {
                    Vec::new()
                }
            }
            "account-show" => {
                let (id, mode) = split2(&v, '|');
                if mode == "show" || mode == "hide" {
                    self.set_account_shown(&id, mode == "show")
                } else {
                    Vec::new()
                }
            }
            "account-tray" => {
                let (id, mode) = split2(&v, '|');
                if mode == "show" || mode == "hide" {
                    self.set_account_tray_shown(&id, mode == "show")
                } else {
                    Vec::new()
                }
            }
            "account-rename" => self.rename_account(&v),
            "add" => self.begin(&v),
            "add-key" => {
                if KEY_PROVIDERS.contains(&v.as_str()) {
                    self.add_key(&v)
                } else {
                    Vec::new()
                }
            }
            "replace-key" => {
                let provider = self.provider_of(&v);
                if KEY_PROVIDERS.contains(&provider.as_str()) {
                    self.set_flow(
                        &provider,
                        json!({ "type": "key-replace", "step": "key", "accountId": v }),
                    )
                } else {
                    Vec::new()
                }
            }
            "paste-session" => self.open_paste_session(&v),
            "remove-wallet" => self.remove_wallet(&v),
            "web-session-region" => self.set_web_session_region(&v),
            "web-session-pick" => self.pick_web_session_choice(&v),
            "signin-again" | "signin" => self.sign_in_again(&v, None),
            "session-signin" => self.session_sign_in(&v),
            "recheck" => self.recheck(&v, false),
            "flow-submit" => {
                let mut parts = v.split('\n');
                let provider = parts.next().unwrap_or("").to_string();
                let input = parts.next().unwrap_or("").to_string();
                let extra = parts.next().unwrap_or("").to_string();
                self.submit(&provider, &input, &extra)
            }
            "flow-cancel" => self.cancel_flow(&v),
            "flow-done" => {
                let mut fx = self.close_flow(&v);
                fx.extend(self.reload());
                fx
            }
            "flow-retry" => self.retry(&v),
            "flow-copy" => self.copy_code(&v),
            "flow-open-url" => {
                let url = self
                    .state
                    .flows
                    .get(&v)
                    .and_then(|flow| flow.get("job"))
                    .and_then(|job| job.get("verification"))
                    .map(|verification| text(verification, "url").to_string())
                    .unwrap_or_default();
                if url.starts_with("https://") {
                    vec![Effect::Open(url)]
                } else {
                    Vec::new()
                }
            }
            "flow-open-app" => {
                let (provider, platform) = split2(&v, ':');
                self.open_app(&provider, &platform)
            }
            "flow-recheck" => {
                let id = self
                    .state
                    .flows
                    .get(&v)
                    .map(|flow| text(flow, "accountId").to_string())
                    .unwrap_or_default();
                if id.is_empty() {
                    Vec::new()
                } else {
                    self.recheck(&id, true)
                }
            }
            "claude-host" => {
                let host = split2(&v, ':').1;
                self.create_claude(&host)
            }
            "claude-open" => self.open_claude_again(),
            "remove" => self.ask_remove(&v),
            "refuse" => {
                let (id, code) = split2(&v, '\n');
                if !id.is_empty() && !code.is_empty() {
                    self.line(&id, json!({ "kind": "refused", "code": code }));
                    vec![Effect::Changed]
                } else {
                    Vec::new()
                }
            }
            "line-cancel" => {
                self.state.lines.remove(&v);
                self.state.lines.remove(&format!("trash:{v}"));
                vec![Effect::Changed]
            }
            "remove-commit" => self.commit_remove(&v),
            "restore" => self.ask_restore(&v),
            "restore-commit" => self.commit_restore(&v),
            "purge" => self.ask_purge(&v),
            "others-out" => self.sign_out_others(),
            "network-off" => self.set_network(false),
            "network-on" => self.set_network(true),
            "session-lifetime" => self.set_lifetime(&v),
            "time-zone" => self.set_time_zone(&v),
            "cleanup-auto" => self.toggle_cleanup_auto(&v),
            "cleanup-now" => self.cleanup_now(),
            "logsource-add" => self.add_log_source(&v),
            "logsource-remove" => self.remove_log_source(&v),
            "pw-toggle" => self.toggle_password(),
            "pw-typing" => self.typing_password(&v),
            "pw-submit" => self.change_password(&v),
            "device-revoke" => self.revoke_device(&v),
            "devices-revoke-all" => self.revoke_all(),
            _ => Vec::new(),
        }
    }

    // ------------------------------------------------------------------ small state helpers
    fn line(&mut self, id: &str, line: Value) {
        self.state.lines.insert(id.to_string(), line);
    }

    fn ok(&self, title: String, body: String) -> Effect {
        Effect::Toast {
            kind: "ok",
            title,
            body,
            ms: 6400,
        }
    }

    fn info(&self, title: String, body: impl Into<String>) -> Effect {
        Effect::Toast {
            kind: "info",
            title,
            body: body.into(),
            ms: 6400,
        }
    }

    fn set_signin_busy(&mut self, busy: &str) {
        if let Some(object) = self.state.signin.as_object_mut() {
            object.insert("busy".into(), Value::String(busy.to_string()));
        }
    }
}

/// A failed answer: the status and the object the server refused with, or no answer at all.
#[derive(Clone, Debug, PartialEq)]
pub struct ErrAnswer {
    pub status: u16,
    pub payload: Value,
    pub network: bool,
}

impl ErrAnswer {
    /// The code the answer carries (`payload.code`).
    pub fn code(&self) -> String {
        text(&self.payload, "code").to_string()
    }

    /// The page's own words for it.
    pub fn words(&self, ctx: RefusalCtx<'_>) -> refusals::Refusal {
        if self.network {
            refusals::error_text(Failure::unreachable(), ctx)
        } else {
            refusals::error_text(Failure::answered(self.status as f64, &self.payload), ctx)
        }
    }
}

/// A JSON string, or `""`.
pub(crate) fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// A JSON array of strings, or nothing.
fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// `"a:b:c"` split once at the first `:`: `("a", "b:c")`; no separator: the whole string and `""`.
fn split2(value: &str, separator: char) -> (String, String) {
    match value.split_once(separator) {
        Some((head, rest)) => (head.to_string(), rest.to_string()),
        None => (value.to_string(), String::new()),
    }
}

/// An account id the server accepts in a visibility list (`account-visibility.ts`):
/// `^(?:[a-z0-9][a-z0-9-]{0,31}(?::[A-Za-z0-9@._+-]{1,128}){1,2}|plan-opencode-go-console-(?:mac|web)-[a-f0-9]{12})$`.
pub fn account_id_ok(id: &str) -> bool {
    if let Some(rest) = id.strip_prefix("plan-opencode-go-console-") {
        let named = rest
            .strip_prefix("mac-")
            .or_else(|| rest.strip_prefix("web-"));
        return named.is_some_and(|hex| {
            hex.len() == 12
                && hex
                    .chars()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        });
    }
    let mut parts = id.split(':');
    let Some(head) = parts.next() else {
        return false;
    };
    let bytes = head.as_bytes();
    if bytes.is_empty() || bytes.len() > 32 {
        return false;
    }
    if !(bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit()) {
        return false;
    }
    if !bytes[1..]
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
    {
        return false;
    }
    let mut segments = 0;
    for part in parts {
        segments += 1;
        if part.is_empty() || part.len() > 128 {
            return false;
        }
        if !part
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "@._+-".contains(c))
        {
            return false;
        }
    }
    (1..=2).contains(&segments)
}

/// Two words as one line: the title, then the body after a full stop (`errorText`'s two halves).
pub(crate) fn join_words(title: &str, body: &str) -> String {
    match (title.is_empty(), body.is_empty()) {
        (true, _) => body.to_string(),
        (false, true) => title.to_string(),
        (false, false) => format!("{title}. {body}"),
    }
}

/// A JSON field path (`^[A-Za-z][A-Za-z0-9_]*(?:\.[A-Za-z][A-Za-z0-9_]*)*$`).
pub fn field_path_ok(value: &str) -> bool {
    value.split('.').all(|segment| {
        let bytes = segment.as_bytes();
        !bytes.is_empty()
            && bytes[0].is_ascii_alphabetic()
            && bytes[1..]
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
    })
}

#[cfg(test)]
mod tests;
