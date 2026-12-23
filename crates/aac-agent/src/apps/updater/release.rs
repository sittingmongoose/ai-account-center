use super::{AppRow, Context, Installed, Status, UpdateFailure};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Change {
    Up,
    Same,
    Down,
    Unknown,
}

fn release_numbers(value: &str) -> Option<Vec<&str>> {
    crate::apps::RELEASE.is_match(value).then(|| {
        value
            .split('.')
            .map(|number| number.trim_start_matches('0'))
            .collect()
    })
}

fn decimal_order(left: &[&str], right: &[&str]) -> std::cmp::Ordering {
    left.iter()
        .zip(right)
        .map(|(left, right)| left.len().cmp(&right.len()).then_with(|| left.cmp(right)))
        .find(|order| order.is_ne())
        .unwrap_or(std::cmp::Ordering::Equal)
}

pub(super) fn change(before: Option<&str>, after: &str) -> Change {
    let Some(before) = before.and_then(release_numbers) else {
        return Change::Unknown;
    };
    let Some(after) = release_numbers(after) else {
        return Change::Unknown;
    };
    match decimal_order(&after, &before) {
        std::cmp::Ordering::Less => Change::Down,
        std::cmp::Ordering::Greater => Change::Up,
        std::cmp::Ordering::Equal => Change::Same,
    }
}

pub(super) fn row(
    install: &Installed,
    status: Status,
    before: Option<&str>,
    after: Option<&str>,
    code: &str,
    attempted: bool,
) -> AppRow {
    let row = AppRow::of(install, status, before, after, code);
    if attempted { row.attempted(0) } else { row }
}

#[derive(Default)]
pub(super) struct Attempt {
    pub(super) started: bool,
    pub(super) observed: Option<String>,
}

pub(super) async fn failed(
    cx: &Context,
    install: &Installed,
    attempt: Attempt,
    error: UpdateFailure,
    reread: impl Future<Output = Option<String>>,
) -> AppRow {
    if let Some(cause) = error.cause {
        cx.record(|record| record.blame(cause, error.reason));
    }
    let before = install.version.as_deref();
    let after = match (attempt.observed, attempt.started) {
        (Some(observed), _) => Some(observed),
        (None, false) => install.version.clone(),
        (None, true) => reread.await,
    };
    let after = after.as_deref();
    let went_down = before
        .zip(after)
        .is_some_and(|(before, after)| change(Some(before), after) == Change::Down);
    row(
        install,
        Status::Failed,
        before,
        after,
        if went_down {
            "version_went_down"
        } else {
            error.code
        },
        attempt.started,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_change_reads_three_numbers_only() {
        for (before, after, expected) in [
            ("2.0.8", "2.0.9", Change::Up),
            ("2.0.9", "2.0.10", Change::Up),
            ("2.9.9", "2.10.0", Change::Up),
            ("2.0.9", "2.0.9", Change::Same),
            ("2.0.9", "2.0.8", Change::Down),
            ("2.10.0", "2.9.9", Change::Down),
            ("18446744073709551616.0.0", "1.0.0", Change::Down),
            ("1.0.0", "18446744073709551616.0.0", Change::Up),
            (
                "18446744073709551616.0.0",
                "18446744073709551617.0.0",
                Change::Up,
            ),
            (
                "2.0.18446744073709551616",
                "2.0.18446744073709551616",
                Change::Same,
            ),
            ("02.0.9", "2.0.9", Change::Same),
        ] {
            assert_eq!(change(Some(before), after), expected, "{before} {after}");
        }
        for (before, after) in [
            (None, "2.0.9"),
            (Some("2.0"), "2.0.9"),
            (Some("2.0.9-beta"), "2.0.9"),
            (Some("2026.12.02-8b70b6c"), "2.0.9"),
            (Some("2.0.9"), "2.0"),
            (Some("2.0.9"), "2.0.10-beta.1"),
        ] {
            assert_eq!(change(before, after), Change::Unknown, "{before:?} {after}");
        }
    }
}
