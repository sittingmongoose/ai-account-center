//! Compose the Accounts DTO and Home facts from native provider rows.
use super::{Desktop, sampler::DashboardSample};
use aac_providers::{Provider, ProviderId, dashboard_providers};
use aac_views::decline::Decline;
use serde_json::{Map, Value, json};

const VISIBILITY: [&str; 4] = [
    "hiddenProviders",
    "hiddenAccountIds",
    "trayHiddenProviders",
    "trayHiddenAccountIds",
];

pub(super) fn empty_visibility() -> Value {
    Value::Object(
        VISIBILITY
            .into_iter()
            .map(|key| (key.into(), json!([])))
            .collect(),
    )
}

/// Lifecycle facts from the native route owner. If that owner is absent, all
/// lifecycle actions remain unavailable.
#[derive(Clone, Default)]
pub struct Lifecycle {
    /// The public listener mounts the lifecycle routes.
    pub mounted: bool,
    /// Per-provider unavailability reason from the workflow preflight.
    pub blocked: Map<String, Value>,
    /// Providers whose removal workflow is unavailable.
    pub remove_disabled: Vec<ProviderId>,
    /// Providers whose recheck workflow is unavailable.
    pub recheck_disabled: Vec<ProviderId>,
    /// Running sign-in jobs keyed by public account id.
    pub jobs: Map<String, Value>,
    /// True when Central Logins step 3 Codex pinning is active.
    pub codex_step3: bool,
    /// Number of Codex profiles currently saved in `codex-profiles.yaml` under step 3.
    pub codex_step3_registered_count: Option<usize>,
}

fn listed(value: &Value, word: &Value) -> bool {
    value.as_array().is_some_and(|list| list.contains(word))
}

fn provider(
    row: &Provider,
    accounts: &[Value],
    visibility: &Value,
    lifecycle: &Lifecycle,
    secure: bool,
) -> Value {
    use ProviderId::*;
    let id = row.id.as_str();
    let id_value = json!(id);
    let (kind, label, platforms) = match row.id {
        Claude => (
            "desktop-profile",
            "Desktop profile",
            &["mac", "windows"][..],
        ),
        Codex => ("device-code", "Device-code sign-in", &["ubuntu"][..]),
        Antigravity => ("supervised-cli", "Supervised CLI login", &["ubuntu"][..]),
        Cursor => (
            "app-session",
            "Desktop app session",
            &["mac", "windows"][..],
        ),
        Muse => ("device-code", "Device-code sign-in", &["mac"][..]),
        Qwen => (
            "browser-session",
            "Console session by browser extension",
            &["windows"][..],
        ),
        _ => ("api-key", "API key", &["ubuntu"][..]),
    };
    let requires_secure = matches!(kind, "api-key" | "device-code" | "supervised-cli");
    let reason = if !lifecycle.mounted {
        json!("not_implemented")
    } else if let Some(reason) = lifecycle.blocked.get(id) {
        reason.clone()
    } else if requires_secure && !secure {
        json!("secure_transport_required")
    } else {
        Value::Null
    };
    let available = reason.is_null();
    let multi = row.page.as_ref().is_some_and(|page| page.multi);
    let count = accounts
        .iter()
        .filter(|account| account["provider"] == id)
        .count();
    let extras = match row.id {
        Muse => {
            json!({"kind":"browser-extension","platform":"mac","label":"Quota sync by browser extension"})
        }
        _ => Value::Null,
    };
    let open = match row.id {
        Claude => json!(["mac", "windows"]),
        Cursor if lifecycle.mounted => json!(["mac"]),
        _ => json!([]),
    };
    let mut capabilities = json!({
        "multiAccount":multi,
        "add": available && count < 16 && (multi || count == 0),
        "signInAgain":lifecycle.mounted && kind != "api-key" &&
            (available || matches!(kind,"desktop-profile"|"app-session"|"browser-session")),
        "replaceKey":kind == "api-key" && available,
        "remove":lifecycle.mounted && !lifecycle.remove_disabled.contains(&row.id),
        "openApp":open,
        "recheck":lifecycle.mounted && !lifecycle.recheck_disabled.contains(&row.id)
    });
    if matches!(row.id, Qwen | OpencodeGo | Muse)
        && let Some(caps) = capabilities.as_object_mut()
    {
        let web_reason = if !lifecycle.mounted {
            json!("not_implemented")
        } else if !secure {
            json!("secure_transport_required")
        } else {
            Value::Null
        };
        caps.insert("webSession".into(), json!(web_reason.is_null()));
        caps.insert("webSessionReason".into(), web_reason);
    }
    let step3_codex = row.id == Codex && lifecycle.codex_step3 && lifecycle.mounted;
    if step3_codex && let Some(caps) = capabilities.as_object_mut() {
        let registered = lifecycle.codex_step3_registered_count.unwrap_or(count);
        caps.insert("add".into(), json!(registered < 16));
    }
    let mut view = json!({
        "id":id, "label":row.label, "longLabel":row.long_label, "iconKey":id, "order":row.index,
        "visible":!listed(&visibility["hiddenProviders"], &id_value),
        "trayVisible":!listed(&visibility["trayHiddenProviders"], &id_value),
        "accountCount":count,
        "signIn":{"kind":kind,"label":label,"platforms":platforms,"secureTransportRequired":requires_secure,
            "available":available,"unavailableReason":reason},
        "extras":extras,
        "capabilities":capabilities
    });
    if step3_codex && let Some(obj) = view.as_object_mut() {
        obj.insert("codexStep3".into(), json!(true));
    }
    view
}

