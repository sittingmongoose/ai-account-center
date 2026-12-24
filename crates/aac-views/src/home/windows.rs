//! Usage windows: the product visibility rules (visible-usage.mjs), their labels and periods, and the meter and amount
//! views (view-model.mjs `meterView`, `amountView`).
use super::memo::{Key, Part};
use super::{Acc, Ctx};
use crate::js::*;
use aac_api::home::{AmountView, MeterView};
use aac_providers::{ANTIGRAVITY_LABELS, ANTIGRAVITY_SHORTS};
use serde_json::{Map, Value};

static TRUE: Value = Value::Bool(true);

/// One window of an account, as the view sees it (Qwen's monthly windows may carry the subscription's end).
#[derive(Clone, Copy)]
pub struct Win<'a> {
    m: &'a Map<String, Value>,
    expires: Option<&'a Value>,
    expires_idx: Option<usize>,
    plan_expiry: bool,
    /// Position in the account's `windows`: the window's identity.
    pub idx: usize,
}

/// R1b: a visible window by position, as the memo keeps it for a held account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WinSpec {
    idx: usize,
    expires_idx: Option<usize>,
    plan_expiry: bool,
}

impl Win<'_> {
    /// The window object (its address names it in the memo).
    pub fn object(&self) -> &Map<String, Value> {
        self.m
    }

    /// This window by position.
    pub fn spec(&self) -> WinSpec {
        WinSpec {
            idx: self.idx,
            expires_idx: self.expires_idx,
            plan_expiry: self.plan_expiry,
        }
    }
}

/// The windows `specs` names, rebuilt from the account they were taken from; `None` when the account no longer has
/// them (never for a held account, which is immutable).
pub fn from_specs<'a>(account: Acc<'a>, specs: &[WinSpec]) -> Option<Vec<Win<'a>>> {
    let windows = array(account.get("windows"));
    specs
        .iter()
        .map(|spec| {
            Some(Win {
                m: windows.get(spec.idx)?.as_object()?,
                expires: match spec.expires_idx {
                    Some(j) => Some(windows.get(j)?.as_object()?.get("expiresAt")?),
                    None => None,
                },
                expires_idx: spec.expires_idx,
                plan_expiry: spec.plan_expiry,
                idx: spec.idx,
            })
        })
        .collect()
}

impl<'a> Win<'a> {
    /// `w[k]`.
    pub fn get(&self, k: &str) -> Option<&'a Value> {
        match k {
            "expiresAt" if self.expires.is_some() => self.expires,
            "planExpiry" if self.plan_expiry => Some(&TRUE),
            _ => self.m.get(k),
        }
    }
    /// The window key (validated as text or absent).
    pub fn key(&self) -> Option<&'a str> {
        match self.m.get("key") {
            Some(Value::String(s)) => Some(s),
            _ => None,
        }
    }
    /// `text(w[k])`.
    pub fn text(&self, k: &str) -> &'a str {
        text(self.get(k))
    }
    fn num(&self, k: &str) -> Option<f64> {
        finite(self.get(k))
    }
}

/// A window object that is not one of the account's (antigravity-data.mjs column stand-ins).
pub fn stand_in(m: &Map<String, Value>) -> Win<'_> {
    Win {
        m,
        expires: None,
        expires_idx: None,
        plan_expiry: false,
        idx: usize::MAX,
    }
}

fn description(w: &Win) -> String {
    format!("{} {}", w.text("key"), w.text("label"))
}

fn chars(s: &str) -> Vec<char> {
    s.chars().collect()
}

fn subscription(w: &Win) -> bool {
    let d = chars(&description(w));
    let sep = |c: char| js_whitespace(c) || c == '_' || c == '-';
    let boundary_before = |at: usize| at == 0 || sep(d[at - 1]);
    (0..d.len()).any(|i| {
        if !ci_at(&d, i, "subscription") {
            return false;
        }
        let end = i + 12;
        if !(end == d.len() || sep(d[end])) {
            return false;
        }
        if boundary_before(i) {
            return true;
        }
        let mut k = i;
        while k > 0 && sep(d[k - 1]) {
            k -= 1;
        }
        (k..=i).any(|stop| {
            stop >= 4
                && ci_at(&d, stop - 4, "plan")
                && boundary_before(stop - 4)
                && d[stop..i].iter().all(|c| sep(*c))
        })
    })
}

fn chat_pass(desc: &str) -> bool {
    let d = chars(desc);
    (0..d.len()).any(|i| {
        if !ci_at(&d, i, "chat") {
            return false;
        }
        let mut j = i + 4;
        while j < d.len() && (js_whitespace(d[j]) || d[j] == '_' || d[j] == '-') {
            j += 1;
        }
        ci_at(&d, j, "pass")
    })
}

fn zai_pack_like(desc: &str) -> bool {
    let d = chars(desc);
    (0..d.len()).any(|i| {
        if ci_at(&d, i, "pack") {
            return true;
        }
        if !ci_at(&d, i, "reset") {
            return false;
        }
        let mut j = i + 5;
        while j < d.len() && (js_whitespace(d[j]) || d[j] == '_' || d[j] == '-') {
            j += 1;
        }
        ci_at(&d, j, "card") || ci_at(&d, j, "credit")
    })
}

/// `/^reset-packs-(?:5h|weekly)$/`.
pub fn reset_pack_summary(key: &str) -> bool {
    aac_num::zai_windows::is_reset_pack(key)
}

/// visible-usage.mjs `visibleUsageWindows`.
pub fn visible<'a>(provider: Option<&str>, account: Acc<'a>) -> R<Vec<Win<'a>>> {
    let rows: Vec<Win> = array(account.get("windows"))
        .iter()
        .enumerate()
        .filter_map(|(idx, v)| match v {
            Value::Object(m) => Some(Win {
                m,
                expires: None,
                expires_idx: None,
                plan_expiry: false,
                idx,
            }),
            _ => None,
        })
        .collect();
    let qwen = provider == Some("qwen");
    let mut expiration = None;
    let mut expiration_idx = None;
    if qwen {
        for w in &rows {
            if subscription(w) && valid_date(w.get("expiresAt"))?.is_some() {
                expiration = w.get("expiresAt");
                expiration_idx = Some(w.idx);
                break;
            }
        }
    }
    let mut out = Vec::new();
    for w in rows {
        let desc = || description(&w);
        let keep = if (provider == Some("antigravity") && w.key() == Some("google-ai-credits"))
            || (provider == Some("codex") && chat_pass(&desc()))
            || (qwen && subscription(&w))
        {
            false
        } else if provider == Some("zai") && zai_pack_like(&desc()) {
            let summary = reset_pack_summary(w.key().unwrap_or(""));
            let mut any = false;
            for k in ["used", "limit", "remaining"] {
                if let Some(x) = w.num(k)
                    && (if summary { x > 0.0 } else { x != 0.0 })
                {
                    any = true;
                    break;
                }
            }
            any || valid_date(w.get("expiresAt"))?.is_some()
                || valid_date(w.get("resetAt"))?.is_some()
        } else {
            true
        };
        if !keep {
            continue;
        }
        if qwen
            && expiration.is_some()
            && ci_contains(&desc(), "month")
            && valid_date(w.get("expiresAt"))?.is_none()
        {
            out.push(Win {
                expires: expiration,
                expires_idx: expiration_idx,
                plan_expiry: true,
                ..w
            });
        } else {
            out.push(w);
        }
    }
    Ok(out)
}

