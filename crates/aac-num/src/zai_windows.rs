//! Z.ai quota window keys, from the collectors that write them to the rules that read them.
//!
//! Both collectors build a key from the provider's meter, unit and count (Python
//! `repr` text, so a count of 1 is written `1.0`), and add a `-<index>` suffix
//! when the same base key is doubled. The reset rules ask these functions which
//! key is the weekly window or a reset pack instead of spelling the key again.

use crate::py;
use alloc::collections::BTreeSet;
use alloc::format;
use alloc::string::String;

/// Which Z.ai reset pack window a key names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetPackKind {
    /// The 5-hour reset packs.
    FiveHour,
    /// The weekly reset packs.
    Weekly,
}

impl ResetPackKind {
    /// The key the collectors write for this reset pack window.
    pub fn key(self) -> String {
        let suffix = match self {
            Self::FiveHour => "5h",
            Self::Weekly => "weekly",
        };
        format!("reset-packs-{suffix}")
    }

    /// The short word the page uses for this pack kind.
    pub fn short(self) -> &'static str {
        match self {
            Self::FiveHour => "5h",
            Self::Weekly => "weekly",
        }
    }
}

/// One quota window key: `<meter>-<unit>-<count>` with a Python `repr` count,
/// suffixed with `-<index>` when the base key is already in `seen`.
pub fn window_key(
    meter: &str,
    unit: &str,
    count: Option<f64>,
    index: usize,
    seen: &mut BTreeSet<String>,
) -> String {
    let count = match count {
        Some(n) => py::repr(n),
        None => String::from("None"),
    };
    let base = format!("{meter}-{unit}-{count}");
    if seen.insert(base.clone()) {
        base
    } else {
        let key = format!("{base}-{index}");
        seen.insert(key.clone());
        key
    }
}

/// The key the collectors write for Z.ai's weekly token window.
pub fn weekly_window_key() -> String {
    let mut seen = BTreeSet::new();
    window_key("tokens", "6", Some(1.0), 0, &mut seen)
}

fn matches_numbered(key: &str, base: &str) -> bool {
    key == base
        || key
            .strip_prefix(base)
            .and_then(|rest| rest.strip_prefix('-'))
            .is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()))
}

/// Whether `key` names Z.ai's weekly token window, with or without the
/// collectors' duplicate `-<index>` suffix.
pub fn is_weekly_window(key: &str) -> bool {
    matches_numbered(key, &weekly_window_key())
}

/// Which reset pack window `key` names, if any.
pub fn reset_pack_kind(key: &str) -> Option<ResetPackKind> {
    [ResetPackKind::FiveHour, ResetPackKind::Weekly]
        .into_iter()
        .find(|kind| key == kind.key())
}

/// Whether `key` names Z.ai's weekly reset pack window.
pub fn is_weekly_reset_pack(key: &str) -> bool {
    reset_pack_kind(key) == Some(ResetPackKind::Weekly)
}

/// Whether `key` names one of Z.ai's reset pack windows.
pub fn is_reset_pack(key: &str) -> bool {
    reset_pack_kind(key).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_collector_key_builds_once_and_suffixes_a_doubled_base() {
        let mut seen = BTreeSet::new();
        let base = window_key("tokens", "6", Some(1.0), 0, &mut seen);
        assert_eq!(base, weekly_window_key());
        assert!(base.ends_with("-1.0"));
        assert_eq!(
            window_key("tokens", "6", Some(1.0), 1, &mut seen),
            format!("{base}-1")
        );
        assert_eq!(
            window_key("tokens", "3", Some(5.0), 2, &mut seen),
            "tokens-3-5.0"
        );
        assert_eq!(
            window_key("credits", "None", None, 3, &mut seen),
            "credits-None-None"
        );
    }

    #[test]
    fn the_weekly_window_accepts_the_collector_key_and_a_duplicate_suffix() {
        assert!(is_weekly_window(&weekly_window_key()));
        assert!(is_weekly_window(&format!("{}-2", weekly_window_key())));
        assert!(!is_weekly_window(&window_key(
            "tokens",
            "3",
            Some(5.0),
            0,
            &mut BTreeSet::new()
        )));
        assert!(!is_weekly_window(&format!("{}-x", weekly_window_key())));
    }

    #[test]
    fn reset_pack_kinds_match_their_keys_only() {
        assert_eq!(
            reset_pack_kind(&ResetPackKind::FiveHour.key()),
            Some(ResetPackKind::FiveHour)
        );
        assert_eq!(
            reset_pack_kind(&ResetPackKind::Weekly.key()),
            Some(ResetPackKind::Weekly)
        );
        assert!(is_weekly_reset_pack(&ResetPackKind::Weekly.key()));
        assert!(!is_weekly_reset_pack(&ResetPackKind::FiveHour.key()));
        assert!(is_reset_pack(&ResetPackKind::FiveHour.key()));
        assert!(!is_reset_pack("reset-packs"));
    }
}
