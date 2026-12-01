//! L1: the one named reason the service gives when it declines a request, so the TS front door
//! answers instead. It travels as `x-aac-decline: <word>` on the private 503; TS counts it per
//! (route, reason). Composer-level words (`js::Decline`) map onto it in one place.
use crate::js;

/// Why Rust declined. The wire words are fixed: TS counts and logs them per route.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Decline {
    /// The input is not the shape the composer proved (keys, types, envelope).
    Shape,
    /// A number outside the proved formatting or rounding domain.
    Number,
    /// A date or time the composer cannot read as the engine does.
    Date,
    /// Display-zone facts that do not prove the page's zone.
    Zone,
    /// Locale or engine words the composer cannot reproduce.
    Locale,
    /// A sort pair outside the proved collation ranks.
    Collation,
    /// The request names a generation Rust no longer (or does not yet) hold.
    Stale,
    /// The bounded blocking pool is full.
    Busy,
    /// The route's budget ran out before an answer was ready.
    Deadline,
    /// An input or route the composer does not support.
    Unsupported,
    /// A failure inside the service (a task that ended without an answer).
    Internal,
}

impl Decline {
    /// Every reason, in wire order.
    pub const ALL: [Decline; 11] = [
        Decline::Shape,
        Decline::Number,
        Decline::Date,
        Decline::Zone,
        Decline::Locale,
        Decline::Collation,
        Decline::Stale,
        Decline::Busy,
        Decline::Deadline,
        Decline::Unsupported,
        Decline::Internal,
    ];

    /// The one plain line the page draws when this reason leaves it no view: what could not be proven, and
    /// that a Refresh asks again. The service writes it into the answer's `decline`; the page never composes.
    pub fn refusal(self) -> &'static str {
        match self {
            Decline::Shape => {
                "Home cannot be shown: this reading is not in the shape this app proves. Refresh to try again."
            }
            Decline::Number => {
                "Home cannot be shown: one of this reading's numbers is outside the range this app proves. Refresh to try again."
            }
            Decline::Date => {
                "Home cannot be shown: one of this reading's dates is not one this app can read. Refresh to try again."
            }
            Decline::Zone => {
                "Home cannot be shown: this browser's display zone could not be proven. Refresh to try again."
            }
            Decline::Locale => {
                "Home cannot be shown: this browser's number or date formats could not be proven. Refresh to try again."
            }
            Decline::Collation => {
                "Home cannot be shown: the account order could not be proven. Refresh to try again."
            }
            Decline::Stale => {
                "Home cannot be shown: the reading this page asked for is no longer held. Refresh to try again."
            }
            Decline::Busy => {
                "Home cannot be shown: the server was too busy to build it. Refresh to try again."
            }
            Decline::Deadline => {
                "Home cannot be shown: the server ran out of time to build it. Refresh to try again."
            }
            Decline::Unsupported => {
                "Home cannot be shown: this reading needs something this app does not draw yet. Refresh to try again."
            }
            Decline::Internal => {
                "Home cannot be shown: the server could not build it. Refresh to try again."
            }
        }
    }

    /// The `x-aac-decline` header word.
    pub fn as_str(self) -> &'static str {
        match self {
            Decline::Shape => "shape",
            Decline::Number => "number",
            Decline::Date => "date",
            Decline::Zone => "zone",
            Decline::Locale => "locale",
            Decline::Collation => "collation",
            Decline::Stale => "stale",
            Decline::Busy => "busy",
            Decline::Deadline => "deadline",
            Decline::Unsupported => "unsupported",
            Decline::Internal => "internal",
        }
    }
}

impl From<js::Decline> for Decline {
    /// The composers' detail words. `fact` is a missing engine (Intl) fact; `case-map` is a
    /// case mapping the collation ranks do not cover; `type`, `coercion`, `input` and
    /// `proto-key` are shapes; `open-progress` is a Claude Open the view does not draw yet;
    /// `registry` is the service's own embedded table failing to load.
    fn from(detail: js::Decline) -> Self {
        match detail.0 {
            "number" => Decline::Number,
            "date" => Decline::Date,
            "zone" => Decline::Zone,
            "locale" | "fact" => Decline::Locale,
            "collation" | "case-map" => Decline::Collation,
            "shape" | "type" | "coercion" | "input" | "proto-key" => Decline::Shape,
            "registry" => Decline::Internal,
            _ => Decline::Unsupported,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_unique_lowercase_and_cover_the_design_list() {
        let words: Vec<_> = Decline::ALL.iter().map(|d| d.as_str()).collect();
        assert_eq!(
            words,
            [
                "shape",
                "number",
                "date",
                "zone",
                "locale",
                "collation",
                "stale",
                "busy",
                "deadline",
                "unsupported",
                "internal"
            ]
        );
    }

    #[test]
    fn every_reason_says_what_could_not_be_proven_and_that_refresh_retries() {
        let mut seen = std::collections::HashSet::new();
        for reason in Decline::ALL {
            let line = reason.refusal();
            assert!(
                line.starts_with("Home cannot be shown: "),
                "{reason:?}: {line}"
            );
            assert!(
                line.ends_with(" Refresh to try again."),
                "{reason:?}: {line}"
            );
            assert!(!line.contains("  "), "{reason:?}: {line}");
            assert!(
                seen.insert(line),
                "{reason:?} repeats another reason's line"
            );
        }
    }

    #[test]
    fn composer_details_map_to_a_named_reason() {
        for (detail, reason) in [
            ("number", Decline::Number),
            ("date", Decline::Date),
            ("zone", Decline::Zone),
            ("fact", Decline::Locale),
            ("locale", Decline::Locale),
            ("collation", Decline::Collation),
            ("case-map", Decline::Collation),
            ("type", Decline::Shape),
            ("proto-key", Decline::Shape),
            ("shape", Decline::Shape),
            ("coercion", Decline::Shape),
            ("input", Decline::Shape),
            ("registry", Decline::Internal),
            ("open-progress", Decline::Unsupported),
            ("anything-else", Decline::Unsupported),
        ] {
            assert_eq!(Decline::from(js::Decline(detail)), reason, "{detail}");
        }
    }
}
