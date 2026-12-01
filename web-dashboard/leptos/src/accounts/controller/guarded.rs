//! Remove, restore and the trash (`public/accounts-controller.mjs`): each one is two calls and one confirmation, as
//! the page had it — ask (the server's one-use token), then commit (the token, plus the typed word a default Claude
//! profile or a permanent delete asks for). A refusal the server names opens a line under the row, never a toast, and
//! the line keeps its words when the answer arrives. The server's own guards and the typed confirmations are the
//! same ones; nothing here can skip a confirmation because the token only comes from the ask.

use super::super::refusals::Ctx;
use super::super::routes;
use super::{Controller, Effect, ErrAnswer, Pending, is_refusal, text};
use serde_json::{Value, json};

impl Controller {
    /// The day word of an instant, in the display zone (`dayFmt`).
    pub(super) fn day_word(&self, iso: &str) -> Option<String> {
        let ms = (self.clock.parse)(iso)?;
        Some((self.clock.format)(
            ms,
            super::super::view::DAY,
            &self.clock.zone,
        ))
    }

    // ------------------------------------------------------------------ remove
    pub(super) fn ask_remove(&mut self, id: &str) -> Vec<Effect> {
        self.line(id, json!({ "kind": "asking" }));
        vec![
            Effect::Changed,
            self.call(
                routes::remove_ask(id),
                Pending::RemoveAsk { id: id.to_string() },
            ),
        ]
    }

    pub(super) fn on_remove_ask(
        &mut self,
        id: String,
        result: Result<(u16, Value), ErrAnswer>,
    ) -> Vec<Effect> {
        let mut fx = Vec::new();
        match result {
            Ok((_, payload)) => {
                let confirmation = payload.get("confirmation").cloned().unwrap_or(Value::Null);
                let token = text(&confirmation, "token").to_string();
                if token.is_empty() {
                    let error = ErrAnswer {
                        status: 500,
                        payload: Value::Null,
                        network: false,
                    };
                    let provider = self.provider_of(&id);
                    self.state.lines.remove(&id);
                    let (toast, _) = self.fail(
                        &error,
                        Ctx {
                            provider: &provider,
                            ..Default::default()
                        },
                        "err",
                    );
                    fx.push(toast);
                } else if text(&confirmation, "expectsTyped") == "email" {
                    // a default Claude profile removes only after its account email is typed
                    self.state.lines.remove(&id);
                    let provider = self.provider_of(&id);
                    let name = self.name_of(&id);
                    fx.extend(self.set_flow(
                        &provider,
                        json!({
                            "type": "remove-email",
                            "step": "type",
                            "accountId": id,
                            "name": name,
                            "token": token,
                            "effects": confirmation.get("effects").cloned().unwrap_or_else(|| json!([])),
                        }),
                    ));
                } else {
                    self.line(
                        &id,
                        json!({
                            "kind": "confirm",
                            "token": token,
                            "effects": confirmation.get("effects").cloned().unwrap_or_else(|| json!([])),
                        }),
                    );
                }
            }
            Err(error) => {
                let code = error.code();
                if is_refusal(&code) {
                    self.line(&id, json!({ "kind": "refused", "code": code }));
                } else {
                    self.state.lines.remove(&id);
                    let provider = self.provider_of(&id);
                    let (toast, _) = self.fail(
                        &error,
                        Ctx {
                            provider: &provider,
                            ..Default::default()
                        },
                        "err",
                    );
                    fx.push(toast);
                }
            }
        }
        fx.push(Effect::Changed);
        fx
    }

    pub(super) fn commit_remove(&mut self, id: &str) -> Vec<Effect> {
        let Some(line) = self.state.lines.get(id).cloned() else {
            return Vec::new();
        };
        if text(&line, "kind") != "confirm" {
            return Vec::new();
        }
        let token = text(&line, "token").to_string();
        let mut running = line.as_object().cloned().unwrap_or_default();
        running.insert("kind".into(), Value::String("removing".into()));
        self.state
            .lines
            .insert(id.to_string(), Value::Object(running));
        vec![
            Effect::Changed,
            self.call(
                routes::remove_commit(id, &token, None),
                Pending::RemoveCommit { id: id.to_string() },
            ),
        ]
    }

