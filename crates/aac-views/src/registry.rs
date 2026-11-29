//! GET /api/accounts/registry: the port of `composeRegistryListing`
//! (`src/web-server/services/account-lifecycle-listing.ts`) with `accountView`, `entryView`,
//! `credentialView` and `keyActions`. Every owner fact (dashboard rows, removal refusals,
//! sign-in availability, key metadata, jobs, trash) was read by TS; nothing is read here.
use crate::spread::{Admit, Refuse, Spread, req, truthy};
use serde_json::{Map, Value, json};

type Object = Map<String, Value>;

fn boolean(object: &Object, key: &str) -> Admit<bool> {
    req(object.get(key).and_then(Value::as_bool))
}

/// `value === null`; an absent member is undefined, not null.
fn is_null(object: &Object, key: &str) -> bool {
    matches!(object.get(key), Some(Value::Null))
}

/// A defined, non-null member: the left side of `??` that is kept.
fn present<'a>(object: Option<&'a Object>, key: &str) -> Option<&'a Value> {
    object
        .and_then(|o| o.get(key))
        .filter(|value| **value != Value::Null)
}

fn equals(object: &Object, key: &str, word: &str) -> bool {
    object.get(key).and_then(Value::as_str) == Some(word)
}

fn actions(
    sign_in_again: bool,
    replace_key: bool,
    remove: bool,
    open: Value,
    recheck: bool,
) -> Value {
    json!({
        "signInAgain": sign_in_again,
        "replaceKey": replace_key,
        "remove": remove,
        "open": open,
        "recheck": recheck,
    })
}

/// `accountView(row, credential, actions, removeRefusal)`; an absent row member stays absent.
fn account_view(
    row: &Spread,
    credential: Value,
    actions: Value,
    remove_refusal: Option<Value>,
) -> Spread {
    let mut view = Spread::default();
    for key in ["id", "provider", "label", "email", "platform"] {
        view.set(key, row.get(key).cloned());
    }
    // The email the owner typed for an account whose provider reports none (`rows::owner_email`):
    // display only, so it never stands in for `email`, and a provider email always wins.
    if row
        .get("email")
        .and_then(Value::as_str)
        .is_none_or(str::is_empty)
        && let Some(email) = row.get("ownerEmail").filter(|email| email.is_string())
    {
        view.set("ownerEmail", Some(email.clone()));
    }
    view.set("credential", Some(credential));
    view.set(
        "hidden",
        Some(json!(matches!(row.get("hidden"), Some(Value::Bool(true))))),
    );
    view.set(
        "trayHidden",
        Some(json!(matches!(
            row.get("trayHidden"),
            Some(Value::Bool(true))
        ))),
    );
    view.set(
        "lifecycle",
        Some(match row.get("lifecycle") {
            None | Some(Value::Null) => json!({"state": "ready", "jobId": null}),
            Some(value) => value.clone(),
        }),
    );
    view.set("actions", Some(actions));
    view.set("removeRefusal", remove_refusal);
    view
}

/// `providers.find((entry) => entry.id === provider)?.capabilities.replaceKey === true`.
fn can_replace(providers: &[Value], provider: Option<&Value>) -> Admit<bool> {
    for entry in providers {
        let id = match entry {
            Value::Null => return Err(Refuse),
            Value::Object(entry) => entry.get("id"),
            _ => None,
        };
        let found = match (id, provider) {
            (Some(Value::String(id)), Some(Value::String(provider))) => id == provider,
            _ => false,
        };
        if found {
            return match entry.as_object().and_then(|e| e.get("capabilities")) {
                None | Some(Value::Null) => Err(Refuse),
                Some(Value::Object(capabilities)) => Ok(matches!(
                    capabilities.get("replaceKey"),
                    Some(Value::Bool(true))
                )),
                Some(_) => Ok(false),
            };
        }
    }
    Ok(false)
}