pub(super) fn decorate(
    mut account: Value,
    visibility: &Value,
    lifecycle: &Lifecycle,
) -> Result<Value, Decline> {
    let row = account.as_object_mut().ok_or(Decline::Shape)?;
    let id = row
        .get("id")
        .filter(|id| id.is_string())
        .ok_or(Decline::Shape)?;
    let provider = row
        .get("provider")
        .filter(|id| {
            id.as_str()
                .is_some_and(aac_providers::is_dashboard_provider)
        })
        .ok_or(Decline::Shape)?;
    let hidden = listed(&visibility["hiddenProviders"], provider)
        || listed(&visibility["hiddenAccountIds"], id);
    let tray_hidden = listed(&visibility["trayHiddenProviders"], provider)
        || listed(&visibility["trayHiddenAccountIds"], id);
    let job = id
        .as_str()
        .and_then(|id| lifecycle.jobs.get(id))
        .filter(|job| {
            matches!(job["state"].as_str(), Some("signing_in" | "verifying"))
                && job["jobId"].is_string()
        })
        .map(|job| json!({"state":job["state"], "jobId":job["jobId"]}));
    if let Some(job) = job {
        row.insert("lifecycle".into(), job);
    } else if row.get("lifecycle").is_none() {
        row.insert("lifecycle".into(), json!({"state":"ready","jobId":null}));
    }
    row.insert("hidden".into(), json!(hidden));
    row.insert("trayHidden".into(), json!(tray_hidden));
    Ok(account)
}

pub(super) fn facts(accounts: &[Value], signins: Option<&Value>) -> Result<Value, Decline> {
    let mut words: Vec<_> = accounts
        .iter()
        .filter_map(|row| row["id"].as_str())
        .collect();
    if let Some(rows) = signins.and_then(|value| value["signIns"].as_array()) {
        for row in rows {
            words.push(row["profile"].as_str().ok_or(Decline::Shape)?);
        }
    }
    if words
        .iter()
        .any(|word| !word.bytes().all(|b| (32..=126).contains(&b)))
    {
        return Err(Decline::Locale);
    }
    words.sort_by(|left, right| aac_num::intl::ascii_compare(left, right).expect("checked ASCII"));
    words.dedup();
    let order: Map<String, Value> = words
        .into_iter()
        .enumerate()
        .map(|(rank, word)| (word.into(), json!(rank)))
        .collect();
    let mut epochs = Map::new();
    let mut add = |stamp: &Value| -> Result<(), Decline> {
        if let Some(stamp) = stamp.as_str() {
            let value = aac_views::js::parse_date(stamp).map_err(|_| Decline::Date)?;
            epochs.insert(stamp.into(), json!(value));
        }
        Ok(())
    };
    for account in accounts {
        add(&account["sampledAt"])?;
        for window in account["windows"].as_array().ok_or(Decline::Shape)? {
            add(&window["sampledAt"])?;
            add(&window["resetAt"])?;
        }
    }
    Ok(json!({"order":order, "epochs":epochs}))
}

/// A complete generation's inputs. The native collection owns the rows and the
/// route owner supplies lifecycle, companion sign-in and server facts.
pub struct Input<'a> {
    /// Ordered, public provider rows.
    pub rows: Vec<Value>,
    /// The last verified visibility lists.
    pub visibility: &'a Value,
    /// The current visibility read succeeded.
    pub visibility_available: bool,
    /// Settings for this pass, in seconds.
    pub refresh_seconds: u64,
    /// Native lifecycle controller facts.
    pub lifecycle: &'a Lifecycle,
    /// Sign-in health from its native owner.
    pub signins: Option<&'a Value>,
    /// Safe listener facts, if mounted by composition.
    pub server: Option<&'a Value>,
    /// Central Logins step 3 is on for Codex on this computer.
    pub logins_step3: bool,
}

