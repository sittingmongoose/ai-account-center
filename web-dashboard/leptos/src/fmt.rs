//! Words for ages and times. Display only: the server owns every reading.

/// "just now", "4m ago", "2h 5m ago", "3d ago". Negative ages (clock skew) read as "just now".
pub fn age(seconds: i64) -> String {
    let s = seconds.max(0);
    if s < 45 {
        "just now".into()
    } else if s < 3_600 {
        format!("{}m ago", ((s + 30) / 60).max(1))
    } else if s < 86_400 {
        let h = s / 3_600;
        let m = (s % 3_600) / 60;
        if m == 0 || h >= 6 {
            format!("{h}h ago")
        } else {
            format!("{h}h {m}m ago")
        }
    } else {
        format!("{}d ago", s / 86_400)
    }
}

/// "3h old", "2d old": a stale reading's age, short enough for one row. An unknown age is never passed here; a
/// reading under a minute reads "just now".
pub fn older(seconds: i64) -> String {
    let s = seconds.max(0);
    if s < 60 {
        "just now".into()
    } else if s < 3_600 {
        format!("{}m old", s / 60)
    } else if s < 86_400 {
        format!("{}h old", s / 3_600)
    } else {
        format!("{}d old", s / 86_400)
    }
}

/// "47 min ago", "2 h ago", "3 d ago", as the question list and cards say it. Empty when the time can't be read.
pub fn age_words_since(iso: &str, now_ms: f64) -> String {
    let at = js_sys::Date::new(&wasm_bindgen::JsValue::from_str(iso)).get_time();
    if at.is_nan() {
        return String::new();
    }
    long_age(((now_ms - at) / 1000.0).floor() as i64)
}

pub fn long_age(seconds: i64) -> String {
    let s = seconds.max(0);
    if s < 45 {
        "just now".into()
    } else if s < 3_600 {
        format!("{} min ago", ((s + 30) / 60).max(1))
    } else if s < 86_400 {
        format!("{} h ago", s / 3_600)
    } else {
        format!("{} d ago", s / 86_400)
    }
}

/// A length of time: "40s", "4m", "2h 5m", "3d".
pub fn span(seconds: i64) -> String {
    let s = seconds.max(0);
    if s < 60 {
        format!("{s}s")
    } else {
        age(s.max(45)).trim_end_matches(" ago").to_string()
    }
}

/// An age that has kept running since the view was generated.
pub fn live_age(age_at_fetch: Option<i64>, elapsed_seconds: i64) -> Option<i64> {
    age_at_fetch.map(|a| a + elapsed_seconds.max(0))
}

/// "4:12 PM" in the device's own time zone, or "Nov 5, 4:12 PM" when not today. Empty when unreadable.
pub fn clock(iso: &str) -> String {
    if iso.is_empty() {
        return String::new();
    }
    let date = js_sys::Date::new(&wasm_bindgen::JsValue::from_str(iso));
    if date.get_time().is_nan() {
        return String::new();
    }
    let today = js_sys::Date::new_0();
    let same_day = date.get_full_year() == today.get_full_year()
        && date.get_month() == today.get_month()
        && date.get_date() == today.get_date();
    let options = js_sys::Object::new();
    let set = |k: &str, v: &str| {
        let _ = js_sys::Reflect::set(&options, &k.into(), &v.into());
    };
    set("hour", "numeric");
    set("minute", "2-digit");
    if !same_day {
        set("month", "short");
        set("day", "numeric");
    }
    date.to_locale_string("en-US", &options).into()
}

/// "Nov 4" in the device's own time zone. Empty when unreadable.
pub fn short_date(iso: &str) -> String {
    if iso.is_empty() {
        return String::new();
    }
    let date = js_sys::Date::new(&wasm_bindgen::JsValue::from_str(iso));
    if date.get_time().is_nan() {
        return String::new();
    }
    let options = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&options, &"month".into(), &"short".into());
    let _ = js_sys::Reflect::set(&options, &"day".into(), &"numeric".into());
    date.to_locale_string("en-US", &options).into()
}

/// One decimal below 10, whole numbers above: "6.4 GB", "104 GB".
pub fn gb(value: f64) -> String {
    if value < 10.0 {
        format!("{value:.1} GB")
    } else {
        format!("{value:.0} GB")
    }
}

pub fn pct(value: f64) -> String {
    format!("{value:.0}%")
}

/// The `Intl.DateTimeFormat` options `timeLabel` asks for: the day and the clock, plus the zone's short name for a
/// reset caption (`Resets Nov 14, 3:05 PM EST`) and nothing extra for the other captions (`Sampled Nov 14, 3:05 PM`).
pub fn label_options(prefix: &str) -> Vec<(&'static str, &'static str)> {
    let mut options = vec![
        ("month", "short"),
        ("day", "numeric"),
        ("hour", "numeric"),
        ("minute", "2-digit"),
    ];
    if prefix == "Resets" {
        options.push(("timeZoneName", "short"));
    }
    options
}

/// The page's `Intl` call: one instant and the option pairs, giving the words they format to.
pub type Formatter<'a> = &'a mut dyn FnMut(f64, &[(&'static str, &'static str)]) -> String;

