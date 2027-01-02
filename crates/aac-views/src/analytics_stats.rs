//! The Analytics usage blocks' rows and buckets: `analytics-usage.mjs`'s `sumRows`, `typeCosts`, `buckets`,
//! `missingIn` and `dateLabel` — the totals a block shows, the per-type cost split, the bucketed series the charts
//! draw from, and the range's own title.
//!
//! The rows here are the *validated* ones (`activityData`'s `hours`), so this module never re-reads a payload: it
//! takes the readings the page already checked and does the arithmetic on them. Two rules the blocks depend on and
//! a naive port loses:
//!
//! - A bucket is only ever cut on the display zone's calendar ([`crate::analytics_time`]), and it is keyed by that
//!   calendar, not by an instant: a clock change at a Monday's midnight cannot move a row into another week.
//! - A gap is not a zero. A bucket no computer was read for says so (`gap`), a cost that is not logged says so
//!   (`unk`/`punk`) and leaves the total `partial`, and a bucket whose computers were read carries usage, never a
//!   gap.

use crate::analytics_time;
use crate::analytics_view;

/// `TINY`: the smallest cost the page treats as a reading rather than noise.
pub const TINY: f64 = 1e-9;

/// `ownSeries`: the two providers with a series of their own (Claude Code and Codex).
pub fn own_series(provider: &str) -> bool {
    matches!(provider, "claude" | "codex")
}

/// One validated hourly row: an instant, the provider that served the usage, the four token counts and the logged
/// cost (`unk` when part of that cost was not logged).
#[derive(Clone, Debug, PartialEq)]
pub struct HourRow {
    /// `row.t`.
    pub t: i64,
    /// `row.p`.
    pub p: String,
    /// `in`.
    pub input: f64,
    /// `out`.
    pub output: f64,
    /// `cw`.
    pub cache_write: f64,
    /// `cr`.
    pub cache_read: f64,
    /// `row.cost`: the logged part, never negative.
    pub cost: f64,
    /// `row.unk`: some of this row's cost is not logged.
    pub unk: bool,
}

/// A validated model row, the part `typeCosts` reads: whether its split is at listed rates and whether it has
/// usage or logged cost at all.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelRow {
    /// `model.provider`.
    pub provider: String,
    /// `model.mode`: `"shares"` when the split is only token shares, not at the model's listed rates.
    pub mode: String,
    /// `model.total`.
    pub total: f64,
    /// `model.logged`.
    pub logged: f64,
    /// `model.unk`: some of its cost is not logged.
    pub unk: bool,
}

/// A blended rate per type, for one provider (`activityData`'s `blend`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Blend {
    /// The input token rate.
    pub input: f64,
    /// The output token rate.
    pub output: f64,
    /// The cache-write token rate.
    pub cache_write: f64,
    /// The cache-read token rate.
    pub cache_read: f64,
}

/// One computer the history store holds readings for.
#[derive(Clone, Debug, PartialEq)]
pub struct Computer {
    /// The oldest reading this computer holds, when it holds any.
    pub oldest: Option<f64>,
    /// The spans `[from, to)` it did not read, as the answer reports them.
    pub gaps: Vec<(f64, f64)>,
    pub(crate) tool_gaps: Vec<ToolGaps>,
    /// The computer's display name, the word a gap is said with.
    pub label: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ToolGaps {
    pub(crate) label: String,
    pub(crate) gaps: Vec<(f64, f64)>,
}

/// The history block's per-computer facts (`activityData`'s `history`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct History {
    /// One row per computer the store has readings from.
    pub computers: Vec<Computer>,
}

/// The validated activity a block reads: the hourly rows, the model rows, the history facts and whether any cost
/// is missing from the answer at all.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Activity {
    /// The validated hourly rows, in the answer's order.
    pub hours: Vec<HourRow>,
    /// The validated model rows.
    pub models: Vec<ModelRow>,
    /// The history facts, when the answer carries them.
    pub history: Option<History>,
    /// `A.costMissing`: the answer itself says a cost could not be read.
    pub cost_missing: bool,
    /// `A.blend`: each provider's blended token rates.
    pub blend: Vec<(String, Blend)>,
    pub(crate) gap_tools: Vec<String>,
}

impl Activity {
    fn blend_of(&self, provider: &str) -> Blend {
        self.blend
            .iter()
            .find(|(id, _)| id == provider)
            .map(|(_, blend)| *blend)
            .unwrap_or_default()
    }
}

