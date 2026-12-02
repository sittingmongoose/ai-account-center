//! Analytics' page state and its pure rules, ported from `public/frame-analytics.mjs` (J-02a): the range and the
//! answer key it needs, the page's own actions and chart boxes, the poll cadence, the context the composer reads,
//! and the words of the freshness strip. No view is built here: the page's words, blocks and paths are the server's.

use crate::intl::{Wall, zoned_add_days, zoned_day_start, zoned_month_start};
use serde_json::{Map, Value, json};

/// The header and the chrome line are worded again this often while the page is shown.
pub const HEAD_EVERY_MS: f64 = 15_000.0;
/// The dashboard's refresh interval until its settings say otherwise.
pub const DEFAULT_INTERVAL_SECONDS: u32 = 60;
/// A burst of dashboard changes elsewhere in the frame is read once, this long after the last.
pub const SIDE_SETTLE_MS: f64 = 250.0;
/// A chart box the page reported is composed once, this long after the last box of a resize.
pub const LAYOUT_SETTLE_MS: f64 = 150.0;
/// The kept answers are written at most this often (and when the page leaves the screen).
pub const SAVE_EVERY_MS: f64 = 30_000.0;
/// Kept answers older than this are not drawn.
pub const SAVED_MAX_AGE_MS: f64 = 7.0 * 24.0 * 3_600_000.0;
/// What this browser keeps at most, in characters (localStorage holds about 5 million per site).
pub const SAVED_MAX_CHARS: usize = 2_500_000;
/// The served view's version this frame draws (ANALYTICS_VIEW_VERSION).
pub const ANALYTICS_VIEW_VERSION: u64 = 7;
/// A kept or served answer timed more than this ahead of this clock is from an earlier read (clocks can differ).
pub const FUTURE_SLACK_MS: f64 = 120_000.0;
/// A page holding an answer the server could not update reads again this soon.
pub const FAILED_RETRY_MS: f64 = 15_000.0;

const H: f64 = 3_600_000.0;
const D: f64 = 24.0 * H;

/// The page's range presets, in the header's order.
pub const RANGES: [(&str, &str); 6] = [
    ("24h", "24H"),
    ("7d", "7D"),
    ("30d", "30D"),
    ("90d", "90D"),
    ("month", "Month"),
    ("all", "All"),
];
/// The quota providers a group may be collapsed for (the table's order).
pub const QUOTA_PROVIDERS: [&str; 10] = [
    "claude",
    "codex",
    "antigravity",
    "cursor",
    "muse",
    "kimi-code",
    "qwen",
    "zai",
    "opencode-go",
    "mistral",
];

/// A JavaScript number as `JSON.stringify` writes it: whole numbers without a fraction, NaN and infinities as null.
pub fn num(value: f64) -> Value {
    if !value.is_finite() {
        Value::Null
    } else if value.fract() == 0.0 && value.abs() < 9.0e15 {
        json!(value as i64)
    } else {
        json!(value)
    }
}

/// A JavaScript number as `String(n)` writes it, for the few words built here.
pub fn js_text(value: f64) -> String {
    if value.is_nan() {
        "NaN".into()
    } else if value.is_infinite() {
        if value > 0.0 {
            "Infinity".into()
        } else {
            "-Infinity".into()
        }
    } else if value.fract() == 0.0 && value.abs() < 1e21 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

/// JavaScript truthiness of a JSON value.
pub fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|v| v != 0.0 && !v.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// A finite number, as `typeof v === 'number' && Number.isFinite(v)` reads it.
pub fn finite(value: Option<&Value>) -> Option<f64> {
    value.and_then(Value::as_f64).filter(|v| v.is_finite())
}

/// One chart box the page reported (`analytics-layout`). `None` fields are the ones never reported.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    pub w: Option<f64>,
    pub h: Option<f64>,
    pub cell_w: Option<f64>,
}

impl Size {
    fn json(&self) -> Value {
        let mut map = Map::new();
        if let Some(w) = self.w {
            map.insert("w".into(), num(w));
        }
        if let Some(h) = self.h {
            map.insert("h".into(), num(h));
        }
        if let Some(c) = self.cell_w {
            map.insert("cellW".into(), num(c));
        }
        Value::Object(map)
    }
}

/// The chart boxes reported by the page's layout: the charts are laid out in these pixels.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sizes {
    pub trend: Option<Size>,
    pub daily: Option<Size>,
    pub heat: Option<Size>,
    pub focus: Option<Size>,
}

impl Sizes {
    /// `JSON.stringify(page.sizes)`'s content (the kit compares the reported boxes with the composed ones).
    pub fn json(&self) -> Value {
        let one = |s: &Option<Size>| s.as_ref().map(Size::json).unwrap_or(Value::Null);
        json!({ "trend": one(&self.trend), "daily": one(&self.daily), "heat": one(&self.heat), "focus": one(&self.focus) })
    }

