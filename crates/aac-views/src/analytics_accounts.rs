//! The Analytics quota block's account model: `analytics-quota.mjs`'s `quotaAccounts`, `mainOf`, `meters`,
//! `focusWindows` and the upcoming-resets agenda (`agendaEvents`/`agendaView`), over the shared window words
//! `view-model.mjs`/`visible-usage.mjs` already have in Rust ([`crate::home::windows`]).
//!
//! The page's display zone and style are handed in as facts (`aac_num::intl::Zone`, `Style`), never read from the
//! host: every clock and day word here is written from those offsets, and an instant or a word they do not prove
//! declines instead of inventing one. A missing reading is `None` (never zero), a window from before a passed
//! reset is no current reading, and an amount is never a meter.
//!
//! `quotaAccounts` joins two answers: the live dashboard (the current readings, and the accounts' hidden state) and
//! the analytics answer (each account's history). An account on the dashboard is drawn even with no history (its
//! row says it has no quota reported); the analytics answer alone is drawn when the dashboard could not be read.

use crate::analytics_quota::{self, Point, Series, Window, main_window_index};
use crate::analytics_time;
use crate::analytics_view;
use crate::home::windows::{self, Win};
use crate::js::{self, Decline, R, Zone, array, finite, get, is_true, text, valid_date};
use aac_num::intl;
use serde_json::{Map, Value, json};
use std::collections::HashSet;

const DAY_MS: f64 = analytics_time::D as f64;

/// One usage window of a quota account, with the shared predicates' answers already decided (`analytics-quota.mjs`
/// `quotaAccounts`'s window object).
#[derive(Clone, Debug, PartialEq)]
pub struct QuotaWindow {
    /// `w.key`.
    pub key: String,
    /// `text(w.label)`.
    pub label: String,
    /// `windowLabel(provider, w)`.
    pub short: String,
    /// `period(w)`: `"5h"`, `"week"`, `"month"` or `"other"`.
    pub period: &'static str,
    /// `isFable(w)`.
    pub fable: bool,
    /// `isWeeklyScoped(w)`.
    pub scoped: bool,
    /// `currentUsedPercent(account, w, now)`: `None` when the window reports no reading Home would show.
    pub used: Option<f64>,
    /// Whether that reading is the last one kept from an earlier read ([`windows::kept_reading`]).
    pub kept: bool,
    /// When that reading was taken ([`windows::sampled_at`]).
    pub sampled_at: Option<i64>,
    /// `isMeterWindow(w)`.
    pub meter: bool,
    /// `Date.parse(w.resetAt)`, when it is a valid date.
    pub reset_at: Option<i64>,
    /// `Date.parse(w.expiresAt)`, when it is a valid date.
    pub expires_at: Option<i64>,
    /// `!!w.planExpiry`.
    pub plan_expiry: bool,
    /// `text(w.kind) || "rate_limit"`.
    pub kind: String,
    /// `text(w.unit) || null`.
    pub unit: Option<String>,
    /// `finite(w.remaining) ? w.remaining : null`.
    pub remaining: Option<f64>,
    /// The window object the row came from (a stand-in for an Antigravity series with no live window).
    pub raw: Value,
}

/// One account of the quota block (`quotaAccounts`'s return row).
#[derive(Clone, Debug, PartialEq)]
pub struct Account {
    /// `a.id`.
    pub id: String,
    /// `a.provider`.
    pub provider: String,
    /// `accountName(a, 'Identity unavailable').heading`.
    pub email: String,
    /// `text(a.label)`.
    pub label: String,
    /// `text(a.plan)`.
    pub plan: String,
    /// The visible windows, in the account's own order.
    pub windows: Vec<QuotaWindow>,
    /// The account as the analytics answer carries it (its history), when it has one.
    pub analytics: Option<Value>,
    /// `a.status == "no_quota"`: agy answered that this Antigravity plan has no quota, so no window has a reading.
    pub no_quota: bool,
}

