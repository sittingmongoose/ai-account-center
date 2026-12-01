//! The Analytics quota row's focus chart: `analytics-quota.mjs`'s `focusChart` — the observed history and the
//! forecast to each window's reset, in pixels, with every label placed in the first free box (or dropped) and the
//! hover stops packed into a per-column lookup.
//!
//! The chart is the script's own geometry: the observed half is 70% of the plot, the forecast starts after an 18 px
//! gap, a reset is never bridged, and a projection is drawn only where the recent pace supports one. Coordinates are
//! rounded to a tenth by `Math.round` and spelled by `String(x)`, so the paths are byte-identical to the page's.

use crate::analytics_accounts::{self, Account, QuotaWindow};
use crate::analytics_charts::{dash_line, dash_polyline};
use crate::analytics_quota::{self, Projection, Sample};
use crate::analytics_quota_view::{Ctx, window_shape};
use crate::analytics_spark;
use crate::analytics_time::{self, D, H};
use crate::analytics_view;
use crate::js::{self, R, Zone};
use aac_num::{ecma, intl};
use serde_json::{Value, json};

/// The focus plot's padding, px (`FOCUS_PAD`).
pub const PAD: (f64, f64, f64, f64) = (50.0, 18.0, 28.0, 30.0);
/// Martian Mono's advance at 11 px (`MONO_ADVANCE`): a label's box is its characters times this.
pub const MONO_ADVANCE: f64 = 7.15;
/// The three dash patterns, by series index mod 3 (`DASHES`).
const DASHES: [&[f64]; 3] = [&[], &[9.0, 4.0], &[9.0, 3.0, 2.0, 3.0]];
/// Two readings whose resets are further apart than this are different reset periods.
const RESET_APART_MS: i64 = 10 * 60_000;
/// The vertical pitch between two end labels (`LH`).
const LH: f64 = 16.0;
/// How far a placed label keeps the next one off it (`CLEAR`).
const CLEAR: f64 = 2.5;

/// A box in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Box2 {
    x0: f64,
    x1: f64,
    y0: f64,
    y1: f64,
}

impl Box2 {
    fn hits(&self, b: &Box2) -> bool {
        self.x0 < b.x1 && self.x1 > b.x0 && self.y0 < b.y1 && self.y1 > b.y0
    }
    fn inside(&self, r: &Box2) -> bool {
        self.x0 >= r.x0 - 0.5
            && self.x1 <= r.x1 + 0.5
            && self.y0 >= r.y0 - 0.5
            && self.y1 <= r.y1 + 0.5
    }
}

/// A candidate label position (`{x, y, a}`, a: left/middle/end).
#[derive(Clone, Copy, Debug)]
struct Cand {
    x: f64,
    y: f64,
    middle: bool,
    end: bool,
}

/// One placed label (`labels[]`).
#[derive(Clone, Debug)]
struct Label {
    x: f64,
    y: f64,
    w: f64,
    text: String,
    color: String,
    shade: usize,
    plate: bool,
    px: f64,
    py: f64,
    pw: f64,
    ph: f64,
}

/// One drawn shape (`shapes[]`).
#[derive(Clone, Debug)]
struct Shape {
    d: String,
    stroke: String,
    fill: String,
    sw: f64,
    op: f64,
    shade: usize,
    round: bool,
    layer: usize,
}

/// One hover dot (`dots[]`).
#[derive(Clone, Copy, Debug)]
struct Dot {
    x: f64,
    y: f64,
    shade: usize,
    r: f64,
    fill: &'static str,
}

/// One series the chart draws.
#[derive(Clone, Debug)]
struct SeriesRef {
    account: usize,
    window: usize,
    shade: usize,
    dash: usize,
    width: f64,
    name: String,
    tag: String,
}

/// The label-placement state (`placed`, `obst`, `labels`).
struct Canvas {
    placed: Vec<Box2>,
    obst: Vec<Box2>,
    labels: Vec<Label>,
}

impl Canvas {
    fn new() -> Self {
        Canvas {
            placed: Vec::new(),
            obst: Vec::new(),
            labels: Vec::new(),
        }
    }
    fn seg(&mut self, x0: f64, y0: f64, x1: f64, y1: f64) {
        self.obst.push(Box2 {
            x0: x0.min(x1) - 1.5,
            x1: x0.max(x1) + 1.5,
            y0: y0.min(y1) - 1.5,
            y1: y0.max(y1) + 1.5,
        });
    }
    fn diag(&mut self, x0: f64, y0: f64, x1: f64, y1: f64) {
        let n = ((x1 - x0).hypot(y1 - y0) / 3.0).ceil().max(1.0) as usize;
        for k in 0..n {
            let (a, b) = (k as f64 / n as f64, (k + 1) as f64 / n as f64);
            self.seg(
                x0 + (x1 - x0) * a,
                y0 + (y1 - y0) * a,
                x0 + (x1 - x0) * b,
                y0 + (y1 - y0) * b,
            );
        }
    }
    fn placed_hits(&self, b: &Box2) -> bool {
        self.placed.iter().any(|p| p.hits(b))
    }
    fn obst_hits(&self, b: &Box2) -> bool {
        self.obst.iter().any(|p| p.hits(b))
    }
    /// `put`: the first candidate clear of labels and data lines, else one clear of labels only.
    #[allow(clippy::too_many_arguments)]
    fn put(
        &mut self,
        text: &str,
        cands: &[Cand],
        color: &str,
        region: &Box2,
        shade: usize,
        clear: f64,
        plate: bool,
    ) -> bool {
        let w = label_width(text);
        let boxes: Vec<(&Cand, Box2)> = cands
            .iter()
            .map(|c| (c, lbox(c.x, c.y, w, c.middle, c.end)))
            .filter(|(_, b)| b.inside(region))
            .collect();
        let pick = boxes
            .iter()
            .find(|(_, b)| !self.placed_hits(b) && !self.obst_hits(b))
            .or_else(|| boxes.iter().find(|(_, b)| !self.placed_hits(b)));
        let Some((c, b)) = pick else { return false };
        let keep = if clear > 0.0 {
            Box2 {
                x0: b.x0 - clear,
                x1: b.x1 + clear,
                y0: b.y0 - clear,
                y1: b.y1 + clear,
            }
        } else {
            *b
        };
        self.placed.push(keep);
        let x0 = if c.end {
            c.x - w
        } else if c.middle {
            c.x - w / 2.0
        } else {
            c.x
        };
        self.labels.push(Label {
            x: pt(x0),
            y: pt(c.y),
            w: pt(w),
            text: text.to_owned(),
            color: color.to_owned(),
            shade,
            plate,
            px: pt(b.x0),
            py: pt(b.y0),
            pw: pt(b.x1 - b.x0),
            ph: pt(b.y1 - b.y0),
        });
        true
    }
}