/// The four token counts summed over a set of rows, plus the cost and the two per-provider maps.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Totals {
    /// Uncached input tokens.
    pub input: f64,
    /// Output tokens.
    pub output: f64,
    /// Cache-write tokens.
    pub cache_write: f64,
    /// Cache-read tokens.
    pub cache_read: f64,
    /// All four together.
    pub tok: f64,
    /// The logged cost.
    pub cost: f64,
    /// Cost per provider, in first-seen order.
    pub pc: Vec<(String, f64)>,
    /// Tokens per provider, in first-seen order.
    pub ptok: Vec<(String, f64)>,
    /// True when some row's cost is not logged.
    pub partial: bool,
}

/// `sumRows`: the totals over a set of hourly rows.
pub fn sum_rows(rows: &[HourRow]) -> Totals {
    let mut totals = Totals::default();
    for row in rows {
        totals.input += row.input;
        totals.output += row.output;
        totals.cache_write += row.cache_write;
        totals.cache_read += row.cache_read;
        totals.cost += row.cost;
        bump(&mut totals.pc, &row.p, row.cost);
        bump(
            &mut totals.ptok,
            &row.p,
            row.input + row.output + row.cache_write + row.cache_read,
        );
        if row.unk {
            totals.partial = true;
        }
    }
    totals.tok = totals.input + totals.output + totals.cache_write + totals.cache_read;
    totals
}

fn bump(map: &mut Vec<(String, f64)>, key: &str, value: f64) {
    match map.iter_mut().find(|(id, _)| id == key) {
        Some((_, current)) => *current += value,
        None => map.push((key.to_owned(), value)),
    }
}

/// The four types' costs (`typeCosts`'s `cost`), in `TYPES` order: input, output, cache write, cache read.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TypeCosts {
    /// The input tokens' share of the logged cost.
    pub input: f64,
    /// The output tokens' share.
    pub output: f64,
    /// The cache-write tokens' share.
    pub cache_write: f64,
    /// The cache-read tokens' share.
    pub cache_read: f64,
    /// True when every model of these providers splits at its listed rates and every cost is logged: the parts
    /// then add up to the logged total exactly.
    pub exact: bool,
}

/// `typeCosts`: per-type costs for a set of hourly rows, splitting each provider's logged cost by its token mix at
/// its models' blended rates, so the parts always add up to the logged total.
pub fn type_costs(activity: &Activity, rows: &[HourRow]) -> TypeCosts {
    let mut out = TypeCosts {
        exact: true,
        ..TypeCosts::default()
    };
    let mut present: Vec<&str> = Vec::new();
    for row in rows {
        if !present.contains(&row.p.as_str()) {
            present.push(&row.p);
        }
    }
    let mut inexact_split = false;
    for provider in &present {
        let mine: Vec<&HourRow> = rows.iter().filter(|row| row.p == *provider).collect();
        let logged: f64 = mine.iter().map(|row| row.cost).sum();
        let blend = activity.blend_of(provider);
        let weights = [
            mine.iter().map(|row| row.input).sum::<f64>() * blend.input,
            mine.iter().map(|row| row.output).sum::<f64>() * blend.output,
            mine.iter().map(|row| row.cache_write).sum::<f64>() * blend.cache_write,
            mine.iter().map(|row| row.cache_read).sum::<f64>() * blend.cache_read,
        ];
        let weight_total: f64 = weights.iter().sum();
        let k = if weight_total > 0.0 {
            logged / weight_total
        } else {
            0.0
        };
        if (k - 1.0).abs() > 1e-6 {
            inexact_split = true;
        }
        out.input += weights[0] * k;
        out.output += weights[1] * k;
        out.cache_write += weights[2] * k;
        out.cache_read += weights[3] * k;
    }
    let inexact_model = activity.models.iter().any(|model| {
        present.contains(&model.provider.as_str())
            && (model.mode == "shares" || model.unk)
            && (model.total > 0.0 || model.logged > 0.0)
    });
    out.exact = out.exact && !inexact_split && !inexact_model && !rows.iter().any(|row| row.unk);
    out
}

/// What a block covers: the plotted range and the page's provider filter (`R` and `state` in the script).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockRange {
    /// The first instant the block covers.
    pub a2: i64,
    /// The exclusive end of the covered range.
    pub b: i64,
    /// The exclusive end of the drawn range (the logs read so far).
    pub end: i64,
    /// The bucket size in ms.
    pub step: i64,
}

