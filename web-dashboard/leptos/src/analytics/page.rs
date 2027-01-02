use crate::intl::{Wall, zoned_add_days, zoned_day_start, zoned_month_start};
use serde_json::{Map, Value, json};

pub const HEAD_EVERY_MS: f64 = 15_000.0;
pub const DEFAULT_INTERVAL_SECONDS: u32 = 60;
pub const SIDE_SETTLE_MS: f64 = 250.0;
pub const LAYOUT_SETTLE_MS: f64 = 150.0;
pub const SAVE_EVERY_MS: f64 = 30_000.0;
pub const SCENE_WAIT_MS: f64 = 2_000.0;
pub const SCENE_QUIET_MS: f64 = 5_000.0;
pub const SCENE_RECENT_MS: f64 = 24.0 * 3_600_000.0;
pub const SAVED_MAX_AGE_MS: f64 = 7.0 * 24.0 * 3_600_000.0;
pub const SAVED_MAX_CHARS: usize = 2_500_000;
pub const ANALYTICS_VIEW_VERSION: u64 = 7;
pub const FUTURE_SLACK_MS: f64 = 120_000.0;
pub const FAILED_RETRY_MS: f64 = 15_000.0;

const H: f64 = 3_600_000.0;
const D: f64 = 24.0 * H;

pub const RANGES: [(&str, &str); 6] = [
    ("24h", "24H"),
    ("7d", "7D"),
    ("30d", "30D"),
    ("90d", "90D"),
    ("month", "Month"),
    ("all", "All"),
];
pub const QUOTA_PROVIDERS: [&str; 11] = [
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
    "nexus",
];

pub fn num(value: f64) -> Value {
    if !value.is_finite() {
        Value::Null
    } else if value.fract() == 0.0 && value.abs() < 9.0e15 {
        json!(value as i64)
    } else {
        json!(value)
    }
}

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

pub fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|v| v != 0.0 && !v.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

pub fn finite(value: Option<&Value>) -> Option<f64> {
    value.and_then(Value::as_f64).filter(|v| v.is_finite())
}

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

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sizes {
    pub trend: Option<Size>,
    pub daily: Option<Size>,
    pub heat: Option<Size>,
    pub focus: Option<Size>,
}

impl Sizes {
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

pub fn iso_day(wall: &dyn Wall, t: f64) -> String {
    let d = wall.parts(t);
    format!("{}-{}-{}", js_text(d.year), pad2(d.month), pad2(d.day))
}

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
    let want = api_range_for(wall, page, now);
    if want.starts_with("custom:") {
        return key == Some(want.as_str());
    }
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
        || act.get("refreshing") == Some(&Value::Bool(true))
        || facts.get("refreshing") == Some(&Value::Bool(true));
    let converging = act.get("scanning") == Some(&Value::Bool(true));
    if !busy_now && !converging {
        return 0.0;
    }
    if truthy(act.get("totals")) {
        return if busy_now { 10_000.0 } else { 60_000.0 };
    }
    if !busy_now {
        return 15_000.0;
    }
    early()
}

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Nothing,
    Range,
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

fn layout_number(text: Option<&str>) -> f64 {
    match text {
        None => f64::NAN,
        Some(t) => crate::intl::js_number(t),
    }
}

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

pub fn valid_answer(r: &Value) -> bool {
    r["view"].is_object()
        && r["view"]["version"].as_u64() == Some(ANALYTICS_VIEW_VERSION)
        && r["facts"].is_object()
        && r["facts"]["key"].is_string()
        && r["facts"]["updatedAt"].is_string()
}

pub fn valid_kept(entry: &Value) -> bool {
    valid_answer(entry)
}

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

pub fn samples_of(line: &Value) -> usize {
    line.as_str().map(|l| l.split('L').count()).unwrap_or(0)
}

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

pub struct FreshInputs<'a> {
    pub answer: &'a Value,
    pub now: f64,
    pub other_selection: Option<&'a str>,
    pub restored: bool,
    pub fetching: bool,
    pub range_read: bool,
    pub online: bool,
    pub read_error: Option<&'a str>,
}

pub fn fresh(input: &FreshInputs<'_>) -> Value {
    let empty = Value::Object(Map::new());
    let facts = input
        .answer
        .get("facts")
        .filter(|f| f.is_object())
        .unwrap_or(&empty);
    let t = input.now;
    let as_of = finite(facts.get("asOf"));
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
    let selection = input
        .other_selection
        .map(|label| format!("for {label} "))
        .unwrap_or_default();
    let from = format!("data {selection}from {ago}");
    let shown_from = if ahead || as_of.is_none() {
        format!("{selection}from an earlier read")
    } else {
        format!("{selection}from {ago}")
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
            format!("Data {selection}from {ago} · not updated"),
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

    const NOW: f64 = 1_780_000_000_000.0;

    #[test]
    fn range_keys_follow_the_page() {
        let w = NewYork;
        let mut page = Page::default();
        assert_eq!(api_range_for(&w, &page, NOW), "7d");
        page.range = "month".into();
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
            10_000.0
        );
        assert_eq!(
            poll_delay(
                &a(json!({"activity": {"scanning": true, "totals": true}})),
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
    fn a_scan_with_cached_totals_polls_again_within_ten_seconds() {
        let collecting = json!({"facts": {
            "activity": {"status": "ok", "refreshing": true, "totals": true}
        }});
        let delay = poll_delay(&collecting, f64::INFINITY);
        assert!(
            (1_000.0..=10_000.0).contains(&delay),
            "poll delay {delay} ms"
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
                other_selection: None,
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
        for (online, restored, fetching, note, tip) in [
            (
                false,
                true,
                false,
                "Offline · data for All providers from 2m ago",
                "The dashboard did not answer. The numbers shown are for All providers from 2m ago.",
            ),
            (
                true,
                true,
                true,
                "Updating · data for All providers from 2m ago",
                "Updating. The numbers shown are for All providers from 2m ago; newer ones are on their way.",
            ),
            (
                true,
                true,
                false,
                "Data for All providers from 2m ago · not updated",
                "The numbers shown are for All providers from 2m ago and are not being updated.",
            ),
        ] {
            let s = fresh(&FreshInputs {
                other_selection: Some("All providers"),
                online,
                restored,
                fetching,
                ..input(&kept)
            });
            assert_eq!(s["note"], note);
            assert_eq!(s["tip"], tip);
        }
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
