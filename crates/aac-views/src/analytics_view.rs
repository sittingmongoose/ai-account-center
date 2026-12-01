//! The Analytics view's words: the numbers, shares and axes `analytics-usage.mjs` writes beside a reading.
//! The composition itself is [`crate::analytics`]; this module is only the vocabulary around a number, so a
//! reading is never rounded into a lie: a missing one says [`UNAVAILABLE`] and never a zero, a sliver of a share
//! says `<0.1` and never `0.0`, and a value the proven `Intl` layer ([`aac_num::intl`]) does not cover says
//! nothing (`None`) rather than an invented word.
//!
//! The digits are the engine's own: `aac_num::intl` reproduces `Intl.NumberFormat` in en-US, pinned against the
//! Node corpus (`tests/spec/num/intl.json`) on every value it admits. The page's formatters read the browser's
//! locale; the view is served only when that locale is the proven one (`Fmt::proven_style`), the same rule
//! Home's view already follows.

use aac_num::civil;
use aac_num::intl;

use crate::analytics_time;

/// A reading the view has none of: never a zero.
pub const UNAVAILABLE: &str = "Unavailable";

/// `finite(value)`: a number the page may write words for. `Intl` writes `NaN` and `∞` for these, which no view
/// says; a missing reading and a non-finite one both read [`UNAVAILABLE`].
fn finite(value: f64) -> Option<f64> {
    value.is_finite().then_some(value)
}

/// `tokC`: a token count in compact form to three significant digits ("999", "62.5K", "1.23M").
pub fn tok_compact(value: f64) -> Option<String> {
    aac_num::intl::compact_sig3(finite(value)?)
}

/// `tokX`: a whole token count in words ("1,234 tokens").
pub fn tok_text(value: f64) -> Option<String> {
    aac_num::intl::decimal0(finite(value)?).map(|count| format!("{count} tokens"))
}

/// `money`: an estimated API-equivalent cost, two decimals ("$12.34"). An estimate, never a bill.
pub fn money(value: f64) -> Option<String> {
    aac_num::intl::usd(finite(value)?)
}

/// `share1` for the composer's own computed share (a KPI's cache share): the same clamps, over any finite double.
#[allow(clippy::manual_range_contains)]
pub fn share1_any(value: f64) -> Option<String> {
    let value = finite(value)?;
    if value > 0.0 && value < 0.05 {
        return Some("<0.1".to_owned());
    }
    if value < 100.0 && value >= 99.95 {
        return Some(">99.9".to_owned());
    }
    aac_num::intl::decimal1_any(value)
}

/// `share2` for the composer's own computed share: the same clamps, over any finite double.
#[allow(clippy::manual_range_contains)]
pub fn share2_any(value: f64) -> Option<String> {
    let value = finite(value)?;
    if value > 0.0 && value < 0.005 {
        return Some("<0.01".to_owned());
    }
    if value < 100.0 && value > 99.995 {
        return Some(">99.99".to_owned());
    }
    aac_num::intl::decimal2_any(value)
}

/// `money` for the composer's own computed totals (a KPI sum), where no page reading has to be proved.
pub fn money_any(value: f64) -> Option<String> {
    aac_num::intl::usd_any(finite(value)?)
}

/// `moneyAxis`: an axis label — whole dollars unless the step keeps cents.
pub fn money_axis(value: f64, step: f64) -> Option<String> {
    let value = finite(value)?;
    if step.fract() == 0.0 {
        aac_num::intl::usd0(value)
    } else {
        aac_num::intl::usd(value)
    }
}

/// `share1`: a percentage to one decimal, clamped where rounding would lie: a sliver below 0.1 reads "<0.1", and
/// 99.95 up to (but not including) 100 reads ">99.9".
pub fn share1(value: f64) -> Option<String> {
    let value = finite(value)?;
    if value > 0.0 && value < 0.05 {
        return Some("<0.1".into());
    }
    if (99.95..100.0).contains(&value) {
        return Some(">99.9".into());
    }
    aac_num::intl::decimal1(value)
}

/// `share2`: the same to two decimals: "<0.01", ">99.99".
pub fn share2(value: f64) -> Option<String> {
    let value = finite(value)?;
    if value > 0.0 && value < 0.005 {
        return Some("<0.01".into());
    }
    // the lower end is strict in the script: exactly 99.995 still rounds to "100"
    #[allow(clippy::manual_range_contains)]
    if value < 100.0 && value > 99.995 {
        return Some(">99.99".into());
    }
    aac_num::intl::decimal2(value)
}