    fn slot(&mut self, kind: &str) -> Option<&mut Option<Size>> {
        match kind {
            "trend" => Some(&mut self.trend),
            "daily" => Some(&mut self.daily),
            "heat" => Some(&mut self.heat),
            "focus" => Some(&mut self.focus),
            _ => None,
        }
    }
}

/// The page state (version 3): every number and label is computed by the server from the answer with it. The sets
/// keep insertion order, as JavaScript's `Set` does.
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub range: String,
    pub from: Option<f64>,
    pub to: Option<f64>,
    pub prov: String,
    pub split: bool,
    pub cache: bool,
    pub donut: String,
    pub heat: String,
    pub cbm_sort: String,
    pub open: Vec<String>,
    pub compare: Vec<String>,
    pub collapsed: Vec<String>,
    /// The donut legend groups that are open (`_other`: the models under 1%; `_undrawn`: by cost, no arc).
    pub donut_open: Vec<String>,
    pub sizes: Sizes,
}

impl Default for Page {
    fn default() -> Self {
        Page {
            range: "7d".into(),
            from: None,
            to: None,
            prov: "all".into(),
            split: false,
            cache: false,
            donut: "tokens".into(),
            heat: "cost".into(),
            cbm_sort: "cost".into(),
            open: Vec::new(),
            compare: Vec::new(),
            collapsed: Vec::new(),
            donut_open: Vec::new(),
            sizes: Sizes::default(),
        }
    }
}

fn toggle(set: &mut Vec<String>, value: &str) {
    if let Some(at) = set.iter().position(|v| v == value) {
        set.remove(at);
    } else {
        set.push(value.to_string());
    }
}

fn pad2(v: f64) -> String {
    let t = js_text(v);
    if t.chars().count() < 2 {
        format!("0{t}")
    } else {
        t
    }
}

/// `YYYY-MM-DD` of the display-zone day holding `t`.
pub fn iso_day(wall: &dyn Wall, t: f64) -> String {
    let d = wall.parts(t);
    format!("{}-{}-{}", js_text(d.year), pad2(d.month), pad2(d.day))
}

/// `YYYY-MM-DD` of a local day back to the local instant that starts it (the custom-range action carries days).
pub fn parse_iso_day(wall: &dyn Wall, value: &str) -> f64 {
    let b = value.as_bytes();
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    if b.len() != 10
        || b[4] != b'-'
        || b[7] != b'-'
        || !digits(0..4)
        || !digits(5..7)
        || !digits(8..10)
    {
        return f64::NAN;
    }
    let (y, m, d): (f64, f64, f64) = (
        value[0..4].parse().unwrap_or(f64::NAN),
        value[5..7].parse().unwrap_or(f64::NAN),
        value[8..10].parse().unwrap_or(f64::NAN),
    );
    let guess = crate::intl::date_utc(y, m - 1.0, d, 12.0, 0.0, 0.0);
    let (gy, gm, gd) = crate::intl::civil_from_days((guess / D).floor() as i64);
    if gy as f64 != y || gm as f64 != m || gd as f64 != d {
        return f64::NAN;
    }
    let start = zoned_day_start(wall, guess);
    let p = wall.parts(start);
    let delta = crate::intl::date_utc(p.year, p.month - 1.0, p.day, 0.0, 0.0, 0.0)
        - crate::intl::date_utc(y, m - 1.0, d, 0.0, 0.0, 0.0);
    let back = crate::intl::js_round(delta / D);
    if !back.is_finite() {
        return f64::NAN;
    }
    zoned_add_days(wall, start, -(back as i64))
}

/// The answer key the page's state needs: an owner preset covering the range, or the custom days.
pub fn api_range_for(wall: &dyn Wall, page: &Page, now: f64) -> String {
    let range = page.range.as_str();
    if matches!(range, "24h" | "7d" | "30d" | "90d" | "all") {
        return range.into();
    }
    if range == "month" {
        let start = zoned_month_start(wall, now);
        return if start >= now - D {
            "24h"
        } else if start >= now - 7.0 * D {
            "7d"
        } else if start >= now - 30.0 * D {
            "30d"
        } else {
            "month"
        }
        .into();
    }
    if range == "custom"
        && let Some(from) = page.from.filter(|v| v.is_finite())
    {
        if from >= now - 30.0 * D + H {
            return if from >= now - D {
                "24h"
            } else if from >= now - 7.0 * D {
                "7d"
            } else {
                "30d"
            }
            .into();
        }
        let to = page.to.filter(|v| v.is_finite()).unwrap_or(now);
        return format!(
            "custom:{}:{}",
            iso_day(wall, from),
            iso_day(wall, from.max(to - 1.0))
        );
    }
    "30d".into()
}

