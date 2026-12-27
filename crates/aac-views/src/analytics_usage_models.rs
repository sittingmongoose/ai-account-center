//! The Analytics cost-by-model block and its donut: `analytics-usage.mjs`'s `pageModels`, `modelShades`,
//! `modelRows` and `donutView`.
//!
//! Models are the division: every provider's rows of one model merge into one row, whose parts still add up to its
//! logged cost — at the parts' own rates when every part reconciles, else by token shares of the logged cost. A
//! model nothing is known about is `none`: its cost says "Not logged" (or "Unavailable"), never `$0.00`. The donut's
//! arcs are the models' shares (cost or tokens), the small ones grouped, and its legend has a row per arc.

use crate::analytics_stats::TINY;
use crate::analytics_time;
use crate::analytics_usage::{
    ActivityData, Model, PageState, Part, Rate, TYPES, Tok, by_provider_order,
};
use crate::analytics_usage_head::{and_list, money_text, share1, share2, tokc, tokx};
use crate::analytics_usage_providers::mark_of;
use crate::analytics_view;
use crate::js::{self, R, Zone};
use aac_num::{ecma, intl};
use serde_json::{Value, json};

/// `NOT_LOGGED`: a cost the logs do not carry and no listed rate prices.
pub const NOT_LOGGED: &str = "Not logged";
/// `FREE`: a listed zero rate's cost (a known price, never unknown).
pub const FREE: &str = "Free";

/// `isFreeRate`: a listed all-zero rate.
pub fn is_free_rate(rate: Option<&Rate>) -> bool {
    rate.is_some_and(|r| {
        r.source != "fallback"
            && r.days().is_empty()
            && !r.other_prices
            && !r.unlisted
            && !r.unlogged
            && r.input == 0.0
            && r.output == 0.0
            && r.cache_write == 0.0
            && r.cache_read == 0.0
    })
}

/// One page model row (`pageModels`'s return row).
#[derive(Clone, Debug, PartialEq)]
pub struct PageModel {
    /// `model`.
    pub model: String,
    /// `key`.
    pub key: String,
    /// `provider`: the mark of the only provider, or Muse for a muse-spark model, else empty.
    pub provider: String,
    /// `providers`: every provider that served it, in page order.
    pub providers: Vec<String>,
    /// `tools`: the tools whose logs hold it.
    pub tools: Vec<String>,
    /// The four token counts.
    pub tok: Tok,
    /// `total`.
    pub total: f64,
    /// `logged`.
    pub logged: f64,
    /// `unk`.
    pub unk: bool,
    /// `na`.
    pub na: bool,
    /// The four type costs.
    pub cost: Tok,
    /// `rate`.
    pub rate: Option<Rate>,
    /// How the four parts were found, as `Split::mode` names it.
    pub mode: &'static str,
    /// `unreconciled`.
    pub unreconciled: bool,
    /// `none`: nothing known (every part not logged or missing).
    pub none: bool,
}

fn kept(state: &PageState, provider: &str) -> bool {
    state.prov.is_empty() || state.prov == "all" || state.prov == provider
}

fn muse_spark(model: &str) -> bool {
    let lower = model.to_lowercase();
    lower
        .strip_prefix("muse-spark")
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('-') || rest.starts_with('_'))
}

/// `pageModels`: every provider's rows of one model merged into one.
pub fn page_models(data: &ActivityData, state: &PageState) -> Vec<PageModel> {
    let mut groups: Vec<(String, Vec<&Model>)> = Vec::new();
    for m in &data.models {
        if !kept(state, &m.provider) {
            continue;
        }
        match groups.iter_mut().find(|(model, _)| *model == m.model) {
            Some((_, parts)) => parts.push(m),
            None => groups.push((m.model.clone(), vec![m])),
        }
    }
    groups
        .into_iter()
        .map(|(model, parts)| {
            let mut providers: Vec<String> = Vec::new();
            for m in &parts {
                if !providers.contains(&m.provider) {
                    providers.push(m.provider.clone());
                }
            }
            let only = if providers.len() == 1 {
                providers[0].clone()
            } else if muse_spark(&model) && providers.iter().any(|p| p == "muse") {
                "muse".to_owned()
            } else {
                String::new()
            };
            let mut tools: Vec<String> = Vec::new();
            for m in &parts {
                for t in &m.tools {
                    if !tools.contains(t) {
                        tools.push(t.clone());
                    }
                }
            }
            let tok = Tok {
                input: parts.iter().map(|m| m.tok.input).sum(),
                output: parts.iter().map(|m| m.tok.output).sum(),
                cache_write: parts.iter().map(|m| m.tok.cache_write).sum(),
                cache_read: parts.iter().map(|m| m.tok.cache_read).sum(),
            };
            let total = tok.total();
            let logged: f64 = parts.iter().map(|m| m.logged.unwrap_or(0.0)).sum();
            let unk = parts.iter().any(|m| m.unk);
            let na = parts.iter().any(|m| m.logged.is_none());
            let exact = !unk && !na && parts.iter().all(|m| m.mode == "rates");
            let cost = if exact {
                Tok {
                    input: parts.iter().map(|m| m.cost.input).sum(),
                    output: parts.iter().map(|m| m.cost.output).sum(),
                    cache_write: parts.iter().map(|m| m.cost.cache_write).sum(),
                    cache_read: parts.iter().map(|m| m.cost.cache_read).sum(),
                }
            } else {
                let share = |value: f64| {
                    if total > 0.0 {
                        value / total * logged
                    } else {
                        0.0
                    }
                };
                Tok {
                    input: share(tok.input),
                    output: share(tok.output),
                    cache_write: share(tok.cache_write),
                    cache_read: share(tok.cache_read),
                }
            };
            let rate = crate::analytics_usage::join(parts.iter().map(|m| Part {
                price: m.rate.clone(),
                logged: m.logged.unwrap_or(0.0) > TINY,
                unlogged: m.unk || m.logged.is_none(),
            }));
            let unreconciled = parts.iter().any(|m| {
                data.unreconciled
                    .iter()
                    .any(|u| u.provider == m.provider && u.model == m.model)
            });
            providers.sort_by(|a, b| by_provider_order(a, b));
            PageModel {
                model: model.clone(),
                key: model,
                provider: mark_of(only.as_str()).to_owned(),
                providers,
                tools,
                tok,
                total,
                logged,
                unk,
                na,
                cost,
                rate,
                mode: if exact { "rates" } else { "shares" },
                unreconciled,
                none: (unk || na) && logged <= TINY,
            }
        })
        .collect()
}

fn active(m: &PageModel) -> bool {
    m.total > 0.0 || m.logged > 0.0 || m.unk
}

/// `modelsShown`: the active models, by cost or tokens.
pub fn models_shown(data: &ActivityData, state: &PageState) -> Vec<PageModel> {
    let mut list: Vec<PageModel> = page_models(data, state)
        .into_iter()
        .filter(active)
        .collect();
    if state.cbm_sort == "tokens" {
        list.sort_by(|a, b| {
            b.total
                .total_cmp(&a.total)
                .then_with(|| b.logged.total_cmp(&a.logged))
                .then_with(|| intl::collate(&a.model, &b.model))
        });
    } else {
        list.sort_by(|a, b| {
            b.logged
                .total_cmp(&a.logged)
                .then_with(|| b.total.total_cmp(&a.total))
                .then_with(|| intl::collate(&a.model, &b.model))
        });
    }
    list
}

/// `hiddenModels`: the models with nothing to show.
pub fn hidden_models(data: &ActivityData, state: &PageState) -> Vec<PageModel> {
    page_models(data, state)
        .into_iter()
        .filter(|m| !active(m))
        .collect()
}

pub(crate) fn model_cost(m: &PageModel) -> String {
    if m.none {
        if m.unk {
            NOT_LOGGED.to_owned()
        } else {
            "Unavailable".to_owned()
        }
    } else if is_free_rate(m.rate.as_ref()) && m.logged <= TINY {
        FREE.to_owned()
    } else {
        money_text(m.logged)
    }
}

/// `modelShades`: one colour per model in its family, full tone for the largest and lighter steps after it.
pub fn model_shades(list: &[PageModel]) -> Vec<(String, f64)> {
    let mixes = [1.0, 0.66, 0.42, 0.24];
    let mut sorted = list.to_vec();
    sorted.sort_by(|a, b| {
        b.logged
            .total_cmp(&a.logged)
            .then_with(|| b.total.total_cmp(&a.total))
            .then_with(|| intl::collate(&a.model, &b.model))
    });
    let neutral = sorted.iter().filter(|m| m.provider.is_empty()).count();
    let half = neutral.div_ceil(2);
    let mut counts: Vec<(String, usize)> = Vec::new();
    let mut out: Vec<(String, f64)> = Vec::new();
    for m in &sorted {
        let family = m.provider.clone();
        let i = match counts.iter_mut().find(|(f, _)| *f == family) {
            Some((_, n)) => {
                *n += 1;
                *n
            }
            None => {
                counts.push((family.clone(), 1));
                1
            }
        };
        let value = if !family.is_empty() || neutral <= mixes.len() {
            mixes[(i - 1).min(3)]
        } else {
            let k = if (i - 1) % 2 == 0 {
                (i - 1) as f64 / 2.0
            } else {
                half as f64 + (i - 2) as f64 / 2.0
            };
            (ecma::math_round((1.0 - 0.72 * k / (neutral - 1) as f64) * 1000.0) / 1000.0) as f64
        };
        out.push((m.key.clone(), value));
    }
    out
}

fn shade_of(shades: &[(String, f64)], key: &str) -> f64 {
    shades
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| *v)
        .unwrap_or(1.0)
}

fn io_status(r: f64) -> &'static str {
    if r >= 200.0 {
        "Extended thinking or large context loading. Expected for reasoning models."
    } else if r >= 50.0 {
        "More input than output. Typical for analysis tasks."
    } else if r >= 5.0 {
        "Balanced input to output ratio for typical coding tasks."
    } else {
        "More output than input. A generation-heavy workload."
    }
}

fn io_txt(v: f64) -> String {
    if v >= 10.0 {
        analytics_view::int_text(v).unwrap_or_else(|| "Unavailable".to_owned())
    } else {
        aac_num::intl::decimal2_any(v).unwrap_or_else(|| "Unavailable".to_owned())
    }
}

fn rate_source(source: &str) -> &'static str {
    match source {
        "builtin" => "CCS pricing table",
        "models-dev" => "models.dev rates, as CCS resolves them",
        "fallback" => {
            "CCS fallback rate for models it does not list, an estimate with a fallback rate"
        }
        _ => "CCS rate",
    }
}

fn rate_text(m: &PageModel, zone: &Zone) -> String {
    if is_free_rate(m.rate.as_ref()) {
        return "Free: this model has no per-token charge at its listed rate, so its cost is $0. It is a known price, never unknown.".to_owned();
    }
    if let Some(rate) = &m.rate {
        let base = format!(
            "{} in, {} out, {} cache write, {} cache read per million tokens; {}.",
            money_text(rate.input),
            money_text(rate.output),
            money_text(rate.cache_write),
            money_text(rate.cache_read),
            rate_source(&rate.source)
        );
        let days = rate
            .days()
            .iter()
            .filter_map(|at| analytics_view::md_txt(zone, *at))
            .collect::<Vec<_>>();
        let changed = !days.is_empty();
        let other = rate.other_prices;
        let mut said = String::new();
        if changed {
            said.push_str(&format!(" The price changed on {}.", and_list(&days)));
        }
        if other {
            said.push_str(" Other usage of this model has other prices.");
        }
        if rate.unlisted {
            said.push_str(
                " Some of its usage has no listed price; that cost was logged with the usage.",
            );
        }
        if rate.unlogged {
            said.push_str(
                " Some of its usage has no listed price and no logged cost. That cost is unknown and left out of the total; it is never counted as $0.",
            );
        }
        if (changed || other) && m.mode == "rates" {
            said.push_str(
                " Each hour is counted at its own price at that time, or at the price it was saved with.",
            );
        }
        let found = if m.mode == "shares" {
            " These rates do not reconcile with the logged estimate, so the split shows token shares."
        } else {
            " The four parts add up to the logged estimate."
        };
        return format!("{base}{said}{found}");
    }
    if m.none && m.unk {
        return "No cost is logged for this model and CCS lists no rate for it, so its cost is not logged. It is never counted as $0.".to_owned();
    }
    if m.unk {
        return "Part of this cost was logged with the usage; the rest has no logged cost and no listed rate, so it is not logged. The split shows token shares of the logged part.".to_owned();
    }
    "CCS lists no rate for this model; the cost was logged with the usage. The split shows token shares.".to_owned()
}

