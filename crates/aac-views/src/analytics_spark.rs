//! The quota history's sparklines and the axis every row shares: `analytics-quota.mjs`'s `sparkRuns` and
//! `quotaAxis`.
//!
//! A sparkline is one window's merged history (`history_of`) drawn as step runs in a 600 x 24 viewbox: each run is a
//! horizontal step drawn in the severity colour of its own reading, a gap is a gap, a reset is never bridged, and the
//! live reading steps the line to "now". Everything here is the script's own arithmetic, including its rounding: a
//! coordinate is a tenth by `Math.round` and spelled by `String(x)`, so a path is byte-identical to the one the page
//! draws today.
//!
//! The axis is the display zone's calendar (`bucketStart`/`nextBucket`, `zonedHour`, `wdTxt`, `hourTxt`), so it is
//! handed the proven zone facts and the proven style; a word the layer cannot write declines the axis rather than
//! inventing a label.

use aac_num::ecma;
use aac_num::intl;

use crate::analytics_charts::dash_line;
use crate::analytics_quota::{Series, Window, history_of, main_window_key, sev};
use crate::analytics_time::{D, H, bucket_start, hour, next_bucket};
use crate::analytics_view::{hour_txt, wd_txt};

/// Said for an Antigravity CLI weekly window with no T3 Gemini weekly history in the range.
pub const NO_T3_HISTORY: &str = "No T3 Gemini weekly history in this range";

/// The sparkline's viewbox: the script draws every row 600 wide and 24 tall.
const BOX_W: f64 = 600.0;
/// `Hv`.
const BOX_H: f64 = 24.0;
/// The viewbox height as the path spells it (`${Hv}` in the fill string).
const BOX_H_TEXT: &str = "24";
/// Two readings whose resets are further apart than this are different reset periods.
const RESET_APART_MS: i64 = 10 * 60_000;
/// A live reading this far from the last sample steps the line to the right edge.
const LIVE_STEP: f64 = 0.005;

/// One window's sparkline: four severity lines and their fills, the limit line, and the words a row shows instead
/// when there is nothing to draw.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SparkRuns {
    /// Step runs a calm reading owns.
    pub calm_line: String,
    /// Step runs a warning reading owns.
    pub warn_line: String,
    /// Step runs a critical reading owns.
    pub crit_line: String,
    /// Step runs an over-limit reading owns.
    pub over_line: String,
    /// The calm fills.
    pub calm_fill: String,
    /// The warning fills.
    pub warn_fill: String,
    /// The critical fills.
    pub crit_fill: String,
    /// The over-limit fills.
    pub over_fill: String,
    /// The dotted 100% line.
    pub limit: String,
    /// How many readings the history holds (a gap is not one).
    pub points: usize,
    /// Why there is nothing to draw, when there is nothing to draw.
    pub na: String,
}

/// A coordinate as the path spells it: to a tenth, `Math.round`'s halves going up, then `String(x)`.
fn pt(value: f64) -> f64 {
    ecma::math_round(value * 10.0) / 10.0
}

/// The path text of a coordinate.
fn pt_text(value: f64) -> String {
    ecma::to_string(pt(value))
}

/// One step run of a sparkline, before it is spelled.
#[derive(Clone, Copy, Debug)]
struct Run {
    /// Left edge.
    x0: f64,
    /// The run's own reading.
    v: f64,
    /// The reading the step rises from, when the run steps up from one.
    from: Option<f64>,
    /// Right edge; `None` until the next reading closes it.
    x1: Option<f64>,
}

/// Close the newest run at `x1`, as the script's `close` does (a run already closed keeps its edge).
fn close(runs: &mut [Run], x1: f64) {
    if let Some(run) = runs.last_mut()
        && run.x1.is_none()
    {
        run.x1 = Some(x1);
    }
}

