use aac_status::usage_findings::{Finding, FindingKind};
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use tokio::sync::watch;

pub(crate) type ByComputer = BTreeMap<String, Vec<Finding>>;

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
        first_seen: impl Fn(&Judged) -> i64,
    ) {
        self.change(|found| {
            let mut kept = found.remove(computer).unwrap_or_default();
            for judged in judged {
                let same =
                    |finding: &Finding| finding.kind == judged.kind && finding.tool == judged.tool;
                let since = kept.iter().find(|finding| same(finding)).map(|f| f.since);
                kept.retain(|finding| !same(finding));
                if judged.count > 0 {
                    kept.push(Finding {
                        since: since.unwrap_or_else(|| first_seen(&judged)),
                        kind: judged.kind,
                        tool: judged.tool,
                        count: judged.count,
                    });
                }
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

    fn clock_ahead(tool: &str, count: u64) -> Judged {
        Judged {
            kind: FindingKind::ClockAhead,
            tool: tool.to_owned(),
            count,
        }
    }

    #[test]
    fn a_finding_keeps_its_first_time_and_goes_when_its_own_tool_is_judged_clean() {
        let findings = UsageFindings::default();
        let mut seen = findings.subscribe();
        let first = [clock_ahead("codex", 3), clock_ahead("claude", 1)];
        findings.judge("mac", first.into(), |_| 100);
        findings.judge("nas1", vec![clock_ahead("codex", 2)], |_| 150);
        assert!(seen.has_changed().expect("open"));
        findings.judge("mac", vec![clock_ahead("codex", 5)], |_| 200);
        let held = seen.borrow_and_update().clone();
        let rows = |computer: &str| {
            held[computer]
                .iter()
                .map(|f| (f.tool.as_str(), f.count, f.since))
                .collect::<Vec<_>>()
        };
        assert_eq!(rows("mac"), [("claude", 1, 100), ("codex", 5, 100)]);
        assert_eq!(rows("nas1"), [("codex", 2, 150)]);

        findings.judge("mac", vec![clock_ahead("codex", 5)], |_| 300);
        assert!(!seen.has_changed().expect("open"), "nothing new to show");
        findings.judge("mac", vec![clock_ahead("codex", 0)], |_| 300);
        findings.keep_computers(&HashSet::from(["mac"]));
        let held = seen.borrow_and_update().clone();
        assert_eq!(held.len(), 1);
        assert_eq!(held["mac"].len(), 1);
        assert_eq!(held["mac"][0].tool, "claude");
    }
}
