//! The trend chart's geometry and its eleven path strings: `analytics-usage.mjs`'s `trendView` geometry
//! (`geo: { x0, x1, lv, cost, brk, flat }`, sampled at `TREND_SAMPLES`) and `trendPaths`, in plot-local pixels.
//!
//! What the chart draws and why the port keeps it exactly:
//!
//! - **A gap is not a zero.** A bucket no computer was read for is left out of the curve's nodes and the curve
//!   breaks at it: samples over its band are `None`, and a band too narrow to hold one breaks the pen between
//!   the samples that straddle it. The line never implies usage it did not see. Its band is reported separately
//!   (`gaps`). A bucket whose cost is not logged has no cost sample at all (`None`), and the cost path lifts its
//!   pen there instead of drawing a `$0` point. A readable run too narrow to hold two samples draws flat across
//!   its bucket (`flat`), so a gap never erases a real reading.
//! - **The curve never overshoots.** Every level is a monotone (Fritsch-Carlson) sample through the bucket nodes
//!   ([`MonoFn`]), so a spike stays a spike and a resets-free stretch does not ring.
//! - **The two axes share one division count.** The token axis and the dollar axis are chosen together, by the
//!   division count whose pair wastes the least headroom, so their gridlines line up.
//!
//! The path strings are what the renderer keeps morphing between ranges, so a coordinate is rounded to a tenth by
//! `Math.round` and written by `String(x)` — [`TrendPaths`] is byte-identical to the script's.

use crate::analytics_charts::{MonoFn, Scale, band_d, cost_scale, line_d, nice_scale, point};
use crate::analytics_stats::{BlockRange, Bucket, TINY};

/// The trend plot's padding, px (`TREND_PAD`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pad {
    /// Left, where the token axis' labels sit.
    pub l: f64,
    /// Right, where the dollar axis' labels sit.
    pub r: f64,
    /// Top.
    pub t: f64,
    /// Bottom, where the x axis' labels sit.
    pub b: f64,
}

/// `TREND_PAD`: the trend plot's padding.
pub const TREND_PAD: Pad = Pad {
    l: 62.0,
    r: 70.0,
    t: 30.0,
    b: 34.0,
};

/// `DEFAULT_SIZES.trend.w`: the width the page reports before the layout has one.
pub const DEFAULT_WIDTH: f64 = 1320.0;

/// `DEFAULT_SIZES.trend.h`.
pub const DEFAULT_HEIGHT: f64 = 380.0;

/// `TREND_SAMPLES`: how many samples a path carries, whatever the range's length.
pub const SAMPLES: usize = 360;

/// What the trend chart is drawn from: the buckets, the range they were cut over, and the two page switches that
/// change the levels (`cache` adds the cache-read level; a range with no logged cost shows no dollar series).
#[derive(Clone, Copy, Debug)]
pub struct TrendInput<'a> {
    /// The buckets, from [`crate::analytics_stats::buckets`].
    pub buckets: &'a [Bucket],
    /// The range the buckets were cut over.
    pub range: BlockRange,
    /// `state.cache`: draw the cache-read level.
    pub cache: bool,
    /// `!A.costMissing`: the answer's costs are readable at all.
    pub cost_ok: bool,
    /// The box the chart was given, when the layout reported one.
    pub size: Option<(f64, f64)>,
}

/// A readable run too narrow for two samples: the page draws it flat across its own bucket, so a gap never
/// erases a real reading (a lone sample would be invisible under the line's butt cap).
#[derive(Clone, Debug, PartialEq)]
pub struct FlatRun {
    /// The run's left edge (the first bucket's `lo`), rounded like a coordinate.
    pub x0: f64,
    /// The run's right edge (the last bucket's `hi`), rounded like a coordinate.
    pub x1: f64,
    /// The five level y values: the baseline, then in, in+out, +cache write, +cache read.
    pub lv: [f64; 5],
    /// The cost y, or `None` where the bucket's cost is not logged.
    pub cost: Option<f64>,
}

/// The plot's geometry: its box, its plot area, the two x ends and the five levels' samples, and the cost series
/// (`None` where the cost in that column is not logged — a lift of the pen, never a zero).
#[derive(Clone, Debug, PartialEq)]
pub struct Geo {
    /// The x of the first drawn node.
    pub x0: f64,
    /// The x of the last drawn node.
    pub x1: f64,
    /// Five levels, each [`SAMPLES`] deep: the baseline, then in, in+out, +cache write, +cache read.
    /// `None` over a time no computer read: the line and the band stop at the band, never cross it.
    pub lv: Vec<[Option<f64>; SAMPLES]>,
    /// The cost series, one sample per column; `None` where the cost is not logged.
    pub cost: [Option<f64>; SAMPLES],
    /// A gap band narrower than the sample spacing holds no sample; its break lifts the pen between the two
    /// samples that straddle it, so the line never crosses the band and no measured sample is dropped.
    pub brk: [bool; SAMPLES],
    /// The readable runs drawn flat because they hold fewer than two samples.
    pub flat: Vec<FlatRun>,
}