/// The provider filter: `None` is every provider ("all").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    /// Every provider.
    All,
    /// One provider's usage only.
    One(&'static str),
}

/// `provOK`: a picked provider narrows every block to the usage it served.
pub fn provider_ok(filter: Provider, provider: &str) -> bool {
    match filter {
        Provider::All => true,
        Provider::One(id) => id == provider,
    }
}

/// One bucket of the series: its own instants, the part of it inside the range, the sums, and the gap facts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bucket {
    /// The bucket's first instant on the calendar.
    pub t: i64,
    /// The next bucket's first instant.
    pub t1: i64,
    /// The part of the bucket inside the range: from.
    pub lo: i64,
    /// The part of the bucket inside the range: to.
    pub hi: i64,
    /// The middle of the covered part (an instant, for a label).
    pub mid: f64,
    /// Uncached input tokens in the bucket.
    pub input: f64,
    /// Output tokens.
    pub output: f64,
    /// Cache-write tokens.
    pub cache_write: f64,
    /// Cache-read tokens.
    pub cache_read: f64,
    /// The logged cost.
    pub cost: f64,
    /// Cost per provider, in first-seen order.
    pub pc: Vec<(String, f64)>,
    /// Tokens per provider, in first-seen order.
    pub ptok: Vec<(String, f64)>,
    /// Providers whose cost is partly not logged, in first-seen order.
    pub punk: Vec<String>,
    /// True when some cost in the bucket is not logged.
    pub unk: bool,
    /// True when a provider other than Claude and Codex served usage in it.
    pub others: bool,
    /// True when the bucket is cut by the range's ends.
    pub partial: bool,
    /// True when no computer was read for this bucket at all: a gap, never a zero.
    pub gap: bool,
    /// The computers that did not read it.
    pub missing: Vec<String>,
}

pub(crate) fn missing_in(
    history: Option<&History>,
    t: f64,
    t1: f64,
    tools: &[String],
) -> (bool, Vec<String>) {
    let Some(history) = history else {
        return (false, Vec::new());
    };
    let started: Vec<&Computer> = history
        .computers
        .iter()
        .filter(|computer| computer.oldest.is_some_and(|oldest| oldest < t1))
        .collect();
    let overlaps = |(from, to): &(f64, f64)| *from < t1 && *to > t;
    let mut missing = Vec::new();
    for computer in &started {
        if computer.gaps.iter().any(overlaps) {
            missing.push(computer.label.clone());
            continue;
        }
        missing.extend(
            computer
                .tool_gaps
                .iter()
                .filter(|tool| tool.gaps.iter().any(overlaps))
                .map(|tool| format!("{} ({})", computer.label, tool.label)),
        );
    }
    (unread_for(Some(history), t, t1, tools), missing)
}

pub(crate) fn unread_for(history: Option<&History>, t: f64, t1: f64, tools: &[String]) -> bool {
    let Some(history) = history else {
        return false;
    };
    let covers = |gaps: &[(f64, f64)]| gaps.iter().any(|(from, to)| *from <= t && *to >= t1);
    let mut started = history
        .computers
        .iter()
        .filter(|computer| computer.oldest.is_some_and(|oldest| oldest < t1))
        .peekable();
    started.peek().is_some()
        && started.all(|computer| {
            covers(computer.gaps.as_slice())
                || (!tools.is_empty()
                    && tools.iter().all(|label| {
                        computer
                            .tool_gaps
                            .iter()
                            .any(|tool| tool.label == *label && covers(tool.gaps.as_slice()))
                    }))
        })
}

