//! The Analytics grids: `analytics-usage.mjs`'s `heatView` (weekday × hour), `dailyView` (cost by provider) and
//! `calendarView` (the custom range's month grid).
//!
//! Every cell, bar and date is cut on the display-zone calendar from the validated rows ([`crate::analytics_stats`]'s
//! `buckets`); a gap is never a zero, a bar's parts add up to its logged cost, and the heatmap's hours outside the
//! logs in the range stay empty with their own words. A day-resolution answer cannot draw the hour-of-week map, and
//! says so rather than drawing an empty one.

use crate::analytics_charts::{Scale, cost_scale, dashed_rect};
use crate::analytics_stats::{
    BlockRange, Bucket, Provider, as_f64, buckets, date_label, own_series,
};
use crate::analytics_time::{self, D, H, WEEK};
use crate::analytics_usage::step_word;
use crate::analytics_usage::{ActivityData, PageRange, PageState, by_provider_order};
use crate::analytics_usage_head::{activity_in, and_list, money_text, not_logged, rows_in, tokc};
use crate::analytics_view;
use crate::js::{self, R, Zone};
use aac_num::{civil, intl};
use serde_json::{Value, json};

/// The heatmap's weekday names, Monday first (`WD`).
pub const WD: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

const HEAT_DEFAULT_W: f64 = 1320.0;
const DAILY_DEFAULT: (f64, f64) = (1320.0, 240.0);
const DAILY_PAD: (f64, f64, f64, f64) = (58.0, 14.0, 18.0, 30.0);

fn utc_window() -> Zone {
    let from = 1_767_225_600_000_i64;
    Zone::proven(from, from + 400 * 24 * H, &[[from, 0]]).expect("a UTC window")
}

pub(crate) fn hour_lab(hour: i64, style: intl::Style) -> R<String> {
    let at = 1_767_225_600_000_i64 + hour * H;
    analytics_view::hour_txt(&utc_window(), style, at).ok_or(js::Decline("locale"))
}

fn wall_lab(minute: i64, style: intl::Style) -> R<String> {
    let minute = minute.rem_euclid(24 * 60);
    if minute % 60 == 0 {
        return hour_lab(minute / 60, style);
    }
    let at = 1_767_225_600_000_i64 + minute * 60_000;
    analytics_view::clock_txt(&utc_window(), style, at).ok_or(js::Decline("locale"))
}

pub(crate) const MAX_CLOCK_SHIFT: i64 = 180;

#[derive(Clone, Debug, Default)]
pub(crate) struct Cell {
    pub(crate) value: Option<f64>,
    pub(crate) n: i64,
    tok: f64,
    cost: f64,
    pub(crate) unk: bool,
    starts: u64,
    shifted: Vec<[i64; 2]>,
    logged: bool,
    unread: i64,
}

struct LocalHour {
    weekday: usize,
    hour: usize,
    minute: i64,
    shift: i64,
}

fn local_hour(zone: &Zone, t: i64) -> Option<LocalHour> {
    let part = analytics_time::parts(zone, t)?;
    Some(LocalHour {
        weekday: usize::try_from(analytics_time::weekday(zone, t)?).ok()?,
        hour: usize::try_from(part.hour).ok()?,
        minute: part.minute,
        shift: zone.offset_minutes(t + H - 1)? - zone.offset_minutes(t)?,
    })
}

pub(crate) fn shift_fits(shift: i64) -> bool {
    shift % 15 == 0 && shift.abs() <= MAX_CLOCK_SHIFT
}

fn length_words(minutes: i64) -> String {
    let (hours, rest) = (minutes.abs() / 60, minutes.abs() % 60);
    let unit = |n: i64, word: &str| format!("{n} {word}{}", if n == 1 { "" } else { "s" });
    match (hours, rest) {
        (0, m) => unit(m, "minute"),
        (h, 0) => unit(h, "hour"),
        (h, m) => format!("{} {}", unit(h, "hour"), unit(m, "minute")),
    }
}