/// A trend plot: the box, the plot area, the geometry, and whether anything was logged at all.
#[derive(Clone, Debug, PartialEq)]
pub struct TrendPlot {
    /// The box's width.
    pub w: f64,
    /// The box's height.
    pub h: f64,
    /// The plot's width (the box less the padding).
    pub pw: f64,
    /// The plot's height.
    pub ph: f64,
    /// The geometry.
    pub geo: Geo,
    /// `empty`: no bucket, or no token and no cost in any of them.
    pub empty: bool,
    /// The token axis both tick columns share (`ts`).
    pub token: Scale,
    /// The dollar axis (`cs`).
    pub cost_scale: Scale,
}

/// One bucket's count for level `j` (`TYPES`' order: in, out, cache write, cache read).
fn count(bucket: &Bucket, j: usize) -> f64 {
    match j {
        0 => bucket.input,
        1 => bucket.output,
        2 => bucket.cache_write,
        _ => bucket.cache_read,
    }
}

/// `trendView`'s geometry: the plot box, the two axes it settled on, and the sampled levels and cost.
pub fn trend_geometry(input: &TrendInput) -> TrendPlot {
    let (wanted_w, wanted_h) = input.size.unwrap_or((DEFAULT_WIDTH, DEFAULT_HEIGHT));
    let w = wanted_w.max(200.0);
    let h = wanted_h.max(160.0);
    let pad = TREND_PAD;
    let pw = (w - pad.l - pad.r).max(40.0);
    let ph = (h - pad.t - pad.b).max(40.0);
    let buckets = input.buckets;
    let range = input.range;
    let span = (range.b - range.a2) as f64;
    let x_of = |t: i64| -> f64 {
        if range.b == range.a2 {
            0.0
        } else {
            #[allow(clippy::cast_precision_loss)]
            {
                (t - range.a2) as f64 / span * pw
            }
        }
    };
    // the levels a cache-read-off chart does not draw
    let levels: Vec<usize> = (0..4).filter(|j| *j != 3 || input.cache).collect();
    let max_tok = buckets
        .iter()
        .map(|bucket| levels.iter().map(|j| count(bucket, *j)).sum::<f64>())
        .fold(0.0_f64, f64::max);
    let max_cost = if input.cost_ok {
        buckets
            .iter()
            .map(|bucket| bucket.cost)
            .fold(0.0_f64, f64::max)
    } else {
        0.0
    };
    // the division count whose two axes waste the least headroom, so their gridlines line up
    // a short plot gets two coarser divisions; a tall one may use six
    let k_values: &[f64] = if h < 300.0 {
        &[3.0, 4.0]
    } else {
        &[4.0, 5.0, 6.0]
    };
    let mut token_scale = nice_scale(max_tok * 1.04, k_values[0]);
    let mut cost_scale_used = cost_scale(max_cost * 1.04, k_values[0]);
    let mut best = f64::INFINITY;
    for &k in k_values {
        let a = nice_scale(max_tok * 1.04, k);
        let c = cost_scale(max_cost * 1.04, k);
        let waste = (if max_tok > 0.0 { a.top / max_tok } else { 1.0 }).max(if max_cost > 0.0 {
            c.top / max_cost
        } else {
            1.0
        });
        if waste < best - 1e-9 {
            best = waste;
            token_scale = a;
            cost_scale_used = c;
        }
    }
    let y = |value: f64| ph - value / token_scale.top * ph;
    let yc = |value: f64| ph - value / cost_scale_used.top * ph;
    let coord = |value: f64| aac_num::ecma::math_round(value * 10.0) / 10.0;
    // a bucket no computer was read for is a gap: the curve breaks at it and a band marks it, never a zero.
    // Bands coalesce only across unread buckets that meet in time: a band never swallows a readable bucket
    let mut gap_times: Vec<(i64, i64)> = Vec::new();
    for bucket in buckets.iter().filter(|bucket| bucket.gap) {
        match gap_times.last_mut() {
            Some(last) if last.1 == bucket.lo => last.1 = bucket.hi,
            _ => gap_times.push((bucket.lo, bucket.hi)),
        }
    }
    let gaps: Vec<(f64, f64)> = gap_times
        .iter()
        .map(|&(from, to)| (coord(x_of(from)), coord(x_of(to))))
        .collect();
    let drawn: Vec<&Bucket> = buckets.iter().filter(|bucket| !bucket.gap).collect();
    let mut xs: Vec<f64> = drawn
        .iter()
        .map(|bucket| x_of(bucket.mid.round() as i64))
        .collect();
    let mut nodes: Vec<&Bucket> = drawn.clone();
    if drawn.len() == 1 {
        nodes = vec![drawn[0], drawn[0]];
        xs = vec![x_of(drawn[0].lo), x_of(drawn[0].hi)];
    }
    let x0 = xs.first().copied().unwrap_or(0.0);
    let x1 = xs.last().copied().unwrap_or(pw);
    let mut samplers: Vec<Option<MonoFn>> = Vec::with_capacity(4);
    for j in 0..4 {
        let ys: Vec<f64> = nodes.iter().map(|bucket| count(bucket, j)).collect();
        samplers.push(MonoFn::new(&xs, &ys));
    }
    let cost_sampler = MonoFn::new(
        &xs,
        &nodes.iter().map(|bucket| bucket.cost).collect::<Vec<_>>(),
    );
    let sample = |sampler: &Option<MonoFn>, at: f64| -> f64 {
        sampler.as_ref().map_or(0.0, |curve| curve.at(at))
    };
    #[allow(clippy::cast_precision_loss)]
    let sxs: Vec<f64> = (0..SAMPLES)
        .map(|i| x0 + (x1 - x0) * i as f64 / (SAMPLES - 1) as f64)
        .collect();
    // a sample over a band is null in every series, the way unknown cost is, so the line and the band stop
    // at its edges and never cross it
    let mut gap_hit = [false; SAMPLES];
    let mut band_hit = vec![false; gaps.len()];
    for (j, &(gx0, gx1)) in gaps.iter().enumerate() {
        for (i, at) in sxs.iter().enumerate() {
            if *at >= gx0 - 0.01 && *at <= gx1 + 0.01 {
                gap_hit[i] = true;
                band_hit[j] = true;
            }
        }
    }
    // readable runs: maximal spans of consecutive read buckets. A run narrower than the sample spacing keeps
    // one sample or none; it draws flat across its own bucket (the single-bucket convention) so a gap never
    // erases it — a lone sample is invisible under the butt-cap token line, a flat segment shows on both
    struct Run<'a> {
        start: i64,
        end: i64,
        buckets: Vec<&'a Bucket>,
        x0: f64,
        x1: f64,
    }
    let mut runs: Vec<Run> = Vec::new();
    for bucket in buckets.iter().filter(|bucket| !bucket.gap) {
        match runs.last_mut() {
            Some(run) if run.end == bucket.lo => {
                run.end = bucket.hi;
                run.buckets.push(bucket);
            }
            _ => runs.push(Run {
                start: bucket.lo,
                end: bucket.hi,
                buckets: vec![bucket],
                x0: 0.0,
                x1: 0.0,
            }),
        }
    }
    let mut run_of: Vec<isize> = vec![-1; SAMPLES];
    let mut run_n = vec![0usize; runs.len()];
    for (j, run) in runs.iter_mut().enumerate() {
        run.x0 = coord(x_of(run.start));
        run.x1 = coord(x_of(run.end));
        for (i, at) in sxs.iter().enumerate() {
            if !gap_hit[i] && *at >= run.x0 - 0.01 && *at <= run.x1 + 0.01 {
                run_of[i] = j as isize;
                run_n[j] += 1;
            }
        }
    }
    let mut flat: Vec<FlatRun> = Vec::new();
    // one bucket's flat segment, built from its own knot: its five levels and its cost
    let flat_run = |bucket: &Bucket| -> FlatRun {
        let mut acc = 0.0;
        let mut ys = [y(0.0); 5];
        for t in 0..4 {
            if t != 3 || input.cache {
                acc += count(bucket, t);
            }
            ys[t + 1] = y(acc);
        }
        let cost = if bucket.unk
            && !matches!(
                bucket.cost.partial_cmp(&TINY),
                Some(std::cmp::Ordering::Greater)
            ) {
            None
        } else {
            Some(yc(bucket.cost))
        };
        FlatRun {
            x0: coord(x_of(bucket.lo)),
            x1: coord(x_of(bucket.hi)),
            lv: ys,
            cost,
        }
    };
    for (j, run) in runs.iter().enumerate() {
        if run_n[j] > 1 {
            continue;
        }
        for (i, of) in run_of.iter().enumerate() {
            if *of == j as isize {
                gap_hit[i] = true;
            }
        }
        for bucket in &run.buckets {
            flat.push(flat_run(bucket));
        }
    }
    // a band can swallow the only sample that sees a run's edge bucket: the first bucket after a band and
    // the last one before it then hold no sample at all, and the curve's own samples miss their knots. Each
    // such bucket draws flat across itself, built from its observed knots, so masking a gap never erases a
    // readable run's measured value (REVIEW-r15a B2). A bucket that keeps a sample is left to the curve
    let sampled = |bucket: &Bucket| -> bool {
        let lo = x_of(bucket.lo);
        let hi = x_of(bucket.hi);
        sxs.iter()
            .enumerate()
            .any(|(i, at)| !gap_hit[i] && *at >= lo - 0.01 && *at <= hi + 0.01)
    };
    for (j, run) in runs.iter().enumerate() {
        if run_n[j] <= 1 {
            continue;
        }
        let (Some(first), Some(last)) = (run.buckets.first(), run.buckets.last()) else {
            continue;
        };
        for bucket in [first, last] {
            if sampled(bucket) {
                continue;
            }
            let segment = flat_run(bucket);
            let top: f64 = (0..4)
                .filter(|t| *t != 3 || input.cache)
                .map(|t| count(bucket, t))
                .sum();
            let logged = segment.cost.is_some() && bucket.cost > TINY;
            let tokens = top > TINY;
            if !tokens && !logged {
                continue;
            }
            flat.push(segment);
        }
    }
    // a band that holds no sample opens the curve between the two samples that straddle it. Nulling either
    // would erase a measured knot (the only sample near a narrow band can be a spike), so the break keeps
    // every sample: a real subpath on each side, nothing drawn across the band
    let mut brk = [false; SAMPLES];
    for (j, &(_, gx1)) in gaps.iter().enumerate() {
        if band_hit[j] {
            continue;
        }
        let Some(i) = sxs.iter().position(|at| *at > gx1 + 0.01) else {
            continue;
        };
        if i > 0 && !gap_hit[i] && !gap_hit[i - 1] {
            brk[i] = true;
        }
    }
    // nothing drawable (an all-gap range): every sample is null, so no zero line is drawn into an unread tail
    let no_curve = drawn.is_empty();
    let mut levels_out: Vec<[Option<f64>; SAMPLES]> = vec![[None; SAMPLES]; 5];
    let mut cost: [Option<f64>; SAMPLES] = [None; SAMPLES];
    for i in 0..SAMPLES {
        let at = sxs[i];
        if no_curve || gap_hit[i] {
            continue;
        }
        levels_out[0][i] = Some(y(0.0));
        let mut acc = 0.0;
        for j in 0..4 {
            if j != 3 || input.cache {
                acc += sample(&samplers[j], at);
            }
            levels_out[j + 1][i] = Some(y(acc));
        }
        // a column whose nearest bucket has an unlogged cost draws no cost point at all
        let unknown = nodes.iter().enumerate().any(|(j, bucket)| {
            let lower = if j > 0 { (xs[j - 1] + xs[j]) / 2.0 } else { x0 };
            let upper = if j + 1 < xs.len() {
                (xs[j] + xs[j + 1]) / 2.0
            } else {
                x1
            };
            bucket.unk
                && !matches!(
                    bucket.cost.partial_cmp(&TINY),
                    Some(std::cmp::Ordering::Greater)
                )
                && at >= lower
                && at <= upper
        });
        cost[i] = if unknown {
            None
        } else {
            Some(yc(sample(&cost_sampler, at)))
        };
    }
    let empty = buckets.is_empty() || (max_tok == 0.0 && max_cost == 0.0);
    TrendPlot {
        w,
        h,
        pw,
        ph,
        geo: Geo {
            x0,
            x1,
            lv: levels_out,
            cost,
            brk,
            flat,
        },
        empty,
        token: token_scale,
        cost_scale: cost_scale_used,
    }
}

