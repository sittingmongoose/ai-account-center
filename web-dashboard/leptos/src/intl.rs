//! The display time zone and the browser's own `Intl` facts, ported from `public/time-format.mjs` (J-02a).
//!
//! Every displayed time follows the display time zone from Settings (`America/New_York` until one is saved): the
//! dashboard controller sets it from GET /api/accounts/preferences and after every save, and Analytics' controller
//! from its own preferences read. The served views (Home, Details, Analytics) are composed in Rust (aac-views) with
//! en-US words; what the server proves before it composes one is this browser's own `Intl`: its formatters write the
//! expected punctuation ([`home_format_probe`]) and its time zone data gives the offsets the words are written with
//! ([`zone_facts`]). Those facts must stay the browser's, never a second implementation: every value here is read
//! from `Intl` through `js_sys`, and only the arithmetic over it (day starts, offset search) is Rust. That arithmetic
//! is generic over [`Wall`] so host tests run it against a stand-in zone.

use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::HashMap;
use wasm_bindgen::{JsCast, JsValue};

pub const DEFAULT_DISPLAY_TIME_ZONE: &str = "America/New_York";

const H: f64 = 3_600_000.0;
const DAY: f64 = 86_400_000.0;

thread_local! {
    static DISPLAY_ZONE: RefCell<String> = RefCell::new(DEFAULT_DISPLAY_TIME_ZONE.to_string());
    /// The display zone's parts formatter (`zonedParts`), rebuilt when the zone changes.
    static PARTS: RefCell<Option<(String, JsValue)>> = const { RefCell::new(None) };
    static ZONE_NAME: RefCell<Option<(String, JsValue)>> = const { RefCell::new(None) };
    static PROBES: RefCell<HashMap<String, Value>> = RefCell::new(HashMap::new());
    static ZONE_FACTS: RefCell<HashMap<String, Value>> = RefCell::new(HashMap::new());
}

// ---------------------------------------------------------------- the browser's Intl, through Reflect

fn intl(name: &str) -> Option<js_sys::Function> {
    let intl = js_sys::Reflect::get(&js_sys::global(), &"Intl".into()).ok()?;
    js_sys::Reflect::get(&intl, &name.into())
        .ok()?
        .dyn_into()
        .ok()
}

fn options(pairs: &[(&str, &str)]) -> js_sys::Object {
    let object = js_sys::Object::new();
    for (key, value) in pairs {
        let value = match *value {
            "true" => JsValue::TRUE,
            "false" => JsValue::FALSE,
            v => {
                if let Ok(n) = v.parse::<f64>() {
                    JsValue::from_f64(n)
                } else {
                    JsValue::from_str(v)
                }
            }
        };
        let _ = js_sys::Reflect::set(&object, &(*key).into(), &value);
    }
    object
}

/// `new Intl.<name>(locale, options)`; `None` when the engine refuses (an unknown zone is a RangeError).
fn construct(name: &str, locale: Option<&str>, pairs: &[(&str, &str)]) -> Option<JsValue> {
    let ctor = intl(name)?;
    let args = js_sys::Array::new();
    args.push(&locale.map(JsValue::from_str).unwrap_or(JsValue::UNDEFINED));
    args.push(&options(pairs));
    js_sys::Reflect::construct(&ctor, &args).ok()
}

fn method(target: &JsValue, name: &str, arg: &JsValue) -> Option<JsValue> {
    let f: js_sys::Function = js_sys::Reflect::get(target, &name.into())
        .ok()?
        .dyn_into()
        .ok()?;
    f.call1(target, arg).ok()
}

fn format(formatter: &JsValue, value: f64) -> String {
    method(formatter, "format", &JsValue::from_f64(value))
        .and_then(|v| v.as_string())
        .unwrap_or_default()
}

/// `formatter.formatToParts(new Date(ms))` as `(type, value)` pairs.
fn format_to_parts(formatter: &JsValue, ms: f64) -> Vec<(String, String)> {
    let date = js_sys::Date::new(&JsValue::from_f64(ms));
    let Some(list) =
        method(formatter, "formatToParts", &date).and_then(|v| v.dyn_into::<js_sys::Array>().ok())
    else {
        return Vec::new();
    };
    list.iter()
        .map(|part| {
            let read = |key: &str| {
                js_sys::Reflect::get(&part, &key.into())
                    .ok()
                    .and_then(|v| v.as_string())
                    .unwrap_or_default()
            };
            (read("type"), read("value"))
        })
        .collect()
}