/// `/^seven_day_(.+)$/.exec(key)?.[1]`.
pub fn weekly_scoped_key(key: &str) -> Option<&str> {
    let rest = key.strip_prefix("seven_day_")?;
    (!rest.is_empty() && !rest.chars().any(is_line_terminator)).then_some(rest)
}
/// `w.key === 'seven_day_fable'`.
pub fn is_fable(w: &Win) -> bool {
    w.key() == Some("seven_day_fable")
}
/// A weekly limit scoped to one model family, or Fable.
pub fn is_weekly_scoped(w: &Win) -> bool {
    w.key().and_then(weekly_scoped_key).is_some() || is_fable(w)
}

fn slug_words(value: &str) -> Vec<String> {
    let mut s = String::new();
    let mut in_run = false;
    for c in value.chars() {
        if c == '_' || c == '-' {
            if !in_run {
                s.push(' ');
            }
            in_run = true;
        } else {
            s.push(c);
            in_run = false;
        }
    }
    split_ws(&s).into_iter().map(String::from).collect()
}

fn title_words(value: &str) -> R<String> {
    Ok(slug_words(value)
        .iter()
        .map(|w| title_word(w))
        .collect::<R<Vec<_>>>()?
        .join(" "))
}

fn weekly_usage_group(label: &str) -> Option<String> {
    let c = chars(label);
    if c.len() < 14 || !ci_at(&c, 0, "weekly") || !ci_at(&c, c.len() - 5, "usage") {
        return None;
    }
    let mid = &c[6..c.len() - 5];
    let lead = mid.iter().take_while(|ch| js_whitespace(**ch)).count();
    let trail = mid
        .iter()
        .rev()
        .take_while(|ch| js_whitespace(**ch))
        .count();
    if lead == 0 || trail == 0 {
        return None;
    }
    if lead == mid.len() {
        return (1..=mid.len() - 2)
            .rev()
            .find(|&p| !is_line_terminator(mid[p]))
            .map(|p| mid[p].to_string());
    }
    let core = &mid[lead..mid.len() - trail];
    (!core.iter().any(|ch| is_line_terminator(*ch))).then(|| core.iter().collect())
}

/// visible-usage.mjs `scopedModelLabel`.
pub fn scoped_model_label(w: &Win) -> R<String> {
    let label = trim(w.text("label"));
    if let Some(group) = weekly_usage_group(label) {
        return title_words(&group);
    }
    let key = w.key().unwrap_or("");
    let slug = weekly_scoped_key(key)
        .filter(|s| !s.is_empty())
        .unwrap_or(key);
    let words = title_words(slug)?;
    Ok(if !words.is_empty() {
        words
    } else if !label.is_empty() {
        label.to_string()
    } else {
        "Usage".into()
    })
}

fn clear_word(name: &str) -> R<String> {
    Ok(match name {
        "five_hour" => "session".into(),
        "seven_day" => "weekly".into(),
        "seven_day_overage_included" => "Fable included usage".into(),
        "seven_day_fable" => String::new(),
        _ => match weekly_scoped_key(name) {
            Some(slug) => format!("{} weekly", title_words(slug)?),
            None => slug_words(name).join(" "),
        },
    })
}

pub(crate) fn clears_text(w: &Win) -> R<String> {
    let mut words = Vec::new();
    for target in array(w.get("clears")) {
        if let Value::String(name) = target {
            let word = clear_word(name)?;
            if !word.is_empty() {
                words.push(word);
            }
        }
    }
    Ok(if words.is_empty() {
        String::new()
    } else {
        format!("refills {}", words.join(" + "))
    })
}

fn is_money(w: &Win) -> bool {
    ["balance", "extra_usage", "spend"]
        .iter()
        .any(|k| is_str(w.get("kind"), k))
}

fn is_off(w: &Win) -> bool {
    is_false(w.get("enabled"))
}

fn is_unlimited(w: &Win) -> bool {
    is_true(w.get("unlimited")) && !is_off(w)
}

/// view-model.mjs `isMeterWindow`.
pub fn is_meter(w: &Win) -> bool {
    !is_money(w) && !is_unlimited(w)
}

pub(super) fn tells_usage(w: &Win) -> bool {
    if !is_money(w) {
        return true;
    }
    if is_unlimited(w) || is_off(w) {
        return true;
    }
    w.num("used").is_some()
        || w.num("remaining").is_some()
        || w.num("limit").is_some()
        || used_percent(w).is_some()
}

/// view-model.mjs `usedPercent` over a bare window-shaped object (an analytics history point is read by the
/// same rule as a live window).
pub fn used_percent_map(m: &Map<String, Value>) -> Option<f64> {
    let num = |k: &str| finite(m.get(k));
    match (num("usedPercent"), num("remainingPercent")) {
        (Some(u), _) if u >= 0.0 => Some(u),
        (_, Some(r)) if (0.0..=100.0).contains(&r) => Some(100.0 - r),
        _ => None,
    }
}

/// Whether the window's own read failed: its number describes nothing and is not shown.
pub fn read_failed(w: &Win) -> bool {
    w.get("status")
        .and_then(Value::as_str)
        .is_some_and(|status| !matches!(status, "ok" | "cached"))
}

/// Whether the window's number is the last one kept from an earlier read, not one the account just answered with.
pub fn kept_reading(account: Acc, w: &Win) -> bool {
    is_str(w.get("status"), "cached") || !is_str(account.get("status"), "ok")
}

/// When the window was read: its own instant, else its account's.
pub fn sampled_at(account: Acc, w: Option<&Win>) -> R<Option<i64>> {
    Ok(match valid_date(w.and_then(|w| w.get("sampledAt")))? {
        Some(at) => Some(at),
        None => valid_date(account.get("sampledAt"))?,
    })
}

fn reports_used_percent(w: &Win) -> bool {
    w.num("usedPercent").is_some_and(|used| used >= 0.0)
}

fn display_percent(cx: &Ctx, w: &Win) -> Option<f64> {
    let percent = used_percent(w)?;
    if reports_used_percent(w) {
        cx.quota_number(Some(percent))
    } else {
        cx.quota_number(w.num("remainingPercent"))?;
        Some(percent)
    }
}