/// Produce the requested desktop and transport generation.
pub fn build(desktop: Desktop, secure: bool, input: Input<'_>) -> Result<DashboardSample, Decline> {
    let accounts = input
        .rows
        .into_iter()
        .map(|row| decorate(row, input.visibility, input.lifecycle))
        .collect::<Result<Vec<_>, _>>()?;
    let providers: Vec<_> = dashboard_providers()
        .map(|row| provider(row, &accounts, input.visibility, input.lifecycle, secure))
        .collect();
    let facts = facts(&accounts, input.signins)?;
    let mut settings = json!({"refreshIntervalSeconds":input.refresh_seconds});
    for key in VISIBILITY {
        settings[key] = input
            .visibility
            .get(key)
            .cloned()
            .unwrap_or_else(|| json!([]));
    }
    settings["visibilityAvailable"] = json!(input.visibility_available);
    let mut dashboard = json!({
        "schemaVersion":1,"updatedAt":"","settings":settings,"providers":providers,"accounts":accounts,
        "loginsStep3":input.logins_step3
    });
    if let Some(server) = input.server {
        dashboard["server"] = server.clone();
    }
    if let Some(signins) = input.signins {
        dashboard["claudeSignIns"] = signins.clone();
    }
    Ok(DashboardSample {
        desktop,
        secure,
        dashboard,
        facts,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn every_providers_multi_account_row_is_the_tables_own_rule() {
        let visibility = empty_visibility();
        let lifecycle = Lifecycle::default();
        for row in dashboard_providers() {
            let id = row.id.as_str();
            let today = matches!(
                id,
                "claude"
                    | "codex"
                    | "antigravity"
                    | "kimi-code"
                    | "zai"
                    | "opencode-go"
                    | "mistral"
                    | "nexus"
            );
            let built = provider(row, &[], &visibility, &lifecycle, false);
            assert_eq!(
                built["capabilities"]["multiAccount"],
                json!(today),
                "{id} no longer reports several accounts"
            );
            assert_eq!(
                row.page.as_ref().is_some_and(|page| page.multi),
                today,
                "{id}: config/tables/providers.json disagrees with the page"
            );
        }
    }

    #[test]
    fn dashboard_omits_retired_codex_auto_switch() {
        let visibility = empty_visibility();
        let lifecycle = Lifecycle::default();
        let sample = build(
            Desktop::Mac,
            true,
            Input {
                rows: Vec::new(),
                visibility: &visibility,
                visibility_available: true,
                refresh_seconds: 60,
                lifecycle: &lifecycle,
                signins: None,
                server: None,
                logins_step3: false,
            },
        )
        .unwrap();
        assert!(
            sample.dashboard.get("codexAutoSwitch").is_none(),
            "retired codexAutoSwitch wire block must be absent"
        );
    }

    #[test]
    fn the_view_carries_the_central_logins_step_3_flag() {
        let visibility = empty_visibility();
        let lifecycle = Lifecycle::default();
        for flag in [false, true] {
            let sample = build(
                Desktop::Mac,
                true,
                Input {
                    rows: Vec::new(),
                    visibility: &visibility,
                    visibility_available: true,
                    refresh_seconds: 60,
                    lifecycle: &lifecycle,
                    signins: None,
                    server: None,
                    logins_step3: flag,
                },
            )
            .unwrap();
            assert_eq!(sample.dashboard["loginsStep3"], json!(flag));
        }
    }

    #[test]
    fn step3_codex_enables_add_over_plain_transport_and_offers_sign_in_again_on_a_secure_one() {
        let visibility = empty_visibility();
        let lifecycle = Lifecycle {
            mounted: true,
            codex_step3: true,
            ..Default::default()
        };
        for secure in [false, true] {
            let sample = build(
                Desktop::Mac,
                secure,
                Input {
                    rows: Vec::new(),
                    visibility: &visibility,
                    visibility_available: true,
                    refresh_seconds: 60,
                    lifecycle: &lifecycle,
                    signins: None,
                    server: None,
                    logins_step3: true,
                },
            )
            .unwrap();
            let codex = sample.dashboard["providers"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p["id"] == "codex")
                .unwrap();
            assert_eq!(codex["codexStep3"], true);
            assert_eq!(codex["capabilities"]["add"], true);
            assert_eq!(codex["capabilities"]["signInAgain"], secure);
            assert_eq!(codex["signIn"]["available"], secure);
            assert_eq!(codex["signIn"]["secureTransportRequired"], true);
            assert_eq!(
                codex["signIn"]["unavailableReason"],
                if secure {
                    Value::Null
                } else {
                    json!("secure_transport_required")
                }
            );
        }
    }
}
