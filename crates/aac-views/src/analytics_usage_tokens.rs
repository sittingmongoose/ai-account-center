//! The Analytics token breakdown and cache-efficiency boxes: `analytics-usage.mjs`'s `tokensView` and `cacheView`,
//! with the block subtitles `usageView` gives them.
//!
//! The token box divides the range's four token types by the logged cost shares; the cache box is the read/write mix,
//! the hit rate and the savings at each provider's listed models' blended rates. Two rules hold: with none of the cost
//! logged the box says "Not logged", never `$0.00`; and a share the composer computed is written by the same
//! shortest-decimal rounding `Intl` uses, not by the readings' proven domain.

use crate::analytics_stats::{HourRow, TINY, Totals, TypeCosts, date_label, sum_rows, type_costs};
use crate::analytics_usage::{ActivityData, PageRange, PageState, TYPES};
use crate::analytics_usage_head::rows_in;
use crate::analytics_usage_head::{money_text, not_logged, share1, share2, tokc, tokx};
use crate::js::{R, Zone};
use aac_num::intl;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

/// `provName`: the block subtitle's provider, or "all providers".
pub fn prov_name(state: &PageState, data: &ActivityData) -> String {
    if state.prov.is_empty() || state.prov == "all" {
        "all providers".to_owned()
    } else {
        data.label(&state.prov)
    }
}

/// `tokensView`: the four token types' counts, shares and costs.
pub fn tokens_view(
    totals: &Totals,
    costs: &TypeCosts,
    cost_ok: bool,
    available: bool,
) -> Vec<Value> {
    if !available {
        return TYPES
            .iter()
            .map(|(key, _, label, _)| {
                json!({
                    "key": key, "label": label, "wt": 0, "wc": 0,
                    "tok": "Unavailable", "tokTip": "", "tokShare": "",
                    "cost": "Unavailable", "costShare": "",
                })
            })
            .collect();
    }
    let none = totals.partial && totals.cost <= TINY;
    TYPES
        .iter()
        .map(|(key, _, label, _)| {
            let token = value_of(totals, key);
            let cost = value_of_cost(costs, key);
            let ts = if totals.tok != 0.0 {
                token / totals.tok * 100.0
            } else {
                0.0
            };
            let cs = if cost_ok && totals.cost != 0.0 {
                cost / totals.cost * 100.0
            } else {
                0.0
            };
            json!({
                "key": key,
                "label": label,
                "wt": if ts > 0.0 { ts.max(0.6) } else { 0.0 },
                "wc": if cs > 0.0 { cs.max(0.6) } else { 0.0 },
                "tok": tokc(token),
                "tokTip": tokx(token),
                "tokShare": share1(ts),
                "cost": if !cost_ok {
                    "Unavailable".to_owned()
                } else if none {
                    not_logged()
                } else {
                    money_text(cost)
                },
                "costShare": if cost_ok && !none { share1(cs) } else { String::new() },
            })
        })
        .collect()
}

fn value_of(totals: &Totals, key: &str) -> f64 {
    match key {
        "in" => totals.input,
        "out" => totals.output,
        "cw" => totals.cache_write,
        _ => totals.cache_read,
    }
}

fn value_of_cost(costs: &TypeCosts, key: &str) -> f64 {
    match key {
        "in" => costs.input,
        "out" => costs.output,
        "cw" => costs.cache_write,
        _ => costs.cache_read,
    }
}

fn cache_side(token: f64, cost: f64, available: bool, share: String, note: &str) -> Value {
    json!({
        "tok": if available { tokc(token) } else { "Unavailable".to_owned() },
        "tip": if available { tokx(token) } else { "CLI usage logs unavailable".to_owned() },
        "share": if available { share } else { "Unavailable".to_owned() },
        "cost": cost,
        "w": token,
        "note": note,
    })
}

#[derive(Clone, Copy, Default)]
pub(crate) struct CacheSavings {
    pub reads: f64,
    pub usd: f64,
}

impl CacheSavings {
    pub(crate) fn add(&mut self, reads: f64, delta: f64) {
        self.reads += reads;
        self.usd += reads * delta / 1e6;
    }

    fn merge(&mut self, other: Self) {
        self.reads += other.reads;
        self.usd += other.usd;
    }

    fn with_more_coverage(self, alternative: Self) -> Self {
        if alternative.reads > self.reads {
            alternative
        } else {
            self
        }
    }