fn percent_text(cx: &Ctx, w: Option<&Win>, percent: f64) -> R<String> {
    if w.is_some_and(reports_used_percent) {
        cx.nf2(percent)
    } else {
        cx.quota_arithmetic_text(percent)
    }
}

/// view-model.mjs `usedPercent`.
pub fn used_percent(w: &Win) -> Option<f64> {
    used_percent_map(w.object())
}

fn has_with_gap(d: &[char], a: &str, b: &str) -> bool {
    let n = a.chars().count();
    (0..d.len()).any(|i| {
        ci_at(d, i, a)
            && (ci_at(d, i + n, b) || (i + n < d.len() && dot(d[i + n]) && ci_at(d, i + n + 1, b)))
    })
}
fn bounded_word(d: &[char], w: &str) -> bool {
    let n = w.chars().count();
    (0..d.len()).any(|i| {
        ci_at(d, i, w) && (i == 0 || !is_word(d[i - 1])) && (i + n == d.len() || !is_word(d[i + n]))
    })
}

/// view-model.mjs `period`.
pub fn period(w: &Win) -> &'static str {
    let explicit_null = matches!(w.get("windowMinutes"), Some(Value::Null));
    let d = if explicit_null {
        w.text("key").to_string()
    } else {
        description(w)
    };
    let c = chars(&d);
    let minutes = w.num("windowMinutes");
    if minutes == Some(300.0)
        || has_with_gap(&c, "five", "hour")
        || has_with_gap(&c, "5", "hour")
        || bounded_word(&c, "5h")
        || ci_contains(&d, "5 hours")
        || ci_contains(&d, "rolling")
    {
        return "5h";
    }
    if minutes == Some(10080.0)
        || has_with_gap(&c, "seven", "day")
        || ci_contains(&d, "weekly")
        || bounded_word(&c, "week")
        || has_with_gap(&c, "7", "day")
    {
        return "week";
    }
    if ci_contains(&d, "month") {
        return "month";
    }
    "other"
}

/// antigravity-data.mjs `antigravityService`: which Google quota service a window's key names.
pub fn antigravity_service(key: Option<&str>) -> &'static str {
    match key {
        Some(k) if k.starts_with("cli-") => "cli",
        _ => "app",
    }
}

/// antigravity-data.mjs `antigravityWindowLabel`.
pub fn antigravity_window_label(w: &Win) -> String {
    if let Some((_, label)) = ANTIGRAVITY_LABELS.iter().find(|(k, _)| Some(*k) == w.key()) {
        return (*label).into();
    }
    let label = w.text("label");
    if label.is_empty() {
        "Usage".into()
    } else {
        label.into()
    }
}

/// Whether the key is one of Home's four canonical Antigravity columns (T3's).
pub fn antigravity_canonical(key: &str) -> bool {
    antigravity_columns().any(|(k, _)| k == key)
}
/// Home's canonical Antigravity columns, in order: T3's (Antigravity CLI) four.
pub fn antigravity_columns() -> impl Iterator<Item = (&'static str, &'static str)> {
    ANTIGRAVITY_LABELS
        .into_iter()
        .filter(|(k, _)| antigravity_service(Some(k)) == "cli")
}

fn or_text(first: Option<&str>, rest: &str, last: &str) -> String {
    match first {
        Some(s) if !s.is_empty() => s.into(),
        _ if !rest.is_empty() => rest.into(),
        _ => last.into(),
    }
}

/// view-model.mjs `windowLabel`.
pub fn window_label(provider: Option<&str>, w: &Win) -> R<String> {
    if is_fable(w) {
        return Ok("Fable".into());
    }
    if is_weekly_scoped(w) {
        return scoped_model_label(w);
    }
    let p = period(w);
    let key = w.key().unwrap_or("undefined");
    let label = w.text("label");
    Ok(match provider {
        Some("antigravity") => antigravity_window_label(w),
        Some("cursor") => or_text(
            lookup(
                &[
                    ("plan-reported", "Included"),
                    ("autoPercentUsed", "Cursor models"),
                    ("apiPercentUsed", "Other models"),
                ],
                key,
            )?,
            label,
            "Usage",
        ),
        Some("zai") => or_text(
            lookup(
                &[
                    ("usage-1", "5h tokens"),
                    ("usage-2", "Weekly tokens"),
                    ("usage-3", "Monthly requests"),
                ],
                key,
            )?,
            label,
            "Usage",
        ),
        Some("codex" | "claude" | "kimi-code" | "opencode-go" | "muse" | "qwen") => or_text(
            match p {
                "5h" => Some("5-hour"),
                "week" => Some("Weekly"),
                "month" => Some("Monthly"),
                _ => None,
            },
            label,
            "Usage",
        ),
        _ => or_text(None, label, "Usage"),
    })
}

/// view-model.mjs `shortWindowLabel`.
pub fn short_window_label(provider: Option<&str>, w: &Win) -> R<String> {
    if provider != Some("antigravity") {
        return window_label(provider, w);
    }
    let short = lookup(&ANTIGRAVITY_SHORTS, w.key().unwrap_or("undefined"))?;
    match short {
        Some(s) => Ok(s.into()),
        None => window_label(provider, w),
    }
}

/// view-model.mjs `fullWindowLabel`.
pub fn full_window_label(provider: Option<&str>, w: &Win) -> R<String> {
    if is_fable(w) {
        return Ok("Fable weekly".into());
    }
    let label = w.text("label");
    if provider == Some("codex") {
        let mapped = lookup(&[("week", "Weekly"), ("5h", "5-hour")], label)?;
        return match mapped {
            Some(s) => Ok(s.into()),
            None if !label.is_empty() => Ok(label.into()),
            None => window_label(provider, w),
        };
    }
    if provider == Some("claude") {
        return Ok(or_text(
            lookup(&[("Five-hour usage", "5-hour usage")], label)?,
            label,
            "Usage",
        ));
    }
    Ok(or_text(None, label, "Usage"))
}

/// view-model.mjs `pendingReset`, at the composer's own clock (the Analytics rows read it without a `Ctx`).
pub fn pending_reset_at(account: Acc, w: &Win, now: i64) -> R<bool> {
    if !is_meter(w) || is_false(w.get("enabled")) || used_percent(w).is_none() {
        return Ok(false);
    }
    let Some(reset) = valid_date(w.get("resetAt"))? else {
        return Ok(false);
    };
    if reset > now {
        return Ok(false);
    }
    Ok(sampled_at(account, Some(w))?.is_none_or(|t| t < reset))
}

/// view-model.mjs `pendingReset`.
pub fn pending_reset(cx: &Ctx, account: Acc, w: Option<&Win>) -> R<bool> {
    match w {
        Some(w) => pending_reset_at(account, w, cx.fmt.now),
        None => Ok(false),
    }
}

fn reset_clock(cx: &Ctx, at: i64) -> R<String> {
    if cx.fmt.same_day(at, cx.fmt.now)? {
        cx.fmt.clock(at)
    } else {
        cx.fmt.day_clock(at)
    }
}

