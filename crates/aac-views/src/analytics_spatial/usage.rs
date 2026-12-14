use super::{ActivityData, Exhibit, Item, PageState, Value, Zone, intl, key, word};
use crate::analytics_stats::{
    self, Activity, BlockRange, Bucket, Provider, TINY, sum_rows, type_costs,
};
use crate::analytics_time::{self, H};
use crate::analytics_usage::{PageRange, TYPES, page_range};
use crate::analytics_usage_grids::{daily_step, heat_cells, shift_fits};
use crate::analytics_usage_head::{activity_in, money_text, not_logged, tokc, tokx};
use crate::analytics_usage_models::{model_cost, models_shown};
use crate::analytics_usage_sessions::recent_sessions;
use aac_core::SessionKey;
use std::collections::HashSet;

pub(super) fn recent_keys(
    view: &Value,
    data: &ActivityData,
    page: &PageState,
) -> Option<Vec<SessionKey>> {
    let sessions = &view["sessions"];
    let count = sessions["recent"].as_array()?.len() + sessions["recentMore"].as_array()?.len();
    if count == 0 {
        return None;
    }
    let (_, rows) = recent_sessions(data, page);
    if rows.len() != count {
        return None;
    }
    let mut seen = HashSet::new();
    rows.into_iter()
        .map(|(row, _)| {
            let key = row["key"].as_str()?;
            if !seen.insert(key) {
                return None;
            }
            SessionKey::new(key).ok()
        })
        .collect()
}

struct Usage<'a> {
    view: &'a Value,
    data: &'a ActivityData,
    page: &'a PageState,
    range: PageRange,
    activity: Activity,
    zone: &'a Zone,
    style: intl::Style,
}

pub(super) fn exhibits(
    view: &Value,
    data: &ActivityData,
    page: &PageState,
    (zone, style): (&Zone, intl::Style),
) -> Option<Vec<Exhibit>> {
    let range = page_range(page, data, view["range"]["now"].as_i64()?, zone).ok()?;
    let activity = activity_in(data, &range, &page.prov);
    let usage = Usage {
        view,
        data,
        page,
        range,
        activity,
        zone,
        style,
    };
    let buckets = usage.buckets(usage.range.step)?;
    let (trend, cost) = usage.trends(&buckets)?;
    let covered = buckets.iter().any(|b| !b.gap);
    let partial = usage.range.clipped
        || usage.range.unread > 0
        || buckets.iter().any(|b| b.gap || !b.missing.is_empty());
    let (models, donut) = usage.models(partial)?;
    let mut exhibits = vec![trend, cost, models, donut];
    exhibits.extend(usage.breakdown(covered, partial)?);
    exhibits.push(usage.heat()?);
    let step = daily_step(&usage.range);
    exhibits.push(if step == usage.range.step || data.resolution == "day" {
        usage.daily(&buckets)?
    } else {
        usage.daily(&usage.buckets(step)?)?
    });
    Some(exhibits)
}

fn cost_value(cost: f64, unknown: bool, available: bool) -> Option<f64> {
    (available && (!unknown || cost > TINY)).then_some(cost)
}

fn cost_text(value: Option<f64>, gap: bool, missing: bool) -> String {
    match value {
        Some(v) => money_text(v),
        None if gap => "Not read".into(),
        None if missing => "Unavailable".into(),
        None => not_logged(),
    }
}