/// JavaScript's `Number(text)`: NaN for anything that is not a number (a locale's own digits included).
fn number(text: Option<&str>) -> f64 {
    match text {
        None => f64::NAN,
        Some(t) => js_number(t),
    }
}

/// JavaScript's `Math.round`: halves round up (toward +infinity), unlike `f64::round`.
pub(crate) fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// `Number(string)` for the decimal digits a formatter writes: trimmed, empty is 0, anything else not a plain
/// decimal is NaN.
pub(crate) fn js_number(text: &str) -> f64 {
    let t = text.trim();
    if t.is_empty() {
        return 0.0;
    }
    if t.chars()
        .all(|c| c.is_ascii_digit() || c == '.' || c == '-' || c == '+')
    {
        t.parse::<f64>().unwrap_or(f64::NAN)
    } else {
        f64::NAN
    }
}

// ---------------------------------------------------------------- the display zone

/// True for a zone `Intl` accepts (the server applies the same rule, plus its name shape).
pub fn is_display_time_zone(value: &str) -> bool {
    if value.is_empty() || value.encode_utf16().count() > 64 {
        return false;
    }
    construct("DateTimeFormat", Some("en-US"), &[("timeZone", value)])
        .and_then(|f| method(&f, "format", &JsValue::from_f64(0.0)))
        .is_some()
}

/// Saves the display zone; false (and nothing changed) for one `Intl` refuses.
pub fn set_display_time_zone(value: &str) -> bool {
    if !is_display_time_zone(value) {
        return false;
    }
    DISPLAY_ZONE.with(|zone| {
        if *zone.borrow() != value {
            *zone.borrow_mut() = value.to_string();
        }
    });
    true
}

pub fn display_time_zone() -> String {
    DISPLAY_ZONE.with(|zone| zone.borrow().clone())
}

// ---------------------------------------------------------------- the wall clock and its arithmetic

/// A display-zone wall clock (`zonedParts`): JavaScript numbers, NaN where the formatter wrote something else.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Parts {
    pub year: f64,
    pub month: f64,
    pub day: f64,
    pub hour: f64,
    pub minute: f64,
    pub second: f64,
    pub weekday_sun0: f64,
}

/// The display zone's parts of an instant: the browser's `Intl`, or a host test's stand-in.
pub trait Wall {
    fn parts(&self, epoch: f64) -> Parts;
}

/// The browser's own wall clock in the display zone (`displayFormat` with the `zonedParts` options).
pub struct DisplayWall;

impl Wall for DisplayWall {
    fn parts(&self, epoch: f64) -> Parts {
        let zone = display_time_zone();
        let formatter = PARTS.with(|cell| {
            let mut cell = cell.borrow_mut();
            if let Some((z, f)) = cell.as_ref()
                && *z == zone
            {
                return Some(f.clone());
            }
            let f = construct(
                "DateTimeFormat",
                None,
                &[
                    ("weekday", "short"),
                    ("year", "numeric"),
                    ("month", "numeric"),
                    ("day", "numeric"),
                    ("hour", "numeric"),
                    ("minute", "numeric"),
                    ("second", "numeric"),
                    ("hour12", "false"),
                    ("timeZone", &zone),
                ],
            )?;
            *cell = Some((zone.clone(), f.clone()));
            Some(f)
        });
        let Some(formatter) = formatter else {
            return Parts {
                year: f64::NAN,
                month: f64::NAN,
                day: f64::NAN,
                hour: f64::NAN,
                minute: f64::NAN,
                second: f64::NAN,
                weekday_sun0: 0.0,
            };
        };
        parts_from(&format_to_parts(&formatter, epoch))
    }
}

