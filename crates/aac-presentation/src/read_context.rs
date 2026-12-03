use serde::Deserialize;
use serde_json::{Value as V, json};
use std::{cell::Cell, cmp::Ordering, collections::HashMap, sync::Arc};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Envelope {
    pub data: V,
    pub presentation: Presentation,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Presentation {
    dates: HashMap<String, Date>,
    epochs: HashMap<String, i64>,
    order: HashMap<String, usize>,
}
impl Presentation {
    pub fn from_parts(
        dates: impl IntoIterator<Item = (i64, Date)>,
        epochs: impl IntoIterator<Item = (String, i64)>,
        order: impl IntoIterator<Item = (String, usize)>,
    ) -> Self {
        Self {
            dates: dates
                .into_iter()
                .map(|(ms, date)| (ms.to_string(), date))
                .collect(),
            epochs: epochs.into_iter().collect(),
            order: order.into_iter().collect(),
        }
    }

    pub fn empty() -> Self {
        Self {
            dates: HashMap::new(),
            epochs: HashMap::new(),
            order: HashMap::new(),
        }
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Date {
    iso: String,
    #[serde(default)]
    clock: Option<String>,
    #[serde(default)]
    day: Option<String>,
}
impl Date {
    pub fn with_words(iso: String, clock: Option<String>, day: Option<String>) -> Self {
        Self { iso, clock, day }
    }

    pub fn of_now(ms: i64, clock: String, day: String) -> Option<Self> {
        Some(Self {
            iso: aac_num::ecma::to_iso_string(ms)?,
            clock: Some(clock),
            day: Some(day),
        })
    }
    pub fn iso_text(&self) -> &str {
        &self.iso
    }
}
pub type ScanDates = [Option<(i64, Date)>; 2];

pub struct Context {
    facts: Arc<Presentation>,
    now: Option<(i64, Date)>,
    missing: Cell<bool>,
    scan_dates: Option<Box<ScanDates>>,
    iso_any: bool,
}
impl Context {
    pub fn new(facts: Presentation) -> Self {
        Self::shared(Arc::new(facts), None)
    }
    pub fn shared(facts: Arc<Presentation>, now: Option<(i64, Date)>) -> Self {
        Self {
            facts,
            now,
            missing: Cell::new(false),
            scan_dates: None,
            iso_any: false,
        }
    }
    pub fn with_iso_any(mut self) -> Self {
        self.iso_any = true;
        self
    }
    pub fn with_scan_dates(mut self, dates: ScanDates) -> Self {
        if dates.iter().any(Option::is_some) {
            self.scan_dates = Some(Box::new(dates));
        }
        self
    }

    pub fn valid(&self) -> bool {
        !self.missing.get()
    }
    pub fn epoch(&self, value: &V) -> Option<i64> {
        if value.is_null() {
            return None;
        }
        if let Some(ms) = value
            .as_i64()
            .filter(|ms| ms.unsigned_abs() <= aac_num::ecma::MAX_SAFE_INTEGER as u64)
        {
            return Some(ms);
        }
        if let Some(text) = value.as_str() {
            if let Some(ms) = self.facts.epochs.get(text) {
                return Some(*ms);
            }
            if iso_prefixed(text) {
                return None;
            }
        }
        self.missing.set(true);
        None
    }
    fn date(&self, ms: i64) -> Option<&Date> {
        let value = self.lookup(ms);
        if value.is_none() {
            self.missing.set(true);
        }
        value
    }
    pub fn iso(&self, ms: Option<i64>) -> V {
        let Some(m) = ms else {
            return V::Null;
        };
        if self.iso_any && self.lookup(m).is_none() {
            return match aac_num::ecma::to_iso_string(m) {
                Some(text) => json!(text),
                None => {
                    self.missing.set(true);
                    V::Null
                }
            };
        }
        self.date(m).map(|d| json!(d.iso)).unwrap_or(V::Null)
    }
    fn lookup(&self, ms: i64) -> Option<&Date> {
        if let Some((at, date)) = &self.now
            && *at == ms
        {
            return Some(date);
        }
        self.scan_dates
            .as_deref()
            .and_then(|dates| dates.iter().flatten().find(|(at, _)| *at == ms))
            .map(|(_, date)| date)
            .or_else(|| self.facts.dates.get(&ms.to_string()))
    }
    pub fn clock(&self, ms: i64) -> String {
        self.word(ms, |d| d.clock.as_ref())
    }
    pub fn day(&self, ms: i64) -> String {
        self.word(ms, |d| d.day.as_ref())
    }
    fn word(&self, ms: i64, pick: impl Fn(&Date) -> Option<&String>) -> String {
        match self.date(ms).map(pick) {
            Some(Some(word)) => word.clone(),
            Some(None) => {
                self.missing.set(true);
                String::new()
            }
            None => String::new(),
        }
    }
    pub fn rank(&self, word: &str) -> Option<usize> {
        self.facts.order.get(word).copied()
    }
    pub fn compare(&self, a: &str, b: &str) -> Ordering {
        if a == b {
            return Ordering::Equal;
        }
        match (self.facts.order.get(a), self.facts.order.get(b)) {
            (Some(a), Some(b)) => a.cmp(b),
            _ => {
                self.missing.set(true);
                a.cmp(b)
            }
        }
    }
}
pub const PROTO_NAMES: [&str; 12] = [
    "constructor",
    "__defineGetter__",
    "__defineSetter__",
    "hasOwnProperty",
    "__lookupGetter__",
    "__lookupSetter__",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toString",
    "valueOf",
    "__proto__",
    "toLocaleString",
];

pub fn proto_named(value: &V) -> bool {
    let named = |text: &str| PROTO_NAMES.contains(&text);
    match value {
        V::String(text) => named(text),
        V::Array(rows) => rows.iter().any(proto_named),
        V::Object(map) => map.iter().any(|(key, v)| named(key) || proto_named(v)),
        _ => false,
    }
}

pub use aac_num::ecma::iso_prefixed;

pub fn age(now: i64, at: Option<i64>) -> V {
    at.map(|t| age_of((now - t) as f64)).unwrap_or(V::Null)
}
pub fn age_of(difference_ms: f64) -> V {
    let seconds = aac_num::ecma::math_round(difference_ms / 1000.0);
    json!(if seconds > 0.0 { seconds } else { 0.0 })
}
pub fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}
pub fn s(v: &V) -> &str {
    v.as_str().unwrap_or("")
}
pub fn array(v: &V) -> Vec<V> {
    v.as_array().cloned().unwrap_or_default()
}
pub fn rows(v: &V) -> &[V] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}
pub fn number(v: &V) -> Option<f64> {
    v.as_f64().filter(|n| n.is_finite())
}
pub fn count(v: &V) -> Option<u64> {
    v.as_u64().filter(|n| *n <= 1_000_000_000)
}
pub fn rounded(value: Option<f64>) -> Option<V> {
    match value {
        Some(v) => Some(json!(aac_num::view::precision(v, 4)?)),
        None => Some(V::Null),
    }
}
pub fn median(values: &[f64]) -> Option<f64> {
    let mut v = values.to_vec();
    v.sort_by(f64::total_cmp);
    let n = v.len();
    if n == 0 {
        None
    } else if n % 2 == 1 {
        Some(v[n / 2])
    } else {
        Some((v[n / 2 - 1] + v[n / 2]) / 2.0)
    }
}
pub fn js_whitespace(c: char) -> bool {
    matches!(c, '\u{0009}'..='\u{000d}' | '\u{0020}' | '\u{00a0}' | '\u{1680}' |
        '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' |
        '\u{3000}' | '\u{feff}')
}

#[cfg(test)]
mod lows_tests {
    use serde_json::json;

    #[test]
    fn prototype_member_names_are_found_only_when_exact() {
        for value in [
            json!({"meter": "constructor"}),
            json!({"metric": {"of": "__proto__"}}),
            json!({"toString": 1}),
            json!(["valueOf"]),
        ] {
            assert!(super::proto_named(&value), "{value}");
        }
        for value in [
            json!([{"writer": "constructor.fixture"}]),
            json!({"a": ["x", "x valueOf y"]}),
            json!({"note": "original_scope constructor refusals reach it first"}),
            json!({"meter": "five_hour", "label": "Constructor"}),
            json!({"note": "construction toStrings value"}),
            json!([1, null, true]),
        ] {
            assert!(!super::proto_named(&value), "{value}");
        }
    }

    #[test]
    fn epoch_is_absent_a_time_or_unreadable() {
        let fresh = || {
            let facts = json!({"data": {}, "presentation": {
                "dates": {}, "epochs": {"2026-01-01T00:00:00Z": 1767225600000_i64}, "order": {}}});
            super::Context::new(
                serde_json::from_value::<super::Envelope>(facts)
                    .unwrap()
                    .presentation,
            )
        };
        for (value, want) in [
            (json!(null), None),
            (json!(1767225600000_i64), Some(1767225600000)),
            (json!("2026-01-01T00:00:00Z"), Some(1767225600000)),
            (json!("2026-13-01T00:00:00Z"), None),
        ] {
            let ctx = fresh();
            assert_eq!(ctx.epoch(&value), want, "{value}");
            assert!(ctx.valid(), "{value} is readable");
        }
        for value in [
            json!(1767225600000.4567),
            json!(9_007_199_254_740_993_u64),
            json!("2026-01-05"),
            json!("yesterday"),
            json!(true),
            json!([1]),
        ] {
            let ctx = fresh();
            assert_eq!(ctx.epoch(&value), None, "{value}");
            assert!(!ctx.valid(), "{value} must decline the view");
        }
        assert_eq!(super::age_of(-300.0), json!(0.0));
        assert!(
            super::age_of(-300.0)
                .as_f64()
                .is_some_and(f64::is_sign_positive)
        );
        assert_eq!(super::age_of(3_599_999.543_3), json!(3600.0));
        assert_eq!(super::age_of(4_999.394), json!(5.0));
    }
}
