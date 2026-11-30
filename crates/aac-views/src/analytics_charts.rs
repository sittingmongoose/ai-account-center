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