impl Usage<'_> {
    fn state(&self, partial: bool) -> &'static str {
        if partial {
            "partial"
        } else if self.data.status == "cached" {
            "cached"
        } else {
            "measured"
        }
    }

    fn buckets(&self, step: i64) -> Option<Vec<Bucket>> {
        if !self.data.available {
            return Some(Vec::new());
        }
        let range = BlockRange {
            a2: self.range.a2,
            b: self.range.b,
            end: self.range.end,
            step,
        };
        analytics_stats::buckets(self.zone, &self.activity, range, Provider::All)
    }

    fn trends(&self, buckets: &[Bucket]) -> Option<(Exhibit, Exhibit)> {
        let label = if self.page.cache {
            "All tokens"
        } else {
            "Tokens without cache reads"
        };
        let mut tokens = Exhibit::new("trend", label, "ribbon", "tokens");
        let mut cost = Exhibit::new("trend-cost", "Estimated cost", "ribbon", "USD");
        let labels = self.view["trend"]["buckets"].as_array()?;
        if labels.len() != buckets.len() {
            return None;
        }
        for (b, words) in buckets.iter().zip(labels) {
            let when = words["time"].as_str()?;
            let partial = b.partial || !b.missing.is_empty();
            let add = |tokens: &mut Exhibit, id: &str, name: &str, value: f64| {
                let text = if b.gap {
                    "Not read".to_owned()
                } else {
                    tokc(value)
                };
                tokens.push(
                    Item::new(
                        &format!("{id}-{}", b.t),
                        when,
                        (!b.gap).then_some(value),
                        &text,
                        self.state(partial),
                    )
                    .time(name, b.lo, Some(b.hi))
                    .note(if b.gap {
                        "No logs cover this time"
                    } else {
                        word(&words["byProvider"])
                    }),
                )
            };
            let values = [b.input, b.output, b.cache_write, b.cache_read];
            let shown = if self.page.cache { 4 } else { 3 };
            if self.page.split {
                for ((id, _, name, _), value) in TYPES.into_iter().zip(values).take(shown) {
                    add(&mut tokens, id, name, value)?;
                }
            } else {
                add(&mut tokens, "total", label, values[..shown].iter().sum())?;
            }
            let value = cost_value(b.cost, b.unk, !b.gap && !self.data.cost_missing);
            cost.push(
                Item::new(
                    &b.t.to_string(),
                    when,
                    value,
                    words["cost"].as_str()?,
                    self.state(partial || b.unk),
                )
                .time("Estimated cost", b.lo, Some(b.hi))
                .note(word(&words["foot"])),
            )?;
        }
        Some((tokens, cost))
    }

    fn daily(&self, buckets: &[Bucket]) -> Option<Exhibit> {
        let daily = &self.view["daily"];
        let (title, bars) = if self.data.resolution == "day" && daily_step(&self.range) == H {
            (
                "Daily cost by provider",
                self.view["trend"]["buckets"].as_array()?,
            )
        } else {
            (daily["title"].as_str()?, daily["bars"].as_array()?)
        };
        let mut exhibit = Exhibit::new("daily", title, "stack", "USD");
        if bars.len() != buckets.len() {
            return None;
        }
        let mut series = Vec::new();
        for (id, show, label) in [
            ("claude", "showClaude", "claudeLabel"),
            ("codex", "showCodex", "codexLabel"),
            ("other", "showOther", "otherLabel"),
        ] {
            if daily[show] == true {
                series.push((id, daily[label].as_str()?));
            }
        }
        if series.is_empty() {
            series.push(("all", "All providers"));
        }
        for (col, (b, bar)) in buckets.iter().zip(bars).enumerate() {
            let available = !b.gap && !self.data.cost_missing;
            let start = exhibit.items.len();
            let mut total = 0.0;
            for (row, &(id, label)) in series.iter().enumerate() {
                let matches = |p: &str| {
                    id == "all" || id == p || (id == "other" && !analytics_stats::own_series(p))
                };
                let cost =
                    b.pc.iter()
                        .filter(|(p, _)| matches(p))
                        .fold(0.0, |total, (_, v)| total + v);
                let unknown = b.punk.iter().any(|p| matches(p));
                let value = cost_value(cost, unknown, available);
                total += value.unwrap_or_default();
                let text = cost_text(value, b.gap, self.data.cost_missing);
                let item = Item::new(
                    &format!("{id}-{}", b.t),
                    bar["time"].as_str()?,
                    value,
                    &text,
                    self.state(b.partial || !b.missing.is_empty() || b.unk),
                )
                .time(label, b.lo, Some(b.hi))
                .position(row, col)
                .note(word(&bar["foot"]));
                exhibit.push(item)?;
            }
            if let Some(cost) = cost_value(total, b.unk, available) {
                let formatted = bar["total"]
                    .as_str()
                    .filter(|text| !text.is_empty())
                    .map(str::to_owned)
                    .or_else(|| crate::analytics_view::money_any(cost))
                    .filter(|text| text.starts_with('$') && text.len() <= 256);
                for item in &mut exhibit.items[start..] {
                    item.stack_total.clone_from(&formatted);
                }
            }
            exhibit.max = exhibit.max.max(total);
        }
        Some(exhibit)
    }

    fn models(&self, partial: bool) -> Option<(Exhibit, Exhibit)> {
        let list = models_shown(self.data, self.page);
        let mut models = Exhibit::new("models", "Estimated cost by model", "stack", "USD");
        let by_cost = self.page.donut == "cost";
        let mut donut = if by_cost {
            Exhibit::new("donut", "Model share of estimated cost", "ring", "USD")
        } else {
            Exhibit::new("donut", "Model share of tokens", "ring", "tokens")
        };
        let note = match word(&self.view["cbm"]["note"]) {
            "" => word(&self.view["donut"]["sub"]),
            note => note,
        };
        for model in &list {
            models.push(
                Item::new(
                    &key(&model.key),
                    &model.model,
                    (!model.none).then_some(model.logged),
                    &model_cost(model),
                    self.state(partial || model.unk || model.na),
                )
                .note(&format!("{} · {}", tokx(model.total), note)),
            )?;
        }
        let segs = self.view["donut"]["segs"].as_array()?;
        let mut grouped = vec![true; list.len()];
        for seg in segs.iter().filter(|s| s["other"] != true) {
            let index = usize::try_from(seg["idx"].as_u64()?).ok()?;
            *grouped.get_mut(index)? = false;
        }
        let amount =
            |m: &crate::analytics_usage_models::PageModel| if by_cost { m.logged } else { m.total };
        let incomplete = partial || (by_cost && list.iter().any(|m| m.unk || m.na));
        for seg in segs {
            let (id, value) = if seg["other"] == true {
                let value = list
                    .iter()
                    .zip(&grouped)
                    .filter(|(m, other)| **other && (!by_cost || m.logged > TINY))
                    .map(|(m, _)| amount(m))
                    .sum();
                ("other".to_owned(), value)
            } else {
                let m = list.get(usize::try_from(seg["idx"].as_u64()?).ok()?)?;
                (key(&m.key), amount(m))
            };
            donut.push(
                Item::new(
                    &id,
                    seg["name"].as_str()?,
                    Some(value),
                    seg["value"].as_str()?,
                    self.state(incomplete),
                )
                .note(&format!("{}% · {}", word(&seg["share"]), note)),
            )?;
        }
        Some((models, donut))
    }

    fn breakdown(&self, covered: bool, partial: bool) -> Option<[Exhibit; 4]> {
        let totals = sum_rows(&self.activity.hours);
        let costs = type_costs(&self.activity, &self.activity.hours);
        let mut tokens = Exhibit::new("tokens", "Tokens by type", "stack", "tokens");
        let mut dollars =
            Exhibit::new("token-cost", "Estimated cost by token type", "stack", "USD");
        let mut cache = Exhibit::new("cache", "Cache reads and writes", "ring", "tokens");
        let mut cache_cost = Exhibit::new(
            "cache-cost",
            "Estimated cache cost and savings",
            "columns",
            "USD",
        );
        let token_values = [
            totals.input,
            totals.output,
            totals.cache_write,
            totals.cache_read,
        ];
        let dollar_values = [
            costs.input,
            costs.output,
            costs.cache_write,
            costs.cache_read,
        ];
        let split_total: f64 = dollar_values.iter().sum();
        let cost_ok = cost_value(
            totals.cost,
            totals.partial,
            covered && !self.data.cost_missing,
        )
        .is_some();
        let apportioned =
            cost_ok && (split_total - totals.cost).abs() <= TINY * totals.cost.max(1.0);
        let cost_state = self.state(partial || totals.partial);
        for (i, (id, _, label, _)) in TYPES.iter().enumerate() {
            let row = &self.view["tokens"]["rows"][i];
            let token = token_values[i];
            tokens.push(
                Item::new(
                    id,
                    label,
                    covered.then_some(token),
                    if covered {
                        word(&row["tok"])
                    } else {
                        "Unavailable"
                    },
                    self.state(partial),
                )
                .note(if covered { word(&row["tokTip"]) } else { "" }),
            )?;
            let text = if covered && (!cost_ok || apportioned) {
                word(&row["cost"])
            } else {
                "Unavailable"
            };
            dollars.push(
                Item::new(
                    id,
                    label,
                    apportioned.then_some(dollar_values[i]),
                    text,
                    cost_state,
                )
                .note(if costs.exact {
                    "Listed model rates"
                } else {
                    "Allocated from logged costs"
                }),
            )?;
        }
        let info = &self.view["cache"];
        for (id, label, value) in [
            ("reads", "Cache reads", totals.cache_read),
            ("writes", "Cache writes", totals.cache_write),
        ] {
            let note = if covered && info["hasHit"] == true {
                format!("{} · {}% hit rate", tokx(value), word(&info["hitText"]))
            } else {
                String::new()
            };
            cache.push(
                Item::new(
                    id,
                    label,
                    covered.then_some(value),
                    if covered {
                        word(&info[id]["tok"])
                    } else {
                        "Unavailable"
                    },
                    self.state(partial),
                )
                .note(&note),
            )?;
        }
        let partial_savings = info["savePartial"].as_bool().unwrap_or_else(|| {
            crate::analytics_usage_tokens::cache_savings(
                self.data,
                &self.activity.hours,
                &Default::default(),
            )
            .1
        });
        for (id, label, has, field) in [
            ("ccost", "Cache cost", "hasCcost", "ccostText"),
            ("save", "Estimated savings", "hasSave", "saveText"),
        ] {
            let available = covered && (id != "ccost" || !cost_ok || apportioned);
            let value = info[id].as_f64().filter(|_| available && info[has] == true);
            cache_cost.push(
                Item::new(
                    id,
                    label,
                    value,
                    if available {
                        word(&info[field])
                    } else {
                        "Unavailable"
                    },
                    if id == "save" {
                        self.state(partial || partial_savings)
                    } else {
                        cost_state
                    },
                )
                .note(if id == "save" && partial_savings {
                    "Partial savings estimate. Some cache reads lack model rates."
                } else if id == "save" && info["hasSave"] == false && cost_ok && !partial {
                    "No savings can be attributed to these cache reads at listed rates."
                } else {
                    word(&info["note"])
                }),
            )?;
        }
        Some([tokens, dollars, cache, cache_cost])
    }

    fn heat(&self) -> Option<Exhibit> {
        let (cells, cost) = heat_cells(self.data, &self.range, self.page, self.zone);
        let mut exhibit = if cost {
            Exhibit::new("heat", "Estimated cost by local hour", "heat", "USD")
        } else {
            Exhibit::new(
                "heat",
                "Tokens by local hour without cache reads",
                "heat",
                "tokens",
            )
        };
        let hourly = self.data.available && self.data.resolution != "day";
        let mut partial = [[false; 24]; 7];
        let mut boundaries: [[Option<String>; 24]; 7] = Default::default();
        if hourly {
            let mut t = self.range.a2.div_euclid(H) * H;
            while t < self.range.end {
                let row = analytics_time::weekday(self.zone, t)? as usize;
                let col = analytics_time::hour(self.zone, t)? as usize;
                let (_, missing) = analytics_stats::missing_in(
                    self.activity.history.as_ref(),
                    t.max(self.range.a2) as f64,
                    (t + H).min(self.range.end) as f64,
                    &self.activity.gap_tools,
                );
                partial[row][col] |= !missing.is_empty();
                if t < self.range.a2 || t + H > self.range.end {
                    let from = crate::analytics_view::time_txt(
                        self.zone,
                        self.style,
                        t.max(self.range.a2),
                    )?;
                    let to = crate::analytics_view::time_txt(
                        self.zone,
                        self.style,
                        (t + H).min(self.range.end),
                    )?;
                    let line = boundaries[row][col].get_or_insert_with(String::new);
                    if !line.is_empty() {
                        line.push_str(" · ");
                    }
                    line.push_str(&format!("Logs cover {from} to {to}"));
                    partial[row][col] = true;
                }
                t += H;
            }
        }
        for (row, hours) in cells.iter().enumerate() {
            for (col, cell) in hours.iter().enumerate() {
                let label = cell.name(row, col, self.style).ok()?;
                let spans = (!cell.whole_hours()).then(|| cell.spans(col));
                if spans
                    .iter()
                    .flatten()
                    .any(|[from, to]| !shift_fits(to - from - 60))
                {
                    return None;
                }
                let gap = hourly && cell.not_read();
                let value = cell
                    .value
                    .filter(|v| hourly && !gap && !(cost && cell.unk && *v <= TINY));
                let text = match value {
                    Some(v) if cost => money_text(v),
                    Some(v) => tokc(v),
                    None if !hourly => "Unavailable".into(),
                    None if gap => "Not read".into(),
                    None if cell.value.is_none() => "Outside logs".into(),
                    None => not_logged(),
                };
                let note = if !hourly {
                    word(&self.view["heat"]["sub"])
                } else if gap {
                    "No logs cover this time"
                } else {
                    word(&self.view["heat"]["cells"][row * 24 + col]["tip"])
                };
                let coverage;
                let note = if let Some(limit) = boundaries[row][col].as_deref()
                    && value.is_some()
                {
                    coverage = format!("{limit} · {note}");
                    &coverage
                } else {
                    note
                };
                exhibit.push(
                    Item::new(
                        &format!("{row}-{col}"),
                        &label,
                        value,
                        &text,
                        self.state(partial[row][col] || (cost && cell.unk)),
                    )
                    .position(row, col)
                    .spans(spans)
                    .note(note),
                )?;
            }
        }
        Some(exhibit)
    }
}