pub(crate) fn clock_change(shift: i64) -> Option<String> {
    match shift.signum() {
        1 => Some(format!("clocks went forward {}", length_words(shift))),
        -1 => Some(format!("clocks went back {}", length_words(shift))),
        _ => None,
    }
}

fn wall_starts(starts: u64, hour: usize) -> impl Iterator<Item = i64> {
    (0..60_i64)
        .filter(move |m| starts & (1_u64 << *m) != 0)
        .map(move |m| hour as i64 * 60 + m)
}

impl Cell {
    fn start_at(&mut self, minute: i64, shift: i64) {
        if !(0..60).contains(&minute) {
            return;
        }
        if shift == 0 {
            self.starts |= 1_u64 << minute;
        } else if !self.shifted.contains(&[minute, shift]) {
            self.shifted.push([minute, shift]);
        }
    }

    fn all_starts(&self) -> u64 {
        self.shifted
            .iter()
            .fold(self.starts, |all, [minute, _]| all | (1_u64 << minute))
    }

    pub(crate) fn whole_hours(&self) -> bool {
        self.starts & !1_u64 == 0 && self.shifted.is_empty()
    }

    pub(crate) fn spans(&self, hour: usize) -> Vec<[i64; 2]> {
        let base = hour as i64 * 60;
        let mut spans: Vec<[i64; 2]> = wall_starts(self.starts, hour)
            .map(|from| [from, from + 60])
            .chain(
                self.shifted
                    .iter()
                    .map(|[minute, shift]| [base + minute, base + minute + 60 + shift]),
            )
            .collect();
        spans.sort_unstable();
        spans
    }

    pub(crate) fn not_read(&self) -> bool {
        self.unread > 0 && self.unread == self.n && !self.logged
    }

    pub(crate) fn name(&self, day: usize, hour: usize, style: intl::Style) -> R<String> {
        if self.whole_hours() {
            return Ok(format!("{} {}", WD[day], hour_lab(hour as i64, style)?));
        }
        let mut parts = Vec::new();
        for [from, to] in self.spans(hour) {
            let end = if to >= 24 * 60 {
                format!("{} {}", WD[(day + 1) % 7], wall_lab(to, style)?)
            } else if to < 0 {
                format!("{} {}", WD[(day + 6) % 7], wall_lab(to, style)?)
            } else {
                wall_lab(to, style)?
            };
            let change = clock_change(to - from - 60)
                .map_or_else(String::new, |words| format!(" ({words})"));
            parts.push(format!("{} to {end}{change}", wall_lab(from, style)?));
        }
        Ok(format!("{} {}", WD[day], parts.join(" and ")))
    }
}

fn start_words(starts: u64) -> Option<String> {
    if starts & !1_u64 == 0 {
        return None;
    }
    let minutes: Vec<String> = (0..60_u32)
        .filter(|m| starts & (1_u64 << *m) != 0)
        .map(|m| format!(":{m:02}"))
        .collect();
    Some(minutes.join(" or "))
}