impl Account {
    /// `meters(acc)`: the windows that are meters.
    pub fn meters(&self) -> impl Iterator<Item = &QuotaWindow> {
        self.windows.iter().filter(|w| w.meter)
    }

    /// `mainOf(acc)`: the window the row summarises, by position in [`Account::windows`].
    pub fn main_index(&self) -> Option<usize> {
        main_window_index(&self.provider, &window_shapes(&self.windows))
    }

    /// `mainOf(acc)`.
    pub fn main(&self) -> Option<&QuotaWindow> {
        self.main_index().map(|index| &self.windows[index])
    }
}

fn window_shapes(windows: &[QuotaWindow]) -> Vec<Window> {
    windows
        .iter()
        .map(|w| Window {
            key: w.key.clone(),
            period: w.period,
            used: w.used,
            scoped: w.scoped,
            kind: w.kind.clone(),
            unlimited: false,
            reset_at: w.reset_at,
        })
        .collect()
}

/// `quotaAccounts`'s hidden-provider rule (`hiddenProviders(dashboard)`): the dashboard's `settings.hiddenProviders`.
pub fn hidden_providers(dashboard: Option<&Value>) -> HashSet<String> {
    array(get(get(dashboard, "settings"), "hiddenProviders"))
        .iter()
        .filter_map(|v| match v {
            Value::String(s) => Some(s.clone()),
            _ => None,
        })
        .collect()
}

fn window_of(account: &Map<String, Value>, w: &Win, provider: &str, now: i64) -> R<QuotaWindow> {
    let meter = windows::is_meter(w);
    let used = if meter && !is_true(w.get("unlimited")) {
        if windows::read_failed(w) || windows::pending_reset_at(account, w, now)? {
            None
        } else {
            windows::used_percent(w)
        }
    } else {
        None
    };
    let unit = match text(w.get("unit")) {
        "" => None,
        unit => Some(unit.to_owned()),
    };
    Ok(QuotaWindow {
        key: text(w.get("key")).to_owned(),
        label: text(w.get("label")).to_owned(),
        short: windows::window_label(Some(provider), w)?,
        period: windows::period(w),
        fable: windows::is_fable(w),
        scoped: windows::is_weekly_scoped(w),
        used,
        kept: windows::kept_reading(account, w),
        sampled_at: windows::sampled_at(account, Some(w)).ok().flatten(),
        meter,
        reset_at: valid_date(w.get("resetAt"))?,
        expires_at: valid_date(w.get("expiresAt"))?,
        plan_expiry: crate::spread::truthy(w.get("planExpiry")),
        kind: match text(w.get("kind")) {
            "" => "rate_limit".to_owned(),
            kind => kind.to_owned(),
        },
        unit,
        remaining: finite(w.get("remaining")),
        raw: Value::Object(w.object().clone()),
    })
}

fn reported_windows<'a>(
    account: &'a Map<String, Value>,
    provider: &str,
    analytics: Option<&Value>,
    stands: &'a mut Vec<Map<String, Value>>,
) -> R<Vec<Win<'a>>> {
    let mut reported = windows::visible(Some(provider), account)?;
    reported.retain(|window| window.key() != Some(crate::home::API_CREDITS_KEY));
    if provider == "antigravity" {
        let history = array(get(analytics, "windows"));
        for key in ["cli-gemini-weekly", "gemini-weekly"] {
            let present = reported.iter().any(|w| w.key() == Some(key));
            let hist = history
                .iter()
                .any(|w| text(get(Some(w), "key")) == key && get(Some(w), "key").is_some());
            if !present && (key == "cli-gemini-weekly" || hist) {
                let mut map = Map::new();
                map.insert("key".to_owned(), Value::String(key.to_owned()));
                let label = windows::antigravity_window_label(&windows::stand_in(&map));
                map.insert("label".to_owned(), Value::String(label));
                map.insert("kind".to_owned(), Value::String("rate_limit".to_owned()));
                stands.push(map);
            }
        }
        for stand in stands.iter() {
            reported.push(windows::stand_in(stand));
        }
    }
    Ok(reported)
}

