use super::{Account, Ctx, Exhibit, HashSet, Item, MAX_EXHIBITS, Value, Zone, intl, key, word};
use crate::analytics_accounts::{self, QuotaWindow};
use crate::analytics_focus::{SeriesRef, focus_series};
use crate::analytics_quota::{self, Sample};
use crate::analytics_quota_view::window_shape;
use crate::analytics_time::{D, H};
use crate::analytics_usage::provider_label;
use crate::{analytics_view, js};

fn reading(value: Option<f64>, cached: bool) -> &'static str {
    if value.is_some_and(|v| v > 100.0) {
        "over"
    } else if cached {
        "cached"
    } else {
        "measured"
    }
}

fn percent(value: Option<f64>) -> String {
    value
        .and_then(|v| js::nf2_any(v).ok())
        .map_or_else(|| "No reading".into(), |v| format!("{v}%"))
}

fn current(account: &Account, window: &QuotaWindow, ctx: &Ctx) -> (Option<f64>, bool, Option<i64>) {
    let source = ctx
        .dashboard
        .and_then(|d| d["accounts"].as_array())
        .and_then(|rows| rows.iter().find(|a| a["id"] == account.id))
        .or(account.analytics.as_ref());
    let status = source.map(|a| word(&a["status"])).unwrap_or_default();
    let window_status = word(&window.raw["status"]);
    let valid = !account.no_quota
        && matches!(window_status, "" | "ok" | "cached")
        && !matches!(status, "unavailable" | "error" | "needs_sign_in");
    (
        window.used.filter(|_| valid),
        status == "cached" || window_status == "cached",
        window.raw["sampledAt"]
            .as_str()
            .or_else(|| source.and_then(|s| s["sampledAt"].as_str()))
            .and_then(|at| js::parse_date(at).ok().flatten()),
    )
}

struct Focus<'a> {
    now: i64,
    from: i64,
    bounds: (Option<i64>, Option<i64>),
    zone: &'a Zone,
    style: intl::Style,
}

impl Focus<'_> {
    fn lane(
        &self,
        exhibit: &mut Exhibit,
        account: &Account,
        window: &QuotaWindow,
        name: &str,
        ctx: &Ctx,
    ) -> Option<()> {
        let id = key(&format!("{}\0{}", account.id, window.key));
        let readings = analytics_quota::readings(
            &analytics_accounts::series(account.analytics.as_ref()),
            &window.key,
        );
        let allowed = |t: i64| {
            t <= self.now
                && (account.provider != "antigravity"
                    || (self.bounds.0.is_none_or(|from| t >= from)
                        && self.bounds.1.is_none_or(|to| t <= to)))
        };
        let history: Vec<_> = readings
            .iter()
            .map(|(p, _)| *p)
            .filter(|p| allowed(p.t))
            .collect();
        let (used, cached, sampled) = current(account, window, ctx);
        let mut shape = window_shape(window);
        shape.used = used;
        let projection =
            analytics_quota::project(&shape, self.now, &history, self.zone, self.style);
        let mut add = |suffix: String, at: i64, value: Option<f64>, state, cached, note: &str| {
            let label = analytics_view::time_txt(self.zone, self.style, at)?;
            let text = percent(value);
            exhibit.push(
                Item::new(&format!("{id}-{suffix}"), &label, value, &text, state)
                    .cached(cached)
                    .time(name, at, None)
                    .note(note),
            )
        };
        let mut previous: Option<Sample> = None;
        let current_point = Sample {
            t: self.now,
            v: used,
            reset: window.reset_at,
        };
        for (sample, cached) in readings
            .into_iter()
            .filter(|(p, _)| p.t >= self.from && p.t < self.now && allowed(p.t))
            .chain([(current_point, cached)])
        {
            if let Some(prev) = previous
                && prev.v.is_some()
                && sample.v.is_some()
                && sample.t > prev.t + 1
                && let Some(reset) = prev.reset
                && reset > prev.t
                && reset <= sample.t
                && sample
                    .reset
                    .is_none_or(|next| (next - reset).abs() > 600_000)
            {
                let at = reset.min(sample.t - 1);
                add(
                    at.to_string(),
                    at,
                    None,
                    "unavailable",
                    false,
                    "Window reset",
                )?;
            }
            let mut note = String::new();
            let suffix = if sample.t == self.now {
                if let Some(time) =
                    sampled.and_then(|t| analytics_view::time_txt(self.zone, self.style, t))
                {
                    note.push_str(&format!("Sampled {time}"));
                }
                if !projection.text.is_empty() {
                    if !note.is_empty() {
                        note.push_str(" · ");
                    }
                    note.push_str(&projection.text);
                }
                "current".to_owned()
            } else {
                sample.t.to_string()
            };
            add(
                suffix,
                sample.t,
                sample.v,
                reading(sample.v, cached),
                cached,
                &note,
            )?;
            previous = Some(sample);
        }
        if let (Some(cur), Some(reset)) = (used, window.reset_at)
            && reset > self.now
            && reset <= self.now + 32 * D
            && (projection.rate.is_some() || projection.kind == "limit")
        {
            let end = projection.at.unwrap_or(reset - 1).min(reset - 1);
            let count = ((end - self.now + H - 1) / H).clamp(1, 24);
            for i in 1..=count {
                let at = self.now + (end - self.now) * i / count;
                if at <= self.now {
                    continue;
                }
                let value = if projection.kind == "limit" {
                    cur
                } else if projection.at == Some(at) {
                    100.0
                } else {
                    (cur + projection.rate? * (at - self.now) as f64 / H as f64).min(100.0)
                };
                let suffix = if i == count {
                    "forecast".to_owned()
                } else {
                    format!("forecast-{i}")
                };
                add(
                    suffix,
                    at,
                    Some(value),
                    "projected",
                    false,
                    &projection.text,
                )?;
            }
        }
        Some(())
    }
}