/// `trendPaths`' eleven strings: the total band and its top line, the cost line (one subpath per logged run), and
/// the four levels' bands and lines.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrendPaths {
    /// The whole stack's band (`lv[4]` over the baseline).
    pub total: String,
    /// The whole stack's top line.
    pub total_line: String,
    /// The cost line, its pen lifted wherever the cost is not logged.
    pub cost: String,
    /// The four levels' bands, narrowest first.
    pub bands: [String; 4],
    /// The four levels' top lines.
    pub lines: [String; 4],
}

/// `trendPaths`: the eleven path strings for a geometry — also every frame of the range-change morph.
pub fn trend_paths(geo: &Geo) -> TrendPaths {
    let level = |j: usize| -> &[Option<f64>] { &geo.lv[j] };
    let mut out = TrendPaths {
        total: band_d(geo.x0, geo.x1, level(4), level(0), &geo.brk),
        total_line: line_d(geo.x0, geo.x1, level(4), &geo.brk),
        ..TrendPaths::default()
    };
    let mut cost = String::new();
    let last = SAMPLES - 1;
    for (i, value) in geo.cost.iter().enumerate() {
        let Some(value) = value else {
            continue;
        };
        #[allow(clippy::cast_precision_loss)]
        let x = geo.x0 + (geo.x1 - geo.x0) * i as f64 / last as f64;
        let joined = i > 0 && geo.cost[i - 1].is_some() && !geo.brk[i];
        cost.push_str(&format!(
            "{}{} {}",
            if joined { "L" } else { "M" },
            point(x),
            point(*value)
        ));
    }
    out.cost = cost;
    for j in 0..4 {
        out.bands[j] = band_d(geo.x0, geo.x1, level(j + 1), level(j), &geo.brk);
        out.lines[j] = line_d(geo.x0, geo.x1, level(j + 1), &geo.brk);
    }
    // a readable run too narrow for two samples draws flat across its bucket: a real segment on every line
    // and a closed band, never a lone point (the butt-cap token line would not render one)
    for f in &geo.flat {
        out.total.push_str(&format!(
            "M{} {}L{} {}L{} {}L{} {}Z",
            point(f.x0),
            point(f.lv[4]),
            point(f.x1),
            point(f.lv[4]),
            point(f.x1),
            point(f.lv[0]),
            point(f.x0),
            point(f.lv[0])
        ));
        out.total_line.push_str(&format!(
            "M{} {}L{} {}",
            point(f.x0),
            point(f.lv[4]),
            point(f.x1),
            point(f.lv[4])
        ));
        if let Some(cost) = f.cost {
            out.cost.push_str(&format!(
                "M{} {}L{} {}",
                point(f.x0),
                point(cost),
                point(f.x1),
                point(cost)
            ));
        }
        for j in 0..4 {
            out.bands[j].push_str(&format!(
                "M{} {}L{} {}L{} {}L{} {}Z",
                point(f.x0),
                point(f.lv[j + 1]),
                point(f.x1),
                point(f.lv[j + 1]),
                point(f.x1),
                point(f.lv[j]),
                point(f.x0),
                point(f.lv[j])
            ));
            out.lines[j].push_str(&format!(
                "M{} {}L{} {}",
                point(f.x0),
                point(f.lv[j + 1]),
                point(f.x1),
                point(f.lv[j + 1])
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use aac_num::intl;

    use super::*;
    use crate::analytics_stats::{Activity, Computer, History, HourRow, Provider, buckets};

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

    /// The four hours the readout tests use, with Nas1's gap over the repeated hour.
    fn activity() -> Activity {
        let second = HourRow {
            t: 1_762_059_600_000,
            p: "claude".into(),
            input: 5.0,
            output: 6.0,
            cache_write: 7.0,
            cache_read: 8.0,
            cost: 0.125,
            unk: true,
        };
        Activity {
            hours: vec![
                HourRow {
                    t: 1_762_056_000_000,
                    p: "claude".into(),
                    input: 100.0,
                    output: 10.0,
                    cache_write: 20.0,
                    cache_read: 30.0,
                    cost: 0.5,
                    unk: false,
                },
                second,
                HourRow {
                    t: 1_762_063_200_000,
                    p: "codex".into(),
                    input: 1.0,
                    output: 2.0,
                    cache_write: 3.0,
                    cache_read: 4.0,
                    cost: 0.25,
                    unk: false,
                },
                HourRow {
                    t: 1_762_066_800_000,
                    p: "muse".into(),
                    input: 9.0,
                    output: 9.0,
                    cache_write: 9.0,
                    cache_read: 9.0,
                    cost: 0.0,
                    unk: false,
                },
            ],
            models: Vec::new(),
            history: Some(History {
                computers: vec![Computer {
                    oldest: Some(1_761_955_200_000.0),
                    gaps: vec![(1_762_063_200_000.0, 1_762_070_400_000.0)],
                    label: "Nas1".into(),
                }],
            }),
            cost_missing: false,
            blend: Vec::new(),
        }
    }

    /// FNV-1a over the string's UTF-16 code units, the digest the oracle printed for each path.
    fn fnv(text: &str) -> String {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for unit in text.encode_utf16() {
            hash ^= u64::from(unit);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        format!("{hash:016x}")
    }

    /// The whole chain the renderer sees, pinned against `trendView`/`trendPaths` themselves (node, display zone
    /// America/New_York, four hours of buckets over 24 h at 700x300): the plot box, the two x ends, the two sampled
    /// levels and the eleven path strings by digest and length.
    #[test]
    fn the_trend_geometry_and_its_paths_are_the_scripts_own() {
        let zone = new_york();
        let activity = activity();
        let range = BlockRange {
            a2: 1_762_056_000_000,
            b: 1_762_070_400_000,
            end: 1_762_070_400_000,
            step: crate::analytics_time::H,
        };
        let cut =
            buckets(&zone, &activity, range, Provider::All).expect("the zone covers the range");
        let plot = trend_geometry(&TrendInput {
            buckets: &cut,
            range,
            cache: false,
            cost_ok: true,
            size: Some((700.0, 300.0)),
        });
        assert_eq!((plot.w, plot.h), (700.0, 300.0));
        assert_eq!((plot.pw, plot.ph), (568.0, 236.0));
        assert_eq!((plot.geo.x0, plot.geo.x1), (71.0, 497.0));
        assert!(!plot.empty);
        // node's own samples: the first whole-stack level, the last, and the cost series' ends
        assert!((plot.geo.lv[4][0].unwrap_or(0.0) - 31.466_666_666_666_67).abs() < 1e-9);
        assert!((plot.geo.lv[4][359].unwrap_or(0.0) - 193.52).abs() < 1e-9);
        assert!((plot.geo.cost[0].unwrap_or(0.0) - 39.333_333_333_333_34).abs() < 1e-9);
        assert_eq!(plot.geo.cost[359], Some(236.0));
        let paths = trend_paths(&plot.geo);
        for (name, text) in [
            ("total", &paths.total),
            ("totalLine", &paths.total_line),
            ("cost", &paths.cost),
            ("band0", &paths.bands[0]),
            ("band1", &paths.bands[1]),
            ("band2", &paths.bands[2]),
            ("band3", &paths.bands[3]),
            ("line0", &paths.lines[0]),
            ("line1", &paths.lines[1]),
            ("line2", &paths.lines[2]),
            ("line3", &paths.lines[3]),
        ] {
            let (len, digest) = match name {
                "total" => (7633, "71a3d8cea7b8c611"),
                "totalLine" => (4129, "edad39c214567cc9"),
                "cost" => (4106, "fdd2892ea525a0ef"),
                "band0" => (7651, "c9f2ea18356b2ec0"),
                "band1" => (8272, "0e460044b330bb8f"),
                "band2" => (8254, "68df243ac2c411bc"),
                "band3" => (8259, "63f9489f151b0736"),
                "line0" => (4147, "5459092c9d8124c8"),
                "line1" => (4124, "1f2d3e87cc54d58b"),
                "line2" => (4129, "edad39c214567cc9"),
                _ => (4129, "edad39c214567cc9"),
            };
            assert_eq!(text.chars().count(), len, "{name} length");
            assert_eq!(fnv(text), digest, "{name} digest");
        }
    }

    /// An empty chart is empty, not a flat line at zero: no bucket means no geometry and no path.
    #[test]
    fn an_empty_chart_says_so() {
        let plot = trend_geometry(&TrendInput {
            buckets: &[],
            range: BlockRange {
                a2: 1_762_056_000_000,
                b: 1_762_070_400_000,
                end: 1_762_070_400_000,
                step: crate::analytics_time::H,
            },
            cache: false,
            cost_ok: true,
            size: None,
        });
        assert!(plot.empty);
        assert_eq!(plot.geo.x0, 0.0);
        assert_eq!(plot.geo.x1, plot.pw);
        // with nothing logged there is no curve at all: never a flat line at zero that reads as usage
        assert!(plot.geo.cost.iter().all(Option::is_none));
        let paths = trend_paths(&plot.geo);
        assert!(paths.cost.is_empty());
        assert!(paths.total.is_empty());
        assert!(paths.total_line.is_empty());
    }

    /// One bucket with every field the trend reads; `gap` is what the page learned from the computers' history.
    #[allow(clippy::cast_precision_loss)]
    fn bucket(lo: i64, hi: i64, gap: bool) -> Bucket {
        Bucket {
            t: lo,
            t1: hi,
            lo,
            hi,
            mid: (lo as f64 + hi as f64) / 2.0,
            input: 0.0,
            output: 0.0,
            cache_write: 0.0,
            cache_read: 0.0,
            cost: 0.0,
            pc: Vec::new(),
            ptok: Vec::new(),
            punk: Vec::new(),
            unk: false,
            others: false,
            partial: false,
            gap,
            missing: Vec::new(),
        }
    }

    /// The gap's band in the plot's pixels, as `trend_geometry` cuts it (a tenth of a pixel).
    fn band(lo: i64, hi: i64, range: BlockRange, pw: f64) -> (f64, f64) {
        let span = (range.b - range.a2) as f64;
        let x = |t: i64| -> f64 {
            #[allow(clippy::cast_precision_loss)]
            {
                (t - range.a2) as f64 / span * pw
            }
        };
        let round = |v: f64| aac_num::ecma::math_round(v * 10.0) / 10.0;
        (round(x(lo)), round(x(hi)))
    }

    /// A gap breaks the line and the band: nothing is drawn through the time no computer read.
    #[test]
    fn a_gap_breaks_the_curve() {
        let zone = new_york();
        let activity = Activity {
            hours: vec![
                HourRow {
                    t: 1_762_056_000_000,
                    p: "claude".into(),
                    input: 100.0,
                    output: 10.0,
                    cache_write: 20.0,
                    cache_read: 30.0,
                    cost: 0.5,
                    unk: false,
                },
                HourRow {
                    t: 1_762_059_600_000,
                    p: "claude".into(),
                    input: 5.0,
                    output: 6.0,
                    cache_write: 7.0,
                    cache_read: 8.0,
                    cost: 0.125,
                    unk: true,
                },
                // the 63:00 hour has no row at all and is inside the history's gap: a gap bucket
                HourRow {
                    t: 1_762_066_800_000,
                    p: "muse".into(),
                    input: 9.0,
                    output: 9.0,
                    cache_write: 9.0,
                    cache_read: 9.0,
                    cost: 0.0,
                    unk: false,
                },
            ],
            models: Vec::new(),
            history: Some(History {
                computers: vec![Computer {
                    oldest: Some(1_761_955_200_000.0),
                    gaps: vec![(1_762_063_200_000.0, 1_762_066_800_000.0)],
                    label: "Nas1".into(),
                }],
            }),
            cost_missing: false,
            blend: Vec::new(),
        };
        let range = BlockRange {
            a2: 1_762_056_000_000,
            b: 1_762_070_400_000,
            end: 1_762_070_400_000,
            step: crate::analytics_time::H,
        };
        let cut =
            buckets(&zone, &activity, range, Provider::All).expect("the zone covers the range");
        assert_eq!(
            cut.iter().map(|b| b.gap).collect::<Vec<_>>(),
            vec![false, false, true, false]
        );
        let plot = trend_geometry(&TrendInput {
            buckets: &cut,
            range,
            cache: false,
            cost_ok: true,
            size: Some((700.0, 300.0)),
        });
        let (gx0, gx1) = band(cut[2].lo, cut[2].hi, range, plot.pw);
        let span = (plot.geo.x1 - plot.geo.x0) / (SAMPLES - 1) as f64;
        let mut nulls = 0;
        for i in 0..SAMPLES {
            #[allow(clippy::cast_precision_loss)]
            let at = plot.geo.x0 + span * i as f64;
            if at >= gx0 - 0.01 && at <= gx1 + 0.01 {
                assert!(
                    plot.geo.lv.iter().all(|row| row[i].is_none()),
                    "sample {i} over the band is null in every series"
                );
                assert!(plot.geo.cost[i].is_none(), "no cost point over the band");
                nulls += 1;
            }
        }
        assert!(nulls > 0, "the band is wide enough to hold samples");
        assert!(
            plot.geo.brk.iter().all(|b| !*b),
            "the band holds its samples"
        );
        assert!(plot.geo.flat.is_empty(), "both runs hold many samples");
        let paths = trend_paths(&plot.geo);
        for key in ["totalLine", "cost", "line0", "total"] {
            let text = match key {
                "totalLine" => &paths.total_line,
                "cost" => &paths.cost,
                "line0" => &paths.lines[0],
                _ => &paths.total,
            };
            assert_eq!(
                text.matches('M').count(),
                2,
                "{key}: a line on each side of the gap"
            );
        }
    }

    /// A band narrower than the sample spacing holds no sample: the pen lifts before the first sample past it and
    /// every measured sample stays — the only sample near a narrow band can be a real spike.
    #[test]
    fn a_band_with_no_sample_breaks_between_samples() {
        const W: i64 = 604_800_000;
        let range = BlockRange {
            a2: 0,
            b: 800 * W,
            end: 800 * W,
            step: W,
        };
        let cut: Vec<Bucket> = (0..800)
            .map(|i| {
                let lo = i as i64 * W;
                let mut b = bucket(lo, lo + W, i == 400);
                if i == 0 {
                    b.input = 5.0;
                    b.cost = 0.5;
                }
                if i == 799 {
                    b.input = 5000.0;
                    b.cost = 50.0;
                }
                b
            })
            .collect();
        let plot = trend_geometry(&TrendInput {
            buckets: &cut,
            range,
            cache: false,
            cost_ok: true,
            size: Some((1320.0, 380.0)),
        });
        assert_eq!(plot.pw, 1188.0);
        // no sample sits over the 1.5 px band, so the break carries the whole split
        assert_eq!(
            plot.geo.brk.iter().filter(|b| **b).count(),
            1,
            "one break, before the sample past the band"
        );
        let i = plot.geo.brk.iter().position(|b| *b).expect("a break");
        assert!(i > 0 && plot.geo.lv[4][i - 1].is_some() && plot.geo.lv[4][i].is_some());
        // no measured sample was nulled: the spike in the last week survives
        assert!(plot.geo.lv[4].iter().all(Option::is_some));
        assert!(
            plot.geo.lv[4][359].unwrap_or(0.0) < plot.ph / 2.0,
            "the last sample is the spike, not the zero baseline"
        );
        let paths = trend_paths(&plot.geo);
        assert_eq!(paths.total_line.matches('M').count(), 2);
        assert_eq!(paths.cost.matches('M').count(), 2);
    }

    /// A readable bucket between two gaps is narrower than the sample spacing: it draws flat across its own
    /// bucket, so the break never erases the one reading there.
    #[test]
    fn a_narrow_run_between_gaps_draws_flat() {
        const W: i64 = 604_800_000;
        let range = BlockRange {
            a2: 0,
            b: 800 * W,
            end: 800 * W,
            step: W,
        };
        let cut: Vec<Bucket> = (0..800)
            .map(|i| {
                let lo = i as i64 * W;
                let gap = matches!(i, 398 | 399 | 401 | 402);
                let mut b = bucket(lo, lo + W, gap);
                if i == 400 {
                    b.input = 5000.0;
                    b.cost = 50.0;
                }
                b
            })
            .collect();
        let plot = trend_geometry(&TrendInput {
            buckets: &cut,
            range,
            cache: false,
            cost_ok: true,
            size: Some((1320.0, 380.0)),
        });
        assert_eq!(plot.geo.flat.len(), 1);
        let flat = &plot.geo.flat[0];
        let (_, band1_end) = band(cut[398].lo, cut[399].hi, range, plot.pw);
        let (band2_start, _) = band(cut[401].lo, cut[402].hi, range, plot.pw);
        assert_eq!(flat.x0, band1_end);
        assert_eq!(flat.x1, band2_start);
        assert!(
            flat.lv[4] < plot.ph / 2.0,
            "the flat segment sits at the reading's height"
        );
        assert!(flat.cost.is_some());
        let paths = trend_paths(&plot.geo);
        for key in ["totalLine", "cost"] {
            let text = if key == "totalLine" {
                &paths.total_line
            } else {
                &paths.cost
            };
            assert!(
                text.matches('M').count() >= 3,
                "{key}: left curve, the flat reading, right curve"
            );
        }
    }

    /// REVIEW-r15a B2: a band can hold the only sample between the knots either side of it, so the first
    /// readable bucket after it keeps no sample of its own and every surviving sample sits at the baseline.
    /// The measured week (5,000 tokens, $50.00) must still be drawn from its own knot, in both paths.
    #[test]
    fn a_band_keeps_the_measured_week_after_it() {
        const W: i64 = 604_800_000;
        let range = BlockRange {
            a2: 0,
            b: 800 * W,
            end: 800 * W,
            step: W,
        };
        let cut: Vec<Bucket> = (0..800)
            .map(|i| {
                let lo = i as i64 * W;
                // the band is 1.5 px wide and the 360 samples sit 3.3 px apart: this week's band holds
                // exactly one sample, so the next week keeps none of its own
                let mut b = bucket(lo, lo + W, i == 401);
                if i == 402 {
                    b.input = 5000.0;
                    b.cost = 50.0;
                }
                b
            })
            .collect();
        let plot = trend_geometry(&TrendInput {
            buckets: &cut,
            range,
            cache: false,
            cost_ok: true,
            size: Some((1320.0, 380.0)),
        });
        assert_eq!(plot.pw, 1188.0);
        // the band holds the only sample near the spike: every surviving sample is the zero baseline
        assert_eq!(plot.geo.lv[4].iter().filter(|v| v.is_none()).count(), 1);
        let highest = plot.geo.lv[4]
            .iter()
            .flatten()
            .fold(f64::NEG_INFINITY, |a, v| a.max(*v));
        assert!(
            (highest - plot.ph).abs() < 1e-9,
            "the sampled grid alone draws the spike at the baseline"
        );
        let (_, gx1) = band(cut[401].lo, cut[401].hi, range, plot.pw);
        assert_eq!(
            plot.geo.flat.len(),
            1,
            "the week after the band draws from its own knot"
        );
        let flat = &plot.geo.flat[0];
        assert_eq!(flat.x0, gx1, "at the band's right edge");
        assert!(flat.lv[4] < plot.ph / 2.0, "the segment sits at the spike");
        let cost = flat.cost.expect("the week's cost is logged");
        assert!(cost < plot.ph / 2.0, "and so does the cost line");
        let paths = trend_paths(&plot.geo);
        for (key, text) in [("totalLine", &paths.total_line), ("line0", &paths.lines[0])] {
            let tail = format!(
                "M{} {}L{} {}",
                point(flat.x0),
                point(flat.lv[4]),
                point(flat.x1),
                point(flat.lv[4])
            );
            assert!(
                text.ends_with(&tail),
                "{key} ends with the measured week's segment"
            );
        }
        assert!(
            paths.cost.ends_with(&format!(
                "M{} {}L{} {}",
                point(flat.x0),
                point(cost),
                point(flat.x1),
                point(cost)
            )),
            "the cost line ends with the measured week's segment"
        );
    }

    /// An all-gap range has no curve at all: no line at zero, and no band reaching into the unread tail.
    #[test]
    fn an_all_gap_range_draws_no_line() {
        const W: i64 = 604_800_000;
        let range = BlockRange {
            a2: 0,
            b: 4 * W,
            end: 4 * W,
            step: W,
        };
        let cut: Vec<Bucket> = (0..4)
            .map(|i| bucket(i as i64 * W, (i as i64 + 1) * W, true))
            .collect();
        let plot = trend_geometry(&TrendInput {
            buckets: &cut,
            range,
            cache: false,
            cost_ok: true,
            size: Some((700.0, 300.0)),
        });
        assert!(plot.empty);
        assert!(
            plot.geo
                .lv
                .iter()
                .all(|row| row.iter().all(Option::is_none))
        );
        assert!(plot.geo.cost.iter().all(Option::is_none));
        assert!(plot.geo.flat.is_empty());
        let paths = trend_paths(&plot.geo);
        assert!(paths.total.is_empty());
        assert!(paths.total_line.is_empty());
        assert!(paths.cost.is_empty());
    }
}
