//! The progress reported by the Claude desktop Open service.

use serde_json::Value;
use std::sync::LazyLock;

const WORDS: &str = include_str!("../../../config/words/claude-open.json");
static COPY: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(WORDS).expect("Claude Open words"));

/// One Open job as reported by the dashboard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Operation {
    /// The operation identifier, distinct from the profile identifier.
    pub id: String,
    /// The target platform.
    pub platform: String,
    /// The reported progress or outcome.
    pub state: String,
    /// The number of history records confirmed so far, when known.
    pub confirmed: Option<u64>,
    /// The number of history records to copy, when known.
    pub total: Option<u64>,
    /// The server's outcome sentence, when given.
    pub message: Option<String>,
}

impl Operation {
    /// Read a reported job, allowing missing or malformed optional counts.
    pub fn parse(value: &Value) -> Option<Self> {
        let id = value["id"].as_str().filter(|id| !id.is_empty())?;
        let platform = value["platform"].as_str()?;
        let state = value["state"].as_str()?;
        if !matches!(platform, "mac" | "windows")
            || !matches!(
                state,
                "checking" | "copying" | "opening" | "opened" | "failed" | "blocked_uncertain"
            )
        {
            return None;
        }
        Some(Self {
            id: id.into(),
            platform: platform.into(),
            state: state.into(),
            confirmed: value["confirmedCount"].as_u64(),
            total: value["totalCount"].as_u64(),
            message: value["message"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
        })
    }

    /// Whether this job has completed.
    pub fn terminal(&self) -> bool {
        matches!(
            self.state.as_str(),
            "opened" | "failed" | "blocked_uncertain"
        )
    }

    /// The progress sentence for the given state and its reported facts.
    pub fn text(&self) -> String {
        let word = |group: &str, name: &str| COPY[group][name].as_str().unwrap_or_default();
        match self.state.as_str() {
            "checking" | "opening" | "opened" => {
                let place = word("platforms", &self.platform);
                format!(
                    "{}{}",
                    word("progress", &self.state),
                    COPY["onPlatform"]
                        .as_str()
                        .unwrap_or_default()
                        .replace("{platform}", place)
                )
            }
            "copying" => match self.confirmed.zip(self.total) {
                Some((done, total)) => word("progress", "copying")
                    .replace("{done}", &done.min(total).to_string())
                    .replace("{total}", &total.to_string()),
                None => word("progress", "copyingUnknown").into(),
            },
            "failed" | "blocked_uncertain" => self
                .message
                .clone()
                .unwrap_or_else(|| word("sentences", &self.state).into()),
            "lost" | "timeout" => word("sentences", &self.state).into(),
            _ => String::new(),
        }
    }
}

/// Find the operation reported for this profile.
pub fn operation_of(profiles: &[Value], profile: &str) -> Option<Operation> {
    let row = profiles
        .iter()
        .find(|row| row["id"].as_str() == Some(profile))?;
    Operation::parse(&row["openOperation"])
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn history_counts_are_optional_and_bounded_by_the_reported_total() {
        let mut value = json!({"id":"op_fixture","platform":"windows","state":"copying",
            "confirmedCount":21,"totalCount":18});
        assert_eq!(
            Operation::parse(&value).expect("reported operation").text(),
            "Copying history 18 of 18"
        );
        value["confirmedCount"] = (-1).into();
        assert_eq!(
            Operation::parse(&value).expect("reported operation").text(),
            "Copying history"
        );
        value["platform"] = "unrecognized".into();
        assert!(Operation::parse(&value).is_none());
    }
}