/// view-model.mjs `exact`: `prefix` and the time, or `''`.
pub fn exact(cx: &Ctx, value: Option<&Value>, prefix: &str) -> R<String> {
    Ok(match valid_date(value)? {
        Some(t) => format!("{prefix}{}", cx.fmt.date_time(t)?),
        None => String::new(),
    })
}

/// view-model.mjs `expiryText`.
pub fn expiry_text(cx: &Ctx, value: Option<&Value>, prefix: &str) -> R<String> {
    let passed = valid_date(value)?.is_some_and(|t| t <= cx.fmt.now);
    exact(
        cx,
        value,
        if passed {
            "Reported expiry passed "
        } else {
            prefix
        },
    )
}

/// view-model.mjs `unitAmount`.
pub fn unit_amount(value: Option<f64>, unit: Option<&str>) -> R<String> {
    let Some(x) = value else {
        return Ok(String::new());
    };
    if unit == Some("USD") {
        return money(x);
    }
    let u = match unit {
        Some(u) if !u.is_empty() => {
            if x == 1.0 {
                u.strip_suffix('s').unwrap_or(u)
            } else {
                u
            }
        }
        _ => "",
    };
    Ok(if u.is_empty() {
        nf2(x)?
    } else {
        format!("{} {u}", nf2(x)?)
    })
}

fn compact_amount(x: f64) -> R<String> {
    if x.abs() >= 1e6 { compact(x) } else { nf2(x) }
}

fn sampled_text(cx: &Ctx, account: Acc, w: Option<&Win>) -> R<String> {
    Ok(match sampled_at(account, w)? {
        Some(t) => format!("{} · {}", cx.date_time(t)?, cx.relative_ms(t)),
        None => String::new(),
    })
}

fn kept(cx: &Ctx, w: Option<&Win>, part: Part, compute: impl FnOnce() -> R<String>) -> R<String> {
    match (&cx.memo, w) {
        (Some(memo), Some(w)) => match memo.window(w.object()) {
            Some((a, i)) => {
                let spec = w.spec();
                let expires = spec
                    .expires_idx
                    .and_then(|j| u32::try_from(j).ok())
                    .unwrap_or(u32::MAX);
                memo.text(Key::Window(part, a, i, expires, spec.plan_expiry), compute)
            }
            None => compute(),
        },
        _ => compute(),
    }
}

/// Options of `meterView`.
pub struct MeterOpts<'s> {
    /// `naText`.
    pub na_text: &'s str,
    /// The label, `''` for the window's own.
    pub label: &'s str,
}

impl Default for MeterOpts<'_> {
    fn default() -> Self {
        MeterOpts {
            na_text: "Unavailable",
            label: "",
        }
    }
}

/// view-model.mjs `meterView`.
pub fn meter_view(cx: &Ctx, account: Acc, w: Option<&Win>, opts: MeterOpts) -> R<MeterView> {
    let provider = str_field(account.get("provider"))?;
    let window_status = w.and_then(|w| w.get("status")).and_then(Value::as_str);
    let failed = w.is_some_and(read_failed);
    let off = w.is_some_and(is_off);
    let pending = !failed && pending_reset(cx, account, w)?;
    let reported = w.and_then(used_percent);
    let value = if failed || pending || off {
        None
    } else {
        w.and_then(|w| display_percent(cx, w))
    };
    let has_value = value.is_some() && !w.is_some_and(|w| is_true(w.get("unlimited")));
    let unit = w.map(|w| w.text("unit")).unwrap_or("");
    let num = |k: &str| cx.quota_number(w.and_then(|w| w.num(k)));
    let restates = w.is_some_and(
        |w| matches!(w.get("limit"), Some(Value::Number(n)) if n.as_f64() == Some(100.0)),
    ) && unit.is_empty();
    let amount = match (num("used"), num("limit")) {
        (Some(used), Some(limit)) if !failed && !pending && !restates && limit > 0.0 => {
            kept(cx, w, Part::Amount, || {
                Ok(format!(
                    "{} of {}{}",
                    compact(used)?,
                    compact_amount(limit)?,
                    if unit.is_empty() {
                        String::new()
                    } else {
                        format!(" {unit}")
                    }
                ))
            })?
        }
        _ => String::new(),
    };
    let reset_at = if failed {
        None
    } else {
        w.and_then(|w| w.get("resetAt"))
    };
    let reset_ms = valid_date(reset_at)?;
    let label = if !opts.label.is_empty() {
        opts.label.to_string()
    } else {
        match w {
            Some(w) => kept(cx, Some(w), Part::Label, || window_label(provider, w))?,
            None => "Usage".into(),
        }
    };
    let full_label = match w {
        Some(w) => kept(cx, Some(w), Part::FullLabel, || {
            full_window_label(provider, w)
        })?,
        None if !opts.label.is_empty() => opts.label.into(),
        None => "Usage".into(),
    };
    let v = value.unwrap_or(0.0);
    let rejected = !pending && value.is_none() && (reported.is_some() || failed);
    let pending_clock = match (pending, reset_ms) {
        (true, Some(t)) => Some(reset_clock(cx, t)?),
        _ => None,
    };
    let id = text(account.get("id"));
    let key = match w.map(|w| w.text("key")) {
        Some(k) if !k.is_empty() => k,
        _ => "missing",
    };
    Ok(MeterView {
        key: format!("{id}|{key}"),
        label,
        full_label,
        has_value,
        value: if rejected {
            None
        } else {
            Some(if has_value { v } else { 0.0 })
        },
        value_text: if has_value {
            percent_text(cx, w, v)?
        } else {
            String::new()
        },
        over_text: if has_value && v > 100.0 {
            cx.quota_arithmetic_text(v - 100.0)?
        } else {
            String::new()
        },
        reset: if has_value {
            let r = match reset_ms {
                Some(t) => cx.reset_in(t),
                None => String::new(),
            };
            if r.is_empty() {
                "no reset reported".into()
            } else {
                r
            }
        } else {
            String::new()
        },
        reset_exact: match &pending_clock {
            Some(clock) => format!("Reset at {clock} · new reading pending"),
            None if failed => String::new(),
            None => kept(cx, w, Part::ResetExact, || exact(cx, reset_at, "Resets "))?,
        },
        reset_soon: !failed
            && reset_ms.is_some_and(|t| t - cx.fmt.now < 7_200_000 && t > cx.fmt.now),
        na_text: if has_value {
            String::new()
        } else {
            match &pending_clock {
                Some(clock) => format!("Reset at {clock}"),
                None if off => "Disabled".into(),
                None => opts.na_text.into(),
            }
        },
        na_sub: if has_value || !pending {
            String::new()
        } else {
            "New reading pending".into()
        },
        amount,
        left: match num("remaining") {
            Some(r) if !failed && !pending && !unit.is_empty() => kept(cx, w, Part::Left, || {
                Ok(format!("{} left", unit_amount(Some(r), Some(unit))?))
            })?,
            _ => String::new(),
        },
        sampled: if has_value {
            sampled_text(cx, account, w)?
        } else {
            String::new()
        },
        source: {
            let compute = || {
                let status = if failed {
                    status_label(window_status)?
                } else if window_status == Some("cached") {
                    "Cached window"
                } else {
                    match status_word(account)? {
                        "Live" if !has_value && !pending => "Unavailable",
                        status => status,
                    }
                };
                source_line(cx, account, status)
            };
            if pending {
                compute()?
            } else {
                kept(
                    cx,
                    w,
                    if has_value {
                        Part::Source
                    } else {
                        Part::SourceWithoutReading
                    },
                    compute,
                )?
            }
        },
        caption: String::new(),
        caption_tip: String::new(),
    })
}