/// `quotaAccounts`: the current dashboard readings joined to their analytics history by id, hidden accounts and
/// hidden providers removed, in the dashboard's own order.
pub fn accounts(
    payload: &Value,
    dashboard: Option<&Value>,
    hidden: Option<&HashSet<String>>,
    now: i64,
) -> R<Vec<Account>> {
    let mut history: Vec<(String, Value)> = Vec::new();
    for a in array(get(Some(payload), "accounts")) {
        let Some(object) = a.as_object() else {
            continue;
        };
        let id = text(object.get("id"));
        if id.is_empty() {
            continue;
        }
        let mut account = a.clone();
        if let Some(windows) = account.get_mut("windows").and_then(Value::as_array_mut) {
            windows.retain(|window| window["key"] != crate::home::API_CREDITS_KEY);
        }
        match history.iter_mut().find(|(known, _)| known == id) {
            Some((_, kept)) => *kept = account,
            None => history.push((id.to_owned(), account)),
        }
    }
    let owned_hidden;
    let hidden = match hidden {
        Some(hidden) => hidden,
        None => {
            owned_hidden = hidden_providers(dashboard);
            &owned_hidden
        }
    };
    let current: Vec<Map<String, Value>> = match get(dashboard, "accounts") {
        Some(Value::Array(rows)) => rows.iter().filter_map(|a| a.as_object().cloned()).collect(),
        _ => history
            .iter()
            .filter_map(|(_, a)| a.as_object().cloned())
            .collect(),
    };
    let known: HashSet<&str> = analytics_quota::quota_providers()
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    let hidden_ids: HashSet<String> = array(get(get(dashboard, "settings"), "hiddenAccountIds"))
        .iter()
        .filter_map(|v| match v {
            Value::String(s) => Some(s.clone()),
            _ => None,
        })
        .collect();
    let mut out = Vec::new();
    for a in &current {
        let id = text(a.get("id"));
        if id.is_empty() {
            continue;
        }
        let provider = text(a.get("provider"));
        if !known.contains(provider) || hidden.contains(provider) || is_true(a.get("hidden")) {
            continue;
        }
        if hidden_ids.contains(id) {
            continue;
        }
        let analytics = history
            .iter()
            .find(|(known, _)| known == id)
            .map(|(_, a)| a.clone());
        let mut stands: Vec<Map<String, Value>> = Vec::new();
        let reported = reported_windows(a, provider, analytics.as_ref(), &mut stands)?;
        let mut windows = Vec::with_capacity(reported.len());
        for w in &reported {
            windows.push(window_of(a, w, provider, now)?);
        }
        let status = text(a.get("status"));
        let no_quota = status == "no_quota";
        if no_quota || status == "needs_sign_in" {
            for w in &mut windows {
                w.used = None;
                if !no_quota {
                    w.reset_at = None;
                }
            }
        }
        let (email, _) = crate::home::account_name(a, "Identity unavailable");
        out.push(Account {
            id: id.to_owned(),
            provider: provider.to_owned(),
            email,
            label: text(a.get("label")).to_owned(),
            plan: text(a.get("plan")).to_owned(),
            windows,
            analytics,
            no_quota,
        });
    }
    Ok(out)
}

/// `historyOf`'s input for one account: every series its analytics answer carries, in answer order.
pub fn series(analytics: Option<&Value>) -> Vec<Series> {
    array(get(analytics, "windows"))
        .iter()
        .filter_map(|w| {
            let object = w.as_object()?;
            let key = text(object.get("key"));
            if object.get("key").is_none_or(|v| !v.is_string()) {
                return None;
            }
            let points = array(object.get("points"))
                .iter()
                .filter_map(|p| {
                    let point = p.as_object()?;
                    Some(Point {
                        sampled_at: text(point.get("sampledAt")).to_owned(),
                        status: text(point.get("status")).to_owned(),
                        used: windows::used_percent_map(point),
                        reset_at: text(point.get("resetAt")).to_owned(),
                    })
                })
                .collect();
            Some(Series {
                key: key.to_owned(),
                points,
            })
        })
        .collect()
}