pub(crate) fn heat_cells(
    data: &ActivityData,
    range: &PageRange,
    state: &PageState,
    zone: &Zone,
) -> ([[Cell; 24]; 7], bool) {
    let mut cells: [[Cell; 24]; 7] =
        std::array::from_fn(|_| std::array::from_fn(|_| Cell::default()));
    let day_rows = data.resolution == "day";
    let available = data.available && !day_rows;
    let history = data.history_view();
    let tools = data.gap_tools(&state.prov);
    #[allow(clippy::cast_precision_loss)]
    let start = (range.a2 as f64 / H as f64).ceil() as i64 * H;
    if available {
        let mut t = start;
        while t < range.end {
            if let Some(at) = local_hour(zone, t) {
                let cell = &mut cells[at.weekday][at.hour];
                if cell.value.is_none() {
                    cell.value = Some(0.0);
                }
                cell.n += 1;
                cell.start_at(at.minute, at.shift);
                let (from, to) = (as_f64(t), as_f64((t + H).min(range.end)));
                if crate::analytics_stats::unread_for(history.as_ref(), from, to, &tools) {
                    cell.unread += 1;
                }
            }
            t += H;
        }
    }
    for row in rows_in(data, range, &state.prov) {
        if let Some(at) = local_hour(zone, row.t) {
            let cell = &mut cells[at.weekday][at.hour];
            if cell.value.is_none() {
                cell.value = Some(0.0);
            }
            cell.start_at(at.minute, at.shift);
            cell.logged = true;
            cell.tok += row.input + row.output + row.cache_write;
            cell.cost += row.cost;
            if row.unk {
                cell.unk = true;
            }
        }
    }
    let by_cost = state.heat != "tokens" && !data.cost_missing;
    let starts = cells
        .iter()
        .flatten()
        .fold(0_u64, |all, c| all | c.all_starts());
    let columns: [u64; 24] = std::array::from_fn(|h| {
        let ticks = cells
            .iter()
            .fold(0_u64, |all, row| all | row[h].all_starts());
        if ticks == 0 { starts } else { ticks }
    });
    for row in &mut cells {
        for (cell, ticks) in row.iter_mut().zip(columns) {
            if cell.all_starts() == 0 {
                cell.starts = ticks;
            }
            if cell.value.is_some() {
                cell.value = Some(if by_cost { cell.cost } else { cell.tok });
            }
        }
    }
    (cells, by_cost)
}

/// `heatView`: the weekday × hour map.
#[allow(clippy::too_many_arguments)]
pub fn heat_view(
    data: &ActivityData,
    range: &PageRange,
    state: &PageState,
    width: Option<f64>,
    height: Option<f64>,
    cell_width: Option<f64>,
    zone: &Zone,
    style: intl::Style,
) -> R<Value> {
    let (cells, by_cost) = heat_cells(data, range, state, zone);
    let day_rows = data.resolution == "day";
    let partial = by_cost && cells.iter().flatten().any(|c| c.unk);
    let max = cells
        .iter()
        .flatten()
        .filter_map(|c| c.value)
        .fold(0.0_f64, f64::max);
    let value_text = |v: f64| -> R<String> {
        if by_cost {
            Ok(money_text(v))
        } else {
            Ok(format!("{} tokens", tokc(v)))
        }
    };
    let grid_w = width.unwrap_or(HEAT_DEFAULT_W);
    let wide = grid_w > 760.0;
    let cell_w = cell_width.unwrap_or(if wide {
        (grid_w - 38.0 - 72.0) / 24.0
    } else {
        24.0_f64.min((grid_w - 32.0 - 46.0) / 24.0).floor()
    });
    let mut out: Vec<Value> = Vec::new();
    let starts = cells
        .iter()
        .flatten()
        .fold(0_u64, |all, c| all | c.all_starts());
    for (i, row) in cells.iter().enumerate() {
        for (h, cell) in row.iter().enumerate() {
            let name = cell.name(i, h, style)?;
            let Some(value) = cell.value else {
                out.push(json!({ "state": 0, "k": 0, "tip": format!("{name} · outside the logs in this range") }));
                continue;
            };
            if cell.not_read() {
                out.push(json!({ "state": 0, "k": 0, "tip": format!("{name} · not read: no logs cover this time") }));
                continue;
            }
            let what = if value != 0.0 {
                format!(
                    "{}{}",
                    value_text(value)?,
                    if by_cost && cell.unk { ", partial" } else { "" }
                )
            } else if by_cost && cell.unk {
                "cost not logged".to_owned()
            } else {
                "nothing logged".to_owned()
            };
            out.push(json!({
                "state": if by_cost && cell.unk && cell.cost <= crate::analytics_stats::TINY { 3 } else if value == 0.0 { 1 } else { 2 },
                "k": if max > 0.0 { (value / max).sqrt() } else { 0.0 },
                "tip": format!("{name} · {what}{}", if cell.n > 1 { format!(" · {} hours in range", cell.n) } else { String::new() }),
            }));
        }
    }
    let sub = if day_rows {
        "The hour-of-week map covers ranges up to 92 days; pick 90D or a shorter range to see it"
            .to_owned()
    } else {
        format!(
            "{} per hour{}, local time · {}",
            if by_cost {
                if partial {
                    "Estimated cost, partial,"
                } else {
                    "Estimated cost"
                }
            } else {
                "Tokens without cache reads"
            },
            start_words(starts).map_or_else(String::new, |at| format!(" starting at {at}")),
            date_label(zone, style, range.a2, range.b, range.now).ok_or(js::Decline("locale"))?
        )
    };
    let mut hours = vec![String::new(); 24];
    for h in (0..24).step_by(3) {
        let ticks = cells
            .iter()
            .fold(0_u64, |all, row| all | row[h].all_starts());
        hours[h] = wall_starts(ticks.max(1), h)
            .map(|from| wall_lab(from, style))
            .collect::<R<Vec<_>>>()?
            .join("\n");
    }
    Ok(json!({
        "mode": if by_cost { "cost" } else { "tokens" },
        "sub": sub,
        "cells": out,
        "days": WD,
        "hours": hours,
        "busiest": if max > 0.0 { value_text(max)? } else { "none".to_owned() },
        "dash": dashed_rect(cell_w.max(4.0), height.unwrap_or(24.0), 4.0),
    }))
}