/// The query parameters for an answer key (`api_range_for`), in the order the URL carries them.
pub fn api_query_for(key: &str) -> Vec<(&'static str, String)> {
    let parts: Vec<&str> = key.split(':').collect();
    let day = |s: &str| {
        s.len() == 10
            && s.as_bytes()[4] == b'-'
            && s.as_bytes()[7] == b'-'
            && s.chars().filter(char::is_ascii_digit).count() == 8
    };
    if parts.len() == 3 && parts[0] == "custom" && day(parts[1]) && day(parts[2]) {
        return vec![
            ("range", "custom".into()),
            ("from", parts[1].into()),
            ("to", parts[2].into()),
        ];
    }
    vec![("range", key.into())]
}

/// True when the answer in hand already holds the hours of the page range (no read is needed to draw it).
pub fn analytics_covers(wall: &dyn Wall, answer: &Value, page: &Page, now: f64) -> bool {
    let facts = &answer["facts"];
    let Some(from) = finite(facts.get("rangeFrom")) else {
        return false;
    };
    let range = page.range.as_str();
    let key = facts.get("key").and_then(Value::as_str);
    if range == "all" {
        return key == Some("all");
    }
    // a custom range longer than the last 30 days is drawn from its own answer
    let want = api_range_for(wall, page, now);
    if want.starts_with("custom:") {
        return key == Some(want.as_str());
    }
    // day rows (an answer over 92 days) cannot draw a range that needs hours
    if facts.get("resolution").and_then(Value::as_str) == Some("day") {
        return false;
    }
    let start = match range {
        "24h" => now - D,
        "7d" => now - 7.0 * D,
        "30d" => now - 30.0 * D,
        "90d" => now - 90.0 * D,
        "month" => zoned_month_start(wall, now),
        _ => page
            .from
            .filter(|v| v.is_finite())
            .unwrap_or(now - 30.0 * D),
    };
    from <= if range == "month" { start } else { start + H }
}

/// How long until the page reads again while the server is still reading (0: it is settled). Once totals exist,
/// every minute; while cells only wait for the next scheduled scan, every 15 s. While a read runs with no totals yet
/// every 10 s, except at the start: `waited_ms` reads again after 2 s for the first 10 s and 5 s until 30 s. An answer
/// the server kept from before the read (`stale`) is read again on the same steps; one it could not update
/// (`refreshError`) after FAILED_RETRY_MS.
pub fn poll_delay(answer: &Value, waited_ms: f64) -> f64 {
    let facts = &answer["facts"];
    let early = || {
        if waited_ms < 10_000.0 {
            2000.0
        } else if waited_ms < 30_000.0 {
            5000.0
        } else {
            10_000.0
        }
    };
    let stale = facts.get("stale") == Some(&Value::Bool(true));
    if stale && truthy(facts.get("refreshError")) {
        return FAILED_RETRY_MS;
    }
    if stale {
        return early();
    }
    let act = &facts["activity"];
    let busy_now = act.get("status").and_then(Value::as_str) == Some("loading")
        || act.get("refreshing") == Some(&Value::Bool(true));
    let converging = act.get("scanning") == Some(&Value::Bool(true));
    if !busy_now && !converging {
        return 0.0;
    }
    if truthy(act.get("totals")) {
        return 60_000.0;
    }
    if !busy_now {
        return 15_000.0;
    }
    early()
}

/// What one of the page's own actions did.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// Refused or changing nothing.
    Nothing,
    /// The range changed: the served view no longer holds it, so read.
    Range,
    /// The answer on screen still holds every block it changes: compose again, gliding ("morph") or not.
    Render(&'static str),
}

