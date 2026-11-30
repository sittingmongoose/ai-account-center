//! The Analytics charts' geometry: an axis's step and the labels it may carry, and the SVG paths of the plotted
//! series — `analytics-usage.mjs`'s `niceStep`, `niceScale`, `costScale`, `axisLabelsFit`, `lineD`, `bandD` and
//! `dashLine`, in plot-local pixels. The page draws these strings as they are, so every coordinate is rounded to a
//! tenth first (`pt`), by `Math.round`'s rule and written as `String(x)` writes it: a path is byte-identical to the
//! script's, which is what lets the renderer keep drawing paths it was handed before.

/// How many round steps an axis may divide into: 1, 1.5, 2, 2.5, 3, 4, 5, 6, 8 or 10 times a power of ten.
const STEPS: [f64; 10] = [1.0, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0];

/// An axis label's width in px: 11 px mono at 87.5% stretch (`.ax-t`), a pixel to spare per character. The chart's
/// labels are ASCII, so a character is a code unit.
#[allow(clippy::cast_precision_loss)]
fn label_width(label: &str) -> f64 {
    label.chars().count() as f64 * 6.2
}

/// Clear space between two neighbouring axis labels, px.
const LABEL_GAP: f64 = 12.0;

/// A chart axis: `k` equal divisions of `step`, so the trend chart's two axes line up their gridlines.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scale {
    /// The round step one division spans.
    pub step: f64,
    /// The value the axis tops out at (`step * k`).
    pub top: f64,
    /// The number of divisions.
    pub k: f64,
}

/// The round step `raw` rounds up to; a `raw` of zero or less gives 1 (the page never divides by zero).
#[allow(clippy::neg_cmp_op_on_partial_ord)] // `!(raw > 0)` is also true for NaN, as the script's guard is
pub fn nice_step(raw: f64) -> f64 {
    if !(raw > 0.0) {
        return 1.0;
    }
    let p = pow10(raw.log10().floor() as i32);
    let n = raw / p;
    let k = STEPS
        .iter()
        .copied()
        .find(|k| n <= k + 1e-9)
        .unwrap_or(10.0);
    k * p
}

/// `Math.pow(10, n)`: `powi` multiplies exact powers of ten, and every power up to `10^22` (the largest an axis
/// of this page reaches) is exactly representable, so the product is the engine's own value.
fn pow10(n: i32) -> f64 {
    10f64.powi(n)
}

/// `k` divisions with a round step; a max of zero or less uses 1.
pub fn nice_scale(max: f64, k: f64) -> Scale {
    let step = nice_step(if max > 0.0 { max } else { 1.0 } / k);
    Scale {
        step,
        top: step * k,
        k,
    }
}

/// A dollar axis: at least whole cents, so no gridline lands between two cents.
pub fn cost_scale(max: f64, k: f64) -> Scale {
    let raw = nice_step(if max > 0.0 { max } else { 1.0 } / k);
    let step = 0.01f64.max(((raw - 1e-9) * 100.0).ceil() / 100.0);
    Scale {
        step,
        top: step * k,
        k,
    }
}

/// True when no two neighbouring labels of `list` (x and word, ascending x, centred on x) touch.
pub fn axis_labels_fit(list: &[(f64, &str)]) -> bool {
    list.windows(2).all(|pair| {
        let (a, b) = (pair[0], pair[1]);
        b.0 - a.0 >= (label_width(b.1) + label_width(a.1)) / 2.0 + LABEL_GAP
    })
}

/// A coordinate as the path writes it: to a tenth, `Math.round`'s halves going up, then `String(x)`.
fn pt(value: f64) -> String {
    aac_num::ecma::to_string(aac_num::ecma::math_round(value * 10.0) / 10.0)
}

/// The x of index `i` of `n` points evenly spaced from `x0` to `x1`, computed the way the script computes it
/// (`x0 + (x1 - x0) * i / Math.max(1, n - 1)`), so rounding lands on the same tenth.
#[allow(clippy::cast_precision_loss)]
fn x_at(x0: f64, x1: f64, i: usize, n: usize) -> f64 {
    x0 + (x1 - x0) * i as f64 / (n.max(2) - 1) as f64
}

