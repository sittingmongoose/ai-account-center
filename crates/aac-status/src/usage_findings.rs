use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FindingKind {
    ClockAhead,
    ClockMoreThanADayAhead,
    Unusable,
    WithoutUsageInTheirHour,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Measure {
    AllThereAreNow,
    MostInOnePass,
}

impl FindingKind {
    #[must_use]
    pub fn measure(self) -> Measure {
        match self {
            Self::ClockAhead => Measure::AllThereAreNow,
            Self::ClockMoreThanADayAhead | Self::Unusable | Self::WithoutUsageInTheirHour => Measure::MostInOnePass,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub kind: FindingKind,
    pub tool: String,
    pub count: u64,
    pub since: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown_until: Option<i64>,
}

impl Finding {
    #[must_use]
    pub fn is_shown(&self, now: i64) -> bool {
        self.shown_until.is_none_or(|end| now < end)
    }

    #[must_use]
    pub fn words(&self, since: &str) -> String {
        let Self { kind, tool, count, .. } = self;
        let one = *count == 1;
        let records = if one { "usage record" } else { "usage records" };
        match kind {
            FindingKind::ClockAhead => format!(
                "Clock ahead since {since}: {count} {tool} {records} {} until {} time has come and this computer answers",
                if one { "waits" } else { "wait" },
                if one { "its" } else { "their" }
            ),
            FindingKind::ClockMoreThanADayAhead => format!(
                "Clock more than a day ahead since {since}: at least {count} single {tool} {records} {} missing; {} still {}",
                if one { "is" } else { "are" },
                if one { "its hour's total" } else { "their hours' totals" },
                if one { "counts" } else { "count" }
            ),
            FindingKind::Unusable => format!(
                "Since {since}: at least {count} single {tool} {records} {} missing, written without a usable time, id, count or cost",
                if one { "is" } else { "are" }
            ),
            FindingKind::WithoutUsageInTheirHour => format!(
                "Since {since}: at least {count} single {tool} {records} {} missing, because {} no usage",
                if one { "is" } else { "are" },
                if one { "its hour has" } else { "their hours have" }
            ),
        }
    }
}

#[must_use]
pub fn machine_warnings(machine: &Value, now: i64, when: impl Fn(i64) -> String) -> Option<Vec<String>> {
    let Some(found) = machine.get("findings") else {
        return Some(Vec::new());
    };
    let found = Vec::<Finding>::deserialize(found).ok()?;
    Some(
        found
            .iter()
            .filter(|finding| finding.is_shown(now))
            .map(|finding| finding.words(&when(finding.since)))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_warning_only_says_what_stays_true_when_its_computer_falls_silent() {
        let words = |kind, count| {
            let tool = "Codex".to_owned();
            Finding {
                kind,
                tool,
                count,
                since: 0,
                shown_until: None,
            }
            .words("9:00 AM")
        };
        assert_eq!(
            words(FindingKind::ClockAhead, 1),
            "Clock ahead since 9:00 AM: 1 Codex usage record waits until its time has come and this computer answers"
        );
        assert_eq!(
            words(FindingKind::ClockAhead, 3),
            "Clock ahead since 9:00 AM: 3 Codex usage records wait until their time has come and this computer answers"
        );
        assert_eq!(
            words(FindingKind::ClockMoreThanADayAhead, 1),
            "Clock more than a day ahead since 9:00 AM: at least 1 single Codex usage record is missing; its hour's total still counts"
        );
        assert_eq!(
            words(FindingKind::ClockMoreThanADayAhead, 6),
            "Clock more than a day ahead since 9:00 AM: at least 6 single Codex usage records are missing; their hours' totals still count"
        );
        assert_eq!(
            words(FindingKind::Unusable, 2),
            "Since 9:00 AM: at least 2 single Codex usage records are missing, written without a usable time, id, count or cost"
        );
        assert_eq!(
            words(FindingKind::WithoutUsageInTheirHour, 1),
            "Since 9:00 AM: at least 1 single Codex usage record is missing, because its hour has no usage"
        );
    }
}
