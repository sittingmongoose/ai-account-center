use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageInput {
    pub accounts: Vec<Json>,
    pub sampled_at: i64,
    pub stale_after_seconds: i64,
}

impl UsageInput {
    #[must_use]
    pub fn parse(value: &Json) -> Option<Self> {
        let input: Self = serde_json::from_value(value.clone()).ok()?;
        (input.sampled_at >= 0 && input.stale_after_seconds >= 0).then_some(input)
    }

    #[must_use]
    pub fn account_order(&self) -> Vec<String> {
        self.accounts
            .iter()
            .filter_map(|account| account.get("id").and_then(Json::as_str))
            .map(str::to_owned)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_sample_is_the_three_members_and_its_order() {
        let input = UsageInput::parse(&json!({
            "accounts": [{"id": "claude-max"}, {"id": "codex-pro"}],
            "sampledAt": 1_790_000_000_000_i64,
            "staleAfterSeconds": 180
        }))
        .unwrap();
        assert_eq!(input.account_order(), ["claude-max", "codex-pro"]);
        assert!(UsageInput::parse(&json!({"accounts": "no"})).is_none());
        assert!(UsageInput::parse(&json!({"accounts": [], "sampledAt": -1, "staleAfterSeconds": 1})).is_none());
    }
}
