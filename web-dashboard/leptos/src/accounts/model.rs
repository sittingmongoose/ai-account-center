//! The Accounts & Settings view, version 4 (`public/accounts-view.mjs` `accountsViewModel`). Every word and every
//! enabled, refused or "coming" decision is made there; these types only read it. Text and lists read through
//! `nullable` (a `null` becomes empty), numbers stay strict.

use crate::api::Run;
use crate::dash::nullable;
use serde::{Deserialize, Serialize};

/// The version this page draws; any other is refused, not half-drawn (src/accounts.rs does the same).
pub const ACCOUNTS_VIEW_VERSION: u64 = 4;

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AccountsView {
    pub version: u64,
    /// The server dashboard's Central Logins step-3 state for Codex.
    pub logins_step3: bool,
    #[serde(deserialize_with = "nullable")]
    pub access_message: String,
    #[serde(deserialize_with = "nullable")]
    pub col_a: Vec<Provider>,
    #[serde(deserialize_with = "nullable")]
    pub col_b: Vec<Provider>,
    #[serde(deserialize_with = "nullable")]
    pub install: String,
    pub refresh: Refresh,
    pub timezone: TimeZone,
    pub cleanup: Cleanup,
    pub log_sources: LogSources,
    pub update: Update,
    pub signin: Signin,
    #[serde(deserialize_with = "nullable")]
    pub connection: Vec<Fact>,
    pub about: About,
}