/// `histStart(payload, now)`: the oldest sample the answer reports, else a day before `now`.
pub fn history_start(payload: &Value, now: i64) -> R<i64> {
    let history = get(Some(payload), "history");
    for key in ["oldestSampleAt", "collectedSince"] {
        let raw = get(history, key);
        if let Some(at) = valid_date(raw)? {
            return Ok(at);
        }
    }
    Ok(now - analytics_time::D)
}

/// `antigravityHistoryBounds(range, now)`: the answer's own range for an Antigravity row.
pub fn range_bounds(payload: &Value, now: i64) -> R<(Option<i64>, Option<i64>)> {
    let range = get(Some(payload), "range");
    Ok((
        valid_date(get(range, "from"))?,
        valid_date(get(range, "to"))?.map(|to| to.min(now)),
    ))
}

/// One account and window the focus chart charts, in the script's order (`focusWindows`).
#[derive(Clone, Copy, Debug)]
pub struct FocusRef {
    /// Index into the account list the chart was built over.
    pub account: usize,
    /// Index into that account's windows.
    pub window: usize,
}

/// `focusWindows(acc)`: the three windows a row's focus chart draws, its main window last among equals.
pub fn focus_windows(accounts: &[Account], index: usize) -> Vec<FocusRef> {
    let acc = &accounts[index];
    let mut meters: Vec<usize> = acc
        .windows
        .iter()
        .enumerate()
        .filter(|(_, w)| w.meter)
        .map(|(i, _)| i)
        .collect();
    if acc.provider == "antigravity" {
        meters.sort_by_key(|&i| analytics_quota::antigravity_series_order(&acc.windows[i].key));
        return meters
            .into_iter()
            .map(|window| FocusRef {
                account: index,
                window,
            })
            .collect();
    }
    let order = |p: &str| match p {
        "5h" => 0,
        "week" => 1,
        "month" => 2,
        _ => 3,
    };
    let main = acc.main_index();
    meters.sort_by(|&a, &b| {
        order(acc.windows[a].period)
            .cmp(&order(acc.windows[b].period))
            .then_with(|| (acc.windows[a].scoped as u8).cmp(&(acc.windows[b].scoped as u8)))
    });
    meters.truncate(3);
    meters.sort_by_key(|&i| Some(i) == main);
    meters
        .into_iter()
        .map(|window| FocusRef {
            account: index,
            window,
        })
        .collect()
}

fn run(text: String, strong: bool, tone: &str) -> Value {
    json!({ "text": text, "strong": strong, "tone": tone })
}

/// One line the agenda draws for a reset or an expiry.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    /// `e.t`: the instant the line names.
    pub t: i64,
    /// Index into the accounts the agenda was built from.
    pub account: usize,
    /// `e.what`: "Weekly limit resets", "Plan subscription ends", ...
    pub what: String,
    /// `"reset"` or `"exp"`.
    pub kind: &'static str,
    /// `e.amt` for an expiry ("20,000 credits left"), else empty.
    pub amt: String,
    /// `e.vals`: each window's own reading, for the reset line's "now …" runs.
    pub vals: Vec<(String, f64)>,
}

fn short_window_provider(provider: &str) -> bool {
    aac_providers::provider(provider)
        .and_then(|row| row.analytics.as_ref())
        .is_some_and(|analytics| analytics.short_windows)
}