    pub(super) fn on_remove_commit(
        &mut self,
        id: String,
        result: Result<(u16, Value), ErrAnswer>,
    ) -> Vec<Effect> {
        let mut fx = Vec::new();
        match result {
            Ok((_, payload)) => {
                self.state.lines.remove(&id);
                let provider = self.provider_of(&id);
                let who = self.name_of(&id);
                let entry = self
                    .state
                    .registry
                    .get("accounts")
                    .and_then(Value::as_array)
                    .and_then(|accounts| accounts.iter().find(|account| text(account, "id") == id))
                    .cloned();
                let discover = entry
                    .as_ref()
                    .and_then(|entry| entry.get("credential"))
                    .map(|credential| text(credential, "kind") == "discover")
                    .unwrap_or(false);
                let stored_key = entry
                    .as_ref()
                    .and_then(|entry| entry.get("credential"))
                    .map(|credential| text(credential, "kind") == "stored-key")
                    .unwrap_or(false);
                let trash = text(&payload, "trashId").to_string();
                let body = if !trash.is_empty() {
                    let day = text(&payload, "purgeAfter").to_string().as_str().to_owned();
                    let until = self
                        .day_word(&day)
                        .map(|word| format!(" until {word}"))
                        .unwrap_or_default();
                    format!(
                        "Its Claude data is in the trash on Mac and Windows{until}; Restore brings it back."
                    )
                } else if provider == "opencode-go" && discover {
                    "Stopped reading every stored key no account names; no stored key was deleted."
                        .to_string()
                } else if provider == "opencode-go" && stored_key {
                    "The discovered key is hidden here; the other app keeps its key.".to_string()
                } else if super::KEY_PROVIDERS.contains(&provider.as_str()) {
                    "The stored key was deleted from the dashboard computer.".to_string()
                } else {
                    format!("{} no longer reads it.", super::provider_word(&provider))
                };
                fx.push(self.ok(format!("Removed {who}"), body));
                fx.extend(self.reload());
            }
            Err(error) => {
                let code = error.code();
                if is_refusal(&code) {
                    self.line(&id, json!({ "kind": "refused", "code": code }));
                } else {
                    self.state.lines.remove(&id);
                    let provider = self.provider_of(&id);
                    let (toast, _) = self.fail(
                        &error,
                        Ctx {
                            provider: &provider,
                            ..Default::default()
                        },
                        "err",
                    );
                    fx.push(toast);
                    if code == "confirmation_stale" || code == "unknown_account" {
                        fx.extend(self.reload());
                    }
                }
            }
        }
        fx.push(Effect::Changed);
        fx
    }

    // ------------------------------------------------------------------ restore
    pub(super) fn ask_restore(&mut self, trash_id: &str) -> Vec<Effect> {
        let key = format!("trash:{trash_id}");
        self.line(&key, json!({ "kind": "asking" }));
        vec![
            Effect::Changed,
            self.call(
                routes::restore_ask(trash_id),
                Pending::RestoreAsk {
                    key,
                    trash: trash_id.to_string(),
                },
            ),
        ]
    }

    pub(super) fn on_restore_ask(
        &mut self,
        key: String,
        trash: String,
        result: Result<(u16, Value), ErrAnswer>,
    ) -> Vec<Effect> {
        let mut fx = Vec::new();
        match result {
            Ok((_, payload)) => {
                let confirmation = payload.get("confirmation").cloned().unwrap_or(Value::Null);
                let token = text(&confirmation, "token").to_string();
                if token.is_empty() {
                    self.state.lines.remove(&key);
                    fx.push(
                        self.fail(
                            &ErrAnswer {
                                status: 500,
                                payload: Value::Null,
                                network: false,
                            },
                            Ctx {
                                provider: "claude",
                                ..Default::default()
                            },
                            "err",
                        )
                        .0,
                    );
                } else {
                    self.line(
                        &key,
                        json!({
                            "kind": "confirm",
                            "token": token,
                            "effects": confirmation.get("effects").cloned().unwrap_or_else(|| json!([])),
                        }),
                    );
                }
            }
            Err(error) => {
                self.state.lines.remove(&key);
                let (toast, _) = self.fail(
                    &error,
                    Ctx {
                        provider: "claude",
                        ..Default::default()
                    },
                    "err",
                );
                fx.push(toast);
                if error.code() == "unknown_trash" {
                    fx.extend(self.load_registry());
                }
            }
        }
        let _ = trash;
        fx.push(Effect::Changed);
        fx
    }

