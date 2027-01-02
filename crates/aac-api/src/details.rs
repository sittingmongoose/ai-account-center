//! Details view model v1: the JSON `web-dashboard/public/view-model.mjs` `detailsViewModel` builds, as types.
//!
//! The Rust composer (`aac-views::home::details_view`), the owner host's `GET /api/views/details` and the Leptos
//! Details panel read this one shape, so a drift between what the server writes and what the page parses is a
//! compile error. Field order is the JS object literal's order, so a Rust-built view is byte-equal to
//! `JSON.stringify` of the JS one. Reading is lenient the way the page always read the JS view: a missing field or
//! `null` text or list reads as empty, never as a guessed value.
use crate::home::{AmountView, MeterView, js_number, nullable};
use serde::{Deserialize, Serialize};

/// The exact window key reserved for the Details-only API balance.
pub const API_CREDITS_KEY: &str = "api_credits";

/// The display label carried by legacy agenda rows that predate window keys.
pub const API_CREDITS_LABEL: &str = "API credits";

/// One label/value line (`{label, value, mono}`), the shape the page's fact tables draw.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Fact {
    /// The row's label.
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    /// The row's value.
    #[serde(deserialize_with = "nullable")]
    pub value: String,
    /// A monospaced value (a profile id).
    pub mono: bool,
}

/// A fact group: the head's end, the answer (bold lead, then the rest) and its rows.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FactGroup {
    /// The group head's trailing words.
    #[serde(deserialize_with = "nullable")]
    pub head: String,
    /// The one-sentence answer's bold lead.
    #[serde(deserialize_with = "nullable")]
    pub lead: String,
    /// The answer's rest.
    #[serde(deserialize_with = "nullable")]
    pub rest: String,
    /// Label/value rows.
    #[serde(deserialize_with = "nullable")]
    pub rows: Vec<Fact>,
}

/// One sign-in (`claudeSignInGroup(...).rows[]`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SignInRow {
    /// The computer's word.
    #[serde(deserialize_with = "nullable")]
    pub computer: String,
    /// The profile on it.
    #[serde(deserialize_with = "nullable")]
    pub profile: String,
    /// When it ends, or "Not reported".
    #[serde(deserialize_with = "nullable")]
    pub ends: String,
    /// When it renews from, "Now", or "Not automatic".
    #[serde(deserialize_with = "nullable")]
    pub renews: String,
    /// What is wrong with it, in two or three words; "" when nothing is.
    #[serde(deserialize_with = "nullable")]
    pub problem: String,
}

/// The Details "Sign-ins" fact group.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SignInGroup {
    /// "3 of 3 good".
    #[serde(deserialize_with = "nullable")]
    pub head: String,
    /// The bold lead.
    #[serde(deserialize_with = "nullable")]
    pub lead: String,
    /// The rest of the sentence.
    #[serde(deserialize_with = "nullable")]
    pub rest: String,
    /// One row per computer and profile.
    #[serde(deserialize_with = "nullable")]
    pub rows: Vec<SignInRow>,
    /// The browser session that approves renewals, or "".
    #[serde(deserialize_with = "nullable")]
    pub browser_session: String,
}

/// One reset the reading lists (`resetRowsOf`): `state` is ready, saved, used or expired.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ResetRow {
    /// `<account id>|<window key>` (the used Z.ai row adds `|used`).
    #[serde(deserialize_with = "nullable")]
    pub key: String,
    /// What the grant refills.
    #[serde(deserialize_with = "nullable")]
    pub refills: String,
    /// `ready`, `saved`, `used` or `expired`.
    #[serde(deserialize_with = "nullable")]
    pub state: String,
    /// How many uses the row still has.
    pub left: u64,
    /// How many the row stands for.
    pub count: u64,
    /// When it expires, when the reading says.
    #[serde(serialize_with = "js_number")]
    pub expires_at_ms: Option<f64>,
    #[allow(missing_docs)]
    #[serde(serialize_with = "js_number")]
    pub sampled_at_ms: Option<f64>,
    #[allow(missing_docs)]
    #[serde(deserialize_with = "nullable")]
    pub sampled: String,
}