/// `intText`: a rounded whole number ("1,235"), `Math.round`'s halves going up.
pub fn int_text(value: f64) -> Option<String> {
    aac_num::intl::decimal0(aac_num::ecma::math_round(finite(value)?))
}

// ---------------------------------------------------------------- the clocks a reading carries

/// `duration`: a span in its largest two units — "40s", "7m", "2h 5m", "1d 3h". A span under a second is one
/// second, never zero. A non-finite span is not a span: the callers ([`rel_txt`], [`until_txt`]) guard it first.
pub fn duration(ms: f64) -> String {
    let ms = ms.max(0.0);
    let minutes = (ms / 60_000.0).floor();
    let hours = (minutes / 60.0).floor();
    let days = (hours / 24.0).floor();
    if days >= 1.0 {
        return format!("{}d {}h", days as i64, hours as i64 % 24);
    }
    if hours >= 1.0 {
        return format!("{}h {}m", hours as i64, minutes as i64 % 60);
    }
    if minutes >= 1.0 {
        return format!("{}m", minutes as i64);
    }
    format!("{}s", ((ms / 1000.0).floor() as i64).max(1))
}

/// `relTxt`: when a reading was taken — "just now" under ten seconds, then "10s ago", "2h 5m ago", and the word a
/// missing one gets: "time unavailable".
pub fn rel_txt(at: f64, now: f64) -> String {
    if !at.is_finite() {
        return "time unavailable".into();
    }
    if now - at < 10_000.0 {
        "just now".into()
    } else {
        format!("{} ago", duration(now - at))
    }
}

// ---------------------------------------------------------------- clock and day words in the display zone
//
// `analytics-usage.mjs:52-69`: every one of these is an `Intl.DateTimeFormat` in the *display* zone, so each takes
// the zone facts the page proves (`aac_num::intl::Zone`) and the style its formatter proves (`Style`: the space
// before AM/PM, and whether a date and a clock join with ", " or " at "). `zoneName` is deliberately absent: the
// short name ("EDT") is a formatting fact only the engine holds — two zones with the same offsets name themselves
// differently — so the page's own probe must carry it, and nothing here invents one.

/// `hourTxt`: the hour of a reading ("4 AM", "12 AM").
pub fn hour_txt(zone: &intl::Zone, style: intl::Style, at: i64) -> Option<String> {
    let part = analytics_time::parts(zone, at)?;
    Some(format!(
        "{}{}{}",
        clock_hour(part.hour),
        style.sep,
        am_pm(part.hour)
    ))
}

/// `clockTxt`: the hour and minute of a reading ("4:30 AM", "12:05 PM").
pub fn clock_txt(zone: &intl::Zone, style: intl::Style, at: i64) -> Option<String> {
    let part = analytics_time::parts(zone, at)?;
    Some(format!(
        "{}:{:02}{}{}",
        clock_hour(part.hour),
        part.minute,
        style.sep,
        am_pm(part.hour)
    ))
}

/// `mdTxt`: a date in the display zone ("Nov 5").
pub fn md_txt(zone: &intl::Zone, at: i64) -> Option<String> {
    let part = analytics_time::parts(zone, at)?;
    Some(month_day(part.month, part.day))
}

/// `mdyTxt`: the same with its year ("Nov 5, 2025").
pub fn mdy_txt(zone: &intl::Zone, at: i64) -> Option<String> {
    let part = analytics_time::parts(zone, at)?;
    Some(format!(
        "{}, {}",
        month_day(part.month, part.day),
        part.year
    ))
}

/// `wmdTxt`: a weekday and a date ("Wed, Nov 5").
pub fn wmd_txt(zone: &intl::Zone, at: i64) -> Option<String> {
    let part = analytics_time::parts(zone, at)?;
    Some(format!(
        "{}, {}",
        weekday_name(zone, at)?,
        month_day(part.month, part.day)
    ))
}

/// `wmdyTxt`: a weekday, a date and its year ("Wed, Nov 5, 2025").
pub fn wmdy_txt(zone: &intl::Zone, at: i64) -> Option<String> {
    let part = analytics_time::parts(zone, at)?;
    Some(format!(
        "{}, {}, {}",
        weekday_name(zone, at)?,
        month_day(part.month, part.day),
        part.year
    ))
}