fn lane_name(reference: &SeriesRef, seen: &mut HashSet<String>) -> String {
    let name = if reference.name.is_empty() {
        "Usage"
    } else {
        &reference.name
    };
    let first = super::bounded(name);
    if seen.insert(first.clone()) {
        return first;
    }
    let mut i = 2;
    loop {
        let name = format!("{i} · {first}");
        let name = super::bounded(&name);
        if seen.insert(name.clone()) {
            return name;
        }
        i += 1;
    }
}

pub(super) fn append(
    exhibits: &mut Vec<Exhibit>,
    payload: &Value,
    accounts: &[Account],
    ctx: &Ctx,
    (zone, style): (&Zone, intl::Style),
) -> Option<()> {
    let mut quota = Exhibit::new("quota", "Quota used by account", "columns", "%");
    for account in accounts {
        let window = account.main();
        let (used, cached, sampled) = window.map(|w| current(account, w, ctx)).unwrap_or_default();
        let name = format!("{} · {}", provider_label(&account.provider), account.email);
        let label = match window {
            Some(w) => format!("{name} · {}", w.short),
            None => name,
        };
        let text = if account.no_quota {
            "No quota reported".into()
        } else {
            percent(used)
        };
        let mut item = Item::new(
            &key(&account.id),
            &label,
            used,
            &text,
            reading(used, cached),
        );
        item = item.cached(cached);
        if let Some(time) = sampled.and_then(|t| analytics_view::time_txt(zone, style, t)) {
            item = item.note(&format!("Sampled {time}"));
        }
        item.account_id = Some(account.id.clone());
        quota.push(item)?;
    }
    exhibits.push(quota);
    let start = analytics_accounts::history_start(payload, ctx.now).ok()?;
    let focus = Focus {
        now: ctx.now,
        from: (ctx.now - 7 * D).max(start - 20 * 60_000),
        bounds: analytics_accounts::range_bounds(payload, ctx.now).ok()?,
        zone,
        style,
    };
    let mut total: usize = exhibits.iter().map(|e| e.items.len()).sum();
    for account in accounts.iter().filter(|a| ctx.open.contains(&a.id)) {
        let (_, compare, series) = focus_series(accounts, account, ctx).ok()?;
        let title = if compare {
            "Compare quota"
        } else {
            "Quota history"
        };
        let label = format!(
            "{title} · {} · {}",
            provider_label(&account.provider),
            account.email
        );
        for (index, lanes) in series.chunks(5).enumerate() {
            if exhibits.len() >= MAX_EXHIBITS {
                return None;
            }
            let id = format!("focus-{}-{index}", key(&account.id));
            let mut exhibit = Exhibit::new(&id, &label, "ribbon", "%");
            let mut names = HashSet::new();
            for lane in lanes {
                let peer = &accounts[lane.account];
                let name = lane_name(lane, &mut names);
                focus.lane(&mut exhibit, peer, &peer.windows[lane.window], &name, ctx)?;
            }
            total += exhibit.items.len();
            if total > super::MAX_TOTAL {
                return None;
            }
            exhibits.push(exhibit);
        }
    }
    Some(())
}