    fn from_hour(row: &Value) -> Option<Self> {
        let [count, amount] = row["cacheSavings"].as_array()?.as_slice() else {
            return None;
        };
        let reads = count.as_f64()?;
        let usd = amount.as_f64()?;
        let total = row["cacheReadTokens"].as_f64()?;
        (reads >= 0.0
            && reads.fract() == 0.0
            && reads <= total
            && total <= aac_num::ecma::MAX_SAFE_INTEGER as f64
            && total.fract() == 0.0
            && usd.is_finite()
            && usd >= 0.0
            && (reads > 0.0 || usd == 0.0))
            .then_some(Self { reads, usd })
    }
}

#[derive(Default)]
pub(crate) struct CachePricing<'a> {
    hours: HashMap<String, HashMap<i64, CacheSavings>>,
    days: &'a [Value],
    timezone: Option<&'a str>,
}

impl<'a> CachePricing<'a> {
    pub(crate) fn new(activity: &'a Value) -> Self {
        Self {
            days: activity["byDayModel"].as_array().map_or(&[], Vec::as_slice),
            timezone: activity["timezone"].as_str(),
            ..Self::default()
        }
    }

    pub(crate) fn record(&mut self, provider: &str, t: i64, row: &Value) {
        if let Some(savings) = CacheSavings::from_hour(row) {
            self.hours
                .entry(provider.to_owned())
                .or_default()
                .insert(t, savings);
        }
    }
}

#[derive(Default)]
struct RateMix {
    savings: CacheSavings,
    uniform: Option<f64>,
}

impl RateMix {
    fn add(&mut self, reads: f64, delta: f64) {
        if reads > 0.0 {
            if self.savings.reads == 0.0 {
                self.uniform = Some(delta);
            } else if self.uniform != Some(delta) {
                self.uniform = None;
            }
            self.savings.add(reads, delta);
        }
    }

    fn selected(&self, selected: f64, total: f64) -> Option<CacheSavings> {
        if selected == total && self.savings.reads <= total {
            return Some(self.savings);
        }
        if self.savings.reads != total {
            return None;
        }
        let mut result = CacheSavings::default();
        result.add(selected, self.uniform?);
        Some(result)
    }
}

#[derive(Default)]
struct DayReads {
    total: f64,
    selected: f64,
    accounted: f64,
    folded: f64,
    rates: RateMix,
    hourly: CacheSavings,
}

fn daily_savings(
    data: &ActivityData,
    rows: &[HourRow],
    provider: &str,
    pricing: &CachePricing<'_>,
) -> Option<CacheSavings> {
    if pricing.days.is_empty() {
        return None;
    }
    let zone = pricing.timezone?.parse::<chrono_tz::Tz>().ok()?;
    let day = |t| {
        Some(
            chrono::DateTime::from_timestamp_millis(t)?
                .with_timezone(&zone)
                .date_naive()
                .to_string(),
        )
    };
    let mut days = BTreeMap::<String, DayReads>::new();
    for h in data
        .hours
        .iter()
        .filter(|h| h.p == provider && h.cache_read > 0.0)
    {
        days.entry(day(h.t)?).or_default().total += h.cache_read;
    }
    for h in rows
        .iter()
        .filter(|h| h.p == provider && h.cache_read > 0.0)
    {
        let selected = days.get_mut(&day(h.t)?)?;
        selected.selected += h.cache_read;
        if let Some(summary) = pricing
            .hours
            .get(provider)
            .and_then(|hours| hours.get(&h.t))
        {
            selected.hourly.merge(*summary);
        }
    }
    let mut rates: BTreeMap<_, _> = data
        .models
        .iter()
        .filter(|m| m.provider == provider)
        .map(|m| {
            let delta = m.rate.as_ref().map(|r| (r.input - r.cache_read).max(0.0));
            (m.model.as_str(), (m.tok.cache_read, delta))
        })
        .collect();
    let mut folded = 0.0;
    for row in pricing.days.iter().filter(|v| v["provider"] == provider) {
        let reads = row["cacheReadTokens"].as_f64()?;
        if reads == 0.0 {
            continue;
        }
        let day = days.get_mut(row["date"].as_str()?)?;
        day.accounted += reads;
        if reads < 0.0 || reads.fract() != 0.0 || day.accounted > day.total {
            return None;
        }
        let model = row["model"].as_str()?;
        if !row["quality"].is_null() {
            continue;
        }
        if model == "Other models" {
            folded += reads;
            day.folded += reads;
            continue;
        }
        let Some((left, delta)) = rates.get_mut(model) else {
            continue;
        };
        *left -= reads;
        if *left < 0.0 {
            return None;
        }
        if let Some(delta) = *delta {
            day.rates.add(reads, delta);
        }
    }
    let mut remaining = RateMix::default();
    let mut remaining_reads = 0.0;
    for (reads, delta) in rates.into_values() {
        remaining_reads += reads;
        if let Some(delta) = delta {
            remaining.add(reads, delta);
        }
    }
    let mut savings = CacheSavings::default();
    let mut selected_folded = 0.0;
    let mut folded_days = CacheSavings::default();
    let mut folded_hours = CacheSavings::default();
    for mut day in days.into_values() {
        if day.accounted != day.total {
            return None;
        }
        if day.selected == 0.0 {
            continue;
        }
        if day.folded > 0.0 && remaining_reads == folded {
            if remaining.savings.reads == folded
                && let Some(delta) = remaining.uniform
            {
                day.rates.add(day.folded, delta);
            } else if day.selected == day.total {
                folded_days.merge(day.rates.savings);
                folded_hours.merge(day.hourly);
                selected_folded += day.folded;
                continue;
            }
        }
        let daily = day
            .rates
            .selected(day.selected, day.total)
            .unwrap_or_default();
        savings.merge(day.hourly.with_more_coverage(daily));
    }
    if selected_folded > 0.0 && selected_folded == folded {
        folded_days.merge(remaining.savings);
    }
    savings.merge(folded_hours.with_more_coverage(folded_days));
    Some(savings)
}