/// A polyline across the plot from `x0` to `x1`: one point per `y`, evenly spaced.
pub fn line_d(x0: f64, x1: f64, ys: &[f64]) -> String {
    let mut d = String::new();
    for (i, y) in ys.iter().enumerate() {
        d.push_str(if i == 0 { "M" } else { "L" });
        d.push_str(&format!("{} {}", pt(x_at(x0, x1, i, ys.len())), pt(*y)));
    }
    d
}

/// A band between two series: up along `top`, back along `bottom`, closed.
pub fn band_d(x0: f64, x1: f64, top: &[f64], bottom: &[f64]) -> String {
    let n = top.len();
    let mut d = String::new();
    for (i, y) in top.iter().enumerate() {
        d.push_str(if i == 0 { "M" } else { "L" });
        d.push_str(&format!("{} {}", pt(x_at(x0, x1, i, n)), pt(*y)));
    }
    for (i, y) in bottom.iter().enumerate().rev() {
        d.push_str(&format!("L{} {}", pt(x_at(x0, x1, i, n)), pt(*y)));
    }
    d.push('Z');
    d
}

/// A dashed line as separate subpaths (a path has no dash array): `dash` drawn, `gap` clear.
#[allow(clippy::neg_cmp_op_on_partial_ord)] // as the script: a NaN length draws nothing
pub fn dash_line(x0: f64, y0: f64, x1: f64, y1: f64, dash: f64, gap: f64) -> String {
    let len = (x1 - x0).hypot(y1 - y0);
    if !(len > 0.0) {
        return String::new();
    }
    let ux = (x1 - x0) / len;
    let uy = (y1 - y0) / len;
    let mut d = String::new();
    let mut s = 0.0;
    while s < len - 0.01 {
        let e = (s + dash).min(len);
        d.push_str(&format!(
            "M{} {}L{} {}",
            pt(x0 + ux * s),
            pt(y0 + uy * s),
            pt(x0 + ux * e),
            pt(y0 + uy * e)
        ));
        s += dash + gap;
    }
    d
}

/// A dashed polyline along `points` with a `pattern` of dash and gap lengths (`dashPolyline`): the dashes are
/// separate subpaths, because a path has no dash array. An empty pattern draws the line whole.
pub fn dash_polyline(points: &[(f64, f64)], pattern: &[f64]) -> String {
    if pattern.is_empty() {
        let mut d = String::new();
        for (i, (x, y)) in points.iter().enumerate() {
            d.push_str(if i == 0 { "M" } else { "L" });
            d.push_str(&format!("{} {}", pt(*x), pt(*y)));
        }
        return d;
    }
    let mut d = String::new();
    let mut k = 0;
    let mut left = pattern[0];
    let mut on = true;
    let mut pen = false;
    for window in points.windows(2) {
        let (mut x0, mut y0) = window[0];
        let (x1, y1) = window[1];
        let mut len = (x1 - x0).hypot(y1 - y0);
        let (ux, uy) = if len > 0.0 {
            ((x1 - x0) / len, (y1 - y0) / len)
        } else {
            (0.0, 0.0)
        };
        while len > 1e-6 {
            let step = left.min(len);
            let (nx, ny) = (x0 + ux * step, y0 + uy * step);
            if on {
                if !pen {
                    d.push_str(&format!("M{} {}", pt(x0), pt(y0)));
                    pen = true;
                }
                d.push_str(&format!("L{} {}", pt(nx), pt(ny)));
            }
            x0 = nx;
            y0 = ny;
            len -= step;
            left -= step;
            if left <= 1e-6 {
                k = (k + 1) % pattern.len();
                left = pattern[k];
                on = !on;
                pen = false;
            }
        }
    }
    d
}