/// One caption in the display zone: `{prefix} {day}, {clock}`, or `""` when the time cannot be read. The day, the
/// clock and the zone word are the formatter's; nothing here derives them, so a zone whose offset changes (daylight
/// saving) moves the clock and the zone word together and the caption keeps the local day. `format` is the page's
/// `Intl` call, which host tests stand in for: the words are not this function's to invent.
pub fn label(epoch: Option<f64>, prefix: &str, format: Formatter<'_>) -> String {
    match epoch.filter(|ms| ms.is_finite()) {
        Some(ms) => format!("{prefix} {}", format(ms, &label_options(prefix))),
        None => String::new(),
    }
}

/// The dashboard's `timeLabel(value, prefix)` (it lived in the retired `accounts-data.mjs`) in the display time zone
/// `zone`: `Date.parse` for the epoch, the page's `Intl` for the words. The server writes these values, so an empty or
/// unreadable one stays empty rather than inventing a date.
pub fn label_at(value: &str, prefix: &str, zone: &str) -> String {
    let ms = if value.is_empty() {
        f64::NAN
    } else {
        js_sys::Date::new(&wasm_bindgen::JsValue::from_str(value)).get_time()
    };
    label(
        Some(ms).filter(|ms| !ms.is_nan()),
        prefix,
        &mut |ms, options| {
            let object = js_sys::Object::new();
            for (key, value) in options.iter().copied().chain([("timeZone", zone)]) {
                let _ = js_sys::Reflect::set(&object, &key.into(), &value.into());
            }
            js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(ms))
                .to_locale_string("en-US", &object)
                .into()
        },
    )
}

/// [`label_at`] across the page -> wasm seam: the page modules read their captions from the runtime, so there is one
/// implementation of the words (`accounts-captions` in the wave-3 port).
#[wasm_bindgen::prelude::wasm_bindgen(js_name = labelAt)]
pub fn label_at_seam(value: &str, prefix: &str, zone: &str) -> String {
    label_at(value, prefix, zone)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_read_plainly() {
        assert_eq!(span(40), "40s");
        assert_eq!(span(240), "4m");
        assert_eq!(span(7_500), "2h 5m");
        assert_eq!(span(-5), "0s");
    }

    #[test]
    fn ages_read_plainly() {
        assert_eq!(age(-5), "just now");
        assert_eq!(age(10), "just now");
        assert_eq!(age(50), "1m ago");
        assert_eq!(age(299), "5m ago");
        assert_eq!(age(3_600), "1h ago");
        assert_eq!(age(3_900), "1h 5m ago");
        assert_eq!(age(7 * 3_600 + 600), "7h ago");
        assert_eq!(age(2 * 86_400 + 5), "2d ago");
    }

    #[test]
    fn live_ages_keep_missing_missing() {
        assert_eq!(live_age(None, 30), None);
        assert_eq!(live_age(Some(10), 30), Some(40));
        assert_eq!(live_age(Some(10), -3), Some(10));
    }

    #[test]
    fn sizes_round_by_magnitude() {
        assert_eq!(gb(6.44), "6.4 GB");
        assert_eq!(gb(104.4), "104 GB");
        assert_eq!(pct(58.6), "59%");
    }

    #[test]
    fn reset_captions_carry_the_display_zones_own_day_clock_and_zone_word() {
        // `2026-10-02T05:30:00Z` and `2026-11-02T06:30:00Z`, the instants `data.test.mjs` holds: the display zone
        // (America/New_York) reads both as 1:30 AM either side of its daylight-saving change, and the caption carries
        // that answer unchanged — the zone word moves with the clock because the formatter decides both.
        for (epoch, words) in [
            (1_790_919_000_000.0, "Oct 2, 1:30 AM EDT"),
            (1_793_601_000_000.0, "Nov 2, 1:30 AM EST"),
        ] {
            let mut asked: Option<Vec<(&'static str, &'static str)>> = None;
            let mut stand_in = |ms: f64, options: &[(&'static str, &'static str)]| {
                assert_eq!(ms, epoch, "a caption is about the instant it was given");
                asked = Some(options.to_vec());
                words.to_string()
            };
            let caption = label(Some(epoch), "Resets", &mut stand_in);
            drop(stand_in);
            assert_eq!(caption, format!("Resets {words}"));
            assert_eq!(
                asked.expect("the formatter is asked for the words"),
                label_options("Resets")
            );
        }
    }

    #[test]
    fn unreadable_times_get_no_caption_and_never_reach_the_formatter() {
        let mut calls = 0;
        let mut stand_in = |_: f64, _: &[(&'static str, &'static str)]| {
            calls += 1;
            "Nov 14, 3:05 PM".to_string()
        };
        for epoch in [
            None,
            Some(f64::NAN),
            Some(f64::INFINITY),
            Some(f64::NEG_INFINITY),
        ] {
            assert_eq!(label(epoch, "Sampled", &mut stand_in), "");
        }
        drop(stand_in);
        assert_eq!(calls, 0);
    }

    #[test]
    fn only_a_reset_caption_carries_a_zone_word() {
        for prefix in ["Sampled", "Expires", "Updated"] {
            assert!(
                !label_options(prefix)
                    .iter()
                    .any(|(key, _)| *key == "timeZoneName"),
                "{prefix} says no zone"
            );
        }
        assert_eq!(
            label_options("Resets").last(),
            Some(&("timeZoneName", "short"))
        );
        assert_eq!(label_options("Sampled"), label_options("Expires"));
    }
}