fn entry_view(fact: &Object, row: &Object, providers: &[Value]) -> Admit<Spread> {
    let entry = req(fact.get("entry").and_then(Value::as_object))?;
    let kind = req(fact.get("credentialKind").and_then(Value::as_str))?;
    let provider = entry.get("provider");
    let mut source = Spread::default();
    source.set("id", entry.get("id").cloned());
    source.set("provider", provider.cloned());
    // `entry.label ?? row.label ?? entry.provider`
    source.set(
        "label",
        present(Some(entry), "label")
            .or(present(Some(row), "label"))
            .or(provider)
            .cloned(),
    );
    source.set(
        "email",
        Some(match row.get("email") {
            None | Some(Value::Null) => Value::Null,
            Some(email) => email.clone(),
        }),
    );
    // The email the owner saved on the entry rides with the row (`rows::owner_email`), and the
    // entry's own saved one stands in when the generation in hand has not been relabelled yet;
    // `account_view` writes it only where the provider reports none.
    source.set(
        "ownerEmail",
        present(Some(row), "ownerEmail")
            .or_else(|| present(Some(entry), "email"))
            .cloned(),
    );
    source.set("platform", entry.get("platform").cloned());
    source.set("hidden", row.get("hidden").cloned());
    source.set("trayHidden", row.get("trayHidden").cloned());
    source.set("lifecycle", row.get("lifecycle").cloned());
    let key = match fact.get("key") {
        None | Some(Value::Null) => None,
        Some(Value::Object(key)) => Some(key),
        Some(_) => return Err(Refuse),
    };
    let or_null = |name: &str| present(key, name).cloned().unwrap_or(Value::Null);
    let credential = if kind == "aac-key" {
        let mut credential = Spread::default();
        credential.set("kind", Some(json!("aac-key")));
        credential.set("last4", Some(or_null("last4")));
        credential.set("fingerprint", Some(or_null("fingerprint")));
        // `key?.storedOn ?? entry.platform`; an absent platform stays absent.
        credential.set(
            "storedOn",
            present(key, "storedOn").or(entry.get("platform")).cloned(),
        );
        credential.into_value()
    } else {
        json!({ "kind": kind })
    };
    let is_cursor = equals(entry, "provider", "cursor");
    let ssh_not_null = !matches!(entry.get("sshHost"), Some(Value::Null));
    let replace = can_replace(providers, provider)?;
    let actions = actions(
        is_cursor || equals(entry, "provider", "qwen"),
        replace && kind == "aac-key",
        true,
        if is_cursor && equals(entry, "platform", "mac") && ssh_not_null {
            json!(["mac"])
        } else {
            json!([])
        },
        true,
    );
    let mut view = account_view(&source, credential, actions, Some(Value::Null));
    if equals(entry, "provider", "muse") {
        let sign_in = matches!(fact.get("museSignIn"), Some(Value::Bool(true)));
        if let Some(Value::Object(mut actions)) = view.get("actions").cloned() {
            actions.insert("signInAgain".into(), json!(sign_in));
            view.set("actions", Some(Value::Object(actions)));
        }
    }
    let running = boolean(fact, "running")?;
    view.set(
        "removeRefusal",
        Some(if running {
            json!("signin_running")
        } else {
            Value::Null
        }),
    );
    Ok(view)
}

fn row_view(fact: &Value, providers: &[Value]) -> Admit<Value> {
    let fact = req(fact.as_object())?;
    let row_object = req(fact.get("row").and_then(Value::as_object))?;
    let mut row = Spread::default();
    for (key, value) in row_object {
        row.set(key, Some(value.clone()));
    }
    let row = &row;
    let none = || json!([]);
    let view = match req(fact.get("kind").and_then(Value::as_str))? {
        "codex" => {
            // The live login signs in again in place; account_active is Remove's refusal only.
            let available = boolean(fact, "available")?;
            let unavailable = equals(fact, "refusal", "unavailable");
            account_view(
                row,
                Value::Null,
                actions(
                    available && !unavailable,
                    false,
                    !unavailable,
                    none(),
                    false,
                ),
                fact.get("refusal").cloned(),
            )
        }
        "claude" => {
            let platforms = req(fact.get("claudePlatforms").and_then(Value::as_array))?.clone();
            let profile = match fact.get("profile") {
                None | Some(Value::Null) => None,
                Some(Value::Object(profile)) => Some(profile),
                Some(_) => return Err(Refuse),
            };
            let protected =
                profile.is_some_and(|p| truthy(p.get("isDefault")) && !truthy(p.get("email")));
            account_view(
                row,
                Value::Null,
                actions(
                    true,
                    false,
                    boolean(fact, "removeAllowed")? && profile.is_some(),
                    Value::Array(platforms),
                    false,
                ),
                Some(if protected {
                    json!("account_protected")
                } else {
                    Value::Null
                }),
            )
        }
        "antigravity" => {
            let reason_blocks =
                equals(fact, "reason", "tool_missing") || equals(fact, "reason", "not_implemented");
            // The live login signs in again in place; account_active is Remove's refusal only.
            let signin_refusal =
                !is_null(fact, "refusal") && !equals(fact, "refusal", "account_active");
            account_view(
                row,
                Value::Null,
                actions(
                    !reason_blocks && !signin_refusal,
                    false,
                    boolean(fact, "removeAllowed")? && !equals(fact, "refusal", "unavailable"),
                    none(),
                    false,
                ),
                fact.get("refusal").cloned(),
            )
        }
        "entry" => entry_view(fact, row_object, providers)?,
        "stored-key" => {
            // A key discovered in another app's store is still a key row: AAC may re-check it,
            // hide that synthetic row, or adopt the key slot through Replace key. It never gets
            // Sign in again because AAC did not create the credential. Keep `remove: true` with
            // `removeRefusal: "signin_running"` when running, matching `entry_view`.
            let running = boolean(fact, "running")?;
            account_view(
                row,
                json!({ "kind": "stored-key" }),
                actions(
                    false,
                    can_replace(providers, row.get("provider"))?,
                    true,
                    none(),
                    true,
                ),
                Some(if running {
                    json!("signin_running")
                } else {
                    Value::Null
                }),
            )
        }
        "other" => {
            let _id = req(row.get("id").and_then(Value::as_str))?;
            let _running = boolean(fact, "running")?;
            account_view(
                row,
                Value::Null,
                actions(false, false, false, none(), false),
                Some(Value::Null),
            )
        }
        _ => return Err(Refuse),
    };
    Ok(view.into_value())
}