/// `s.length * MONO_ADVANCE` (the script counts UTF-16 code units).
fn label_width(text: &str) -> f64 {
    js::utf16_len(text) as f64 * MONO_ADVANCE
}

/// `lbox(x, y, w, a)`: the label's own box, 3 px of air on each side.
fn lbox(x: f64, y: f64, w: f64, middle: bool, end: bool) -> Box2 {
    let x0 = if end {
        x - w
    } else if middle {
        x - w / 2.0
    } else {
        x
    };
    Box2 {
        x0: x0 - 3.0,
        x1: x0 + w + 3.0,
        y0: y - 10.0,
        y1: y + 3.0,
    }
}

/// A coordinate as the paths spell it: to a tenth by `Math.round`, then `String(x)`.
fn pt(v: f64) -> f64 {
    ecma::math_round(v * 10.0) / 10.0
}

/// The text of a coordinate.
fn pt_text(v: f64) -> String {
    ecma::to_string(pt(v))
}

/// `fullName(provider, w)`.
fn full_name(provider: &str, w: &QuotaWindow) -> R<String> {
    if provider == "antigravity" {
        return Ok(crate::home::windows::antigravity_window_label(
            &crate::home::windows::stand_in(w.raw.as_object().expect("a window object")),
        ));
    }
    if w.scoped {
        return Ok(format!(
            "{} weekly",
            crate::home::windows::scoped_model_label(&crate::home::windows::stand_in(
                w.raw.as_object().expect("a window object")
            ))?
        ));
    }
    if provider == "codex" {
        let mapped = match w.label.as_str() {
            "week" => Some("Weekly"),
            "5h" => Some("5-hour"),
            _ => None,
        };
        return Ok(mapped
            .map(str::to_owned)
            .or_else(|| (!w.label.is_empty()).then(|| w.label.clone()))
            .unwrap_or_else(|| w.short.clone()));
    }
    if provider == "claude" && w.label == "Five-hour usage" {
        return Ok("5-hour usage".to_owned());
    }
    Ok(if !w.label.is_empty() {
        w.label.clone()
    } else {
        w.short.clone()
    })
}

/// `tagOf`: the part of an email before the `@`.
fn tag_of(email: &str) -> String {
    email.split('@').next().unwrap_or("").to_owned()
}

/// `Math.max(100, …)`: the readings and the current values the chart's y axis covers.
fn max_y(values: impl Iterator<Item = f64>) -> f64 {
    values.fold(100.0_f64, f64::max)
}

/// `Math.round(t / H) * H` for the forecast's hourly stops.
fn hour_of(t: f64) -> i64 {
    (ecma::math_round(t / H as f64) * H as f64) as i64
}

/// One line-building state while walking a series' history (`polys`, `poly`, `cx`, `cy`).
struct Pen {
    polys: Vec<Vec<(f64, f64)>>,
    poly: Vec<(f64, f64)>,
    cx: Option<f64>,
    cy: f64,
}

impl Pen {
    fn new() -> Self {
        Pen {
            polys: Vec::new(),
            poly: Vec::new(),
            cx: None,
            cy: 0.0,
        }
    }
    fn m_to(&mut self, x: f64, y: f64) {
        self.poly = vec![(x, y)];
        self.polys.push(self.poly.clone());
        self.cx = Some(x);
        self.cy = y;
    }
    fn sync(&mut self) {
        if let Some(last) = self.polys.last_mut() {
            *last = self.poly.clone();
        }
    }
    fn h_to(&mut self, x: f64, canvas: &mut Canvas) {
        if let Some(px) = self.cx {
            canvas.seg(px, self.cy, x, self.cy);
        }
        self.poly.push((x, self.cy));
        self.cx = Some(x);
        self.sync();
    }
    fn v_to(&mut self, y: f64, canvas: &mut Canvas) {
        if let Some(px) = self.cx {
            canvas.seg(px, self.cy, px, y);
            self.poly.push((px, y));
            self.cy = y;
            self.sync();
        }
    }
}