    pub(super) fn commit_restore(&mut self, trash_id: &str) -> Vec<Effect> {
        let key = format!("trash:{trash_id}");
        let Some(line) = self.state.lines.get(&key).cloned() else {
            return Vec::new();
        };
        if text(&line, "kind") != "confirm" {
            return Vec::new();
        }
        let token = text(&line, "token").to_string();
        let label = self
            .state
            .registry
            .get("trash")
            .and_then(Value::as_array)
            .and_then(|trash| {
                trash
                    .iter()
                    .find(|entry| text(entry, "trashId") == trash_id)
                    .map(|entry| text(entry, "label").to_string())
            })
            .unwrap_or_default();
        let mut running = line.as_object().cloned().unwrap_or_default();
        running.insert("kind".into(), Value::String("removing".into()));
        self.state.lines.insert(key.clone(), Value::Object(running));
        vec![
            Effect::Changed,
            self.call(
                routes::restore_commit(trash_id, &token),
                Pending::RestoreCommit {
                    key,
                    trash: trash_id.to_string(),
                    label,
                },
            ),
        ]
    }

    pub(super) fn on_restore_commit(
        &mut self,
        key: String,
        trash: String,
        label: String,
        result: Result<(u16, Value), ErrAnswer>,
    ) -> Vec<Effect> {
        let mut fx = Vec::new();
        match result {
            Ok(_) => {
                self.state.lines.remove(&key);
                let who = if label.is_empty() {
                    "the Claude profile".to_string()
                } else {
                    label
                };
                fx.push(self.ok(
                    format!("Restored {who}"),
                    "Its data is back on Mac and Windows and it is listed again.".to_string(),
                ));
                fx.extend(self.reload());
            }
            Err(error) => {
                self.state.lines.remove(&key);
                let (toast, _) = self.fail(
                    &error,
                    Ctx {
                        provider: "claude",
                        ..Default::default()
                    },
                    "err",
                );
                fx.push(toast);
                fx.extend(self.load_registry());
            }
        }
        let _ = trash;
        fx.push(Effect::Changed);
        fx
    }

    // ------------------------------------------------------------------ purge (a permanent delete)
    pub(super) fn ask_purge(&mut self, trash_id: &str) -> Vec<Effect> {
        let entry = self
            .state
            .registry
            .get("trash")
            .and_then(Value::as_array)
            .and_then(|trash| {
                trash
                    .iter()
                    .find(|entry| text(entry, "trashId") == trash_id)
                    .cloned()
            });
        let label = entry
            .as_ref()
            .map(|entry| text(entry, "label").to_string())
            .filter(|label| !label.is_empty())
            .unwrap_or_else(|| "this profile".into());
        let mut fx = self.set_flow(
            "claude",
            json!({ "type": "purge", "step": "asking", "trashId": trash_id, "label": label }),
        );
        fx.push(self.call(
            routes::purge_ask(trash_id),
            Pending::PurgeAsk {
                trash: trash_id.to_string(),
            },
        ));
        fx
    }

    pub(super) fn on_purge_ask(
        &mut self,
        trash: String,
        result: Result<(u16, Value), ErrAnswer>,
    ) -> Vec<Effect> {
        let mut fx = Vec::new();
        match result {
            Ok((_, payload)) => {
                let confirmation = payload.get("confirmation").cloned().unwrap_or(Value::Null);
                let token = text(&confirmation, "token").to_string();
                if token.is_empty() {
                    fx.extend(self.close_flow("claude"));
                    fx.push(
                        self.fail(
                            &ErrAnswer {
                                status: 500,
                                payload: Value::Null,
                                network: false,
                            },
                            Ctx {
                                provider: "claude",
                                ..Default::default()
                            },
                            "err",
                        )
                        .0,
                    );
                } else {
                    let label = self
                        .flow("claude")
                        .map(|flow| text(flow, "label").to_string())
                        .unwrap_or_default();
                    fx.extend(self.set_flow(
                        "claude",
                        json!({
                            "type": "purge", "step": "type", "trashId": trash, "label": label,
                            "token": token,
                            "effects": confirmation.get("effects").cloned().unwrap_or_else(|| json!([])),
                        }),
                    ));
                }
            }
            Err(error) => {
                fx.extend(self.close_flow("claude"));
                let (toast, _) = self.fail(
                    &error,
                    Ctx {
                        provider: "claude",
                        ..Default::default()
                    },
                    "err",
                );
                fx.push(toast);
                if error.code() == "unknown_trash" {
                    fx.extend(self.load_registry());
                }
            }
        }
        fx
    }