fn tool_names(tools: &[String]) -> String {
    let words: Vec<String> = crate::analytics_usage::tools()
        .iter()
        .filter(|(id, _)| tools.iter().any(|t| t == id))
        .map(|(_, label)| (*label).to_owned())
        .collect();
    and_list(&words)
}

/// `modelRows`: one row per shown model, with its split, ratio and rate words.
pub fn model_rows(
    data: &ActivityData,
    state: &PageState,
    window_text: &str,
    zone: &Zone,
) -> R<Vec<Value>> {
    let list = models_shown(data, state);
    let max = list
        .iter()
        .map(|m| m.logged.max(0.0))
        .fold(0.0_f64, f64::max)
        .max(f64::MIN_POSITIVE);
    let max = if max > 0.0 { max } else { 1.0 };
    let logged_total = list.iter().map(|m| m.logged.max(0.0)).sum::<f64>();
    let total = if logged_total > 0.0 {
        logged_total
    } else {
        1.0
    };
    let tot_tok: f64 = list.iter().map(|m| m.total).sum();
    let mut rows: Vec<Value> = Vec::new();
    for (i, m) in list.iter().enumerate() {
        let sum = m.cost.input + m.cost.output + m.cost.cache_write + m.cost.cache_read;
        let frac = |value: f64| if sum > 0.0 { value / sum } else { 0.0 };
        let io = if m.tok.output > 0.0 {
            Some(m.tok.input / m.tok.output)
        } else {
            None
        };
        let io_ctx = if m.tok.output > 0.0 {
            Some((m.tok.input + m.tok.cache_read + m.tok.cache_write) / m.tok.output)
        } else {
            None
        };
        let max_type = [
            m.cost.input,
            m.cost.output,
            m.cost.cache_write,
            m.cost.cache_read,
        ]
        .into_iter()
        .fold(0.0_f64, f64::max)
        .max(f64::MIN_POSITIVE);
        let max_type = if max_type > 0.0 { max_type } else { 1.0 };
        let partial = (m.unk || m.na) && !m.none;
        let free = !m.none && is_free_rate(m.rate.as_ref()) && m.logged <= TINY;
        let type_cost = |key: &str| -> String {
            if m.none {
                if m.unk {
                    NOT_LOGGED.to_owned()
                } else {
                    "Unavailable".to_owned()
                }
            } else if free {
                FREE.to_owned()
            } else {
                money_text(cost_of(&m.cost, key))
            }
        };
        let tools = if m.tools.is_empty() {
            String::new()
        } else {
            format!(" · {} logs", tool_names(&m.tools))
        };
        let labels: Vec<String> = m.providers.iter().map(|p| data.label(p)).collect();
        let from = format!("{}{tools}", and_list(&labels));
        let types: Vec<Value> = TYPES
            .iter()
            .map(|(key, _, _, long)| {
                let value = tok_of(&m.tok, key);
                json!({
                    "key": key,
                    "label": long,
                    "tok": if value != 0.0 { tokc(value) } else { "None".to_owned() },
                    "tip": tokx(value),
                    "cost": if value != 0.0 { type_cost(key) } else { money_text(0.0) },
                    "w": if cost_of(&m.cost, key) > 0.0 { (cost_of(&m.cost, key) / max_type * 100.0).max(1.5) } else { 0.0 },
                    "none": value == 0.0,
                })
            })
            .collect();
        rows.push(json!({
            "key": m.key,
            "name": m.model,
            "provider": m.provider,
            "idx": i,
            "w": if m.none { 0.0 } else { ((m.logged.max(0.0)) / max * 100.0).max(0.4) },
            "fin": frac(m.cost.input),
            "fout": frac(m.cost.output),
            "fcw": frac(m.cost.cache_write),
            "fcr": frac(m.cost.cache_read),
            "tipIn": format!("Input: {} for {}", type_cost("in"), tokx(m.tok.input)),
            "tipOut": format!("Output: {} for {}", type_cost("out"), tokx(m.tok.output)),
            "tipCw": format!("Cache write: {} for {}", type_cost("cw"), tokx(m.tok.cache_write)),
            "tipCr": format!("Cache read: {} for {}", type_cost("cr"), tokx(m.tok.cache_read)),
            "tok": tokc(m.total),
            "tokTip": format!("{} · {from}", tokx(m.total)),
            "cost": model_cost(m),
            "costNa": m.none,
            "partial": partial,
            "share": if m.none { String::new() } else { share1((m.logged.max(0.0)) / total * 100.0) },
            "sub": format!("{from} · {window_text}"),
            "usage": share1(if tot_tok != 0.0 { m.total / tot_tok * 100.0 } else { 0.0 }),
            "types": types,
            "io": match io {
                Some(v) => format!("{} to 1", io_txt(v)),
                None => "Unavailable".to_owned(),
            },
            "ioNote": match io {
                Some(v) => io_status(v).to_owned(),
                None => "No output was logged, so there is no ratio.".to_owned(),
            },
            "ioQuiet": match io {
                None => String::new(),
                Some(_) => format!(
                    "Uncached input divided by output, as in the original. Counting cache reads and writes as input, it is {} to 1: {}% of this model's input side arrived through the cache.",
                    io_txt(io_ctx.unwrap_or(0.0)),
                    share2((m.tok.cache_read + m.tok.cache_write) / (m.tok.input + m.tok.cache_read + m.tok.cache_write).max(1.0) * 100.0)
                ),
            },
            "rate": format!("{}{}", rate_text(m, zone), if partial { " The cost shown is partial." } else { "" }),
        }));
    }
    Ok(rows)
}

fn tok_of(tok: &Tok, key: &str) -> f64 {
    match key {
        "in" => tok.input,
        "out" => tok.output,
        "cw" => tok.cache_write,
        _ => tok.cache_read,
    }
}

fn cost_of(cost: &Tok, key: &str) -> f64 {
    match key {
        "in" => cost.input,
        "out" => cost.output,
        "cw" => cost.cache_write,
        _ => cost.cache_read,
    }
}

/// `donutView`: the model shares, their legend and the per-degree lookup.
pub fn donut_view(data: &ActivityData, state: &PageState, shades: &[(String, f64)]) -> Value {
    let cost = state.donut == "cost";
    let list = models_shown(data, state);
    let drawn: Vec<&PageModel> = if cost {
        list.iter().filter(|m| m.logged > TINY).collect()
    } else {
        list.iter().collect()
    };
    let value = |m: &PageModel| if cost { m.logged.max(0.0) } else { m.total };
    let total: f64 = drawn.iter().map(|m| value(m)).sum();
    let mut sorted = drawn.clone();
    sorted.sort_by(|a, b| value(b).total_cmp(&value(a)));
    let mut segs: Vec<&PageModel> = Vec::new();
    let mut small: Vec<&PageModel> = Vec::new();
    for m in &sorted {
        if total > 0.0 && value(m) / total < 0.01 {
            small.push(m);
        } else {
            segs.push(m);
        }
    }
    let idx_of = |m: &PageModel| {
        list.iter()
            .position(|x| x.key == m.key)
            .map_or(-1, |i| i as i64)
    };
    let segment = |m: &PageModel| -> Value {
        json!({
            "key": m.key, "name": m.model, "provider": m.provider,
            "mix": shade_of(shades, &m.key), "other": false, "v": value(m),
            "model": m.key, "tip": "", "idx": idx_of(m),
        })
    };
    let mut out: Vec<Value> = segs.iter().map(|m| segment(m)).collect();
    if small.len() == 1 {
        out.push(segment(small[0]));
    } else if !small.is_empty() {
        let v: f64 = small.iter().map(|m| value(m)).sum();
        out.push(json!({
            "key": "_other", "name": format!("{} smaller models", small.len()), "provider": "",
            "mix": 1.0, "other": true, "v": v, "model": "",
            "tip": small.iter().map(|m| m.model.clone()).collect::<Vec<_>>().join(", "), "idx": -1,
        }));
    }
    let mut a = 0.0;
    let mut rows: Vec<Value> = Vec::new();
    for s in out {
        let v = s["v"].as_f64().unwrap_or(0.0);
        let span = if total > 0.0 {
            v / total * std::f64::consts::PI * 2.0
        } else {
            0.0
        };
        let share_num = if total > 0.0 { v / total * 100.0 } else { 0.0 };
        let mut row = s.clone();
        row["a0"] = json!(a);
        row["a1"] = json!(a + span);
        row["share"] = json!(share1(share_num));
        row["shareNum"] = json!(share_num);
        row["value"] = if cost {
            json!(money_text(v))
        } else {
            json!(tokc(v))
        };
        row["valueTip"] = if cost { json!("") } else { json!(tokx(v)) };
        row["label"] = json!(total > 0.0 && v / total >= 0.05);
        if let Some(map) = row.as_object_mut() {
            map.remove("v");
        }
        a += span;
        rows.push(row);
    }
    let lut: Vec<i64> = (0..360)
        .map(|deg| {
            let a = (deg as f64 + 0.5) / 180.0 * std::f64::consts::PI;
            rows.iter()
                .position(|r| {
                    let a0 = r["a0"].as_f64().unwrap_or(0.0);
                    let a1 = r["a1"].as_f64().unwrap_or(0.0);
                    a >= a0 && a < a1
                })
                .map_or(-1, |i| i as i64)
        })
        .collect();
    let partial = cost && list.iter().any(|m| m.unk || m.na);
    let all_none = cost && drawn.is_empty() && list.iter().any(|m| m.unk);
    let all_free = cost
        && drawn.is_empty()
        && !all_none
        && !list.is_empty()
        && list.iter().all(|m| !m.unk && !m.na);
    let open = &state.donut_open;
    let leg = |seg: Value, kind: &str, arc: i64, is_open: bool| -> Value {
        json!({ "seg": seg, "kind": kind, "open": is_open, "arc": arc })
    };
    let child = |m: &PageModel, arc: i64, value_text: String, share_text: String| -> Value {
        leg(
            json!({
                "key": format!("{}:child", m.key), "name": m.model, "provider": m.provider,
                "mix": shade_of(shades, &m.key), "other": false, "model": m.key, "tip": "",
                "a0": 0.0, "a1": 0.0, "share": share_text, "shareNum": 0.0,
                "value": value_text, "valueTip": tokx(m.total), "label": false, "idx": idx_of(m),
            }),
            "child",
            arc,
            false,
        )
    };
    let mut legend: Vec<Value> = Vec::new();
    for (i, r) in rows.iter().enumerate() {
        if r["other"] == true {
            legend.push(leg(
                r.clone(),
                "group",
                i as i64,
                open.iter().any(|k| k == r["key"].as_str().unwrap_or("")),
            ));
            if open.iter().any(|k| k == r["key"].as_str().unwrap_or("")) {
                for m in &small {
                    legend.push(child(
                        m,
                        i as i64,
                        if cost {
                            money_text(value(m))
                        } else {
                            tokc(value(m))
                        },
                        share1(if total > 0.0 {
                            value(m) / total * 100.0
                        } else {
                            0.0
                        }),
                    ));
                }
            }
        } else {
            legend.push(leg(r.clone(), "seg", i as i64, false));
        }
    }
    let undrawn: Vec<&PageModel> = if cost {
        list.iter().filter(|m| m.logged <= TINY).collect()
    } else {
        Vec::new()
    };
    if !undrawn.is_empty() {
        let all_unk = undrawn.iter().all(|m| m.unk || m.na);
        let n = undrawn.len();
        let name = format!("{n} model{} not drawn", if n == 1 { "" } else { "s" });
        let why = if all_unk {
            "their cost is not logged"
        } else {
            "their cost is $0.00 or not logged"
        };
        legend.push(leg(
            json!({
                "key": "_undrawn", "name": name, "provider": "", "mix": 1.0, "other": true, "model": "",
                "tip": format!("No arc: a share of cost needs a logged or listed cost above $0.00, and {why}. Open to list them; each one's tip has its tokens."),
                "a0": 0.0, "a1": 0.0, "share": "", "shareNum": 0.0,
                "value": if all_unk { NOT_LOGGED.to_owned() } else { String::new() },
                "valueTip": tokx(undrawn.iter().map(|m| m.total).sum()),
                "label": false, "idx": -1,
            }),
            "group",
            -1,
            open.iter().any(|k| k == "_undrawn"),
        ));
        if open.iter().any(|k| k == "_undrawn") {
            let mut sorted_undrawn = undrawn.clone();
            sorted_undrawn.sort_by(|a, b| b.total.total_cmp(&a.total));
            for m in sorted_undrawn {
                legend.push(child(m, -1, model_cost(m), String::new()));
            }
        }
    }
    let centre = if cost {
        if all_none {
            NOT_LOGGED.to_owned()
        } else if all_free {
            FREE.to_owned()
        } else {
            money_text(total)
        }
    } else {
        tokc(total)
    };
    let centre_label = if cost {
        if all_free {
            "estimated cost, free models".to_owned()
        } else {
            format!(
                "estimated cost, {}",
                if partial {
                    "partial".to_owned()
                } else if rows.len() > 1 {
                    "all models".to_owned()
                } else {
                    "1 model".to_owned()
                }
            )
        }
    } else {
        format!(
            "tokens, {}",
            if rows.len() > 1 {
                "all models"
            } else {
                "1 model"
            }
        )
    };
    json!({
        "mode": if cost { "cost" } else { "tokens" },
        "segs": rows,
        "lut": lut,
        "legend": legend,
        "centre": centre,
        "centreLabel": centre_label,
        "centreShort": if cost { "cost" } else { "tokens" },
        "unit": if cost { "" } else { " tokens" },
        "empty": rows.is_empty() && !all_none && !all_free,
        "emptyText": if all_none {
            "No model in these logs has a logged cost.".to_owned()
        } else if all_free {
            "All model usage in these logs is free.".to_owned()
        } else {
            "No model activity in the logs.".to_owned()
        },
    })
}

