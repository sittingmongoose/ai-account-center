//! The Dashboard sign-in block and the Settings cards (`public/accounts-controller.mjs`): the session, the paired
//! trays, the trusted local network, the session lifetime, the display time zone, the history cleanup, the extra
//! usage-log locations, the password change and the two revocations. Every save sends only the field it changed
//! (`patchPreferences`), and the page follows the answer without a reload.

use super::super::checks;
use super::super::refusals::Ctx;
use super::super::routes;
use super::super::view;
use super::{
    Controller, Effect, ErrAnswer, Pending, blank_password, password_changed_toast,
    revoke_all_toast, text,
};
use serde_json::{Map, Value, json};

/// The session lifetimes Settings offers, in days (`LIFETIME_DAYS`).
pub const LIFETIME_DAYS: &[i64] = &[1, 7, 30, 90, 365];

/// `1 day`, `7 days`, `1 year` (`LIFETIME_WORD`).
pub fn lifetime_word(days: i64) -> String {
    match days {
        1 => "1 day".into(),
        365 => "1 year".into(),
        days => format!("{days} days"),
    }
}

/// The fields a generic JSONL source's mapping may name, in the page's order (`LOG_SOURCE_MAPPING_KEYS`).
pub const LOG_SOURCE_MAPPING_KEYS: &[&str] =
    &["timestamp", "model", "inputTokens", "outputTokens", "cost"];

/// Why an extra usage-log location is not addable ('' when it is) (`logSourceProblem`). Mirrors the server's
/// `isUsageLogSource`, so the form refuses what `PUT /api/accounts/preferences` would refuse.
pub fn log_source_problem(
    tool: &str,
    host: &str,
    location: &str,
    mapping: Option<&Value>,
) -> String {
    let hosts = view::hosts_for_tool(tool);
    if hosts.is_empty() {
        return "Pick a tool for the extra location.".into();
    }
    if !hosts.iter().any(|id| id == host) {
        let labels: Vec<String> = hosts
            .iter()
            .map(|id| crate::words::platform_label(id))
            .collect();
        let names = if labels.len() < 2 {
            labels.join("")
        } else {
            format!(
                "{} and {}",
                labels[..labels.len() - 1].join(", "),
                labels[labels.len() - 1]
            )
        };
        return format!(
            "{} usage is only scanned on {names}.",
            view::log_source_tool_label(tool)
        );
    }
    let hint = view::log_source_hint(tool);
    if location.is_empty() || location.len() > 1024 || location.contains('\0') {
        return format!("Enter the absolute path to {hint}.");
    }
    // the Mac and the Linux boxes take an absolute path; a Windows box takes C:\ too
    let absolute = location.starts_with('/') || (host == "windows" && windows_absolute(location));
    if !absolute || location.contains("..") {
        return format!("Enter the absolute path to {hint}, with no \"..\".");
    }
    if tool == "jsonl" {
        let Some(mapping) = mapping else {
            return "A generic JSONL source needs its row field mapping: timestamp and model at least.".into();
        };
        if !mapping.is_object() {
            return "A generic JSONL source needs its row field mapping: timestamp and model at least.".into();
        }
        for (key, value) in mapping
            .as_object()
            .map(|m| m.iter().collect::<Vec<_>>())
            .unwrap_or_default()
        {
            if !LOG_SOURCE_MAPPING_KEYS.contains(&key.as_str()) {
                return format!("The mapping has no \"{key}\" field.");
            }
            match value.as_str() {
                Some(path) if super::field_path_ok(path) => {}
                _ => {
                    return format!(
                        "The \"{key}\" mapping is not a dot path (like usage.input_tokens)."
                    );
                }
            }
        }
        if !mapping
            .get("timestamp")
            .map(Value::is_string)
            .unwrap_or(false)
        {
            return "The mapping needs a timestamp field.".into();
        }
        if !mapping.get("model").map(Value::is_string).unwrap_or(false) {
            return "The mapping needs a model field.".into();
        }
    } else if mapping.is_some() {
        return "Only generic JSONL sources take a field mapping.".into();
    }
    String::new()
}