/// `zonedParts`' reading of a formatter's parts.
pub(crate) fn parts_from(parts: &[(String, String)]) -> Parts {
    let get = |kind: &str| {
        parts
            .iter()
            .find(|(t, _)| t == kind)
            .map(|(_, v)| v.as_str())
    };
    let weekday = match get("weekday") {
        Some("Sun") => 0.0,
        Some("Mon") => 1.0,
        Some("Tue") => 2.0,
        Some("Wed") => 3.0,
        Some("Thu") => 4.0,
        Some("Fri") => 5.0,
        Some("Sat") => 6.0,
        _ => 0.0,
    };
    Parts {
        year: number(get("year")),
        month: number(get("month")),
        day: number(get("day")),
        hour: number(get("hour")) % 24.0,
        minute: number(get("minute")),
        second: number(Some(get("second").unwrap_or("0"))),
        weekday_sun0: weekday,
    }
}

/// Days from 1970-01-01 to a proleptic Gregorian date (month 1..=12).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// A day number back to (year, month 1..=12, day).
pub(crate) fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// `Date.UTC(year, month0, day, hour, minute, second)` for finite inputs (MakeDay's month carry included); NaN
/// otherwise.
pub(crate) fn date_utc(
    year: f64,
    month0: f64,
    day: f64,
    hour: f64,
    minute: f64,
    second: f64,
) -> f64 {
    if ![year, month0, day, hour, minute, second]
        .iter()
        .all(|v| v.is_finite())
    {
        return f64::NAN;
    }
    let (y, m, d) = (
        year.trunc() as i64,
        month0.trunc() as i64,
        day.trunc() as i64,
    );
    let ym = y + m.div_euclid(12);
    let mn = m.rem_euclid(12);
    let days = days_from_civil(ym, mn + 1, 1) + d - 1;
    days as f64 * DAY + hour.trunc() * H + minute.trunc() * 60_000.0 + second.trunc() * 1000.0
}

fn date_of(p: &Parts) -> f64 {
    date_utc(p.year, p.month - 1.0, p.day, 0.0, 0.0, 0.0)
}

/// Midnight starting the display-zone day holding `epoch`, including midnight transitions.
pub fn zoned_day_start(wall: &dyn Wall, epoch: f64) -> f64 {
    let want = wall.parts(epoch);
    let guess = date_of(&want);
    let offset = |t: f64| {
        let p = wall.parts(t);
        date_of(&p) + (p.hour * 3600.0 + p.minute * 60.0 + p.second) * 1000.0 - t
    };
    let mut start = guess - offset(guess);
    start = guess - offset(start);
    let step = 15.0 * 60_000.0;
    for _ in 0..8 {
        if date_of(&wall.parts(start - step)) != guess {
            break;
        }
        start -= step;
    }
    for _ in 0..8 {
        if date_of(&wall.parts(start)).partial_cmp(&guess) != Some(std::cmp::Ordering::Less) {
            break;
        }
        start += step;
    }
    start
}

/// `zoned_day_start` shifted by whole display-zone days: each step lands inside the next day (+25h forward clears a
/// 25-hour Sunday; -1h back lands inside the day before) and re-truncates.
pub fn zoned_add_days(wall: &dyn Wall, epoch: f64, n: i64) -> f64 {
    let mut start = zoned_day_start(wall, epoch);
    for _ in 0..n.max(0) {
        start = zoned_day_start(wall, start + 90_000_000.0);
    }
    for _ in 0..(-n).max(0) {
        start = zoned_day_start(wall, start - H);
    }
    start
}

/// Midnight starting the display-zone month holding `epoch`.
pub fn zoned_month_start(wall: &dyn Wall, epoch: f64) -> f64 {
    let day = wall.parts(epoch).day;
    let n = if day.is_finite() { 1 - day as i64 } else { 0 };
    zoned_add_days(wall, zoned_day_start(wall, epoch), n)
}

/// The display-zone hour holding `epoch`, truncated.
pub fn zoned_hour_start(wall: &dyn Wall, epoch: f64) -> f64 {
    let p = wall.parts(epoch);
    epoch - (p.minute * 60.0 + p.second) * 1000.0 - (epoch % 1000.0)
}

// ---------------------------------------------------------------- the served views' proof of this browser