/// `doubleReasoningNote`: the one line about hours whose output counts reasoning twice (the retired Codex cache).
pub fn double_reasoning_note(
    data: &ActivityData,
    zone: &Zone,
    style: intl::Style,
) -> R<Option<String>> {
    let _ = style;
    let Some(history) = &data.history else {
        return Ok(None);
    };
    let flagged: Vec<&Value> = history
        .quality
        .iter()
        .filter(|q| {
            q.get("flags")
                .and_then(Value::as_array)
                .is_some_and(|flags| {
                    flags
                        .iter()
                        .any(|f| f.as_str() == Some("outputIncludesReasoningTwice"))
                })
        })
        .collect();
    if flagged.is_empty() {
        return Ok(None);
    }
    let last = flagged
        .iter()
        .filter_map(|q| q.get("to").and_then(Value::as_i64))
        .max()
        .unwrap_or(0)
        - 1;
    let before = analytics_time::add_days(
        zone,
        analytics_time::day_start(zone, last).ok_or(js::Decline("zone"))?,
        1,
    )
    .ok_or(js::Decline("zone"))?;
    let mut tools: Vec<String> = Vec::new();
    for q in &flagged {
        let tool = q.get("tool").and_then(Value::as_str).unwrap_or("");
        if !tool.is_empty() && !tools.iter().any(|t| t == tool) {
            tools.push(tool.to_owned());
        }
    }
    Ok(Some(format!(
        "{} output before {} counts reasoning twice (old cache).",
        and_list(&tools),
        analytics_view::md_txt(zone, before).ok_or(js::Decline("locale"))?
    )))
}

/// The per-model block's range note (`wholeNote('models')`), empty when the answer matches the page range.
pub fn whole_note(data: &ActivityData, state: &PageState, zone: &Zone, now: i64) -> R<String> {
    let api_matches = if ["24h", "7d", "30d", "90d", "all"].contains(&state.range.as_str()) {
        data.api_preset == state.range
    } else if state.range == "custom" {
        data.api_key.starts_with("custom:")
            && data.api_key == crate::analytics_usage::api_range_for(state, now, zone)?
    } else {
        false
    };
    if api_matches || !data.available {
        return Ok(String::new());
    }
    let range_name = if state.range == "custom" {
        "custom".to_owned()
    } else {
        [
            ("24h", "24H"),
            ("7d", "7D"),
            ("30d", "30D"),
            ("90d", "90D"),
            ("month", "Month"),
            ("all", "All"),
        ]
        .iter()
        .find(|(id, _)| *id == state.range)
        .map(|(_, label)| (*label).to_owned())
        .unwrap_or_default()
    };
    Ok(format!(
        "Per-model data cover the logs read for {}, not the {range_name} range.",
        analytics_view::day_pair(zone, data.win0, data.win1.min(now), now)
            .ok_or(js::Decline("locale"))?
    ))
}

/// `provWords`: the provider's name and a trailing space, or none under All.
pub fn prov_words(data: &ActivityData, state: &PageState) -> String {
    if state.prov.is_empty() || state.prov == "all" {
        String::new()
    } else {
        format!("{} ", data.label(&state.prov))
    }
}

