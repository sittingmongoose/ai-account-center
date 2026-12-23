pub mod answered;
pub mod answers_feed;
pub mod browsers;
pub mod facts;
pub mod graphics;
pub mod machines;
pub mod pin_lists;
pub mod pinned_input;
pub mod simlock;
pub mod sources;
pub mod usage;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadProblem {
    pub item: String,
    pub reason: String,
    pub since: i64,
}

#[must_use]
pub fn next_problem(before: Option<&ReadProblem>, item: &str, reason: &str, now: i64) -> ReadProblem {
    ReadProblem {
        item: item.to_owned(),
        reason: reason.to_owned(),
        since: if before.is_some_and(|held| held.reason == reason) {
            before.map_or(now, |held| held.since)
        } else {
            now
        },
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Collected<T> {
    pub data: Option<T>,
    pub as_of: Option<i64>,
    pub error: Option<CollectedError>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missing: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problems: Option<Vec<ReadProblem>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub waiting: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectedError {
    pub reason: String,
    pub since: i64,
}

impl<T> Collected<T> {
    #[must_use]
    pub fn empty() -> Self {
        Self {
            data: None,
            as_of: None,
            error: None,
            missing: None,
            problems: None,
            waiting: Vec::new(),
        }
    }

    #[must_use]
    pub fn succeeded(data: T, now: i64) -> Self {
        Self {
            data: Some(data),
            as_of: Some(now),
            error: None,
            missing: None,
            problems: None,
            waiting: Vec::new(),
        }
    }

    #[must_use]
    pub fn failed(&self, reason: &str, now: i64, missing: bool) -> Self
    where
        T: Clone,
    {
        Self {
            data: self.data.clone(),
            as_of: self.as_of,
            error: Some(CollectedError {
                reason: reason.to_owned(),
                since: if self.error.as_ref().is_some_and(|held| held.reason == reason) {
                    self.error.as_ref().map_or(now, |held| held.since)
                } else {
                    now
                },
            }),
            missing: Some(missing),
            problems: self.problems.clone(),
            waiting: self.waiting.clone(),
        }
    }

    #[must_use]
    pub fn with_problems(mut self, problems: Vec<ReadProblem>) -> Self {
        self.problems = Some(problems);
        self
    }

    #[must_use]
    pub fn still_waiting_for(mut self, computers: Vec<String>) -> Self {
        self.waiting = computers;
        self
    }
}
