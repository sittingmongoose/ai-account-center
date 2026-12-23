#![doc = "Bounded numeric exhibits for the Analytics view."]

mod quota;
mod usage;

use crate::analytics_accounts::Account;
use crate::analytics_quota_view::Ctx;
use crate::analytics_usage::{ActivityData, PageState};
use crate::js::Zone;
use aac_num::intl;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashSet;

const MAX_EXHIBITS: usize = 64;
const MAX_ITEMS: usize = 4096;
const MAX_TOTAL: usize = 12288;
const MAX_BYTES: usize = 3 * 1024 * 1024;

fn bounded(s: &str) -> String {
    let s = s.trim();
    let mut length = 0;
    for (i, c) in s.char_indices() {
        length += c.len_utf16();
        if length > 255 {
            return format!("{}…", &s[..i]);
        }
    }
    s.to_owned()
}

fn key(s: &str) -> String {
    aac_core::sha256_hex(s)[..24].to_owned()
}

fn word(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

#[derive(Serialize)]
struct Item {
    id: String,
    label: String,
    text: String,
    value: Option<f64>,
    state: &'static str,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    cached: bool,
    #[serde(rename = "accountId", skip_serializing_if = "Option::is_none")]
    account_id: Option<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    note: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    series: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    end: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    row: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    col: Option<usize>,
    #[serde(rename = "stackTotal", skip_serializing_if = "Option::is_none")]
    stack_total: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    spans: Option<Vec<[i64; 2]>>,
}

impl Item {
    fn new(id: &str, label: &str, value: Option<f64>, text: &str, state: &'static str) -> Self {
        let value = value.filter(|v| {
            v.is_finite() && *v >= 0.0 && !text.trim().is_empty() && text != "Unavailable"
        });
        Self {
            id: id.into(),
            label: bounded(label),
            text: if text.trim().is_empty() {
                "Unavailable".into()
            } else {
                bounded(text)
            },
            value,
            state: if value.is_none() {
                "unavailable"
            } else {
                state
            },
            cached: false,
            account_id: None,
            note: String::new(),
            series: String::new(),
            at: None,
            end: None,
            row: None,
            col: None,
            stack_total: None,
            spans: None,
        }
    }

    fn cached(mut self, cached: bool) -> Self {
        self.cached = cached && self.value.is_some() && self.state != "cached";
        self
    }

    fn note(mut self, note: &str) -> Self {
        self.note = bounded(note);
        self
    }

    fn position(mut self, row: usize, col: usize) -> Self {
        self.row = Some(row);
        self.col = Some(col);
        self
    }

    fn spans(mut self, spans: Option<Vec<[i64; 2]>>) -> Self {
        self.spans = spans;
        self
    }

    fn time(mut self, series: &str, at: i64, end: Option<i64>) -> Self {
        self.series = bounded(series);
        self.at = Some(at);
        self.end = end;
        self
    }
}

#[derive(Serialize)]
struct Exhibit {
    id: String,
    label: String,
    kind: &'static str,
    unit: &'static str,
    max: f64,
    items: Vec<Item>,
}

impl Exhibit {
    fn new(id: &str, label: &str, kind: &'static str, unit: &'static str) -> Self {
        Self {
            id: id.into(),
            label: bounded(label),
            kind,
            unit,
            max: if unit == "%" { 100.0 } else { 0.0 },
            items: Vec::new(),
        }
    }

    fn push(&mut self, mut item: Item) -> Option<()> {
        if self.items.len() >= MAX_ITEMS {
            return None;
        }
        item.id = format!("{}-{}", self.id, item.id);
        if let Some(value) = item.value {
            if self.kind == "ring" {
                self.max += value;
            } else {
                self.max = self.max.max(value);
            }
        }
        self.items.push(item);
        Some(())
    }
}

fn finish(
    mut exhibits: Vec<Exhibit>,
    recent_keys: Option<Vec<aac_core::SessionKey>>,
) -> Option<Value> {
    if exhibits.len() > MAX_EXHIBITS
        || exhibits.iter().map(|e| e.items.len()).sum::<usize>() > MAX_TOTAL
    {
        return None;
    }
    let mut ids = HashSet::new();
    for exhibit in &mut exhibits {
        if !exhibit.max.is_finite() || !ids.insert(&exhibit.id) {
            return None;
        }
        if exhibit.max == 0.0 {
            exhibit.max = 1.0;
        }
        for item in &exhibit.items {
            if !ids.insert(&item.id) || item.id.len() > 96 || item.label.is_empty() {
                return None;
            }
        }
    }
    let exhibits = serde_json::to_value(exhibits).ok()?;
    let mut writer = crate::js_json::Writer::plain(0);
    writer.value(&exhibits);
    let bytes = writer.into_bytes();
    if bytes.len() + 128 > MAX_BYTES {
        return None;
    }
    let mut out = json!({"version": 1, "snapshot": aac_core::sha256_hex(&bytes)});
    if let Some(keys) = recent_keys {
        let keys = serde_json::to_value(keys).ok()?;
        if bytes.len() + 128 + crate::js_json::write(&keys).len() <= MAX_BYTES {
            out["recentKeys"] = keys;
        }
    }
    out["exhibits"] = exhibits;
    Some(out)
}

#[doc = "Returns the optional version 1 exhibits for a composed view. Failure leaves the base view usable."]
pub fn spatial(
    usage: &Value,
    payload: &Value,
    data: &ActivityData,
    page: &PageState,
    accounts: &[Account],
    ctx: &Ctx,
    locale: (&Zone, intl::Style),
) -> Option<Value> {
    std::panic::catch_unwind(|| {
        let mut exhibits = usage::exhibits(usage, data, page, locale)?;
        quota::append(&mut exhibits, payload, accounts, ctx, locale)?;
        finish(exhibits, usage::recent_keys(usage, data, page))
    })
    .ok()
    .flatten()
}

#[cfg(test)]
mod tests;