/// `buckets`: the series a chart draws — one bucket per calendar step over `[a2, end)`, the rows cut into them, and
/// the gap facts. Multi-week steps are enumerated and keyed by civil week number, so a row's week cannot move when
/// a clock change at a Monday's midnight moves the resolved instant.
///
/// `None` when the zone facts do not cover the range: the page's own chart answers instead of a guessed calendar.
pub fn buckets(
    zone: &aac_num::intl::Zone,
    activity: &Activity,
    range: BlockRange,
    filter: Provider,
) -> Option<Vec<Bucket>> {
    let mut list: Vec<Bucket> = Vec::new();
    let mut keys: Vec<i64> = Vec::new();
    if range.end <= range.a2 {
        return Some(list);
    }
    let weeks = if range.step >= analytics_time::WEEK {
        Some(((range.step + analytics_time::WEEK / 2) / analytics_time::WEEK).max(1))
    } else {
        None
    };
    if let Some(w) = weeks {
        let first = analytics_time::bucket_week(zone, range.a2, w)?;
        let count = analytics_time::week_bucket_count(zone, range.a2, range.end, w)?.min(800);
        for i in 0..count {
            #[allow(clippy::cast_possible_wrap)]
            let week = first + (i as i64) * w;
            let t = analytics_time::week_monday(zone, week)?;
            let t1 = analytics_time::week_monday(zone, week + w)?;
            let lo = t.max(range.a2);
            let hi = t1.min(range.end);
            let (gap, missing) = missing_in(
                activity.history.as_ref(),
                as_f64(lo),
                as_f64(hi),
                &activity.gap_tools,
            );
            list.push(Bucket {
                t,
                t1,
                lo,
                hi,
                mid: as_f64(lo + hi) / 2.0,
                partial: t < range.a2 || t1 > range.end,
                gap,
                missing,
                ..Bucket::default()
            });
            keys.push(week);
        }
    } else {
        let mut t = analytics_time::bucket_start(zone, range.a2, range.step)?;
        for _ in 0..800 {
            if t >= range.end {
                break;
            }
            let t1 = analytics_time::next_bucket(zone, t, range.step)?;
            let lo = t.max(range.a2);
            let hi = t1.min(range.end);
            let (gap, missing) = missing_in(
                activity.history.as_ref(),
                as_f64(lo),
                as_f64(hi),
                &activity.gap_tools,
            );
            list.push(Bucket {
                t,
                t1,
                lo,
                hi,
                mid: as_f64(lo + hi) / 2.0,
                partial: t < range.a2 || t1 > range.end,
                gap,
                missing,
                ..Bucket::default()
            });
            keys.push(t);
            t = t1;
        }
    }
    for row in activity.hours.iter().filter(|row| {
        provider_ok(filter, &row.p)
            && as_f64(row.t) + as_f64(analytics_time::H) > as_f64(range.a2)
            && as_f64(row.t) < as_f64(range.b)
    }) {
        let key = match weeks {
            Some(w) => analytics_time::bucket_week(zone, row.t, w)?,
            None => analytics_time::bucket_start(zone, row.t, range.step)?,
        };
        let Some(index) = keys.iter().position(|candidate| *candidate == key) else {
            continue;
        };
        let bucket = &mut list[index];
        bucket.gap = false;
        bucket.input += row.input;
        bucket.output += row.output;
        bucket.cache_write += row.cache_write;
        bucket.cache_read += row.cache_read;
        bucket.cost += row.cost;
        bump(&mut bucket.pc, &row.p, row.cost);
        bump(
            &mut bucket.ptok,
            &row.p,
            row.input + row.output + row.cache_write + row.cache_read,
        );
        if row.unk {
            bucket.unk = true;
            if !bucket.punk.contains(&row.p) {
                bucket.punk.push(row.p.clone());
            }
        }
        if !own_series(&row.p) {
            bucket.others = true;
        }
    }
    Some(list)
}

#[allow(clippy::cast_precision_loss)]
pub(crate) fn as_f64(ms: i64) -> f64 {
    ms as f64
}

fn short_clock(zone: &aac_num::intl::Zone, style: aac_num::intl::Style, at: i64) -> Option<String> {
    let part = analytics_time::parts(zone, at)?;
    if part.minute != 0 {
        analytics_view::clock_txt(zone, style, at)
    } else {
        analytics_view::hour_txt(zone, style, at)
    }
}

/// `dateLabel`: a block's own title — one day says its date and the hours it covers ("Nov 5, 4 AM to 9 AM"), a
/// longer range says its two dates ("Nov 1 to Nov 5"), with the year whenever the range needs one.
pub fn date_label(
    zone: &aac_num::intl::Zone,
    style: aac_num::intl::Style,
    a2: i64,
    b: i64,
    now: i64,
) -> Option<String> {
    let a = a2;
    let end = a2.max(b - 1);
    if analytics_time::same_day(zone, a, end)? {
        let with_year = analytics_view::needs_year(zone, a, a, now)?;
        let day = if with_year {
            analytics_view::mdy_txt(zone, a)?
        } else {
            analytics_view::md_txt(zone, a)?
        };
        return Some(format!(
            "{day}, {} to {}",
            short_clock(zone, style, a)?,
            short_clock(zone, style, b)?
        ));
    }
    analytics_view::day_pair(zone, a, end, now)
}

