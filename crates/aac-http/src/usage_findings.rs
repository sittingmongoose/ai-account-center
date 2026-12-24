use aac_status::usage_findings::{Finding, FindingKind, Measure};
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use tokio::sync::watch;

pub(crate) type ByComputer = BTreeMap<String, Vec<Found>>;

const MISSING_RECORDS_SHOWN_FOR_MS: i64 = 24 * 3_600_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Found {
    pub(crate) finding: Finding,
    grew_at: i64,
}

pub(crate) struct Judged {
    pub(crate) kind: FindingKind,
    pub(crate) tool: String,
    pub(crate) count: u64,
}

#[derive(Default)]
pub(crate) struct UsageFindings(watch::Sender<Arc<ByComputer>>);

impl UsageFindings {
    pub(crate) fn subscribe(&self) -> watch::Receiver<Arc<ByComputer>> {
        self.0.subscribe()
    }

    pub(crate) fn keep_computers(&self, computers: &HashSet<&str>) {
        self.change(|found| found.retain(|computer, _| computers.contains(computer.as_str())));
    }

    pub(crate) fn judge(
        &self,
        computer: &str,
        judged: Vec<Judged>,
        now: i64,
        noted_since: impl Fn(&str) -> Option<i64>,
    ) {
        self.change(|found| {
            let mut kept = found.remove(computer).unwrap_or_default();
            kept.retain(|held| match held.finding.kind.measure() {
                Measure::AllThereAreNow => true,
                Measure::NewOnesEachTime => now - held.grew_at < MISSING_RECORDS_SHOWN_FOR_MS,
            });
            for Judged { kind, tool, count } in judged {
                let held = kept
                    .iter()
                    .position(|held| held.finding.kind == kind && held.finding.tool == tool)
                    .map(|index| kept.swap_remove(index));
                let next = match (kind.measure(), held) {
                    (Measure::AllThereAreNow, _) | (Measure::NewOnesEachTime, None)
                        if count == 0 =>
                    {
                        None
                    }
                    (Measure::AllThereAreNow, Some(mut held)) => {
                        held.finding.count = count;
                        Some(held)
                    }
                    (Measure::NewOnesEachTime, Some(mut held)) => {
                        if count > 0 {
                            held.finding.count = held.finding.count.saturating_add(count);
                            held.grew_at = now;
                        }
                        Some(held)
                    }
                    (measure, None) => {
                        let noted = match measure {
                            Measure::AllThereAreNow => noted_since(&tool),
                            Measure::NewOnesEachTime => None,
                        };
                        Some(Found {
                            finding: Finding {
                                kind,
                                tool,
                                count,
                                since: noted.unwrap_or(now),
                            },
                            grew_at: now,
                        })
                    }
                };
                kept.extend(next);
            }
            kept.sort_by(|a, b| {
                (a.finding.kind, &a.finding.tool).cmp(&(b.finding.kind, &b.finding.tool))
            });
            if !kept.is_empty() {
                found.insert(computer.to_owned(), kept);
            }
        });
    }

    fn change(&self, change: impl FnOnce(&mut ByComputer)) {
        self.0.send_if_modified(|held| {
            let mut found = ByComputer::clone(held);
            change(&mut found);
            let changed = found != **held;
            if changed {
                *held = Arc::new(found);
            }
            changed
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn judged(kind: FindingKind, tool: &str, count: u64) -> Judged {
        Judged {
            kind,
            tool: tool.to_owned(),
            count,
        }
    }

    fn clock_ahead(tool: &str, count: u64) -> Judged {
        judged(FindingKind::ClockAhead, tool, count)
    }

    fn rows(held: &ByComputer, computer: &str) -> Vec<(String, u64, i64)> {
        held.get(computer)
            .into_iter()
            .flatten()
            .map(|held| {
                let finding = &held.finding;
                (finding.tool.clone(), finding.count, finding.since)
            })
            .collect()
    }

    fn row(tool: &str, count: u64, since: i64) -> (String, u64, i64) {
        (tool.to_owned(), count, since)
    }

    #[test]
    fn a_finding_keeps_its_first_time_and_goes_when_its_own_tool_is_judged_clean() {
        let findings = UsageFindings::default();
        let mut seen = findings.subscribe();
        let first = [clock_ahead("codex", 3), clock_ahead("claude", 1)];
        findings.judge("mac", first.into(), 100, |_| None);
        findings.judge("nas1", vec![clock_ahead("codex", 2)], 170, |_| Some(150));
        assert!(seen.has_changed().expect("open"));
        findings.judge("mac", vec![clock_ahead("codex", 5)], 200, |_| None);
        let held = seen.borrow_and_update().clone();
        assert_eq!(
            rows(&held, "mac"),
            [row("claude", 1, 100), row("codex", 5, 100)]
        );
        assert_eq!(rows(&held, "nas1"), [row("codex", 2, 150)]);

        findings.judge("mac", vec![clock_ahead("codex", 5)], 300, |_| None);
        assert!(!seen.has_changed().expect("open"), "nothing new to show");
        findings.judge("mac", vec![clock_ahead("codex", 0)], 300, |_| None);
        findings.keep_computers(&HashSet::from(["mac"]));
        let held = seen.borrow_and_update().clone();
        assert_eq!(held.len(), 1);
        assert_eq!(rows(&held, "mac"), [row("claude", 1, 100)]);
    }

    #[test]
    fn missing_records_add_up_since_the_first_and_stay_for_a_day_after_the_last() {
        for kind in [
            FindingKind::ClockMoreThanADayAhead,
            FindingKind::Unusable,
            FindingKind::WithoutUsageInTheirHour,
        ] {
            let findings = UsageFindings::default();
            let judge = |count, now| {
                findings.judge("mac", vec![judged(kind, "codex", count)], now, |_| Some(1));
                rows(&findings.subscribe().borrow(), "mac")
            };
            assert!(judge(0, 50).is_empty());
            assert_eq!(judge(5, 100), [row("codex", 5, 100)]);
            assert_eq!(judge(0, 200), [row("codex", 5, 100)]);
            assert_eq!(judge(1, 300), [row("codex", 6, 100)]);
            let last_shown = 300 + MISSING_RECORDS_SHOWN_FOR_MS - 1;
            assert_eq!(judge(0, last_shown), [row("codex", 6, 100)]);
            assert!(judge(0, last_shown + 1).is_empty());
            assert_eq!(
                judge(2, last_shown + 2),
                [row("codex", 2, last_shown + 2)],
                "a new one starts a new time"
            );
        }
    }
}