/// The listing body, or a refusal (TS then composes it).
pub fn compose(input: &Value) -> Admit<Value> {
    let input = req(input.as_object())?;
    let providers = req(input.get("providers").and_then(Value::as_array))?;
    let rows = req(input.get("rows").and_then(Value::as_array))?;
    let accounts = rows
        .iter()
        .map(|fact| row_view(fact, providers))
        .collect::<Admit<Vec<_>>>()?;
    let list = |key: &str| req(input.get(key).filter(|v| v.is_array()).cloned());
    Ok(json!({
        "providers": providers,
        "accounts": accounts,
        "jobs": list("jobs")?,
        "trash": list("trash")?,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_key_row_gets_explicit_descriptor_and_recheck_only() {
        let input = json!({
            "providers": [{"id": "opencode-go", "capabilities": {"replaceKey": true}}],
            "rows": [{
                "kind": "stored-key",
                "row": {
                    "id": "opencode-go:usage:cccccccc",
                    "provider": "opencode-go",
                    "label": "Key cccccccc",
                    "email": null,
                    "platform": "ubuntu",
                    "hidden": false,
                    "trayHidden": true,
                    "lifecycle": {"state": "ready", "jobId": null}
                },
                "running": false
            }],
            "jobs": [],
            "trash": []
        });
        let output = compose(&input).expect("compose stored-key");
        assert_eq!(
            output["accounts"][0],
            json!({
                "id": "opencode-go:usage:cccccccc",
                "provider": "opencode-go",
                "label": "Key cccccccc",
                "email": null,
                "platform": "ubuntu",
                "credential": {"kind": "stored-key"},
                "hidden": false,
                "trayHidden": true,
                "lifecycle": {"state": "ready", "jobId": null},
                "actions": {
                    "signInAgain": false,
                    "replaceKey": true,
                    "remove": true,
                    "open": [],
                    "recheck": true
                },
                "removeRefusal": null
            })
        );
    }

    /// The email the owner typed for an account whose provider reports none shows beside it as
    /// `ownerEmail`: on a key row, and on a registry entry, but never over a provider's own email.
    #[test]
    fn an_owner_email_rides_the_row_but_never_replaces_a_provider_email() {
        let key = |email: Value, owner: Value| {
            json!({
                "providers": [{"id": "opencode-go", "capabilities": {"replaceKey": true}}],
                "rows": [{
                    "kind": "stored-key",
                    "row": {"id": "opencode-go:acct:52f3251b", "provider": "opencode-go",
                        "label": "Key 52f3251b", "email": email, "ownerEmail": owner,
                        "platform": "ubuntu", "hidden": false, "trayHidden": false},
                    "running": false
                }],
                "jobs": [], "trash": []
            })
        };
        let typed = compose(&key(Value::Null, json!("key@example.test"))).expect("compose");
        assert_eq!(typed["accounts"][0]["email"], Value::Null);
        assert_eq!(typed["accounts"][0]["ownerEmail"], "key@example.test");
        // cleared: the row carries no display email at all
        let cleared = compose(&key(Value::Null, Value::Null)).expect("compose");
        assert!(cleared["accounts"][0].get("ownerEmail").is_none());
        // the provider's own email wins, and the typed one is not shown beside it
        let reported = compose(&key(
            json!("provider@example.test"),
            json!("key@example.test"),
        ))
        .expect("compose");
        assert_eq!(reported["accounts"][0]["email"], "provider@example.test");
        assert!(reported["accounts"][0].get("ownerEmail").is_none());
        // an entry row (a registry account) carries it from the row it was composed with
        let entry = |row_owner: Value, entry_email: Value| {
            json!({
                "providers": [{"id": "zai", "capabilities": {"replaceKey": false}}],
                "rows": [{
                    "kind": "entry",
                    "row": {"email": null, "ownerEmail": row_owner, "hidden": false,
                        "trayHidden": false, "lifecycle": {"state": "ready", "jobId": null}},
                    "entry": {"id": "zai:usage", "provider": "zai", "platform": "ubuntu",
                        "label": "Z.ai", "email": entry_email,
                        "credential": {"kind": "discover"}},
                    "credentialKind": "discover", "key": null, "museSignIn": false, "running": false
                }],
                "jobs": [], "trash": []
            })
        };
        let view = compose(&entry(json!("me@example.test"), Value::Null)).expect("compose entry");
        assert_eq!(view["accounts"][0]["email"], Value::Null);
        assert_eq!(view["accounts"][0]["ownerEmail"], "me@example.test");
        // an entry the generation in hand has not relabelled yet still names the saved email
        let saved = compose(&entry(Value::Null, json!("me@example.test"))).expect("compose entry");
        assert_eq!(saved["accounts"][0]["ownerEmail"], "me@example.test");
    }
}