#[cfg(test)]
mod tests {
    use aac_num::intl;

    use super::*;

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

    fn hour(t: i64, p: &str, input: f64, output: f64, cw: f64, cr: f64, cost: f64) -> HourRow {
        HourRow {
            t,
            p: p.to_owned(),
            input,
            output,
            cache_write: cw,
            cache_read: cr,
            cost,
            unk: false,
        }
    }

    fn activity() -> Activity {
        let mut second = hour(1_762_059_600_000, "claude", 5.0, 6.0, 7.0, 8.0, 0.125);
        second.unk = true;
        Activity {
            hours: vec![
                hour(1_762_056_000_000, "claude", 100.0, 10.0, 20.0, 30.0, 0.5),
                second,
                hour(1_762_063_200_000, "codex", 1.0, 2.0, 3.0, 4.0, 0.25),
                hour(1_762_066_800_000, "muse", 9.0, 9.0, 9.0, 9.0, 0.0),
            ],
            models: vec![
                ModelRow {
                    provider: "claude".into(),
                    mode: "rates".into(),
                    total: 136.0,
                    logged: 0.5,
                    unk: false,
                },
                ModelRow {
                    provider: "codex".into(),
                    mode: "rates".into(),
                    total: 10.0,
                    logged: 0.25,
                    unk: false,
                },
            ],
            history: Some(History {
                computers: vec![
                    Computer {
                        oldest: Some(1_761_955_200_000.0),
                        gaps: vec![(1_762_063_200_000.0, 1_762_070_400_000.0)],
                        tool_gaps: Vec::new(),
                        label: "Nas1".into(),
                    },
                    Computer {
                        oldest: Some(1_762_056_000_000.0),
                        gaps: Vec::new(),
                        tool_gaps: Vec::new(),
                        label: "this Mac".into(),
                    },
                ],
            }),
            cost_missing: false,
            blend: vec![
                (
                    "claude".into(),
                    Blend {
                        input: 0.000_003,
                        output: 0.000_015,
                        cache_write: 0.000_003_75,
                        cache_read: 0.000_000_3,
                    },
                ),
                (
                    "codex".into(),
                    Blend {
                        input: 0.000_002_5,
                        output: 0.000_01,
                        cache_write: 0.0,
                        cache_read: 0.000_000_25,
                    },
                ),
                ("muse".into(), Blend::default()),
            ],
            gap_tools: Vec::new(),
        }
    }

    #[test]
    fn the_totals_and_the_type_split_are_the_scripts_own() {
        let activity = activity();
        let totals = sum_rows(&activity.hours);
        assert_eq!(totals.input, 115.0);
        assert_eq!(totals.output, 27.0);
        assert_eq!(totals.cache_write, 39.0);
        assert_eq!(totals.cache_read, 51.0);
        assert_eq!(totals.tok, 232.0);
        assert_eq!(totals.cost, 0.875);
        assert_eq!(
            totals.pc,
            vec![
                ("claude".to_owned(), 0.625),
                ("codex".to_owned(), 0.25),
                ("muse".to_owned(), 0.0)
            ]
        );
        assert_eq!(
            totals.ptok,
            vec![
                ("claude".to_owned(), 186.0),
                ("codex".to_owned(), 10.0),
                ("muse".to_owned(), 36.0)
            ]
        );
        assert!(totals.partial);
        let codex = sum_rows(&activity.hours[2..3]);
        assert_eq!(codex.tok, 10.0);
        assert_eq!(codex.cost, 0.25);
        assert!(!codex.partial);
        let split = type_costs(&activity, &activity.hours);
        assert_eq!(split.input, 0.321_473_300_286_333_03);
        assert_eq!(split.output, 0.437_434_571_241_461_46);
        assert_eq!(split.cache_write, 0.094_782_071_444_619_2);
        assert_eq!(split.cache_read, 0.021_310_057_027_586_433);
        assert!(!split.exact);
        let claude = type_costs(&activity, &activity.hours[..2]);
        assert_eq!(claude.input, 0.294_877_555_605_481_96);
        assert_eq!(claude.output, 0.224_668_613_794_652_92);
        assert_eq!(claude.cache_write, 0.094_782_071_444_619_2);
        assert_eq!(claude.cache_read, 0.010_671_759_155_246_012);
    }