/// `detailsViewModel` in view-model.mjs: one account's Details panel.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DetailsView {
    /// Account id.
    #[serde(deserialize_with = "nullable")]
    pub id: String,
    /// Provider id.
    #[serde(deserialize_with = "nullable")]
    pub provider: String,
    /// The account's heading.
    #[serde(deserialize_with = "nullable")]
    pub title: String,
    /// Provider, plan and state, joined.
    #[serde(deserialize_with = "nullable")]
    pub sub: String,
    /// Provider and plan, joined (the head's own line).
    #[serde(deserialize_with = "nullable")]
    pub sub_lead: String,
    /// Status words.
    #[serde(deserialize_with = "nullable")]
    pub state: String,
    /// The Home row's profile, else the account's.
    #[serde(deserialize_with = "nullable")]
    pub profile: String,
    /// Claude can open on the Mac.
    pub can_mac: bool,
    /// Claude can open on Windows.
    pub can_windows: bool,
    /// The plan's note, the Open line, Claude's sign-in note, Fable's.
    #[serde(deserialize_with = "nullable")]
    pub note: String,
    /// One meter per visible window.
    #[serde(deserialize_with = "nullable")]
    pub meters: Vec<MeterView>,
    /// Packs, balances, credits and spend.
    #[serde(deserialize_with = "nullable")]
    pub amounts: Vec<AmountView>,
    /// The reading's facts.
    #[serde(deserialize_with = "nullable")]
    pub facts: Vec<Fact>,
    /// The Home section the account is in, or "".
    #[serde(deserialize_with = "nullable")]
    pub section_id: String,
    /// "claim" (Claude, Codex, an Antigravity account with a login of its own), "zai", "qwen" or "".
    #[serde(deserialize_with = "nullable")]
    pub resets_mode: String,
    /// The resets the usage reading lists.
    #[serde(deserialize_with = "nullable")]
    pub reset_rows: Vec<ResetRow>,
    /// Every other balance, pack and credit.
    #[serde(deserialize_with = "nullable")]
    pub balances: Vec<AmountView>,
    /// The "Reading" group.
    pub reading: Option<FactGroup>,
    /// The "Sign-ins" group (Claude only).
    pub sign_ins: Option<SignInGroup>,
}

impl DetailsView {
    /// The private inventory is authoritative even when the public reading has no reset rows yet.
    pub fn reads_resets(&self) -> bool {
        matches!(self.resets_mode.as_str(), "claim" | "zai")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_view_reads_with_nulls_and_missing_values() -> serde_json::Result<()> {
        let v: DetailsView = serde_json::from_str(
            r#"{"id":"a","provider":"claude","title":null,"subLead":null,"canMac":true,"resetsMode":"claim",
            "meters":[{"key":"a|five_hour","hasValue":false,"value":null}],"facts":null,
            "resetRows":[{"key":"a|reset_credit_available_grant_1","state":"ready","left":2,"count":2,"expiresAtMs":null}],
            "reading":{"rows":null},"signIns":null}"#,
        )?;
        assert_eq!(v.title, "");
        assert!(v.facts.is_empty());
        assert!(v.can_mac);
        assert_eq!(v.reset_rows[0].left, 2);
        assert_eq!(v.reset_rows[0].expires_at_ms, None);
        assert!(v.reading.as_ref().is_some_and(|r| r.rows.is_empty()));
        assert!(v.sign_ins.is_none());
        assert!(v.reads_resets());
        Ok(())
    }

    #[test]
    fn reset_numbers_are_written_as_javascript_writes_them() -> serde_json::Result<()> {
        let row = ResetRow {
            key: "a|k".into(),
            refills: "Weekly".into(),
            state: "ready".into(),
            left: 2,
            count: 3,
            expires_at_ms: Some(1_764_633_600_000.0),
            sampled_at_ms: Some(1_764_626_400_000.0),
            sampled: "Dec 1, 10:00 PM, 2h ago".into(),
        };
        let text = serde_json::to_string(&row)?;
        assert!(text.contains("\"left\":2,\"count\":3,\"expiresAtMs\":1764633600000"));
        assert!(
            text.contains("\"sampledAtMs\":1764626400000,\"sampled\":\"Dec 1, 10:00 PM, 2h ago\"")
        );
        let back: ResetRow = serde_json::from_str(&text)?;
        assert_eq!(back, row);
        Ok(())
    }
}