/// `wdTxt`: a weekday ("Wed").
pub fn wd_txt(zone: &intl::Zone, at: i64) -> Option<String> {
    weekday_name(zone, at)
}

/// `timeTxt`: a date and a clock, joined as the page's locale joins them ("Nov 5, 4:30 AM", "Jan 5 at 12:07 AM").
pub fn time_txt(zone: &intl::Zone, style: intl::Style, at: i64) -> Option<String> {
    Some(format!(
        "{}{}{}",
        md_txt(zone, at)?,
        style.joiner,
        clock_txt(zone, style, at)?
    ))
}

/// `monthTxt` (`F_MON`): the short month of an instant ("Sep"), which is what the trend's axis writes.
pub fn month_txt(zone: &intl::Zone, at: i64) -> Option<String> {
    let part = analytics_time::parts(zone, at)?;
    Some(civil::MONTHS[(part.month - 1) as usize].to_owned())
}

/// `yearTxt` (`F_YEAR`): the display-zone year of an instant ("2026").
pub fn year_txt(zone: &intl::Zone, at: i64) -> Option<String> {
    Some(analytics_time::parts(zone, at)?.year.to_string())
}

/// `needsYear`: true when dates from `a` to `b` need their year — they fall in two years, or not in the year of
/// `now`.
pub fn needs_year(zone: &intl::Zone, a: i64, b: i64, now: i64) -> Option<bool> {
    let year = analytics_time::parts(zone, a)?.year;
    Some(
        year != analytics_time::parts(zone, b)?.year
            || year != analytics_time::parts(zone, now)?.year,
    )
}

/// `dayPair`: "Nov 6 to Nov 13", or "Nov 12, 2024 to Nov 13, 2026" when the year is needed.
pub fn day_pair(zone: &intl::Zone, a: i64, b: i64, now: i64) -> Option<String> {
    let with_year = needs_year(zone, a, b, now)?;
    let word = |at: i64| -> Option<String> {
        if with_year {
            mdy_txt(zone, at)
        } else {
            md_txt(zone, at)
        }
    };
    Some(format!("{} to {}", word(a)?, word(b)?))
}

/// The hour a 12-hour clock writes: midnight and noon are 12, not 0.
fn clock_hour(hour: i64) -> i64 {
    if hour % 12 == 0 { 12 } else { hour % 12 }
}

/// `AM` before noon, `PM` from noon on.
fn am_pm(hour: i64) -> &'static str {
    if hour < 12 { "AM" } else { "PM" }
}

/// "Nov 5": the engine's short month and the day of the month, unpunctuated.
fn month_day(month: i64, day: i64) -> String {
    format!("{} {day}", civil::MONTHS[(month - 1) as usize])
}

/// "Wed": the engine's short weekday name.
fn weekday_name(zone: &intl::Zone, at: i64) -> Option<String> {
    Some(civil::WEEKDAYS[analytics_time::weekday_sun0(zone, at)?].to_owned())
}