    #[test]
    fn the_hourly_buckets_are_the_scripts_own() {
        let zone = new_york();
        let activity = activity();
        let range = BlockRange {
            a2: 1_762_056_000_000,
            b: 1_762_070_400_000,
            end: 1_762_070_400_000,
            step: analytics_time::H,
        };
        let hourly =
            buckets(&zone, &activity, range, Provider::All).expect("the zone covers the range");
        assert_eq!(hourly.len(), 4);
        assert_eq!(
            hourly.iter().map(|b| (b.t, b.t1)).collect::<Vec<_>>(),
            vec![
                (1_762_056_000_000, 1_762_059_600_000),
                (1_762_059_600_000, 1_762_063_200_000),
                (1_762_063_200_000, 1_762_066_800_000),
                (1_762_066_800_000, 1_762_070_400_000)
            ]
        );
        assert!(hourly.iter().all(|b| !b.partial && !b.gap));
        assert_eq!(hourly[0].cost, 0.5);
        assert_eq!(hourly[0].input, 100.0);
        assert_eq!(hourly[0].pc, vec![("claude".to_owned(), 0.5)]);
        assert_eq!(hourly[0].ptok, vec![("claude".to_owned(), 160.0)]);
        assert!(hourly[1].unk);
        assert_eq!(hourly[1].punk, vec!["claude".to_owned()]);
        let codex = buckets(&zone, &activity, range, Provider::One("codex"))
            .expect("the zone covers the range");
        assert_eq!(
            codex.iter().map(|b| b.cost).collect::<Vec<_>>(),
            vec![0.0, 0.0, 0.25, 0.0]
        );
        assert_eq!(codex[2].input, 1.0);
    }

    #[test]
    fn day_and_week_buckets_land_on_the_calendar() {
        let zone = new_york();
        let activity = activity();
        let days = buckets(
            &zone,
            &activity,
            BlockRange {
                a2: 1_761_955_200_000,
                b: 1_762_156_800_000,
                end: 1_762_156_800_000,
                step: analytics_time::D,
            },
            Provider::All,
        )
        .expect("the zone covers the range");
        assert_eq!(
            (days[0].t, days[0].t1),
            (1_761_883_200_000, 1_761_969_600_000)
        );
        assert!(days[0].partial);
        assert_eq!(
            (days[0].lo, days[0].hi),
            (1_761_955_200_000, 1_761_969_600_000)
        );
        assert_eq!(
            (days[2].t, days[2].t1),
            (1_762_056_000_000, 1_762_146_000_000)
        );
        assert_eq!(days[2].cost, 0.875);
        assert_eq!(days[2].input, 115.0);
        assert_eq!(days[2].missing, vec!["Nas1".to_owned()]);
        let weeks = buckets(
            &zone,
            &activity,
            BlockRange {
                a2: 1_761_955_200_000,
                b: 1_762_646_400_000,
                end: 1_762_646_400_000,
                step: analytics_time::WEEK,
            },
            Provider::All,
        )
        .expect("the zone covers the range");
        assert_eq!(weeks.len(), 2);
        assert_eq!(
            (weeks[0].t, weeks[0].t1),
            (1_761_537_600_000, 1_762_146_000_000)
        );
        assert_eq!(
            (weeks[0].lo, weeks[0].hi),
            (1_761_955_200_000, 1_762_146_000_000)
        );
        assert!(weeks.iter().all(|b| b.partial && !b.gap));
        assert_eq!(
            (weeks[1].t, weeks[1].t1),
            (1_762_146_000_000, 1_762_750_800_000)
        );
        assert_eq!(weeks[1].hi, 1_762_646_400_000);
    }

