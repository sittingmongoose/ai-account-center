//! The Analytics quota block's severity and series rules: `analytics-quota.mjs`'s `sev`, `antigravitySeriesOrder`,
//! `mainWindow`, `bindingWeekly`, `historyOf` and `project` — which window a row summarises, which weekly window
//! binds the account, how one history is merged from the series that share a key, and where the recent pace takes
//! a window by its reset.
//!
//! The predicates the script builds a row from (`view-model.mjs`'s `period`, `usedPercent`, `isWeeklyScoped`,
//! `isMeterWindow`, `currentUsedPercent`) belong to the shared-words step, so this module takes their answers as
//! [`Window`]'s fields — exactly the shape `quotaAccounts` already computes (`period`, `used`, `scoped`, `meter`)
//! before these rules read them. Nothing here re-derives a percentage, a period or a scope: a rule that guessed
//! one would be a second engine over the same account.
//!
//! Truthfulness: a missing reading stays `None` (never 0), a projection is labelled as one, and a value the proven
//! layer cannot write says nothing rather than a rounded guess.

use aac_num::ecma;
use aac_num::intl;

use crate::analytics_view;

/// The providers the quota block has rows for, in the page's order (`QUOTA_PROVIDERS`): every
/// dashboard provider with an analytics row, by the table's own long label. Derived from
/// `aac-providers`, never a second list.
pub fn quota_providers() -> Vec<(&'static str, &'static str)> {
    aac_providers::dashboard_providers()
        .filter(|provider| provider.analytics.is_some())
        .map(|provider| (provider.id.as_str(), provider.long_label))
        .collect()
}

/// Antigravity's app-side weekly window: a separate quota from the CLI's.
pub const ANTIGRAVITY_APP_WEEKLY: &str = "gemini-weekly";

/// The canonical weekly window of a provider, if it has one (`MAIN_WINDOW` in the page's script).
/// The provider table carries no weekly-window field, so the three keys live here; membership is
/// still the table's answer (`aac_providers::provider`), never a second provider list.
pub(crate) fn main_window_key(provider: &str) -> Option<&'static str> {
    aac_providers::provider(provider)?;
    match provider {
        "codex" | "claude" => Some("seven_day"),
        "antigravity" => Some("cli-gemini-weekly"),
        _ => None,
    }
}

/// The kinds that are amounts, not meters: never a quota window.
fn is_amount(kind: &str) -> bool {
    matches!(kind, "balance" | "extra_usage" | "spend")
}

/// `sev`: the severity word a used percentage carries. Over 100 is "over", never clamped; a missing reading is
/// "na", never "calm".
pub fn sev(used: Option<f64>) -> &'static str {
    let Some(used) = used.filter(|v| v.is_finite()) else {
        return "na";
    };
    if used > 100.0 {
        "over"
    } else if used >= 95.0 {
        "crit"
    } else if used >= 80.0 {
        "warn"
    } else {
        "calm"
    }
}

/// `SEV_INT`: the severity's order, for a sort that puts the worst row first.
pub fn sev_rank(word: &str) -> i32 {
    match word {
        "calm" => 0,
        "warn" => 1,
        "crit" => 2,
        "over" => 3,
        _ => -1,
    }
}

/// `antigravitySeriesOrder`: the CLI's weekly series first, the app's second, everything else after.
pub fn antigravity_series_order(key: &str) -> i32 {
    if Some(key) == main_window_key("antigravity") {
        0
    } else if key == ANTIGRAVITY_APP_WEEKLY {
        1
    } else {
        2
    }
}

