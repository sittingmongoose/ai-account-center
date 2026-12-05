use super::{
    AppRow, Context, Shared, Stage, Status, attempt, common::Native, shared::execution_lock,
    updater,
};
use crate::apps::{Host, Platform};
use serde_json::{Map, Value};
use std::{
    path::Path,
    sync::{Arc, LazyLock},
    time::Duration,
};
use tokio::{sync::mpsc::UnboundedSender, time::Instant};

pub(crate) type Phases = UnboundedSender<(&'static str, &'static str)>;
pub(crate) type Cancelled = Arc<dyn Fn() -> bool + Send + Sync>;

const GRACE: Duration = Duration::from_secs(2);

pub(crate) struct Job<'a> {
    pub host: Arc<Host>,
    pub state: &'a Path,
    pub platform: Platform,
    pub shared: Arc<Shared>,
    pub deadline: Instant,
    pub t3_row: Option<Value>,
    pub cancelled: Cancelled,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Outcome {
    Row(Value),
    TimedOut,
}

fn row(app: &str, platform: Platform, status: Status, code: &str) -> Outcome {
    Outcome::Row(sanitize(
        AppRow::new(app, platform, status).code(code).to_value(),
    ))
}

impl Job<'_> {
    fn context(
        self,
        stage: &Stage,
        phases: impl Fn(&'static str) + Send + Sync + 'static,
    ) -> Context {
        let cancelled = self.cancelled;
        Context::new(
            self.platform,
            self.host,
            Arc::new(Native),
            self.shared,
            self.deadline,
            stage.path().to_path_buf(),
            self.state.to_path_buf(),
            self.t3_row,
            move || cancelled(),
            phases,
        )
    }
}

pub(crate) async fn run_app(app: &'static str, job: Job<'_>, phases: Phases) -> Outcome {
    let platform = job.platform;
    super::t3::session_signals().await;
    let Some(updater) = updater(app) else {
        return row(app, platform, Status::Failed, "update_failed");
    };
    let _lock = match execution_lock(job.state, &format!("agent-worker-{app}.lock")) {
        Ok(lock) => lock,
        Err(failure) => return row(app, platform, Status::Failed, failure.code),
    };
    let stage = match Stage::open(job.state, app) {
        Ok(stage) => stage,
        Err(failure) => return row(app, platform, Status::Failed, failure.code),
    };
    let hard = job.deadline + GRACE;
    let cancelled = job.cancelled.clone();
    let cx = job.context(&stage, move |phase| {
        if matches!(phase, "checking" | "updating" | "downloading") {
            let _ = phases.send((app, phase));
        }
    });
    let running = attempt(updater, &cx);
    tokio::pin!(running);
    let mut tick = tokio::time::interval(Duration::from_millis(150));
    loop {
        tokio::select! {
            biased;
            answer = &mut running => return Outcome::Row(sanitize(answer.to_value())),
            () = tokio::time::sleep_until(hard) => return Outcome::TimedOut,
            _ = tick.tick() => {
                if cancelled() {
                    return row(app, platform, Status::Skipped, "skipped_cancelled");
                }
            }
        }
    }
}

pub(crate) async fn follow_up(job: Job<'_>, expected: Option<&str>) -> Outcome {
    let app = "antigravity-acp";
    let platform = job.platform;
    super::t3::session_signals().await;
    let _lock = match execution_lock(job.state, &format!("agent-worker-{app}.lock")) {
        Ok(lock) => lock,
        Err(failure) => return row(app, platform, Status::Failed, failure.code),
    };
    let stage = match Stage::open(job.state, app) {
        Ok(stage) => stage,
        Err(failure) => return row(app, platform, Status::Failed, failure.code),
    };
    let hard = job.deadline + GRACE;
    let cx = job.context(&stage, |_| {});
    tokio::select! {
        answer = acp_follow_up(&cx, expected) => Outcome::Row(sanitize(answer.to_value())),
        () = tokio::time::sleep_until(hard) => Outcome::TimedOut,
    }
}

async fn acp_follow_up(cx: &Context, expected: Option<&str>) -> AppRow {
    super::antigravity::follow_up(cx, expected).await
}

const OUTPUT_APPS: [&str; 1] = ["grok-build"];
const OUTPUT_CHARS: usize = 300;

fn safe_output(value: &Value) -> bool {
    value.as_str().is_some_and(|text| {
        !text.is_empty()
            && text.chars().count() <= OUTPUT_CHARS
            && !text.chars().any(char::is_control)
            && scrub(text) == text
            && aac_core::scrub(text).as_str() == text
    })
}

