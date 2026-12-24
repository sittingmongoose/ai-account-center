//! The reading a drawn Home was built from. The page keeps it and builds the view again at every draw with the
//! server's own functions, so an age, a passed reset or an expiry reads the same whoever built it.
use super::view::{computers, view};
use super::{Ctx, HomeContext, HomeView};
use crate::js::{Fmt, R};
use serde_json::Value;

/// One answered Home without its finished view: what `GET /api/views/home` built the view from.
#[derive(Clone, Debug, Default)]
pub struct Reading {
    context: HomeContext,
    dashboard: Value,
    profiles: Value,
    antigravity: Value,
}

impl Reading {
    /// The reading in `answer`, the JSON of `GET /api/views/home`, asked with `context`.
    pub fn new(context: HomeContext, answer: &Value) -> Self {
        let mut dashboard = answer["dashboard"].clone();
        for window in dashboard
            .get_mut("accounts")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
            .filter_map(|account| account.get_mut("windows")?.as_array_mut())
            .flatten()
            .filter_map(Value::as_object_mut)
        {
            window.shift_remove("resetPassed");
        }
        Self {
            context,
            dashboard,
            profiles: answer["profiles"].clone(),
            antigravity: answer["antigravity"].clone(),
        }
    }

    /// The dashboard of this reading.
    pub fn dashboard(&self) -> &Value {
        &self.dashboard
    }

    /// Drops the accounts a newer dashboard answer no longer names.
    pub fn keep_named(&mut self, newer: &Value) {
        let Some(accounts) = self
            .dashboard
            .get_mut("accounts")
            .and_then(Value::as_array_mut)
        else {
            return;
        };
        let named = crate::js::array(newer.get("accounts"));
        accounts.retain(|account| named.iter().any(|other| other["id"] == account["id"]));
    }

    /// The Home view the server builds from this reading at `now`.
    pub fn at(&mut self, now: i64) -> R<HomeView> {
        self.context.now = now;
        let cx = Ctx {
            fmt: Fmt::page(
                Fmt::proven_style(&self.context.format_probe)?,
                Fmt::proven_zone(&self.context.zone)?,
                now,
            ),
            computers: computers()?,
            updated_at: None,
            memo: None,
            partial_quota_numbers: true,
        };
        view(
            &cx,
            &self.context,
            &self.dashboard,
            &self.profiles,
            &self.antigravity,
        )
    }
}
