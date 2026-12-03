//! Central Logins step 3: a profile left on a delivered static Claude token is healthy, not read as
//! "not readable on this machine".
//!
//! The switch (`<CCS dir>/logins-step3.json`) cuts Claude renewal to one computer. Every other
//! computer keeps running on the `setup-token` delivered into each profile's `settings.json`, and its
//! OAuth sign-in files were moved into `~/.ccs/disabled-rollback`. The sign-in scan there can only
//! report that the sign-in file is gone, so it reports the token's fingerprint beside that row and
//! [`Static`] answers which delivered login that fingerprint is: the account the owner delivered it
//! for and the end they gave, both read from the delivery registry. No token is read here, and a row
//! with no token the registry names is left exactly as the scan reported it.
use aac_views::logins::StaticToken;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

/// The delivered login a profile's token fingerprint names: the account it was delivered for and the
/// end the owner gave, both as the delivery registry keeps them.
pub(crate) fn token(account: &str, ends_at: Option<&str>) -> StaticToken {
    StaticToken {
        account: account.to_owned(),
        ends_at: ends_at.map(str::to_owned),
        ends_ms: ends_at.and_then(aac_num::ecma::parse_instant),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Delivered {
    pub(crate) token: StaticToken,
    pub(crate) end_read: bool,
}

const END_NOT_READ: &str = "end of the delivered token not read on this computer";
const REGISTRY_UNREADABLE: &str = "login registry could not be read";

/// What step 3 changes for sign-in health: which computer still renews, and which delivered token
/// each computer holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Static {
    /// The computer the switch keeps renewing. `None`: every computer renews, or the switch cannot
    /// be read here, so no row is ever read as a static token.
    renewal_host: Option<String>,
    /// `(computer, fingerprint)` -> the delivered login.
    logins: BTreeMap<(String, String), Delivered>,
    registry_unreadable: bool,
}

impl Static {
    /// No switch read: every computer renews and nothing is projected.
    pub fn off() -> Self {
        Self::default()
    }

    /// Read the switch and the delivery registry under the boot root. A switch that is absent is
    /// off; one that is damaged projects nothing either, because it is not a switch the renewal
    /// runner would obey.
    pub fn read(ccs: &Path) -> Self {
        let Ok(Some(switch)) = aac_files::login_rollback::read_switch(ccs) else {
            return Self::off();
        };
        let Some(renewal_host) = switch.claude_renewal_host else {
            return Self::off();
        };
        let logins = crate::public_auth::native_owners::static_claude_logins(ccs);
        Self {
            renewal_host: Some(renewal_host),
            registry_unreadable: logins.is_none(),
            logins: logins.unwrap_or_default(),
        }
    }

    fn registry_unreadable_on(&self, computer: &str) -> bool {
        self.registry_unreadable
            && self
                .renewal_host
                .as_deref()
                .is_some_and(|host| host != computer)
    }

    /// The delivered login a computer's profile is on, or `None` when this computer renews its own
    /// sign-ins, the switch is off, or the registry does not name that fingerprint there.
    pub fn login(&self, computer: &str, fingerprint: &str) -> Option<&Delivered> {
        let host = self.renewal_host.as_ref()?;
        if host == computer {
            return None;
        }
        self.logins
            .get(&(computer.to_string(), fingerprint.to_string()))
    }

    /// Test the projection on a switch and a token set this test wrote.
    #[cfg(test)]
    pub fn new(renewal_host: &str, logins: &[(&str, &str, &str, Option<&str>)]) -> Self {
        Self {
            renewal_host: Some(renewal_host.to_owned()),
            logins: logins
                .iter()
                .map(|(computer, fingerprint, account, ends_at)| {
                    (
                        ((*computer).to_owned(), (*fingerprint).to_owned()),
                        Delivered {
                            token: token(account, *ends_at),
                            end_read: true,
                        },
                    )
                })
                .collect(),
            registry_unreadable: false,
        }
    }
}

/// The delivered account without the provider prefix the registry keys it by (`claude:me` -> `me`),
/// because every surface already says which provider the row is.
fn account_word<'a>(row: &Value, account: &'a str) -> &'a str {
    let prefix = format!("{}:", row["provider"].as_str().unwrap_or(""));
    account.strip_prefix(&prefix).unwrap_or(account)
}