/// The `cbm` block: cost by model.
pub fn cbm_json(
    data: &ActivityData,
    state: &PageState,
    now: i64,
    zone: &Zone,
    style: intl::Style,
) -> R<Value> {
    let shown = models_shown(data, state);
    let hidden = hidden_models(data, state);
    let unreconciled: Vec<&PageModel> = shown.iter().filter(|m| m.unreconciled).collect();
    let not_logged_models: Vec<&PageModel> = shown.iter().filter(|m| m.unk).collect();
    let window_text = analytics_view::day_pair(zone, data.win0, data.win1.min(now), now)
        .ok_or(js::Decline("locale"))?;
    let mut foot: Vec<String> = Vec::new();
    if !hidden.is_empty() {
        foot.push(format!(
            "{} {} left out: no tokens or cost logged.",
            if hidden.len() == 1 {
                hidden[0].model.clone()
            } else {
                format!("{} entries", hidden.len())
            },
            if hidden.len() == 1 { "is" } else { "are" }
        ));
    }
    if !unreconciled.is_empty() {
        foot.push(format!(
            "{}: rates do not reconcile with the logged cost, so the split shows token shares.",
            unreconciled
                .iter()
                .map(|m| m.model.clone())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !not_logged_models.is_empty() {
        let names = if not_logged_models.len() <= 3 {
            and_list(
                &not_logged_models
                    .iter()
                    .map(|m| m.model.clone())
                    .collect::<Vec<_>>(),
            )
        } else {
            format!("{} models", not_logged_models.len())
        };
        foot.push(format!(
            "{names} {} cost with no logged amount and no listed rate: it shows as not logged and is left out of the totals.",
            if not_logged_models.len() == 1 { "has" } else { "have" }
        ));
    }
    let models_twice = double_reasoning_note(data, zone, style)?
        .map(|note| {
            format!(
                "{}; those hours are left out here.",
                note.trim_end_matches('.')
            )
        })
        .unwrap_or_default();
    let note = [whole_note(data, state, zone, now)?, models_twice]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let status_note = if data.available {
        String::new()
    } else if data.message.is_empty() {
        "CLI usage logs are unavailable.".to_owned()
    } else {
        data.message.clone()
    };
    let empty = if data.available {
        format!(
            "No model activity {}in the logs.",
            if state.prov.is_empty() || state.prov == "all" {
                String::new()
            } else {
                format!("for {} ", data.label(&state.prov))
            }
        )
    } else {
        status_note
    };
    Ok(json!({
        "sub": format!(
            "{} · {} model{} by {} · select one for detail",
            window_text,
            shown.len(),
            if shown.len() == 1 { "" } else { "s" },
            if state.cbm_sort == "tokens" { "tokens" } else { "cost" }
        ),
        "note": note,
        "sort": if state.cbm_sort == "tokens" { "tokens" } else { "cost" },
        "rows": model_rows(data, state, &window_text, zone)?,
        "foot": foot.join(" "),
        "empty": empty,
    }))
}

/// The `donut` block: the share of the logs read, with its legend.
pub fn donut_json(
    data: &ActivityData,
    state: &PageState,
    now: i64,
    zone: &Zone,
    style: intl::Style,
) -> R<Value> {
    let shown = models_shown(data, state);
    let shades = model_shades(&shown);
    let window_text = analytics_view::day_pair(zone, data.win0, data.win1.min(now), now)
        .ok_or(js::Decline("locale"))?;
    let models_twice = double_reasoning_note(data, zone, style)?
        .map(|note| {
            format!(
                "{}; those hours are left out here.",
                note.trim_end_matches('.')
            )
        })
        .unwrap_or_default();
    let note = [whole_note(data, state, zone, now)?, models_twice]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let mut value = donut_view(data, state, &shades);
    value["sub"] = json!(format!("Share of the logs read for {window_text}"));
    value["note"] = json!(note);
    Ok(value)
}

#[cfg(test)]
mod card_tests {
    use super::*;
    use crate::analytics_activity::{LiveState, store_activity_answer};
    use crate::analytics_usage::activity_data;
    use serde_json::json;

    const HOUR: i64 = 3_600_000;

    fn at(text: &str) -> i64 {
        aac_num::ecma::parse_instant(text).expect("an instant")
    }

    fn facts() -> ::serde_json::Value {
        let root = tempfile::tempdir().expect("tempdir");
        let mut resolver = crate::pricing::Resolver::over(root.path().join("no-cache.json"));
        let table = resolver.facts_table(
            &["gemini-4-argon".to_owned(), "gemini-3.8-flash".to_owned()],
            &[],
        );
        ::serde_json::Value::Object(table)
    }

    fn hour_row(hour: i64, tokens: [i64; 4]) -> ::serde_json::Value {
        json!([
            hour,
            0,
            0,
            ::serde_json::Value::Null,
            0,
            tokens[0],
            tokens[1],
            tokens[2],
            tokens[3],
            ::serde_json::Value::Null,
            ::serde_json::Value::Null,
            0,
            1,
            0
        ])
    }

    fn day_row(day: i64, tokens: [i64; 4], cost: Option<f64>) -> ::serde_json::Value {
        json!([
            day,
            0,
            0,
            ::serde_json::Value::Null,
            0,
            tokens[0],
            tokens[1],
            tokens[2],
            tokens[3],
            ::serde_json::Value::Null,
            cost.map(|usd| usd * 1e9),
            0,
            1,
            0,
            1
        ])
    }

    fn hour_of_a_dense_day(hour: i64, tokens: [i64; 4]) -> ::serde_json::Value {
        let mut row = hour_row(hour, tokens);
        row.as_array_mut().expect("a row").push(json!(0));
        row
    }

    fn answer(hours: &[::serde_json::Value], from: i64, to: i64) -> ::serde_json::Value {
        let range = json!({
            "tools": ["devin"],
            "routes": [],
            "models": ["gemini-4-argon"],
            "rows": hours,
            "sessions": {"sample": [], "signatures": [], "total": 0, "truncated": false},
            "quality": []
        });
        let live = LiveState {
            tz: "UTC".into(),
            sources: json!([]),
            refreshing: false,
            refreshing_remote: json!([]),
        };
        let zone = intl::Zone::proven(0, aac_num::ecma::MAX_TIME, &[[0, 0]]).expect("UTC zone");
        let pricing = crate::analytics_activity::Pricing::decode(Some(&facts()))
            .expect("the filed facts decode");
        let now = to;
        let answer = store_activity_answer(
            range,
            &json!({"computers": [], "sources": []}),
            json!({"provider": "all", "account": "all"})
                .as_object()
                .expect("query"),
            from as f64,
            now as f64,
            &live,
            Some(&zone),
            &pricing,
            Some(now as f64),
        )
        .expect("the activity answer");
        json!({
            "range": {"from": aac_num::ecma::to_iso_string(from), "to": aac_num::ecma::to_iso_string(to), "tz": "UTC"},
            "activity": answer.activity
        })
    }

    fn page() -> PageState {
        PageState {
            range: "30d".into(),
            from: None,
            to: None,
            prov: "all".into(),
            heat: "cost".into(),
            donut: "tokens".into(),
            cbm_sort: "cost".into(),
            donut_open: Vec::new(),
            split: false,
            cache: false,
        }
    }

    fn argon_hours() -> Vec<::serde_json::Value> {
        let tokens = [1_000_000, 100_000, 0, 10_000_000];
        vec![
            hour_row(at("2026-11-28T12:00:00Z"), tokens),
            hour_row(at("2026-12-10T12:00:00Z"), tokens),
        ]
    }

    #[test]
    fn a_model_whose_price_changed_inside_the_range_shows_the_price_and_an_exact_split() {
        let read = at("2026-12-26T00:00:00Z");
        let from = read - 30 * 24 * HOUR;
        let payload = answer(&argon_hours(), from, read);
        let data = activity_data(&payload, read).expect("activity");
        let state = page();
        let zone = intl::Zone::proven(0, aac_num::ecma::MAX_TIME, &[[0, 0]]).expect("UTC zone");
        let models = models_shown(&data, &state);
        let argon = models
            .iter()
            .find(|m| m.model == "gemini-4-argon")
            .expect("argon is shown");
        let cost = argon.cost;
        assert_eq!((cost.input, cost.output, cost.cache_read), (6.0, 3.0, 3.0));
        assert_eq!(argon.mode, "rates");
        let rate = argon.rate.as_ref().expect("a listed rate");
        assert_eq!((rate.input, rate.output, rate.cache_read), (4.0, 20.0, 0.2));
        assert_eq!(rate.days(), vec![at("2026-12-01T08:00:00Z")]);
        let text = rate_text(argon, &zone);
        assert!(
            text.contains(
                "The price changed on Dec 1. Each hour is counted at its own price at that time, or at the price it was saved with."
            ),
            "{text}"
        );
        assert!(text.contains("The four parts add up"), "{text}");
    }

    #[test]
    fn a_day_whose_price_changed_is_priced_from_its_hours() {
        let read = at("2026-12-26T00:00:00Z");
        let from = read - 300 * 24 * HOUR;
        let tokens = [2_000_000, 0, 0, 0];
        let rows = vec![
            hour_of_a_dense_day(at("2026-12-01T10:00:00Z"), tokens),
            day_row(at("2026-12-02T00:00:00Z"), tokens, None),
        ];
        let payload = answer(&rows, from, read);
        let data = activity_data(&payload, read).expect("activity");
        let state = page();
        let models = models_shown(&data, &state);
        let argon = models
            .iter()
            .find(|m| m.model == "gemini-4-argon")
            .expect("argon is shown");
        assert_eq!(
            argon.cost.input, 16.0,
            "Dec 1 counts its 10:00Z hour at 4 a million and Dec 2 its day at 4 a million"
        );
    }

    #[test]
    fn a_day_whose_price_did_not_change_is_priced_as_one_day() {
        let read = at("2026-12-26T00:00:00Z");
        let from = read - 300 * 24 * HOUR;
        let tokens = [2_000_000, 0, 0, 0];
        let rows = vec![day_row(at("2026-12-02T00:00:00Z"), tokens, None)];
        let payload = answer(&rows, from, read);
        let data = activity_data(&payload, read).expect("activity");
        let state = page();
        let models = models_shown(&data, &state);
        let argon = models
            .iter()
            .find(|m| m.model == "gemini-4-argon")
            .expect("argon is shown");
        assert_eq!(argon.cost.input, 8.0, "Dec 2 is one day at 4 a million");
    }

    #[test]
    fn a_model_whose_hours_hold_one_price_shows_that_price_and_no_change() {
        let read = at("2026-12-26T00:00:00Z");
        let from = read - 30 * 24 * HOUR;
        let tokens = [1_000_000, 100_000, 0, 10_000_000];
        let hours = vec![
            hour_row(at("2026-12-10T12:00:00Z"), tokens),
            hour_row(at("2026-12-11T12:00:00Z"), tokens),
        ];
        let payload = answer(&hours, from, read);
        let data = activity_data(&payload, read).expect("activity");
        let state = page();
        let zone = intl::Zone::proven(0, aac_num::ecma::MAX_TIME, &[[0, 0]]).expect("UTC zone");
        let models = models_shown(&data, &state);
        let argon = models
            .iter()
            .find(|m| m.model == "gemini-4-argon")
            .expect("argon is shown");
        let cost = argon.cost;
        assert_eq!((cost.input, cost.output, cost.cache_read), (8.0, 4.0, 4.0));
        let rate = argon.rate.as_ref().expect("a listed rate");
        assert!(
            rate.days().is_empty(),
            "the price did not change between these hours"
        );
        assert_eq!((rate.input, rate.output, rate.cache_read), (4.0, 20.0, 0.2));
        let text = rate_text(argon, &zone);
        assert!(!text.contains("The price changed"), "{text}");
        assert!(text.contains("The four parts add up"), "{text}");
    }

    fn row_of(
        hour: i64,
        tool: usize,
        route: Option<usize>,
        tokens: [i64; 4],
        cost: Option<f64>,
    ) -> ::serde_json::Value {
        json!([
            hour,
            0,
            tool,
            route,
            0,
            tokens[0],
            tokens[1],
            tokens[2],
            tokens[3],
            ::serde_json::Value::Null,
            cost.map(|usd| usd * 1e9),
            0,
            1,
            0
        ])
    }

    fn card_of(
        tools: &[&str],
        routes: &[&str],
        rows: &[::serde_json::Value],
        facts: ::serde_json::Value,
    ) -> (PageModel, String) {
        let to = at("2026-12-26T00:00:00Z");
        let from = to - 30 * 24 * HOUR;
        let range = json!({
            "tools": tools, "routes": routes, "models": ["gemini-4-argon"], "rows": rows,
            "sessions": {"sample": [], "signatures": [], "total": 0, "truncated": false}, "quality": []
        });
        let live = LiveState {
            tz: "UTC".into(),
            sources: json!([]),
            refreshing: false,
            refreshing_remote: json!([]),
        };
        let zone = intl::Zone::proven(0, aac_num::ecma::MAX_TIME, &[[0, 0]]).expect("UTC zone");
        let pricing = crate::analytics_activity::Pricing::decode(Some(&facts)).expect("facts");
        let answer = store_activity_answer(
            range,
            &json!({"computers": [], "sources": []}),
            json!({"provider": "all", "account": "all"})
                .as_object()
                .expect("query"),
            from as f64,
            to as f64,
            &live,
            Some(&zone),
            &pricing,
            Some(to as f64),
        )
        .expect("answer");
        let payload = json!({
            "range": {"from": aac_num::ecma::to_iso_string(from), "to": aac_num::ecma::to_iso_string(to), "tz": "UTC"},
            "activity": answer.activity
        });
        let data = activity_data(&payload, to).expect("activity");
        let models = models_shown(&data, &page());
        let shown: Vec<_> = models
            .into_iter()
            .filter(|m| m.model == "gemini-4-argon")
            .collect();
        assert_eq!(shown.len(), 1, "one card");
        let card = shown.into_iter().next().expect("card");
        let text = rate_text(&card, &zone);
        (card, text)
    }

    fn facts_of(routes: &[(&str, f64, &str)]) -> ::serde_json::Value {
        let mut table = facts();
        let base = table
            .as_object()
            .expect("table")
            .iter()
            .find(|(key, _)| key.starts_with("gemini-4-argon"))
            .expect("argon")
            .1
            .clone();
        let fields = table.as_object_mut().expect("table");
        for (route, factor, source) in routes {
            let mut own = base.clone();
            for (key, value) in own.as_object_mut().expect("row").iter_mut() {
                if key == "holdsFrom" {
                    for segment in value.as_array_mut().expect("segments").iter_mut() {
                        for (rate, value) in segment.as_object_mut().expect("segment").iter_mut() {
                            if rate != "at"
                                && let Some(rate) = value.as_f64()
                            {
                                *value = json!(rate * factor);
                            }
                        }
                    }
                } else if key == "source" {
                    *value = json!(source);
                } else if let Some(rate) = value.as_f64() {
                    *value = json!(rate * factor);
                }
            }
            fields.insert(format!("gemini-4-argon\0{route}"), own);
        }
        table
    }

    const TOKENS: [i64; 4] = [1_000_000, 100_000, 0, 10_000_000];
    const BIG_TOKENS: [i64; 4] = [2_000_000, 200_000, 0, 20_000_000];

    #[test]
    fn the_price_of_the_last_hour_is_shown_whichever_tool_was_composed_first() {
        for (first, second) in [("antigravity", "omp"), ("omp", "antigravity")] {
            let route = |tool: &str| (tool == "omp").then_some(0);
            let rows = [
                row_of(at("2026-11-28T12:00:00Z"), 0, route(first), TOKENS, None),
                row_of(at("2026-12-10T12:00:00Z"), 1, route(second), TOKENS, None),
            ];
            let (card, text) = card_of(
                &[first, second],
                &["google-antigravity"],
                &rows,
                facts_of(&[("google-antigravity", 1.0, "builtin")]),
            );
            let rate = card.rate.as_ref().expect("a rate");
            assert_eq!(rate.input, 4.0, "{first} composed before {second}");
            assert_eq!(
                rate.changed,
                vec![at("2026-12-01T08:00:00Z")],
                "{first} first"
            );
            assert!(!rate.other_prices, "{first} first: one price holds here");
            assert!(text.contains("The price changed on Dec 1."), "{text}");
            assert!(!text.contains("Other hours"), "{text}");
        }
    }

    #[test]
    fn two_routes_with_one_price_show_it() {
        let rows = [
            row_of(at("2026-12-10T12:00:00Z"), 0, Some(0), TOKENS, None),
            row_of(at("2026-12-11T12:00:00Z"), 0, Some(1), TOKENS, None),
        ];
        let (card, text) = card_of(
            &["omp"],
            &["google", "vivgrid"],
            &rows,
            facts_of(&[("google", 1.0, "builtin"), ("vivgrid", 1.0, "builtin")]),
        );
        assert_eq!(card.rate.as_ref().expect("a rate").input, 4.0);
        assert!(
            !card.rate.as_ref().expect("a rate").other_prices,
            "one price for every route: {text}"
        );
        assert!(!text.contains("The price changed"), "{text}");
        assert!(!text.contains("Other hours"), "{text}");
    }

    #[test]
    fn two_routes_with_two_prices_are_no_change_of_price() {
        let rows = [
            row_of(at("2026-12-10T12:00:00Z"), 0, Some(0), TOKENS, None),
            row_of(at("2026-12-11T12:00:00Z"), 0, Some(1), TOKENS, None),
            row_of(at("2026-12-12T12:00:00Z"), 0, Some(0), TOKENS, None),
        ];
        let (card, text) = card_of(
            &["omp"],
            &["google", "vivgrid"],
            &rows,
            facts_of(&[("google", 1.0, "builtin"), ("vivgrid", 0.5, "builtin")]),
        );
        assert!(card.rate.as_ref().expect("a rate").other_prices, "{text}");
        assert!(!text.contains("The price changed"), "{text}");
        assert!(
            text.contains("Other usage of this model has other prices."),
            "{text}"
        );
    }

    #[test]
    fn the_source_of_the_price_moves_with_the_last_hour() {
        let rows = [
            row_of(at("2026-12-10T12:00:00Z"), 0, Some(0), TOKENS, None),
            row_of(at("2026-12-11T12:00:00Z"), 0, Some(1), TOKENS, None),
        ];
        let backwards = [rows[1].clone(), rows[0].clone()];
        for pair in [rows, backwards] {
            let (card, text) = card_of(
                &["omp"],
                &["google", "vivgrid"],
                &pair,
                facts_of(&[("google", 1.0, "builtin"), ("vivgrid", 1.0, "models-dev")]),
            );
            let rate = card.rate.as_ref().expect("a rate");
            assert_eq!(rate.source, "models-dev", "{text}");
            assert!(!rate.other_prices, "one price, two lists: {text}");
            assert!(text.contains("models.dev rates"), "{text}");
        }
    }

    #[test]
    fn a_cost_saved_at_each_hours_price_says_each_hour_is_counted_at_its_own() {
        let rows = [
            row_of(at("2026-11-28T12:00:00Z"), 0, None, TOKENS, Some(4.0)),
            row_of(at("2026-12-10T12:00:00Z"), 0, None, TOKENS, Some(8.0)),
        ];
        let (card, text) = card_of(&["antigravity"], &[], &rows, facts());
        assert_eq!(card.mode, "rates");
        assert!(
            text.contains("The price changed on Dec 1. Each hour is counted at its own price at that time, or at the price it was saved with. The four parts add up to the logged estimate."),
            "{text}"
        );
    }

    #[test]
    fn a_split_at_the_logged_estimate_says_each_hour_is_counted_at_its_own() {
        let rows = [
            row_of(at("2026-11-28T12:00:00Z"), 0, None, TOKENS, Some(8.0)),
            row_of(at("2026-12-10T12:00:00Z"), 0, None, TOKENS, Some(8.0)),
        ];
        let (card, text) = card_of(&["antigravity"], &[], &rows, facts());
        assert_eq!(card.mode, "rates");
        assert!(
            text.contains("The price changed on Dec 1. Each hour is counted at its own price at that time, or at the price it was saved with."),
            "{text}"
        );
        assert!(!text.contains("price shown"), "{text}");
    }

    #[test]
    fn a_split_of_token_shares_says_the_rates_do_not_reconcile_beside_the_change() {
        let rows = [
            row_of(at("2026-11-28T12:00:00Z"), 0, None, TOKENS, Some(3.0)),
            row_of(at("2026-12-10T12:00:00Z"), 0, None, TOKENS, Some(3.0)),
        ];
        let (card, text) = card_of(&["antigravity"], &[], &rows, facts());
        assert_eq!(card.mode, "shares");
        assert!(
            text.contains("The price changed on Dec 1. These rates do not reconcile with the logged estimate, so the split shows token shares."),
            "{text}"
        );
    }

    #[test]
    fn other_hours_beside_the_change_say_the_hour_and_the_hours_after_it() {
        let rows = [
            row_of(at("2026-11-28T12:00:00Z"), 0, Some(0), TOKENS, None),
            row_of(at("2026-12-10T12:00:00Z"), 0, Some(0), TOKENS, None),
            row_of(at("2026-12-11T12:00:00Z"), 0, Some(1), TOKENS, None),
        ];
        let (card, text) = card_of(
            &["omp"],
            &["google", "vivgrid"],
            &rows,
            facts_of(&[("google", 1.0, "builtin"), ("vivgrid", 0.5, "builtin")]),
        );
        assert_eq!(card.rate.as_ref().expect("a rate").input, 2.0);
        let change = text.find("The price changed on Dec 1.").expect("the day");
        let other = text
            .find("Other usage of this model has other prices.")
            .expect("the other hours");
        assert!(change < other, "{text}");
    }

    #[test]
    fn other_hours_at_the_logged_estimate_say_the_estimate_adds_up() {
        let rows = [
            row_of(at("2026-12-10T12:00:00Z"), 0, Some(0), TOKENS, Some(4.0)),
            row_of(at("2026-12-11T12:00:00Z"), 0, Some(1), TOKENS, Some(4.0)),
        ];
        let (_card, text) = card_of(
            &["omp"],
            &["google", "vivgrid"],
            &rows,
            facts_of(&[("google", 1.0, "builtin"), ("vivgrid", 0.5, "builtin")]),
        );
        assert!(
            text.contains("Other usage of this model has other prices."),
            "{text}"
        );
        assert!(!text.contains("price shown"), "{text}");
        assert!(!text.contains("route's price"), "{text}");
    }

    #[test]
    fn other_hours_of_token_shares_are_said_and_nothing_more() {
        let rows = [
            row_of(at("2026-12-10T12:00:00Z"), 0, Some(0), TOKENS, Some(1.0)),
            row_of(at("2026-12-11T12:00:00Z"), 0, Some(1), TOKENS, Some(1.0)),
        ];
        let (card, text) = card_of(
            &["omp"],
            &["google", "vivgrid"],
            &rows,
            facts_of(&[("google", 1.0, "builtin"), ("vivgrid", 0.5, "builtin")]),
        );
        assert_eq!(card.mode, "shares");
        assert!(
            text.contains("Other usage of this model has other prices. These rates do not reconcile with the logged estimate, so the split shows token shares."),
            "{text}"
        );
    }

    #[test]
    fn the_change_and_the_other_hours_are_said_side_by_side() {
        let rows = [
            row_of(at("2026-11-28T12:00:00Z"), 0, Some(0), TOKENS, Some(8.0)),
            row_of(at("2026-12-10T12:00:00Z"), 0, Some(1), TOKENS, Some(8.0)),
            row_of(at("2026-12-11T12:00:00Z"), 0, Some(0), TOKENS, Some(8.0)),
        ];
        let (_card, text) = card_of(
            &["omp"],
            &["google", "vivgrid"],
            &rows,
            facts_of(&[("google", 1.0, "builtin"), ("vivgrid", 0.5, "builtin")]),
        );
        assert!(text.contains("The price changed on Dec 1."), "{text}");
        assert!(
            text.contains("Other usage of this model has other prices."),
            "{text}"
        );
        assert!(!text.contains("price shown"), "{text}");
    }

    #[test]
    fn a_route_with_the_older_price_keeps_the_later_hours_price() {
        let rows = [
            row_of(at("2026-11-28T12:00:00Z"), 0, None, TOKENS, None),
            row_of(at("2026-12-10T12:00:00Z"), 1, Some(0), TOKENS, None),
        ];
        let (card, text) = card_of(
            &["antigravity", "omp"],
            &["google"],
            &rows,
            facts_of(&[("google", 1.0, "builtin")]),
        );
        let rate = card.rate.as_ref().expect("the later hour's price");
        assert_eq!((rate.input, rate.output), (4.0, 20.0), "{text}");
        assert!(
            !text.contains("CCS lists no rate for this model"),
            "a price was listed: {text}"
        );
        assert!(
            text.contains("Other usage of this model has other prices."),
            "{text}"
        );
    }

    #[test]
    fn a_change_inside_one_routes_hours_is_said_when_another_route_has_the_later_hour() {
        let rows = [
            row_of(at("2026-12-10T12:00:00Z"), 0, None, BIG_TOKENS, None),
            row_of(at("2026-11-28T12:00:00Z"), 1, Some(0), TOKENS, None),
            row_of(at("2026-12-11T12:00:00Z"), 1, Some(0), TOKENS, None),
        ];
        let (card, text) = card_of(
            &["antigravity", "omp"],
            &["google"],
            &rows,
            facts_of(&[("google", 1.0, "builtin")]),
        );
        assert_eq!(
            card.rate.as_ref().expect("a rate").days(),
            vec![at("2026-12-01T08:00:00Z")],
            "{text}"
        );
        assert!(text.contains("The price changed on Dec 1."), "{text}");
    }

    #[test]
    fn a_route_on_the_stand_in_beside_a_listed_one_shows_the_listed_price() {
        for (listed_at, stand_in_at) in [
            ("2026-12-10T12:00:00Z", "2026-12-11T12:00:00Z"),
            ("2026-12-11T12:00:00Z", "2026-12-10T12:00:00Z"),
        ] {
            let rows = [
                row_of(at(listed_at), 0, Some(0), TOKENS, None),
                row_of(at(stand_in_at), 0, Some(1), TOKENS, None),
            ];
            let (card, text) = card_of(
                &["omp"],
                &["google", "vivgrid"],
                &rows,
                facts_of(&[("google", 1.0, "builtin"), ("vivgrid", 0.5, "fallback")]),
            );
            let rate = card.rate.as_ref().expect("the listed route's price");
            assert_eq!((rate.input, rate.output), (4.0, 20.0), "{text}");
            assert!(
                !text.contains("CCS lists no rate for this model"),
                "a price was listed: {text}"
            );
        }
    }

    fn facts_on_the_stand_in() -> ::serde_json::Value {
        let mut table = facts();
        if let Some(base) = table
            .as_object_mut()
            .expect("table")
            .get_mut("gemini-4-argon\0")
            && let Some(source) = base.as_object_mut().and_then(|row| row.get_mut("source"))
        {
            *source = json!("fallback");
        }
        table
    }

    #[test]
    fn a_model_on_the_stand_in_alone_keeps_its_stand_in_price() {
        let rows = [row_of(
            at("2026-12-10T12:00:00Z"),
            0,
            None,
            TOKENS,
            Some(8.0),
        )];
        let (card, text) = card_of(&["antigravity"], &[], &rows, facts_on_the_stand_in());
        assert!(card.rate.is_none(), "{text}");
        assert!(
            text.contains("CCS lists no rate for this model"),
            "the stand-in is no listed rate: {text}"
        );
    }

    #[test]
    fn two_tools_at_a_stand_in_price_say_the_cost_was_logged() {
        let rows = [
            row_of(at("2026-12-10T12:00:00Z"), 0, None, TOKENS, Some(8.0)),
            row_of(at("2026-12-11T12:00:00Z"), 1, Some(0), TOKENS, Some(4.0)),
        ];
        let (card, text) = card_of(
            &["antigravity", "omp"],
            &["google"],
            &rows,
            facts_of(&[("google", 1.0, "fallback")]),
        );
        assert_eq!(
            card.rate.as_ref().expect("the listed price").input,
            4.0,
            "{text}"
        );
        assert!(
            text.contains(
                "Some of its usage has no listed price; that cost was logged with the usage."
            ),
            "{text}"
        );
        assert!(!text.contains("no logged cost"), "{text}");
    }

    #[test]
    fn a_stand_in_tool_beside_a_listed_one_says_the_price_was_logged() {
        let rows = [
            row_of(at("2026-12-10T12:00:00Z"), 0, None, TOKENS, Some(8.0)),
            row_of(at("2026-12-11T12:00:00Z"), 1, Some(0), TOKENS, Some(4.0)),
        ];
        let (card, text) = card_of(
            &["antigravity", "omp"],
            &["vivgrid"],
            &rows,
            facts_of(&[("vivgrid", 1.0, "fallback")]),
        );
        assert_eq!(
            card.rate.as_ref().expect("the listed price").input,
            4.0,
            "{text}"
        );
        assert!(
            text.contains(
                "Some of its usage has no listed price; that cost was logged with the usage."
            ),
            "{text}"
        );
    }

    fn saved_model(
        provider: &str,
        rates: ::serde_json::Value,
        cost: Option<f64>,
    ) -> ::serde_json::Value {
        saved_row(provider, rates, cost, None)
    }

    fn saved_row(
        provider: &str,
        rates: ::serde_json::Value,
        cost: Option<f64>,
        fallback: Option<f64>,
    ) -> ::serde_json::Value {
        json!({
            "model": "gemini-4-argon",
            "provider": provider,
            "tools": [provider],
            "inputTokens": TOKENS[0],
            "outputTokens": TOKENS[1],
            "cacheCreationTokens": TOKENS[2],
            "cacheReadTokens": TOKENS[3],
            "estimatedCostUsd": cost,
            "fallbackCostUsd": fallback,
            "costByType": null,
            "costByTypeReconciled": false,
            "rates": rates,
        })
    }

    fn saved_rates() -> ::serde_json::Value {
        rates_at(None)
    }

    fn rates_at(used: Option<i64>) -> ::serde_json::Value {
        let mut rates = json!({
            "inputPerMillion": 4.0,
            "outputPerMillion": 20.0,
            "cacheCreationPerMillion": 0.0,
            "cacheReadPerMillion": 0.2,
            "source": "builtin",
        });
        if let (Some(used), Some(fields)) = (used, rates.as_object_mut()) {
            fields.insert("firstAt".into(), json!(used));
            fields.insert("usedAt".into(), json!(used));
        }
        rates
    }

    fn dearer_rates_at(used: i64) -> ::serde_json::Value {
        json!({
            "inputPerMillion": 6.0,
            "outputPerMillion": 30.0,
            "cacheCreationPerMillion": 0.0,
            "cacheReadPerMillion": 0.3,
            "source": "builtin",
            "firstAt": used,
            "usedAt": used,
        })
    }

    fn card_of_saved(models: Vec<::serde_json::Value>) -> (PageModel, String) {
        let now = at("2026-12-26T00:00:00Z");
        let payload = json!({
            "range": {
                "from": aac_num::ecma::to_iso_string(now - 30 * 24 * HOUR),
                "to": aac_num::ecma::to_iso_string(now),
                "tz": "UTC",
            },
            "activity": {
                "status": "ok",
                "totals": {
                    "inputTokens": TOKENS[0],
                    "outputTokens": TOKENS[1],
                    "cacheCreationTokens": TOKENS[2],
                    "cacheReadTokens": TOKENS[3],
                },
                "models": models,
            },
        });
        let data = activity_data(&payload, now).expect("activity");
        let zone = intl::Zone::proven(0, aac_num::ecma::MAX_TIME, &[[0, 0]]).expect("UTC zone");
        let shown: Vec<PageModel> = models_shown(&data, &page())
            .into_iter()
            .filter(|m| m.model == "gemini-4-argon")
            .collect();
        assert_eq!(
            shown.len(),
            1,
            "one card from {:?}",
            data.models
                .iter()
                .map(|m| (m.provider.clone(), m.has_cost))
                .collect::<Vec<_>>()
        );
        let card = shown.into_iter().next().expect("card");
        let text = rate_text(&card, &zone);
        (card, text)
    }

    #[test]
    fn a_part_with_no_listed_price_and_no_logged_cost_says_it_is_not_logged() {
        let (card, text) = card_of_saved(vec![
            saved_model("antigravity", saved_rates(), Some(8.0)),
            saved_model("claude", ::serde_json::Value::Null, None),
        ]);
        assert_eq!(card.rate.as_ref().expect("the listed price").input, 4.0);
        assert!(
            text.contains(
                "Some of its usage has no listed price and no logged cost. That cost is unknown and left out of the total; it is never counted as $0."
            ),
            "{text}"
        );
        assert!(!text.contains("that cost was logged"), "{text}");
    }

    const UNLISTED: &str =
        "Some of its usage has no listed price; that cost was logged with the usage.";
    const UNLOGGED: &str = "Some of its usage has no listed price and no logged cost.";

    fn the_five_kinds() -> Vec<(&'static str, ::serde_json::Value)> {
        let listed_at = at("2026-12-10T12:00:00Z");
        let later_at = at("2026-12-12T12:00:00Z");
        vec![
            (
                "listed",
                saved_row("claude", rates_at(Some(listed_at)), Some(4.0), None),
            ),
            (
                "listed later and dearer",
                saved_row("codex", dearer_rates_at(later_at), Some(6.0), None),
            ),
            (
                "no price, cost logged",
                saved_row("antigravity", ::serde_json::Value::Null, Some(8.0), None),
            ),
            (
                "no price, nothing logged",
                saved_row("cursor", ::serde_json::Value::Null, None, None),
            ),
            (
                "no price, some of each",
                saved_row("qwen", ::serde_json::Value::Null, Some(8.0), Some(3.0)),
            ),
        ]
    }

    fn permutations(items: &[usize]) -> Vec<Vec<usize>> {
        if items.is_empty() {
            return vec![Vec::new()];
        }
        let mut out = Vec::new();
        for (index, item) in items.iter().enumerate() {
            let mut rest = items.to_vec();
            rest.remove(index);
            for mut tail in permutations(&rest) {
                let mut one = vec![*item];
                one.append(&mut tail);
                out.push(one);
            }
        }
        out
    }

    #[test]
    fn every_order_of_the_five_kinds_of_parts_gives_one_price_and_one_set_of_words() {
        let kinds = the_five_kinds();
        let mut sets: Vec<Vec<usize>> = Vec::new();
        for size in [2usize, 3, 5] {
            for mask in 0u32..(1 << kinds.len()) {
                let pick: Vec<usize> = (0..kinds.len()).filter(|i| mask & (1 << i) != 0).collect();
                if pick.len() == size {
                    sets.push(pick);
                }
            }
        }
        assert_eq!(sets.len(), 21, "every two, every three, all five");
        let mut orders = 0;
        for set in sets {
            let mut first: Option<(Option<Rate>, String)> = None;
            for order in permutations(&set) {
                orders += 1;
                let rows: Vec<::serde_json::Value> =
                    order.iter().map(|i| kinds[*i].1.clone()).collect();
                let (card, text) = card_of_saved(rows);
                let names: Vec<&str> = order.iter().map(|i| kinds[*i].0).collect();
                let has = |name: &str| names.contains(&name);
                let priced = has("listed") || has("listed later and dearer");
                let shown = if has("listed later and dearer") {
                    Some(6.0)
                } else {
                    has("listed").then_some(4.0)
                };
                assert_eq!(
                    card.rate.as_ref().map(|rate| rate.input),
                    shown,
                    "{names:?}"
                );
                if priced {
                    assert_eq!(
                        text.contains(UNLISTED),
                        has("no price, cost logged") || has("no price, some of each"),
                        "{names:?}: {text}"
                    );
                    assert_eq!(
                        text.contains(UNLOGGED),
                        has("no price, nothing logged") || has("no price, some of each"),
                        "{names:?}: {text}"
                    );
                } else {
                    assert!(!text.contains(UNLISTED), "{names:?}: {text}");
                    assert!(!text.contains(UNLOGGED), "{names:?}: {text}");
                }
                match &first {
                    None => first = Some((card.rate.clone(), text)),
                    Some((rate, said)) => {
                        assert_eq!(&card.rate, rate, "{names:?}");
                        assert_eq!(&text, said, "{names:?}");
                    }
                }
            }
        }
        assert_eq!(orders, 200, "every order of every set");
    }

    fn route_card(
        listed_hours: &[i64],
        stand_in_hours: &[(i64, Option<f64>)],
    ) -> (PageModel, String) {
        let mut rows = Vec::new();
        for hour in listed_hours {
            rows.push(row_of(*hour, 0, Some(0), TOKENS, None));
        }
        for (hour, cost) in stand_in_hours {
            rows.push(row_of(*hour, 0, Some(1), TOKENS, *cost));
        }
        card_of(
            &["omp"],
            &["google", "vivgrid"],
            &rows,
            facts_of(&[("google", 1.0, "builtin"), ("vivgrid", 0.5, "fallback")]),
        )
    }

    #[test]
    fn a_stand_in_route_beside_a_listed_one_says_what_its_own_cost_is() {
        let listed_at = at("2026-12-10T12:00:00Z");
        let stand_in_at = at("2026-12-11T12:00:00Z");
        for listed in [vec![listed_at], vec![stand_in_at]] {
            let other = if listed[0] == listed_at {
                stand_in_at
            } else {
                listed_at
            };
            for (hours, logged, unlogged) in [
                (vec![(other, Some(8.0))], true, false),
                (vec![(other, None)], false, true),
                (
                    vec![(other, Some(8.0)), (other + 2 * HOUR, None)],
                    true,
                    true,
                ),
            ] {
                let (card, text) = route_card(&listed, &hours);
                assert_eq!(
                    card.rate.as_ref().expect("the listed price").input,
                    4.0,
                    "{text}"
                );
                assert_eq!(text.contains(UNLISTED), logged, "{hours:?}: {text}");
                assert_eq!(text.contains(UNLOGGED), unlogged, "{hours:?}: {text}");
            }
        }
    }

    fn tool_card(
        listed_hours: &[i64],
        stand_in_hours: &[(i64, Option<f64>)],
    ) -> (PageModel, String) {
        let mut rows = Vec::new();
        for hour in listed_hours {
            rows.push(row_of(*hour, 0, None, TOKENS, None));
        }
        for (hour, cost) in stand_in_hours {
            rows.push(row_of(*hour, 1, Some(0), TOKENS, *cost));
        }
        card_of(
            &["antigravity", "omp"],
            &["vivgrid"],
            &rows,
            facts_of(&[("vivgrid", 0.5, "fallback")]),
        )
    }

    #[test]
    fn a_stand_in_tool_beside_a_listed_one_says_what_its_own_cost_is() {
        let listed_at = at("2026-12-10T12:00:00Z");
        let stand_in_at = at("2026-12-11T12:00:00Z");
        for listed in [vec![listed_at], vec![stand_in_at]] {
            let other = if listed[0] == listed_at {
                stand_in_at
            } else {
                listed_at
            };
            for (hours, logged, unlogged) in [
                (vec![(other, Some(8.0))], true, false),
                (vec![(other, None)], false, true),
                (
                    vec![(other, Some(8.0)), (other + 2 * HOUR, None)],
                    true,
                    true,
                ),
            ] {
                let (card, text) = tool_card(&listed, &hours);
                assert_eq!(
                    card.rate.as_ref().expect("the listed price").input,
                    4.0,
                    "{text}"
                );
                assert_eq!(text.contains(UNLISTED), logged, "{hours:?}: {text}");
                assert_eq!(text.contains(UNLOGGED), unlogged, "{hours:?}: {text}");
            }
        }
    }

    #[test]
    fn every_part_on_the_stand_in_keeps_the_words_of_a_model_without_a_listed_price() {
        for rows in [
            vec![row_of(
                at("2026-12-10T12:00:00Z"),
                0,
                Some(0),
                TOKENS,
                Some(8.0),
            )],
            vec![
                row_of(at("2026-12-10T12:00:00Z"), 0, Some(0), TOKENS, Some(8.0)),
                row_of(at("2026-12-11T12:00:00Z"), 0, Some(0), TOKENS, None),
            ],
        ] {
            let (card, text) = card_of(
                &["omp"],
                &["vivgrid"],
                &rows,
                facts_of(&[("vivgrid", 0.5, "fallback")]),
            );
            assert!(card.rate.is_none(), "{text}");
            assert!(
                text.contains("no listed") || text.contains("CCS lists no rate"),
                "no listed rate said: {text}"
            );
            assert!(!text.contains(UNLISTED), "{text}");
            assert!(!text.contains(UNLOGGED), "{text}");
        }
    }

    #[test]
    fn every_part_listed_says_neither_sentence() {
        for (listed_at, later_at) in [
            ("2026-12-10T12:00:00Z", "2026-12-11T12:00:00Z"),
            ("2026-12-11T12:00:00Z", "2026-12-10T12:00:00Z"),
        ] {
            let (card, text) = card_of(
                &["omp"],
                &["google", "vivgrid"],
                &[
                    row_of(at(listed_at), 0, Some(0), TOKENS, None),
                    row_of(at(later_at), 0, Some(1), TOKENS, None),
                ],
                facts_of(&[("google", 1.0, "builtin"), ("vivgrid", 0.5, "builtin")]),
            );
            assert!(card.rate.is_some(), "{text}");
            assert!(!text.contains(UNLISTED), "{text}");
            assert!(!text.contains(UNLOGGED), "{text}");
        }
    }

    #[test]
    fn the_order_of_the_parts_does_not_change_the_price_or_the_words() {
        let rows = [
            row_of(at("2026-11-28T12:00:00Z"), 0, Some(0), TOKENS, Some(4.0)),
            row_of(at("2026-12-10T12:00:00Z"), 0, Some(1), TOKENS, Some(8.0)),
            row_of(at("2026-12-11T12:00:00Z"), 1, Some(0), TOKENS, Some(8.0)),
        ];
        let facts = facts_of(&[("google", 1.0, "builtin"), ("vivgrid", 0.5, "builtin")]);
        let orders: [[usize; 3]; 6] = [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ];
        let mut first: Option<(Rate, String)> = None;
        for order in orders {
            let parts: Vec<::serde_json::Value> = order.iter().map(|i| rows[*i].clone()).collect();
            let (card, text) = card_of(
                &["omp", "antigravity"],
                &["google", "vivgrid"],
                &parts,
                facts.clone(),
            );
            let rate = card.rate.clone().expect("a rate");
            match &first {
                None => first = Some((rate, text)),
                Some((rate0, text0)) => {
                    assert_eq!(rate.input, rate0.input, "{order:?}");
                    assert_eq!(rate.output, rate0.output, "{order:?}");
                    assert_eq!(rate.source, rate0.source, "{order:?}");
                    assert_eq!(rate.changed, rate0.changed, "{order:?}");
                    assert_eq!(rate.other_prices, rate0.other_prices, "{order:?}");
                    assert_eq!(&text, text0, "{order:?}");
                }
            }
        }
    }

    mod the_cards_words {
        use super::*;

        const NO_LIST: &str = "CCS lists no rate for this model";
        const OTHER: &str = "Other usage of this model has other prices.";
        const DEC_1: &str = "The price changed on Dec 1.";

        fn flat(price: [f64; 4], source: &str) -> ::serde_json::Value {
            json!({
                "inputPerMillion": price[0], "outputPerMillion": price[1],
                "cacheCreationPerMillion": price[2], "cacheReadPerMillion": price[3],
                "source": source
            })
        }

        fn stepped(steps: &[(&str, [f64; 4])], source: &str) -> ::serde_json::Value {
            let mut row = flat(steps[0].1, source);
            let later: Vec<_> = steps[1..]
                .iter()
                .map(|(moment, price)| {
                    json!({
                        "at": at(moment),
                        "inputPerMillion": price[0], "outputPerMillion": price[1],
                        "cacheCreationPerMillion": price[2], "cacheReadPerMillion": price[3]
                    })
                })
                .collect();
            row["holdsFrom"] = json!(later);
            row
        }

        fn table(rows: &[(&str, ::serde_json::Value)]) -> ::serde_json::Value {
            let mut table = facts();
            for (route, row) in rows {
                table[format!("gemini-4-argon\0{route}")] = row.clone();
            }
            table
        }

        fn two_routes(
            first: (&str, Option<f64>),
            second: (&str, Option<f64>),
            facts: &::serde_json::Value,
        ) -> [(PageModel, String); 2] {
            let rows = [
                row_of(at(first.0), 0, Some(0), TOKENS, first.1),
                row_of(at(second.0), 0, Some(1), TOKENS, second.1),
            ];
            let turned = [rows[1].clone(), rows[0].clone()];
            [rows, turned]
                .map(|rows| card_of(&["omp"], &["google", "vivgrid"], &rows, facts.clone()))
        }

        const STAND_IN: [f64; 4] = [3.0, 15.0, 3.75, 0.3];

        #[test]
        fn a_listed_price_with_the_numbers_of_the_stand_in_stays_on_the_card() {
            let mut wrong = Vec::new();
            for (listed_at, stand_in_at) in [
                ("2026-12-10T12:00:00Z", "2026-12-11T12:00:00Z"),
                ("2026-12-11T12:00:00Z", "2026-12-10T12:00:00Z"),
                ("2026-12-10T12:00:00Z", "2026-12-10T12:00:00Z"),
            ] {
                let facts = table(&[
                    ("google", flat(STAND_IN, "models-dev")),
                    ("vivgrid", flat(STAND_IN, "fallback")),
                ]);
                for (turn, (card, text)) in
                    two_routes((listed_at, None), (stand_in_at, Some(7.5)), &facts)
                        .into_iter()
                        .enumerate()
                {
                    let shown = card.rate.as_ref().map(|rate| rate.input);
                    if shown != Some(3.0) || !text.contains(UNLISTED) {
                        wrong.push(format!(
                            "listed {listed_at}, stand-in {stand_in_at}, turn {turn}: {shown:?}: {text}"
                        ));
                    }
                }
            }
            assert!(wrong.is_empty(), "{wrong:#?}");
        }

        #[test]
        fn a_listed_price_with_other_numbers_stays_on_the_card() {
            for (listed_at, stand_in_at) in [
                ("2026-12-10T12:00:00Z", "2026-12-11T12:00:00Z"),
                ("2026-12-11T12:00:00Z", "2026-12-10T12:00:00Z"),
                ("2026-12-10T12:00:00Z", "2026-12-10T12:00:00Z"),
            ] {
                let facts = table(&[
                    ("google", flat([5.0, 25.0, 6.25, 0.5], "models-dev")),
                    ("vivgrid", flat(STAND_IN, "fallback")),
                ]);
                for (card, text) in two_routes((listed_at, None), (stand_in_at, Some(7.5)), &facts)
                {
                    assert_eq!(card.rate.map(|rate| rate.input), Some(5.0), "{text}");
                    assert!(text.contains(UNLISTED), "{text}");
                }
            }
        }

        #[test]
        fn one_price_from_two_lists_at_one_hour_names_one_list_in_both_orders() {
            let hour = "2026-12-10T12:00:00Z";
            let facts = table(&[
                ("google", flat([5.0, 25.0, 6.25, 0.5], "builtin")),
                ("vivgrid", flat([5.0, 25.0, 6.25, 0.5], "models-dev")),
            ]);
            let [first, turned] = two_routes((hour, None), (hour, None), &facts);
            assert_eq!(first.1, turned.1);
        }

        #[test]
        fn two_lists_at_two_hours_name_the_later_one_in_both_orders() {
            let facts = table(&[
                ("google", flat([5.0, 25.0, 6.25, 0.5], "builtin")),
                ("vivgrid", flat([5.0, 25.0, 6.25, 0.5], "models-dev")),
            ]);
            let [first, turned] = two_routes(
                ("2026-12-10T12:00:00Z", None),
                ("2026-12-11T12:00:00Z", None),
                &facts,
            );
            assert_eq!(first.1, turned.1);
            assert!(first.1.contains("models.dev rates"), "{}", first.1);
        }

        fn two_tools(first: &str, second: &str) -> (PageModel, String) {
            let rows = [
                row_of(at(first), 0, None, TOKENS, None),
                row_of(at(second), 1, Some(0), TOKENS, None),
            ];
            card_of(
                &["antigravity", "omp"],
                &["google"],
                &rows,
                facts_of(&[("google", 1.0, "builtin")]),
            )
        }

        #[test]
        fn a_price_that_changed_between_two_tools_hours_says_the_day() {
            let (_card, text) = two_tools("2026-11-28T12:00:00Z", "2026-12-10T12:00:00Z");
            assert!(text.contains(DEC_1), "{text}");
        }

        #[test]
        fn the_same_two_hours_of_one_tool_say_the_day() {
            let rows = [
                row_of(at("2026-11-28T12:00:00Z"), 0, None, TOKENS, None),
                row_of(at("2026-12-10T12:00:00Z"), 0, None, TOKENS, None),
            ];
            let (_card, text) = card_of(&["antigravity"], &[], &rows, facts());
            assert!(text.contains(DEC_1), "{text}");
            assert!(!text.contains(OTHER), "{text}");
        }

        #[test]
        fn two_prices_inside_one_hour_do_not_speak_of_other_hours() {
            let hour = "2026-12-10T12:00:00Z";
            let facts = facts_of(&[("google", 1.0, "builtin"), ("vivgrid", 0.5, "builtin")]);
            let [(_, text), _] = two_routes((hour, None), (hour, None), &facts);
            assert!(!text.contains("Other hours"), "{text}");
        }

        #[test]
        fn two_routes_of_one_list_at_two_prices_are_two_prices() {
            let facts = facts_of(&[("google", 1.0, "builtin"), ("vivgrid", 0.5, "builtin")]);
            for (_, text) in two_routes(
                ("2026-12-10T12:00:00Z", None),
                ("2026-12-10T13:00:00Z", None),
                &facts,
            ) {
                assert!(text.contains(OTHER), "one list, two prices: {text}");
            }
        }

        #[test]
        fn a_day_is_named_only_where_the_price_that_holds_it_was_used_across_it() {
            let unchanged = flat([4.0, 20.0, 0.0, 2.0], "builtin");
            let dec_one = stepped(
                &[
                    ("2026-11-01T00:00:00Z", [4.0, 20.0, 0.0, 2.0]),
                    ("2026-12-01T08:00:00Z", [8.0, 40.0, 0.0, 4.0]),
                ],
                "builtin",
            );
            let dec_fifteen = stepped(
                &[
                    ("2026-11-01T00:00:00Z", [4.0, 20.0, 0.0, 2.0]),
                    ("2026-12-15T08:00:00Z", [8.0, 40.0, 0.0, 4.0]),
                ],
                "builtin",
            );
            let kept = table(&[("google", unchanged.clone()), ("vivgrid", dec_one.clone())]);
            for (_, text) in two_routes(
                ("2026-12-10T12:00:00Z", None),
                ("2026-11-28T12:00:00Z", None),
                &kept,
            ) {
                assert!(
                    !text.contains("The price changed"),
                    "a price that never changed has no day: {text}"
                );
            }
            let met = [
                row_of(at("2026-11-28T12:00:00Z"), 0, Some(0), TOKENS, None),
                row_of(at("2026-12-10T12:00:00Z"), 0, Some(0), TOKENS, None),
                row_of(at("2026-11-29T12:00:00Z"), 0, Some(1), TOKENS, None),
            ];
            let mut turned = met.clone();
            turned.reverse();
            let facts = table(&[
                ("google", dec_one.clone()),
                ("vivgrid", dec_fifteen.clone()),
            ]);
            for rows in [met, turned] {
                let (_, text) = card_of(&["omp"], &["google", "vivgrid"], &rows, facts.clone());
                assert!(text.contains(DEC_1), "the met day is named: {text}");
                assert!(!text.contains("Dec 15"), "the unmet day is not: {text}");
            }
            let one = table(&[("google", dec_one.clone())]);
            let (_, text) = one_route(one, &["2026-11-28T12:00:00Z", "2026-12-10T12:00:00Z"]);
            assert!(
                text.contains(DEC_1),
                "one tool across the day names it: {text}"
            );
        }

        #[test]
        fn two_prices_in_two_hours_speak_of_other_hours() {
            let facts = facts_of(&[("google", 1.0, "builtin"), ("vivgrid", 0.5, "builtin")]);
            for (_, text) in two_routes(
                ("2026-12-10T12:00:00Z", None),
                ("2026-12-10T13:00:00Z", None),
                &facts,
            ) {
                assert!(text.contains(OTHER), "{text}");
            }
        }

        fn one_route(facts: ::serde_json::Value, hours: &[&str]) -> (PageModel, String) {
            let rows: Vec<_> = hours
                .iter()
                .map(|hour| row_of(at(hour), 0, Some(0), TOKENS, None))
                .collect();
            card_of(&["omp"], &["google"], &rows, facts)
        }

        #[test]
        fn a_price_that_fell_to_nothing_inside_the_range_is_not_called_free() {
            let facts = table(&[(
                "google",
                stepped(
                    &[
                        ("", [4.0, 20.0, 0.0, 0.2]),
                        ("2026-12-05T08:00:00Z", [0.0; 4]),
                    ],
                    "builtin",
                ),
            )]);
            let (card, text) = one_route(facts, &["2026-12-04T12:00:00Z", "2026-12-06T12:00:00Z"]);
            assert_eq!(card.logged, 8.0, "the hour before the change costs money");
            assert!(!text.contains("its cost is $0"), "{text}");
        }

        #[test]
        fn a_price_that_is_nothing_in_every_hour_is_called_free() {
            let facts = table(&[(
                "google",
                stepped(
                    &[
                        ("", [4.0, 20.0, 0.0, 0.2]),
                        ("2026-12-05T08:00:00Z", [0.0; 4]),
                    ],
                    "builtin",
                ),
            )]);
            let (card, text) = one_route(facts, &["2026-12-06T12:00:00Z", "2026-12-07T12:00:00Z"]);
            assert_eq!(card.logged, 0.0);
            assert!(text.contains("its cost is $0"), "{text}");
        }

        #[test]
        fn a_free_route_beside_a_priced_one_is_not_called_free() {
            let facts = table(&[
                ("google", flat([0.0; 4], "models-dev")),
                ("vivgrid", flat([4.0, 20.0, 0.0, 0.2], "builtin")),
            ]);
            for (free, priced, shown) in [
                ("2026-12-11T12:00:00Z", "2026-12-10T12:00:00Z", 0.0),
                ("2026-12-10T12:00:00Z", "2026-12-11T12:00:00Z", 4.0),
            ] {
                for (card, text) in two_routes((free, None), (priced, None), &facts) {
                    assert_eq!(card.logged, 8.0, "{text}");
                    assert_eq!(card.rate.map(|rate| rate.input), Some(shown), "{text}");
                    assert!(text.contains(OTHER), "{text}");
                    assert!(!text.contains("Free:"), "{text}");
                }
            }
        }

        #[test]
        fn two_changes_in_one_range_name_both_days_and_the_last_price() {
            let steps = [
                ("", [1.0, 5.0, 0.0, 0.1]),
                ("2026-12-01T08:00:00Z", [2.0, 10.0, 0.0, 0.2]),
                ("2026-12-15T08:00:00Z", [4.0, 20.0, 0.0, 0.4]),
            ];
            let facts = table(&[("google", stepped(&steps, "builtin"))]);
            let hours = [
                "2026-11-28T12:00:00Z",
                "2026-12-01T07:00:00Z",
                "2026-12-01T08:00:00Z",
                "2026-12-15T07:00:00Z",
                "2026-12-15T08:00:00Z",
            ];
            let (card, text) = one_route(facts.clone(), &hours);
            assert_eq!(
                card.rate.as_ref().map(|rate| rate.input),
                Some(4.0),
                "{text}"
            );
            assert_eq!(card.cost.input, 1.0 + 1.0 + 2.0 + 2.0 + 4.0, "{text}");
            assert!(
                text.contains("The price changed on Dec 1 and Dec 15."),
                "{text}"
            );
            assert!(!text.contains(OTHER), "{text}");
            let (card, text) = one_route(facts, &hours[..4]);
            assert_eq!(
                card.rate.as_ref().map(|rate| rate.input),
                Some(2.0),
                "{text}"
            );
            assert!(text.contains(DEC_1), "{text}");
            assert!(!text.contains("Dec 15"), "{text}");
        }

        #[test]
        fn hours_before_the_change_alone_show_the_old_price_and_no_day() {
            let (card, text) = one_route(
                facts_of(&[("google", 1.0, "builtin")]),
                &["2026-11-28T12:00:00Z", "2026-12-01T07:00:00Z"],
            );
            assert_eq!(card.rate.map(|rate| rate.input), Some(2.0), "{text}");
            assert!(!text.contains("The price changed"), "{text}");
            assert!(!text.contains(OTHER), "{text}");
        }

        #[test]
        fn the_four_facts_in_every_order_of_the_rows() {
            let facts = table(&[
                (
                    "google",
                    stepped(
                        &[
                            ("", [2.0, 10.0, 0.0, 0.1]),
                            ("2026-12-01T08:00:00Z", [4.0, 20.0, 0.0, 0.2]),
                        ],
                        "builtin",
                    ),
                ),
                ("vivgrid", flat([1.0, 5.0, 0.0, 0.1], "models-dev")),
                ("elsewhere", flat(STAND_IN, "fallback")),
            ]);
            let rows = [
                row_of(at("2026-11-28T12:00:00Z"), 0, Some(0), TOKENS, None),
                row_of(at("2026-12-10T12:00:00Z"), 0, Some(0), TOKENS, None),
                row_of(at("2026-12-09T12:00:00Z"), 0, Some(1), TOKENS, None),
                row_of(at("2026-12-11T12:00:00Z"), 0, Some(2), TOKENS, Some(7.5)),
                row_of(at("2026-12-12T12:00:00Z"), 0, Some(2), TOKENS, None),
            ];
            let mut words: Option<String> = None;
            for order in permutations(&[0, 1, 2, 3, 4]) {
                let turned: Vec<_> = order.iter().map(|i| rows[*i].clone()).collect();
                let (card, text) = card_of(
                    &["omp"],
                    &["google", "vivgrid", "elsewhere"],
                    &turned,
                    facts.clone(),
                );
                assert_eq!(card.rate.map(|rate| rate.input), Some(4.0), "{text}");
                for sentence in [DEC_1, OTHER, UNLISTED, UNLOGGED] {
                    assert!(
                        text.contains(sentence),
                        "{order:?} lacks {sentence}: {text}"
                    );
                }
                let first = words.get_or_insert_with(|| text.clone());
                assert_eq!(first, &text, "{order:?}");
            }
        }

        #[test]
        fn an_answer_without_the_new_fields_keeps_its_price_and_words() {
            let mut old = saved_model("antigravity", saved_rates(), Some(8.0));
            if let Some(rates) = old["rates"].as_object_mut() {
                for key in [
                    "firstAt",
                    "usedAt",
                    "changedAt",
                    "otherPrices",
                    "unlisted",
                    "unlogged",
                ] {
                    rates.remove(key);
                }
            }
            let (card, text) = card_of_saved(vec![old]);
            let rate = card.rate.expect("the price of the saved answer");
            assert_eq!(rate.input, 4.0, "{text}");
            assert_eq!(
                (rate.changed.len(), rate.other_prices),
                (0, false),
                "{text}"
            );
            for sentence in ["The price changed", OTHER, UNLISTED, UNLOGGED, NO_LIST] {
                assert!(!text.contains(sentence), "{text}");
            }
        }

        fn long_card(rows: &[::serde_json::Value], facts: ::serde_json::Value) -> PageModel {
            let read = at("2026-12-26T00:00:00Z");
            let range = json!({
                "tools": ["omp"], "routes": ["google", "vivgrid"], "models": ["gemini-4-argon"],
                "rows": rows,
                "sessions": {"sample": [], "signatures": [], "total": 0, "truncated": false},
                "quality": []
            });
            let live = LiveState {
                tz: "UTC".into(),
                sources: json!([]),
                refreshing: false,
                refreshing_remote: json!([]),
            };
            let zone = intl::Zone::proven(0, aac_num::ecma::MAX_TIME, &[[0, 0]]).expect("UTC");
            let pricing = crate::analytics_activity::Pricing::decode(Some(&facts)).expect("facts");
            let from = read - 300 * 24 * HOUR;
            let answer = store_activity_answer(
                range,
                &json!({"computers": [], "sources": []}),
                json!({"provider": "all", "account": "all"})
                    .as_object()
                    .expect("query"),
                from as f64,
                read as f64,
                &live,
                Some(&zone),
                &pricing,
                Some(read as f64),
            )
            .expect("answer");
            let payload = json!({
                "range": {"from": aac_num::ecma::to_iso_string(from), "to": aac_num::ecma::to_iso_string(read), "tz": "UTC"},
                "activity": answer.activity
            });
            let data = activity_data(&payload, read).expect("activity");
            models_shown(&data, &page())
                .into_iter()
                .find(|m| m.model == "gemini-4-argon")
                .expect("the card")
        }

        fn routed_day(day: &str, route: usize, last: &str) -> ::serde_json::Value {
            let mut row = day_row(at(day), TOKENS, None);
            row[3] = json!(route);
            row.as_array_mut().expect("a row").push(json!(at(last)));
            row
        }

        #[test]
        fn a_long_view_shows_the_price_of_the_last_hour_of_its_last_day() {
            let facts = facts_of(&[("google", 1.0, "builtin"), ("vivgrid", 0.5, "builtin")]);
            let hours = [
                row_of(at("2026-12-10T09:00:00Z"), 0, Some(0), TOKENS, None),
                row_of(at("2026-12-10T17:00:00Z"), 0, Some(1), TOKENS, None),
            ];
            let (short, _) = card_of(&["omp"], &["google", "vivgrid"], &hours, facts.clone());
            let long = long_card(
                &[
                    routed_day("2026-12-10T00:00:00Z", 0, "2026-12-10T09:00:00Z"),
                    routed_day("2026-12-10T00:00:00Z", 1, "2026-12-10T17:00:00Z"),
                ],
                facts,
            );
            assert_eq!(
                long.rate.map(|rate| rate.input),
                short.rate.map(|rate| rate.input)
            );
        }

        #[test]
        fn two_last_days_show_the_price_of_the_later_day() {
            let facts = facts_of(&[("google", 1.0, "builtin"), ("vivgrid", 0.5, "builtin")]);
            let long = long_card(
                &[
                    routed_day("2026-12-10T00:00:00Z", 0, "2026-12-10T09:00:00Z"),
                    routed_day("2026-12-11T00:00:00Z", 1, "2026-12-11T09:00:00Z"),
                ],
                facts,
            );
            assert_eq!(long.rate.map(|rate| rate.input), Some(2.0));
        }
    }
}
