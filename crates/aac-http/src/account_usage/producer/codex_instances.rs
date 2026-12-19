use super::{inventory_complete, rows, valid_candidate};
use aac_files::login_rollback::{CodexPin, Switch};
use aac_views::antigravity::display_text;
use serde_json::{Value, json};
use std::{borrow::Cow, collections::BTreeMap};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Saved,
    Instance(BTreeMap<String, CodexPin>),
    Damaged,
}

pub(super) fn mode(read: Option<Result<Option<Switch>, aac_core::Failure>>) -> Mode {
    match read {
        Some(Ok(None)) => Mode::Saved,
        Some(Ok(Some(switch))) => switch.codex.map_or(Mode::Saved, Mode::Instance),
        _ => Mode::Damaged,
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Unavailable {
    Damaged,
    Unpinned,
    PinOnly,
    NotListed,
    NoLogin,
    FallbackListUnreadable,
    FallbackComputersUnreadable(Vec<String>),
    NotListedThen(Box<Unavailable>),
    RouteRefused(aac_status::computers::RouteRefusal),
}

impl Unavailable {
    fn message(&self) -> Cow<'static, str> {
        let message = match self {
            Unavailable::Damaged => {
                "The Central Logins switch file cannot be read, so no Codex login is read."
            }
            Unavailable::Unpinned => {
                "This profile has no step-3 account pin in logins-step3.json, so no login is read for it."
            }
            Unavailable::PinOnly => {
                "Pinned in step 3 but missing from the profile list. Repair it through Add account or remove it."
            }
            Unavailable::NotListed => "The Codex logins on this computer could not be listed.",
            Unavailable::NoLogin => {
                "No T3 Codex instance on this computer is signed in to this account."
            }
            Unavailable::FallbackListUnreadable => {
                "The list of fallback computers for Codex could not be read."
            }
            Unavailable::FallbackComputersUnreadable(computers) => {
                return format!(
                    "Codex logins could not be checked on these fallback computers: {}.",
                    computers.join(", ")
                )
                .into();
            }
            Unavailable::NotListedThen(then) => {
                return format!("{} {}", Unavailable::NotListed.message(), then.message()).into();
            }
            Unavailable::RouteRefused(reason) => reason.message(),
        };
        message.into()
    }

    pub(super) fn after_unlisted_primary(self) -> Unavailable {
        match self {
            Unavailable::NoLogin => Unavailable::NotListed,
            then => Unavailable::NotListedThen(Box::new(then)),
        }
    }

    pub(super) fn may_show_last_good(&self) -> bool {
        matches!(
            self,
            Unavailable::NotListed
                | Unavailable::NotListedThen(_)
                | Unavailable::FallbackListUnreadable
                | Unavailable::FallbackComputersUnreadable(_)
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Grade {
    Failed,
    Rejected,
    Refused,
    Stale,
    Fresh,
}

const PASSING_FAILURES: &[&str] = &[
    "rate_limited",
    "network_error",
    "provider_error",
    "busy",
    "unavailable",
    "invalid_response",
    "error",
    "local_storage_error",
    "source_changed",
];

pub(super) fn grade(sample: Option<&Value>, failure: Option<&str>) -> Grade {
    let status = sample.and_then(|reading| reading["status"].as_str());
    let measured = sample.is_some_and(|reading| {
        rows::stamp(&reading["sampledAt"]).is_some()
            && !rows::windows(&reading["windows"], 256).is_empty()
    });
    if failure == Some("needs_sign_in") || status == Some("needs_sign_in") {
        Grade::Refused
    } else if failure.is_none() && status == Some("ok") && measured {
        Grade::Fresh
    } else if matches!(status, Some("ok" | "cached")) && measured {
        Grade::Stale
    } else if failure.is_none_or(|code| PASSING_FAILURES.contains(&code)) {
        Grade::Failed
    } else {
        Grade::Rejected
    }
}

pub(super) struct LastGood {
    reading: Value,
    shown: Value,
    host: Option<(String, String)>,
}

pub(super) fn last_good_record(
    key: &str,
    pin: &CodexPin,
    login: &Value,
    reading: &Value,
    host: Option<(&str, &str)>,
) -> Value {
    json!({
        "version":1,"key":key,
        "identity":{"kind":"codex-principal-v1","key":pin.identity},
        "primary":null,
        "saved":{
            "reading":reading,
            "shown":{"email":login["email"],"plan":login["plan"]},
            "host":host.map(|(id, label)| json!({"id":id,"label":label}))
        },
        "nextAttempt":0
    })
}

pub(super) fn last_good(record: Option<Value>, key: &str, pin: &CodexPin) -> Option<LastGood> {
    let record = record?;
    let saved = &record["saved"];
    let matches = record["version"] == 1
        && record["key"] == key
        && record["identity"]["kind"] == "codex-principal-v1"
        && record["identity"]["key"] == pin.identity.as_str()
        && grade(Some(&saved["reading"]), None) == Grade::Fresh;
    if !matches {
        return None;
    }
    let host = match &saved["host"] {
        Value::Null => None,
        host => Some((
            display_text(Some(&host["id"]), 64)?,
            display_text(Some(&host["label"]), 96)?,
        )),
    };
    let mut reading = saved["reading"].clone();
    reading["status"] = json!("cached");
    Some(LastGood {
        reading,
        shown: json!({
            "email":rows::email(&saved["shown"]["email"]).unwrap_or_else(|| pin.email.clone()),
            "plan":saved["shown"]["plan"]
        }),
        host,
    })
}

pub(super) fn from_computer(row: &mut Value, id: &str, label: &str) {
    row["source"] = json!(format!("Codex T3 login on {label}"));
    row["host"] = json!(id);
    row["hostLabel"] = json!(label);
}

fn selectors(row: &Value) -> impl Iterator<Item = &str> {
    row["selectors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

fn tool_owned(row: &Value) -> bool {
    selectors(row).any(|s| s == "t3" || s == "discover")
        && selectors(row).all(|s| !s.starts_with("codex-profile:") || s == "codex-profile:default")
}

pub(super) fn display_labels(computers: Vec<(String, String)>) -> Vec<(String, String)> {
    let shown: Vec<String> = computers
        .iter()
        .map(|(id, label)| match label.trim() {
            "" => id.clone(),
            label => label.to_owned(),
        })
        .collect();
    computers
        .into_iter()
        .zip(&shown)
        .map(|((id, _), name)| {
            let repeated = shown.iter().filter(|other| *other == name).count() > 1;
            let label = if repeated && *name != id {
                format!("{name} ({id})")
            } else {
                name.clone()
            };
            (id, label)
        })
        .collect()
}

pub(super) fn own_login<'a>(
    inventory: &'a Option<Value>,
    pin: &CodexPin,
) -> Result<&'a Value, Unavailable> {
    if !inventory_complete(inventory, "t3") || !inventory_complete(inventory, "discover") {
        return Err(Unavailable::NotListed);
    }
    inventory
        .as_ref()
        .and_then(|raw| raw["candidates"].as_array())
        .into_iter()
        .flatten()
        .filter(|row| {
            tool_owned(row)
                && valid_candidate(row, "codex")
                && row["identity"]["kind"] == "codex-principal-v1"
                && row["identity"]["key"] == pin.identity.as_str()
        })
        .min_by(|a, b| a["locator"].as_str().cmp(&b["locator"].as_str()))
        .ok_or(Unavailable::NoLogin)
}

pub(super) fn active<'a>(
    inventory: &Option<Value>,
    pins: &BTreeMap<String, CodexPin>,
    profiles: impl Iterator<Item = (&'a str, &'a str)>,
) -> Option<String> {
    let own = inventory
        .as_ref()?
        .get("candidates")?
        .as_array()?
        .iter()
        .find(|row| selectors(row).any(|s| s == "discover") && valid_candidate(row, "codex"))?;
    profiles
        .filter(|(name, _)| {
            pins.get(*name)
                .is_some_and(|pin| own["identity"]["key"] == pin.identity.as_str())
        })
        .max_by(|a, b| a.1.cmp(b.1))
        .map(|(name, _)| name.to_owned())
}

const SOURCE: &str = "Codex T3 login on Ubuntu";

pub(super) fn unavailable_row(
    name: &str,
    why: Unavailable,
    pin: Option<&CodexPin>,
    display: Option<&str>,
) -> Value {
    let shown = json!({"email": pin.map(|p| p.email.as_str()), "plan": null});
    let mut row = rows::codex(name, false, false, Some(&shown), None, None, display);
    row["source"] = json!(SOURCE);
    row["message"] = json!(why.message());
    row
}

pub(super) fn last_good_row(
    name: &str,
    active: bool,
    cached: &LastGood,
    display: Option<&str>,
) -> Value {
    let mut row = rows::codex(
        name,
        active,
        false,
        Some(&cached.shown),
        Some(&cached.reading),
        None,
        display,
    );
    row["source"] = json!(SOURCE);
    if let Some((id, label)) = &cached.host {
        from_computer(&mut row, id, label);
    }
    row
}

pub(super) fn read_row(
    name: &str,
    active: bool,
    login: &Value,
    sample: Option<&Value>,
    failure: Option<&str>,
    display: Option<&str>,
) -> Value {
    let refused = failure == Some("needs_sign_in")
        || sample.is_some_and(|reading| reading["status"] == "needs_sign_in");
    let mut row = rows::codex(name, active, refused, Some(login), sample, None, display);
    row["source"] = json!(SOURCE);
    if refused {
        row["message"] =
            json!("OpenAI refused this T3 instance's Codex login; sign in again in that instance.");
    }
    row
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UnpinnedCodexCandidate {
    pub identity: String,
    pub email: String,
    pub plan: Option<String>,
    pub host: String,
    pub host_label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pinned_name: Option<String>,
}

pub(crate) fn collect_unpinned_from_inventory(
    inventory: &Option<Value>,
    pins: &BTreeMap<String, CodexPin>,
    existing_emails: &[String],
    host: &str,
    host_label: &str,
    seen: &mut BTreeMap<String, (String, UnpinnedCodexCandidate)>,
) -> bool {
    if !inventory_complete(inventory, "t3") || !inventory_complete(inventory, "discover") {
        return false;
    }
    let Some(rows) = inventory
        .as_ref()
        .and_then(|raw| raw["candidates"].as_array())
    else {
        return false;
    };
    for row in rows {
        if !tool_owned(row)
            || !valid_candidate(row, "codex")
            || row["identity"]["kind"] != "codex-principal-v1"
        {
            continue;
        }
        let Some(identity) = row["identity"]["key"]
            .as_str()
            .filter(|s| aac_files::login_rollback::valid_codex_identity(s))
        else {
            continue;
        };
        let Some(email) = row["email"]
            .as_str()
            .map(str::trim)
            .filter(|e| aac_files::login_rollback::valid_codex_email(e))
        else {
            continue;
        };
        let Some(locator) = row["locator"].as_str() else {
            continue;
        };
        if pins
            .values()
            .any(|pin| pin.identity == identity || pin.email.eq_ignore_ascii_case(email))
            || existing_emails
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(email))
        {
            continue;
        }
        let plan = row["plan"]
            .as_str()
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(str::to_owned);
        let replace = seen
            .get(identity)
            .is_none_or(|(cur_loc, _)| locator < cur_loc.as_str());
        if replace {
            seen.insert(
                identity.to_owned(),
                (
                    locator.to_owned(),
                    UnpinnedCodexCandidate {
                        identity: identity.to_owned(),
                        email: email.to_owned(),
                        plan,
                        host: host.to_owned(),
                        host_label: host_label.to_owned(),
                        pinned_name: None,
                    },
                ),
            );
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(c: char) -> String {
        c.to_string().repeat(64)
    }

    fn login(selectors: &[&str], identity: char, locator: char, email: &str) -> Value {
        json!({"locator":key(locator),"selectors":selectors,
            "identity":{"kind":"codex-principal-v1","key":key(identity)},
            "revision":key('c'),"email":email,"plan":"plus"})
    }

    fn pin(identity: char) -> CodexPin {
        CodexPin {
            identity: key(identity),
            email: "work@example.test".into(),
        }
    }

    fn inventory(rows: Vec<Value>) -> Option<Value> {
        Some(json!({"version":1,"action":"inventory","candidates":rows}))
    }

    #[test]
    fn reads_the_t3_instance_login_with_the_pinned_identity() {
        let found = inventory(vec![
            login(&["codex-profile:work"], 'a', '1', "work@example.test"),
            login(&["t3"], 'a', '7', "work@example.test"),
            login(&["t3"], 'a', '5', "work@example.test"),
        ]);
        let chosen = own_login(&found, &pin('a')).expect("the T3 login");
        assert_eq!(
            chosen["locator"],
            key('5'),
            "lowest locator of the T3 logins"
        );
        assert_eq!(chosen["selectors"], json!(["t3"]));
    }

    #[test]
    fn a_saved_copy_is_never_used_and_no_login_is_unavailable() {
        let saved = inventory(vec![
            login(&["codex-profile:work"], 'a', '1', "work@example.test"),
            login(&["codex-profile:work", "t3"], 'a', '2', "work@example.test"),
        ]);
        assert_eq!(
            own_login(&saved, &pin('a')),
            Err(Unavailable::NoLogin),
            "a saved copy is never read"
        );
        let row = unavailable_row(
            "work",
            Unavailable::NoLogin,
            Some(&pin('a')),
            Some("My Work"),
        );
        assert_eq!(row["status"], "unavailable");
        assert_eq!(row["label"], "My Work");
        assert_eq!(row["windows"], json!([]));
        assert_eq!(row["email"], "work@example.test");
        assert_eq!(row["source"], SOURCE);
        assert_eq!(
            row["message"],
            "No T3 Codex instance on this computer is signed in to this account."
        );
        assert!(row["fetchedAt"].is_null(), "no invented reading");
    }

    #[test]
    fn another_accounts_login_is_refused() {
        let other = inventory(vec![login(&["t3"], 'b', '1', "work@example.test")]);
        assert_eq!(own_login(&other, &pin('a')), Err(Unavailable::NoLogin));
        let mut wrong_kind = login(&["t3"], 'a', '1', "work@example.test");
        wrong_kind["identity"]["kind"] = json!("claude-account-org-v1");
        assert_eq!(
            own_login(&inventory(vec![wrong_kind]), &pin('a')),
            Err(Unavailable::NoLogin)
        );
    }

    #[test]
    fn the_computers_own_codex_login_counts_and_marks_active() {
        let found = inventory(vec![login(
            &["codex-profile:default", "discover"],
            'a',
            '1',
            "work@example.test",
        )]);
        assert!(own_login(&found, &pin('a')).is_ok());
        let pins = BTreeMap::from([
            ("work".to_owned(), pin('a')),
            ("gmail".to_owned(), pin('b')),
        ]);
        let profiles = [("work", "2026-11-01"), ("gmail", "2026-11-20")];
        assert_eq!(
            active(&found, &pins, profiles.into_iter()),
            Some("work".into())
        );
    }

    #[test]
    fn unlisted_damaged_or_unpinned_read_nothing() {
        assert_eq!(own_login(&None, &pin('a')), Err(Unavailable::NotListed));
        let partial = Some(json!({"version":1,"action":"inventory","candidates":[],
            "incompleteSelectors":["t3"]}));
        assert_eq!(own_login(&partial, &pin('a')), Err(Unavailable::NotListed));
        let failed = aac_core::Failure::new(aac_core::Cause::Damaged, "bad");
        assert_eq!(mode(Some(Err(failed))), Mode::Damaged);
        assert_eq!(mode(None), Mode::Damaged);
        assert_eq!(mode(Some(Ok(None))), Mode::Saved);
        let row = unavailable_row("work", Unavailable::Unpinned, None, None);
        assert_eq!(row["status"], "unavailable");
        assert!(row["email"].is_null());
    }

    #[test]
    fn a_rejected_instance_login_says_so() {
        let chosen = login(&["t3"], 'a', '1', "work@example.test");
        let row = read_row("work", false, &chosen, None, Some("needs_sign_in"), None);
        assert_eq!(row["label"], "work");
        assert_eq!(row["status"], "needs_sign_in");
        assert!(
            row["message"]
                .as_str()
                .unwrap_or_default()
                .contains("T3 instance")
        );
        let sample = json!({"status":"ok","windows":[{"key":"five_hour","label":"5h","usedPercent":24.0,
            "remainingPercent":76.0,"resetAt":"2026-11-27T20:00:00.000Z","windowMinutes":300}],
            "fetchedAt":"2026-11-27T18:00:00.000Z","sampledAt":"2026-11-27T18:00:00.000Z"});
        let row = read_row("work", true, &chosen, Some(&sample), None, None);
        assert_eq!(row["status"], "ok");
        assert_eq!(row["isActive"], true);
        assert_eq!(row["source"], SOURCE);
    }

    #[test]
    fn collect_unpinned_filters_pinned_identities_and_existing_emails() {
        let found = Some(json!({
            "version": 1,
            "action": "inventory",
            "incompleteSelectors": [],
            "candidates": [
                login(&["t3"], 'a', '1', "pinned@example.test"),
                login(&["t3"], 'b', '2', "existing@example.test"),
                login(&["t3"], 'c', '3', "fresh@example.test"),
                login(&["t3"], 'c', '1', "fresh@example.test"),
                login(&["codex-profile:legacy"], 'd', '4', "non-t3@example.test"),
            ]
        }));
        let pins = BTreeMap::from([("pinned".to_owned(), pin('a'))]);
        let existing_emails = vec!["EXISTING@example.test".to_owned()];
        let mut seen = BTreeMap::new();
        assert!(collect_unpinned_from_inventory(
            &found,
            &pins,
            &existing_emails,
            "ubuntu",
            "Ubuntu VM",
            &mut seen,
        ));
        assert_eq!(seen.len(), 1);
        let (loc, cand) = seen.get(&"c".repeat(64)).expect("fresh candidate");
        assert_eq!(loc, &"1".repeat(64));
        assert_eq!(cand.email, "fresh@example.test");
        assert_eq!(cand.host, "ubuntu");
        assert_eq!(cand.host_label, "Ubuntu VM");
    }

    #[test]
    fn collect_unpinned_returns_false_on_incomplete_t3_or_discover_inventory() {
        let pins = BTreeMap::new();
        for missing in ["t3", "discover"] {
            let found = Some(json!({
                "version": 1,
                "action": "inventory",
                "incompleteSelectors": [missing],
                "candidates": [login(&["t3"], 'c', '1', "fresh@example.test")]
            }));
            let mut seen = BTreeMap::new();
            assert!(!collect_unpinned_from_inventory(
                &found,
                &pins,
                &[],
                "ubuntu",
                "Ubuntu VM",
                &mut seen,
            ));
            assert!(seen.is_empty());
        }
        let mut seen = BTreeMap::new();
        assert!(!collect_unpinned_from_inventory(
            &None,
            &pins,
            &[],
            "ubuntu",
            "Ubuntu VM",
            &mut seen,
        ));
    }

    #[test]
    fn unpinned_and_pin_only_unavailable_rows_match_actual_state_without_invented_usage() {
        let unpinned = unavailable_row("work", Unavailable::Unpinned, None, None);
        assert_eq!(unpinned["status"], "unavailable");
        assert!(
            unpinned["message"]
                .as_str()
                .expect("message")
                .contains("no step-3 account pin")
        );
        assert!(
            !unpinned["message"]
                .as_str()
                .expect("message")
                .contains("saved copy was retired")
        );

        let pin = CodexPin {
            identity: key('b'),
            email: "team@example.test".into(),
        };
        let pin_only = unavailable_row("team", Unavailable::PinOnly, Some(&pin), None);
        assert_eq!(pin_only["id"], "codex:team");
        assert_eq!(pin_only["label"], "team");
        assert_eq!(pin_only["email"], "team@example.test");
        assert!(pin_only["plan"].is_null());
        assert_eq!(pin_only["status"], "unavailable");
        assert_eq!(pin_only["windows"], json!([]));
        assert!(pin_only["fetchedAt"].is_null());
        assert!(pin_only["sampledAt"].is_null());
        assert_eq!(pin_only["capabilities"]["codexProfile"], "team");
        assert!(
            pin_only["message"]
                .as_str()
                .expect("message")
                .contains("Pinned in step 3 but missing from the profile list")
        );
    }
}