/// What the formatters of `locale` (the browser's when `None`) write for fixed values (UTC instants), in order: two
/// decimals, compact, money, the date and time, the clock, the day and clock, the day, and the collation of four
/// letters. The server builds Home only when its en-US formatters write exactly these, and its served Analytics view
/// writes en-US words only, so Analytics asks for `en-US` whatever the browser's locale is. Cached per locale.
pub fn home_format_probe(locale: Option<&str>) -> Value {
    let key = locale.unwrap_or("").to_string();
    if let Some(known) = PROBES.with(|p| p.borrow().get(&key).cloned()) {
        return known;
    }
    let utc = |pairs: &[(&str, &str)]| {
        let mut all = pairs.to_vec();
        all.push(("timeZone", "UTC"));
        construct("DateTimeFormat", locale, &all)
    };
    let number = construct("NumberFormat", locale, &[("maximumFractionDigits", "2")]);
    let compact = construct(
        "NumberFormat",
        locale,
        &[("notation", "compact"), ("maximumFractionDigits", "2")],
    );
    let money = construct(
        "NumberFormat",
        locale,
        &[
            ("style", "currency"),
            ("currency", "USD"),
            ("maximumFractionDigits", "2"),
        ],
    );
    let date_time = utc(&[
        ("month", "short"),
        ("day", "numeric"),
        ("hour", "numeric"),
        ("minute", "2-digit"),
    ]);
    let clock_time = utc(&[("hour", "numeric"), ("minute", "2-digit")]);
    let day_clock = utc(&[
        ("weekday", "short"),
        ("month", "short"),
        ("day", "numeric"),
        ("hour", "numeric"),
        ("minute", "2-digit"),
    ]);
    let day = utc(&[("month", "short"), ("day", "numeric")]);
    let first = date_utc(2026.0, 0.0, 5.0, 0.0, 7.0, 0.0);
    let second = date_utc(2026.0, 0.0, 5.0, 13.0, 7.0, 0.0);
    let words = |f: &Option<JsValue>, v: f64| f.as_ref().map(|f| format(f, v)).unwrap_or_default();
    let mut letters = ["b", "a", "B", "_"];
    // `localeCompare(b, locale)`: an empty list is the browser's default locale, as `undefined` is
    let locales = js_sys::Array::new();
    if let Some(l) = locale {
        locales.push(&JsValue::from_str(l));
    }
    let none = js_sys::Object::new();
    letters.sort_by(|a, b| {
        js_sys::JsString::from(*a)
            .locale_compare(b, &locales, &none)
            .cmp(&0)
    });
    let probe = json!([
        words(&number, -1234.567),
        words(&compact, 1_234_567.0),
        words(&money, -1234.5),
        words(&date_time, first),
        words(&clock_time, second),
        words(&day_clock, second),
        words(&day, first),
        letters.concat(),
    ]);
    PROBES.with(|p| p.borrow_mut().insert(key, probe.clone()));
    probe
}

/// The window Home's zone facts cover, in days around today (UTC): older or later instants make the server decline.
/// Pinned with `ZONE_DAY` and `ZONE_STEP` against the server's producer (`crates/aac-http/src/zone_facts.rs`).
pub const HOME_ZONE_DAYS: (i64, i64) = (120, 400);
/// Analytics' window: its calendar can reach the oldest stored day (ten years back) and its words can name any day
/// the answer covers, so the zone facts must cover every instant the view writes.
pub const ANALYTICS_ZONE_DAYS: (i64, i64) = (3700, 400);
const ZONE_DAY: i64 = 86_400_000;
const ZONE_STEP: i64 = 6 * 3_600_000;

