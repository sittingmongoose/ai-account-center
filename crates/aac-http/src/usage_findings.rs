use aac_status::usage_findings::{Finding, FindingKind, Measure};
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use tokio::sync::watch;

pub(crate) type ByComputer = BTreeMap<String, Vec<Finding>>;

const MISSING_RECORDS_SHOWN_FOR_MS: i64 = 24 * 3_600_000;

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
            kept.retain(|held| held.is_shown(now));
            for Judged { kind, tool, count } in judged {
                let held = kept
                    .iter()
                    .position(|held| held.kind == kind && held.tool == tool)
                    .map(|index| kept.swap_remove(index));
                kept.extend(match (kind.measure(), count) {
                    (Measure::AllThereAreNow, 0) => None,
                    (Measure::MostInOnePass, 0) => held,
                    (Measure::AllThereAreNow, _) => Some(Finding {
                        kind,
                        count,
                        since: held
                            .map(|held| held.since)
                            .or_else(|| noted_since(&tool))
                            .unwrap_or(now),
                        shown_until: None,
                        tool,
                    }),
                    (Measure::MostInOnePass, _) => Some(Finding {
                        kind,
                        count: held.as_ref().map_or(count, |held| held.count.max(count)),
                        since: held.map_or(now, |held| held.since),
                        shown_until: Some(now + MISSING_RECORDS_SHOWN_FOR_MS),
                        tool,
                    }),
                });
            }
            kept.sort_by(|a, b| (a.kind, &a.tool).cmp(&(b.kind, &b.tool)));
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
            .map(|held| (held.tool.clone(), held.count, held.since))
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

    const REFUSED: [FindingKind; 3] = [
        FindingKind::ClockMoreThanADayAhead,
        FindingKind::Unusable,
        FindingKind::WithoutUsageInTheirHour,
    ];

    #[test]
    fn the_most_records_one_pass_refused_stay_for_a_day_after_the_last() {
        for kind in REFUSED {
            let findings = UsageFindings::default();
            let judge = |count, now| {
                findings.judge("mac", vec![judged(kind, "codex", count)], now, |_| Some(1));
                rows(&findings.subscribe().borrow(), "mac")
            };
            assert!(judge(0, 50).is_empty());
            for pass in 0..10 {
                assert_eq!(judge(1, 100 + pass), [row("codex", 1, 100)], "{kind:?}");
            }
            assert_eq!(judge(3, 200), [row("codex", 3, 100)]);
            assert_eq!(judge(1, 300), [row("codex", 3, 100)]);
            let last_shown = 300 + MISSING_RECORDS_SHOWN_FOR_MS - 1;
            assert_eq!(judge(0, last_shown), [row("codex", 3, 100)]);
            assert!(judge(0, last_shown + 1).is_empty());
            assert_eq!(
                judge(2, last_shown + 2),
                [row("codex", 2, last_shown + 2)],
                "a new one starts a new time"
            );
        }
    }

    #[test]
    fn missing_records_leave_status_after_their_day_though_their_computer_is_off() {
        for kind in REFUSED {
            let findings = UsageFindings::default();
            let judged = vec![judged(kind, "codex", 2), clock_ahead("codex", 1)];
            findings.judge("mac", judged, 100, |_| None);
            let machine = serde_json::json!({"findings": findings.subscribe().borrow()["mac"]});
            let shown_at = |now| {
                aac_status::usage_findings::machine_warnings(&machine, now, |_| String::new())
                    .expect("findings Status can read")
                    .len()
            };
            let end = 100 + MISSING_RECORDS_SHOWN_FOR_MS;
            assert_eq!(
                (shown_at(end - 1), shown_at(end)),
                (2, 1),
                "{kind:?}: only the waiting one stays"
            );
        }
    }
}