/// `sparkRuns`: one window's history as step runs in a 600 x 24 viewbox, coloured by each run's own reading.
///
/// `window` is the row's window (`None` when the account reports none), `series` the account's analytics windows
/// (the history is merged from every series with the window's key), `t0`/`now` the axis window, and `range` the
/// answer's own range as parsed instants (Antigravity draws only inside it).
pub fn spark_runs(
    provider: &str,
    window: Option<&Window>,
    series: &[Series],
    t0: i64,
    now: i64,
    range: (Option<i64>, Option<i64>),
) -> SparkRuns {
    let mut out = SparkRuns::default();
    let Some(window) = window else {
        out.na = "No usage window reported".to_owned();
        return out;
    };
    let antigravity = provider == "antigravity";
    // Antigravity's CLI weekly is drawn inside the answer's range; every other row over the whole axis.
    let (from, to) = if antigravity {
        (
            range.0.unwrap_or(i64::MIN),
            range.1.map_or(now, |to| to.min(now)),
        )
    } else {
        (t0, i64::MAX)
    };
    let pts: Vec<_> = history_of(series, &window.key)
        .into_iter()
        .filter(|p| p.t >= t0.max(from) && p.t <= to)
        .collect();
    if antigravity
        && main_window_key(provider) == Some(window.key.as_str())
        && !pts.iter().any(|p| p.v.is_some())
    {
        out.na = NO_T3_HISTORY.to_owned();
        return out;
    }
    if pts.is_empty() {
        out.na = "No history yet".to_owned();
        return out;
    }
    let cur = window.used.filter(|v| v.is_finite());
    // the 100% line has to be in the box even when nothing reached it
    let ymax = pts
        .iter()
        .filter_map(|p| p.v)
        .fold(100.0_f64.max(cur.unwrap_or(0.0)), f64::max);
    let x = |t: i64| (t - t0) as f64 / (now - t0).max(1) as f64 * BOX_W;
    let y = |v: f64| BOX_H - 2.0 - v / ymax * (BOX_H - 4.0);
    let mut runs: Vec<Run> = Vec::new();
    let mut prev: Option<&crate::analytics_quota::Sample> = None;
    for p in &pts {
        let Some(v) = p.v else {
            // a gap closes the step at the reset the reading was taken under, never at the reading's own instant
            if let Some(prev) = prev {
                let at = prev
                    .reset
                    .filter(|reset| *reset != 0)
                    .map_or(p.t, |reset| prev.t.max(p.t.min(reset)));
                close(&mut runs, x(at));
            }
            prev = None;
            continue;
        };
        let brk = prev.is_some_and(|prev| {
            prev.reset
                .filter(|a| *a != 0)
                .zip(p.reset.filter(|b| *b != 0))
                .is_some_and(|(a, b)| (a - b).abs() > RESET_APART_MS && a <= p.t)
        });
        match (brk, prev) {
            (true, Some(prev)) => {
                let reset = prev.reset.expect("the break is a reset");
                close(&mut runs, x(reset));
                runs.push(Run {
                    x0: x(reset),
                    v,
                    from: None,
                    x1: None,
                });
            }
            (false, Some(prev)) => {
                close(&mut runs, x(p.t));
                runs.push(Run {
                    x0: x(p.t),
                    v,
                    from: prev.v,
                    x1: None,
                });
            }
            (false, None) => runs.push(Run {
                x0: x(p.t),
                v,
                from: None,
                x1: None,
            }),
            (true, None) => unreachable!("a break needs a previous reading"),
        }
        prev = Some(p);
    }
    // the live reading closes the line at "now" (a refreshed value steps there; the history itself is never altered)
    if let Some(prev) = prev {
        let prev_v = prev.v.expect("the last reading is a reading");
        match cur {
            Some(cur) if (cur - prev_v).abs() > LIVE_STEP => {
                close(&mut runs, BOX_W - 8.0);
                runs.push(Run {
                    x0: BOX_W - 8.0,
                    v: cur,
                    from: Some(prev_v),
                    x1: Some(BOX_W),
                });
            }
            cur => {
                let at = match cur {
                    Some(_) => now,
                    None => prev
                        .reset
                        .filter(|reset| *reset != 0 && *reset <= now)
                        .map_or(prev.t, |reset| prev.t.max(reset)),
                };
                close(&mut runs, x(at));
            }
        }
    }
    for run in &runs {
        let x1 = run.x1.unwrap_or(run.x0);
        if sev(Some(run.v)) == "na" {
            continue;
        }
        let yv = pt_text(y(run.v));
        let x0 = pt_text(run.x0);
        let x1 = pt_text(x1);
        let start = match run.from.filter(|v| v.is_finite()) {
            Some(from) => pt_text(y(from)),
            None => yv.clone(),
        };
        let line = format!("M{x0} {start}V{yv}H{x1}");
        match sev(Some(run.v)) {
            "calm" => out.calm_line.push_str(&line),
            "warn" => out.warn_line.push_str(&line),
            "crit" => out.crit_line.push_str(&line),
            _ => out.over_line.push_str(&line),
        }
        if run.x1.unwrap_or(run.x0) > run.x0 {
            let fill = format!("M{x0} {BOX_H_TEXT}V{yv}H{x1}V{BOX_H_TEXT}Z");
            match sev(Some(run.v)) {
                "calm" => out.calm_fill.push_str(&fill),
                "warn" => out.warn_fill.push_str(&fill),
                "crit" => out.crit_fill.push_str(&fill),
                _ => out.over_fill.push_str(&fill),
            }
        }
    }
    let level = pt(y(100.0));
    out.limit = dash_line(0.0, level, BOX_W, level, 2.0, 3.0);
    out.points = pts.iter().filter(|p| p.v.is_some()).count();
    out
}