pub(crate) fn sanitize(mut row: Value) -> Value {
    let keeps_output = row["appId"]
        .as_str()
        .is_some_and(|app| OUTPUT_APPS.contains(&app));
    if let Some(fields) = row.as_object_mut() {
        fields.retain(|key, _| {
            matches!(
                key.as_str(),
                "appId"
                    | "platform"
                    | "status"
                    | "previousVersion"
                    | "version"
                    | "manager"
                    | "messageCode"
                    | "updateAttempted"
                    | "restartedProcesses"
                    | "forcedStops"
                    | "heldVersion"
                    | "restartTargets"
                    | "parts"
                    | "strays"
                    | "quotaReset"
                    | "diagnostics"
            )
        });
    }
    if let Some(diagnostics) = row.get_mut("diagnostics").and_then(Value::as_object_mut) {
        diagnostics.retain(|key, value| {
            matches!(
                key.as_str(),
                "cause" | "tool" | "reason" | "exitCode" | "phases" | "notes" | "owner"
            ) || key == "output" && keeps_output && safe_output(value)
        });
        scrub_strings(diagnostics);
    }
    row
}

fn scrub_strings(fields: &mut Map<String, Value>) {
    for value in fields.values_mut() {
        scrub_value(value);
    }
}

fn scrub_value(value: &mut Value) {
    match value {
        Value::String(text) => *text = scrub(text),
        Value::Array(items) => items.iter_mut().for_each(scrub_value),
        Value::Object(fields) => scrub_strings(fields),
        _ => {}
    }
}

static SECRETS: LazyLock<Vec<(regex::Regex, &'static str)>> = LazyLock::new(|| {
    let word = r"(?:token|secret|password|passwd|passphrase|pwd|apikey|api[_-]key|authorization|credential|session[_-]?id|bearer|access[_-]?key|private[_-]?key|client[_-]?secret|cookie)";
    [
        (
            r"(?im)((?:set-)?cookie|(?:proxy-)?authorization|x-api-key|x-auth-token|private-token)[ \t]*:.{0,600}$".to_owned(),
            "${1}: <redacted>",
        ),
        (r"(?im)^.{0,600}PRIVATE KEY.{0,600}$".to_owned(), "<redacted>"),
        (
            r"(?i)(bearer|basic)[ \t]+[A-Za-z0-9._~+/=-]{1,600}".to_owned(),
            "${1} <redacted>",
        ),
        (
            format!(
                r#"(?im)(["']?[a-z0-9_.-]{{0,40}}{word}[a-z0-9_.-]{{0,40}}["']?[ \t]*[:=][ \t]*)[^ \t\r\n].{{0,600}}$"#
            ),
            "${1}<redacted>",
        ),
        (
            r"eyJ[A-Za-z0-9_-]{8,600}\.[A-Za-z0-9_-]{8,600}(?:\.[A-Za-z0-9_-]{1,600})?".to_owned(),
            "<redacted>",
        ),
        (
            r"(?i)(?:npm_|ghp_|gho_|ghs_|ghu_|github_pat_|sk-|xox[abpr]-|aiza)[A-Za-z0-9_-]{8,600}"
                .to_owned(),
            "<redacted>",
        ),
        (r"(?:AKIA|ASIA)[0-9A-Z]{16}".to_owned(), "<redacted>"),
        (
            r"(?i)([a-z][a-z0-9+.-]{1,20})://[^/ \t\r\n@:]{1,200}(?::[^/ \t\r\n@]{1,200})?@".to_owned(),
            "${1}://",
        ),
        (
            r#"(?i)((?:https?|wss?)://[^ \t\r\n?#"']{1,600})[?#][^ \t\r\n"']{0,600}"#.to_owned(),
            "${1}",
        ),
        (
            r"[A-Za-z0-9_.+-]{1,64}@[A-Za-z0-9-]{1,63}(?:\.[A-Za-z0-9-]{1,63}){0,8}\.[A-Za-z]{2,24}"
                .to_owned(),
            "<email>",
        ),
        (r"[0-9a-fA-F]{32,600}".to_owned(), "<redacted>"),
        (r"[A-Za-z0-9+_=-]{40,600}".to_owned(), "<redacted>"),
    ]
    .into_iter()
    .map(|(pattern, replacement)| {
        (
            regex::Regex::new(&pattern).expect("scrub pattern"),
            replacement,
        )
    })
    .collect()
});

pub(crate) fn names_a_secret(text: &str) -> bool {
    SECRETS.iter().any(|(pattern, _)| pattern.is_match(text))
}

pub(crate) fn scrub(text: &str) -> String {
    let mut text: String = text.chars().take(1200).collect();
    for (pattern, replacement) in SECRETS.iter() {
        if pattern.is_match(&text) {
            text = pattern.replace_all(&text, *replacement).into_owned();
        }
    }
    text
}

#[cfg(test)]
#[path = "runner_tests.rs"]
mod tests;