/// This engine's UTC offsets (minutes) for `time_zone` over a window of whole UTC days around `now`, as
/// `{from, to, offsets: [[start, minutes], ...]}`: each segment starts at the first second its offset holds (found by
/// the same `Intl` the page formats with). The server builds a view only when every clock and day word it would
/// write is the one these offsets give (aac-views `Zone`). Cached per zone and day.
pub fn zone_facts(time_zone: &str, now: f64, days: (i64, i64)) -> Value {
    let day = (now / ZONE_DAY as f64).floor() * ZONE_DAY as f64;
    let key = format!("{time_zone}|{day}|{}|{}", days.0, days.1);
    if let Some(known) = ZONE_FACTS.with(|z| z.borrow().get(&key).cloned()) {
        return known;
    }
    let formatter = construct(
        "DateTimeFormat",
        Some("en-US"),
        &[
            ("timeZone", time_zone),
            ("hourCycle", "h23"),
            ("year", "numeric"),
            ("month", "numeric"),
            ("day", "numeric"),
            ("hour", "numeric"),
            ("minute", "numeric"),
            ("second", "numeric"),
        ],
    );
    let Some(formatter) = formatter else {
        return Value::Null;
    };
    let offset = |ms: f64| {
        let parts = format_to_parts(&formatter, ms);
        let get = |kind: &str| {
            number(
                parts
                    .iter()
                    .find(|(t, _)| t == kind)
                    .map(|(_, v)| v.as_str()),
            )
        };
        let local = date_utc(
            get("year"),
            get("month") - 1.0,
            get("day"),
            get("hour") % 24.0,
            get("minute"),
            get("second"),
        );
        js_round((local - (ms / 1000.0).floor() * 1000.0) / 60_000.0)
    };
    let facts = zone_facts_over(&offset, now, days);
    ZONE_FACTS.with(|z| z.borrow_mut().insert(key, facts.clone()));
    facts
}

