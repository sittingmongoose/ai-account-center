use serde_json::Value as Json;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ReportScan {
    NotLanded,
    Failed {
        state: &'static str,
        reason: String,
    },
    #[default]
    Landed,
}

impl ReportScan {
    #[must_use]
    pub fn of(state: &str, scanned: bool, root: &str) -> Self {
        match (scanned, state) {
            (false, _) => Self::NotLanded,
            (true, "missing") => Self::Failed {
                state: "missing",
                reason: format!("No agent reports folder at {root}."),
            },
            (true, "error") => Self::Failed {
                state: "error",
                reason: "The agent reports folder could not be listed.".to_owned(),
            },
            _ => Self::Landed,
        }
    }

    #[must_use]
    pub fn source_words(self) -> Option<(&'static str, String)> {
        match self {
            Self::NotLanded => Some(("missing", "Waiting for the first scan.".to_owned())),
            Self::Failed { state, reason } => Some((state, reason)),
            Self::Landed => None,
        }
    }

    #[must_use]
    pub fn pin_note(&self) -> Option<String> {
        match self {
            Self::NotLanded => Some("Its report is not read yet.".to_owned()),
            Self::Failed { reason, .. } => Some(format!("Its report could not be read. {reason}")),
            Self::Landed => None,
        }
    }
}

#[must_use]
pub fn source_is_unread(reports: &Json) -> bool {
    matches!(reports["state"].as_str(), Some("missing" | "error"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_scan_is_not_landed_failed_or_landed_and_only_a_landed_one_claims_nothing() {
        for (state, scanned, source, note) in [
            (
                "missing",
                false,
                Some(("missing", "Waiting for the first scan.")),
                Some("Its report is not read yet."),
            ),
            (
                "missing",
                true,
                Some(("missing", "No agent reports folder at /reports.")),
                Some("Its report could not be read. No agent reports folder at /reports."),
            ),
            (
                "error",
                true,
                Some(("error", "The agent reports folder could not be listed.")),
                Some("Its report could not be read. The agent reports folder could not be listed."),
            ),
            ("ok", true, None, None),
        ] {
            let scan = ReportScan::of(state, scanned, "/reports");
            assert_eq!(scan.pin_note().as_deref(), note, "{state} {scanned}");
            let words = scan.source_words();
            assert_eq!(
                words.as_ref().map(|(state, detail)| (*state, detail.as_str())),
                source,
                "{state} {scanned}"
            );
            assert_eq!(
                words.is_some_and(|(state, _)| source_is_unread(&json!({"state": state}))),
                source.is_some(),
                "{state} {scanned}"
            );
        }
    }
}
