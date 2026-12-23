use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FindingKind {
    ClockAhead,
    ClockMoreThanADayAhead,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub kind: FindingKind,
    pub tool: String,
    pub count: u64,
    pub since: i64,
}

impl Finding {
    #[must_use]
    pub fn words(&self, since: &str) -> String {
        let Self { kind, tool, count, .. } = self;
        let one = *count == 1;
        let records = if one { "usage record" } else { "usage records" };
        match kind {
            FindingKind::ClockAhead => format!(
                "Clock ahead since {since}: {count} {tool} {records} will be counted when {} time comes",
                if one { "its" } else { "their" }
            ),
            FindingKind::ClockMoreThanADayAhead => format!(
                "Clock more than a day ahead since {since}: {count} {tool} {records} {} not counted",
                if one { "was" } else { "were" }
            ),
        }
    }
}

#[must_use]
pub fn machine_warnings(machine: &Value, when: impl Fn(i64) -> String) -> Option<Vec<String>> {
    let Some(found) = machine.get("findings") else {
        return Some(Vec::new());
    };
    let found = Vec::<Finding>::deserialize(found).ok()?;
    Some(
        found
            .iter()
            .map(|finding| finding.words(&when(finding.since)))
            .collect(),
    )
}