fn reset_name(account: &Account, w: &QuotaWindow, first: bool) -> R<String> {
    if w.kind == "spend" {
        return Ok(if first { "Spend" } else { "spend" }.to_owned());
    }
    if w.scoped {
        return windows::scoped_model_label(&windows::stand_in(window_object(w)));
    }
    if short_window_provider(&account.provider) {
        return Ok(if !w.short.is_empty() {
            w.short.clone()
        } else {
            w.label.clone()
        });
    }
    let p = match w.period {
        "5h" => "5-hour",
        "week" => "Weekly",
        "month" => "Monthly",
        _ => {
            return Ok(if !w.label.is_empty() {
                w.label.clone()
            } else {
                "Usage".to_owned()
            });
        }
    };
    Ok(if first || p == "5-hour" {
        p.to_owned()
    } else {
        p.to_lowercase()
    })
}

fn reset_what(account: &Account, wins: &[usize]) -> R<String> {
    let list = account
        .windows
        .iter()
        .enumerate()
        .filter(|(i, _)| wins.contains(i))
        .map(|(_, w)| w)
        .collect::<Vec<_>>();
    if list.len() == 1 {
        let w = list[0];
        if w.scoped {
            return Ok(format!(
                "Weekly {} limit resets",
                windows::scoped_model_label(&windows::stand_in(window_object(w)))?
            ));
        }
        if w.kind == "spend" {
            return Ok("Spend limit resets".to_owned());
        }
        if short_window_provider(&account.provider) {
            return Ok(format!("{} limit resets", w.short));
        }
        return Ok(match w.period {
            "5h" => "5-hour limit resets".to_owned(),
            "week" => "Weekly limit resets".to_owned(),
            "month" => "Monthly limit resets".to_owned(),
            _ => format!("{} resets", w.label),
        });
    }
    let names = list
        .iter()
        .enumerate()
        .map(|(i, w)| reset_name(account, w, i == 0))
        .collect::<R<Vec<_>>>()?;
    let (last, rest) = names.split_last().expect("more than one name");
    Ok(format!("{} and {} limits reset", rest.join(", "), last))
}

fn window_object(w: &QuotaWindow) -> &Map<String, Value> {
    w.raw.as_object().expect("a window object")
}

/// `agendaEvents(accounts, now)`: every reset and expiry after `now`, one line per account and minute.
pub fn agenda_events(accounts: &[Account], now: i64) -> R<Vec<Event>> {
    let mut out: Vec<Event> = Vec::new();
    for (index, account) in accounts.iter().enumerate() {
        let mut resets: Vec<(i64, Vec<usize>)> = Vec::new();
        let add_reset = |w: usize, resets: &mut Vec<(i64, Vec<usize>)>| {
            let at = account.windows[w].reset_at.expect("a reset instant");
            let key = ecma_round_div(at);
            match resets.iter_mut().find(|(k, _)| *k == key) {
                Some((_, list)) => list.push(w),
                None => resets.push((key, vec![w])),
            }
        };
        for (i, w) in account.windows.iter().enumerate() {
            if !w.meter {
                continue;
            }
            if w.reset_at.is_some_and(|at| at > now) {
                add_reset(i, &mut resets);
            }
            if let Some(at) = w.expires_at.filter(|at| *at > now) {
                out.push(Event {
                    t: at,
                    account: index,
                    what: if w.plan_expiry {
                        "Plan subscription ends".to_owned()
                    } else {
                        format!("{} expires", w.label)
                    },
                    kind: "exp",
                    amt: String::new(),
                    vals: Vec::new(),
                });
            }
        }
        for (i, w) in account.windows.iter().enumerate() {
            if w.meter {
                continue;
            }
            let lab = &w.label;
            if let Some(at) = w.expires_at.filter(|at| *at > now)
                && !(w.remaining == Some(0.0))
            {
                let what = if regex_contains(lab, "reset pack", true) {
                    "Reset pack expires"
                } else if regex_contains(lab, "pack", true) {
                    "Credit pack expires"
                } else if regex_contains(lab, "bank", true) || regex_contains(lab, "reset", true) {
                    "Banked reset expires"
                } else {
                    ""
                };
                let what = if what.is_empty() {
                    format!("{lab} expires")
                } else {
                    what.to_owned()
                };
                let amt = match w.remaining {
                    Some(v) => windows::unit_amount(Some(v), w.unit.as_deref())?,
                    None => String::new(),
                };
                out.push(Event {
                    t: at,
                    account: index,
                    what,
                    kind: "exp",
                    amt,
                    vals: Vec::new(),
                });
            }
            if w.kind == "spend" && w.reset_at.is_some_and(|at| at > now) {
                add_reset(i, &mut resets);
            }
        }
        for (_, mut ws) in resets {
            let period_order = |p: &str| match p {
                "5h" => 0,
                "week" => 1,
                "month" => 2,
                _ => 3,
            };
            ws.sort_by(|&a, &b| {
                let a = &account.windows[a];
                let b = &account.windows[b];
                let spend = |w: &QuotaWindow| (w.kind == "spend") as u8;
                spend(a)
                    .cmp(&spend(b))
                    .then_with(|| (a.scoped as u8).cmp(&(b.scoped as u8)))
                    .then_with(|| period_order(a.period).cmp(&period_order(b.period)))
            });
            let vals = ws
                .iter()
                .filter_map(|&i| {
                    let w = &account.windows[i];
                    if w.kind == "spend" {
                        None
                    } else {
                        w.used
                            .map(|v| (reset_name(account, w, true).unwrap_or_default(), v))
                    }
                })
                .collect::<Vec<_>>();
            let t = ws
                .iter()
                .filter_map(|&i| account.windows[i].reset_at)
                .min()
                .expect("a reset instant");
            out.push(Event {
                t,
                account: index,
                what: reset_what(account, &ws)?,
                kind: "reset",
                amt: String::new(),
                vals,
            });
        }
    }
    out.sort_by(|a, b| {
        a.t.cmp(&b.t)
            .then_with(|| intl::collate(&accounts[a.account].email, &accounts[b.account].email))
    });
    Ok(out)
}