/// A dashed rounded rectangle (3 on, 3 off) for the heatmap's hours outside the logs: the cell's own box, inset by
/// half a pixel, with corners of radius `r` drawn as five 22.5-degree steps (`dashedRect`).
pub fn dashed_rect(w: f64, h: f64, r: f64) -> String {
    let (x0, y0) = (0.5, 0.5);
    let (x1, y1) = (1.0f64.max(w - 0.5), 1.0f64.max(h - 0.5));
    let rr = r.min((x1 - x0) / 2.0).min((y1 - y0) / 2.0);
    let mut points: Vec<(f64, f64)> = Vec::new();
    let arc = |cx: f64, cy: f64, a0: f64, points: &mut Vec<(f64, f64)>| {
        for k in 0..=4 {
            let a = (a0 + k as f64 * 22.5) * std::f64::consts::PI / 180.0;
            points.push((cx + rr * a.cos(), cy + rr * a.sin()));
        }
    };
    points.push((x0 + rr, y0));
    points.push((x1 - rr, y0));
    arc(x1 - rr, y0 + rr, -90.0, &mut points);
    points.push((x1, y1 - rr));
    arc(x1 - rr, y1 - rr, 0.0, &mut points);
    points.push((x0 + rr, y1));
    arc(x0 + rr, y1 - rr, 90.0, &mut points);
    points.push((x0, y0 + rr));
    arc(x0 + rr, y0 + rr, 180.0, &mut points);
    dash_polyline(&points, &[3.0, 3.0])
}

/// The monotone cubic sampler the trend charts draw through (`monoFn`, Fritsch-Carlson): it passes every node and
/// never overshoots between two of them, which is what keeps a spike a spike instead of a ringing curve.
pub struct MonoFn {
    xs: Vec<f64>,
    ys: Vec<f64>,
    dx: Vec<f64>,
    t: Vec<f64>,
}

impl MonoFn {
    /// The sampler through `(xs[i], ys[i])`; `None` when the two lists differ or are empty.
    pub fn new(xs: &[f64], ys: &[f64]) -> Option<MonoFn> {
        if xs.is_empty() || xs.len() != ys.len() {
            return None;
        }
        let n = xs.len();
        let mut dx = vec![0.0; n.saturating_sub(1)];
        let mut m = vec![0.0; n.saturating_sub(1)];
        for i in 0..n.saturating_sub(1) {
            let step = xs[i + 1] - xs[i];
            // the script's `|| 1e-6`: two nodes at the same x (or a NaN step) get a hair of width
            let step = if step == 0.0 || step.is_nan() {
                1e-6
            } else {
                step
            };
            dx[i] = step;
            m[i] = (ys[i + 1] - ys[i]) / step;
        }
        let mut t = vec![0.0; n];
        if n >= 2 {
            t[0] = m[0];
            t[n - 1] = m[n - 2];
            for i in 1..n - 1 {
                // a turn on the curve flattens the tangent, so the sample cannot leave the node's own band
                t[i] = if m[i - 1] * m[i] <= 0.0 {
                    0.0
                } else {
                    3.0 * (dx[i - 1] + dx[i])
                        / ((2.0 * dx[i] + dx[i - 1]) / m[i - 1] + (dx[i] + 2.0 * dx[i - 1]) / m[i])
                };
            }
        }
        Some(MonoFn {
            xs: xs.to_vec(),
            ys: ys.to_vec(),
            dx,
            t,
        })
    }