fn provider_id(value: &str) -> bool {
    let b = value.as_bytes();
    !b.is_empty()
        && b.len() <= 40
        && b[0].is_ascii_lowercase()
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

/// One of the page's own actions applied to `page`; `None` for a kind that isn't one of them.
pub fn apply_action(
    wall: &dyn Wall,
    page: &mut Page,
    action: &str,
    value: &str,
    known: &dyn Fn(&str) -> bool,
    now: f64,
    oldest: f64,
) -> Option<Step> {
    let one_of = |list: &[&str]| list.contains(&value);
    Some(match action {
        "analytics-range" => {
            if !RANGES.iter().any(|(id, _)| *id == value) || page.range == value {
                return Some(Step::Nothing);
            }
            page.range = value.into();
            page.from = None;
            page.to = None;
            Step::Range
        }
        "analytics-custom" => {
            let days: Vec<f64> = value.split(',').map(|d| parse_iso_day(wall, d)).collect();
            let first = days.first().copied().unwrap_or(f64::NAN);
            let last = days.get(1).copied().unwrap_or(f64::NAN);
            // the picker reaches back to the oldest stored day (the last 31 days without the history store)
            let floor = zoned_day_start(
                wall,
                if oldest.is_finite() {
                    oldest.min(now - 31.0 * D)
                } else {
                    now - 31.0 * D
                },
            );
            if !first.is_finite()
                || !last.is_finite()
                || last < first
                || first < floor
                || first > now
            {
                return Some(Step::Nothing);
            }
            page.range = "custom".into();
            page.from = Some(first);
            page.to = Some(zoned_add_days(wall, last, 1));
            Step::Range
        }
        // the picker offers All and the providers that served usage (dashboard ids, or "other")
        "analytics-provider" => {
            if !(value == "all" || provider_id(value)) || page.prov == value {
                return Some(Step::Nothing);
            }
            page.prov = value.into();
            Step::Render("morph")
        }
        "analytics-split" => {
            page.split = value == "true";
            Step::Render("morph")
        }
        "analytics-cache" => {
            page.cache = value == "true";
            Step::Render("morph")
        }
        "analytics-donut" => {
            if !one_of(&["tokens", "cost"]) {
                return Some(Step::Nothing);
            }
            page.donut = value.into();
            Step::Render("static")
        }
        "analytics-cbm-sort" => {
            if !one_of(&["cost", "tokens"]) {
                return Some(Step::Nothing);
            }
            page.cbm_sort = value.into();
            Step::Render("static")
        }
        "analytics-donut-open" => {
            if !one_of(&["_other", "_undrawn"]) {
                return Some(Step::Nothing);
            }
            toggle(&mut page.donut_open, value);
            Step::Render("static")
        }
        "analytics-heat" => {
            if !one_of(&["cost", "tokens"]) {
                return Some(Step::Nothing);
            }
            page.heat = value.into();
            Step::Render("static")
        }
        "analytics-focus" | "analytics-compare" => {
            if !known(value) {
                return Some(Step::Nothing);
            }
            toggle(
                if action == "analytics-focus" {
                    &mut page.open
                } else {
                    &mut page.compare
                },
                value,
            );
            Step::Render("static")
        }
        "analytics-group" => {
            if !QUOTA_PROVIDERS.contains(&value) {
                return Some(Step::Nothing);
            }
            toggle(&mut page.collapsed, value);
            Step::Render("static")
        }
        _ => return None,
    })
}

/// `Number(text)` for a layout report's numbers.
fn layout_number(text: Option<&str>) -> f64 {
    match text {
        None => f64::NAN,
        Some(t) => crate::intl::js_number(t),
    }
}

/// A chart box's size ("kind,w,h" or "heat-cell,w"): true when it changed (the view must be composed again).
pub fn apply_layout(page: &mut Page, value: &str) -> bool {
    let mut parts = value.split(',');
    let kind = parts.next().unwrap_or("");
    let width = layout_number(parts.next());
    let height = layout_number(parts.next());
    if kind == "heat-cell" {
        let prior = page.sizes.heat;
        if !width.is_finite()
            || width <= 0.0
            || (prior.and_then(|p| p.cell_w).unwrap_or(0.0) - width).abs() < 0.1
        {
            return false;
        }
        page.sizes.heat = Some(Size {
            cell_w: Some(width),
            ..prior.unwrap_or_default()
        });
        return true;
    }
    let Some(slot) = page.sizes.slot(kind) else {
        return false;
    };
    if !width.is_finite() || !height.is_finite() || width <= 0.0 {
        return false;
    }
    let prior = *slot;
    if let Some(p) = prior
        && (p.w.unwrap_or(f64::NAN) - width).abs() < 1.0
        && (p.h.unwrap_or(f64::NAN) - height).abs() < 1.0
    {
        return false;
    }
    *slot = Some(Size {
        w: Some(width),
        h: Some(height),
        ..prior.unwrap_or_default()
    });
    true
}

/// The page half of the composer's context: the page state and its chart boxes.
pub fn page_context(page: &Page) -> (Value, Value) {
    let opt = |v: Option<f64>| v.map(num).unwrap_or(Value::Null);
    let state = json!({
        "range": page.range, "from": opt(page.from), "to": opt(page.to), "prov": page.prov, "split": page.split,
        "cache": page.cache, "donut": page.donut, "heat": page.heat, "cbmSort": page.cbm_sort,
        "open": page.open, "compare": page.compare, "collapsed": page.collapsed, "donutOpen": page.donut_open,
    });
    let wh = |s: &Option<Size>| match s {
        Some(s) => {
            let mut m = Map::new();
            if let Some(w) = s.w {
                m.insert("w".into(), num(w));
            }
            if let Some(h) = s.h {
                m.insert("h".into(), num(h));
            }
            Value::Object(m)
        }
        None => Value::Null,
    };
    let heat = match &page.sizes.heat {
        Some(s) => {
            let mut m = Map::new();
            if let Some(w) = s.w {
                m.insert("w".into(), num(w));
            }
            m.insert("h".into(), num(s.h.unwrap_or(0.0)));
            if let Some(c) = s.cell_w {
                m.insert("cellW".into(), num(c));
            }
            Value::Object(m)
        }
        None => Value::Null,
    };
    let sizes = json!({ "trend": wh(&page.sizes.trend), "daily": wh(&page.sizes.daily), "heat": heat, "focus": wh(&page.sizes.focus) });
    (state, sizes)
}

/// A served answer is the version-7 model with the facts the strip reads.
pub fn valid_answer(r: &Value) -> bool {
    r["view"].is_object()
        && r["view"]["version"].as_u64() == Some(ANALYTICS_VIEW_VERSION)
        && r["facts"].is_object()
        && r["facts"]["key"].is_string()
        && r["facts"]["updatedAt"].is_string()
}

/// A kept answer: its facts and its view.
pub fn valid_kept(entry: &Value) -> bool {
    valid_answer(entry)
}

/// The dashboard inputs the composed view's rows stand on: which accounts it carries (id and provider, in its order),
/// each one's hidden flag, and the hidden providers and account ids. Readings are left out.
pub fn dashboard_view_key(d: Option<&Value>) -> String {
    let Some(d) = d else {
        return String::new();
    };
    let Some(accounts) = d["accounts"].as_array() else {
        return String::new();
    };
    let word = |v: &Value| v.as_str().unwrap_or("").to_string();
    let listed = |v: &Value| {
        let mut list: Vec<String> = v
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        list.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        list
    };
    json!([
        accounts
            .iter()
            .map(|a| json!([
                word(&a["id"]),
                word(&a["provider"]),
                a["hidden"] == Value::Bool(true)
            ]))
            .collect::<Vec<_>>(),
        listed(&d["settings"]["hiddenProviders"]),
        listed(&d["settings"]["hiddenAccountIds"]),
    ])
    .to_string()
}

pub fn composition_key(d: Option<&Value>, zone: &str) -> String {
    let states = d
        .and_then(|d| d["accounts"].as_array())
        .map(|accounts| {
            accounts
                .iter()
                .map(|a| {
                    let windows: Vec<&str> = a["windows"]
                        .as_array()
                        .map(|w| w.iter().map(|w| w["key"].as_str().unwrap_or("")).collect())
                        .unwrap_or_default();
                    json!([
                        a["id"].as_str().unwrap_or(""),
                        a["status"].as_str().unwrap_or(""),
                        a["plan"].as_str().unwrap_or(""),
                        windows
                    ])
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    json!([dashboard_view_key(d), states, zone]).to_string()
}

/// Relative words for the strip (the page's own words are served).
pub fn duration(ms: f64) -> String {
    let ms = ms.max(0.0);
    let m = (ms / 60_000.0).floor();
    let h = (m / 60.0).floor();
    let d = (h / 24.0).floor();
    if d >= 1.0 {
        format!("{}d {}h", js_text(d), js_text(h % 24.0))
    } else if h >= 1.0 {
        format!("{}h {}m", js_text(h), js_text(m % 60.0))
    } else if m >= 1.0 {
        format!("{}m", js_text(m))
    } else {
        format!("{}s", js_text((ms / 1000.0).floor().max(1.0)))
    }
}

pub fn rel_txt(t: f64, now: f64) -> String {
    if !t.is_finite() {
        "time unavailable".into()
    } else if now - t < 10_000.0 {
        "just now".into()
    } else {
        format!("{} ago", duration(now - t))
    }
}

/// The trend path's sample count: two answers glide (morph) only when their paths drew the same number of points.
pub fn samples_of(line: &Value) -> usize {
    line.as_str().map(|l| l.split('L').count()).unwrap_or(0)
}

/// The remote computers a scan is still waiting on, by name, in page order (the registry's own order, `ubuntu` left
/// out: it is this computer).
pub fn remote_names(list: &Value) -> Vec<String> {
    let Some(list) = list.as_array() else {
        return Vec::new();
    };
    crate::host_labels::host_rows()
        .into_iter()
        .filter(|(id, _)| id != "ubuntu" && list.iter().any(|v| v.as_str() == Some(id.as_str())))
        .map(|(_, label)| label)
        .collect()
}

/// The facts the freshness strip reads, beside the answer's own.
pub struct FreshInputs<'a> {
    pub answer: &'a Value,
    pub now: f64,
    pub restored: bool,
    pub fetching: bool,
    pub range_read: bool,
    pub online: bool,
    pub read_error: Option<&'a str>,
}

/// Whether the numbers on screen are current, for the page's updating strip: `note` is one short line ("Updating ·
/// 3 of 11 tools · data from 2m ago"), `tip` the whole sentence. `stale`: the numbers predate this visit's newest
/// answer; `updating`: newer ones are on their way; `failed`: the last read, or the server's last computation,
/// failed, so the strip says so instead of "Updating" (one message, never both).
pub fn fresh(input: &FreshInputs<'_>) -> Value {
    let empty = Value::Object(Map::new());
    let facts = input
        .answer
        .get("facts")
        .filter(|f| f.is_object())
        .unwrap_or(&empty);
    let t = input.now;
    let as_of = finite(facts.get("asOf"));
    // a time ahead of this clock (a clock stepped back on either side): from an earlier read, never "a moment ago"
    let ahead = as_of.is_some_and(|a| a - t > FUTURE_SLACK_MS);
    let ago = match as_of {
        None => "an earlier read".to_string(),
        Some(_) if ahead => "an earlier read".to_string(),
        Some(a) if t - a < 10_000.0 => "a moment ago".to_string(),
        Some(a) => rel_txt(a, t),
    };
    let server_failure = facts
        .get("refreshError")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let failure = input.read_error.or(server_failure);
    let is_true = |v: Option<&Value>| v == Some(&Value::Bool(true));
    let stale = input.restored
        || is_true(facts.get("stale"))
        || ahead
        || failure.is_some()
        || !input.online;
    // a kept answer's own scan flags say nothing about now; only the read under way does
    let act = if input.restored {
        &empty
    } else {
        facts
            .get("activity")
            .filter(|a| a.is_object())
            .unwrap_or(&empty)
    };
    let no_scan = Vec::new();
    let scanning = if input.restored {
        &no_scan
    } else {
        facts
            .get("scanning")
            .and_then(Value::as_array)
            .unwrap_or(&no_scan)
    };
    let collecting = !input.restored
        && (is_true(facts.get("refreshing"))
            || is_true(act.get("refreshing"))
            || act.get("status").and_then(Value::as_str) == Some("loading")
            || !scanning.is_empty());
    let updating = input.online
        && failure.is_none()
        && ((input.restored && input.fetching)
            || input.range_read
            || (is_true(facts.get("stale"))
                && facts.get("refreshing") != Some(&Value::Bool(false)))
            || collecting);
    let remote = if input.restored {
        Vec::new()
    } else {
        remote_names(facts.get("refreshingRemote").unwrap_or(&Value::Null))
    };
    let count = |key: &str| {
        scanning
            .iter()
            .map(|p| {
                p.get(key)
                    .and_then(Value::as_f64)
                    .filter(|v| *v != 0.0 && !v.is_nan())
                    .unwrap_or(0.0)
            })
            .sum::<f64>()
    };
    let tools = if !scanning.is_empty() {
        format!(
            "{} of {} tools",
            js_text(count("done")),
            js_text(count("total"))
        )
    } else if !remote.is_empty() {
        remote.join(", ")
    } else {
        String::new()
    };
    let from = format!("data from {ago}");
    let shown_from = if ahead || as_of.is_none() {
        "from an earlier read".to_string()
    } else {
        format!("from {ago}")
    };
    let (note, tip) = if let Some(failure) = failure {
        (
            format!("Couldn't update · {from}"),
            format!("Couldn't update: {failure} The numbers shown are {shown_from}."),
        )
    } else if !input.online {
        (
            format!("Offline · {from}"),
            format!("The dashboard did not answer. The numbers shown are {shown_from}."),
        )
    } else if updating {
        let note = [
            "Updating",
            tools.as_str(),
            if stale { from.as_str() } else { "" },
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        let scan = if input.restored {
            ""
        } else {
            input.answer["head"]["updateNote"].as_str().unwrap_or("")
        };
        let lead = if stale {
            format!("Updating. The numbers shown are {shown_from}; newer ones are on their way.")
        } else {
            "Updating: new log lines are being read.".to_string()
        };
        (
            note,
            [lead.as_str(), scan]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" "),
        )
    } else if stale {
        (
            format!("Data from {ago} · not updated"),
            format!("The numbers shown are {shown_from} and are not being updated."),
        )
    } else {
        (String::new(), String::new())
    };
    json!({
        "shown": !note.is_empty(), "updating": updating, "stale": stale, "failed": failure.is_some(),
        "asOf": as_of.map(num).unwrap_or(Value::Null), "note": note, "tip": tip,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::intl::date_utc;
    use crate::intl::tests::NewYork;

    const NOW: f64 = 1_780_000_000_000.0; // 2026-05-28T20:26:40Z

    #[test]
    fn range_keys_follow_the_page() {
        let w = NewYork;
        let mut page = Page::default();
        assert_eq!(api_range_for(&w, &page, NOW), "7d");
        page.range = "month".into();
        // May 28: the month started 27 days ago
        assert_eq!(api_range_for(&w, &page, NOW), "30d");
        page.range = "custom".into();
        page.from = Some(NOW - 3.0 * D);
        assert_eq!(api_range_for(&w, &page, NOW), "7d");
        page.from = Some(date_utc(2026.0, 0.0, 10.0, 5.0, 0.0, 0.0));
        page.to = Some(date_utc(2026.0, 1.0, 1.0, 5.0, 0.0, 0.0));
        assert_eq!(
            api_range_for(&w, &page, NOW),
            "custom:2026-01-10:2026-01-31"
        );
        assert_eq!(
            api_query_for("custom:2026-01-10:2026-01-31"),
            vec![
                ("range", "custom".to_string()),
                ("from", "2026-01-10".into()),
                ("to", "2026-01-31".into())
            ]
        );
        assert_eq!(api_query_for("7d"), vec![("range", "7d".to_string())]);
        page.range = "bogus".into();
        assert_eq!(api_range_for(&w, &page, NOW), "30d");
    }

    #[test]
    fn iso_days_round_trip_through_the_zone() {
        let w = NewYork;
        assert_eq!(
            parse_iso_day(&w, "2026-03-08"),
            date_utc(2026.0, 2.0, 8.0, 5.0, 0.0, 0.0)
        );
        assert_eq!(
            parse_iso_day(&w, "2026-11-02"),
            date_utc(2026.0, 10.0, 2.0, 5.0, 0.0, 0.0)
        );
        assert!(parse_iso_day(&w, "2026-02-30").is_nan());
        assert!(parse_iso_day(&w, "2026-2-03").is_nan());
        assert!(parse_iso_day(&w, "").is_nan());
        assert_eq!(
            iso_day(&w, date_utc(2026.0, 2.0, 8.0, 4.0, 59.0, 0.0)),
            "2026-03-07"
        );
    }

    #[test]
    fn actions_change_the_page_or_refuse() {
        let w = NewYork;
        let mut page = Page::default();
        let known = |id: &str| id == "codex:a";
        let act = |page: &mut Page, kind: &str, value: &str| {
            apply_action(&w, page, kind, value, &known, NOW, f64::NAN)
        };
        assert_eq!(act(&mut page, "analytics-range", "30d"), Some(Step::Range));
        assert_eq!(
            act(&mut page, "analytics-range", "30d"),
            Some(Step::Nothing)
        );
        assert_eq!(act(&mut page, "analytics-range", "1y"), Some(Step::Nothing));
        assert_eq!(
            act(&mut page, "analytics-provider", "codex"),
            Some(Step::Render("morph"))
        );
        assert_eq!(
            act(&mut page, "analytics-provider", "Codex"),
            Some(Step::Nothing)
        );
        assert_eq!(
            act(&mut page, "analytics-donut", "cost"),
            Some(Step::Render("static"))
        );
        assert_eq!(act(&mut page, "analytics-donut", "x"), Some(Step::Nothing));
        assert_eq!(
            act(&mut page, "analytics-focus", "codex:a"),
            Some(Step::Render("static"))
        );
        assert_eq!(
            act(&mut page, "analytics-focus", "codex:b"),
            Some(Step::Nothing)
        );
        assert_eq!(page.open, vec!["codex:a"]);
        assert_eq!(
            act(&mut page, "analytics-focus", "codex:a"),
            Some(Step::Render("static"))
        );
        assert!(page.open.is_empty());
        assert_eq!(
            act(&mut page, "analytics-group", "qwen"),
            Some(Step::Render("static"))
        );
        assert_eq!(page.collapsed, vec!["qwen"]);
        assert_eq!(
            act(&mut page, "analytics-split", "true"),
            Some(Step::Render("morph"))
        );
        assert!(page.split);
        assert_eq!(act(&mut page, "analytics-other", "x"), None);
        // a custom range inside the last 31 days, as local days
        assert_eq!(
            act(&mut page, "analytics-custom", "2026-05-20,2026-05-22"),
            Some(Step::Range)
        );
        assert_eq!(page.from, Some(date_utc(2026.0, 4.0, 20.0, 4.0, 0.0, 0.0)));
        assert_eq!(page.to, Some(date_utc(2026.0, 4.0, 23.0, 4.0, 0.0, 0.0)));
        assert_eq!(
            act(&mut page, "analytics-custom", "2026-01-01,2026-01-02"),
            Some(Step::Nothing)
        );
        assert_eq!(
            act(&mut page, "analytics-custom", "2026-05-22,2026-05-20"),
            Some(Step::Nothing)
        );
    }

    #[test]
    fn layout_reports_change_only_on_a_real_resize() {
        let mut page = Page::default();
        assert!(apply_layout(&mut page, "trend,800,240"));
        assert!(!apply_layout(&mut page, "trend,800.4,240.2"));
        assert!(apply_layout(&mut page, "trend,802,240"));
        assert!(!apply_layout(&mut page, "nope,1,1"));
        assert!(!apply_layout(&mut page, "daily,0,10"));
        assert!(apply_layout(&mut page, "heat-cell,12.5"));
        assert!(!apply_layout(&mut page, "heat-cell,12.55"));
        assert!(apply_layout(&mut page, "heat,600,180"));
        assert_eq!(
            page.sizes.heat,
            Some(Size {
                w: Some(600.0),
                h: Some(180.0),
                cell_w: Some(12.5)
            })
        );
        let (_, sizes) = page_context(&page);
        assert_eq!(sizes["heat"], json!({"w": 600, "h": 180, "cellW": 12.5}));
        assert_eq!(sizes["trend"], json!({"w": 802, "h": 240}));
        assert_eq!(sizes["daily"], Value::Null);
    }

    #[test]
    fn the_poll_follows_the_server_reading() {
        let a = |facts: Value| json!({ "facts": facts });
        assert_eq!(poll_delay(&a(json!({})), f64::INFINITY), 0.0);
        assert_eq!(
            poll_delay(&a(json!({"stale": true, "refreshError": "x"})), 0.0),
            FAILED_RETRY_MS
        );
        assert_eq!(poll_delay(&a(json!({"stale": true})), 5_000.0), 2000.0);
        assert_eq!(poll_delay(&a(json!({"stale": true})), 20_000.0), 5000.0);
        assert_eq!(
            poll_delay(
                &a(json!({"activity": {"status": "loading", "totals": {}}})),
                0.0
            ),
            60_000.0
        );
        assert_eq!(
            poll_delay(&a(json!({"activity": {"scanning": true}})), 0.0),
            15_000.0
        );
        assert_eq!(
            poll_delay(&a(json!({"activity": {"refreshing": true}})), f64::INFINITY),
            10_000.0
        );
    }

    #[test]
    fn covers_reads_the_answer_range() {
        let w = NewYork;
        let page = Page::default();
        let answer = |from: f64, key: &str| json!({"facts": {"rangeFrom": from, "key": key}});
        assert!(analytics_covers(
            &w,
            &answer(NOW - 7.0 * D + H, "7d"),
            &page,
            NOW
        ));
        assert!(!analytics_covers(
            &w,
            &answer(NOW - 6.0 * D, "7d"),
            &page,
            NOW
        ));
        let all = Page {
            range: "all".into(),
            ..Page::default()
        };
        assert!(!analytics_covers(&w, &answer(0.0, "30d"), &all, NOW));
        assert!(analytics_covers(&w, &answer(0.0, "all"), &all, NOW));
        assert!(!analytics_covers(
            &w,
            &json!({"facts": {"key": "7d"}}),
            &page,
            NOW
        ));
    }

    #[test]
    fn the_strip_words_each_state() {
        let base =
            |facts: Value| json!({"facts": facts, "head": {"updateNote": "Reading 3 logs."}});
        fn input(answer: &Value) -> FreshInputs<'_> {
            FreshInputs {
                answer,
                now: NOW,
                restored: false,
                fetching: false,
                range_read: false,
                online: true,
                read_error: None,
            }
        }
        let settled = base(json!({"asOf": NOW - 1000.0}));
        let s = fresh(&input(&settled));
        assert_eq!(
            (
                s["shown"].clone(),
                s["updating"].clone(),
                s["stale"].clone()
            ),
            (json!(false), json!(false), json!(false))
        );
        let scanning = base(
            json!({"asOf": NOW - 1000.0, "scanning": [{"done": 3, "total": 5}, {"done": 1, "total": 6}]}),
        );
        let s = fresh(&input(&scanning));
        assert_eq!(s["note"], "Updating · 4 of 11 tools");
        assert_eq!(
            s["tip"],
            "Updating: new log lines are being read. Reading 3 logs."
        );
        let kept = base(json!({"asOf": NOW - 120_000.0}));
        let s = fresh(&FreshInputs {
            restored: true,
            fetching: true,
            ..input(&kept)
        });
        assert_eq!(s["note"], "Updating · data from 2m ago");
        assert_eq!(
            s["tip"],
            "Updating. The numbers shown are from 2m ago; newer ones are on their way."
        );
        let s = fresh(&FreshInputs {
            read_error: Some("Server busy."),
            ..input(&kept)
        });
        assert_eq!(s["note"], "Couldn't update · data from 2m ago");
        assert_eq!(s["failed"], true);
        let s = fresh(&FreshInputs {
            online: false,
            ..input(&kept)
        });
        assert_eq!(s["note"], "Offline · data from 2m ago");
        let ahead = base(json!({"asOf": NOW + 600_000.0, "stale": true, "refreshing": false}));
        let s = fresh(&input(&ahead));
        assert_eq!(s["note"], "Data from an earlier read · not updated");
        assert_eq!(s["asOf"], json!((NOW + 600_000.0) as i64));
    }

    #[test]
    fn words_and_keys_match_the_javascript() {
        assert_eq!(duration(0.0), "1s");
        assert_eq!(duration(59_000.0), "59s");
        assert_eq!(duration(61_000.0), "1m");
        assert_eq!(duration(3_660_000.0), "1h 1m");
        assert_eq!(duration(90_000_000.0), "1d 1h");
        assert_eq!(rel_txt(f64::NAN, NOW), "time unavailable");
        assert_eq!(rel_txt(NOW - 5000.0, NOW), "just now");
        assert_eq!(samples_of(&json!("M0 0L1 1L2 2")), 3);
        assert_eq!(samples_of(&Value::Null), 0);
        let d = json!({"accounts": [{"id": "b", "provider": "codex", "hidden": true}, {"id": "a"}], "settings": {"hiddenProviders": ["z", "a"]}});
        assert_eq!(
            dashboard_view_key(Some(&d)),
            r#"[[["b","codex",true],["a","",false]],["a","z"],[]]"#
        );
        assert_eq!(dashboard_view_key(None), "");
        assert_eq!(num(1440.0), json!(1440));
        assert_eq!(num(12.5), json!(12.5));
        assert_eq!(num(f64::NAN), Value::Null);
    }
}