fn ecma_round_div(at: i64) -> i64 {
    (at + 30_000) / 60_000
}

fn regex_contains(text: &str, word: &str, ignore_case: bool) -> bool {
    if ignore_case {
        text.to_lowercase().contains(word)
    } else {
        text.contains(word)
    }
}

fn now_runs(event: &Event) -> R<Vec<Value>> {
    if event.kind == "exp" {
        return Ok(if event.amt.is_empty() {
            Vec::new()
        } else {
            vec![run(event.amt.clone(), false, "")]
        });
    }
    if event.vals.is_empty() {
        return Ok(Vec::new());
    }
    let value = |v: f64| -> R<Value> {
        let text = js::nf2(v)?;
        Ok(run(format!("{text}%"), true, analytics_quota::sev(Some(v))))
    };
    let first = &event.vals[0].1;
    if event.vals.len() == 1 || event.vals.iter().all(|(_, v)| v == first) {
        let mut out = vec![run("now ".to_owned(), false, ""), value(*first)?];
        if event.vals.len() == 1 {
            out.push(run(" used".to_owned(), false, ""));
        } else {
            out.push(run(" used each".to_owned(), false, ""));
        }
        return Ok(out);
    }
    let mut out = vec![run("now ".to_owned(), false, "")];
    let last = event.vals.len() - 1;
    for (i, (_, v)) in event.vals.iter().enumerate() {
        if i == 0 {
            out.push(value(*v)?);
        } else if i == last {
            out.push(run(" and ".to_owned(), false, ""));
            out.push(value(*v)?);
        } else {
            out.push(run(", ".to_owned(), false, ""));
            out.push(value(*v)?);
        }
    }
    out.push(run(" used".to_owned(), false, ""));
    Ok(out)
}

/// The agenda's own view (`agendaView`): whole local days split into two balanced columns, rows numbered in one
/// sequence across both.
#[derive(Clone, Debug, PartialEq)]
pub struct Agenda {
    /// `empty`: no reset or expiry after `now`.
    pub empty: bool,
    /// The first column's rows.
    pub a: Vec<Value>,
    /// The second column's rows.
    pub b: Vec<Value>,
}