    /// The curve at `x`, flat outside the nodes and clamped between the two nodes it sits among.
    pub fn at(&self, x: f64) -> f64 {
        let n = self.xs.len();
        if n == 1 {
            return self.ys[0];
        }
        if x <= self.xs[0] {
            return self.ys[0];
        }
        if x >= self.xs[n - 1] {
            return self.ys[n - 1];
        }
        let mut j = 0;
        while j + 2 < n && x > self.xs[j + 1] {
            j += 1;
        }
        let h = self.dx[j];
        let s = (x - self.xs[j]) / h;
        let s2 = s * s;
        let s3 = s2 * s;
        let y = (2.0 * s3 - 3.0 * s2 + 1.0) * self.ys[j]
            + (s3 - 2.0 * s2 + s) * h * self.t[j]
            + (-2.0 * s3 + 3.0 * s2) * self.ys[j + 1]
            + (s3 - s2) * h * self.t[j + 1];
        y.clamp(
            self.ys[j].min(self.ys[j + 1]),
            self.ys[j].max(self.ys[j + 1]),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axis_steps_are_round_numbers() {
        assert_eq!(nice_step(0.0), 1.0);
        assert_eq!(nice_step(-3.0), 1.0);
        assert_eq!(nice_step(1.0), 1.0);
        assert_eq!(nice_step(1.2), 1.5);
        assert_eq!(nice_step(2.5), 2.5);
        assert_eq!(nice_step(3.0), 3.0);
        assert_eq!(nice_step(3.2), 4.0);
        assert_eq!(nice_step(7.0), 8.0);
        assert_eq!(nice_step(9.0), 10.0);
        assert_eq!(nice_step(12.0), 15.0);
        assert_eq!(nice_step(0.03), 0.03);
        assert_eq!(nice_step(1400.0), 1500.0);
        assert_eq!(nice_step(1e12), 1e12);
    }

    #[test]
    fn scales_divide_the_top_into_round_steps() {
        let s = nice_scale(100.0, 4.0);
        assert_eq!((s.step, s.top, s.k), (25.0, 100.0, 4.0));
        let s = nice_scale(0.0, 4.0);
        assert_eq!((s.step, s.top), (0.25, 1.0));
        let s = nice_scale(6.0, 3.0);
        assert_eq!((s.step, s.top), (2.0, 6.0));
        // a dollar axis keeps whole cents
        let s = cost_scale(0.004, 4.0);
        assert_eq!((s.step, s.top), (0.01, 0.04));
        let s = cost_scale(100.0, 4.0);
        assert_eq!((s.step, s.top), (25.0, 100.0));
        // a max of zero reads as one: 1 / 2 is a half-dollar step, not a cent floor
        let s = cost_scale(0.0, 2.0);
        assert_eq!((s.step, s.top), (0.5, 1.0));
    }

    #[test]
    fn axis_labels_may_not_touch() {
        assert!(axis_labels_fit(&[
            (0.0, "Sep"),
            (100.0, "Oct"),
            (200.0, "Nov 12")
        ]));
        assert!(!axis_labels_fit(&[(0.0, "Sep"), (20.0, "Oct")]));
        // "Sep" is three characters: 18.6 px wide, so a pair needs 18.6 + 12 = 30.6 px of clear space
        assert!(!axis_labels_fit(&[(0.0, "Sep"), (30.0, "Oct")]));
        assert!(axis_labels_fit(&[(0.0, "Sep"), (31.0, "Oct")]));
        assert!(axis_labels_fit(&[]));
        assert!(axis_labels_fit(&[(0.0, "Sep")]));
    }

    /// The path strings are the script's own, coordinate for coordinate.
    #[test]
    fn paths_are_written_as_the_script_writes_them() {
        assert_eq!(
            line_d(0.0, 100.0, &[10.0, 20.0, 30.0]),
            "M0 10L50 20L100 30"
        );
        assert_eq!(line_d(0.0, 100.0, &[10.0]), "M0 10");
        assert_eq!(line_d(0.0, 100.0, &[]), "");
        // one point short of a step: the spacing follows the count, as `Math.max(1, n - 1)` does
        assert_eq!(line_d(0.0, 10.0, &[1.04, 2.06]), "M0 1L10 2.1");
        assert_eq!(
            band_d(0.0, 100.0, &[10.0, 20.0], &[30.0, 40.0]),
            "M0 10L100 20L100 40L0 30Z"
        );
        assert_eq!(
            dash_line(0.0, 0.0, 30.0, 0.0, 10.0, 5.0),
            "M0 0L10 0M15 0L25 0"
        );
        assert_eq!(dash_line(5.0, 5.0, 5.0, 5.0, 10.0, 5.0), "");
    }

    /// The trend's curve, pinned against the script's own samples (node, `monoFn` in analytics-usage.mjs).
    #[test]
    fn the_monotone_curve_is_the_scripts_own() {
        let f = MonoFn::new(&[0.0, 1.0, 2.0, 3.0], &[0.0, 10.0, 10.0, 0.0]).expect("four nodes");
        for (x, want) in [
            (-1.0, 0.0),
            (0.0, 0.0),
            (0.25, 2.96875),
            (0.5, 6.25),
            (0.75, 8.90625),
            (1.0, 10.0),
            (1.5, 10.0),
            (2.0, 10.0),
            (2.5, 6.25),
            (3.0, 0.0),
            (4.0, 0.0),
        ] {
            assert_eq!(f.at(x), want, "at {x}");
        }
        let g = MonoFn::new(&[0.0, 10.0], &[-5.0, 5.0]).expect("two nodes");
        for (x, want) in [(0.0, -5.0), (2.5, -2.5), (5.0, 0.0), (10.0, 5.0)] {
            assert_eq!(g.at(x), want, "two nodes at {x}");
        }
        // one node is a constant; the curve never leaves its neighbours' band
        let h = MonoFn::new(&[3.0], &[7.0]).expect("one node");
        assert_eq!(h.at(3.0), 7.0);
        let flat = MonoFn::new(&[0.0, 1.0], &[10.0, 10.0]).expect("flat pair");
        assert_eq!(flat.at(0.5), 10.0);
        // a turn flattens its tangent: the average of the two slopes would read 7.25 here, not 7
        let wobble = MonoFn::new(&[0.0, 1.0, 2.0, 3.0], &[0.0, 10.0, 4.0, 10.0]).expect("wobble");
        for (x, want) in [(0.5, 6.25), (1.5, 7.0), (2.5, 6.25)] {
            assert_eq!(wobble.at(x), want, "wobble at {x}");
        }
        // two nodes at the same x get the script's hair of width (1e-6), so the sample stays finite
        let dup = MonoFn::new(&[0.0, 0.0, 1.0], &[0.0, 5.0, 10.0]).expect("duplicate x");
        for (x, want) in [
            (0.25, 7.656243671898203),
            (0.5, 8.749994375020623),
            (0.75, 9.218747890632734),
        ] {
            assert_eq!(dup.at(x), want, "duplicate x at {x}");
        }
        assert!(MonoFn::new(&[0.0], &[] as &[f64]).is_none());
        assert!(MonoFn::new(&[0.0, 1.0], &[1.0]).is_none());
    }

    /// The dashed paths, pinned against the script's own strings (node, `dashPolyline`/`dashedRect`).
    #[test]
    fn dashed_paths_are_the_scripts_own() {
        assert_eq!(
            dash_polyline(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)], &[]),
            "M0 0L10 0L10 10"
        );
        assert_eq!(
            dash_polyline(&[(0.0, 0.0), (10.0, 0.0)], &[3.0, 3.0]),
            "M0 0L3 0M6 0L9 0"
        );
        // a knee starts a new dash only where the pattern turns the pen back on
        assert_eq!(
            dash_polyline(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)], &[4.0, 2.0]),
            "M0 0L4 0M6 0L10 0M10 2L10 6M10 8L10 10"
        );
        let rect = dashed_rect(40.0, 20.0, 4.0);
        assert!(
            rect.starts_with("M4.5 0.5L7.5 0.5M10.5 0.5L13.5 0.5"),
            "{rect}"
        );
        assert!(rect.ends_with("M3.5 0.7L4.5 0.5"), "{rect}");
        // the script's own string has nineteen dashes
        assert_eq!(rect.matches('M').count(), 19, "{rect}");
        let small = dashed_rect(6.0, 6.0, 2.0);
        assert!(small.starts_with("M2.5 0.5L3.5 0.5L4.3 0.7"), "{small}");
        assert!(small.ends_with("L0.5 2.5L0.7 1.7L1.1 1.1L1.1 1"), "{small}");
    }

    /// Rounded to a tenth by `Math.round`: halves go up, and a negative half goes to zero, never down.
    #[test]
    fn coordinates_round_by_javascripts_rule() {
        assert_eq!(pt(0.0), "0");
        assert_eq!(pt(-0.0), "0");
        assert_eq!(pt(0.05), "0.1");
        assert_eq!(pt(-0.05), "0");
        assert_eq!(pt(1.25), "1.3");
        assert_eq!(pt(-1.25), "-1.2");
        assert_eq!(pt(12.34), "12.3");
    }
}