/// `C:\` or `C:/` (`/^[A-Za-z]:[\\/]/`).
fn windows_absolute(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
}

/// The field mapping a submitted `logsource-add` value names (`"tool\nhost\npath\nmapping"`), or `Err(sentence)`.
fn mapping_of(rest: &[String], tool: &str) -> Result<Option<Value>, String> {
    if rest.len() == 5 && tool == "jsonl" {
        let mut mapping = Map::new();
        for (at, key) in LOG_SOURCE_MAPPING_KEYS.iter().enumerate() {
            if at < 2 || !rest[at].is_empty() {
                mapping.insert((*key).into(), Value::String(rest[at].clone()));
            }
        }
        return Ok(Some(Value::Object(mapping)));
    }
    let json = rest.join("\n");
    if json.is_empty() {
        return Ok(None);
    }
    match serde_json::from_str::<Value>(&json) {
        Ok(value) if value.is_object() => Ok(Some(value)),
        _ => Err("The field mapping is not valid JSON.".into()),
    }
}

/// Two mappings say the same thing (`sameMapping`): each of the five fields, `undefined` equal to `null` absent.
fn same_mapping(a: Option<&Value>, b: Option<&Value>) -> bool {
    let field = |value: Option<&Value>, key: &str| -> Option<String> {
        value
            .and_then(|mapping| mapping.get(key))
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    LOG_SOURCE_MAPPING_KEYS
        .iter()
        .all(|key| field(a, key) == field(b, key))
}

impl Controller {
    // ------------------------------------------------------------------ the Dashboard sign-in block
    pub(super) fn on_section(
        &mut self,
        which: &str,
        result: Result<(u16, Value), ErrAnswer>,
    ) -> Vec<Effect> {
        match which {
            "session" => {
                let value = result.map(|(_, payload)| payload).unwrap_or(Value::Null);
                self.signin_set("session", value);
            }
            "devices" => match result {
                Ok((_, payload)) => {
                    let devices = payload.get("devices").cloned();
                    match devices {
                        Some(devices) if devices.is_array() => {
                            self.signin_set("devices", devices);
                            self.signin_set("devicesError", Value::Bool(false));
                        }
                        _ => {
                            self.signin_set("devices", Value::Null);
                            self.signin_set("devicesError", Value::Bool(true));
                        }
                    }
                }
                Err(_) => {
                    self.signin_set("devices", Value::Null);
                    self.signin_set("devicesError", Value::Bool(true));
                }
            },
            "network" => {
                let value = result.map(|(_, payload)| payload).unwrap_or(Value::Null);
                self.signin_set("network", value);
            }
            _ => {}
        }
        vec![Effect::Changed]
    }

    fn signin_set(&mut self, key: &str, value: Value) {
        if let Some(object) = self.state.signin.as_object_mut() {
            object.insert(key.to_string(), value);
        }
    }

    fn signin_get(&self, key: &str) -> Value {
        self.state.signin.get(key).cloned().unwrap_or(Value::Null)
    }

    pub(super) fn sign_out_others(&mut self) -> Vec<Effect> {
        self.set_signin_busy("others");
        vec![
            Effect::Changed,
            self.call(routes::revoke_others(), Pending::Others),
        ]
    }

    pub(super) fn on_others(&mut self, result: Result<(u16, Value), ErrAnswer>) -> Vec<Effect> {
        let mut fx = Vec::new();
        match result {
            Ok((_, payload)) => {
                let n = payload
                    .get("signedOutBrowsers")
                    .and_then(Value::as_u64)
                    .map(|n| n as i64)
                    .unwrap_or(0);
                let title = if n > 0 {
                    format!(
                        "Signed out {n} other browser{}",
                        if n == 1 { "" } else { "s" }
                    )
                } else {
                    "No other browser was signed in".to_string()
                };
                fx.push(self.ok(
                    title,
                    "This browser and the paired trays stay signed in.".to_string(),
                ));
            }
            Err(error) => {
                let (toast, _) = self.fail(&error, Ctx::default(), "err");
                fx.push(toast);
            }
        }
        self.set_signin_busy("");
        fx.extend(self.load_signin());
        fx
    }

    pub(super) fn set_network(&mut self, on: bool) -> Vec<Effect> {
        self.set_signin_busy("network");
        vec![
            Effect::Changed,
            self.call(routes::set_network(on), Pending::NetworkSet { on }),
        ]
    }

    pub(super) fn on_network_set(
        &mut self,
        on: bool,
        result: Result<(u16, Value), ErrAnswer>,
    ) -> Vec<Effect> {
        let mut fx = Vec::new();
        match result {
            Ok((_, payload)) => {
                let network = if payload.is_object() {
                    payload
                } else {
                    self.signin_get("network")
                };
                self.signin_set("network", network.clone());
                fx.push(Effect::NetworkChanged(network));
                fx.push(self.info(
                    if on {
                        "Local network trusted".into()
                    } else {
                        "Local network trust turned off".into()
                    },
                    if on {
                        "Passwords, keys and sign-in codes may now cross your home network without encryption."
                    } else {
                        "Password changes, keys, sign-in codes and tray pairing now work only on the dashboard computer itself."
                    },
                ));
            }
            Err(error) => {
                let (toast, _) = self.fail(&error, Ctx::default(), "err");
                fx.push(toast);
            }
        }
        self.set_signin_busy("");
        fx.extend(self.load_signin());
        fx
    }

    /// The frame's `networkChanged` came back (`networked`).
    pub(super) fn networked(&mut self) -> Vec<Effect> {
        Vec::new()
    }

    pub(super) fn set_lifetime(&mut self, value: &str) -> Vec<Effect> {
        let Ok(days) = value.parse::<i64>() else {
            return Vec::new();
        };
        if !LIFETIME_DAYS.contains(&days) {
            return Vec::new();
        }
        let session = self.signin_get("session");
        if session.get("sessionLifetimeDays").and_then(Value::as_i64) == Some(days) {
            return Vec::new();
        }
        self.set_signin_busy("lifetime");
        vec![
            Effect::Changed,
            self.call(routes::session_lifetime(days), Pending::Lifetime { days }),
        ]
    }

    pub(super) fn on_lifetime(
        &mut self,
        days: i64,
        result: Result<(u16, Value), ErrAnswer>,
    ) -> Vec<Effect> {
        let mut fx = Vec::new();
        match result {
            Ok((_, payload)) => {
                let mut session = self.signin_get("session");
                if session.is_object() {
                    let hours = payload
                        .get("hours")
                        .and_then(Value::as_i64)
                        .unwrap_or(days * 24);
                    let kept = payload.get("days").and_then(Value::as_i64).unwrap_or(days);
                    session["sessionTimeoutHours"] = json!(hours);
                    session["sessionLifetimeDays"] = json!(kept);
                    self.signin_set("session", session);
                }
                fx.push(self.info(
                    format!("Sessions now last {}", lifetime_word(days)),
                    "Browsers already signed in keep their own session; the new lifetime applies from the next sign-in."
                        .to_string(),
                ));
            }
            Err(error) => {
                let (toast, _) = self.fail(&error, Ctx::default(), "err");
                fx.push(toast);
            }
        }
        self.set_signin_busy("");
        fx.push(Effect::Changed);
        fx
    }

    // ------------------------------------------------------------------ the Settings saves
    /// Save only the changed preference fields; the page follows the answer without a reload (`savePrefs`).
    fn save_prefs(&mut self, next: Value, note: &str) -> Vec<Effect> {
        self.prefs_set("busy", Value::String(note.to_string()));
        vec![
            Effect::Changed,
            self.call(
                routes::patch_preferences(next),
                Pending::SavePrefs {
                    note: note.to_string(),
                    then: None,
                },
            ),
        ]
    }

    fn prefs_set(&mut self, key: &str, value: Value) {
        if let Some(object) = self.state.prefs.as_object_mut() {
            object.insert(key.to_string(), value);
        }
    }

    fn prefs_get(&self, key: &str) -> Value {
        self.state.prefs.get(key).cloned().unwrap_or(Value::Null)
    }

    pub(super) fn on_save_prefs(
        &mut self,
        _note: String,
        then: Option<Box<super::AfterSave>>,
        result: Result<(u16, Value), ErrAnswer>,
    ) -> Vec<Effect> {
        let mut fx = Vec::new();
        match result {
            Ok((_, payload)) => {
                let data = if payload.is_object() {
                    payload
                } else {
                    self.prefs_get("data")
                };
                self.prefs_set("data", data.clone());
                if let Some(zone) = data.get("timeZone").and_then(Value::as_str)
                    && !zone.is_empty()
                {
                    self.clock.zone = zone.to_string();
                    fx.push(Effect::SetZone(zone.to_string()));
                }
                if let Some(then) = then {
                    match *then {
                        super::AfterSave::LogSourceAdded => {
                            let nonce = self.prefs_get("logSourcesNonce").as_u64().unwrap_or(0);
                            self.prefs_set("logSourcesNonce", json!(nonce + 1));
                        }
                    }
                }
            }
            Err(error) => {
                let (toast, _) = self.fail(&error, Ctx::default(), "err");
                fx.push(toast);
            }
        }
        self.prefs_set("busy", Value::String(String::new()));
        fx.push(Effect::Changed);
        fx
    }

    pub(super) fn set_time_zone(&mut self, zone: &str) -> Vec<Effect> {
        let value = zone.trim().to_string();
        if value.is_empty() || value.len() > 64 {
            return Vec::new();
        }
        let data = self.prefs_get("data");
        if data.get("timeZone").and_then(Value::as_str) == Some(&value) {
            return Vec::new();
        }
        self.save_prefs(json!({ "timeZone": value }), "timezone")
    }

    pub(super) fn toggle_cleanup_auto(&mut self, value: &str) -> Vec<Effect> {
        let data = self.prefs_get("data");
        let busy = self.prefs_get("busy");
        if !data.is_object()
            || busy.as_str().map(|busy| !busy.is_empty()) == Some(true)
            || !["true", "false"].contains(&value)
        {
            return Vec::new();
        }
        self.save_prefs(
            json!({ "snapshotCleanup": { "auto": value == "true" } }),
            "cleanup-auto",
        )
    }

    pub(super) fn cleanup_now(&mut self) -> Vec<Effect> {
        let data = self.prefs_get("data");
        let cleanup_busy = self.prefs_get("cleanupBusy").as_bool() == Some(true);
        let busy = self.prefs_get("busy");
        if !data.is_object()
            || cleanup_busy
            || busy.as_str().map(|busy| !busy.is_empty()) == Some(true)
        {
            return Vec::new();
        }
        self.prefs_set("cleanupBusy", Value::Bool(true));
        self.prefs_set("cleanupNote", Value::String(String::new()));
        vec![
            Effect::Changed,
            self.call(routes::cleanup_snapshots(), Pending::Cleanup),
        ]
    }

    pub(super) fn on_cleanup(&mut self, result: Result<(u16, Value), ErrAnswer>) -> Vec<Effect> {
        let mut fx = Vec::new();
        match result {
            Ok((_, payload)) => {
                let count =
                    |key: &str| -> i64 { payload.get(key).and_then(Value::as_i64).unwrap_or(0) };
                let (deleted, skipped, failed) =
                    (count("deleted"), count("skipped"), count("failed"));
                let note = if deleted == 0 && failed == 0 {
                    "Nothing to clean: every profile already keeps only its newest snapshots."
                        .to_string()
                } else {
                    let mut note = format!(
                        "Deleted {}",
                        super::plural(deleted, "older snapshot", "older snapshots")
                    );
                    if skipped > 0 {
                        note.push_str(&format!(
                            ", skipped {} that {} not AAC snapshots",
                            super::plural(skipped, "folder", "folders"),
                            if skipped == 1 { "was" } else { "were" }
                        ));
                    }
                    if failed > 0 {
                        note.push_str(&format!(
                            ", {} unreachable",
                            super::plural(failed, "target", "targets")
                        ));
                    }
                    note.push('.');
                    note
                };
                self.prefs_set("cleanupNote", Value::String(note));
            }
            Err(error) => {
                let (toast, _) = self.fail(&error, Ctx::default(), "err");
                fx.push(toast);
            }
        }
        self.prefs_set("cleanupBusy", Value::Bool(false));
        fx.push(Effect::Changed);
        fx
    }

    // ------------------------------------------------------------------ the usage-log locations
    /// `"tool\nhost\npath\nmapping-json?"`; the Settings select sends the host's label, an id works too
    /// (`addLogSource`).
    pub(super) fn add_log_source(&mut self, value: &str) -> Vec<Effect> {
        let data = self.prefs_get("data");
        let busy = self.prefs_get("busy");
        if !data.is_object() || busy.as_str().map(|busy| !busy.is_empty()) == Some(true) {
            return Vec::new();
        }
        let parts: Vec<String> = value.split('\n').map(str::to_string).collect();
        let tool = parts.first().cloned().unwrap_or_default();
        let host_choice = parts.get(1).cloned().unwrap_or_default();
        let location = parts.get(2).cloned().unwrap_or_default();
        let rest: Vec<String> = parts.iter().skip(3).cloned().collect();
        let host = {
            let named = view::log_source_host_id(&tool, &host_choice);
            if named.is_empty() {
                host_choice.clone()
            } else {
                named
            }
        };
        let mapping = match mapping_of(&rest, &tool) {
            Ok(mapping) => mapping,
            Err(sentence) => {
                self.prefs_set("logSourcesError", Value::String(sentence));
                return vec![Effect::Changed];
            }
        };
        let problem = log_source_problem(&tool, &host, &location, mapping.as_ref());
        if !problem.is_empty() {
            self.prefs_set("logSourcesError", Value::String(problem));
            return vec![Effect::Changed];
        }
        let saved = data
            .get("usageLogSources")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if saved.iter().any(|entry| {
            text(entry, "tool") == tool
                && text(entry, "host") == host
                && text(entry, "path") == location
                && same_mapping(entry.get("fieldMapping"), mapping.as_ref())
        }) {
            self.prefs_set(
                "logSourcesError",
                Value::String("This location is already listed.".into()),
            );
            return vec![Effect::Changed];
        }
        let id = loop {
            let id = format!("log-{}", random_suffix());
            if !saved.iter().any(|entry| text(entry, "id") == id) {
                break id;
            }
        };
        self.prefs_set("logSourcesError", Value::String(String::new()));
        let source = match mapping {
            Some(mapping) => {
                json!({ "id": id, "tool": tool, "host": host, "path": location, "fieldMapping": mapping })
            }
            None => json!({ "id": id, "tool": tool, "host": host, "path": location }),
        };
        let mut fx = self.save_prefs_with(
            json!({ "addUsageLogSource": source }),
            "logsources",
            Some(super::AfterSave::LogSourceAdded),
        );
        fx.insert(0, Effect::Changed);
        fx
    }

    fn save_prefs_with(
        &mut self,
        next: Value,
        note: &str,
        then: Option<super::AfterSave>,
    ) -> Vec<Effect> {
        self.prefs_set("busy", Value::String(note.to_string()));
        vec![self.call(
            routes::patch_preferences(next),
            Pending::SavePrefs {
                note: note.to_string(),
                then: then.map(Box::new),
            },
        )]
    }

    pub(super) fn remove_log_source(&mut self, id: &str) -> Vec<Effect> {
        let data = self.prefs_get("data");
        let busy = self.prefs_get("busy");
        if !data.is_object() || busy.as_str().map(|busy| !busy.is_empty()) == Some(true) {
            return Vec::new();
        }
        self.prefs_set("logSourcesError", Value::String(String::new()));
        self.save_prefs(json!({ "removeUsageLogSource": id }), "logsources")
    }

    // ------------------------------------------------------------------ the password
    fn password_form(&self) -> Value {
        self.state.signin.get("pw").cloned().unwrap_or(Value::Null)
    }

    fn set_password_form(&mut self, value: Value) {
        self.signin_set("pw", value);
    }

    pub(super) fn toggle_password(&mut self) -> Vec<Effect> {
        let pw = self.password_form();
        if pw.get("busy").and_then(Value::as_bool) == Some(true) {
            return Vec::new();
        }
        let open = pw.get("open").and_then(Value::as_bool) != Some(true);
        let nonce = pw.get("nonce").and_then(Value::as_i64).unwrap_or(0);
        let mut next = blank_password();
        next["open"] = Value::Bool(open);
        next["nonce"] = json!(nonce);
        self.set_password_form(next);
        vec![Effect::Strength(strength_view("", false)), Effect::Changed]
    }

    pub(super) fn typing_password(&mut self, value: &str) -> Vec<Effect> {
        let mut parts = value.split('\n');
        let next = parts.next().unwrap_or("");
        let confirm = parts.next().unwrap_or("");
        vec![Effect::Strength(strength_view(
            next,
            !confirm.is_empty() && confirm == next,
        ))]
    }

    pub(super) fn change_password(&mut self, value: &str) -> Vec<Effect> {
        let pw = self.password_form();
        if pw.get("busy").and_then(Value::as_bool) == Some(true)
            || pw.get("open").and_then(Value::as_bool) != Some(true)
        {
            return Vec::new();
        }
        let parts: Vec<&str> = value.split('\n').collect();
        let current = parts.first().copied().unwrap_or("");
        let next = parts.get(1).copied().unwrap_or("");
        let confirm = parts.get(2).copied().unwrap_or("");
        let others = parts.get(3).copied().unwrap_or("1") != "0";
        if let Some((field, sentence)) = checks::password_problem(current, next, confirm) {
            let nonce = pw.get("nonce").and_then(Value::as_i64).unwrap_or(0);
            let mut form = pw.clone();
            form["field"] = Value::String(field.to_string());
            form["error"] = Value::String(sentence);
            form["nonce"] = json!(nonce + 1);
            self.set_password_form(form);
            return vec![Effect::Changed];
        }
        let mut form = pw.clone();
        form["busy"] = Value::Bool(true);
        form["field"] = Value::String(String::new());
        form["error"] = Value::String(String::new());
        self.set_password_form(form);
        vec![
            Effect::Changed,
            self.call(routes::password(current, next, others), Pending::Password),
        ]
    }

    pub(super) fn on_password(&mut self, result: Result<(u16, Value), ErrAnswer>) -> Vec<Effect> {
        let mut fx = Vec::new();
        let mut form = self.password_form();
        match result {
            Ok((_, payload)) => {
                form["busy"] = Value::Bool(false);
                form["done"] = Value::Bool(true);
                self.set_password_form(form);
                let devices = self
                    .signin_get("devices")
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                let (title, body) = password_changed_toast(&payload, &devices);
                fx.push(Effect::Toast {
                    kind: "ok",
                    title,
                    body,
                    ms: 7000,
                });
                fx.push(Effect::Changed);
                fx.push(Effect::Later {
                    kind: "pw-reset",
                    ms: 1300,
                });
            }
            Err(error) => {
                let code = error.code();
                let field = match code.as_str() {
                    "wrong_password" | "rate_limited" => "cur",
                    "weak_password" | "same_password" => "new",
                    _ => "form",
                };
                let refusal = error.words(Ctx::default());
                let mut sentence = refusal.title;
                if !refusal.body.is_empty() {
                    sentence.push_str(". ");
                    sentence.push_str(&refusal.body);
                }
                while sentence.contains("..") {
                    sentence = sentence.replace("..", ".");
                }
                let nonce = form.get("nonce").and_then(Value::as_i64).unwrap_or(0);
                form["busy"] = Value::Bool(false);
                form["field"] = Value::String(field.to_string());
                form["error"] = Value::String(sentence);
                form["nonce"] = json!(nonce + 1);
                self.set_password_form(form);
                let _ = code;
                fx.push(Effect::Changed);
            }
        }
        fx
    }

    /// The password form's 1.3 seconds are over (`Later { kind: "pw-reset" }`): blank, and read the block again.
    pub(super) fn password_reset(&mut self) -> Vec<Effect> {
        let nonce = self
            .password_form()
            .get("nonce")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let mut next = blank_password();
        next["nonce"] = json!(nonce);
        self.set_password_form(next);
        let mut fx = vec![Effect::Strength(strength_view("", false)), Effect::Changed];
        fx.extend(self.load_signin());
        fx
    }

    // ------------------------------------------------------------------ the paired trays
    pub(super) fn revoke_device(&mut self, id: &str) -> Vec<Effect> {
        let device = self
            .signin_get("devices")
            .as_array()
            .and_then(|devices| {
                devices
                    .iter()
                    .find(|device| text(device, "id") == id)
                    .map(|device| text(device, "name").to_string())
            })
            .unwrap_or_default();
        self.set_signin_busy(&format!("revoke:{id}"));
        let _ = device;
        vec![
            Effect::Changed,
            self.call(
                routes::revoke_device(id),
                Pending::Revoke { id: id.to_string() },
            ),
        ]
    }

    pub(super) fn on_revoke(
        &mut self,
        id: String,
        result: Result<(u16, Value), ErrAnswer>,
    ) -> Vec<Effect> {
        let mut fx = Vec::new();
        match result {
            Ok(_) => {
                let device = self
                    .signin_get("devices")
                    .as_array()
                    .and_then(|devices| {
                        devices
                            .iter()
                            .find(|device| text(device, "id") == id)
                            .map(|device| text(device, "name").to_string())
                    })
                    .unwrap_or_default();
                let who = if device.is_empty() {
                    "The tray".to_string()
                } else {
                    device
                };
                fx.push(self.ok(
                    format!("{who} signed out"),
                    "It shows its pairing screen until someone signs in on it again.".to_string(),
                ));
            }
            Err(error) => {
                let (toast, _) = self.fail(&error, Ctx::default(), "err");
                fx.push(toast);
            }
        }
        self.set_signin_busy("");
        fx.extend(self.load_signin());
        fx
    }

    pub(super) fn revoke_all(&mut self) -> Vec<Effect> {
        self.set_signin_busy("all");
        vec![
            Effect::Changed,
            self.call(routes::revoke_all(), Pending::RevokeAll),
        ]
    }

    pub(super) fn on_revoke_all(&mut self, result: Result<(u16, Value), ErrAnswer>) -> Vec<Effect> {
        let mut fx = Vec::new();
        match result {
            Ok((_, payload)) => {
                let (title, body) = revoke_all_toast(&payload);
                fx.push(Effect::Toast {
                    kind: "ok",
                    title,
                    body,
                    ms: 7000,
                });
            }
            Err(error) => {
                let (toast, _) = self.fail(&error, Ctx::default(), "err");
                fx.push(toast);
            }
        }
        self.set_signin_busy("");
        fx.extend(self.load_signin());
        fx
    }
}

/// `session/words.rs` `strength(password)` plus the confirm's match: the hint under the field.
pub fn strength_view(password: &str, matches: bool) -> Value {
    let mut view = checks::strength(password);
    view["matches"] = Value::Bool(matches);
    view
}

/// The six characters a new log source's id takes (`Math.random().toString(36)`): the caller's clock and a counter,
/// so a test's ids are deterministic and unique.
fn random_suffix() -> String {
    use std::cell::Cell;
    thread_local! {
        static COUNT: Cell<u64> = const { Cell::new(0) };
    }
    const ALPHABET: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut value = COUNT.with(|count| {
        let next = count.get() + 1;
        count.set(next);
        next
    });
    let mut out = String::new();
    for _ in 0..8 {
        out.push(ALPHABET[(value % 36) as usize] as char);
        value /= 36;
    }
    out
}