/// The published rows, with every profile the switch left on a delivered static token read as that
/// token: its end, its account, and nothing to renew. A token the owner dated in the past is an
/// ended sign-in with its real end, never a healthy row.
pub fn project(rows: Vec<Value>, stat: &Static, now: i64) -> Vec<Value> {
    use crate::public_auth::native_owners::{DELIVERED_DAY_MS, DELIVERED_EXPIRING_DAYS};
    rows.into_iter()
        .map(|row| {
            if row["settingsWarning"].as_str() == Some(aac_files::claude_settings::UNSAFE_ERROR) {
                return row;
            }
            let (Some(computer), Some(fingerprint)) = (
                row["machine"]
                    .as_str()
                    .or_else(|| row["platform"].as_str())
                    .filter(|name| !name.is_empty()),
                row["staticToken"]
                    .as_str()
                    .filter(|token| !token.is_empty()),
            ) else {
                return row;
            };
            if stat.registry_unreadable_on(computer) {
                let mut row = row;
                row["state"] = json!("unavailable");
                row["accessExpiresAt"] = Value::Null;
                row["refreshExpiresAt"] = Value::Null;
                row["loggedOutAt"] = Value::Null;
                row["error"] = json!(REGISTRY_UNREADABLE);
                if let Some(fields) = row.as_object_mut() {
                    fields.remove("autoRenew");
                    fields.remove("renewFrom");
                }
                return row;
            }
            let Some(login) = stat.login(computer, fingerprint) else {
                return row;
            };
            let mut row = row;
            let ends_at = login.token.ends_at.as_deref().filter(|_| login.end_read);
            let ends_ms = login.token.ends_ms.filter(|_| login.end_read);
            row["state"] = json!(match (login.end_read, ends_ms) {
                (false, _) => "unavailable",
                (true, Some(at)) if at <= now => "logged_out",
                (true, Some(at)) if at - now < DELIVERED_DAY_MS => "critical",
                (true, Some(at)) if (at - now) / DELIVERED_DAY_MS <= DELIVERED_EXPIRING_DAYS => {
                    "warn"
                }
                (true, _) => "ok",
            });
            row["accessExpiresAt"] = Value::Null;
            row["refreshExpiresAt"] = Value::Null;
            row["loggedOutAt"] = json!(ends_at);
            row["account"] = json!(account_word(&row, &login.token.account));
            row["renewedBy"] = json!("none");
            if let Some(fields) = row.as_object_mut() {
                fields.remove("error");
                fields.remove("autoRenew");
                fields.remove("renewFrom");
                if !login.end_read {
                    fields.insert("error".into(), json!(END_NOT_READ));
                }
            }
            row
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const TOKEN: &str = "sha256:b5d781900a1859d1";
    const AT: i64 = 1_800_000_000_000;

    fn stat() -> Static {
        Static::new(
            "ubuntu",
            &[(
                "mac",
                TOKEN,
                "claude:jmtashjian",
                Some("2027-11-29T00:00:00Z"),
            )],
        )
    }

    fn row(machine: &str, name: &str, state: &str) -> Value {
        json!({
            "name": name, "provider": "claude", "platform": machine, "machine": machine,
            "accessExpiresAt": null, "refreshExpiresAt": null, "loggedOutAt": null,
            "state": state, "fixCommand": "", "staticToken": TOKEN,
            "error": "credentials file missing or unreadable"
        })
    }

    #[test]
    fn a_profile_on_a_delivered_token_reads_as_that_token() {
        let rows = project(vec![row("mac", "party", "unavailable")], &stat(), AT);
        assert_eq!(
            rows,
            vec![json!({
                "name": "party", "provider": "claude", "platform": "mac", "machine": "mac",
                "accessExpiresAt": null, "refreshExpiresAt": null,
                "loggedOutAt": "2027-11-29T00:00:00Z", "state": "ok", "fixCommand": "",
                "staticToken": TOKEN, "account": "jmtashjian", "renewedBy": "none"
            })]
        );
    }

    #[test]
    fn the_renewal_host_keeps_its_own_reading() {
        let rows = project(vec![row("ubuntu", "default", "ok")], &stat(), AT);
        assert_eq!(rows[0]["state"], "ok");
        assert!(rows[0].get("renewedBy").is_none());
        assert_eq!(rows[0]["staticToken"], TOKEN);
    }

    #[test]
    fn a_computer_with_no_delivered_token_keeps_its_reading() {
        let rows = project(vec![row("nas1", "party", "unavailable")], &stat(), AT);
        assert_eq!(rows[0]["state"], "unavailable");
        assert_eq!(
            rows[0]["error"], "credentials file missing or unreadable",
            "the real reason survives"
        );
    }

    #[test]
    fn a_token_the_owner_dated_in_the_past_reads_as_ended() {
        let past = Static::new(
            "ubuntu",
            &[("mac", TOKEN, "claude:me", Some("2026-11-29T00:00:00Z"))],
        );
        let rows = project(vec![row("mac", "me", "unavailable")], &past, AT);
        assert_eq!(rows[0]["state"], "logged_out");
        assert_eq!(rows[0]["loggedOutAt"], "2026-11-29T00:00:00Z");
        assert_eq!(rows[0]["account"], "me");
    }

    #[test]
    fn a_token_nobody_dated_is_still_healthy() {
        let open = Static::new("ubuntu", &[("mac", TOKEN, "claude:me", None)]);
        let rows = project(vec![row("mac", "me", "unavailable")], &open, AT);
        assert_eq!(rows[0]["state"], "ok");
        assert_eq!(rows[0]["loggedOutAt"], Value::Null);
    }

    #[test]
    fn holder_end_a_token_whose_end_this_computer_never_reported_is_not_healthy() {
        let mut unread = stat();
        for login in unread.logins.values_mut() {
            login.end_read = false;
        }
        let rows = project(vec![row("mac", "party", "unavailable")], &unread, AT);
        assert_eq!(rows[0]["state"], "unavailable");
        assert_eq!(rows[0]["loggedOutAt"], Value::Null);
        assert_eq!(rows[0]["account"], "jmtashjian");
        assert_eq!(rows[0]["renewedBy"], "none");
        assert_eq!(rows[0]["error"], END_NOT_READ);
        assert_eq!(rows[0]["staticToken"], TOKEN);
        let rows = project(vec![row("mac", "party", "ok")], &unread, AT * 2);
        assert_eq!(
            rows[0]["state"], "unavailable",
            "never ended on an unread end"
        );
    }

    #[test]
    fn the_switch_off_changes_nothing() {
        let rows = vec![row("mac", "party", "unavailable")];
        assert_eq!(project(rows.clone(), &Static::off(), AT), rows);
    }

    #[test]
    fn a_row_without_a_token_is_left_alone() {
        let mut plain = row("mac", "me", "unavailable");
        plain.as_object_mut().unwrap().remove("staticToken");
        let rows = project(vec![plain.clone()], &stat(), AT);
        assert_eq!(rows, vec![plain]);
    }

    #[test]
    fn a_token_ending_soon_warns_by_the_delivered_login_thresholds() {
        let at = |ends: &str| {
            let soon = Static::new("ubuntu", &[("mac", TOKEN, "claude:me", Some(ends))]);
            project(vec![row("mac", "me", "unavailable")], &soon, AT)[0]["state"].clone()
        };
        assert_eq!(at("2027-01-15T10:00:00Z"), "critical");
        assert_eq!(at("2027-01-18T08:00:00Z"), "warn");
        assert_eq!(at("2027-02-14T09:00:00Z"), "warn");
        assert_eq!(at("2027-02-15T08:00:00Z"), "ok");
    }

    #[test]
    fn deep69_m1_an_unreadable_registry_marks_only_static_computers() {
        let unreadable = Static {
            renewal_host: Some("ubuntu".to_owned()),
            logins: BTreeMap::new(),
            registry_unreadable: true,
        };
        let rows = project(
            vec![row("ubuntu", "default", "ok"), row("mac", "party", "ok")],
            &unreadable,
            AT,
        );
        assert_eq!(rows[0]["state"], "ok");
        assert_eq!(rows[1]["state"], "unavailable");
        assert_eq!(rows[1]["error"], REGISTRY_UNREADABLE);
        assert_eq!(rows[1]["staticToken"], TOKEN);
    }

    #[test]
    fn r71_l1_unreadable_registry_clears_stamps_and_renewal_fields() {
        let unreadable = Static {
            renewal_host: Some("ubuntu".to_owned()),
            logins: BTreeMap::new(),
            registry_unreadable: true,
        };
        let dual = |machine: &str, name: &str| {
            json!({
                "name": name,
                "provider": "claude",
                "platform": machine,
                "machine": machine,
                "accessExpiresAt": "2027-01-01T00:00:00Z",
                "refreshExpiresAt": "2027-02-01T00:00:00Z",
                "loggedOutAt": "2027-02-01T00:00:00Z",
                "autoRenew": true,
                "renewFrom": "ubuntu",
                "state": "ok",
                "fixCommand": "",
                "staticToken": TOKEN
            })
        };
        let mut without_token = dual("mac", "plain");
        without_token.as_object_mut().unwrap().remove("staticToken");
        let rows = project(
            vec![
                dual("ubuntu", "default"),
                dual("mac", "party"),
                without_token.clone(),
            ],
            &unreadable,
            AT,
        );
        assert_eq!(rows[0]["state"], "ok");
        assert_eq!(rows[0]["accessExpiresAt"], "2027-01-01T00:00:00Z");
        assert_eq!(rows[0]["refreshExpiresAt"], "2027-02-01T00:00:00Z");
        assert_eq!(rows[0]["loggedOutAt"], "2027-02-01T00:00:00Z");
        assert_eq!(rows[0]["autoRenew"], true);
        assert_eq!(rows[0]["renewFrom"], "ubuntu");
        assert_eq!(rows[1]["state"], "unavailable");
        assert_eq!(rows[1]["error"], REGISTRY_UNREADABLE);
        assert_eq!(rows[1]["accessExpiresAt"], Value::Null);
        assert_eq!(rows[1]["refreshExpiresAt"], Value::Null);
        assert_eq!(rows[1]["loggedOutAt"], Value::Null);
        assert!(rows[1].get("autoRenew").is_none());
        assert!(rows[1].get("renewFrom").is_none());
        assert!(rows[1].get("account").is_none());
        assert!(rows[1].get("renewedBy").is_none());
        assert_eq!(rows[1]["staticToken"], TOKEN);
        assert_eq!(rows[2], without_token);
    }
}