fn provider_savings(
    data: &ActivityData,
    rows: &[HourRow],
    provider: &str,
    selected: f64,
    pricing: &CachePricing<'_>,
) -> CacheSavings {
    let mut hourly = CacheSavings::default();
    if let Some(hours) = pricing.hours.get(provider) {
        let mut complete = true;
        for row in rows
            .iter()
            .filter(|r| r.p == provider && r.cache_read > 0.0)
        {
            if let Some(summary) = hours.get(&row.t) {
                hourly.merge(*summary);
            } else {
                complete = false;
            }
        }
        if complete {
            return hourly;
        }
    }
    let total = data
        .hours
        .iter()
        .filter(|r| r.p == provider)
        .map(|r| r.cache_read)
        .sum();
    let mut mix = RateMix::default();
    let mut model_reads = 0.0;
    for model in data.models.iter().filter(|m| m.provider == provider) {
        let reads = model.tok.cache_read;
        model_reads += reads;
        if let Some(rate) = &model.rate {
            mix.add(reads, (rate.input - rate.cache_read).max(0.0));
        }
    }
    if model_reads > total {
        return hourly;
    }
    let aggregate = mix.selected(selected, total).unwrap_or_default();
    if aggregate.reads == selected {
        return hourly.with_more_coverage(aggregate);
    }
    let reconciled = daily_savings(data, rows, provider, pricing).unwrap_or_default();
    hourly
        .with_more_coverage(reconciled)
        .with_more_coverage(aggregate)
}

pub(crate) fn cache_savings(
    data: &ActivityData,
    rows: &[HourRow],
    pricing: &CachePricing<'_>,
) -> (Option<f64>, bool) {
    let mut seen: Vec<&str> = Vec::new();
    for row in rows {
        if row.cache_read > 0.0 && !seen.contains(&row.p.as_str()) {
            seen.push(&row.p);
        }
    }
    let mut save = 0.0;
    let mut priced = false;
    let mut missing = false;
    for provider in seen {
        let selected = rows
            .iter()
            .filter(|r| r.p == provider)
            .map(|r| r.cache_read)
            .sum();
        let savings = provider_savings(data, rows, provider, selected, pricing);
        missing |= savings.reads < selected;
        priced |= savings.reads > 0.0;
        save += savings.usd;
    }
    (
        (save.is_finite() && (priced || !missing)).then_some(save),
        missing && priced,
    )
}

/// The cache box's JSON (`cacheView`), with the block's subtitle.
pub fn cache_view(
    data: &ActivityData,
    range: &PageRange,
    state: &PageState,
    zone: &Zone,
    style: intl::Style,
) -> R<Value> {
    cache_view_with_pricing(data, range, state, zone, style, &CachePricing::default())
}