    /// Delete now: the typed DELETE, then the commit (`commitPurge`).
    pub(super) fn commit_purge(&mut self, provider: &str, typed: &str) -> Vec<Effect> {
        let Some(flow) = self.flow(provider).cloned() else {
            return Vec::new();
        };
        if text(&flow, "type") != "purge" || flow.get("busy").and_then(Value::as_bool) == Some(true)
        {
            return Vec::new();
        }
        let confirm = typed.trim().to_string();
        let serial = self.flow_serial(provider);
        if confirm.is_empty() {
            return self.put_flow(
                provider,
                serial,
                json!({ "error": { "title": "Type DELETE first.", "body": "" } }),
            );
        }
        let trash = text(&flow, "trashId").to_string();
        let token = text(&flow, "token").to_string();
        let mut fx = self.put_flow(
            provider,
            serial,
            json!({ "busy": true, "error": Value::Null }),
        );
        fx.push(self.call(
            routes::purge_commit(&trash, &token, &confirm),
            Pending::Purge {
                provider: provider.to_string(),
                serial,
                purge: true,
            },
        ));
        fx
    }

    /// A default Claude profile: commit its removal with the typed account email (`commitRemoveEmail`).
    pub(super) fn commit_remove_email(&mut self, provider: &str, typed: &str) -> Vec<Effect> {
        let Some(flow) = self.flow(provider).cloned() else {
            return Vec::new();
        };
        if text(&flow, "type") != "remove-email"
            || flow.get("busy").and_then(Value::as_bool) == Some(true)
        {
            return Vec::new();
        }
        let confirm = typed.trim().to_string();
        let serial = self.flow_serial(provider);
        if confirm.is_empty() {
            return self.put_flow(
                provider,
                serial,
                json!({ "error": { "title": "Type the account email first.", "body": "" } }),
            );
        }
        let account = text(&flow, "accountId").to_string();
        let token = text(&flow, "token").to_string();
        let mut fx = self.put_flow(
            provider,
            serial,
            json!({ "busy": true, "error": Value::Null }),
        );
        fx.push(self.call(
            routes::remove_commit(&account, &token, Some(&confirm)),
            Pending::Purge {
                provider: provider.to_string(),
                serial,
                purge: false,
            },
        ));
        fx
    }

    pub(super) fn on_purge_commit(
        &mut self,
        provider: String,
        serial: i64,
        purge: bool,
        result: Result<(u16, Value), ErrAnswer>,
    ) -> Vec<Effect> {
        let mut fx = Vec::new();
        match result {
            Ok((_, payload)) => {
                if !purge {
                    // the default Claude profile's removal: its flow closes and the account is gone
                    let who = self
                        .flow(&provider)
                        .map(|flow| text(flow, "name").to_string())
                        .filter(|name| !name.is_empty())
                        .unwrap_or_else(|| "this account".into());
                    fx.extend(self.close_flow(&provider));
                    let trash = text(&payload, "trashId").to_string();
                    let body = if !trash.is_empty() {
                        let day = text(&payload, "purgeAfter").to_string();
                        let until = self
                            .day_word(&day)
                            .map(|word| format!(" until {word}"))
                            .unwrap_or_default();
                        format!(
                            "Its Claude data is in the trash on Mac and Windows{until}; Restore brings it back."
                        )
                    } else {
                        "It is no longer read here.".to_string()
                    };
                    fx.push(self.ok(format!("Removed {who}"), body));
                    fx.extend(self.reload());
                    return fx;
                }
                let label = self
                    .flow(&provider)
                    .map(|flow| text(flow, "label").to_string())
                    .unwrap_or_default();
                fx.extend(self.put_flow(
                    &provider,
                    serial,
                    json!({ "step": "done", "busy": false }),
                ));
                let who = if label.is_empty() {
                    "the Claude profile".to_string()
                } else {
                    label
                };
                fx.push(self.ok(
                    format!("Deleted {who} for good"),
                    "Its Claude data is gone on Mac and Windows.".to_string(),
                ));
                fx.extend(self.reload());
            }
            Err(error) => {
                if error.code() == "invalid_body" {
                    let patch = if purge {
                        json!({ "busy": false, "error": { "title": "Type DELETE exactly as shown.", "body": "" } })
                    } else {
                        json!({ "busy": false, "error": {
                            "title": "That email does not match this account.",
                            "body": "Type it exactly as the row shows it.",
                        } })
                    };
                    fx.extend(self.put_flow(&provider, serial, patch));
                } else {
                    let refusal = error.words(Ctx {
                        provider: &provider,
                        ..Default::default()
                    });
                    fx.extend(self.put_flow(
                        &provider,
                        serial,
                        json!({ "busy": false, "error": { "title": refusal.title, "body": refusal.body } }),
                    ));
                    if error.code() == "unknown_trash"
                        || error.code() == "confirmation_stale"
                        || error.code() == "unknown_account"
                    {
                        fx.extend(self.load_registry());
                    }
                }
            }
        }
        fx
    }
}