/// `agendaView`: the upcoming resets and expiries, by local day, in two balanced columns.
pub fn agenda_view(accounts: &[Account], now: i64, zone: &Zone, style: intl::Style) -> R<Agenda> {
    let events = agenda_events(accounts, now)?;
    let today = analytics_time::day_start(zone, now).ok_or(Decline("zone"))?;
    let tomorrow = analytics_time::add_days(zone, today, 1).ok_or(Decline("zone"))?;
    let mut groups: Vec<(i64, Vec<&Event>)> = Vec::new();
    for e in &events {
        let d = analytics_time::day_start(zone, e.t).ok_or(Decline("zone"))?;
        match groups.last_mut() {
            Some((known, items)) if *known == d => items.push(e),
            _ => groups.push((d, vec![e])),
        }
    }
    let weight = |g: &(i64, Vec<&Event>)| 1.4 + g.1.len() as f64;
    let total: f64 = groups.iter().map(weight).sum();
    let mut cut = groups.len();
    let mut best = f64::INFINITY;
    let mut acc = 0.0;
    for (k, g) in groups.iter().enumerate() {
        acc += weight(g);
        let m = acc.max(total - acc);
        if k < groups.len() - 1 && m < best {
            best = m;
            cut = k + 1;
        }
    }
    let mut i = 0usize;
    let mut rows = |gs: &[(i64, Vec<&Event>)]| -> R<Vec<Value>> {
        let mut out = Vec::new();
        for (d, items) in gs {
            let n = ecma_round((*d - today) as f64 / DAY_MS);
            let (day, hint) = if *d == today {
                ("Today".to_owned(), analytics_view::wmd_txt(zone, *d))
            } else if *d == tomorrow {
                ("Tomorrow".to_owned(), analytics_view::wmd_txt(zone, *d))
            } else {
                (
                    analytics_view::wmd_txt(zone, *d).unwrap_or_default(),
                    Some(format!("in {n} days")),
                )
            };
            out.push(json!({
                "kind": "day", "day": day, "hint": hint.unwrap_or_default(), "time": "", "rel": "",
                "provider": "", "who": "", "what": "", "now": [], "tip": "", "i": i,
            }));
            i += 1;
            for e in items {
                let account = &accounts[e.account];
                let time = analytics_view::clock_txt(zone, style, e.t).ok_or(Decline("locale"))?;
                let until = analytics_view::until_txt(e.t as f64, now as f64);
                out.push(json!({
                    "kind": "line", "day": "", "hint": "",
                    "time": time,
                    "rel": if *d == today { until.clone() } else { String::new() },
                    "provider": account.provider,
                    "who": account.email,
                    "what": e.what,
                    "now": now_runs(e)?,
                    "tip": format!("{} · {}", analytics_view::time_txt(zone, style, e.t).ok_or(Decline("locale"))?, until),
                    "i": i,
                }));
                i += 1;
            }
        }
        Ok(out)
    };
    let a = rows(&groups[..cut])?;
    let b = rows(&groups[cut..])?;
    Ok(Agenda {
        empty: events.is_empty(),
        a,
        b,
    })
}

fn ecma_round(x: f64) -> i64 {
    aac_num::ecma::math_round(x) as i64
}