    #[test]
    fn a_range_says_its_day_and_its_hours() {
        let zone = new_york();
        let style = style();
        assert_eq!(
            date_label(
                &zone,
                style,
                1_762_056_000_000,
                1_762_056_000_000 + 5 * analytics_time::H,
                1_762_056_000_000
            )
            .as_deref(),
            Some("Nov 2, 12 AM to 4 AM")
        );
        assert_eq!(
            date_label(
                &zone,
                style,
                1_762_056_000_000,
                1_762_358_400_000,
                1_762_358_400_000
            )
            .as_deref(),
            Some("Nov 2 to Nov 5")
        );
        assert_eq!(
            date_label(
                &zone,
                style,
                1_762_335_000_000,
                1_793_572_800_000,
                1_793_572_800_000
            )
            .as_deref(),
            Some("Nov 5, 2025 to Nov 1, 2026")
        );
    }

    #[test]
    fn usage_clears_a_gap_the_history_reports() {
        let zone = new_york();
        let mut activity = activity();
        activity.history = Some(History {
            computers: vec![
                Computer {
                    oldest: Some(1_762_056_000_000.0),
                    gaps: vec![(1_762_063_200_000.0, 1_762_070_400_000.0)],
                    tool_gaps: Vec::new(),
                    label: "Nas1".into(),
                },
                Computer {
                    oldest: Some(1_762_070_400_000.0),
                    gaps: Vec::new(),
                    tool_gaps: Vec::new(),
                    label: "this Mac".into(),
                },
            ],
        });
        let range = BlockRange {
            a2: 1_762_056_000_000,
            b: 1_762_070_400_000,
            end: 1_762_070_400_000,
            step: analytics_time::H,
        };
        let hourly =
            buckets(&zone, &activity, range, Provider::All).expect("the zone covers the range");
        assert_eq!(hourly[2].missing, vec!["Nas1".to_owned()]);
        assert!(!hourly[2].gap);
        let empty = buckets(&zone, &activity, range, Provider::One("mistral"))
            .expect("the zone covers the range");
        assert!(empty.iter().all(|b| b.cost == 0.0));
        let mut silent = activity.clone();
        silent.hours.clear();
        let gaps =
            buckets(&zone, &silent, range, Provider::All).expect("the zone covers the range");
        assert!(gaps[2].gap);
        assert_eq!(gaps[2].missing, vec!["Nas1".to_owned()]);
    }

    #[test]
    fn a_selected_tool_unread_on_every_computer_is_a_gap_only_for_its_whole_bucket() {
        let zone = new_york();
        let one = analytics_time::H;
        let t = 1_762_063_200_000;
        let tool_gap = |to: i64| Computer {
            oldest: Some(1_761_955_200_000.0),
            gaps: Vec::new(),
            tool_gaps: vec![ToolGaps {
                label: "Codex".into(),
                gaps: vec![(as_f64(t), as_f64(to))],
            }],
            label: "probe".into(),
        };
        let mut codex = activity();
        codex.hours.clear();
        codex.history = Some(History {
            computers: vec![tool_gap(t + one)],
        });
        codex.gap_tools = vec!["Codex".to_owned()];
        let range = BlockRange {
            a2: 1_762_056_000_000,
            b: 1_762_070_400_000,
            end: 1_762_070_400_000,
            step: one,
        };
        let hourly =
            buckets(&zone, &codex, range, Provider::All).expect("the zone covers the range");
        assert_eq!(
            hourly.iter().map(|b| b.gap).collect::<Vec<_>>(),
            vec![false, false, true, false]
        );
        assert_eq!(hourly[2].missing, vec!["probe (Codex)".to_owned()]);
        assert!(hourly[3].missing.is_empty());
        let mut every = codex.clone();
        every.gap_tools.clear();
        let every =
            buckets(&zone, &every, range, Provider::All).expect("the zone covers the range");
        assert!(every.iter().all(|b| !b.gap));
        assert_eq!(every[2].missing, vec!["probe (Codex)".to_owned()]);
        let mut read = codex.clone();
        read.hours.push(hour(t, "codex", 1.0, 2.0, 3.0, 4.0, 0.25));
        let read = buckets(&zone, &read, range, Provider::All).expect("the zone covers the range");
        assert!(!read[2].gap);
        assert_eq!(read[2].cost, 0.25);
        let mut logged_zero = codex.clone();
        logged_zero
            .hours
            .push(hour(t, "codex", 0.0, 0.0, 0.0, 0.0, 0.0));
        let zero = buckets(&zone, &logged_zero, range, Provider::All).expect("zone");
        assert!(!zero[2].gap);
        assert_eq!(zero[2].cost, 0.0);
        assert_eq!(zero[2].missing, vec!["probe (Codex)".to_owned()]);
        let mut half = codex.clone();
        half.history = Some(History {
            computers: vec![tool_gap(t + one / 2)],
        });
        let half = buckets(&zone, &half, range, Provider::All).expect("the zone covers the range");
        assert!(!half[2].gap);
        assert_eq!(half[2].missing, vec!["probe (Codex)".to_owned()]);
        let days = buckets(
            &zone,
            &codex,
            BlockRange {
                step: analytics_time::D,
                ..range
            },
            Provider::All,
        )
        .expect("the zone covers the range");
        assert!(days.iter().all(|b| !b.gap));
        assert_eq!(days[0].missing, vec!["probe (Codex)".to_owned()]);
    }