pub(super) fn source_line(cx: &Ctx, account: Acc, status: &str) -> R<String> {
    Ok([
        or_text(str_field(account.get("source"))?, "", "Unknown source"),
        cx.host_label(account)?,
        status.into(),
    ]
    .join(" · "))
}

/// view-model.mjs `emptyCell`.
pub fn empty_cell() -> MeterView {
    MeterView {
        value: Some(0.0),
        ..MeterView::default()
    }
}

/// view-model.mjs `statusWord`.
pub fn status_word(account: Acc) -> R<&'static str> {
    status_label(str_field(account.get("status"))?)
}

fn status_label(status: Option<&str>) -> R<&'static str> {
    let status = match status {
        Some(s) => lookup(
            &[
                ("ok", "Live"),
                ("cached", "Cached"),
                ("needs_sign_in", "Sign-in needed"),
                ("no_quota", "No quota"),
                ("error", "Refresh failed"),
                ("unavailable", "Unavailable"),
            ],
            s,
        )?,
        None => None,
    };
    Ok(status.unwrap_or("Unavailable"))
}

/// A Z.ai row that counts all reset packs of one kind.
pub fn rolled_up_packs(account: Acc, w: &Win) -> bool {
    is_str(account.get("provider"), "zai") && reset_pack_summary(w.text("key"))
}

/// view-model.mjs `cacheProvenance`.
pub fn cache_provenance(cx: &Ctx, account: Acc, w: &Win) -> R<String> {
    if !is_str(w.get("status"), "cached") {
        return Ok(String::new());
    }
    Ok(match sampled_at(account, Some(w))? {
        Some(t) => format!("cached, sampled {}", cx.relative_ms(t)),
        None => "cached".into(),
    })
}

fn joined(parts: &[String]) -> String {
    parts
        .iter()
        .filter(|p| !p.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join(" · ")
}

fn more_than_one(v: Option<&Value>) -> R<bool> {
    match v {
        None | Some(Value::Null) | Some(Value::Bool(_)) => Ok(false),
        Some(Value::Number(n)) => Ok(n.as_f64().is_some_and(|x| x > 1.0)),
        _ => Err(Decline("coercion")),
    }
}

fn strip_prefix_ci<'s>(s: &'s str, prefix: &str) -> Option<&'s str> {
    let c = chars(s);
    ci_at(&c, 0, prefix).then(|| {
        let n: usize = c[..prefix.chars().count()]
            .iter()
            .map(|ch| ch.len_utf8())
            .sum();
        &s[n..]
    })
}

/// The money rule of a balance, spend or extra-usage window: every number it knows is shown, and "Unavailable" stands
/// only where it knows none. The value and unit are the amount, `beside` the rest of the numbers and any state word.
struct MoneyWords {
    value: String,
    unit: String,
    beside: Vec<String>,
}