/// One fixed action slot (`action()` in accounts-view.mjs). kind: button | icon | quiet | empty.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Action {
    #[serde(deserialize_with = "nullable")]
    pub kind: String,
    #[serde(deserialize_with = "nullable")]
    pub act: String,
    #[serde(deserialize_with = "nullable")]
    pub value: String,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    #[serde(deserialize_with = "nullable")]
    pub icon: String,
    #[serde(deserialize_with = "nullable")]
    pub platform: String,
    #[serde(deserialize_with = "nullable")]
    pub style: String,
    pub enabled: bool,
    pub coming: bool,
    pub refused: bool,
    pub busy: bool,
    #[serde(deserialize_with = "nullable")]
    pub tip: String,
    #[serde(deserialize_with = "nullable")]
    pub probe: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Provider {
    #[serde(deserialize_with = "nullable")]
    pub id: String,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    #[serde(deserialize_with = "nullable")]
    pub kind_label: String,
    #[serde(deserialize_with = "nullable")]
    pub kind_icon: String,
    pub count: u32,
    #[serde(deserialize_with = "nullable")]
    pub count_text: String,
    pub visible: bool,
    #[serde(deserialize_with = "nullable")]
    pub hidden_note: String,
    pub toggle_enabled: bool,
    #[serde(deserialize_with = "nullable")]
    pub toggle_tip: String,
    pub tray_visible: bool,
    pub tray_enabled: bool,
    pub tray_coming: bool,
    #[serde(deserialize_with = "nullable")]
    pub tray_tip: String,
    pub slots: u32,
    #[serde(deserialize_with = "nullable")]
    pub how: String,
    pub needs: bool,
    #[serde(deserialize_with = "nullable")]
    pub foot: Vec<Action>,
    #[serde(deserialize_with = "nullable")]
    pub empty: String,
    pub flow: Flow,
    #[serde(deserialize_with = "nullable")]
    pub trash: Vec<TrashRow>,
    #[serde(deserialize_with = "nullable")]
    pub rows: Vec<Row>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Row {
    #[serde(deserialize_with = "nullable")]
    pub id: String,
    #[serde(deserialize_with = "nullable")]
    pub provider: String,
    /// The heading: the account's name, else its email, else its label.
    #[serde(deserialize_with = "nullable")]
    pub email: String,
    /// The email line under a named account's heading, or empty.
    #[serde(deserialize_with = "nullable")]
    pub sub_email: String,
    #[serde(deserialize_with = "nullable")]
    pub meta: String,
    #[serde(deserialize_with = "nullable")]
    pub status: String,
    #[serde(deserialize_with = "nullable")]
    pub sampled: String,
    #[serde(deserialize_with = "nullable")]
    pub sampled_tip: String,
    #[serde(deserialize_with = "nullable")]
    pub src: String,
    #[serde(deserialize_with = "nullable")]
    pub src_sub: String,
    #[serde(deserialize_with = "nullable")]
    pub profile: String,
    /// The account's display name, as the dashboard row carries it (the rename seed).
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    /// Whether the row's name can be edited (the server PATCH supports this account kind).
    pub can_rename: bool,
    /// Whether the edit also offers an Email field: a registry account whose provider reports no email.
    pub can_email: bool,
    /// The email the owner typed for it (the Email field's seed), or empty.
    #[serde(deserialize_with = "nullable")]
    pub owner_email: String,
    #[serde(deserialize_with = "nullable")]
    pub actions: Vec<Action>,
    pub line: Line,
    pub gone: bool,
    pub shown_dash: bool,
    pub shown_tray: bool,
    pub dash_enabled: bool,
    pub tray_acct_enabled: bool,
    #[serde(deserialize_with = "nullable")]
    pub dash_tip: String,
    #[serde(deserialize_with = "nullable")]
    pub tray_acct_tip: String,
}

/// The line under a row: a remove or restore confirmation, a refusal, or a request in flight (`lineView`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Line {
    pub shown: bool,
    /// confirm | refuse | busy.
    #[serde(deserialize_with = "nullable")]
    pub kind: String,
    #[serde(deserialize_with = "nullable")]
    pub icon: String,
    #[serde(deserialize_with = "nullable")]
    pub lead: String,
    #[serde(deserialize_with = "nullable")]
    pub text: String,
    #[serde(deserialize_with = "nullable")]
    pub actions: Vec<Action>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TrashRow {
    #[serde(deserialize_with = "nullable")]
    pub id: String,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    #[serde(deserialize_with = "nullable")]
    pub sub: String,
    #[serde(deserialize_with = "nullable")]
    pub actions: Vec<Action>,
    pub line: Line,
}

/// The flow panel under a provider (`flowView`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Flow {
    pub open: bool,
    #[serde(deserialize_with = "nullable")]
    pub key: String,
    #[serde(deserialize_with = "nullable")]
    pub title: String,
    #[serde(deserialize_with = "nullable")]
    pub body: String,
    #[serde(deserialize_with = "nullable")]
    pub steps: Vec<String>,
    pub cur: u32,
    #[serde(deserialize_with = "nullable")]
    pub input_kind: String,
    #[serde(deserialize_with = "nullable")]
    pub input_label: String,
    #[serde(deserialize_with = "nullable")]
    pub input_placeholder: String,
    #[serde(deserialize_with = "nullable")]
    pub input_seed: String,
    pub input_password: bool,
    pub label_field: bool,
    pub code_shown: bool,
    #[serde(deserialize_with = "nullable")]
    pub code_url: String,
    #[serde(deserialize_with = "nullable")]
    pub code_text: String,
    #[serde(deserialize_with = "nullable")]
    pub code_expires: String,
    pub code_input: bool,
    #[serde(deserialize_with = "nullable")]
    pub waiting: String,
    #[serde(deserialize_with = "nullable")]
    pub done: String,
    #[serde(deserialize_with = "nullable")]
    pub error: String,
    #[serde(deserialize_with = "nullable")]
    pub error_body: String,
    #[serde(deserialize_with = "nullable")]
    pub note: String,
    #[serde(deserialize_with = "nullable")]
    pub actions: Vec<Action>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Choice {
    #[serde(deserialize_with = "nullable")]
    pub value: String,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Refresh {
    pub seconds: u32,
    pub known: bool,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TimeZone {
    #[serde(deserialize_with = "nullable")]
    pub value: String,
    #[serde(deserialize_with = "nullable")]
    pub options: Vec<String>,
    pub enabled: bool,
    pub busy: bool,
    #[serde(deserialize_with = "nullable")]
    pub tip: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Cleanup {
    pub auto: bool,
    pub enabled: bool,
    pub busy: bool,
    #[serde(deserialize_with = "nullable")]
    pub note: String,
    #[serde(deserialize_with = "nullable")]
    pub tip: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LogSource {
    #[serde(deserialize_with = "nullable")]
    pub id: String,
    #[serde(deserialize_with = "nullable")]
    pub tool: String,
    #[serde(deserialize_with = "nullable")]
    pub tool_label: String,
    #[serde(deserialize_with = "nullable")]
    pub host: String,
    #[serde(deserialize_with = "nullable")]
    pub host_label: String,
    #[serde(deserialize_with = "nullable")]
    pub path: String,
    #[serde(deserialize_with = "nullable")]
    pub mapping: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Tool {
    #[serde(deserialize_with = "nullable")]
    pub tool: String,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LogSources {
    pub nonce: u64,
    #[serde(deserialize_with = "nullable")]
    pub sources: Vec<LogSource>,
    #[serde(deserialize_with = "nullable")]
    pub tools: Vec<Tool>,
    #[serde(deserialize_with = "nullable")]
    pub hosts: std::collections::BTreeMap<String, Vec<String>>,
    #[serde(deserialize_with = "nullable")]
    pub host_labels: std::collections::BTreeMap<String, Vec<String>>,
    #[serde(deserialize_with = "nullable")]
    pub hints: std::collections::BTreeMap<String, String>,
    pub enabled: bool,
    pub busy: bool,
    #[serde(deserialize_with = "nullable")]
    pub error: String,
    #[serde(deserialize_with = "nullable")]
    pub tip: String,
}

/// One Update apps line (`updateResultsView` host items).
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct UpdItem {
    #[serde(deserialize_with = "nullable")]
    pub key: String,
    #[serde(deserialize_with = "nullable")]
    pub app: String,
    #[serde(deserialize_with = "nullable")]
    pub result: String,
    /// good | crit | warn | run | "".
    #[serde(deserialize_with = "nullable")]
    pub tone: String,
    pub running: bool,
    #[serde(deserialize_with = "nullable")]
    pub tip: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct UpdHost {
    #[serde(deserialize_with = "nullable")]
    pub id: String,
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    #[serde(deserialize_with = "nullable")]
    pub platform: String,
    #[serde(deserialize_with = "nullable")]
    pub items: Vec<UpdItem>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Update {
    pub shown: bool,
    pub running: bool,
    pub cancelling: bool,
    /// The last run has failed or unknown rows that Retry failed would rerun.
    pub retry: bool,
    #[serde(deserialize_with = "nullable")]
    pub head_runs: Vec<Run>,
    #[serde(deserialize_with = "nullable")]
    pub hosts: Vec<UpdHost>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Lifetime {
    #[serde(deserialize_with = "nullable")]
    pub value: String,
    pub enabled: bool,
    pub busy: bool,
    #[serde(deserialize_with = "nullable")]
    pub tip: String,
}

/// The password strength (`session/words.rs` `strength`, plus `matches`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Strength {
    pub lv: i32,
    pub pct: f64,
    #[serde(deserialize_with = "nullable")]
    pub word: String,
    #[serde(deserialize_with = "nullable")]
    pub hint: String,
    pub matches: bool,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Device {
    #[serde(deserialize_with = "nullable")]
    pub id: String,
    #[serde(deserialize_with = "nullable")]
    pub name: String,
    #[serde(deserialize_with = "nullable")]
    pub platform: String,
    #[serde(deserialize_with = "nullable")]
    pub sub: String,
    #[serde(deserialize_with = "nullable")]
    pub tip: String,
    #[serde(deserialize_with = "nullable")]
    pub probe: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Network {
    pub known: bool,
    pub on: bool,
    #[serde(deserialize_with = "nullable")]
    pub line: String,
    #[serde(deserialize_with = "nullable")]
    pub note: String,
    #[serde(deserialize_with = "nullable")]
    pub act: String,
    #[serde(deserialize_with = "nullable")]
    pub act_label: String,
    pub act_enabled: bool,
    #[serde(deserialize_with = "nullable")]
    pub tip: String,
    pub busy: bool,
}

/// Sign-in & connection (`signinFacts`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Signin {
    #[serde(deserialize_with = "nullable")]
    pub username: String,
    #[serde(deserialize_with = "nullable")]
    pub connection: String,
    #[serde(deserialize_with = "nullable")]
    pub session: String,
    #[serde(deserialize_with = "nullable")]
    pub session_sub: String,
    #[serde(deserialize_with = "nullable")]
    pub session_tip: String,
    pub lifetime: Lifetime,
    #[serde(deserialize_with = "nullable")]
    pub others_text: String,
    pub others_enabled: bool,
    pub others_busy: bool,
    #[serde(deserialize_with = "nullable")]
    pub others_tip: String,
    #[serde(deserialize_with = "nullable")]
    pub password_when: String,
    pub password_can: bool,
    #[serde(deserialize_with = "nullable")]
    pub password_note: String,
    pub password_open: bool,
    pub password_busy: bool,
    pub password_done: bool,
    #[serde(deserialize_with = "nullable")]
    pub password_field: String,
    #[serde(deserialize_with = "nullable")]
    pub password_error: String,
    pub password_nonce: u64,
    #[serde(deserialize_with = "nullable")]
    pub password_others: String,
    pub strength: Strength,
    #[serde(deserialize_with = "nullable")]
    pub devices: Vec<Device>,
    #[serde(deserialize_with = "nullable")]
    pub devices_note: String,
    pub devices_known: bool,
    #[serde(deserialize_with = "nullable")]
    pub revoke_busy: String,
    pub revoke_all_enabled: bool,
    pub revoke_all_busy: bool,
    pub sign_out_busy: bool,
    pub network: Network,
    #[serde(deserialize_with = "nullable")]
    pub pairing_note: Vec<Run>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Fact {
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    #[serde(deserialize_with = "nullable")]
    pub value: String,
    pub mono: bool,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct About {
    #[serde(deserialize_with = "nullable")]
    pub version: String,
}

/// The view, or why it can't be drawn: empty (nothing pushed yet), unreadable, or another version.
pub fn parse(json: &str) -> Result<Option<AccountsView>, &'static str> {
    if json.is_empty() {
        return Ok(None);
    }
    let view: AccountsView = serde_json::from_str(json)
        .map_err(|_| "The Accounts & Settings view could not be read.")?;
    if view.version != ACCOUNTS_VIEW_VERSION {
        return Err("This dashboard sent an Accounts & Settings view this page does not know.");
    }
    Ok(Some(view))
}

/// The Email field beside a name, checked like account-actions.mjs `emailProblem` and the server: one `@`,
/// a dot in the domain with something on both sides, no spaces or control characters, at most 254
/// characters. Empty clears it, so it is fine.
pub fn email_problem(email: &str) -> Option<&'static str> {
    let value = email.trim();
    if value.is_empty() {
        return None;
    }
    let shape = value.split_once('@').is_some_and(|(local, domain)| {
        !local.is_empty()
            && !domain.contains('@')
            && domain
                .rsplit_once('.')
                .is_some_and(|(name, suffix)| !name.is_empty() && !suffix.is_empty())
    });
    let odd = value.chars().any(|c| {
        c.is_whitespace() || c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{feff}')
    });
    (!shape || odd || value.chars().count() > 254)
        .then_some("That email does not look like name@example.com.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_carries_its_email_line_and_whether_it_takes_an_email() {
        let row: Row = serde_json::from_str(
            r#"{"id":"opencode-go:acct:0123abcd","email":"Account 2","subEmail":"go@example.com",
                "canRename":true,"canEmail":true,"ownerEmail":"go@example.com"}"#,
        )
        .unwrap();
        assert_eq!(
            (row.email.as_str(), row.sub_email.as_str()),
            ("Account 2", "go@example.com")
        );
        assert!(row.can_email);
        assert_eq!(row.owner_email, "go@example.com");
        let plain: Row = serde_json::from_str(r#"{"id":"claude:work","subEmail":null}"#).unwrap();
        assert_eq!((plain.sub_email.as_str(), plain.can_email), ("", false));
    }

    #[test]
    fn the_email_field_takes_a_plain_email_or_nothing() {
        for ok in [
            "",
            "  ",
            "me@example.com",
            " first.last+tag@sub.example.co ",
        ] {
            assert_eq!(email_problem(ok), None, "{ok}");
        }
        for bad in [
            "me",
            "me@example",
            "@example.com",
            "me@.",
            "a b@example.com",
            "a@b@example.com",
            "me@example.com\u{7}",
        ] {
            assert!(email_problem(bad).is_some(), "{bad}");
        }
        assert!(email_problem(&format!("{}@example.com", "a".repeat(250))).is_some());
    }

    #[test]
    fn a_row_keeps_its_label_and_whether_it_can_be_renamed() {
        let row: Row =
            serde_json::from_str(r#"{"id":"zai:acct:1","label":"Work","canRename":true}"#).unwrap();
        assert_eq!(row.label, "Work");
        assert!(row.can_rename);
        // an older server sends neither: the row reads them as no name and no rename
        let plain: Row = serde_json::from_str(r#"{"id":"antigravity:profile:a1"}"#).unwrap();
        assert_eq!(plain.label, "");
        assert!(!plain.can_rename);
    }

    /// The row the frame pushes after a save is what the page names: the heading (`email`), the email line
    /// under it (`subEmail`), and the pencil's seeds (`label`, `ownerEmail`) all follow the pushed view, so a
    /// patched view (the frame's answer to the save) names the account at once instead of the collected one.
    #[test]
    fn a_saved_name_and_email_are_what_the_row_draws() {
        let view = |json: &str| parse(json).unwrap().unwrap();
        let row = |json: &str| -> Row { view(json).col_a[0].rows[0].clone() };
        let before = r#"{"version":4,"colA":[{"id":"opencode-go","rows":[{"id":"opencode-go:acct:0123abcd",
            "email":"Account 2","subEmail":"old@example.test","label":"Account 2",
            "ownerEmail":"old@example.test","canRename":true,"canEmail":true}]}]}"#;
        let after = r#"{"version":4,"colA":[{"id":"opencode-go","rows":[{"id":"opencode-go:acct:0123abcd",
            "email":"Work key","subEmail":"go@example.test","label":"Work key",
            "ownerEmail":"go@example.test","canRename":true,"canEmail":true}]}]}"#;
        let drawn = |json: &str| {
            let row = row(json);
            (
                row.email,
                row.sub_email,
                row.label,
                row.owner_email,
                row.can_email,
            )
        };
        assert_eq!(
            drawn(before),
            (
                "Account 2".to_string(),
                "old@example.test".to_string(),
                "Account 2".to_string(),
                "old@example.test".to_string(),
                true
            )
        );
        // the saved row is drawn as saved, and its pencil seeds the saved name and email
        assert_eq!(
            drawn(after),
            (
                "Work key".to_string(),
                "go@example.test".to_string(),
                "Work key".to_string(),
                "go@example.test".to_string(),
                true
            )
        );
        // a row whose provider reports the email offers no Email field: none is drawn under the name
        let provided = r#"{"version":4,"colA":[{"id":"codex","rows":[{"id":"codex:two",
            "email":"Second account","subEmail":"two@example.test","label":"Second account",
            "canRename":true}]}]}"#;
        let drawn = row(provided);
        assert_eq!(
            (
                drawn.email.as_str(),
                drawn.owner_email.as_str(),
                drawn.can_email
            ),
            ("Second account", "", false)
        );
    }
}