/// A quota window as `quotaAccounts` hands it to these rules: the raw window's key, kind and unlimited flag, plus
/// the answers of the shared predicates (`period`, `usedPercent` after a passed reset, `isWeeklyScoped`,
/// `isMeterWindow`).
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    /// `w.key`.
    pub key: String,
    /// `period(w)`: `"5h"`, `"week"`, `"month"` or `"other"`.
    pub period: &'static str,
    /// `currentUsedPercent(a, w, now)`: `None` when the window reports no current reading.
    pub used: Option<f64>,
    /// `isWeeklyScoped(w)`: a weekly meter scoped to one model (Fable, Opus, ...).
    pub scoped: bool,
    /// `w.kind`, `"rate_limit"` when the window names none.
    pub kind: String,
    /// `w.unlimited`: an unlimited plan reports no percentage.
    pub unlimited: bool,
    /// `w.resetAt` as epoch ms, when the window reports one.
    pub reset_at: Option<i64>,
}

/// The windows a quota row may summarise: not an amount, and never a weekly-scoped one.
fn summarisable(windows: &[Window]) -> Vec<&Window> {
    windows
        .iter()
        .filter(|window| !is_amount(&window.kind) && !window.scoped)
        .collect()
}

/// `mainWindow`: the window a quota-history row summarises — the canonical weekly window, else the first weekly
/// rate limit with a reading, else the first rate limit with a reading, else the first rate limit; never a
/// weekly-scoped window and never an amount, so a scoped weekly is never mistaken for the account weekly.
/// Antigravity's CLI and app quotas are separate, so Antigravity only uses the canonical window.
pub fn main_window<'a>(provider: &str, windows: &'a [Window]) -> Option<&'a Window> {
    main_window_index(provider, windows).map(|index| &windows[index])
}

/// `mainWindow` as the position in `windows`: the caller finds the account's own window by position, the way the
/// script finds it by object identity (`w.raw`), so duplicate keys cannot pick the wrong row.
pub fn main_window_index(provider: &str, windows: &[Window]) -> Option<usize> {
    let list = summarisable(windows);
    let canonical =
        main_window_key(provider).and_then(|key| list.iter().find(|w| w.key == key).copied());
    let chosen = if provider == "antigravity" {
        canonical
    } else {
        canonical
            .or_else(|| {
                list.iter()
                    .copied()
                    .find(|w| w.period == "week" && w.used.is_some())
            })
            .or_else(|| list.iter().copied().find(|w| w.used.is_some()))
            .or_else(|| list.first().copied())
    }?;
    windows.iter().position(|w| std::ptr::eq(w, chosen))
}

/// `bindingWeekly`: the tightest (highest-used) weekly meter among the account-wide window and every
/// weekly-scoped window, so a scoped limit is never lost behind the aggregate.
pub fn binding_weekly(windows: &[Window]) -> Option<&Window> {
    let mut best: Option<&Window> = None;
    for window in windows {
        if is_amount(&window.kind) || window.period != "week" || window.used.is_none() {
            continue;
        }
        let better = match best {
            None => true,
            Some(current) => window.used > current.used,
        };
        if better {
            best = Some(window);
        }
    }
    best
}

/// One merged history sample: the instant, the reading (`None` when the sample was unavailable), and the reset the
/// sample was taken under.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    /// `Date.parse(point.sampledAt)`.
    pub t: i64,
    /// `usedPercent(point)` for an `ok`/`cached` sample, else `None`.
    pub v: Option<f64>,
    /// `Date.parse(point.resetAt)`, when it is a valid date.
    pub reset: Option<i64>,
}

/// A quota series point as the answer carries it, before the merge.
#[derive(Clone, Debug, PartialEq)]
pub struct Point {
    /// `point.sampledAt`, as the answer writes it.
    pub sampled_at: String,
    /// `point.status` (`"ok"`, `"cached"`, `"unavailable"`, ...).
    pub status: String,
    /// `usedPercent(point)`: the reading the point itself carries, if any.
    pub used: Option<f64>,
    /// `point.resetAt`, as the answer writes it.
    pub reset_at: String,
}

/// A series of samples under one window key.
#[derive(Clone, Debug, PartialEq)]
pub struct Series {
    /// `window.key`.
    pub key: String,
    /// `window.points`.
    pub points: Vec<Point>,
}