/// One tick of the shared axis: where it sits (0..1) and its label.
#[derive(Clone, Debug, PartialEq)]
pub struct AxisTick {
    /// `(t - t0) / span`.
    pub pos: f64,
    /// The day's name at a local midnight, else the hour ("Sat", "3 PM").
    pub label: String,
}

/// The axis every quota row shares.
#[derive(Clone, Debug, PartialEq)]
pub struct QuotaAxis {
    /// The axis's left edge.
    pub t0: i64,
    /// Its ticks, oldest first.
    pub ticks: Vec<AxisTick>,
}

/// `quotaAxis`: the last seven days (or since the history starts, if that is shorter), with a tick at every bucket
/// boundary whose step keeps the labels at eight or fewer.
///
/// The axis is all or nothing: an instant the proven zone cannot date, or a word the proven style cannot write,
/// declines the whole axis instead of drawing a label the page would not have drawn.
pub fn quota_axis(
    hist_start: Option<i64>,
    now: i64,
    zone: &intl::Zone,
    style: intl::Style,
) -> Option<QuotaAxis> {
    let t0 = (now - 7 * D).max(hist_start.unwrap_or(now - D));
    let span = now - t0;
    if span <= 0 {
        // `quotaAxis`'s own answer when the history starts at or after the page's clock (an empty store: nothing has
        // been collected yet): the axis has no span to tick, and the block draws no ticks rather than refusing.
        return Some(QuotaAxis {
            t0,
            ticks: Vec::new(),
        });
    }
    let span_f = span as f64;
    let step = [H, 2 * H, 3 * H, 6 * H, 12 * H, D]
        .into_iter()
        .find(|step| span_f / *step as f64 <= 8.0)
        .unwrap_or(D);
    let cutoff = now as f64 - (step as f64 * 0.3).max(span_f * 0.16);
    let mut ticks = Vec::new();
    let mut t = next_bucket(zone, bucket_start(zone, t0, step)?, step)?;
    while (t as f64) < cutoff && ticks.len() < 20 {
        let label = if hour(zone, t) == Some(0) {
            wd_txt(zone, t)?
        } else {
            hour_txt(zone, style, t)?
        };
        ticks.push(AxisTick {
            pos: (t - t0) as f64 / span_f,
            label,
        });
        t = next_bucket(zone, t, step)?;
    }
    Some(QuotaAxis { t0, ticks })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analytics_quota::{Point, Sample};

    /// 2026-11-18T12:00:00Z, the instant every fixture below is measured from.
    const NOW: i64 = 1_795_003_200_000;

    fn utc() -> intl::Zone {
        intl::Zone::proven(NOW - 60 * D, NOW + 60 * D, &[[NOW - 60 * D, 0]]).expect("a UTC window")
    }

    fn style() -> intl::Style {
        intl::Style {
            sep: " ",
            joiner: ", ",
        }
    }

    fn iso(ms: i64) -> String {
        ecma::to_iso_string(ms).expect("a real instant")
    }

    /// One series under one key, as the answer writes it.
    fn series(key: &str, rows: &[(i64, Option<f64>, Option<i64>)]) -> Series {
        Series {
            key: key.to_owned(),
            points: rows
                .iter()
                .map(|(t, v, reset)| Point {
                    sampled_at: iso(*t),
                    status: if v.is_some() { "ok" } else { "unavailable" }.to_owned(),
                    used: *v,
                    reset_at: reset.map(iso).unwrap_or_default(),
                })
                .collect(),
        }
    }

    fn window(key: &str, used: Option<f64>) -> Window {
        Window {
            key: key.to_owned(),
            period: "week",
            used,
            scoped: false,
            kind: "rate_limit".to_owned(),
            unlimited: false,
            reset_at: None,
        }
    }

    fn digest(s: &str) -> String {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        hasher.update(s.as_bytes());
        hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// The claude fixture: readings every day, an unavailable sample in the middle (a gap), a reset change on the
    /// last sample, and a live reading 42.5 the history does not hold yet.
    fn claude() -> Vec<Series> {
        let reset_a = 1_795_078_800_000; // 2026-11-19T09:00:00Z (the oracle's `Date.UTC(2026, 10, 19, 9)`)
        let reset_b = 1_795_165_200_000; // 2026-11-20T09:00:00Z (the oracle's `Date.UTC(2026, 10, 20, 9)`)
        vec![
            series(
                "seven_day",
                &[
                    (NOW - 6 * D, Some(4.0), Some(reset_a)),
                    (NOW - 5 * D, Some(7.25), Some(reset_a)),
                    (NOW - 4 * D, Some(9.5), Some(reset_a)),
                    (NOW - 3 * D, None, None),
                    (NOW - 3 * D + 12 * H, Some(14.0), Some(reset_a)),
                    (NOW - 2 * D, Some(18.5), Some(reset_a)),
                    (NOW - 9 * H, Some(39.9), Some(reset_a)),
                    (NOW - 6 * H, Some(40.1), Some(reset_b)),
                ],
            ),
            series("five_hour", &[(NOW - D, Some(12.5), Some(reset_b))]),
        ]
    }

    /// Every string below is node's own answer from `analytics-quota.mjs` (`sparkRuns`/`quotaAxis`) for the same
    /// input, in the display zone UTC.
    #[test]
    fn the_sparkline_is_the_scripts_own() {
        let history = claude();
        let spark = spark_runs(
            "claude",
            Some(&window("seven_day", Some(42.5))),
            &history,
            NOW - 7 * D,
            NOW,
            (Some(NOW - 7 * D), Some(NOW)),
        );
        assert_eq!(
            spark.calm_line,
            "M85.7 21.2V21.2H171.4M171.4 21.2V20.6H257.1M257.1 20.6V20.1H342.9M385.7 19.2V19.2H428.6\
             M428.6 19.2V18.3H567.9M567.9 18.3V14H578.6M578.6 14V14H592M592 14V13.5H600"
        );
        assert_eq!(
            spark.calm_fill,
            "M85.7 24V21.2H171.4V24ZM171.4 24V20.6H257.1V24ZM257.1 24V20.1H342.9V24Z\
             M385.7 24V19.2H428.6V24ZM428.6 24V18.3H567.9V24ZM567.9 24V14H578.6V24Z\
             M578.6 24V14H592V24ZM592 24V13.5H600V24Z"
        );
        assert_eq!(spark.points, 7, "a gap is not a reading");
        assert_eq!(spark.na, "");
        // the 100% line is 1,396 characters of the script's own dashes; pin it by digest rather than paste it
        assert_eq!(spark.limit.len(), 1396);
        assert_eq!(
            digest(&spark.limit),
            "0b79f9b839faeb545433b2bd039f8ee0c420c69acb932454ad9162966993ee51"
        );
        assert!(
            spark.warn_line.is_empty() && spark.crit_line.is_empty() && spark.over_line.is_empty()
        );
    }

    #[test]
    fn an_antigravity_cli_weekly_row_without_t3_history_says_so() {
        let reset_a = 1_795_078_800_000;
        let only_app = vec![series(
            "gemini-weekly",
            &[(NOW - 2 * D, Some(5.0), Some(reset_a))],
        )];
        let missing = spark_runs(
            "antigravity",
            Some(&window("cli-gemini-weekly", Some(61.5))),
            &only_app,
            NOW - 7 * D,
            NOW,
            (Some(NOW - 7 * D), Some(NOW)),
        );
        assert_eq!(missing.na, NO_T3_HISTORY);
        assert_eq!(missing.points, 0);

        let with_cli = vec![
            series(
                "cli-gemini-weekly",
                &[
                    (NOW - 2 * D, Some(55.0), Some(reset_a)),
                    (NOW - D, Some(61.5), Some(reset_a)),
                ],
            ),
            only_app[0].clone(),
        ];
        let drawn = spark_runs(
            "antigravity",
            Some(&window("cli-gemini-weekly", Some(61.5))),
            &with_cli,
            NOW - 7 * D,
            NOW,
            (Some(NOW - 7 * D), Some(NOW)),
        );
        assert_eq!(drawn.calm_line, "M428.6 11V11H514.3M514.3 11V9.7H600");
        assert_eq!(
            drawn.calm_fill,
            "M428.6 24V11H514.3V24ZM514.3 24V9.7H600V24Z"
        );
        assert_eq!(drawn.points, 2);
        assert_eq!(drawn.na, "");
    }

    #[test]
    fn a_missing_window_or_history_says_which() {
        let history = claude();
        let no_window = spark_runs("claude", None, &history, NOW - 7 * D, NOW, (None, None));
        assert_eq!(no_window.na, "No usage window reported");
        let no_history = spark_runs(
            "claude",
            Some(&window("monthly", Some(3.0))),
            &history,
            NOW - 7 * D,
            NOW,
            (None, None),
        );
        assert_eq!(no_history.na, "No history yet");
        assert_eq!(no_history.points, 0);
    }

    #[test]
    fn the_axis_is_the_calendars() {
        let zone = utc();
        let plain = |axis: QuotaAxis| {
            axis.ticks
                .into_iter()
                .map(|t| (t.pos, t.label))
                .collect::<Vec<_>>()
        };
        // five days of history: a tick at every local midnight
        let five = quota_axis(Some(NOW - 5 * D), NOW, &zone, style()).expect("an axis");
        assert_eq!(five.t0, 1_794_571_200_000);
        assert_eq!(
            plain(five),
            vec![
                (0.1, "Sat".to_owned()),
                (0.3, "Sun".to_owned()),
                (0.5, "Mon".to_owned()),
                (0.7, "Tue".to_owned()),
            ]
        );
        // a week kept back: the whole seven days, still one tick a day
        let week = quota_axis(Some(NOW - 20 * D), NOW, &zone, style()).expect("an axis");
        assert_eq!(week.t0, 1_794_398_400_000);
        let week = plain(week);
        assert_eq!(week.len(), 6);
        assert_eq!(week[0], (0.071_428_571_428_571_42, "Thu".to_owned()));
        // no history at all: the last day, three-hour ticks, and the day's name at midnight
        let day = quota_axis(None, NOW, &zone, style()).expect("an axis");
        assert_eq!(day.t0, 1_794_916_800_000);
        assert_eq!(
            plain(day),
            vec![
                (0.125, "3 PM".to_owned()),
                (0.25, "6 PM".to_owned()),
                (0.375, "9 PM".to_owned()),
                (0.5, "Wed".to_owned()),
                (0.625, "3 AM".to_owned()),
                (0.75, "6 AM".to_owned()),
            ]
        );
    }

    #[test]
    fn a_history_that_starts_now_is_an_empty_axis_not_a_refusal() {
        // An empty store's history starts at the read's own instant, which the page's minute clock may already be
        // behind: the axis then has no span, and `quotaAxis` answers no ticks instead of refusing the block.
        let zone = intl::Zone::proven(NOW - 60 * D, NOW + 60 * D, &[[NOW - 60 * D, 0]])
            .expect("a UTC window");
        let axis = quota_axis(Some(NOW), NOW, &zone, style()).expect("an axis");
        assert_eq!(axis.t0, NOW);
        assert!(axis.ticks.is_empty());
        let ahead = quota_axis(Some(NOW + 5_000), NOW, &zone, style()).expect("an axis");
        assert_eq!(ahead.t0, NOW + 5_000);
        assert!(ahead.ticks.is_empty());
    }

    #[test]
    fn an_instant_the_zone_cannot_date_declines_the_axis() {
        // a window that ends before the axis it is asked for
        let short =
            intl::Zone::proven(NOW - 8 * D, NOW - 2 * D, &[[NOW - 8 * D, 0]]).expect("a window");
        assert_eq!(quota_axis(Some(NOW - 5 * D), NOW, &short, style()), None);
    }

    /// A sample list is what `history_of` returns; this pins one merge shape `spark_runs` depends on.
    #[test]
    fn a_duplicate_keeps_the_real_reading() {
        let reset_a = 1_795_078_800_000;
        let merged = series(
            "seven_day",
            &[(NOW - D, None, None), (NOW - D, Some(12.0), Some(reset_a))],
        );
        let history = history_of(&[merged], "seven_day");
        assert_eq!(
            history,
            vec![Sample {
                t: NOW - D,
                v: Some(12.0),
                reset: Some(reset_a),
            }]
        );
    }
}