    #[test]
    fn outside_the_zone_there_is_no_bucket() {
        let zone = new_york();
        let activity = activity();
        assert_eq!(
            buckets(
                &zone,
                &activity,
                BlockRange {
                    a2: 0,
                    b: 1_762_070_400_000,
                    end: 1_762_070_400_000,
                    step: analytics_time::H
                },
                Provider::All
            ),
            None
        );
        assert_eq!(date_label(&zone, style(), 0, 1000, 1000), None);
    }

    #[test]
    fn a_fully_unread_computer_is_named_once_and_a_partly_unread_one_by_tool() {
        let hour = 3_600_000.0;
        let t = 1_762_063_200_000.0;
        let gap = (t, t + 2.0 * hour);
        let tool = |label: &str, gaps: Vec<(f64, f64)>| ToolGaps {
            label: label.into(),
            gaps,
        };
        let history = History {
            computers: vec![
                Computer {
                    oldest: Some(t - 48.0 * hour),
                    gaps: vec![gap],
                    tool_gaps: vec![tool("Codex", vec![gap]), tool("Claude Code", vec![gap])],
                    label: "probe-nas".into(),
                },
                Computer {
                    oldest: Some(t - 48.0 * hour),
                    gaps: Vec::new(),
                    tool_gaps: vec![tool("Codex", vec![gap])],
                    label: "probe-mac".into(),
                },
                Computer {
                    oldest: Some(t - 48.0 * hour),
                    gaps: Vec::new(),
                    tool_gaps: Vec::new(),
                    label: "probe-win".into(),
                },
            ],
        };
        let (whole, missing) = missing_in(Some(&history), t, t + hour, &[]);
        assert!(!whole);
        assert_eq!(missing, vec!["probe-nas", "probe-mac (Codex)"]);
    }

    #[test]
    fn a_selected_tool_is_unread_only_when_every_started_computer_missed_all_of_its_hour() {
        let hour = 3_600_000.0;
        let t = 1_762_063_200_000.0;
        let tool = |label: &str, gaps: Vec<(f64, f64)>| ToolGaps {
            label: label.into(),
            gaps,
        };
        let computer = |gaps: Vec<(f64, f64)>, tool_gaps: Vec<ToolGaps>| Computer {
            oldest: Some(t - 48.0 * hour),
            gaps,
            tool_gaps,
            label: "probe".into(),
        };
        let codex = vec!["Codex".to_owned()];
        let solo = History {
            computers: vec![computer(
                Vec::new(),
                vec![tool("Codex", vec![(t, t + hour)])],
            )],
        };
        assert!(unread_for(Some(&solo), t, t + hour, &codex));
        assert!(!unread_for(Some(&solo), t, t + hour, &[]));
        assert!(!unread_for(
            Some(&solo),
            t,
            t + hour,
            &["Claude Code".to_owned()]
        ));
        assert!(!unread_for(Some(&solo), t, t + 2.0 * hour, &codex));
        let both = vec!["Codex".to_owned(), "Codex app".to_owned()];
        assert!(!unread_for(Some(&solo), t, t + hour, &both));
        let pair = History {
            computers: vec![
                computer(Vec::new(), vec![tool("Codex", vec![(t, t + hour)])]),
                computer(Vec::new(), Vec::new()),
            ],
        };
        assert!(!unread_for(Some(&pair), t, t + hour, &codex));
        let away = History {
            computers: vec![
                computer(Vec::new(), vec![tool("Codex", vec![(t, t + hour)])]),
                computer(vec![(t - hour, t + hour)], Vec::new()),
            ],
        };
        assert!(unread_for(Some(&away), t, t + hour, &codex));
        assert!(!unread_for(None, t, t + hour, &codex));
    }
}