/// The agenda as the view JSON's `agenda` key.
pub fn agenda_json(agenda: &Agenda) -> Value {
    json!({ "empty": agenda.empty, "a": agenda.a, "b": agenda.b })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zone() -> Zone {
        let now = 1_795_003_200_000_i64;
        Zone::proven(
            now - 60 * analytics_time::D,
            now + 60 * analytics_time::D,
            &[[now - 60 * analytics_time::D, 0]],
        )
        .expect("a UTC window")
    }

    fn style() -> intl::Style {
        intl::Style {
            sep: " ",
            joiner: ", ",
        }
    }

    #[test]
    fn a_missing_reading_is_never_zero_and_a_passed_reset_is_no_reading() {
        let now = 1_795_003_200_000_i64;
        let account = serde_json::json!({
            "id": "a", "provider": "claude", "email": "a@example.invalid",
            "windows": [
                { "key": "five_hour", "label": "Five-hour usage", "usedPercent": 40, "windowMinutes": 300, "resetAt": "2026-11-18T06:00:00Z", "sampledAt": "2026-11-18T05:00:00Z" },
                { "key": "seven_day", "label": "Weekly usage", "usedPercent": 70, "windowMinutes": 10080, "resetAt": "2026-11-20T12:00:00Z", "sampledAt": "2026-11-18T12:00:00Z" }
            ]
        });
        let rows = accounts(
            &serde_json::json!({ "accounts": [] }),
            Some(&serde_json::json!({ "accounts": [account] })),
            None,
            now,
        )
        .expect("composed");
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert_eq!(row.main_index(), Some(1));
        assert_eq!(
            row.windows[0].used, None,
            "a reset that passed is no current reading"
        );
        assert_eq!(row.windows[1].used, Some(70.0));
    }

    #[test]
    fn api_credits_never_join_the_composed_expiry_agenda() {
        let now = 1_795_003_200_000_i64;
        let dashboard = json!({"accounts":[{"id":"fixture","label":"Fixture","provider":"claude","windows":[
            {"key":"api_credits","label":"API credits","kind":"balance","unit":"USD","remaining":42,"expiresAt":"2026-11-20T12:00:00Z"},
            {"key":"balance","label":"Balance","kind":"balance","unit":"USD","remaining":9,"expiresAt":"2026-11-20T12:00:00Z"},
            {"key":"credits","label":"Credits","kind":"balance","unit":"credits","remaining":3,"expiresAt":"2026-11-21T12:00:00Z"}
        ]}]});
        let rows = accounts(&json!({}), Some(&dashboard), None, now).expect("accounts");
        let agenda = agenda_view(&rows, now, &zone(), style()).expect("agenda");
        let lines = agenda
            .a
            .iter()
            .chain(&agenda.b)
            .filter(|r| r["kind"] == "line")
            .collect::<Vec<_>>();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["what"], "Balance expires");
        assert_eq!(lines[0]["now"][0]["text"], "$9.00");
        assert_eq!(lines[1]["what"], "Credits expires");
        assert_eq!(lines[1]["now"][0]["text"], "3 credits");
    }

    #[test]
    fn the_agenda_names_one_minute_once_and_keeps_a_missing_amount_out_of_the_line() {
        let now = 1_795_003_200_000_i64;
        let account = serde_json::json!({
            "id": "a", "provider": "claude", "email": "a@example.invalid",
            "windows": [
                { "key": "seven_day", "label": "Weekly usage", "usedPercent": 70, "windowMinutes": 10080, "resetAt": "2026-11-20T12:00:00Z" },
                { "key": "seven_day_fable", "label": "Weekly Fable usage", "usedPercent": 20, "windowMinutes": 10080, "resetAt": "2026-11-20T12:00:00Z" },
                { "key": "credits", "label": "Reset pack", "kind": "balance", "remaining": 0, "expiresAt": "2026-11-21T12:00:00Z" }
            ]
        });
        let rows = accounts(
            &serde_json::json!({}),
            Some(&serde_json::json!({ "accounts": [account] })),
            None,
            now,
        )
        .expect("composed");
        let events = agenda_events(&rows, now).expect("events");
        assert_eq!(
            events.len(),
            1,
            "two windows resetting in the same minute are one line"
        );
        assert_eq!(events[0].what, "Weekly and Fable limits reset");
        assert_eq!(events[0].vals.len(), 2);
        let agenda = agenda_view(&rows, now, &zone(), style()).expect("the agenda");
        assert!(!agenda.empty);
        assert_eq!(agenda.a.iter().filter(|r| r["kind"] == "line").count(), 1);
    }
}