pub(crate) fn cache_view_with_pricing(
    data: &ActivityData,
    range: &PageRange,
    state: &PageState,
    zone: &Zone,
    style: intl::Style,
    pricing: &CachePricing<'_>,
) -> R<Value> {
    let rows = rows_in(data, range, &state.prov);
    let totals = sum_rows(&rows);
    let activity = data.activity();
    let costs = type_costs(&activity, &rows);
    let available = data.available;
    let cost_ok = available && !data.cost_missing;
    let hit = if totals.cache_read + totals.cache_write > 0.0 {
        Some(totals.cache_read / (totals.cache_read + totals.cache_write) * 100.0)
    } else {
        None
    };
    let (saving, partial) = cache_savings(data, &rows, pricing);
    let saving =
        saving.filter(|_| available && (totals.cache_read > 0.0 || (cost_ok && !totals.partial)));
    let cache_cost = costs.cache_write + costs.cache_read;
    let tot = totals.cache_read + totals.cache_write;
    let sh = |v: f64| {
        if tot > 0.0 {
            share2(v / tot * 100.0)
        } else {
            "Unavailable".to_owned()
        }
    };
    let none = cost_ok && totals.partial && totals.cost <= TINY;
    let c = |v: f64| -> String {
        if !cost_ok {
            "Unavailable".to_owned()
        } else if none {
            not_logged()
        } else {
            money_text(v)
        }
    };
    let sub = format!(
        "{} · {}{}",
        date_label(zone, style, range.a2, range.b, range.now)
            .ok_or(crate::js::Decline("locale"))?,
        prov_name(state, data),
        if cost_ok && totals.partial {
            " · cost partial"
        } else {
            ""
        }
    );
    let read_share = sh(totals.cache_read);
    let write_share = sh(totals.cache_write);
    let reads = cache_side(
        totals.cache_read,
        if cost_ok && !none {
            totals.cache_read
        } else {
            0.0
        },
        available,
        read_share,
        "",
    );
    let writes = cache_side(
        totals.cache_write,
        if cost_ok && !none {
            totals.cache_write
        } else {
            0.0
        },
        available,
        write_share,
        if tot != 0.0 && totals.cache_write == 0.0 {
            "none logged"
        } else {
            ""
        },
    );
    Ok(json!({
        "hit": hit.unwrap_or(0.0),
        "hasHit": available && hit.is_some(),
        "hitText": if available && hit.is_some() { share2(hit.unwrap_or(0.0)) } else { "Unavailable".to_owned() },
        "save": saving.unwrap_or_default(),
        "hasSave": saving.is_some(),
        "savePartial": saving.is_some() && partial,
        "saveText": saving.map_or_else(|| "Unavailable".to_owned(), money_text),
        "ccost": if cost_ok && !none { cache_cost } else { 0.0 },
        "hasCcost": cost_ok && !none,
        "ccostText": c(cache_cost),
        "ccostShare": if cost_ok && !none { share1(if totals.cost != 0.0 { cache_cost / totals.cost * 100.0 } else { 0.0 }) } else { String::new() },
        "reads": { "tok": reads["tok"], "tip": reads["tip"], "share": reads["share"], "cost": c(value_of_cost(&costs, "cr")), "w": totals.cache_read },
        "writes": { "tok": writes["tok"], "tip": writes["tip"], "share": writes["share"], "cost": c(value_of_cost(&costs, "cw")), "w": totals.cache_write, "note": if tot != 0.0 && totals.cache_write == 0.0 { "none logged" } else { "" } },
        "readFrac": if tot > 0.0 { totals.cache_read / tot } else { 0.0 },
        "note": "Hit rate is cache reads divided by cache reads plus cache writes. Savings and costs are API-equivalent estimates, not a bill.",
        "sub": sub,
    }))
}

/// The token box's JSON (`{sub, rows}`).
pub fn tokens_json(
    data: &ActivityData,
    range: &PageRange,
    state: &PageState,
    zone: &Zone,
    style: intl::Style,
) -> R<Value> {
    let rows = rows_in(data, range, &state.prov);
    let totals = sum_rows(&rows);
    let activity = data.activity();
    let costs = type_costs(&activity, &rows);
    let cost_ok = !data.cost_missing;
    let sub = format!(
        "{} · {}{}",
        date_label(zone, style, range.a2, range.b, range.now)
            .ok_or(crate::js::Decline("locale"))?,
        prov_name(state, data),
        if cost_ok && totals.partial {
            " · cost partial"
        } else {
            ""
        }
    );
    Ok(json!({
        "sub": sub,
        "rows": tokens_view(&totals, &costs, cost_ok, data.available),
    }))
}