/// `historyOf`: one merged history per account and window key, from every series with that key (a renamed label is
/// the same window). An unavailable sample stays `None`; a duplicate keeps the real reading.
pub fn history_of(series: &[Series], key: &str) -> Vec<Sample> {
    let mut merged: Vec<Sample> = Vec::new();
    for window in series.iter().filter(|s| s.key == key) {
        for point in &window.points {
            let Some(t) = ecma::parse_instant(&point.sampled_at) else {
                continue;
            };
            let ok = matches!(point.status.as_str(), "ok" | "cached");
            let v = if ok { point.used } else { None };
            let reset = ecma::parse_instant(&point.reset_at);
            match merged.iter_mut().find(|sample| sample.t == t) {
                None => merged.push(Sample { t, v, reset }),
                Some(current) => {
                    if current.v.is_none() && v.is_some() {
                        current.v = v;
                        current.reset = reset;
                    }
                }
            }
        }
    }
    merged.sort_by_key(|sample| sample.t);
    merged
}

/// Where the recent pace takes a window by its reset (`project`), with the line it is said as.
#[derive(Clone, Debug, PartialEq)]
pub struct Projection {
    /// `"na"`, `"limit"`, `"due"`, `"noreset"`, `"thin"`, `"flat"`, `"runout"` or `"ok"`.
    pub kind: &'static str,
    /// The order the page sorts projections in: 5 at the limit, 4 running out, 3 flat or fine, 2 thin, 1 due.
    pub rank: u8,
    /// The sentence beside the row.
    pub text: String,
    /// Percent used per hour, when the pace was measured.
    pub rate: Option<f64>,
    /// Percent left at the reset, when the pace allows saying it.
    pub left: Option<f64>,
    /// The instant the window is expected to fill, when it runs out before its reset.
    pub at: Option<i64>,
    /// The span between filling and the reset, when it runs out before its reset.
    pub before: Option<i64>,
}

/// `project`: where the recent pace takes a window by its reset, from readings of the same reset period only.
pub fn project(
    window: &Window,
    now: i64,
    history: &[Sample],
    zone: &intl::Zone,
    style: intl::Style,
) -> Projection {
    let plain = |kind: &'static str, rank: u8, text: &str| Projection {
        kind,
        rank,
        text: text.to_owned(),
        rate: None,
        left: None,
        at: None,
        before: None,
    };
    let Some(used) = window.used.filter(|v| v.is_finite()) else {
        return plain("na", 0, "No current reading");
    };
    if used >= 100.0 {
        let text = match window.reset_at {
            Some(at) => match analytics_view::time_txt(zone, style, at) {
                Some(word) => format!("At the limit until {word}"),
                None => "At the limit, no reset reported".to_owned(),
            },
            None => "At the limit, no reset reported".to_owned(),
        };
        return plain("limit", 5, &text);
    }
    let Some(reset_at) = window.reset_at else {
        return plain("noreset", 1, "No reset reported");
    };
    if reset_at <= now {
        return plain("due", 1, "Reset due; awaiting a current reading");
    }
    // only readings taken under this same reset period say anything about this window's pace
    let same: Vec<&Sample> = history
        .iter()
        .filter(|sample| {
            sample.v.is_some()
                && sample
                    .reset
                    .is_some_and(|reset| (reset - reset_at).abs() < 600_000)
        })
        .collect();
    let span = match (same.first(), same.last()) {
        (Some(first), Some(last)) => last.t - first.t,
        _ => 0,
    };
    if same.len() < 3 || span < 2 * crate::analytics_time::H {
        return plain("thin", 2, "Too little data to project");
    }
    let first = same[0];
    let last = same[same.len() - 1];
    let hours = span as f64 / crate::analytics_time::H as f64;
    let rate = (last.v.unwrap_or(0.0) - first.v.unwrap_or(0.0)) / hours;
    let hours_left = (reset_at - now) as f64 / crate::analytics_time::H as f64;
    if rate <= 0.005 {
        return Projection {
            kind: "flat",
            rank: 3,
            text: format!("About {}% left at reset", whole(100.0 - used).unwrap_or(0)),
            rate: Some(0.0),
            left: None,
            at: None,
            before: None,
        };
    }
    let to_full = (100.0 - used) / rate;
    if to_full < hours_left {
        let before = (hours_left - to_full) * crate::analytics_time::H as f64;
        return Projection {
            kind: "runout",
            rank: 4,
            text: format!(
                "Runs out about {} before reset",
                analytics_view::duration(before)
            ),
            rate: Some(rate),
            left: None,
            at: Some(now + (to_full * crate::analytics_time::H as f64).round() as i64),
            before: Some(before as i64),
        };
    }
    let left = 100.0 - (used + rate * hours_left);
    Projection {
        kind: "ok",
        rank: 3,
        text: format!("About {}% left at reset", whole(left).unwrap_or(0)),
        rate: Some(rate),
        left: Some(left),
        at: None,
        before: None,
    }
}