impl MoneyWords {
    /// The whole phrase this window says when it is switched on: every known number, in Home's words.
    fn phrase(&self) -> String {
        [self.value.clone(), self.unit.clone(), self.beside.join(" ")]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

fn money_words(cx: &Ctx, w: &Win) -> R<MoneyWords> {
    let kind = w.text("kind");
    let unit = Some(w.text("unit"));
    let amount = |value: f64| unit_amount(cx.quota_number(Some(value)), unit);
    let used = w.num("used");
    let left = w.num("remaining");
    let limit = w.num("limit");
    let used_text = match used {
        Some(value) => Some(amount(value)?),
        None => None,
    };
    let left_text = match left {
        Some(value) => Some(amount(value)?),
        None => None,
    };
    let limit_text = match limit {
        Some(value) => Some(amount(value)?),
        None => None,
    };
    let percent = display_percent(cx, w);
    let percent_text_of = match percent {
        Some(value) => Some(percent_text(cx, Some(w), value)?),
        None => None,
    };
    let mut beside = Vec::new();
    let limits = |word: &str| limit_text.as_ref().map(|text| format!("of {text} {word}"));
    let (value, rest) = match kind {
        "balance" => match (&left_text, limits("left")) {
            (Some(text), Some(of)) => (text.clone(), of),
            (Some(text), None) => (text.clone(), String::new()),
            (None, _) => match (&used_text, limits("used")) {
                (Some(text), Some(of)) => (text.clone(), of),
                (Some(text), None) => (text.clone(), "used".into()),
                (None, _) => match (&percent_text_of, &limit_text) {
                    (Some(text), Some(total)) => {
                        beside.push(format!("of {total}"));
                        (text.clone(), String::new())
                    }
                    (Some(text), None) => (text.clone(), String::new()),
                    (None, Some(total)) => (format!("Limit {total}"), String::new()),
                    (None, None) => ("Unavailable".into(), String::new()),
                },
            },
        },
        "spend" => match (&used_text, limits("spent")) {
            (Some(text), Some(of)) => (text.clone(), of),
            (Some(text), None) => (text.clone(), "spent".into()),
            (None, _) => match (&left_text, limits("left")) {
                (Some(text), Some(of)) => (text.clone(), of),
                (Some(text), None) => (format!("{text} left"), String::new()),
                (None, _) => match (&percent_text_of, &limit_text) {
                    (Some(text), Some(total)) => {
                        beside.push(format!("of {total}"));
                        (text.clone(), String::new())
                    }
                    (Some(text), None) => (text.clone(), String::new()),
                    (None, Some(total)) => (format!("Limit {total}"), String::new()),
                    (None, None) => ("Unavailable".into(), String::new()),
                },
            },
        },
        _ => match (&used_text, &limit_text) {
            (Some(text), Some(total)) => {
                beside.push(format!("of {total}"));
                (text.clone(), "used".into())
            }
            (Some(text), None) => (text.clone(), "used".into()),
            (None, _) => match (&percent_text_of, &limit_text) {
                (Some(text), Some(total)) => {
                    beside.push(format!("of {total}"));
                    (text.clone(), String::new())
                }
                (Some(text), None) => (text.clone(), String::new()),
                (None, _) => match (&left_text, limits("left")) {
                    (Some(text), Some(of)) => (text.clone(), of),
                    (Some(text), None) => (format!("{text} left"), String::new()),
                    (None, Some(total)) => (format!("Limit {total}"), String::new()),
                    (None, None) => ("Unavailable".into(), String::new()),
                },
            },
        },
    };
    let leads_with_used = used_text.is_some() && kind != "balance";
    let mut shows_used = leads_with_used;
    if leads_with_used {
        if let Some(text) = &left_text {
            beside.push(format!("{text} left"));
        }
    } else if kind == "balance"
        && left_text.is_some()
        && let Some(shown) = &used_text
        && used != Some(0.0)
    {
        beside.push(format!("{shown} used"));
        shows_used = true;
    }
    let percent_shown = percent_text_of.as_ref().is_some_and(|text| *text == value);
    if let Some(text) = &percent_text_of
        && !percent_shown
        && !(shows_used && limit_text.is_some())
    {
        beside.push(text.clone());
    }
    Ok(MoneyWords {
        value,
        unit: rest,
        beside,
    })
}

/// A switched-off spend or extra-usage window leads with Off and carries the numbers it knows beside it.
fn switched_off_numbers(words: &MoneyWords) -> String {
    let phrase = words.phrase();
    if phrase == "Unavailable" {
        String::new()
    } else {
        phrase
    }
}

/// view-model.mjs `amountView`.
pub fn amount_view(cx: &Ctx, account: Acc, w: &Win, no_expiry: bool) -> R<AmountView> {
    let unit = w.text("unit");
    let unit_opt = Some(unit);
    let mut label = w.text("label").to_string();
    for (from, to) in [
        ("Additional credit pack", "Credit pack"),
        ("Listed active credit packs", "Active packs listed"),
        ("Rate-limit resets available", "Rate-limit resets left"),
    ] {
        if let Some(rest) = strip_prefix_ci(&label, from) {
            label = format!("{to}{rest}");
        }
    }
    let expires = if no_expiry {
        String::new()
    } else {
        expiry_text(cx, w.get("expiresAt"), "Expires ")?
    };
    let num = |k: &str| cx.quota_number(w.num(k));
    let value: String;
    let (mut suffix, mut sub, mut icon, mut spent) =
        (String::new(), String::new(), "wallet", false);
    let remaining_zero =
        matches!(w.get("remaining"), Some(Value::Number(n)) if n.as_f64() == Some(0.0));
    let or_unavailable = |s: String| {
        if s.is_empty() {
            "Unavailable".to_string()
        } else {
            s
        }
    };
    let reset = || exact(cx, w.get("resetAt"), "Resets ");
    if !is_money(w) && is_true(w.get("unlimited")) {
        value = if is_off(w) { "Disabled" } else { "Unlimited" }.into();
        sub = joined(&[reset()?, expires]);
    } else if rolled_up_packs(account, w) && w.num("limit").is_some() {
        icon = "pack";
        value = or_unavailable(unit_amount(num("remaining"), None)?);
        if let Some(limit) = num("limit") {
            suffix = format!("of {} left", unit_amount(Some(limit), unit_opt)?);
        }
        spent = remaining_zero;
        sub = joined(&[
            match num("used") {
                Some(u) if u > 0.0 => format!("{} used", nf2(u)?),
                _ => String::new(),
            },
            if no_expiry {
                String::new()
            } else {
                let prefix = if more_than_one(w.get("remaining"))? {
                    "Next expires "
                } else {
                    "Expires "
                };
                expiry_text(cx, w.get("expiresAt"), prefix)?
            },
        ]);
    } else if ci_contains(w.text("label"), "pack") && w.num("limit").is_some() {
        icon = "pack";
        value = or_unavailable(unit_amount(num("remaining"), None)?);
        if let Some(limit) = num("limit") {
            suffix = format!("of {} left", unit_amount(Some(limit), unit_opt)?);
        }
        spent = remaining_zero;
        sub = joined(&[
            if spent {
                "Used up".into()
            } else {
                String::new()
            },
            expires,
        ]);
    } else if is_str(w.get("kind"), "spend") {
        let words = money_words(cx, w)?;
        if is_off(w) {
            value = "Off".into();
            sub = joined(&[switched_off_numbers(&words), reset()?]);
        } else {
            value = words.value;
            suffix = words.unit;
            let beside = joined(&words.beside);
            sub = joined(&[beside, reset()?]);
        }
    } else if is_str(w.get("kind"), "extra_usage") {
        icon = "zap";
        let words = money_words(cx, w)?;
        let percent_shown = w.num("used").is_none() && display_percent(cx, w).is_some();
        let mut beside = words.beside.clone();
        if percent_shown {
            beside.push(expires.clone());
        }
        if is_off(w) {
            value = "Off".into();
            sub = joined(&[switched_off_numbers(&words), joined(&beside)]);
        } else {
            value = words.value;
            suffix = words.unit;
            sub = joined(&beside);
        }
    } else if unit == "resets" {
        icon = "rotate";
        if let (Some(u), Some(l)) = (num("used"), num("limit")) {
            value = nf2(u)?;
            suffix = format!("of {} used", unit_amount(Some(l), Some("resets"))?);
        } else {
            value = or_unavailable(unit_amount(num("remaining"), Some("resets"))?);
        }
        sub = joined(&[
            expires,
            clears_text(w)?,
            if w.key() == Some("session_reset_allowance") {
                exact(cx, w.get("resetAt"), "Next available ")?
            } else {
                String::new()
            },
        ]);
    } else if unit == "packs" {
        icon = "pack";
        value = or_unavailable(unit_amount(num("remaining"), Some("packs"))?);
    } else if w.key() == Some(super::API_CREDITS_KEY) {
        icon = "wallet";
        let estimated = is_true(w.get("estimated"));
        let show_used_in_sub: bool;
        if is_true(w.get("exhausted")) {
            value = "Exhausted".into();
            spent = true;
            show_used_in_sub = false;
        } else if is_false(w.get("enabled")) {
            value = "Disabled".into();
            show_used_in_sub = false;
        } else if is_true(w.get("unlimited")) {
            value = "Unlimited".into();
            show_used_in_sub = false;
        } else if let Some(rem) = num("remaining") {
            value = unit_amount(Some(rem), unit_opt)?;
            suffix = match num("limit") {
                Some(limit) if limit > 0.0 => {
                    format!("of {} left", unit_amount(Some(limit), unit_opt)?)
                }
                _ => "left".into(),
            };
            spent = remaining_zero;
            show_used_in_sub = true;
        } else if let Some(used) = num("used") {
            value = unit_amount(Some(used), unit_opt)?;
            suffix = match num("limit") {
                Some(limit) if limit > 0.0 => {
                    format!("of {} used", unit_amount(Some(limit), unit_opt)?)
                }
                _ => "used".into(),
            };
            show_used_in_sub = false;
        } else if let Some(limit) = num("limit") {
            value = format!("Limit {}", unit_amount(Some(limit), unit_opt)?);
            show_used_in_sub = false;
        } else {
            value = "Unavailable".into();
            show_used_in_sub = false;
        }
        let same_exp = valid_date(w.get("expiresAt"))?.is_some()
            && valid_date(w.get("expiresAt"))? == valid_date(w.get("resetAt"))?;
        sub = joined(&[
            if estimated {
                "Estimate".into()
            } else {
                String::new()
            },
            if show_used_in_sub {
                match num("used") {
                    Some(u) if u > 0.0 => format!("{} used", unit_amount(Some(u), unit_opt)?),
                    _ => String::new(),
                }
            } else {
                String::new()
            },
            reset()?,
            if same_exp { String::new() } else { expires },
        ]);
    } else if is_money(w) {
        let words = money_words(cx, w)?;
        value = words.value;
        suffix = words.unit;
        let mut beside = words.beside;
        if is_off(w) {
            beside.push("Off".into());
        }
        beside.push(expires.clone());
        sub = joined(&beside);
    } else {
        value = match (num("remaining"), num("used")) {
            (Some(r), _) => unit_amount(Some(r), unit_opt)?,
            (None, Some(u)) => format!("{} used", unit_amount(Some(u), unit_opt)?),
            _ => "Unavailable".into(),
        };
        sub = joined(&[if is_off(w) { "Off" } else { "" }.into(), expires]);
    }
    if is_money(w) && is_unlimited(w) && w.key() != Some(super::API_CREDITS_KEY) {
        let own_reset = if is_str(w.get("kind"), "spend") {
            String::new()
        } else {
            reset()?
        };
        sub = joined(&["Unlimited".into(), sub, own_reset]);
    }
    Ok(AmountView {
        key: format!("{}|{}", text(account.get("id")), w.text("key")),
        label: if label.is_empty() {
            "Balance".into()
        } else {
            label
        },
        value,
        unit: suffix,
        sub: joined(&[sub, cache_provenance(cx, account, w)?]),
        icon: icon.into(),
        spent,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_weekly_usage_label_follows_the_regex_backtracking() {
        assert_eq!(
            weekly_usage_group("Weekly Opus usage").as_deref(),
            Some("Opus")
        );
        assert_eq!(
            weekly_usage_group("weekly  Sonnet 4  usage").as_deref(),
            Some("Sonnet 4")
        );
        assert_eq!(
            weekly_usage_group("Weekly a usage usage").as_deref(),
            Some("a usage")
        );
        assert_eq!(weekly_usage_group("Weekly a\nb usage"), None);
        assert_eq!(
            weekly_usage_group("Weekly\n opus usage").as_deref(),
            Some("opus")
        );
        assert_eq!(weekly_usage_group("weekly   usage").as_deref(), Some(" "));
        assert_eq!(weekly_usage_group("Weeklyopus usage"), None);
    }

    fn meter_ctx() -> (Ctx, serde_json::Map<String, Value>) {
        let zone = Zone::proven(0, aac_num::ecma::MAX_TIME, &[[0, 0]])
            .expect("a UTC zone over the whole time domain");
        let fmt = Fmt::fed(
            std::sync::Arc::new(Ranks::new()),
            STYLES[0],
            zone,
            1_790_867_760_000,
        );
        let cx = Ctx {
            fmt,
            computers: vec![],
            updated_at: None,
            memo: None,
            partial_quota_numbers: false,
        };
        let account = serde_json::json!({
            "id": "claude:pending",
            "provider": "claude",
            "status": "ok",
            "source": "Native quota",
            "platform": "mac",
            "sampledAt": "2026-10-01T14:31:00.000Z",
        });
        let Value::Object(account) = account else {
            unreachable!()
        };
        (cx, account)
    }

    fn meter_win(m: &serde_json::Map<String, Value>) -> Win<'_> {
        Win {
            m,
            expires: None,
            expires_idx: None,
            plan_expiry: false,
            idx: 0,
        }
    }

    fn win_map(v: Value) -> serde_json::Map<String, Value> {
        let Value::Object(m) = v else { unreachable!() };
        m
    }

    #[test]
    fn a_pending_reset_meter_keeps_the_accounts_status_word() {
        let (cx, account) = meter_ctx();
        let w = win_map(serde_json::json!({
            "key": "five_hour",
            "kind": "rate_limit",
            "label": "Five-hour usage",
            "usedPercent": 88,
            "resetAt": "2026-10-01T14:46:00.000Z",
        }));
        let view = meter_view(&cx, &account, Some(&meter_win(&w)), MeterOpts::default())
            .expect("pending meter builds");
        assert!(!view.has_value);
        assert_eq!(view.na_sub, "New reading pending");
        assert!(
            view.source.ends_with("· Live"),
            "pending source keeps Live: {}",
            view.source
        );

        let missing =
            meter_view(&cx, &account, None, MeterOpts::default()).expect("missing meter builds");
        assert!(!missing.has_value);
        assert!(
            missing.source.ends_with("· Unavailable"),
            "a real no-value meter stays Unavailable: {}",
            missing.source
        );
    }

    #[test]
    fn a_failed_meter_shows_no_amount_or_left() {
        let (cx, account) = meter_ctx();
        let numbers = |status: &str| {
            win_map(serde_json::json!({
                "key": "five_hour",
                "kind": "rate_limit",
                "label": "Five-hour usage",
                "status": status,
                "usedPercent": 40,
                "used": 40,
                "limit": 100,
                "remaining": 60,
                "unit": "requests",
                "resetAt": "2026-10-02T15:16:00.000Z",
            }))
        };
        let failed = numbers("unavailable");
        let view = meter_view(
            &cx,
            &account,
            Some(&meter_win(&failed)),
            MeterOpts::default(),
        )
        .expect("failed meter builds");
        assert!(!view.has_value);
        assert_eq!(view.amount, "", "no amount on a failed meter");
        assert_eq!(view.left, "", "no left on a failed meter");

        let healthy = numbers("ok");
        let view = meter_view(
            &cx,
            &account,
            Some(&meter_win(&healthy)),
            MeterOpts::default(),
        )
        .expect("healthy meter builds");
        assert!(view.has_value);
        assert!(!view.amount.is_empty(), "amount still shows: {view:?}");
        assert!(!view.left.is_empty(), "left still shows: {view:?}");
    }

    #[test]
    fn a_meter_that_becomes_pending_within_one_generation_reads_live() {
        let dashboard = serde_json::json!({
            "accounts": [{
                "id": "claude:pending",
                "provider": "claude",
                "status": "ok",
                "source": "Native quota",
                "platform": "mac",
                "sampledAt": "2026-10-01T14:31:00.000Z",
                "windows": [{
                    "key": "five_hour",
                    "kind": "rate_limit",
                    "label": "Five-hour usage",
                    "usedPercent": 1e16,
                    "resetAt": "2026-10-01T14:46:00.000Z",
                }],
            }],
        });
        let zone = Zone::proven(0, aac_num::ecma::MAX_TIME, &[[0, 0]])
            .expect("a UTC zone over the whole time domain");
        let memo = crate::home::memo::Memos::default().get(&dashboard, &zone, STYLES[0]);
        let ranks = std::sync::Arc::new(Ranks::new());
        let at = |now: i64| Ctx {
            fmt: Fmt::fed(ranks.clone(), STYLES[0], zone.clone(), now),
            computers: vec![],
            updated_at: None,
            memo: Some(memo.clone()),
            partial_quota_numbers: true,
        };
        let account = dashboard["accounts"][0]
            .as_object()
            .expect("account object");
        let window = account["windows"][0].as_object().expect("window object");

        let before = meter_view(
            &at(1_790_865_600_000),
            account,
            Some(&meter_win(window)),
            MeterOpts::default(),
        )
        .expect("rejected meter builds");
        assert!(!before.has_value);
        assert_eq!(before.na_sub, "");
        assert!(
            before.source.ends_with("· Unavailable"),
            "before the reset: {}",
            before.source
        );

        let after = meter_view(
            &at(1_790_867_760_000),
            account,
            Some(&meter_win(window)),
            MeterOpts::default(),
        )
        .expect("pending meter builds");
        assert!(!after.has_value);
        assert_eq!(
            after.na_sub, "New reading pending",
            "the meter is pending now"
        );
        assert!(
            after.source.ends_with("· Live"),
            "pending within one generation reads Live, not the memoized word: {}",
            after.source
        );
    }

    #[test]
    fn subscription_words_match_the_regex() {
        let w = |label: &str| {
            let m = serde_json::json!({ "key": "x", "label": label });
            let Value::Object(m) = m else { unreachable!() };
            m
        };
        for (label, want) in [
            ("Plan subscription", true),
            ("plan_subscription ends", true),
            ("subscription", true),
            ("plansubscription", true),
            ("xplansubscription", false),
            ("Subscriptions", false),
            ("my-subscription", true),
            ("xplan subscription", true),
        ] {
            let m = w(label);
            let win = Win {
                m: &m,
                expires: None,
                expires_idx: None,
                plan_expiry: false,
                idx: 0,
            };
            assert_eq!(subscription(&win), want, "{label}");
        }
    }

    #[test]
    fn api_credits_amount_view_formats_remaining_limit_and_reset() {
        let zone =
            crate::js::Zone::proven(0, aac_num::ecma::MAX_TIME, &[[0, 0]]).expect("UTC zone");
        let cx = super::super::Ctx {
            fmt: crate::js::Fmt::fed(
                std::sync::Arc::new(crate::js::Ranks::new()),
                crate::js::STYLES[0],
                zone,
                1_796_840_000_000,
            ),
            computers: vec![],
            updated_at: None,
            memo: None,
            partial_quota_numbers: false,
        };
        let account = serde_json::json!({
            "id": "claude:party",
            "provider": "claude",
            "windows": [
                {
                    "key": "api_credits",
                    "label": "API credits",
                    "usedPercent": null,
                    "remainingPercent": null,
                    "resetAt": "2027-01-01T00:00:00Z",
                    "windowMinutes": null,
                    "used": 12.5,
                    "limit": 200.0,
                    "unit": "USD",
                    "kind": "balance",
                    "remaining": 187.5,
                    "estimated": true,
                    "expiresAt": "2027-01-01T00:00:00Z"
                },
                {
                    "key": "api_credits",
                    "label": "API credits",
                    "usedPercent": null,
                    "remainingPercent": null,
                    "resetAt": "2027-01-01T00:00:00Z",
                    "windowMinutes": null,
                    "used": 0.0,
                    "limit": 100.0,
                    "unit": "USD",
                    "kind": "balance",
                    "remaining": 100.0,
                    "estimated": true
                },
                {
                    "key": "api_credits",
                    "label": "API credits",
                    "usedPercent": null,
                    "remainingPercent": null,
                    "resetAt": "2027-01-01T00:00:00Z",
                    "windowMinutes": null,
                    "used": null,
                    "limit": 200.0,
                    "unit": "USD",
                    "kind": "balance",
                    "remaining": 0.0,
                    "estimated": false,
                    "exhausted": true,
                    "expiresAt": "2027-01-01T00:00:00Z"
                },
                {
                    "key": "api_credits",
                    "label": "API credits",
                    "kind": "balance",
                    "unit": "USD"
                }
            ]
        });
        let Some(acc) = account.as_object() else {
            panic!("account object");
        };
        let Ok(vis) = visible(Some("claude"), acc) else {
            panic!("visible");
        };
        assert_eq!(vis.len(), 4);

        let Ok(expiring) = amount_view(&cx, acc, &vis[0], false) else {
            panic!("amount_view expiring");
        };
        assert_eq!(expiring.label, "API credits");
        assert_eq!(expiring.value, "$187.50");
        assert_eq!(expiring.unit, "of $200.00 left");
        assert!(expiring.sub.contains("$12.50 used"), "{}", expiring.sub);
        assert!(expiring.sub.contains("Estimate"), "{}", expiring.sub);
        assert!(expiring.sub.contains("Resets "), "{}", expiring.sub);
        assert!(
            !expiring.sub.contains("Expires "),
            "duplicate expiry suppressed: {}",
            expiring.sub
        );
        assert!(!expiring.spent);

        let Ok(rolling) = amount_view(&cx, acc, &vis[1], false) else {
            panic!("amount_view rolling");
        };
        assert_eq!(rolling.value, "$100.00");
        assert_eq!(rolling.unit, "of $100.00 left");
        assert!(!rolling.sub.contains("used"), "{}", rolling.sub);
        assert!(rolling.sub.contains("Resets "), "{}", rolling.sub);
        assert!(!rolling.sub.contains("Expires "), "{}", rolling.sub);

        let Ok(exhausted) = amount_view(&cx, acc, &vis[2], false) else {
            panic!("amount_view exhausted");
        };
        assert_eq!(exhausted.label, "API credits");
        assert_eq!(exhausted.value, "Exhausted");
        assert_eq!(exhausted.unit, "");
        assert!(exhausted.spent);
        assert!(!exhausted.sub.contains("$0.00"), "{}", exhausted.sub);
        assert!(!exhausted.sub.contains("left"), "{}", exhausted.sub);
        assert!(exhausted.sub.contains("Resets "), "{}", exhausted.sub);

        let Ok(unknown) = amount_view(&cx, acc, &vis[3], false) else {
            panic!("amount_view unknown");
        };
        assert_eq!(unknown.value, "Unavailable");
        assert!(!unknown.value.contains("$0.00"), "{}", unknown.value);
    }
}
