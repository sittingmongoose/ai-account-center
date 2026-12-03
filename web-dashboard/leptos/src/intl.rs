use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::HashMap;
use wasm_bindgen::{JsCast, JsValue};

pub const DEFAULT_DISPLAY_TIME_ZONE: &str = "America/New_York";

const H: f64 = 3_600_000.0;
const DAY: f64 = 86_400_000.0;

thread_local! {
    static DISPLAY_ZONE: RefCell<String> = RefCell::new(DEFAULT_DISPLAY_TIME_ZONE.to_string());
    static DISPLAY_ZONE_CHANGES: leptos::prelude::ArcTrigger = leptos::prelude::ArcTrigger::new();
    /// The display zone's parts formatter (`zonedParts`), rebuilt when the zone changes.
    static PARTS: RefCell<Option<(String, JsValue)>> = const { RefCell::new(None) };
    static ZONE_NAME: RefCell<Option<(String, JsValue)>> = const { RefCell::new(None) };
    static PROBES: RefCell<HashMap<String, Value>> = RefCell::new(HashMap::new());
    static ZONE_FACTS: RefCell<HashMap<String, Value>> = RefCell::new(HashMap::new());
}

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

fn number(text: Option<&str>) -> f64 {
    match text {
        None => f64::NAN,
        Some(t) => js_number(t),
    }
}

pub(crate) fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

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

pub fn is_display_time_zone(value: &str) -> bool {
    if value.is_empty() || value.encode_utf16().count() > 64 {
        return false;
    }
    construct("DateTimeFormat", Some("en-US"), &[("timeZone", value)])
        .and_then(|f| method(&f, "format", &JsValue::from_f64(0.0)))
        .is_some()
}

pub fn set_display_time_zone(value: &str) -> bool {
    if !is_display_time_zone(value) {
        return false;
    }
    store_display_time_zone(value);
    true
}

fn store_display_time_zone(value: &str) {
    let changed = DISPLAY_ZONE.with(|zone| {
        let changed = *zone.borrow() != value;
        if changed {
            *zone.borrow_mut() = value.to_string();
        }
        changed
    });
    if changed {
        DISPLAY_ZONE_CHANGES.with(leptos::prelude::Notify::notify);
    }
}

pub fn display_time_zone() -> String {
    DISPLAY_ZONE.with(|zone| zone.borrow().clone())
}

pub fn track_display_time_zone() {
    DISPLAY_ZONE_CHANGES.with(leptos::prelude::Track::track);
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

pub trait Wall {
    fn parts(&self, epoch: f64) -> Parts;
}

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

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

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

pub fn zoned_month_start(wall: &dyn Wall, epoch: f64) -> f64 {
    let day = wall.parts(epoch).day;
    let n = if day.is_finite() { 1 - day as i64 } else { 0 };
    zoned_add_days(wall, zoned_day_start(wall, epoch), n)
}

pub fn zoned_hour_start(wall: &dyn Wall, epoch: f64) -> f64 {
    let p = wall.parts(epoch);
    epoch - (p.minute * 60.0 + p.second) * 1000.0 - (epoch % 1000.0)
}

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

pub const HOME_ZONE_DAYS: (i64, i64) = (120, 400);
pub const ANALYTICS_ZONE_DAYS: (i64, i64) = (3700, 400);
const ZONE_DAY: i64 = 86_400_000;
const ZONE_STEP: i64 = 6 * 3_600_000;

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

#[wasm_bindgen::prelude::wasm_bindgen(js_name = homeFormatProbe)]
pub fn home_format_probe_seam() -> String {
    home_format_probe(None).to_string()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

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

    struct Rule(fn(f64) -> f64);

    impl Wall for Rule {
        fn parts(&self, epoch: f64) -> Parts {
            parts_at(epoch, (self.0)(epoch))
        }
    }

    fn utc_offset(_: f64) -> f64 {
        0.0
    }

    fn kolkata_offset(_: f64) -> f64 {
        330.0
    }

    fn lord_howe_offset(epoch: f64) -> f64 {
        let standard_from = date_utc(2026.0, 3.0, 4.0, 15.0, 0.0, 0.0);
        let daylight_from = date_utc(2026.0, 9.0, 3.0, 15.0, 30.0, 0.0);
        if epoch >= standard_from && epoch < daylight_from {
            630.0
        } else {
            660.0
        }
    }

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
        assert!(p(&[("year", "٢٠٢٦")]).year.is_nan());
    }
}

#[cfg(test)]
mod display_zone_tracking_tests {
    use super::*;
    use leptos::prelude::*;

    #[test]
    fn a_display_zone_change_reaches_a_view_that_tracks_it() {
        Owner::new().with(|| {
            let shown = ArcMemo::new(|_| {
                track_display_time_zone();
                display_time_zone()
            });
            store_display_time_zone("UTC");
            assert_eq!(shown.get(), "UTC");
            store_display_time_zone("Europe/Berlin");
            assert_eq!(shown.get(), "Europe/Berlin");
            store_display_time_zone(DEFAULT_DISPLAY_TIME_ZONE);
        });
    }
}
