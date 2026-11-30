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

    /// A value outside the proven layer says nothing rather than a guessed word; the caller writes
    /// [`UNAVAILABLE`] only when the reading itself is missing.
    #[test]
    fn readings_outside_the_proven_layer_say_nothing() {
        assert_eq!(tok_compact(1e13), None);
        assert_eq!(money(f64::INFINITY), None);
        assert_eq!(int_text(f64::NAN), None);
        assert_eq!(share1(f64::NAN), None);
        assert_eq!(UNAVAILABLE, "Unavailable");
    }
}