/// `Math.round` of a percentage, as a whole number the sentence says; `None` where the layer cannot write it.
fn whole(value: f64) -> Option<i64> {
    let rounded = ecma::math_round(value);
    (rounded.abs() < 9e15).then_some(rounded as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(key: &str, period: &'static str, used: Option<f64>) -> Window {
        Window {
            key: key.to_owned(),
            period,
            used,
            scoped: false,
            kind: "rate_limit".into(),
            unlimited: false,
            reset_at: None,
        }
    }

    fn new_york() -> intl::Zone {
        intl::Zone::proven(
            1_704_067_200_000,
            1_798_761_600_000,
            &[
                [1_704_067_200_000, -300],
                [1_710_054_000_000, -240],
                [1_730_613_600_000, -300],
                [1_741_503_600_000, -240],
                [1_762_063_200_000, -300],
                [1_772_953_200_000, -240],
                [1_793_512_800_000, -300],
            ],
        )
        .expect("New York from 2024 through 2027")
    }

    fn style() -> intl::Style {
        intl::Style {
            sep: " ",
            joiner: ", ",
        }
    }

    /// `sev` at every boundary the page colours by, and the order a sort puts them in.
    #[test]
    fn severity_is_the_colour_contract() {
        assert_eq!(sev(None), "na");
        assert_eq!(sev(Some(f64::NAN)), "na");
        assert_eq!(sev(Some(0.0)), "calm");
        assert_eq!(sev(Some(79.9)), "calm");
        assert_eq!(sev(Some(80.0)), "warn");
        assert_eq!(sev(Some(94.9)), "warn");
        assert_eq!(sev(Some(95.0)), "crit");
        assert_eq!(sev(Some(100.0)), "crit");
        assert_eq!(sev(Some(100.1)), "over");
        assert_eq!(sev_rank("na"), -1);
        assert!(sev_rank("calm") < sev_rank("warn"));
        assert!(sev_rank("warn") < sev_rank("crit"));
        assert!(sev_rank("crit") < sev_rank("over"));
    }

    /// The canonical window wins; a scoped weekly never does; Antigravity only uses its CLI weekly.
    #[test]
    fn the_row_summarises_the_canonical_window_and_never_a_scoped_one() {
        let mut scoped = window("seven_day_fable", "week", Some(99.0));
        scoped.scoped = true;
        let week = window("seven_day", "week", Some(40.0));
        let five = window("five_hour", "5h", Some(90.0));
        let windows = vec![scoped.clone(), five.clone(), week.clone()];
        assert_eq!(
            main_window("claude", &windows).map(|w| w.key.clone()),
            Some("seven_day".into())
        );
        // with no canonical window, the first weekly reading beats a tighter five-hour one
        let no_canonical = vec![five.clone(), week.clone()];
        assert_eq!(
            main_window("mistral", &no_canonical).map(|w| w.key.clone()),
            Some("seven_day".into())
        );
        // antigravity: the CLI weekly only, and nothing when it is absent
        let cli = window("cli-gemini-weekly", "week", None);
        let app = window(ANTIGRAVITY_APP_WEEKLY, "week", Some(10.0));
        assert_eq!(
            main_window("antigravity", &[app.clone(), cli.clone()]).map(|w| w.key.clone()),
            Some("cli-gemini-weekly".into())
        );
        assert_eq!(main_window("antigravity", &[app]), None);
        // a scoped weekly is never the row's window, even as the only one
        assert_eq!(main_window("claude", std::slice::from_ref(&scoped)), None);
        // an amount is never a window, even as the only one
        let mut balance = window("balance", "other", Some(5.0));
        balance.kind = "balance".into();
        assert_eq!(main_window("claude", &[balance]), None);
    }

    /// `bindingWeekly` takes the tightest weekly meter, scoped windows included, and ignores a window with no
    /// reading.
    #[test]
    fn the_binding_weekly_is_the_tightest_reading() {
        let mut scoped = window("seven_day_opus", "week", Some(97.0));
        scoped.scoped = true;
        let week = window("seven_day", "week", Some(60.0));
        let blank = window("five_hour", "week", None);
        assert_eq!(
            binding_weekly(&[week.clone(), scoped.clone(), blank.clone()]).map(|w| w.key.clone()),
            Some("seven_day_opus".into())
        );
        assert_eq!(
            binding_weekly(std::slice::from_ref(&week)).map(|w| w.key.clone()),
            Some("seven_day".into())
        );
        assert_eq!(binding_weekly(&[blank]), None);
        // the first of two equal readings keeps the row's own order
        let tie = window("seven_day", "week", Some(60.0));
        assert_eq!(
            binding_weekly(&[week, tie]).map(|w| w.key.clone()),
            Some("seven_day".into())
        );
    }

    /// `historyOf`: two series under one key merge into one; a duplicate keeps the real reading; an unavailable
    /// sample stays a gap.
    #[test]
    fn one_history_per_window_key() {
        let point = |at: &str, status: &str, used: Option<f64>, reset: &str| Point {
            sampled_at: at.to_owned(),
            status: status.to_owned(),
            used,
            reset_at: reset.to_owned(),
        };
        let series = vec![
            Series {
                key: "seven_day".into(),
                points: vec![
                    point(
                        "2026-11-02T00:00:00.000Z",
                        "ok",
                        Some(10.0),
                        "2026-11-05T00:00:00.000Z",
                    ),
                    point("2026-11-02T01:00:00.000Z", "unavailable", None, ""),
                ],
            },
            Series {
                key: "seven_day".into(),
                points: vec![
                    point(
                        "2026-11-02T01:00:00.000Z",
                        "ok",
                        Some(12.0),
                        "2026-11-05T00:00:00.000Z",
                    ),
                    point(
                        "2026-11-02T02:00:00.000Z",
                        "cached",
                        Some(14.0),
                        "2026-11-05T00:00:00.000Z",
                    ),
                ],
            },
            Series {
                key: "five_hour".into(),
                points: vec![point("2026-11-02T03:00:00.000Z", "ok", Some(50.0), "")],
            },
        ];
        let merged = history_of(&series, "seven_day");
        assert_eq!(merged.len(), 3);
        assert_eq!(merged[0].t, 1_793_577_600_000);
        assert_eq!(merged[0].v, Some(10.0));
        assert_eq!(merged[0].reset, Some(1_793_836_800_000));
        // the second series' real reading replaced the gap, and its reset came with it
        assert_eq!(merged[1].v, Some(12.0));
        assert_eq!(merged[1].reset, Some(1_793_836_800_000));
        assert_eq!(merged[2].v, Some(14.0));
        assert!(merged.windows(2).all(|pair| pair[0].t < pair[1].t));
        assert_eq!(history_of(&series, "weekly").len(), 0);
    }

    /// The projection's branches, each pinned to the sentence the script writes: no reading, at the limit, due,
    /// no reset, too thin, flat, running out and fine.
    #[test]
    fn the_pace_says_what_it_can_prove() {
        let zone = new_york();
        let style = style();
        let now = 1_793_572_800_000;
        let mut w = window("seven_day", "week", None);
        assert_eq!(
            project(&w, now, &[], &zone, style).text,
            "No current reading"
        );
        assert_eq!(project(&w, now, &[], &zone, style).kind, "na");
        // at the limit, with a reset the zone can word
        w.used = Some(100.0);
        w.reset_at = Some(1_793_846_400_000);
        let at_limit = project(&w, now, &[], &zone, style);
        assert_eq!(at_limit.kind, "limit");
        assert_eq!(at_limit.text, "At the limit until Nov 4, 9:40 PM");
        // due: the reset has passed
        w.used = Some(40.0);
        w.reset_at = Some(now - 1);
        assert_eq!(
            project(&w, now, &[], &zone, style).text,
            "Reset due; awaiting a current reading"
        );
        // no reset at all
        w.reset_at = None;
        assert_eq!(
            project(&w, now, &[], &zone, style).text,
            "No reset reported"
        );
        // fewer than three readings of this reset period: too thin
        w.reset_at = Some(now + 48 * 3_600_000);
        let thin = vec![
            Sample {
                t: now - 3 * 3_600_000,
                v: Some(10.0),
                reset: w.reset_at,
            },
            Sample {
                t: now - 2 * 3_600_000,
                v: Some(12.0),
                reset: w.reset_at,
            },
        ];
        assert_eq!(
            project(&w, now, &thin, &zone, style).text,
            "Too little data to project"
        );
        assert_eq!(project(&w, now, &thin, &zone, style).rank, 2);
        // flat: a pace that does not move (the window reads 60, as the oracle's case does)
        w.used = Some(60.0);
        let flat = vec![
            Sample {
                t: now - 3 * 3_600_000,
                v: Some(60.0),
                reset: w.reset_at,
            },
            Sample {
                t: now - 2 * 3_600_000,
                v: Some(60.0),
                reset: w.reset_at,
            },
            Sample {
                t: now - 3_600_000,
                v: Some(60.0),
                reset: w.reset_at,
            },
        ];
        let flat_word = project(&w, now, &flat, &zone, style);
        assert_eq!(flat_word.kind, "flat");
        assert_eq!(flat_word.text, "About 40% left at reset");
        // running out: 2%/h with 60 used leaves 20 h to full and 48 h to the reset
        w.used = Some(60.0);
        let rising = vec![
            Sample {
                t: now - 4 * 3_600_000,
                v: Some(52.0),
                reset: w.reset_at,
            },
            Sample {
                t: now - 2 * 3_600_000,
                v: Some(56.0),
                reset: w.reset_at,
            },
            Sample {
                t: now,
                v: Some(60.0),
                reset: w.reset_at,
            },
        ];
        let runout = project(&w, now, &rising, &zone, style);
        assert_eq!(runout.kind, "runout");
        assert_eq!(runout.text, "Runs out about 1d 4h before reset");
        assert_eq!(runout.before, Some(28 * 3_600_000));
        // fine: 1.5%/h with 20 used leaves 8% at the 48 h reset
        w.used = Some(20.0);
        let slow = vec![
            Sample {
                t: now - 4 * 3_600_000,
                v: Some(14.0),
                reset: w.reset_at,
            },
            Sample {
                t: now - 2 * 3_600_000,
                v: Some(16.0),
                reset: w.reset_at,
            },
            Sample {
                t: now,
                v: Some(20.0),
                reset: w.reset_at,
            },
        ];
        let fine = project(&w, now, &slow, &zone, style);
        assert_eq!(fine.kind, "ok");
        assert_eq!(fine.text, "About 8% left at reset");
        assert_eq!(fine.left, Some(8.0));
        assert_eq!(fine.rate, Some(1.5));
        assert_eq!(runout.rate, Some(2.0));
    }
}
