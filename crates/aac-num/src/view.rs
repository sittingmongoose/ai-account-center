//! The bounded number domains the M3 views were proven on: Status, Scoreboard and Home (their goldens, the
//! 120,992 forms of `tests/spec/read-numbers.json`, the Home spec table and fuzz), and live readings (release 60).
//!
//! The [`crate::ecma`] and [`crate::intl`] operations are exact well beyond them (the L3 corpus covers all of
//! binary64), but every view's decline counts were recorded against these domains, so they are the admitted ones.
//! Widening one is a separate change: it serves values that decline today and moves those counts.
use crate::{abs, ecma, is_integral};
use alloc::string::String;

/// The smallest nonzero magnitude admitted.
pub const LOW: f64 = 1e-22;
/// The largest magnitude [`in_domain`] admits.
pub const HIGH: f64 = 1e12;
/// The largest magnitude a live reading is formatted on (release 60): a provider's token budget, usage or balance
/// count. Every plan is under it, and a count above it is more likely corrupt than real, so it keeps an honest
/// unavailable instead of a number. [`crate::intl`] is exact far past it.
pub const READING_HIGH: f64 = 1e15;

/// Zero, or a magnitude in `[1e-22, 1e12]`.
pub fn in_domain(x: f64) -> bool {
    x == 0.0 || (LOW..=HIGH).contains(&abs(x))
}

/// Whether a live reading formats ([`crate::intl`]'s words): zero, or a magnitude in `[LOW, READING_HIGH]`, integer
/// or not.
///
/// A reading needs no 10-significant-digit proof: `Intl` rounds the shortest round-trip digits to its display
/// precision (half expand), so 58.333333333333336 writes `58.33` exactly as the page's own formatter wrote it before
/// the port. [`string_admitted`] keeps that proof where the exact `String(x)` word is what the view means.
pub fn reading_admitted(x: f64) -> bool {
    x == 0.0 || (LOW..=READING_HIGH).contains(&abs(x))
}

/// Whether [`string`] admits `x`: in the domain, and an integer or the nearest double to its own 10-significant-digit
/// rounding (`Number(x.toPrecision(10)) === x`).
pub fn string_admitted(x: f64) -> bool {
    in_domain(x) && (is_integral(x) || precision(x, 10) == Some(x))
}

/// `String(x)` on the admitted domain ([`string_admitted`]).
pub fn string(x: f64) -> Option<String> {
    string_admitted(x).then(|| ecma::to_string(x))
}

/// `Number(x.toPrecision(digits))` for `digits` 1 to 10 on the domain; zero (either sign) is `+0` for any `digits`.
pub fn precision(x: f64, digits: u32) -> Option<f64> {
    if x == 0.0 {
        return Some(0.0);
    }
    if !in_domain(x) || !(1..=10).contains(&digits) {
        return None;
    }
    ecma::precision_value(x, digits)
}

/// `x.toFixed(places)` for `places` 0 to 6 on the domain.
pub fn fixed(x: f64, places: u32) -> Option<String> {
    if !in_domain(x) || places > 6 {
        return None;
    }
    ecma::to_fixed(x, places)
}

/// `String(Math.round(x))` while the rounded value's magnitude is at most 1e12.
pub fn round_word(x: f64) -> Option<String> {
    let rounded = ecma::math_round(x);
    (rounded.is_finite() && abs(rounded) <= HIGH).then(|| ecma::to_string(rounded))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_domain_is_the_one_the_views_were_proven_on() {
        for x in [
            1e21,
            -1e21,
            2251799813685247.2,
            0.12345678901234567,
            f64::NAN,
            f64::INFINITY,
            1e-23,
            33.333333333333336,
            1e12 + 0.5,
        ] {
            assert_eq!(string(x), None, "{x}");
        }
        for (x, text) in [
            (-0.0, "0"),
            (1e12, "1000000000000"),
            (0.25, "0.25"),
            (1e-7, "1e-7"),
            (1e-22, "1e-22"),
        ] {
            assert_eq!(string(x).as_deref(), Some(text), "{x}");
        }
        assert_eq!(precision(-0.0, 0), Some(0.0));
        assert_eq!(precision(5.0, 11), None);
        assert_eq!(fixed(1.25, 7), None);
        assert_eq!(fixed(-0.0, 1).as_deref(), Some("0.0"));
        assert_eq!(round_word(-0.49999999999999994).as_deref(), Some("0"));
        assert_eq!(round_word(1e30), None);
    }

    /// Release 60: a live reading reaches 1e15 (token budgets in the trillions are real), integer or not; beyond it
    /// the honest unavailable stays.
    #[test]
    fn the_reading_domain_reaches_the_trillions_and_still_bounds_a_corrupt_count() {
        for x in [
            0.0,
            -0.0,
            4.6e3,
            58.333333333333336,
            1.6e12,
            4.8e12,
            1e14,
            1e15,
            -1e15,
            LOW,
        ] {
            assert!(reading_admitted(x), "{x}");
        }
        for x in [
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            1e-23,
            1e16,
            2251799813685247.2,
        ] {
            assert!(!reading_admitted(x), "{x}");
        }
        // The exact `String(x)` word keeps its own narrower proof.
        assert!(!string_admitted(58.333333333333336));
        assert!(string_admitted(1e12));
    }
}
