//! The Analytics usage trend block: `analytics-usage.mjs`'s `trendView` around the geometry and paths that already
//! live in Rust ([`crate::analytics_trend`]).
//!
//! The plot is the box less its padding; the two axes share one division count; a gap has no zero point and a column
//! whose cost is not logged lifts the pen; the crosshair's readout says each bucket's tokens, cost and why a bucket
//! is partial or not read, and its lookup is the nearest bucket per 2 px column. A bucket no computer was read for
//! is marked with the hatch band, never filled with zeros.

use crate::analytics_charts::{Tick, TickRange, x_ticks};
use crate::analytics_stats::{Activity, BlockRange, Bucket, Provider, TINY, buckets};
use crate::analytics_time::{D, WEEK};
use crate::analytics_trend::{TrendInput, TrendPaths, trend_geometry, trend_paths};
use crate::analytics_usage::{
    ActivityData, PageRange, PageState, TYPES, by_provider_order, step_word,
};
use crate::analytics_usage_head::{and_list, money_text, not_logged, rows_in, tokc, tokx};
use crate::analytics_usage_tokens::prov_name;
use crate::analytics_view;
use crate::js::{self, R, Zone};
use aac_num::{ecma, intl};
use serde_json::{Value, json};

/// `NOT_READ`: a value for time no computer's logs cover.
pub const NOT_READ: &str = "Not read";

/// `pt`: a coordinate to a tenth.
fn pt(v: f64) -> f64 {
    ecma::math_round(v * 10.0) / 10.0
}

/// `pt` as the paths spell it.
fn pt_text(v: f64) -> String {
    ecma::to_string(pt(v))
}

/// `clamp`.
fn clamp(v: f64, low: f64, high: f64) -> f64 {
    v.max(low).min(high)
}

/// `hatch`: the 6 px diagonal band inside an unread region.
fn hatch(x0: f64, y0: f64, x1: f64, y1: f64) -> String {
    let mut d = String::new();
    let gap = 6.0 * std::f64::consts::SQRT_2;
    let mut c = x0 + y0;
    while c < x1 + y1 {
        let ax = clamp(c - y1, x0, x1);
        let ay = c - ax;
        let bx = clamp(c - y0, x0, x1);
        let by = c - bx;
        if ay >= y0 - 0.01 && ay <= y1 + 0.01 && by >= y0 - 0.01 && by <= y1 + 0.01 {
            d.push_str(&format!(
                "M{} {}L{} {}",
                pt_text(ax),
                pt_text(ay),
                pt_text(bx),
                pt_text(by)
            ));
        }
        c += gap;
    }
    d
}

/// `nfAxis`: the left axis' whole-ish numbers (`notation:'compact', maximumFractionDigits:1`).
fn nf_axis(value: f64) -> String {
    if value == 0.0 {
        "0".to_owned()
    } else {
        aac_num::intl::compact1_any(value).unwrap_or_else(|| "Unavailable".to_owned())
    }
}