pub(crate) fn daily_step(range: &PageRange) -> i64 {
    if range.step >= WEEK {
        range.step
    } else if range.end - range.a2 <= 2 * D + H {
        H
    } else {
        D
    }
}

/// `dailyView`: the stacked cost-by-provider bars.
pub fn daily_view(
    data: &ActivityData,
    range: &PageRange,
    state: &PageState,
    size: Option<(Option<f64>, Option<f64>)>,
    zone: &Zone,
    style: intl::Style,
) -> R<Value> {
    let step = daily_step(range);
    let activity = activity_in(data, range, &state.prov);
    let list: Vec<Bucket> = if data.available {
        buckets(
            zone,
            &activity,
            BlockRange {
                a2: range.a2,
                b: range.b,
                end: range.end,
                step,
            },
            Provider::All,
        )
        .ok_or(js::Decline("zone"))?
    } else {
        Vec::new()
    };
    let w = size.and_then(|s| s.0).unwrap_or(DAILY_DEFAULT.0).max(200.0);
    let (pl, pr, _pt, _pb) = DAILY_PAD;
    let pw = w - pl - pr;
    let cost_ok = !data.cost_missing;
    let picked = if state.prov.is_empty() || state.prov == "all" {
        ""
    } else {
        state.prov.as_str()
    };
    let rest = |b: &Bucket| -> f64 {
        b.pc.iter()
            .filter(|(p, _)| !own_series(p))
            .map(|(_, v)| *v)
            .sum()
    };
    let max = if cost_ok {
        list.iter().map(|b| b.cost).fold(0.0_f64, f64::max)
    } else {
        0.0
    };
    let mut scales: Vec<Scale> = [3.0, 4.0, 5.0]
        .into_iter()
        .map(|k| cost_scale(max * 1.04, k))
        .collect();
    scales.sort_by(|a, b| a.top.total_cmp(&b.top).then_with(|| a.k.total_cmp(&b.k)));
    let sc = scales[0];
    let n = list.len().max(1) as f64;
    let slot = pw / n;
    let every = (64.0 / slot).ceil().max(1.0) as usize;
    let mut y_ticks: Vec<Value> = Vec::new();
    for i in 0..=(sc.k as i64) {
        let value = sc.step * i as f64;
        y_ticks.push(json!({
            "y": i as f64 / sc.k,
            "label": if cost_ok {
                analytics_view::money_axis(value, sc.step).unwrap_or_else(|| "Unavailable".to_owned())
            } else {
                String::new()
            },
            "base": i == 0,
        }));
    }
    let show_claude = if picked.is_empty() {
        data.providers.iter().any(|p| p == "claude")
    } else {
        picked == "claude"
    };
    let show_codex = if picked.is_empty() {
        data.providers.iter().any(|p| p == "codex")
    } else {
        picked == "codex"
    };
    let show_other = if picked.is_empty() {
        data.others
    } else {
        !own_series(picked)
    };
    let other_label = if !picked.is_empty() && !own_series(picked) {
        data.label(picked)
    } else {
        "Other providers".to_owned()
    };
    let day_txt = |at: i64| -> R<String> {
        let end = range.a2.max(range.b - 1);
        if analytics_view::needs_year(zone, range.a2, end, range.now)
            .ok_or(js::Decline("locale"))?
        {
            analytics_view::wmdy_txt(zone, at).ok_or(js::Decline("locale"))
        } else {
            analytics_view::wmd_txt(zone, at).ok_or(js::Decline("locale"))
        }
    };
    let mut bars: Vec<Value> = Vec::new();
    for (i, b) in list.iter().enumerate() {
        let cl =
            b.pc.iter()
                .find(|(p, _)| p == "claude")
                .map(|(_, v)| *v)
                .unwrap_or(0.0);
        let cx =
            b.pc.iter()
                .find(|(p, _)| p == "codex")
                .map(|(_, v)| *v)
                .unwrap_or(0.0);
        let ot = rest(b);
        let tot = cl + cx + ot;
        let gap_text = if b.gap {
            "Not read: no computer's logs cover this time".to_owned()
        } else if b.t1 > data.win1 {
            format!(
                "So far: logs read {}",
                analytics_view::clock_txt(zone, style, data.win1).ok_or(js::Decline("locale"))?
            )
        } else if b.t < range.a2 {
            format!(
                "Logs start {}",
                analytics_view::clock_txt(zone, style, range.a2).ok_or(js::Decline("locale"))?
            )
        } else if !b.missing.is_empty() {
            format!("Not fully read: {}", and_list(&b.missing))
        } else {
            String::new()
        };
        let mut served: Vec<&String> = b
            .ptok
            .iter()
            .filter(|(p, v)| {
                *v > 0.0
                    || b.pc
                        .iter()
                        .find(|(id, _)| id == p)
                        .is_some_and(|(_, c)| *c > crate::analytics_stats::TINY)
            })
            .map(|(p, _)| p)
            .collect();
        served.sort_by(|a, b| by_provider_order(a, b));
        let rows: Vec<Value> = if cost_ok {
            served
                .iter()
                .map(|p| {
                    let cost = b.pc.iter().find(|(id, _)| id == *p).map(|(_, v)| *v).unwrap_or(0.0);
                    json!({
                        "p": if own_series(p) { p.as_str() } else { "" },
                        "label": data.label(p),
                        "value": if cost > crate::analytics_stats::TINY || !b.punk.iter().any(|x| x == *p) {
                            money_text(cost)
                        } else {
                            not_logged()
                        },
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        let label = if i % every != 0 {
            String::new()
        } else if step == H {
            if analytics_time::hour(zone, b.t) == Some(0) {
                analytics_view::wd_txt(zone, b.t).ok_or(js::Decline("locale"))?
            } else {
                analytics_view::hour_txt(zone, style, b.t).ok_or(js::Decline("locale"))?
            }
        } else {
            analytics_view::md_txt(zone, b.t).ok_or(js::Decline("locale"))?
        };
        let mut time = if step == H {
            format!(
                "{} · {}",
                day_txt(b.t)?,
                analytics_view::hour_txt(zone, style, b.t).ok_or(js::Decline("locale"))?
            )
        } else if step > WEEK {
            format!(
                "{} weeks from {}",
                (step as f64 / WEEK as f64).round() as i64,
                day_txt(b.t)?
            )
        } else if step == WEEK {
            format!("Week of {}", day_txt(b.t)?)
        } else {
            day_txt(b.t)?
        };
        if b.partial && step != WEEK {
            let part = if step > WEEK
                && !analytics_time::same_day(zone, b.lo, b.hi).ok_or(js::Decline("zone"))?
            {
                analytics_view::day_pair(zone, b.lo, b.hi, range.now)
                    .ok_or(js::Decline("locale"))?
            } else {
                format!(
                    "{} to {}",
                    analytics_view::clock_txt(zone, style, b.lo).ok_or(js::Decline("locale"))?,
                    analytics_view::clock_txt(zone, style, b.hi).ok_or(js::Decline("locale"))?
                )
            };
            time = format!("{time} · {part}");
        }
        let total = if b.gap {
            "Not read".to_owned()
        } else if !picked.is_empty() {
            String::new()
        } else if !cost_ok {
            "Unavailable".to_owned()
        } else if b.unk && tot <= crate::analytics_stats::TINY {
            not_logged()
        } else {
            money_text(tot)
        };
        let foot = if cost_ok && b.unk {
            [
                gap_text.clone(),
                "Partial: some cost is not logged".to_owned(),
            ]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
        } else {
            gap_text.clone()
        };
        bars.push(json!({
            "h": if cost_ok && sc.top > 0.0 { tot / sc.top } else { 0.0 },
            "cl": if tot > 0.0 { cl / tot } else { 0.0 },
            "cx": if tot > 0.0 { cx / tot } else { 0.0 },
            "label": label,
            "time": time.to_uppercase(),
            "gap": b.gap,
            "rows": rows,
            "total": total,
            "foot": foot,
        }));
    }
    let empty = list.is_empty() || max == 0.0;
    let unlogged = list.iter().any(|b| b.unk);
    let who = if picked.is_empty() {
        String::new()
    } else {
        data.label(picked)
    };
    let empty_text = if !data.available {
        if data.message.is_empty() {
            "CLI usage logs are unavailable."
        } else {
            data.message.as_str()
        }
        .to_owned()
    } else if !empty {
        String::new()
    } else if !cost_ok {
        "Cost is unavailable for this range.".to_owned()
    } else if unlogged {
        format!(
            "No {}cost is logged in this range; the usage is in tokens above.",
            if who.is_empty() {
                String::new()
            } else {
                format!("{who} ")
            }
        )
    } else {
        format!(
            "No {}cost was logged in this range.",
            if who.is_empty() {
                String::new()
            } else {
                format!("{who} ")
            }
        )
    };
    let sub = format!(
        "{}, USD · {}",
        if picked.is_empty() {
            "Estimated".to_owned()
        } else {
            format!("{who} · estimated")
        },
        date_label(zone, style, range.a2, range.b, range.now).ok_or(js::Decline("locale"))?
    );
    Ok(json!({
        "title": if step == H {
            "Hourly cost by provider".to_owned()
        } else if step >= WEEK {
            format!("{} cost by provider", step_word(step))
        } else {
            "Daily cost by provider".to_owned()
        },
        "sub": sub,
        "yTicks": y_ticks,
        "bars": bars,
        "empty": empty,
        "emptyText": empty_text,
        "showClaude": show_claude,
        "showCodex": show_codex,
        "showOther": show_other,
        "claudeLabel": data.label("claude"),
        "codexLabel": data.label("codex"),
        "otherLabel": other_label,
        "otherHue": if !picked.is_empty() && !own_series(picked) { picked } else { "" },
    }))
}

/// `calendarView`: the custom range's month grid of whole local days (the page always uses the month grid).
pub fn calendar_view(
    data: &ActivityData,
    range: &PageRange,
    now: i64,
    zone: &Zone,
    style: intl::Style,
) -> R<Value> {
    let oldest = data.available_from.unwrap_or(now - 30 * D);
    let first_day = if data.history.is_some() {
        analytics_time::day_start(zone, oldest.max(now - 3660 * D)).ok_or(js::Decline("zone"))?
    } else {
        analytics_time::day_start(zone, now - 30 * D).ok_or(js::Decline("zone"))?
    };
    let last = analytics_time::day_start(zone, now).ok_or(js::Decline("zone"))?;
    let mut cells: Vec<Value> = Vec::new();
    let mut months: Vec<Value> = Vec::new();
    let mut n = 0usize;
    let mut m = analytics_time::month_start(zone, first_day).ok_or(js::Decline("zone"))?;
    let mut guard = 0;
    while m <= last && guard < 130 {
        let next = analytics_time::month_start(
            zone,
            analytics_time::add_days(zone, m, 32).ok_or(js::Decline("zone"))?,
        )
        .ok_or(js::Decline("zone"))?;
        let part = analytics_time::parts(zone, m).ok_or(js::Decline("zone"))?;
        months.push(json!({
            "label": format!("{} {}", civil::MONTHS_LONG[(part.month - 1) as usize], part.year),
            "first": n,
        }));
        let month_index = months.len() - 1;
        for _ in 0..analytics_time::weekday(zone, m).ok_or(js::Decline("zone"))? {
            cells.push(json!({
                "day": "", "n": n, "label": "", "month": "", "off": true, "pad": true,
                "today": false, "long": "", "m": month_index,
            }));
            n += 1;
        }
        let mut t = m;
        while t < next {
            let part = analytics_time::parts(zone, t).ok_or(js::Decline("zone"))?;
            cells.push(json!({
                "day": analytics_time::iso_day(zone, t).ok_or(js::Decline("zone"))?,
                "n": n,
                "label": part.day.to_string(),
                "month": "",
                "off": t < first_day || t > last,
                "pad": false,
                "today": t == last,
                "long": analytics_view::wmd_txt(zone, t).ok_or(js::Decline("locale"))?,
                "m": month_index,
            }));
            n += 1;
            t = analytics_time::add_days(zone, t, 1).ok_or(js::Decline("zone"))?;
        }
        m = next;
        guard += 1;
    }
    let by_day = |day: &str| -> Option<usize> {
        cells.iter().find_map(|c| {
            (c["pad"] != true && c["day"].as_str() == Some(day))
                .then(|| c["n"].as_u64().unwrap_or(0) as usize)
        })
    };
    let lo = by_day(&analytics_time::iso_day(zone, range.a2).ok_or(js::Decline("zone"))?)
        .map_or(-1, |v| v as i64);
    let end_instant = range.a2.max(range.b - 1);
    let hi = by_day(&analytics_time::iso_day(zone, end_instant).ok_or(js::Decline("zone"))?)
        .map_or(lo, |v| v as i64);
    let first_n = cells
        .iter()
        .find(|c| c["off"] != true)
        .map_or(0, |c| c["n"].as_u64().unwrap_or(0) as i64);
    let last_n = cells
        .iter()
        .rev()
        .find(|c| c["off"] != true)
        .map_or(0, |c| c["n"].as_u64().unwrap_or(0) as i64);
    let mut quick: Vec<Value> = Vec::new();
    for (label, back) in [
        ("Today", 0_i64),
        ("7 days", 6),
        ("30 days", 29),
        ("90 days", 89),
    ] {
        let want = analytics_time::add_days(zone, last, -back).ok_or(js::Decline("zone"))?;
        let lo = if want < first_day {
            first_n
        } else {
            by_day(&analytics_time::iso_day(zone, want).ok_or(js::Decline("zone"))?)
                .map_or(first_n, |v| v as i64)
        };
        quick.push(json!({ "label": label, "lo": lo, "hi": last_n }));
    }
    let read = match data.fetched {
        Some(at) => format!(
            "Logs read {}.",
            analytics_view::time_txt(zone, style, at).ok_or(js::Decline("locale"))?
        ),
        None => "Logs not read yet.".to_owned(),
    };
    let note = if data.history.is_some() {
        format!(
            "{read} Whole local days back to {}, across months.{}",
            analytics_view::mdy_txt(zone, first_day).ok_or(js::Decline("locale"))?,
            if data
                .history
                .as_ref()
                .is_some_and(|h| !h.backfill.is_empty())
            {
                " Older usage is still being imported."
            } else {
                ""
            }
        )
    } else {
        format!("{read} Whole local days within the last 30 days.")
    };
    Ok(json!({
        "cells": cells,
        "months": months,
        "quick": quick,
        "lo": lo,
        "hi": hi,
        "firstN": first_n,
        "lastN": last_n,
        "note": note,
    }))
}