/// `untilTxt`: how long a window has left — "reset due" at or past its instant, "in 2h 4m" before it, and nothing
/// at all when there is no instant.
pub fn until_txt(at: f64, now: f64) -> String {
    if !at.is_finite() {
        return String::new();
    }
    if at - now <= 0.0 {
        "reset due".into()
    } else {
        format!("in {}", duration(at - now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every word here is the one `Intl.NumberFormat` writes in en-US, digit for digit (analytics-usage.mjs
    /// `tokC`/`tokX`/`money`/`moneyAxis`/`intText`).
    #[test]
    fn the_numbers_are_intls_own() {
        assert_eq!(tok_compact(999.0).as_deref(), Some("999"));
        assert_eq!(tok_compact(62_500.0).as_deref(), Some("62.5K"));
        assert_eq!(tok_compact(1_234_567.0).as_deref(), Some("1.23M"));
        assert_eq!(tok_text(1234.4).as_deref(), Some("1,234 tokens"));
        assert_eq!(tok_text(0.0).as_deref(), Some("0 tokens"));
        assert_eq!(money(12.345).as_deref(), Some("$12.35"));
        assert_eq!(money(0.0).as_deref(), Some("$0.00"));
        assert_eq!(money(2.675).as_deref(), Some("$2.68"));
        assert_eq!(money_axis(1234.5, 100.0).as_deref(), Some("$1,235"));
        assert_eq!(money_axis(1.5, 0.5).as_deref(), Some("$1.50"));
        assert_eq!(int_text(1234.6).as_deref(), Some("1,235"));
        assert_eq!(int_text(1234.4).as_deref(), Some("1,234"));
        assert_eq!(int_text(-0.4).as_deref(), Some("-0"));
    }

    /// A share never rounds a real reading into a lie: a sliver reads "<0.1", near-certainty ">99.9", and 100
    /// itself still says "100.0" (both clamps in the script are strict).
    #[test]
    fn shares_clamp_instead_of_rounding_away() {
        assert_eq!(share1(0.04).as_deref(), Some("<0.1"));
        assert_eq!(share1(0.05).as_deref(), Some("0.1"));
        assert_eq!(share1(62.55).as_deref(), Some("62.6"));
        assert_eq!(share1(99.94).as_deref(), Some("99.9"));
        assert_eq!(share1(99.95).as_deref(), Some(">99.9"));
        assert_eq!(share1(100.0).as_deref(), Some("100.0"));
        assert_eq!(share2(0.004).as_deref(), Some("<0.01"));
        assert_eq!(share2(12.345).as_deref(), Some("12.35"));
        assert_eq!(share2(99.996).as_deref(), Some(">99.99"));
        assert_eq!(share2(100.0).as_deref(), Some("100"));
    }

    /// The spans and clocks, pinned against the script's own answers (node, analytics-usage.mjs).
    #[test]
    fn spans_and_clocks_say_what_the_script_says() {
        assert_eq!(duration(0.0), "1s");
        assert_eq!(duration(1400.0), "1s");
        assert_eq!(duration(-500.0), "1s");
        assert_eq!(duration(60_000.0), "1m");
        assert_eq!(duration(3_600_000.0), "1h 0m");
        assert_eq!(duration(7_500_000.0), "2h 5m");
        assert_eq!(duration(100_000_000.0), "1d 3h");
        assert_eq!(rel_txt(1000.0, 10_499.0), "just now");
        assert_eq!(rel_txt(1000.0, 11_000.0), "10s ago");
        assert_eq!(rel_txt(f64::NAN, 5.0), "time unavailable");
        assert_eq!(until_txt(0.0, 10.0), "reset due");
        assert_eq!(until_txt(10.0, 10.0), "reset due");
        assert_eq!(until_txt(7_210_000.0, 10_000.0), "in 2h 0m");
        assert_eq!(until_txt(f64::NAN, 5.0), "");
    }

    /// The page's own zone facts for New York from 2025-10-01 through 2027 (`Intl.DateTimeFormat` with
    /// `timeZoneName: 'longOffset'`, printed by Node 26 on Nas1), and the style its probe proves there.
    fn new_york() -> intl::Zone {
        intl::Zone::proven(
            1_759_276_800_000,
            1_798_761_600_000,
            &[
                [1_759_276_800_000, -240],
                [1_762_063_200_000, -300],
                [1_772_953_200_000, -240],
                [1_793_512_800_000, -300],
            ],
        )
        .expect("New York from October 2025 through 2027")
    }

    fn style() -> intl::Style {
        intl::Style {
            sep: " ",
            joiner: ", ",
        }
    }

    /// Every word below is the script's own: `analytics-usage.mjs`'s `hourTxt`, `clockTxt`, `mdTxt`, `wmdTxt`,
    /// `wmdyTxt`, `wdTxt` and `timeTxt` run by node in the display zone `America/New_York`, at six instants that
    /// cover the fall back, the skipped spring hour and a plain November afternoon.
    #[test]
    fn the_clock_and_day_words_are_the_scripts_own() {
        let zone = new_york();
        let style = style();
        // 2025-11-05T10:50Z: 4:30 AM EST, a Wednesday
        let at = 1_762_335_000_000;
        assert_eq!(hour_txt(&zone, style, at).as_deref(), Some("4 AM"));
        assert_eq!(clock_txt(&zone, style, at).as_deref(), Some("4:30 AM"));
        assert_eq!(md_txt(&zone, at).as_deref(), Some("Nov 5"));
        assert_eq!(mdy_txt(&zone, at).as_deref(), Some("Nov 5, 2025"));
        assert_eq!(wmd_txt(&zone, at).as_deref(), Some("Wed, Nov 5"));
        assert_eq!(wmdy_txt(&zone, at).as_deref(), Some("Wed, Nov 5, 2025"));
        assert_eq!(wd_txt(&zone, at).as_deref(), Some("Wed"));
        assert_eq!(
            time_txt(&zone, style, at).as_deref(),
            Some("Nov 5, 4:30 AM")
        );
        assert_eq!(month_txt(&zone, at).as_deref(), Some("Nov"));
        assert_eq!(year_txt(&zone, at).as_deref(), Some("2025"));
        // 2025-11-02T03:10Z: just after the fall back, the 12 o'clock hour
        let at = 1_762_057_800_000;
        assert_eq!(hour_txt(&zone, style, at).as_deref(), Some("12 AM"));
        assert_eq!(clock_txt(&zone, style, at).as_deref(), Some("12:30 AM"));
        assert_eq!(wmd_txt(&zone, at).as_deref(), Some("Sun, Nov 2"));
        assert_eq!(
            time_txt(&zone, style, at).as_deref(),
            Some("Nov 2, 12:30 AM")
        );
        // 2025-11-01T23:40Z: 9:00 PM EDT, a Saturday
        let at = 1_762_045_200_000;
        assert_eq!(hour_txt(&zone, style, at).as_deref(), Some("9 PM"));
        assert_eq!(clock_txt(&zone, style, at).as_deref(), Some("9:00 PM"));
        assert_eq!(
            time_txt(&zone, style, at).as_deref(),
            Some("Nov 1, 9:00 PM")
        );
        // 2026-03-08T08:30Z and 07:30Z: the hour after the spring forward, and the 3 o'clock it skipped
        assert_eq!(
            clock_txt(&zone, style, 1_772_958_600_000).as_deref(),
            Some("4:30 AM")
        );
        assert_eq!(
            clock_txt(&zone, style, 1_772_955_000_000).as_deref(),
            Some("3:30 AM")
        );
        assert_eq!(
            wmdy_txt(&zone, 1_772_955_000_000).as_deref(),
            Some("Sun, Mar 8, 2026")
        );
        // 2026-11-02T00:00Z: 5:40 PM EST, the day the year changes under the range
        let at = 1_793_572_800_000;
        assert_eq!(clock_txt(&zone, style, at).as_deref(), Some("5:40 PM"));
        assert_eq!(wmdy_txt(&zone, at).as_deref(), Some("Sun, Nov 1, 2026"));
    }

    /// `needsYear` and `dayPair`, the same way: node's answers for three date pairs, one of them across a year.
    #[test]
    fn a_range_says_its_year_only_when_it_needs_one() {
        let zone = new_york();
        let (nov1, nov5, nov26) = (1_762_045_200_000, 1_762_335_000_000, 1_793_572_800_000);
        assert_eq!(needs_year(&zone, nov1, nov5, nov5), Some(false));
        assert_eq!(
            day_pair(&zone, nov1, nov5, nov5).as_deref(),
            Some("Nov 1 to Nov 5")
        );
        assert_eq!(needs_year(&zone, nov1, nov26, nov26), Some(true));
        assert_eq!(
            day_pair(&zone, nov1, nov26, nov26).as_deref(),
            Some("Nov 1, 2025 to Nov 1, 2026")
        );
        assert_eq!(
            day_pair(&zone, nov1, nov1, nov26).as_deref(),
            Some("Nov 1, 2025 to Nov 1, 2025")
        );
    }

    /// An instant the zone facts do not cover says nothing: the page's own formatter answers, not a guessed hour.
    #[test]
    fn a_word_outside_the_zone_says_nothing() {
        let zone = new_york();
        assert_eq!(clock_txt(&zone, style(), 0), None);
        assert_eq!(md_txt(&zone, 0), None);
        assert_eq!(
            needs_year(&zone, 0, 1_762_335_000_000, 1_762_335_000_000),
            None
        );
    }

    /// A value outside the reading domain says nothing rather than a guessed word; the caller writes
    /// [`UNAVAILABLE`] only when the reading itself is missing.
    #[test]
    fn readings_outside_the_proven_layer_say_nothing() {
        assert_eq!(tok_compact(1e13).as_deref(), Some("10T"));
        assert_eq!(tok_compact(1e16), None);
        assert_eq!(money(f64::INFINITY), None);
        assert_eq!(int_text(f64::NAN), None);
        assert_eq!(share1(f64::NAN), None);
        assert_eq!(UNAVAILABLE, "Unavailable");
    }
}