/// The offset search of [`zone_facts`] over any offset function (host tests pass a stand-in zone).
pub(crate) fn zone_facts_over(offset: &dyn Fn(f64) -> f64, now: f64, days: (i64, i64)) -> Value {
    let zone_day = ZONE_DAY as f64;
    let day = (now / zone_day).floor() * zone_day;
    let from = day - days.0 as f64 * zone_day;
    let to = day + days.1 as f64 * zone_day;
    let mut offsets: Vec<(f64, f64)> = vec![(from, offset(from))];
    let mut t = from;
    while t < to {
        let current = offsets.last().map(|o| o.1).unwrap_or(0.0);
        let next = (t + ZONE_STEP as f64).min(to);
        if offset(next) == current {
            t = next;
            continue;
        }
        // the first second in (t, next] whose offset is not the current one
        let mut lo = t / 1000.0;
        let mut hi = next / 1000.0;
        while hi - lo > 1.0 {
            let mid = ((lo + hi) / 2.0).floor();
            if offset(mid * 1000.0) == current {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        offsets.push((hi * 1000.0, offset(hi * 1000.0)));
        t = hi * 1000.0;
    }
    json!({
        "from": from as i64,
        "to": to as i64,
        "offsets": offsets.iter().map(|(s, m)| json!([*s as i64, *m as i64])).collect::<Vec<_>>(),
    })
}

/// The short zone name shown beside times ("EDT", "EST"); empty when it cannot be read. Always en-US: it labels the
/// served views' en-US words, so a browser locale must not change it.
pub fn display_zone_name(now: f64) -> String {
    let zone = display_time_zone();
    let formatter = ZONE_NAME.with(|cell| {
        let mut cell = cell.borrow_mut();
        if let Some((z, f)) = cell.as_ref()
            && *z == zone
        {
            return Some(f.clone());
        }
        let f = construct(
            "DateTimeFormat",
            Some("en-US"),
            &[("timeZone", &zone), ("timeZoneName", "short")],
        )?;
        *cell = Some((zone.clone(), f.clone()));
        Some(f)
    });
    formatter
        .map(|f| format_to_parts(&f, now))
        .and_then(|parts| {
            parts
                .into_iter()
                .find(|(t, _)| t == "timeZoneName")
                .map(|(_, v)| v)
        })
        .unwrap_or_default()
}

/// The browser probe for a page without the runtime's controllers (the device kit's spec page): the browser's
/// default-locale probe, as JSON.
#[wasm_bindgen::prelude::wasm_bindgen(js_name = homeFormatProbe)]
pub fn home_format_probe_seam() -> String {
    home_format_probe(None).to_string()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A stand-in display zone: New York's 2026 rules (EST -5 h, EDT -4 h from 2026-03-08 07:00Z to 2026-11-01
    /// 06:00Z), the parts `Intl` would write.
    pub(crate) struct NewYork;

    pub(crate) fn ny_offset_minutes(epoch: f64) -> f64 {
        let edt_from = date_utc(2026.0, 2.0, 8.0, 7.0, 0.0, 0.0);
        let edt_to = date_utc(2026.0, 10.0, 1.0, 6.0, 0.0, 0.0);
        if epoch >= edt_from && epoch < edt_to {
            -240.0
        } else {
            -300.0
        }
    }

    /// The parts `Intl` writes for `epoch` in a zone `offset_minutes` east of UTC.
    fn parts_at(epoch: f64, offset_minutes: f64) -> Parts {
        let local = (epoch / 1000.0).floor() * 1000.0 + offset_minutes * 60_000.0;
        let days = (local / DAY).floor() as i64;
        let (y, m, d) = civil_from_days(days);
        let ms = local - days as f64 * DAY;
        Parts {
            year: y as f64,
            month: m as f64,
            day: d as f64,
            hour: (ms / H).floor(),
            minute: ((ms % H) / 60_000.0).floor(),
            second: ((ms % 60_000.0) / 1000.0).floor(),
            weekday_sun0: (days + 4).rem_euclid(7) as f64,
        }
    }

    impl Wall for NewYork {
        fn parts(&self, epoch: f64) -> Parts {
            parts_at(epoch, ny_offset_minutes(epoch))
        }
    }

    /// Any stand-in zone from its 2026 offset rule.
    struct Rule(fn(f64) -> f64);

    impl Wall for Rule {
        fn parts(&self, epoch: f64) -> Parts {
            parts_at(epoch, (self.0)(epoch))
        }
    }

    fn utc_offset(_: f64) -> f64 {
        0.0
    }

    /// Asia/Kolkata: +5:30 all year.
    fn kolkata_offset(_: f64) -> f64 {
        330.0
    }

    /// Australia/Lord_Howe's 2026 rules: a half-hour daylight shift, +11:00 until 2026-04-04 15:00Z, +10:30 until
    /// 2026-10-03 15:30Z, then +11:00 again.
    fn lord_howe_offset(epoch: f64) -> f64 {
        let standard_from = date_utc(2026.0, 3.0, 4.0, 15.0, 0.0, 0.0);
        let daylight_from = date_utc(2026.0, 9.0, 3.0, 15.0, 30.0, 0.0);
        if epoch >= standard_from && epoch < daylight_from {
            630.0
        } else {
            660.0
        }
    }

    // The five cases the review compared against the retired time-format.mjs in Chromium (America/New_York on both
    // sides of the fall-back hour, UTC, Asia/Kolkata, Australia/Lord_Howe): their exact offset windows and day starts.
    // The words themselves (format probes, 12/24-hour locales, short zone names) are the browser's Intl, which a host
    // test cannot call: the browser kit's analytics-locale check covers those.
    #[test]
    fn the_reviewed_zones_find_their_offset_windows() {
        let fall_back = date_utc(2026.0, 10.0, 1.0, 6.0, 0.0, 0.0);
        for now in [fall_back - 30.0 * 60_000.0, fall_back + 30.0 * 60_000.0] {
            let facts = zone_facts_over(&ny_offset_minutes, now, (3, 3));
            let from = facts["from"].as_i64().unwrap();
            assert_eq!(
                facts["offsets"],
                json!([[from, -240], [fall_back as i64, -300]]),
                "New York, {now}"
            );
        }
        let now = date_utc(2026.0, 5.0, 1.0, 12.0, 0.0, 0.0);
        for (rule, minutes) in [(utc_offset as fn(f64) -> f64, 0), (kolkata_offset, 330)] {
            let facts = zone_facts_over(&rule, now, ANALYTICS_ZONE_DAYS);
            assert_eq!(facts["offsets"], json!([[facts["from"].clone(), minutes]]));
        }
        let facts = zone_facts_over(&lord_howe_offset, now, (200, 200));
        assert_eq!(
            facts["offsets"],
            json!([
                [facts["from"].clone(), 660],
                [date_utc(2026.0, 3.0, 4.0, 15.0, 0.0, 0.0) as i64, 630],
                [date_utc(2026.0, 9.0, 3.0, 15.0, 30.0, 0.0) as i64, 660]
            ])
        );
    }

    #[test]
    fn the_reviewed_zones_start_their_days_and_hours_in_the_zone() {
        // New York's 25-hour Sunday: 01:30 EDT and 01:30 EST are the same day, which started at 04:00Z
        let fall_back = date_utc(2026.0, 10.0, 1.0, 6.0, 0.0, 0.0);
        let ny = Rule(ny_offset_minutes);
        for t in [fall_back - 30.0 * 60_000.0, fall_back + 30.0 * 60_000.0] {
            assert_eq!(
                zoned_day_start(&ny, t),
                date_utc(2026.0, 10.0, 1.0, 4.0, 0.0, 0.0)
            );
            assert_eq!(
                zoned_add_days(&ny, t, 1),
                date_utc(2026.0, 10.0, 2.0, 5.0, 0.0, 0.0)
            );
        }
        let utc = Rule(utc_offset);
        let t = date_utc(2026.0, 5.0, 3.0, 14.0, 0.0, 0.0);
        assert_eq!(
            zoned_day_start(&utc, t),
            date_utc(2026.0, 5.0, 3.0, 0.0, 0.0, 0.0)
        );
        assert_eq!(
            zoned_month_start(&utc, t),
            date_utc(2026.0, 5.0, 1.0, 0.0, 0.0, 0.0)
        );
        // Kolkata: 20:00Z is 01:30 the next day
        let kolkata = Rule(kolkata_offset);
        let t = date_utc(2026.0, 5.0, 3.0, 20.0, 0.0, 0.0);
        assert_eq!(
            zoned_day_start(&kolkata, t),
            date_utc(2026.0, 5.0, 3.0, 18.0, 30.0, 0.0)
        );
        assert_eq!(
            zoned_month_start(&kolkata, t),
            date_utc(2026.0, 4.0, 31.0, 18.0, 30.0, 0.0)
        );
        assert_eq!(
            zoned_hour_start(&kolkata, t + 10.0 * 60_000.0),
            date_utc(2026.0, 5.0, 3.0, 19.0, 30.0, 0.0)
        );
        // Lord Howe's daylight end: 2026-04-05 is 24.5 hours long, and its hours start at half past in UTC
        let lord_howe = Rule(lord_howe_offset);
        let t = date_utc(2026.0, 3.0, 4.0, 20.0, 0.0, 0.0);
        assert_eq!(
            zoned_day_start(&lord_howe, t),
            date_utc(2026.0, 3.0, 4.0, 13.0, 0.0, 0.0)
        );
        assert_eq!(
            zoned_add_days(&lord_howe, t, 1),
            date_utc(2026.0, 3.0, 5.0, 13.0, 30.0, 0.0)
        );
        assert_eq!(
            zoned_hour_start(&lord_howe, date_utc(2026.0, 5.0, 3.0, 14.0, 10.0, 0.0)),
            date_utc(2026.0, 5.0, 3.0, 13.0, 30.0, 0.0)
        );
    }

    #[test]
    fn date_utc_matches_javascript() {
        assert_eq!(date_utc(1970.0, 0.0, 1.0, 0.0, 0.0, 0.0), 0.0);
        assert_eq!(
            date_utc(2026.0, 0.0, 5.0, 0.0, 7.0, 0.0),
            1_767_571_620_000.0
        );
        // MakeDay carries a month past December into the next year
        assert_eq!(
            date_utc(2025.0, 12.0, 1.0, 0.0, 0.0, 0.0),
            date_utc(2026.0, 0.0, 1.0, 0.0, 0.0, 0.0)
        );
        assert!(date_utc(f64::NAN, 0.0, 1.0, 0.0, 0.0, 0.0).is_nan());
        assert_eq!(civil_from_days(days_from_civil(2024, 2, 29)), (2024, 2, 29));
    }

    #[test]
    fn day_starts_follow_the_zone_across_daylight_saving() {
        let w = NewYork;
        // 2026-03-08 is 23 hours long in New York; 2026-11-01 is 25
        let spring = date_utc(2026.0, 2.0, 8.0, 15.0, 0.0, 0.0);
        assert_eq!(
            zoned_day_start(&w, spring),
            date_utc(2026.0, 2.0, 8.0, 5.0, 0.0, 0.0)
        );
        assert_eq!(
            zoned_add_days(&w, spring, 1),
            date_utc(2026.0, 2.0, 9.0, 4.0, 0.0, 0.0)
        );
        let fall = date_utc(2026.0, 10.0, 1.0, 20.0, 0.0, 0.0);
        assert_eq!(
            zoned_day_start(&w, fall),
            date_utc(2026.0, 10.0, 1.0, 4.0, 0.0, 0.0)
        );
        assert_eq!(
            zoned_add_days(&w, fall, 1),
            date_utc(2026.0, 10.0, 2.0, 5.0, 0.0, 0.0)
        );
        assert_eq!(
            zoned_add_days(&w, fall, -1),
            date_utc(2026.0, 9.0, 31.0, 4.0, 0.0, 0.0)
        );
        assert_eq!(
            zoned_month_start(&w, fall),
            date_utc(2026.0, 10.0, 1.0, 4.0, 0.0, 0.0)
        );
        assert_eq!(
            zoned_month_start(&w, spring),
            date_utc(2026.0, 2.0, 1.0, 5.0, 0.0, 0.0)
        );
        let t = date_utc(2026.0, 5.0, 3.0, 14.25, 0.0, 0.0) + 123.0;
        assert_eq!(
            zoned_hour_start(&w, t + 17.0 * 60_000.0 + 9_000.0),
            date_utc(2026.0, 5.0, 3.0, 14.0, 0.0, 0.0)
        );
    }

    #[test]
    fn zone_facts_find_each_transition_to_the_second() {
        let now = date_utc(2026.0, 5.0, 1.0, 12.0, 0.0, 0.0);
        let facts = zone_facts_over(&ny_offset_minutes, now, (200, 200));
        let offsets = facts["offsets"].as_array().unwrap();
        assert_eq!(offsets.len(), 3, "{facts}");
        assert_eq!(offsets[0][1], -300);
        assert_eq!(
            offsets[1],
            json!([date_utc(2026.0, 2.0, 8.0, 7.0, 0.0, 0.0) as i64, -240])
        );
        assert_eq!(
            offsets[2],
            json!([date_utc(2026.0, 10.0, 1.0, 6.0, 0.0, 0.0) as i64, -300])
        );
        assert_eq!(
            facts["to"].as_i64().unwrap() - facts["from"].as_i64().unwrap(),
            400 * 86_400_000
        );
    }

    #[test]
    fn the_zone_window_matches_the_server_producer() {
        let rust = include_str!("../../../crates/aac-http/src/zone_facts.rs");
        let constant = |name: &str| {
            let at = rust.find(&format!("const {name}: i64 = ")).expect(name) + name.len() + 14;
            rust[at..rust[at..].find(';').map(|e| at + e).expect("end")].replace(['_', ' '], "")
        };
        assert_eq!(constant("PAST_DAYS"), HOME_ZONE_DAYS.0.to_string());
        assert_eq!(constant("FUTURE_DAYS"), HOME_ZONE_DAYS.1.to_string());
        assert_eq!(constant("ZONE_DAY"), ZONE_DAY.to_string());
        assert_eq!(constant("ZONE_STEP"), "6*3600000");
        assert_eq!(ZONE_STEP, 6 * 3_600_000);
    }

    #[test]
    fn parts_read_as_javascript_numbers() {
        let p = |pairs: &[(&str, &str)]| {
            parts_from(
                &pairs
                    .iter()
                    .map(|(a, b)| (a.to_string(), b.to_string()))
                    .collect::<Vec<_>>(),
            )
        };
        let read = p(&[
            ("weekday", "Tue"),
            ("year", "2026"),
            ("month", "3"),
            ("day", "10"),
            ("hour", "24"),
            ("minute", "05"),
        ]);
        assert_eq!(
            (
                read.year,
                read.month,
                read.day,
                read.hour,
                read.minute,
                read.second,
                read.weekday_sun0
            ),
            (2026.0, 3.0, 10.0, 0.0, 5.0, 0.0, 2.0)
        );
        // a locale's own digits are not numbers
        assert!(p(&[("year", "٢٠٢٦")]).year.is_nan());
    }
}
