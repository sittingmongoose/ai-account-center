use aac_store::{analytics_cache, engine::Engine};
use aac_views::{
    antigravity::email_value,
    logins::tool_inventory::{Location, Read, ToolInventory, ToolLogin, ToolProvider},
};
use chrono::{DateTime, Datelike};
use serde::Deserialize;
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

const MAX_ROWS: usize = 128;

fn key(host: &str, provider: ToolProvider) -> String {
    format!("login-inventory/{host}/{}", provider.id())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WireLogin {
    account: Option<String>,
    location: Location,
    ends_at: Option<String>,
    changed_at: Option<String>,
    renewable: Option<bool>,
}

fn date(value: Option<String>) -> Option<i64> {
    let value = value?;
    if !(20..=40).contains(&value.len()) {
        return None;
    }
    let at = DateTime::parse_from_rfc3339(&value).ok()?;
    (2000..=2200)
        .contains(&at.year())
        .then_some(at.timestamp_millis())
}

fn sanitize(wire: WireLogin, provider: ToolProvider, now: i64) -> Option<ToolLogin> {
    if !wire.location.applies_to(provider) {
        return None;
    }
    let account = match wire.account.map(Value::String) {
        Some(raw) => Some(email_value(Some(&raw))?),
        None => None,
    };
    Some(ToolLogin {
        account,
        location: wire.location,
        ends_at: date(wire.ends_at),
        changed_at: date(wire.changed_at).filter(|&at| at <= now),
        renewable: wire.renewable == Some(true),
    })
}

fn legacy(candidate: &Value, provider: ToolProvider) -> Option<WireLogin> {
    let identity = candidate["identity"]["kind"].as_str()?;
    if !aac_providers::provider(provider.id())?
        .failover
        .kinds
        .contains(&identity)
    {
        return None;
    }
    let selectors = candidate["selectors"]
        .as_array()?
        .iter()
        .map(Value::as_str)
        .collect::<Option<Vec<_>>>()?;
    let location = match provider {
        ToolProvider::Codex if selectors.contains(&"discover") => Location::CodexHome,
        ToolProvider::Codex if selectors.contains(&"t3") => Location::T3Home,
        ToolProvider::Codex if selectors.iter().any(|s| s.starts_with("codex-profile:")) => {
            Location::SavedCopy
        }
        ToolProvider::Antigravity
            if selectors
                .iter()
                .any(|s| s.starts_with("antigravity-profile:")) =>
        {
            Location::SavedCopy
        }
        ToolProvider::Muse if selectors.iter().any(|s| s.starts_with("config-home:")) => {
            Location::Muse
        }
        _ if selectors.contains(&"discover") => Location::Unpublished,
        _ => return None,
    };
    let account = candidate
        .get("email")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .ok()?
        .flatten();
    Some(WireLogin {
        account,
        location,
        ends_at: None,
        changed_at: None,
        renewable: None,
    })
}

pub(crate) fn project(answer: &Value, provider: ToolProvider, now: i64) -> Option<Vec<ToolLogin>> {
    if answer["version"] != 1
        || answer["action"] != "inventory"
        || !matches!(answer.get("failed"), None | Some(Value::Bool(false)))
        || !answer
            .get("incompleteSelectors")
            .is_none_or(|v| v.as_array().is_some_and(Vec::is_empty))
    {
        return None;
    }
    let candidates = answer["candidates"]
        .as_array()
        .filter(|rows| rows.len() <= MAX_ROWS)?;
    let items = match answer.get("loginInventory") {
        Some(value) => value
            .as_array()
            .filter(|rows| rows.len() == candidates.len())?
            .iter()
            .map(|row| serde_json::from_value(row.clone()).ok())
            .collect::<Option<Vec<_>>>()?,
        None => candidates
            .iter()
            .map(|row| legacy(row, provider))
            .collect::<Option<Vec<_>>>()?,
    };
    let mut rows = BTreeMap::<_, ToolLogin>::new();
    if provider == ToolProvider::Antigravity
        && answer
            .get("unconfirmedSelectors")
            .and_then(Value::as_array)
            .is_some_and(|list| list.iter().any(|selector| selector == "discover"))
    {
        rows.insert(
            (None, Location::AntigravityCli),
            ToolLogin {
                account: None,
                location: Location::AntigravityCli,
                ends_at: None,
                changed_at: None,
                renewable: false,
            },
        );
    }
    for wire in items {
        let login = sanitize(wire, provider, now)?;
        let account = login.account.as_ref().map(|account| account.to_lowercase());
        rows.entry((account, login.location))
            .and_modify(|old| {
                old.ends_at = old.ends_at.zip(login.ends_at).map(|(a, b)| a.max(b));
                old.changed_at = old.changed_at.max(login.changed_at);
            })
            .or_insert(login);
    }
    Some(rows.into_values().collect())
}

fn save(engine: &Engine, host: &str, provider: ToolProvider, started_at: i64, read: Option<Read>) {
    let _ = analytics_cache::update(engine, &key(host, provider), |previous| {
        let mut inventory: ToolInventory = previous
            .and_then(|bytes| serde_json::from_slice(bytes).ok())
            .unwrap_or_default();
        inventory.attempted_at = inventory.attempted_at.max(started_at);
        if let Some(read) = read
            && inventory
                .last_read
                .as_ref()
                .is_none_or(|previous| read.started_at >= previous.started_at)
        {
            inventory.last_read = Some(read);
        }
        serde_json::to_vec(&inventory).ok()
    });
}

pub(crate) fn record(
    root: &Path,
    host: &str,
    provider: ToolProvider,
    started_at: i64,
    read: Option<Read>,
) {
    let Some(engine) =
        crate::analytics_storage::host(root).and_then(|host| host.analytics_engine())
    else {
        return;
    };
    save(&engine, host, provider, started_at, read);
}

pub(crate) fn load(root: &Path) -> BTreeMap<(String, &'static str), ToolInventory> {
    let Some(engine) =
        crate::analytics_storage::host(root).and_then(|host| host.analytics_engine())
    else {
        return BTreeMap::new();
    };
    read(&engine)
}

fn read(engine: &Engine) -> BTreeMap<(String, &'static str), ToolInventory> {
    let mut inventory = BTreeMap::new();
    let Some(hosts) = aac_status::computers::registry().as_object() else {
        return inventory;
    };
    let keys: Vec<_> = hosts
        .keys()
        .flat_map(|host| ToolProvider::ALL.map(|provider| key(host, provider)))
        .collect();
    let _ = analytics_cache::read_each(engine, &keys, |key, bytes| {
        if let Some((host, provider)) = key
            .strip_prefix("login-inventory/")
            .and_then(|rest| rest.split_once('/'))
            && let Some(provider) = ToolProvider::find(provider)
            && let Ok(snapshot) = serde_json::from_slice(bytes)
        {
            inventory.insert((host.to_owned(), provider.id()), snapshot);
        }
        Ok(())
    });
    inventory
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: i64 = 1_796_236_800_000;

    fn answer(rows: &[Value]) -> Value {
        json!({
            "version": 1, "action": "inventory",
            "candidates": vec![Value::Null; rows.len()],
            "loginInventory": rows
        })
    }

    #[test]
    fn a_codex_login_carries_the_end_of_its_login() {
        let rows = project(
            &answer(&[
                json!({"location":"codex-home", "endsAt":"2027-01-15T09:00:00.000Z",
                       "changedAt":null, "renewable":true}),
            ]),
            ToolProvider::Codex,
            NOW,
        )
        .expect("complete");
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].ends_at,
            date(Some("2027-01-15T09:00:00.000Z".into()))
        );
        let unknown = project(
            &answer(&[json!({"location":"codex-home", "renewable":true})]),
            ToolProvider::Codex,
            NOW,
        )
        .expect("complete");
        assert_eq!(unknown[0].ends_at, None);
    }

    #[test]
    fn a_login_the_tool_could_not_confirm_is_shown_as_unknown_beside_the_others() {
        let mut value = answer(&[json!({"location":"t3-home","account":"person@example.com"})]);
        value["unconfirmedSelectors"] = json!(["discover"]);
        let rows = project(&value, ToolProvider::Antigravity, NOW).expect("the others are listed");
        assert_eq!(rows.len(), 2);
        assert!(
            rows.iter()
                .any(|row| row.account.as_deref() == Some("person@example.com")),
            "the confirmed login is listed"
        );
        assert_eq!(
            rows.iter()
                .find(|row| row.location == Location::AntigravityCli)
                .and_then(|row| row.account.clone()),
            None,
            "the tool's own login is listed with no account"
        );

        value["unconfirmedSelectors"] = json!([]);
        let rows = project(&value, ToolProvider::Antigravity, NOW).expect("one login listed");
        assert_eq!(rows.len(), 1, "an older agent names no unknown login");

        value["incompleteSelectors"] = json!(["discover"]);
        assert!(
            project(&value, ToolProvider::Antigravity, NOW).is_none(),
            "a store that could not be read still withholds the whole list"
        );
    }

    #[test]
    fn login_inventory_keeps_only_validated_presence_and_observable_dates() {
        let rows = project(
            &answer(&[
                json!({"location":"codex-home", "changedAt":"2026-12-01T15:15:00Z"}),
                json!({"location":"codex-home", "changedAt":"2026-12-02T00:15:00Z"}),
                json!({"location":"t3-home", "changedAt":"2200-01-01T00:00:00Z"}),
            ]),
            ToolProvider::Codex,
            NOW,
        )
        .expect("complete");
        assert_eq!(rows.len(), 2);
        assert!(rows[0].location == Location::CodexHome);
        assert_eq!(
            rows[0].changed_at,
            date(Some("2026-12-02T00:15:00Z".into()))
        );
        assert_eq!(rows[1].changed_at, None);
        assert!(
            project(
                &answer(&[json!({"location":"codex-home","unexpected":"private-marker"})]),
                ToolProvider::Codex,
                NOW
            )
            .is_none()
        );
        assert!(
            project(
                &answer(&[json!({"location":"other-file", "account":"unverified"})]),
                ToolProvider::Codex,
                NOW
            )
            .is_none()
        );
        let mut partial = answer(&[]);
        partial["incompleteSelectors"] = json!(["t3"]);
        assert!(project(&partial, ToolProvider::Codex, NOW).is_none());
    }

    #[test]
    fn login_inventory_keeps_a_success_across_restart_and_failed_or_older_attempts() {
        let directory = tempfile::tempdir().expect("fixture directory");
        let open =
            || Engine::open(directory.path(), Default::default(), vec![]).expect("fixture store");
        let engine = open();
        let provider = ToolProvider::Codex;
        let host = "odroid";
        let fixture = |started_at, read_at| Read {
            started_at,
            read_at,
            rows: vec![ToolLogin {
                account: None,
                location: Location::T3Home,
                ends_at: None,
                changed_at: None,
                renewable: false,
            }],
        };

        save(&engine, host, provider, NOW + 40, None);
        save(&engine, host, provider, NOW, Some(fixture(NOW, NOW + 10)));
        save(
            &engine,
            host,
            provider,
            NOW - 10,
            Some(fixture(NOW - 10, NOW - 5)),
        );
        engine.close().expect("close");
        drop(engine);
        let engine = open();
        let stored = read(&engine);
        let snapshot = stored
            .get(&(host.to_owned(), provider.id()))
            .expect("snapshot");
        let latest = snapshot.last_read.as_ref().expect("kept earlier success");
        assert_eq!(snapshot.attempted_at, NOW + 40);
        assert_eq!(latest.read_at, NOW + 10);
        assert_eq!(latest.rows.len(), 1);
        let bytes = analytics_cache::get(&engine, &key(host, provider))
            .expect("read")
            .expect("cache");
        let text = std::str::from_utf8(&bytes).expect("stored JSON");
        assert!(
            !["candidates", "locator", "revision", "private-marker"]
                .iter()
                .any(|word| text.contains(word))
        );

        save(
            &engine,
            host,
            provider,
            NOW + 50,
            Some(Read {
                started_at: NOW + 50,
                read_at: NOW + 60,
                rows: Vec::new(),
            }),
        );
        let stored = read(&engine);
        let snapshot = stored
            .get(&(host.to_owned(), provider.id()))
            .expect("snapshot");
        assert_eq!(snapshot.attempted_at, NOW + 50);
        assert!(snapshot.last_read.as_ref().expect("read").rows.is_empty());
    }

    #[test]
    fn login_inventory_on_an_older_agent_preserves_an_uncertain_location() {
        let old = json!({"version":1,"action":"inventory","candidates":[
            {"selectors":["discover"],"identity":{"kind":"cursor-subject"}}
        ]});
        let rows = project(&old, ToolProvider::Cursor, NOW).expect("legacy read");
        assert_eq!(rows.len(), 1);
        assert!(rows[0].location == Location::Unpublished);
        assert!(rows[0].changed_at.is_none());
    }

    fn list_with_a_home_named_unreadable(named: bool) -> Option<usize> {
        let mut answered = answer(&[json!({"location":"t3-home"})]);
        answered["unreadable"] = if named {
            json!(["d".repeat(64)])
        } else {
            json!([])
        };
        project(&answered, ToolProvider::Codex, NOW).map(|rows| rows.len())
    }

    #[test]
    fn list_one_unreadable_home_keeps_the_other_logins_listed() {
        assert_eq!(list_with_a_home_named_unreadable(true), Some(1));
    }

    #[test]
    fn list_neighbour_every_home_was_read() {
        assert_eq!(list_with_a_home_named_unreadable(false), Some(1));
    }
}