/// `focusChart`: one account's chart, its geometry and every word it draws.
#[allow(clippy::too_many_lines, clippy::collapsible_if)]
pub fn focus_chart(
    payload: &Value,
    accounts: &[Account],
    account: &Account,
    ctx: &Ctx,
    zone: &Zone,
    style: intl::Style,
) -> R<Value> {
    let now = ctx.now;
    let w = ctx
        .focus_width
        .filter(|w| w.is_finite())
        .map_or(1200.0, |w| w.max(320.0));
    let h = ctx
        .focus_height
        .filter(|h| h.is_finite())
        .map_or(270.0, |h| h.max(160.0));
    let (pl, pr, ptop, pb) = PAD;
    let plot_w = w - pl - pr;
    let plot_h = h - ptop - pb;
    let obs_w = ecma::math_round(plot_w * 0.7);
    let gap = 18.0;
    let obs_end = pl + obs_w;
    let f_start = pl + obs_w + gap;
    let hist = analytics_accounts::history_start(payload, now)?;
    let t0 = (now - 7 * D).max(hist - 20 * 60_000);
    let t1 = now;
    let prim = account.main().map(|w| w.key.clone());
    let peers: Vec<&Account> = accounts
        .iter()
        .filter(|a| a.provider == account.provider)
        .filter(|a| {
            account.provider != "cursor"
                || prim
                    .as_ref()
                    .is_some_and(|key| a.windows.iter().any(|w| w.meter && &w.key == key))
        })
        .collect();
    let comparable = peers.len() > 1;
    let cmp = ctx.compare.contains(&account.id) && comparable;
    let index_of = |a: &Account| {
        accounts
            .iter()
            .position(|x| x.id == a.id)
            .expect("a known account")
    };
    let mut series: Vec<SeriesRef> = Vec::new();
    if cmp {
        if let Some(key) = &prim {
            let tags: Vec<String> = peers.iter().map(|a| tag_of(&a.email)).collect();
            for (i, peer) in peers.iter().enumerate() {
                let chosen = peer
                    .windows
                    .iter()
                    .position(|w| w.meter && &w.key == key)
                    .or_else(|| {
                        if ["cursor", "antigravity"].contains(&account.provider.as_str()) {
                            None
                        } else {
                            let period = account
                                .windows
                                .iter()
                                .find(|p| &p.key == key)
                                .map(|p| p.period);
                            peer.windows
                                .iter()
                                .position(|w| w.meter && !w.scoped && Some(w.period) == period)
                        }
                    });
                if let Some(window) = chosen {
                    let name = if tags.iter().filter(|t| *t == &tags[i]).count() > 1 {
                        peer.email.clone()
                    } else {
                        tags[i].clone()
                    };
                    series.push(SeriesRef {
                        account: index_of(peer),
                        window,
                        shade: i.min(2),
                        dash: i % 3,
                        width: if peer.id == account.id { 2.4 } else { 1.9 },
                        name: name.clone(),
                        tag: name,
                    });
                }
            }
        }
    } else {
        let refs = analytics_accounts::focus_windows(accounts, index_of(account));
        for (i, f) in refs.iter().enumerate() {
            let win = &accounts[f.account].windows[f.window];
            let labelled = win
                .raw
                .get("label")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty());
            let name = if account.provider == "antigravity" || labelled {
                full_name(&account.provider, win)?
            } else {
                win.short.clone()
            };
            series.push(SeriesRef {
                account: f.account,
                window: f.window,
                shade: i.min(2),
                dash: i % 3,
                width: if prim.as_ref().is_some_and(|p| &win.key == p) {
                    2.4
                } else {
                    1.9
                },
                name,
                tag: win.short.clone(),
            });
        }
        if account.provider != "antigravity" {
            series.sort_by_key(|s| {
                prim.as_ref()
                    .is_some_and(|p| &accounts[s.account].windows[s.window].key == p)
                    as u8
            });
        }
    }
    let provider_label = analytics_quota::quota_providers()
        .into_iter()
        .find(|(id, _)| *id == account.provider)
        .map(|(_, label)| label)
        .unwrap_or(account.provider.as_str());
    let mut base = json!({
        "id": account.id,
        "provider": account.provider,
        "w": w,
        "h": h,
        "comparable": comparable,
        "compare": cmp,
        "cmpLabel": if comparable {
            format!(
                "Compare {} across {provider_label} accounts",
                account.main().map(|w| w.short.to_lowercase()).unwrap_or_default()
            )
        } else {
            String::new()
        },
    });
    if series.is_empty() {
        base["empty"] = json!("No usage windows to chart.");
        for key in ["shapes", "labels", "dots", "legend", "stops", "lut"] {
            base[key] = json!([]);
        }
        base["foot"] = json!("");
        return Ok(base);
    }
    let bounds = if account.provider == "antigravity" {
        analytics_accounts::range_bounds(payload, now)?
    } else {
        (None, None)
    };
    let histories: Vec<Vec<Sample>> = series
        .iter()
        .map(|s| {
            let a = &accounts[s.account];
            let all = analytics_quota::history_of(
                &analytics_accounts::series(a.analytics.as_ref()),
                &a.windows[s.window].key,
            );
            all.into_iter()
                .filter(|p| {
                    bounds.0.is_none_or(|from| p.t >= from) && bounds.1.is_none_or(|to| p.t <= to)
                })
                .collect()
        })
        .collect();
    let projections: Vec<Projection> = series
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let a = &accounts[s.account];
            analytics_quota::project(
                &window_shape(&a.windows[s.window]),
                now,
                &histories[i],
                zone,
                style,
            )
        })
        .collect();
    let reset_max = series
        .iter()
        .map(|s| accounts[s.account].windows[s.window].reset_at.unwrap_or(0))
        .fold(now + 6 * H, i64::max);
    let tf0 = now;
    let tf1 = reset_max.min(now + 32 * D);
    let xo = |t: i64| pl + (t - t0) as f64 / (t1 - t0) as f64 * obs_w;
    let xf = |t: i64| f_start + (t - tf0) as f64 / (tf1 - tf0) as f64 * (plot_w - obs_w - gap);
    let ymax = max_y(
        series
            .iter()
            .enumerate()
            .flat_map(|(i, _)| {
                histories[i]
                    .iter()
                    .filter(|p| p.t >= t0)
                    .map(|p| p.v.unwrap_or(0.0))
            })
            .chain(
                series
                    .iter()
                    .map(|s| accounts[s.account].windows[s.window].used.unwrap_or(0.0)),
            ),
    );
    let y = |v: f64| ptop + plot_h - v / ymax * plot_h;
    let ticks: Vec<f64> = [0.0, 25.0, 50.0, 75.0, 100.0]
        .into_iter()
        .filter(|v| *v <= ymax)
        .collect();
    let mut canvas = Canvas::new();
    let mut shapes: Vec<Shape> = Vec::new();
    let mut dots: Vec<Dot> = Vec::new();
    let plot = Box2 {
        x0: pl + 1.0,
        x1: pl + plot_w - 1.0,
        y0: ptop + 1.0,
        y1: ptop + plot_h - 1.0,
    };
    let obs = Box2 {
        x1: obs_end - 2.0,
        ..plot
    };
    let fc = Box2 {
        x0: f_start + 1.0,
        ..plot
    };
    let top = Box2 {
        x0: 0.0,
        x1: w - 2.0,
        y0: 0.0,
        y1: ptop - 2.0,
    };
    let bot = Box2 {
        x0: 0.0,
        x1: w - 2.0,
        y0: ptop + plot_h + 2.0,
        y1: h,
    };
    let mut shape = |d: String,
                     stroke: &str,
                     fill: &str,
                     sw: f64,
                     op: f64,
                     shade: usize,
                     round: bool,
                     layer: usize| {
        if !d.is_empty() {
            shapes.push(Shape {
                d,
                stroke: stroke.to_owned(),
                fill: fill.to_owned(),
                sw,
                op,
                shade,
                round,
                layer,
            });
        }
    };
    shape(
        format!(
            "M{} {}H{}V{}H{}Z",
            pt_text(f_start),
            pt_text(ptop),
            pt_text(pl + plot_w),
            pt_text(ptop + plot_h),
            pt_text(f_start)
        ),
        "",
        "paper-2",
        0.0,
        1.0,
        0,
        false,
        0,
    );
    let mut grid = String::new();
    let mut base0 = String::new();
    for v in &ticks {
        let yy = pt(y(*v));
        if *v == 0.0 {
            base0.push_str(&format!(
                "M{} {}H{}",
                pt_text(pl),
                pt_text(yy),
                pt_text(pl + plot_w)
            ));
        } else if *v == 100.0 {
            grid.push_str(&dash_line(pl, yy, pl + plot_w, yy, 4.0, 3.0));
        } else {
            grid.push_str(&format!(
                "M{} {}H{}",
                pt_text(pl),
                pt_text(yy),
                pt_text(pl + plot_w)
            ));
        }
        canvas.put(
            &format!("{}%", ecma::to_string(*v)),
            &[Cand {
                x: pl - 8.0,
                y: y(*v) + 4.0,
                middle: false,
                end: true,
            }],
            "ink-3",
            &Box2 {
                x0: 0.0,
                x1: pl,
                y0: 0.0,
                y1: h,
            },
            0,
            0.0,
            false,
        );
    }
    shape(
        format!(
            "M{} {}H{}",
            pt_text(pl),
            pt_text(pt(y(80.0))),
            pt_text(pl + plot_w)
        ),
        "warn",
        "",
        1.0,
        0.45,
        0,
        false,
        0,
    );
    shape(
        format!(
            "M{} {}H{}",
            pt_text(pl),
            pt_text(pt(y(95.0))),
            pt_text(pl + plot_w)
        ),
        "crit",
        "",
        1.0,
        0.45,
        0,
        false,
        0,
    );
    // x axis: hour ticks in the observed half, day ticks in the forecast
    let span = t1 - t0;
    let step_h: i64 = if span > 5 * D {
        24
    } else if span > 2 * D {
        12
    } else if span > 20 * H {
        4
    } else if span > 8 * H {
        2
    } else {
        1
    };
    let first = analytics_time::next_bucket(
        zone,
        analytics_time::bucket_start(zone, t0, H).ok_or(js::Decline("zone"))?,
        H,
    )
    .ok_or(js::Decline("zone"))?;
    let bx = obs_end + gap / 2.0;
    canvas.placed.push(Box2 {
        x0: bx - 7.0,
        x1: bx + 7.0,
        y0: ptop + plot_h - 5.0,
        y1: ptop + plot_h + 8.0,
    });
    let mut t = first;
    while t < t1 {
        if analytics_time::hour(zone, t).ok_or(js::Decline("zone"))? % step_h == 0 {
            let xx = xo(t);
            if xx >= pl + 30.0 && xx <= obs_end - 30.0 {
                grid.push_str(&format!(
                    "M{} {}V{}",
                    pt_text(xx),
                    pt_text(ptop),
                    pt_text(ptop + plot_h)
                ));
                let label = if step_h >= 24 {
                    analytics_view::md_txt(zone, t).ok_or(js::Decline("locale"))?
                } else {
                    analytics_view::hour_txt(zone, style, t).ok_or(js::Decline("locale"))?
                };
                canvas.put(
                    &label,
                    &[Cand {
                        x: xx,
                        y: h - 10.0,
                        middle: true,
                        end: false,
                    }],
                    "ink-3",
                    &bot,
                    0,
                    0.0,
                    false,
                );
            }
        }
        t += H;
    }
    let fd = analytics_time::add_days(zone, now, 1).ok_or(js::Decline("zone"))?;
    let f_span_d = (tf1 - tf0) as f64 / D as f64;
    let f_step = if f_span_d > 14.0 {
        7
    } else if f_span_d > 6.0 {
        2
    } else {
        1
    };
    let mut fgrid = String::new();
    let mut day = fd;
    let mut k = 0;
    while day < tf1 {
        if k % f_step == 0 {
            let xx = xf(day);
            if xx <= pl + plot_w - 24.0 && xx >= f_start + 24.0 {
                fgrid.push_str(&dash_line(xx, ptop, xx, ptop + plot_h, 2.0, 3.0));
                canvas.put(
                    &analytics_view::md_txt(zone, day).ok_or(js::Decline("locale"))?,
                    &[Cand {
                        x: xx,
                        y: h - 10.0,
                        middle: true,
                        end: false,
                    }],
                    "ink-3",
                    &bot,
                    0,
                    0.0,
                    false,
                );
            }
        }
        day = analytics_time::add_days(zone, day, 1).ok_or(js::Decline("zone"))?;
        k += 1;
    }
    shape(grid + &fgrid, "grid", "", 1.0, 1.0, 0, false, 0);
    shape(base0, "rule-strong", "", 1.0, 1.0, 0, false, 0);
    let mut marks = String::new();
    let mut marks_seen: Vec<String> = Vec::new();
    let mut foreground: Vec<Shape> = vec![
        Shape {
            d: format!(
                "M{} {}l4 -10M{} {}l4 -10",
                pt_text(bx - 5.0),
                pt_text(ptop + plot_h + 6.0),
                pt_text(bx + 1.0),
                pt_text(ptop + plot_h + 6.0)
            ),
            stroke: "ink-3".into(),
            fill: String::new(),
            sw: 1.25,
            op: 1.0,
            shade: 0,
            round: false,
            layer: 2,
        },
        Shape {
            d: format!(
                "M{} {}V{}",
                pt_text(obs_end),
                pt_text(ptop - 6.0),
                pt_text(ptop + plot_h)
            ),
            stroke: "ink-2".into(),
            fill: String::new(),
            sw: 1.0,
            op: 1.0,
            shade: 0,
            round: false,
            layer: 2,
        },
    ];
    canvas.seg(obs_end, ptop - 6.0, obs_end, ptop + plot_h);
    let mut ends: Vec<(f64, usize, f64)> = Vec::new();
    let mut resets_at: Vec<(f64, i64)> = Vec::new();
    let mut runouts: Vec<(f64, i64)> = Vec::new();
    let mut lines: Vec<Shape> = Vec::new();
    let mut legend: Vec<Value> = Vec::new();
    for (si, s) in series.iter().enumerate() {
        let hist: Vec<Sample> = histories[si]
            .iter()
            .copied()
            .filter(|p| p.t >= t0)
            .collect();
        let mut pen = Pen::new();
        let mut prev: Option<Sample> = None;
        for p in &hist {
            let Some(v) = p.v else {
                if let Some(prev) = prev {
                    let at = prev.reset.map_or(p.t, |reset| prev.t.max(p.t.min(reset)));
                    pen.h_to(xo(at), &mut canvas);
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
            if brk {
                let reset = prev.and_then(|p| p.reset).expect("the break is a reset");
                let rx = xo(reset);
                pen.h_to(rx, &mut canvas);
                let key = format!("{}", ecma::math_round(rx) as i64);
                if !marks_seen.contains(&key) {
                    marks_seen.push(key);
                    marks.push_str(&dash_line(rx, ptop, rx, ptop + plot_h, 3.0, 3.0));
                    canvas.seg(rx, ptop, rx, ptop + plot_h);
                    resets_at.push((rx, reset));
                }
                pen.m_to(rx, y(v));
                pen.h_to(xo(p.t), &mut canvas);
            } else if prev.is_none() {
                pen.m_to(xo(p.t), y(v));
            } else {
                pen.h_to(xo(p.t), &mut canvas);
                pen.v_to(y(v), &mut canvas);
            }
            prev = Some(*p);
        }
        let cur = accounts[s.account].windows[s.window]
            .used
            .filter(|v| v.is_finite());
        if let Some(prev) = prev {
            let at = if cur.is_some() {
                now
            } else if let Some(reset) = prev.reset.filter(|reset| *reset <= now) {
                prev.t.max(reset)
            } else {
                prev.t
            };
            pen.h_to(xo(at), &mut canvas);
            if let Some(c) = cur
                && c != prev.v.unwrap_or(f64::NAN)
            {
                pen.v_to(y(c), &mut canvas);
            }
        }
        let d: String = pen
            .polys
            .iter()
            .map(|pl| dash_polyline(pl, DASHES[s.dash]))
            .collect();
        lines.push(Shape {
            d,
            stroke: "series".into(),
            fill: String::new(),
            sw: s.width,
            op: 1.0,
            shade: s.shade,
            round: false,
            layer: 1,
        });
        if let Some(c) = cur {
            dots.push(Dot {
                x: pt(xo(now)),
                y: pt(y(c)),
                shade: s.shade,
                r: 3.5,
                fill: "paper",
            });
            canvas.obst.push(Box2 {
                x0: xo(now) - 5.0,
                x1: xo(now) + 5.0,
                y0: y(c) - 5.0,
                y1: y(c) + 5.0,
            });
            ends.push((y(c), si, c));
        }
        let pr = &projections[si];
        if let Some(reset) = accounts[s.account].windows[s.window]
            .reset_at
            .filter(|r| *r > now)
        {
            if let Some(c) = cur {
                if reset <= tf1 + 1 {
                    let rxf = xf(reset);
                    let key = format!("f{}", ecma::math_round(rxf) as i64);
                    if !marks_seen.contains(&key) {
                        marks_seen.push(key);
                        marks.push_str(&dash_line(rxf, ptop, rxf, ptop + plot_h, 3.0, 3.0));
                        canvas.seg(rxf, ptop, rxf, ptop + plot_h);
                    }
                    match pr.kind {
                        "runout" => {
                            if let Some(at) = pr.at {
                                let xr = xf(at);
                                foreground.push(Shape {
                                    d: dash_line(xf(now), y(c), xr, y(100.0), 1.5, 4.0),
                                    stroke: "series".into(),
                                    fill: String::new(),
                                    sw: 1.75,
                                    op: 1.0,
                                    shade: s.shade,
                                    round: true,
                                    layer: 2,
                                });
                                canvas.diag(xf(now), y(c), xr, y(100.0));
                                foreground.push(Shape {
                                    d: format!(
                                        "M{} {}l8 8m0 -8l-8 8",
                                        pt_text(xr - 4.0),
                                        pt_text(y(100.0) - 4.0)
                                    ),
                                    stroke: "crit".into(),
                                    fill: String::new(),
                                    sw: 1.75,
                                    op: 1.0,
                                    shade: 0,
                                    round: true,
                                    layer: 2,
                                });
                                canvas.obst.push(Box2 {
                                    x0: xr - 6.0,
                                    x1: xr + 6.0,
                                    y0: y(100.0) - 6.0,
                                    y1: y(100.0) + 6.0,
                                });
                                runouts.push((xr, at));
                            }
                        }
                        "ok" | "flat" => {
                            let end = 100.0_f64
                                .min(c + pr.rate.unwrap_or(0.0) * (reset - now) as f64 / H as f64);
                            foreground.push(Shape {
                                d: dash_line(xf(now), y(c), rxf, y(end), 1.5, 4.0),
                                stroke: "series".into(),
                                fill: String::new(),
                                sw: 1.75,
                                op: 1.0,
                                shade: s.shade,
                                round: true,
                                layer: 2,
                            });
                            canvas.diag(xf(now), y(c), rxf, y(end));
                            dots.push(Dot {
                                x: pt(rxf),
                                y: pt(y(end)),
                                shade: s.shade,
                                r: 3.0,
                                fill: "series",
                            });
                        }
                        "limit" => {
                            foreground.push(Shape {
                                d: dash_line(xf(now), y(c), rxf, y(c), 1.5, 4.0),
                                stroke: "crit".into(),
                                fill: String::new(),
                                sw: 1.75,
                                op: 1.0,
                                shade: 0,
                                round: true,
                                layer: 2,
                            });
                            canvas.seg(xf(now), y(c), rxf, y(c));
                        }
                        _ => {}
                    }
                }
            }
        }
        legend.push(json!({
            "name": s.name, "kind": "series", "shade": s.shade, "dash": s.dash, "width": s.width,
        }));
    }
    shape(marks, "ink-3", "", 1.0, 1.0, 0, false, 0);
    if account.provider == "antigravity" && !cmp {
        if let Some(first) = lines.first().cloned() {
            lines.remove(0);
            lines.push(first);
        }
    }
    shapes.extend(lines);
    shapes.extend(foreground);

    // ---- labels, in priority order ----
    let now_label = format!(
        "NOW {}",
        analytics_view::clock_txt(zone, style, now)
            .ok_or(js::Decline("locale"))?
            .to_uppercase()
    );
    canvas.put(
        &now_label,
        &[Cand {
            x: obs_end - 4.0,
            y: ptop - 10.0,
            middle: false,
            end: true,
        }],
        "ink-2",
        &top,
        0,
        0.0,
        false,
    );
    let placed_forecast = canvas.put(
        "FORECAST TO RESET",
        &[Cand {
            x: f_start + 6.0,
            y: ptop - 10.0,
            middle: false,
            end: false,
        }],
        "ink-3",
        // `{...TOP, x0: fStart}` is a new object, and the script's plate rule compares identity: the spread region
        // is plated even though its shape is TOP's.
        &Box2 { x0: f_start, ..top },
        0,
        0.0,
        true,
    );
    if !placed_forecast {
        canvas.put(
            "FORECAST",
            &[Cand {
                x: f_start + 6.0,
                y: ptop - 10.0,
                middle: false,
                end: false,
            }],
            "ink-3",
            &Box2 { x0: f_start, ..top },
            0,
            0.0,
            true,
        );
    }
    if series.len() > 1 && !ends.is_empty() {
        end_labels(
            &mut canvas,
            &mut ends,
            accounts,
            &series,
            &obs,
            &plot,
            plot_h,
            obs_end,
        )?;
    }
    for (x, at) in &runouts {
        let yr = y(100.0);
        let text = format!(
            "RUNS OUT {}",
            analytics_view::time_txt(zone, style, *at)
                .ok_or(js::Decline("locale"))?
                .to_uppercase()
        );
        let mut cands: Vec<Cand> = Vec::new();
        for dy in [20.0, 34.0, 48.0, 62.0, 76.0] {
            cands.push(Cand {
                x: *x,
                y: yr + dy,
                middle: true,
                end: false,
            });
            cands.push(Cand {
                x: x + 8.0,
                y: yr + dy,
                middle: false,
                end: false,
            });
            cands.push(Cand {
                x: fc.x1 - 4.0,
                y: yr + dy,
                middle: false,
                end: true,
            });
            cands.push(Cand {
                x: x - 8.0,
                y: yr + dy,
                middle: false,
                end: true,
            });
        }
        cands.push(Cand {
            x: *x,
            y: yr - 9.0,
            middle: true,
            end: false,
        });
        cands.push(Cand {
            x: fc.x1 - 4.0,
            y: yr - 9.0,
            middle: false,
            end: true,
        });
        canvas.put(&text, &cands, "crit-text", &fc, 0, 0.0, true);
    }
    for (x, at) in &resets_at {
        let text = format!(
            "RESET {}",
            analytics_view::clock_txt(zone, style, *at)
                .ok_or(js::Decline("locale"))?
                .to_uppercase()
        );
        canvas.put(
            &text,
            &[
                Cand {
                    x: x + 5.0,
                    y: plot.y1 - 5.0,
                    middle: false,
                    end: false,
                },
                Cand {
                    x: x - 5.0,
                    y: plot.y1 - 5.0,
                    middle: false,
                    end: true,
                },
                Cand {
                    x: x + 5.0,
                    y: plot.y0 + 13.0,
                    middle: false,
                    end: false,
                },
                Cand {
                    x: x - 5.0,
                    y: plot.y0 + 13.0,
                    middle: false,
                    end: true,
                },
            ],
            "ink-3",
            &obs,
            0,
            0.0,
            true,
        );
    }
    legend.push(
        json!({ "name": "Projection", "kind": "proj", "shade": 0, "dash": 0, "width": 1.75 }),
    );

    // ---- hover stops ----
    let mut times: Vec<i64> = series
        .iter()
        .enumerate()
        .flat_map(|(i, _)| histories[i].iter().filter(|p| p.t >= t0).map(|p| p.t))
        .chain([now])
        .collect();
    times.sort_unstable();
    times.dedup();
    let value_at = |si: usize, t: i64, forecast: bool| -> R<Value> {
        if !forecast {
            if t >= now - 60_000 {
                return Ok(
                    match accounts[series[si].account].windows[series[si].window].used {
                        Some(v) => json!(v),
                        None => Value::Null,
                    },
                );
            }
            let h = &histories[si];
            // the last sample at or before `t`
            let mut lo = 0usize;
            let mut hi = h.len();
            while lo < hi {
                let mid = (lo + hi) / 2;
                if h[mid].t <= t {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            let p = lo.checked_sub(1).and_then(|i| h.get(i));
            return Ok(match p {
                Some(p) if p.reset.is_none_or(|reset| t < reset) => match p.v {
                    Some(v) => json!(v),
                    None => Value::Null,
                },
                _ => Value::Null,
            });
        }
        let pr = &projections[si];
        let Some(cur) = accounts[series[si].account].windows[series[si].window].used else {
            return Ok(Value::Null);
        };
        if accounts[series[si].account].windows[series[si].window]
            .reset_at
            .is_some_and(|reset| t >= reset)
        {
            return Ok(json!("reset"));
        }
        if pr.kind == "limit" {
            return Ok(json!(cur));
        }
        if let Some(rate) = pr.rate {
            return Ok(json!(
                100.0_f64.min(cur + rate * (t - now) as f64 / H as f64)
            ));
        }
        Ok(json!("nodata"))
    };
    let f_w = plot_w - obs_w - gap;
    let mut stops: Vec<Value> = Vec::new();
    let mut stop = |t: i64, x: f64, forecast: bool| -> R<()> {
        let mut rows: Vec<Value> = Vec::new();
        for (si, s) in series.iter().enumerate() {
            let v = value_at(si, t, forecast)?;
            let value = match &v {
                Value::String(word) if word == "reset" => "after reset".to_owned(),
                Value::String(word) if word == "nodata" => "too little data".to_owned(),
                Value::Number(_) => {
                    let n = v.as_f64().expect("a number");
                    // A forecast value is this composer's own arithmetic (a pace projected to the reset), not a
                    // reading the layer must prove first; an observed one still goes through the proven domain.
                    let text = if forecast {
                        js::nf2_any(n)?
                    } else {
                        js::nf2(n)?
                    };
                    format!("{text}%")
                }
                _ => "no reading".to_owned(),
            };
            rows.push(json!({ "name": s.name, "value": value, "shade": s.shade }));
        }
        let pv_index = if account.provider == "antigravity" && !cmp {
            0
        } else {
            series.len() - 1
        };
        let pv = value_at(pv_index, t, forecast)?;
        let time = format!(
            "{}{}",
            if forecast { "Projected · " } else { "" },
            analytics_view::time_txt(zone, style, t).ok_or(js::Decline("locale"))?
        )
        .to_uppercase();
        let dot_y = match pv.as_f64() {
            Some(v) => pt(y(v)),
            None => -1.0,
        };
        stops.push(json!({
            "x": pt(x),
            "time": time,
            "proj": forecast,
            "rows": rows,
            "dotY": dot_y,
        }));
        Ok(())
    };
    for t in &times {
        stop(*t, xo(*t), false)?;
    }
    let mut last_hour: Option<i64> = None;
    let mut px = 0.0_f64;
    while px <= f_w {
        let t =
            hour_of((tf0 as f64 + (px / f_w) * (tf1 - tf0) as f64).clamp(tf0 as f64, tf1 as f64));
        if Some(t) != last_hour {
            last_hour = Some(t);
            stop(t, xf(t), true)?;
        }
        px += 6.0;
    }
    let split = pl + obs_w + gap / 2.0;
    let mut lut: Vec<i64> = Vec::new();
    let mut c = 0usize;
    while (c as f64) * 4.0 <= w {
        let mx = c as f64 * 4.0;
        let use_forecast = mx > split && stops.iter().any(|s| s["proj"] == true);
        let mut best = -1_i64;
        let mut bd = f64::INFINITY;
        for (i, s) in stops.iter().enumerate() {
            let proj = s["proj"] == true;
            if proj != use_forecast {
                continue;
            }
            let x = s["x"].as_f64().unwrap_or(0.0);
            let dd = (x - mx).abs();
            if dd < bd {
                bd = dd;
                best = i as i64;
            }
        }
        lut.push(best);
        c += 1;
    }
    let main_key = analytics_quota::main_window_key("antigravity");
    let own_main_history = main_key.map(|key| {
        analytics_quota::history_of(&analytics_accounts::series(account.analytics.as_ref()), key)
    });
    let missing_t3 = account.provider == "antigravity"
        && !own_main_history
            .unwrap_or_default()
            .iter()
            .any(|p| p.t >= t0 && p.v.is_some());
    let foot = format!(
        "{}{}{}",
        if missing_t3 {
            format!("{}. ", analytics_spark::NO_T3_HISTORY)
        } else {
            String::new()
        },
        "Hourly snapshots; a gap is a missing reading, never zero. Dashed verticals mark resets; dotted lines carry the recent pace to the reset.",
        if cmp {
            " Overlay only: accounts are never added together."
        } else {
            ""
        }
    );
    Ok(json!({
        "id": account.id,
        "provider": account.provider,
        "w": w,
        "h": h,
        "comparable": comparable,
        "compare": cmp,
        "cmpLabel": base["cmpLabel"].clone(),
        "empty": "",
        "shapes": shapes.iter().map(shape_json).collect::<Vec<_>>(),
        "labels": canvas.labels.iter().map(label_json).collect::<Vec<_>>(),
        "dots": dots.iter().map(|d| json!({ "x": d.x, "y": d.y, "shade": d.shade, "r": d.r, "fill": d.fill })).collect::<Vec<_>>(),
        "legend": legend,
        "stops": stops,
        "lut": lut,
        "plot": { "l": pl, "t": ptop, "w": plot_w, "h": plot_h },
        "foot": foot,
    }))
}

/// The end labels: one column above each line's end, re-planned as a whole when the greedy places swap or drop one.
#[allow(clippy::too_many_arguments)]
fn end_labels(
    canvas: &mut Canvas,
    ends: &mut [(f64, usize, f64)],
    accounts: &[Account],
    series: &[SeriesRef],
    obs: &Box2,
    plot: &Box2,
    plot_h: f64,
    obs_end: f64,
) -> R<()> {
    let _ = accounts;
    let room = obs.x1 - obs.x0 - 11.5;
    let fit = |name: &str, value: &str| -> String {
        let full = format!("{name}{value}");
        if label_width(&full) <= room {
            return full;
        }
        let keep = (room / MONO_ADVANCE).floor() - js::utf16_len(value) as f64 - 1.0;
        if keep >= 4.0 {
            format!("{}…{value}", slice_utf16(name, keep.max(0.0) as usize))
        } else {
            full
        }
    };
    ends.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut ys: Vec<f64> = ends.iter().map(|e| e.0 - 5.0).collect();
    let lo = plot.y1 - 3.0;
    let hi = plot.y0 + 10.0;
    if let Some(first) = ys.first_mut() {
        *first = first.max(hi);
    }
    for n in 1..ys.len() {
        ys[n] = ys[n].max(ys[n - 1] + LH);
    }
    if let Some(last) = ys.last_mut() {
        *last = last.min(lo);
    }
    for n in (0..ys.len().saturating_sub(1)).rev() {
        ys[n] = ys[n].min(ys[n + 1] - LH);
    }
    let x = obs_end - 10.0;
    let texts: Vec<String> = ends
        .iter()
        .map(|(_, si, cur)| Ok(fit(&series[*si].tag, &format!(" {}%", js::nf2(*cur)?))))
        .collect::<R<Vec<_>>>()?;
    let before_labels = canvas.labels.len();
    let before_placed = canvas.placed.len();
    for (n, (_, si, _)) in ends.iter().enumerate() {
        let mut cands: Vec<Cand> = vec![0.0, LH, -LH]
            .into_iter()
            .map(|dy| Cand {
                x,
                y: ys[n] + dy,
                middle: false,
                end: true,
            })
            .collect();
        let wlabel = label_width(&texts[n]);
        let one_fits = cands.iter().any(|c| {
            let b = lbox(c.x, c.y, wlabel, c.middle, c.end);
            b.inside(obs) && !canvas.placed_hits(&b)
        });
        if !one_fits {
            let mut dy = 1.0_f64;
            while dy <= plot_h.ceil() {
                if (dy - LH).abs() > f64::EPSILON {
                    cands.push(Cand {
                        x,
                        y: ys[n] + dy,
                        middle: false,
                        end: true,
                    });
                    cands.push(Cand {
                        x,
                        y: ys[n] - dy,
                        middle: false,
                        end: true,
                    });
                }
                dy += 1.0;
            }
        }
        canvas.put(
            &texts[n],
            &cands,
            "series-ink",
            obs,
            series[*si].shade,
            CLEAR,
            true,
        );
    }
    let greedy: Vec<Label> = canvas.labels[before_labels..].to_vec();
    let ordered = greedy.windows(2).all(|pair| pair[0].y < pair[1].y);
    if greedy.len() >= ends.len() && ordered {
        return Ok(());
    }
    // Replan the column top-to-bottom: exact spacing is hard, a data line costs as much as a 10 px move.
    let greedy_placed = canvas.placed[before_placed..].to_vec();
    canvas.labels.truncate(before_labels);
    canvas.placed.truncate(before_placed);
    let first_y = hi.ceil();
    let last_y = lo.floor();
    let rows = (last_y - first_y) as usize + 1;
    if rows == 0 {
        canvas.labels.extend(greedy);
        canvas.placed.extend(greedy_placed);
        return Ok(());
    }
    let mut costs: Vec<Vec<f64>> = Vec::new();
    for (n, text) in texts.iter().enumerate() {
        let wlabel = label_width(text);
        let mut row = Vec::with_capacity(rows);
        for k in 0..rows {
            let yy = first_y + k as f64;
            let b = lbox(x, yy, wlabel, false, true);
            if !b.inside(obs) || canvas.placed_hits(&b) {
                row.push(f64::INFINITY);
            } else {
                let move_ = yy - ys[n];
                row.push(move_ * move_ + if canvas.obst_hits(&b) { 100.0 } else { 0.0 });
            }
        }
        costs.push(row);
    }
    let mut dp = costs[0].clone();
    let mut parents: Vec<Vec<i64>> = vec![Vec::new()];
    for row_costs in costs.iter().skip(1) {
        let mut best_before = vec![f64::INFINITY; rows];
        let mut best_at = vec![-1_i64; rows];
        let mut best = f64::INFINITY;
        let mut at = -1_i64;
        for k in 0..rows {
            if dp[k] < best {
                best = dp[k];
                at = k as i64;
            }
            best_before[k] = best;
            best_at[k] = at;
        }
        let mut next = vec![f64::INFINITY; rows];
        let mut parent = vec![-1_i64; rows];
        for k in (LH as usize)..rows {
            let before = k - LH as usize;
            if row_costs[k] < f64::INFINITY && best_before[before] < f64::INFINITY {
                next[k] = row_costs[k] + best_before[before];
                parent[k] = best_at[before];
            }
        }
        parents.push(parent);
        dp = next;
    }
    let mut total = f64::INFINITY;
    let mut at = -1_i64;
    for (k, cost) in dp.iter().enumerate() {
        if *cost < total {
            total = *cost;
            at = k as i64;
        }
    }
    if !total.is_finite() {
        canvas.labels.extend(greedy);
        canvas.placed.extend(greedy_placed);
        return Ok(());
    }
    let mut column = vec![0.0_f64; ends.len()];
    for n in (0..ends.len()).rev() {
        column[n] = first_y + at as f64;
        if n > 0 {
            at = parents[n][at as usize];
        }
    }
    for (n, yy) in column.iter().enumerate() {
        canvas.put(
            &texts[n],
            &[Cand {
                x,
                y: *yy,
                middle: false,
                end: true,
            }],
            "series-ink",
            obs,
            series[ends[n].1].shade,
            CLEAR,
            true,
        );
    }
    Ok(())
}

/// `String.prototype.slice(0, n)` over UTF-16 code units.
fn slice_utf16(text: &str, n: usize) -> String {
    let units: Vec<u16> = text.encode_utf16().take(n).collect();
    String::from_utf16_lossy(&units)
}

fn shape_json(s: &Shape) -> Value {
    json!({
        "d": s.d, "stroke": s.stroke, "fill": s.fill, "sw": s.sw, "op": s.op,
        "shade": s.shade, "round": s.round, "layer": s.layer,
    })
}

fn label_json(l: &Label) -> Value {
    json!({
        "x": l.x, "y": l.y, "w": l.w, "text": l.text, "color": l.color, "shade": l.shade,
        "plate": l.plate, "px": l.px, "py": l.py, "pw": l.pw, "ph": l.ph,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_box_is_three_pixels_wide_of_its_text() {
        let b = lbox(10.0, 20.0, 2.0 * MONO_ADVANCE, false, false);
        assert_eq!(b.x0, 10.0 - 3.0);
        assert_eq!(b.x1, 10.0 + 14.3 + 3.0);
        assert_eq!(b.y0, 10.0);
        assert_eq!(b.y1, 23.0);
    }

    #[test]
    fn the_end_of_a_series_is_where_the_next_sample_steps() {
        let mut canvas = Canvas::new();
        let mut pen = Pen::new();
        pen.m_to(0.0, 10.0);
        pen.h_to(5.0, &mut canvas);
        pen.v_to(20.0, &mut canvas);
        pen.h_to(9.0, &mut canvas);
        assert_eq!(
            pen.polys[0],
            vec![(0.0, 10.0), (5.0, 10.0), (5.0, 20.0), (9.0, 20.0)]
        );
    }
}