/// `trendView`: the usage trend block, its axes, readouts and lookup.
#[allow(clippy::too_many_arguments)]
pub fn trend_view(
    data: &ActivityData,
    range: &PageRange,
    state: &PageState,
    size: Option<(f64, f64)>,
    zone: &Zone,
    style: intl::Style,
) -> R<Value> {
    let activity = filtered_activity(data, range, &state.prov);
    let block = BlockRange {
        a2: range.a2,
        b: range.b,
        end: range.end,
        step: range.step,
    };
    let list: Vec<Bucket> = if data.available {
        buckets(zone, &activity, block, Provider::All).ok_or(js::Decline("zone"))?
    } else {
        Vec::new()
    };
    let plot = trend_geometry(&TrendInput {
        buckets: &list,
        range: block,
        cache: state.cache,
        cost_ok: !data.cost_missing,
        size,
    });
    let (w, h, pw, ph) = (plot.w, plot.h, plot.pw, plot.ph);
    let ts = plot.token;
    let cs = plot.cost_scale;
    let x_of = |t: i64| -> f64 {
        if range.b == range.a2 {
            0.0
        } else {
            (t - range.a2) as f64 / (range.b - range.a2) as f64 * pw
        }
    };
    let x_of_f = |t: f64| -> f64 {
        if range.b == range.a2 {
            0.0
        } else {
            (t - range.a2 as f64) / (range.b - range.a2) as f64 * pw
        }
    };
    let y = |v: f64| ph - v / ts.top * ph;
    let yc = |v: f64| ph - v / cs.top * ph;
    let cost_ok = !data.cost_missing;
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
    let day_name = |at: i64| -> R<String> {
        if analytics_view::needs_year(zone, range.a2, range.a2, range.now)
            .ok_or(js::Decline("locale"))?
        {
            analytics_view::mdy_txt(zone, at).ok_or(js::Decline("locale"))
        } else {
            analytics_view::md_txt(zone, at).ok_or(js::Decline("locale"))
        }
    };
    let empty = list.is_empty() || plot.empty;
    let mut y_ticks: Vec<Value> = Vec::new();
    for i in 0..=(ts.k as i64) {
        let value = ts.step * i as f64;
        y_ticks.push(json!({
            "y": pt(y(value)),
            "left": nf_axis(value),
            "right": if cost_ok {
                crate::analytics_view::money_axis(cs.step * i as f64, cs.step).unwrap_or_else(|| "Unavailable".to_owned())
            } else {
                String::new()
            },
            "base": i == 0,
        }));
    }
    let ticks: Vec<Tick> = x_ticks(
        zone,
        style,
        TickRange {
            a2: range.a2,
            b: range.b,
            step: range.step,
        },
        pw,
    )
    .ok_or(js::Decline("zone"))?;
    let xt: Vec<Value> = ticks
        .iter()
        .map(|t| json!({ "x": pt(x_of(t.t)), "label": t.label, "major": t.major }))
        .filter(|t| {
            let x = t["x"].as_f64().unwrap_or(0.0);
            (18.0..=pw - 18.0).contains(&x)
        })
        .collect();
    let mut minor = String::new();
    for tick in &ticks {
        let x = pt(x_of(tick.t));
        if !tick.major && (18.0..=pw - 18.0).contains(&x) {
            minor.push_str(&crate::analytics_charts::dash_line(x, 0.0, x, ph, 2.0, 4.0));
        }
    }
    let tail = if data.win1 < range.b && data.win1 > range.a2 {
        pt(x_of(data.win1))
    } else {
        -1.0
    };
    let show_split =
        (state.prov.is_empty() || state.prov == "all") && cost_ok && !list.iter().any(|b| b.others);
    let show_providers =
        (state.prov.is_empty() || state.prov == "all") && list.iter().any(|b| b.others);
    let partial = cost_ok && list.iter().any(|b| b.unk);
    let mut buckets_out: Vec<Value> = Vec::new();
    for b in &list {
        let top: f64 = if state.cache {
            b.input + b.output + b.cache_write + b.cache_read
        } else {
            b.input + b.output + b.cache_write
        };
        let all = b.input + b.output + b.cache_write + b.cache_read;
        let when = if range.step > WEEK {
            format!(
                "{} weeks from {}",
                (range.step as f64 / WEEK as f64).round() as i64,
                day_txt(b.t)?
            )
        } else if range.step >= WEEK {
            format!("Week of {}", day_txt(b.t)?)
        } else if range.step >= D {
            if b.partial {
                format!(
                    "{}, {} to {}",
                    day_txt(b.t)?,
                    analytics_view::clock_txt(zone, style, b.lo).ok_or(js::Decline("locale"))?,
                    analytics_view::clock_txt(zone, style, b.hi).ok_or(js::Decline("locale"))?
                )
            } else {
                day_txt(b.t)?
            }
        } else {
            let end = if b.hi == b.t1 {
                analytics_view::hour_txt(zone, style, b.hi).ok_or(js::Decline("locale"))?
            } else {
                analytics_view::clock_txt(zone, style, b.hi).ok_or(js::Decline("locale"))?
            };
            format!(
                "{} · {} to {end}",
                day_txt(b.t)?,
                analytics_view::hour_txt(zone, style, b.lo).ok_or(js::Decline("locale"))?
            )
        };
        let split = if show_split && !b.gap {
            let pc = |p: &str| {
                b.pc.iter()
                    .find(|(id, _)| id == p)
                    .map(|(_, v)| *v)
                    .unwrap_or(0.0)
            };
            format!(
                "{} {} · {} {}",
                data.label("claude"),
                money_text(pc("claude")),
                data.label("codex"),
                money_text(pc("codex"))
            )
        } else {
            String::new()
        };
        let cost_foot = if cost_ok && b.unk {
            if split.is_empty() {
                "Partial: some cost here is not logged".to_owned()
            } else {
                format!("{split} · partial")
            }
        } else {
            split
        };
        let not_read = if b.gap {
            "Not read: no computer's logs cover this time".to_owned()
        } else if !b.missing.is_empty() {
            format!("Not fully read: {}", and_list(&b.missing))
        } else {
            String::new()
        };
        let foot: Vec<String> = [
            cost_foot,
            if b.t1 > data.win1 {
                format!(
                    "Logs read {}; later activity is not in yet",
                    analytics_view::clock_txt(zone, style, data.win1)
                        .ok_or(js::Decline("locale"))?
                )
            } else {
                not_read
            },
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect();
        let mut by_provider = String::new();
        if show_providers {
            let mut served: Vec<&String> = b
                .ptok
                .iter()
                .filter(|(_, v)| *v > 0.0)
                .map(|(p, _)| p)
                .collect();
            served.sort_by(|a, b| by_provider_order(a, b));
            by_provider = served
                .iter()
                .map(|p| {
                    let v = b
                        .ptok
                        .iter()
                        .find(|(id, _)| id == *p)
                        .map(|(_, v)| *v)
                        .unwrap_or(0.0);
                    format!("{} {}", data.label(p), tokc(v))
                })
                .collect::<Vec<_>>()
                .join(" · ");
        }
        let token_value = |v: f64| if b.gap { NOT_READ.to_owned() } else { tokc(v) };
        buckets_out.push(json!({
            "x": pt(x_of_f(b.mid)),
            "yTok": if b.gap { -1.0 } else { pt(y(top)) },
            "yCost": if !cost_ok { pt(ph) } else if b.gap || (b.unk && b.cost <= TINY) { -1.0 } else { pt(yc(b.cost)) },
            "time": when.to_uppercase(),
            "gap": b.gap,
            "vin": token_value(b.input),
            "vout": token_value(b.output),
            "vcw": token_value(b.cache_write),
            "vcr": token_value(b.cache_read),
            "all": if b.gap { NOT_READ.to_owned() } else { tokc(all) },
            "cost": if b.gap {
                NOT_READ.to_owned()
            } else if !cost_ok {
                "Unavailable".to_owned()
            } else if b.unk && b.cost <= TINY {
                not_logged()
            } else {
                money_text(b.cost)
            },
            "tin": tokx(b.input),
            "tout": tokx(b.output),
            "tcw": tokx(b.cache_write),
            "tcr": tokx(b.cache_read),
            "tall": tokx(all),
            "crDim": !state.cache,
            "byProvider": by_provider,
            "foot": foot.first().cloned().unwrap_or_default(),
            "foot2": foot.get(1).cloned().unwrap_or_default(),
        }));
    }
    let mut lut: Vec<i64> = Vec::new();
    if !buckets_out.is_empty() {
        let mut j = 0usize;
        let mut c = 0usize;
        while c <= (pw / 2.0).ceil() as usize {
            let mx = c as f64 * 2.0;
            loop {
                let next = j + 1;
                if next < buckets_out.len() {
                    let nx = buckets_out[next]["x"].as_f64().unwrap_or(0.0);
                    let cx = buckets_out[j]["x"].as_f64().unwrap_or(0.0);
                    if (nx - mx).abs() <= (cx - mx).abs() {
                        j = next;
                        continue;
                    }
                }
                break;
            }
            lut.push(j as i64);
            c += 1;
        }
    }
    let mut legend: Vec<Value> = Vec::new();
    if state.split {
        for (key, _, label, _) in TYPES
            .iter()
            .filter(|(k, _, _, _)| *k != "cr" || state.cache)
        {
            legend.push(json!({ "key": key, "label": label, "note": "" }));
        }
    } else {
        legend.push(json!({
            "key": "tok",
            "label": if state.cache { "All tokens" } else { "Tokens without cache reads" },
            "note": "left axis",
        }));
    }
    legend.push(json!({
        "key": "cost",
        "label": "Estimated cost",
        "note": if !cost_ok {
            "unavailable for this range"
        } else if partial {
            "right axis, USD, partial"
        } else {
            "right axis, USD"
        },
    }));
    let gaps: Vec<Value> = {
        let mut out: Vec<(f64, f64)> = Vec::new();
        for b in &list {
            if !b.gap {
                continue;
            }
            let x0 = pt(x_of(b.lo));
            let x1 = pt(x_of(b.hi));
            match out.last_mut() {
                Some(last) if (last.1 - x0).abs() < 0.5 => last.1 = x1,
                _ => out.push((x0, x1)),
            }
        }
        out.into_iter()
            .map(|(x0, x1)| json!({ "x0": x0, "x1": x1, "label": "NOT READ" }))
            .collect()
    };
    let sub = format!(
        "{} buckets · {}{}",
        step_word(range.step),
        prov_name(state, data),
        if range.clipped {
            format!(" · logs start {}", day_name(range.a2)?)
        } else {
            String::new()
        }
    );
    let empty_text = if !data.available {
        if data.message.is_empty() {
            "CLI usage logs are unavailable.".to_owned()
        } else {
            data.message.clone()
        }
    } else if empty {
        format!(
            "No {}activity was logged in this range.",
            if state.prov.is_empty() || state.prov == "all" {
                String::new()
            } else {
                format!("{} ", data.label(&state.prov))
            }
        )
    } else {
        String::new()
    };
    let geo = json!({
        "x0": plot.geo.x0,
        "x1": plot.geo.x1,
        "lv": plot.geo.lv.iter().map(|row| row.to_vec()).collect::<Vec<_>>(),
        "cost": plot.geo.cost.iter().map(|v| v.map_or(Value::Null, |x| json!(x))).collect::<Vec<_>>(),
    });
    Ok(json!({
        "w": w,
        "h": h,
        "pw": pt(pw),
        "ph": pt(ph),
        "geo": geo,
        "sub": sub,
        "split": state.split,
        "cache": state.cache,
        "costShown": cost_ok,
        "empty": empty,
        "emptyText": empty_text,
        "yTicks": y_ticks,
        "xTicks": xt,
        "minor": minor,
        "tailX": tail,
        "tailLabel": if tail >= 0.0 {
            format!(
                "LOGS READ {}",
                analytics_view::clock_txt(zone, style, data.win1)
                    .ok_or(js::Decline("locale"))?
                    .to_uppercase()
            )
        } else {
            String::new()
        },
        "hatch": if tail >= 0.0 { hatch(tail, 0.0, pw, ph) } else { String::new() },
        "clipNote": if range.clipped {
            format!(
                "LOGS START {}, {}",
                day_txt(range.a2)?.to_uppercase(),
                analytics_view::hour_txt(zone, style, range.a2)
                    .ok_or(js::Decline("locale"))?
                    .to_uppercase()
            )
        } else {
            String::new()
        },
        "buckets": buckets_out,
        "lut": lut,
        "legend": legend,
        "gaps": gaps,
    }))
}

/// The activity with only the rows the range and the provider keep.
fn filtered_activity(data: &ActivityData, range: &PageRange, provider: &str) -> Activity {
    let mut activity = data.activity();
    activity.hours = rows_in(data, range, provider);
    activity
}

/// The trend's eleven path strings for the same plot (the view adds them once the page is served).
pub fn trend_paths_for(
    data: &ActivityData,
    range: &PageRange,
    state: &PageState,
    size: Option<(f64, f64)>,
    zone: &Zone,
) -> R<TrendPaths> {
    let activity = filtered_activity(data, range, &state.prov);
    let block = BlockRange {
        a2: range.a2,
        b: range.b,
        end: range.end,
        step: range.step,
    };
    let list: Vec<Bucket> = if data.available {
        buckets(zone, &activity, block, Provider::All).ok_or(js::Decline("zone"))?
    } else {
        Vec::new()
    };
    let plot = trend_geometry(&TrendInput {
        buckets: &list,
        range: block,
        cache: state.cache,
        cost_ok: !data.cost_missing,
        size,
    });
    Ok(trend_paths(&plot.geo))
}

#[cfg(test)]
mod tests {
    use super::hatch;

    /// `analytics-usage.mjs`'s own `hatch`, recorded from the script (it is not exported, so the numbers below are
    /// node's answer for the same boxes; `node -e` with the function's text and its `clamp`/`pt` helpers).
    #[test]
    fn the_hatch_band_is_the_scripts_own_lines() {
        let cases: &[(f64, f64, f64, f64, &str)] = &[
            (
                0.0,
                0.0,
                40.0,
                25.0,
                "M0 0L0 0M0 8.5L8.5 0M0 17L17 0M0.5 25L25.5 0M8.9 25L33.9 0M17.4 25L40 2.4M25.9 25L40 10.9M34.4 25L40 19.4",
            ),
            (
                12.3,
                0.0,
                57.7,
                19.0,
                "M12.3 0L12.3 0M12.3 8.5L20.8 0M12.3 17L29.3 0M18.8 19L37.8 0M27.2 19L46.2 0M35.7 19L54.7 0M44.2 19L57.7 5.5M52.7 19L57.7 14",
            ),
            // the real shape of an unread tail: one column wide, so every line collapses to a point
            (
                100.0,
                0.0,
                100.0,
                33.0,
                "M100 0L100 0M100 8.5L100 8.5M100 17L100 17M100 25.5L100 25.5",
            ),
            (5.0, 5.0, 5.0, 5.0, ""),
            (
                0.0,
                0.0,
                200.0,
                8.5,
                "M0 0L0 0M0 8.5L8.5 0M8.5 8.5L17 0M17 8.5L25.5 0M25.4 8.5L33.9 0M33.9 8.5L42.4 0M42.4 8.5L50.9 0M50.9 8.5L59.4 0M59.4 8.5L67.9 0M67.9 8.5L76.4 0M76.4 8.5L84.9 0M84.8 8.5L93.3 0M93.3 8.5L101.8 0M101.8 8.5L110.3 0M110.3 8.5L118.8 0M118.8 8.5L127.3 0M127.3 8.5L135.8 0M135.7 8.5L144.2 0M144.2 8.5L152.7 0M152.7 8.5L161.2 0M161.2 8.5L169.7 0M169.7 8.5L178.2 0M178.2 8.5L186.7 0M186.7 8.5L195.2 0M195.1 8.5L200 3.6",
            ),
        ];
        for (x0, y0, x1, y1, want) in cases {
            assert_eq!(
                hatch(*x0, *y0, *x1, *y1),
                *want,
                "hatch({x0}, {y0}, {x1}, {y1})"
            );
        }
    }
}
