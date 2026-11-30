//! The trend chart's geometry and its eleven path strings: `analytics-usage.mjs`'s `trendView` geometry
//! (`geo: { x0, x1, lv, cost }`, sampled at `TREND_SAMPLES`) and `trendPaths`, in plot-local pixels.
//!
//! What the chart draws and why the port keeps it exactly:
//!
//! - **A gap is not a zero.** A bucket no computer was read for is left out of the curve's nodes, so the curve
//!   passes over it; its band is reported separately (`gaps`). A bucket whose cost is not logged has no cost
//!   sample at all (`None`), and the cost path lifts its pen there instead of drawing a `$0` point.
//! - **The curve never overshoots.** Every level is a monotone (Fritsch-Carlson) sample through the bucket nodes
//!   ([`MonoFn`]), so a spike stays a spike and a resets-free stretch does not ring.
//! - **The two axes share one division count.** The token axis and the dollar axis are chosen together, by the
//!   division count whose pair wastes the least headroom, so their gridlines line up.
//!
//! The path strings are what the renderer keeps morphing between ranges, so a coordinate is rounded to a tenth by
//! `Math.round` and written by `String(x)` — [`TrendPaths`] is byte-identical to the script's.

use crate::analytics_charts::{MonoFn, band_d, cost_scale, line_d, nice_scale, point};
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

/// The plot's geometry: its box, its plot area, the two x ends and the five levels' samples, and the cost series
/// (`None` where the cost in that column is not logged — a lift of the pen, never a zero).
#[derive(Clone, Debug, PartialEq)]
pub struct Geo {
    /// The x of the first drawn node.
    pub x0: f64,
    /// The x of the last drawn node.
    pub x1: f64,
    /// Five levels, each [`SAMPLES`] deep: the baseline, then in, in+out, +cache write, +cache read.
    pub lv: Vec<[f64; SAMPLES]>,
    /// The cost series, one sample per column; `None` where the cost is not logged.
    pub cost: [Option<f64>; SAMPLES],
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
    // a bucket no computer was read for is a gap: the curve passes over it and a band marks it, never a zero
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
    let mut levels_out: Vec<[f64; SAMPLES]> = vec![[0.0_f64; SAMPLES]; 5];
    let mut cost: [Option<f64>; SAMPLES] = [None; SAMPLES];
    for i in 0..SAMPLES {
        #[allow(clippy::cast_precision_loss)]
        let at = x0 + (x1 - x0) * i as f64 / (SAMPLES - 1) as f64;
        levels_out[0][i] = y(0.0);
        let mut acc = 0.0;
        for j in 0..4 {
            if j != 3 || input.cache {
                acc += sample(&samplers[j], at);
            }
            levels_out[j + 1][i] = y(acc);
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
        },
        empty,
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
    let level = |j: usize| -> &[f64; SAMPLES] { &geo.lv[j] };
    let mut out = TrendPaths {
        total: band_d(geo.x0, geo.x1, level(4), level(0)),
        total_line: line_d(geo.x0, geo.x1, level(4)),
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
        let joined = i > 0 && geo.cost[i - 1].is_some();
        cost.push_str(&format!(
            "{}{} {}",
            if joined { "L" } else { "M" },
            point(x),
            point(*value)
        ));
    }
    out.cost = cost;
    for j in 0..4 {
        out.bands[j] = band_d(geo.x0, geo.x1, level(j + 1), level(j));
        out.lines[j] = line_d(geo.x0, geo.x1, level(j + 1));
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
        assert!((plot.geo.lv[4][0] - 31.466_666_666_666_67).abs() < 1e-9);
        assert!((plot.geo.lv[4][359] - 193.52).abs() < 1e-9);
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
        // with nothing logged the script still writes the series flat on the baseline, not an empty string
        assert!(plot.geo.cost.iter().all(|value| *value == Some(plot.ph)));
        let paths = trend_paths(&plot.geo);
        assert!(paths.cost.starts_with('M'));
        assert_eq!(paths.cost.chars().filter(|c| *c == 'M').count(), 1);
        assert!(paths.total.starts_with('M'));
    }
}
