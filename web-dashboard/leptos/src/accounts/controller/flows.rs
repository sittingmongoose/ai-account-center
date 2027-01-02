use super::super::checks;
use super::super::refusals::Ctx;
use super::super::routes;
use super::{
    Controller, Effect, ErrAnswer, JOB_POLL_MS, KEY_PROVIDERS, Pending, TERMINAL_POLL_MS,
    TERMINAL_WATCH_MS, job_finished, join_words, provider_word, terminal_command, text,
};
use serde_json::{Value, json};

pub(super) fn recheck_words(account: &Value, there: &str) -> String {
    if account.is_null() {
        return format!("No reading. Sign in{there}, then re-check.");
    }
    let (word, step) = crate::words::account_word(text(account, "status"), text(account, "badge"));
    let sentence = text(account, "message");
    if !sentence.is_empty() {
        return format!("{word}. {sentence}");
    }
    if step == aac_api::words::NextStep::ReplaceKey {
        return word.to_string();
    }
    format!("{word}. Sign in{there}, then re-check.")
}

fn key_shape(key: &str) -> bool {
    key.len() == 64
        && key
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

impl Controller {
    pub(super) fn flow(&self, provider: &str) -> Option<&Value> {
        self.state.flows.get(provider)
    }

    pub(super) fn flow_serial(&self, provider: &str) -> i64 {
        self.flow(provider)
            .and_then(|flow| flow.get("serial"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0) as i64
    }

    pub(super) fn set_flow(&mut self, provider: &str, flow: Value) -> Vec<Effect> {
        self.serial += 1;
        let mut object = flow.as_object().cloned().unwrap_or_default();
        object.insert("serial".into(), json!(self.serial));
        object.insert("provider".into(), Value::String(provider.to_string()));
        self.state
            .flows
            .insert(provider.to_string(), Value::Object(object));
        vec![Effect::Changed]
    }

    pub(super) fn put_flow(&mut self, provider: &str, serial: i64, patch: Value) -> Vec<Effect> {
        if self.flow_serial(provider) != serial {
            return Vec::new();
        }
        let Some(current) = self
            .state
            .flows
            .get_mut(provider)
            .and_then(Value::as_object_mut)
        else {
            return Vec::new();
        };
        for (key, value) in patch.as_object().cloned().unwrap_or_default() {
            current.insert(key, value);
        }
        vec![Effect::Changed]
    }

    fn stop_polling(&self, provider: &str) -> Effect {
        Effect::Cancel {
            provider: provider.to_string(),
        }
    }

    pub(super) fn close_flow(&mut self, provider: &str) -> Vec<Effect> {
        let job = self
            .flow(provider)
            .and_then(|flow| flow.get("job"))
            .map(|job| text(job, "id").to_string())
            .unwrap_or_default();
        self.secrets.remove(provider);
        if !job.is_empty() {
            self.dismissed.insert(job.clone());
            self.dismissed.insert(format!("job:{job}"));
        }
        self.state.flows.remove(provider);
        vec![self.stop_polling(provider), Effect::Changed]
    }

    pub(super) fn resume_jobs(&mut self) -> Vec<Effect> {
        let jobs: Vec<Value> = self
            .state
            .registry
            .get("jobs")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut fx = Vec::new();
        for job in jobs {
            fx.extend(self.resume_job(&job, false));
        }
        fx
    }

    fn resume_job(&mut self, job: &Value, replace: bool) -> Vec<Effect> {
        let provider = text(job, "provider").to_string();
        let id = text(job, "id").to_string();
        if !super::is_provider(&provider) || id.is_empty() || job_finished(job) {
            return Vec::new();
        }
        if self
            .flow(&provider)
            .and_then(|flow| flow.get("job"))
            .map(|job| text(job, "id") == id)
            .unwrap_or(false)
        {
            return Vec::new();
        }
        if !replace && (self.flow(&provider).is_some() || self.dismissed.contains(&id)) {
            return Vec::new();
        }
        let again = text(job, "mode") == "signin-again";
        let account = text(job, "accountId").to_string();
        self.serial += 1;
        let serial = self.serial;
        let flow = json!({
            "serial": serial,
            "provider": provider,
            "type": if again { "job-again" } else { "job-add" },
            "accountId": if account.is_empty() { Value::Null } else { Value::String(account.clone()) },
            "name": text(job, "profileName"),
            "email": if again && !account.is_empty() { self.name_of(&account) } else { String::new() },
        });
        self.start_job(&provider, flow, job.clone())
    }

    fn start_job(&mut self, provider: &str, flow: Value, job: Value) -> Vec<Effect> {
        let mut object = flow.as_object().cloned().unwrap_or_default();
        if matches!(provider, "codex" | "antigravity")
            && text(&flow, "type") == "job-again"
            && let Some(account) = self.account_of(text(&flow, "accountId"))
        {
            object.insert("computer".into(), json!(text(&account, "hostLabel")));
        }
        object.insert("step".into(), Value::String("job".into()));
        object.insert("job".into(), job.clone());
        object.insert("busy".into(), Value::Bool(false));
        object.insert("error".into(), Value::Null);
        self.state
            .flows
            .insert(provider.to_string(), Value::Object(object));
        let mut fx = vec![self.stop_polling(provider), Effect::Changed];
        if !job_finished(&job) {
            fx.push(Effect::Schedule {
                provider: provider.to_string(),
                ms: JOB_POLL_MS,
            });
        } else if text(&job, "state") == "succeeded" {
            fx.push(Effect::Reload);
        }
        fx
    }

    pub(super) fn poll_job(&mut self, provider: &str) -> Vec<Effect> {
        let Some(flow) = self.flow(provider).cloned() else {
            return Vec::new();
        };
        let Some(job) = flow.get("job").filter(|job| job.is_object()).cloned() else {
            return Vec::new();
        };
        let id = text(&job, "id").to_string();
        if id.is_empty() {
            return Vec::new();
        }
        let serial = flow.get("serial").and_then(Value::as_f64).unwrap_or(0.0) as i64;
        vec![self.call(
            routes::job(&id),
            Pending::Job {
                provider: provider.to_string(),
                job,
                serial,
            },
        )]
    }

    pub(super) fn on_job(
        &mut self,
        provider: String,
        at_call: Value,
        serial: i64,
        result: Result<(u16, Value), ErrAnswer>,
    ) -> Vec<Effect> {
        let same_flow = self.flow_serial(&provider) == serial;
        let same_job = self
            .flow(&provider)
            .and_then(|flow| flow.get("job"))
            .map(|job| text(job, "id") == text(&at_call, "id"))
            .unwrap_or(false);
        if !same_flow && !same_job {
            return Vec::new();
        }
        let mut fx = Vec::new();
        match result {
            Ok((_, payload)) => {
                let job = if payload.is_object() {
                    payload
                } else {
                    at_call.clone()
                };
                if let Some(flow) = self
                    .state
                    .flows
                    .get_mut(&provider)
                    .and_then(Value::as_object_mut)
                {
                    flow.insert("job".into(), job.clone());
                }
                fx.push(Effect::Changed);
                if job_finished(&job) {
                    if text(&job, "state") == "succeeded" {
                        let again = self
                            .flow(&provider)
                            .map(|flow| text(flow, "type") == "job-again")
                            .unwrap_or(false);
                        let named = text(&job, "profileName");
                        let title = if again {
                            format!("{}: signed in again", provider_word(&provider))
                        } else if !named.is_empty() {
                            format!("{named} added")
                        } else {
                            format!("{} added", provider_word(&provider))
                        };
                        let email = job
                            .get("result")
                            .map(|result| text(result, "email").to_string())
                            .unwrap_or_default();
                        let body = if email.is_empty() {
                            "Its first reading arrives with the next refresh.".to_string()
                        } else {
                            format!("Signed in as {email}.")
                        };
                        fx.push(self.ok(title, body));
                        fx.extend(self.reload());
                    }
                    return fx;
                }
            }
            Err(error) => {
                if error.status == 404 {
                    let job = self
                        .flow(&provider)
                        .and_then(|flow| flow.get("job"))
                        .cloned()
                        .unwrap_or_else(|| json!({}));
                    let mut failed = job.as_object().cloned().unwrap_or_default();
                    failed.insert("state".into(), Value::String("failed".into()));
                    failed.insert("error".into(), json!({ "code": "server_restarted" }));
                    if let Some(flow) = self
                        .state
                        .flows
                        .get_mut(&provider)
                        .and_then(Value::as_object_mut)
                    {
                        flow.insert("job".into(), Value::Object(failed));
                    }
                    fx.push(Effect::Changed);
                    return fx;
                }
            }
        }
        if self
            .flow(&provider)
            .and_then(|flow| flow.get("job"))
            .map(|job| text(job, "id") == text(&at_call, "id"))
            .unwrap_or(false)
        {
            fx.push(Effect::Schedule {
                provider,
                ms: JOB_POLL_MS,
            });
        }
        fx
    }

    pub(super) fn begin(&mut self, provider: &str) -> Vec<Effect> {
        if provider == "claude" {
            let taken = self.taken_claude();
            let taken: Vec<&str> = taken.iter().map(String::as_str).collect();
            let name = checks::suggest_name("claude", &taken);
            return self.set_flow(
                "claude",
                json!({ "type": "claude-add", "step": "name", "name": name }),
            );
        }
        if KEY_PROVIDERS.contains(&provider) {
            return self.add_key(provider);
        }
        if provider == "codex" && self.is_codex_step3() {
            let mut fx = self.set_flow(
                "codex",
                json!({ "type": "codex-pin", "step": "loading", "busy": true }),
            );
            let serial = self.flow_serial("codex");
            fx.push(self.call(
                routes::codex_candidates(),
                Pending::CodexCandidates { serial },
            ));
            return fx;
        }
        if ["codex", "muse", "antigravity"].contains(&provider) {
            let taken = self.taken_profiles(provider);
            let taken: Vec<&str> = taken.iter().map(String::as_str).collect();
            let name = checks::suggest_name(provider, &taken);
            return self.set_flow(
                provider,
                json!({ "type": "job-add", "step": "name", "name": name }),
            );
        }
        Vec::new()
    }

    pub(super) fn add_key(&mut self, provider: &str) -> Vec<Effect> {
        let second = self.accounts_of(provider).iter().any(|account| {
            let message = text(account, "message").to_lowercase();
            !message.contains("console") && !text(account, "id").starts_with("plan-")
        });
        self.set_flow(
            provider,
            json!({ "type": "key-add", "step": "key", "second": second }),
        )
    }

    pub(super) fn sign_in_again(&mut self, id: &str, base: Option<Value>) -> Vec<Effect> {
        let base = base.unwrap_or_else(
            || json!({ "type": "job-again", "accountId": id, "email": self.name_of(id) }),
        );
        self.state.busy_act = format!("signin-again:{id}");
        vec![
            Effect::Changed,
            self.call(
                routes::sign_in_again(id),
                Pending::SigninAgain {
                    id: id.to_string(),
                    base,
                },
            ),
        ]
    }

    pub(super) fn sign_in_there(&mut self, value: &str) -> Vec<Effect> {
        let (id, key) = value.split_once('\n').unwrap_or((value, ""));
        if !key_shape(key) {
            return Vec::new();
        }
        let kind = self.other_home_kind(id);
        let base = json!({
            "type": "job-again",
            "accountId": id,
            "email": self.name_of(id),
            "home": kind,
        });
        self.state.busy_act = format!("signin-there:{id}");
        vec![
            Effect::Changed,
            self.call(
                routes::sign_in_there(id, key),
                Pending::SigninAgain {
                    id: id.to_string(),
                    base,
                },
            ),
        ]
    }

    pub(super) fn on_signin_again(
        &mut self,
        id: String,
        base: Value,
        result: Result<(u16, Value), ErrAnswer>,
    ) -> Vec<Effect> {
        let provider = self.provider_of(&id);
        let mut fx = Vec::new();
        match result {
            Ok((_, answer)) => {
                let mut followed = self.follow_answer(&provider, &answer, &base);
                if followed.is_empty() {
                    followed.push(
                        self.info(provider_word(&provider), "Nothing to do for this account."),
                    );
                }
                fx.extend(followed);
            }
            Err(error) => {
                if let Some(fx_terminal) = self.open_antigravity_terminal(&id, &error) {
                    fx.extend(fx_terminal);
                } else if let Some(adopt) = self.adopt_running(&provider, &error) {
                    fx.extend(adopt);
                } else {
                    let (toast, _) = self.fail(
                        &error,
                        Ctx {
                            provider: &provider,
                            what: "signin-again",
                            ..Default::default()
                        },
                        "err",
                    );
                    fx.push(toast);
                }
            }
        }
        self.state.busy_act.clear();
        fx.push(Effect::Changed);
        fx
    }

    fn adopt_running(&mut self, provider: &str, error: &ErrAnswer) -> Option<Vec<Effect>> {
        let job_id = text(&error.payload, "jobId").to_string();
        if error.code() != "job_running" || job_id.is_empty() {
            return None;
        }
        Some(vec![self.call(
            routes::job(&job_id),
            Pending::Adopt {
                provider: provider.to_string(),
            },
        )])
    }

    pub(super) fn on_adopt(
        &mut self,
        provider: String,
        result: Result<(u16, Value), ErrAnswer>,
    ) -> Vec<Effect> {
        let Ok((_, payload)) = result else {
            return Vec::new();
        };
        if text(&payload, "provider") != provider {
            return Vec::new();
        }
        let mut fx = self.resume_job(&payload, true);
        if fx.is_empty() {
            return Vec::new();
        }
        fx.push(self.info(
            "A sign-in was already running".into(),
            format!(
                "It is shown under {}. Finish it or cancel it before starting another.",
                provider_word(&provider)
            ),
        ));
        fx
    }

    fn follow_answer(&mut self, provider: &str, answer: &Value, base: &Value) -> Vec<Effect> {
        if let Some(job) = answer.get("job").filter(|job| job.is_object()) {
            return self.start_job(provider, base.clone(), job.clone());
        }
        if let Some(guide) = answer.get("guide").filter(|guide| guide.is_object()) {
            let mut flow = json!({
                "type": "guide",
                "accountId": base.get("accountId").cloned().unwrap_or(Value::Null),
                "guide": guide,
            });
            if let Some(object) = flow.as_object_mut() {
                object.insert("serial".into(), json!(self.serial + 1));
            }
            return self.set_flow(provider, flow);
        }
        Vec::new()
    }

    fn follow_created_job(&mut self, provider: &str, answer: &Value, base: &Value) -> Vec<Effect> {
        let serial = base.get("serial").and_then(Value::as_f64).unwrap_or(0.0) as i64;
        if !self.cancelled.remove(&serial) {
            return self.follow_answer(provider, answer, base);
        }
        let job = answer.get("job").cloned().unwrap_or(Value::Null);
        let id = text(&job, "id").to_string();
        if id.is_empty() {
            return Vec::new();
        }
        vec![self.call(
            routes::cancel_job(&id),
            Pending::CancelJob {
                provider: provider.to_string(),
                job: job.clone(),
                close: false,
            },
        )]
    }

    fn open_antigravity_terminal(&mut self, id: &str, error: &ErrAnswer) -> Option<Vec<Effect>> {
        if self.provider_of(id) != "antigravity" || error.code() != "preflight_failed" {
            return None;
        }
        let command = terminal_command(&error.payload);
        if command.is_empty() {
            return None;
        }
        let email = self.name_of(id);
        let mut fx = self.set_flow(
            "antigravity",
            json!({
                "type": "terminal",
                "step": "run",
                "accountId": id,
                "email": email,
                "command": command,
                "terminalExpired": false,
            }),
        );
        let serial = self.flow_serial("antigravity");
        let (toast, _) = self.fail(
            error,
            Ctx {
                provider: "antigravity",
                what: "signin-again",
                ..Default::default()
            },
            "err",
        );
        fx.push(toast);
        fx.extend(self.watch_terminal("antigravity", serial));
        Some(fx)
    }

    fn watch_terminal(&mut self, provider: &str, serial: i64) -> Vec<Effect> {
        vec![self.call(
            routes::agy_profiles(),
            Pending::Agy {
                provider: provider.to_string(),
                serial,
                started: self.clock.now,
                baseline: true,
            },
        )]
    }

    pub(super) fn on_agy(
        &mut self,
        provider: String,
        serial: i64,
        started: f64,
        baseline: bool,
        result: Result<(u16, Value), ErrAnswer>,
    ) -> Vec<Effect> {
        let still = self.flow_serial(&provider) == serial
            && self
                .flow(&provider)
                .map(|flow| text(flow, "type") == "terminal")
                .unwrap_or(false);
        let mut fx = Vec::new();
        if baseline {
            if let Ok((_, payload)) = result {
                if !still {
                    return fx;
                }
                let verified = terminal_verified_at(&payload, &self.account_id_of(&provider));
                if let Some(flow) = self
                    .state
                    .flows
                    .get_mut(&provider)
                    .and_then(Value::as_object_mut)
                {
                    flow.insert(
                        "terminalBaseline".into(),
                        verified.map(Value::String).unwrap_or(Value::Null),
                    );
                }
                fx.push(Effect::Changed);
            }
            if still {
                fx.push(Effect::Schedule {
                    provider,
                    ms: TERMINAL_POLL_MS,
                });
            }
            return fx;
        }
        if self.clock.now - started >= TERMINAL_WATCH_MS {
            if let Some(flow) = self
                .state
                .flows
                .get_mut(&provider)
                .and_then(Value::as_object_mut)
            {
                flow.insert("terminalExpired".into(), Value::Bool(true));
            }
            fx.push(Effect::Changed);
            return fx;
        }
        if let Ok((_, payload)) = result {
            if !still {
                return fx;
            }
            let verified = terminal_verified_at(&payload, &self.account_id_of(&provider));
            let baseline = self
                .flow(&provider)
                .and_then(|flow| flow.get("terminalBaseline"))
                .cloned();
            if baseline.is_none() {
                if let Some(flow) = self
                    .state
                    .flows
                    .get_mut(&provider)
                    .and_then(Value::as_object_mut)
                {
                    flow.insert(
                        "terminalBaseline".into(),
                        verified.clone().map(Value::String).unwrap_or(Value::Null),
                    );
                }
                fx.push(Effect::Changed);
            } else if verified.is_some()
                && Value::String(verified.clone().unwrap_or_default())
                    != baseline.unwrap_or(Value::Null)
            {
                let who = self
                    .flow(&provider)
                    .map(|flow| text(flow, "email").to_string())
                    .unwrap_or_default();
                fx.push(self.ok(
                    format!("{}: signed in again", provider_word(&provider)),
                    if who.is_empty() {
                        "Its row is fresh.".to_string()
                    } else {
                        format!("Signed in as {who}. Its row is fresh.")
                    },
                ));
                fx.extend(self.close_flow(&provider));
                fx.extend(self.reload());
                return fx;
            }
        }
        if self.flow_serial(&provider) == serial {
            fx.push(Effect::Schedule {
                provider,
                ms: TERMINAL_POLL_MS,
            });
        }
        fx
    }

    fn account_id_of(&self, provider: &str) -> String {
        self.flow(provider)
            .map(|flow| text(flow, "accountId").to_string())
            .unwrap_or_default()
    }

    pub(super) fn session_sign_in(&mut self, provider: &str) -> Vec<Effect> {
        let existing = self.accounts_of(provider).into_iter().next().or_else(|| {
            self.state
                .registry
                .get("accounts")
                .and_then(Value::as_array)
                .and_then(|accounts| {
                    accounts
                        .iter()
                        .find(|account| text(account, "provider") == provider)
                        .cloned()
                })
        });
        if let Some(account) = existing {
            let id = text(&account, "id").to_string();
            let email = self.name_of(&id);
            return self.sign_in_again(
                &id,
                Some(json!({ "type": "job-again", "accountId": id, "email": email })),
            );
        }
        self.state.busy_act = format!("session-signin:{provider}");
        vec![
            Effect::Changed,
            self.call(
                routes::add_session(provider),
                Pending::Session {
                    provider: provider.to_string(),
                },
            ),
        ]
    }

    pub(super) fn on_session(
        &mut self,
        provider: String,
        result: Result<(u16, Value), ErrAnswer>,
    ) -> Vec<Effect> {
        let mut fx = Vec::new();
        match result {
            Ok((_, payload)) => {
                let id = payload
                    .get("account")
                    .map(|account| text(account, "id").to_string())
                    .unwrap_or_default();
                fx.extend(self.reload());
                if !id.is_empty() {
                    self.state.busy_act.clear();
                    let email = provider_word(&provider);
                    fx.extend(self.sign_in_again(
                        &id,
                        Some(json!({ "type": "job-again", "accountId": id, "email": email })),
                    ));
                }
            }
            Err(error) => {
                let (toast, _) = self.fail(
                    &error,
                    Ctx {
                        provider: &provider,
                        ..Default::default()
                    },
                    "err",
                );
                fx.push(toast);
            }
        }
        self.state.busy_act.clear();
        fx.push(Effect::Changed);
        fx
    }

    pub(super) fn submit(&mut self, provider: &str, input: &str, extra: &str) -> Vec<Effect> {
        let Some(flow) = self.flow(provider).cloned() else {
            return Vec::new();
        };
        if flow.get("busy").and_then(Value::as_bool) == Some(true) {
            return Vec::new();
        }
        let serial = self.flow_serial(provider);
        let kind = text(&flow, "type").to_string();
        let step = text(&flow, "step").to_string();
        let job = flow.get("job").cloned().unwrap_or(Value::Null);

        if step == "job" && text(&job, "state") == "awaiting_code" {
            let code = input.trim().to_string();
            if code.is_empty() {
                return self.put_flow(
                    provider,
                    serial,
                    json!({ "error": { "title": "Paste the code first.", "body": "" } }),
                );
            }
            let job_id = text(&job, "id").to_string();
            let mut fx = self.put_flow(
                provider,
                serial,
                json!({ "busy": true, "error": Value::Null }),
            );
            fx.push(self.call(
                routes::submit_code(&job_id, &code),
                Pending::Code {
                    provider: provider.to_string(),
                },
            ));
            return fx;
        }

        if kind == "codex-pin" && step == "name" {
            let pinned_name = text(&flow, "pinnedName").to_string();
            let repair = !pinned_name.is_empty();
            let name = if repair {
                pinned_name
            } else {
                input.trim().to_string()
            };
            let taken = if repair {
                Vec::new()
            } else {
                self.taken_profiles("codex")
            };
            let taken_refs: Vec<&str> = taken.iter().map(String::as_str).collect();
            if let Some(problem) = checks::profile_name_problem(&name, &taken_refs, "codex") {
                return self.put_flow(
                    "codex",
                    serial,
                    json!({ "name": name, "error": { "title": problem, "body": "" } }),
                );
            }
            let identity = text(&flow, "identity").to_string();
            let email = text(&flow, "email").to_string();
            if identity.is_empty() {
                return self.put_flow(
                    "codex",
                    serial,
                    json!({ "error": { "title": "Choose a T3 Codex sign-in first.", "body": "" } }),
                );
            }
            let mut fx = self.put_flow(
                "codex",
                serial,
                json!({ "name": name, "busy": true, "error": Value::Null }),
            );
            fx.push(self.call(
                routes::pin_codex(&name, &identity),
                Pending::CodexPin {
                    name,
                    email,
                    repair,
                    serial,
                },
            ));
            return fx;
        }

        if kind == "job-add" && step == "name" {
            let name = input.trim().to_string();
            let taken = self.taken_profiles(provider);
            let taken: Vec<&str> = taken.iter().map(String::as_str).collect();
            if let Some(problem) = checks::profile_name_problem(&name, &taken, provider) {
                return self.put_flow(
                    provider,
                    serial,
                    json!({ "name": name, "error": { "title": problem, "body": "" } }),
                );
            }
            let mut fx = self.put_flow(
                provider,
                serial,
                json!({ "name": name, "busy": true, "error": Value::Null }),
            );
            let request = if provider == "codex" {
                routes::add_codex(&name)
            } else {
                routes::add_supervised(provider, &name)
            };
            let mut base = flow.clone();
            if let Some(object) = base.as_object_mut() {
                object.insert("name".into(), Value::String(name.clone()));
            }
            fx.push(self.call(
                request,
                Pending::Follow {
                    provider: provider.to_string(),
                    base,
                },
            ));
            return fx;
        }

        if kind == "claude-add" && step == "name" {
            let id = input.trim().to_string();
            let taken = self.taken_claude();
            let taken: Vec<&str> = taken.iter().map(String::as_str).collect();
            if let Some(problem) = checks::claude_id_problem(&id, &taken) {
                return self.put_flow(
                    provider,
                    serial,
                    json!({ "name": id, "error": { "title": problem, "body": "" } }),
                );
            }
            return self.put_flow(
                provider,
                serial,
                json!({ "name": id, "step": "email", "error": Value::Null }),
            );
        }

        if kind == "claude-add" && step == "email" {
            let email = input.trim().to_string();
            if let Some(problem) = checks::claude_email_problem(&email) {
                return self.put_flow(
                    provider,
                    serial,
                    json!({ "accountEmail": email, "error": { "title": problem, "body": "" } }),
                );
            }
            return self.put_flow(
                provider,
                serial,
                json!({ "accountEmail": email, "step": "host", "error": Value::Null }),
            );
        }

        if (kind == "key-add" || kind == "key-replace") && step == "key" {
            let key = input.to_string();
            if let Some(problem) = checks::key_problem(&key) {
                return self.put_flow(
                    provider,
                    serial,
                    json!({ "error": { "title": problem, "body": "" } }),
                );
            }
            let replace = kind == "key-replace";
            let account = text(&flow, "accountId").to_string();
            let mut fx = self.put_flow(
                provider,
                serial,
                json!({ "step": "checking", "busy": true, "error": Value::Null }),
            );
            let request = if replace {
                routes::replace_key(&account, &key)
            } else {
                routes::add_key(
                    provider,
                    &key,
                    Some(extra.trim()).filter(|label| !label.is_empty()),
                )
            };
            fx.push(self.call(
                request,
                Pending::Key {
                    provider: provider.to_string(),
                    replace,
                    serial,
                    account,
                },
            ));
            return fx;
        }

        if kind == "web-session" && step == "paste" {
            let cookie = input.trim().to_string();
            let surface = text(&flow, "surface").to_string();
            if let Some(problem) = checks::web_session_problem(&cookie, &surface) {
                return self.put_flow(
                    provider,
                    serial,
                    json!({ "error": { "title": problem, "body": "" } }),
                );
            }
            let body = match surface.as_str() {
                "qwen" => {
                    let region = text(&flow, "region");
                    json!({ "cookie": cookie, "region": if region.is_empty() { "intl" } else { region } })
                }
                "opencode-wallet" => {
                    json!({ "cookie": cookie, "accountId": text(&flow, "accountId") })
                }
                _ => json!({ "cookie": cookie }),
            };
            let mut fx = self.put_flow(
                provider,
                serial,
                json!({ "step": "checking", "busy": true, "error": Value::Null }),
            );
            fx.push(self.call(
                routes::save_web_session(&surface, body.clone()),
                Pending::WebSession {
                    provider: provider.to_string(),
                    surface,
                    cookie,
                    body,
                    choose: true,
                },
            ));
            return fx;
        }

        if kind == "purge" && step == "type" {
            return self.commit_purge(provider, input);
        }
        if kind == "remove-email" && step == "type" {
            return self.commit_remove_email(provider, input);
        }
        Vec::new()
    }

    pub(super) fn on_code(
        &mut self,
        provider: String,
        result: Result<(u16, Value), ErrAnswer>,
    ) -> Vec<Effect> {
        let serial = self.flow_serial(&provider);
        let job = self
            .flow(&provider)
            .and_then(|flow| flow.get("job"))
            .cloned()
            .unwrap_or(Value::Null);
        let mut fx = Vec::new();
        match result {
            Ok((_, payload)) => {
                let job = if payload.is_object() { payload } else { job };
                fx.extend(self.put_flow(&provider, serial, json!({ "busy": false, "job": job })));
                fx.push(self.stop_polling(&provider));
                fx.push(Effect::Schedule {
                    provider,
                    ms: JOB_POLL_MS,
                });
            }
            Err(error) => {
                let refusal = error.words(Ctx {
                    provider: &provider,
                    ..Default::default()
                });
                fx.extend(self.put_flow(
                    &provider,
                    serial,
                    json!({ "busy": false, "error": { "title": refusal.title, "body": refusal.body } }),
                ));
            }
        }
        fx
    }

    pub(super) fn on_follow(
        &mut self,
        provider: String,
        base: Value,
        result: Result<(u16, Value), ErrAnswer>,
    ) -> Vec<Effect> {
        let mut fx = Vec::new();
        match result {
            Ok((_, answer)) => {
                let followed = self.follow_created_job(&provider, &answer, &base);
                if followed.is_empty() {
                    let serial = base.get("serial").and_then(Value::as_f64).unwrap_or(0.0) as i64;
                    fx.extend(self.put_flow(&provider, serial, json!({ "busy": false })));
                } else {
                    fx.extend(followed);
                }
            }
            Err(error) => {
                let serial = base.get("serial").and_then(Value::as_f64).unwrap_or(0.0) as i64;
                if self.cancelled.remove(&serial) {
                    return fx;
                }
                if let Some(adopt) = self.adopt_running(&provider, &error) {
                    return adopt;
                }
                let name = text(&base, "name").to_string();
                let refusal = error.words(Ctx {
                    provider: &provider,
                    name: &name,
                    ..Default::default()
                });
                fx.extend(self.put_flow(
                    &provider,
                    serial,
                    json!({ "busy": false, "error": { "title": refusal.title, "body": refusal.body } }),
                ));
            }
        }
        fx
    }

    pub(super) fn on_key(
        &mut self,
        provider: String,
        replace: bool,
        serial: i64,
        account: String,
        result: Result<(u16, Value), ErrAnswer>,
    ) -> Vec<Effect> {
        let mut fx = Vec::new();
        match result {
            Ok((_, payload)) => {
                let check = payload.get("check").cloned().unwrap_or(Value::Null);
                let account_row = payload.get("account").cloned().unwrap_or(Value::Null);
                fx.extend(self.put_flow(
                    &provider,
                    serial,
                    json!({ "step": "done", "busy": false, "result": { "check": check, "account": account_row } }),
                ));
                let last4 = payload
                    .get("account")
                    .and_then(|account| account.get("credential"))
                    .map(|credential| text(credential, "last4").to_string())
                    .unwrap_or_default();
                let title = if replace {
                    format!("{} key replaced", provider_word(&provider))
                } else {
                    format!("{} key stored", provider_word(&provider))
                };
                let body = if last4.is_empty() {
                    "The key itself is never shown again.".to_string()
                } else {
                    format!("It ends in {last4}; the key itself is never shown again.")
                };
                fx.push(self.ok(title, body));
                fx.extend(self.reload());
            }
            Err(error) => {
                let what = if replace { "replace" } else { "add" };
                let refusal = error.words(Ctx {
                    provider: &provider,
                    what,
                    ..Default::default()
                });
                fx.extend(self.put_flow(
                    &provider,
                    serial,
                    json!({ "step": "key", "busy": false, "error": { "title": refusal.title, "body": refusal.body } }),
                ));
            }
        }
        let _ = account;
        fx
    }

    pub(super) fn on_web_session(
        &mut self,
        provider: String,
        surface: String,
        cookie: String,
        body: Value,
        choose: bool,
        result: Result<(u16, Value), ErrAnswer>,
    ) -> Vec<Effect> {
        let serial = self.flow_serial(&provider);
        let mut fx = Vec::new();
        match result {
            Ok((_, payload)) => {
                self.secrets.remove(&provider);
                let check = payload.get("check").cloned().unwrap_or_else(|| json!("ok"));
                let session = payload.get("session").cloned().unwrap_or(Value::Null);
                fx.extend(self.put_flow(
                    &provider,
                    serial,
                    json!({ "step": "done", "busy": false, "result": { "check": check, "session": session } }),
                ));
                fx.push(self.ok(
                    format!("{} session saved", provider_word(&provider)),
                    "Stored privately on the dashboard computer and never shown again.".into(),
                ));
                fx.extend(self.reload());
            }
            Err(error) => {
                let code = error.code();
                if choose && code == "choose_workspace" {
                    let workspaces = error
                        .payload
                        .get("workspaces")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    if !workspaces.is_empty() {
                        self.secrets.insert(provider.clone(), cookie);
                        fx.extend(self.put_flow(
                            &provider,
                            serial,
                            json!({ "step": "choose", "busy": false, "choiceKind": "workspace", "choices": workspaces, "error": Value::Null }),
                        ));
                        return fx;
                    }
                }
                if choose && code == "choose_team" {
                    let teams = error
                        .payload
                        .get("teams")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    if !teams.is_empty() {
                        self.secrets.insert(provider.clone(), cookie);
                        fx.extend(self.put_flow(
                            &provider,
                            serial,
                            json!({ "step": "choose", "busy": false, "choiceKind": "team", "choices": teams, "error": Value::Null }),
                        ));
                        return fx;
                    }
                }
                self.secrets.remove(&provider);
                let refusal = error.words(Ctx {
                    provider: &provider,
                    ..Default::default()
                });
                fx.extend(self.put_flow(
                    &provider,
                    serial,
                    json!({ "step": "paste", "busy": false, "error": { "title": refusal.title, "body": refusal.body } }),
                ));
            }
        }
        let _ = (surface, body);
        fx
    }

    pub(super) fn open_paste_session(&mut self, value: &str) -> Vec<Effect> {
        let raw = value.to_string();
        let account = self.account_of(&raw);
        let provider = if super::web_session_surface(&raw).is_some() {
            raw.clone()
        } else {
            account
                .as_ref()
                .map(|account| text(account, "provider").to_string())
                .filter(|provider| !provider.is_empty())
                .unwrap_or_else(|| self.provider_of(&raw))
        };
        let Some(surface) = super::web_session_surface(&provider) else {
            return Vec::new();
        };
        self.secrets.remove(&provider);
        self.set_flow(
            &provider,
            json!({
                "type": "web-session",
                "step": "paste",
                "surface": surface,
                "region": "intl",
                "accountId": if account.is_some() { Value::String(raw) } else { Value::Null },
            }),
        )
    }

    pub(super) fn remove_wallet(&mut self, account_id: &str) -> Vec<Effect> {
        let Some(account) = self.account_of(account_id) else {
            return Vec::new();
        };
        let provider = {
            let provider = text(&account, "provider").to_string();
            if provider.is_empty() {
                self.provider_of(account_id)
            } else {
                provider
            }
        };
        let Some(surface) = super::web_session_surface(&provider) else {
            return Vec::new();
        };
        vec![
            Effect::Changed,
            self.call(
                routes::delete_web_session(surface, Some(account_id)),
                Pending::Wallet {
                    provider: provider.clone(),
                },
            ),
        ]
    }

    pub(super) fn on_wallet(
        &mut self,
        provider: String,
        result: Result<(u16, Value), ErrAnswer>,
    ) -> Vec<Effect> {
        let mut fx = Vec::new();
        match result {
            Ok((_, payload)) => {
                let deleted = payload.get("deleted").and_then(Value::as_bool) == Some(true);
                fx.push(Effect::Toast {
                    kind: if deleted { "ok" } else { "info" },
                    title: format!("{} wallet session removed", provider_word(&provider)),
                    body: if deleted {
                        "The API key is unchanged.".into()
                    } else {
                        "There was no saved session to remove.".into()
                    },
                    ms: 6400,
                });
                fx.extend(self.reload());
            }
            Err(error) => {
                let refusal = error.words(Ctx {
                    provider: &provider,
                    ..Default::default()
                });
                fx.push(Effect::Toast {
                    kind: "err",
                    title: format!(
                        "{} wallet session could not be removed",
                        provider_word(&provider)
                    ),
                    body: join_words(&refusal.title, &refusal.body),
                    ms: 6400,
                });
            }
        }
        fx
    }

    pub(super) fn set_web_session_region(&mut self, value: &str) -> Vec<Effect> {
        let (provider, region) = super::split2(value, ':');
        let Some(flow) = self.flow(&provider).cloned() else {
            return Vec::new();
        };
        if text(&flow, "type") != "web-session"
            || text(&flow, "surface") != "qwen"
            || !["intl", "cn"].contains(&region.as_str())
            || flow.get("busy").and_then(Value::as_bool) == Some(true)
        {
            return Vec::new();
        }
        self.put_flow(
            &provider,
            self.flow_serial(&provider),
            json!({ "region": region, "error": Value::Null }),
        )
    }

    pub(super) fn pick_web_session_choice(&mut self, value: &str) -> Vec<Effect> {
        let Some(at) = value.find(':') else {
            return Vec::new();
        };
        if at < 1 {
            return Vec::new();
        }
        let provider = value[..at].to_string();
        let choice = value[at + 1..].to_string();
        let Some(flow) = self.flow(&provider).cloned() else {
            return Vec::new();
        };
        if text(&flow, "type") != "web-session"
            || text(&flow, "step") != "choose"
            || flow.get("busy").and_then(Value::as_bool) == Some(true)
            || choice.is_empty()
        {
            return Vec::new();
        }
        let serial = self.flow_serial(&provider);
        let Some(cookie) = self.secrets.get(&provider).cloned() else {
            return self.put_flow(
                &provider,
                serial,
                json!({ "step": "paste", "busy": false,
                        "error": { "title": "Paste the session cookie again.",
                                   "body": "The pasted cookie was cleared for safety." } }),
            );
        };
        let surface = text(&flow, "surface").to_string();
        let body = if text(&flow, "choiceKind") == "team" {
            json!({ "cookie": cookie, "teamId": choice })
        } else {
            json!({
                "cookie": cookie,
                "workspaceId": choice,
                "accountId": if surface == "opencode-wallet" { flow.get("accountId").cloned().unwrap_or(Value::Null) } else { Value::Null },
            })
        };
        let body = if surface == "opencode-wallet" {
            json!({ "cookie": body["cookie"].clone(), "workspaceId": body["workspaceId"].clone(), "accountId": body["accountId"].clone() })
        } else {
            json!({ "cookie": body["cookie"].clone(), "workspaceId": body["workspaceId"].clone() })
        };
        let mut fx = self.put_flow(
            &provider,
            serial,
            json!({ "step": "checking", "busy": true, "error": Value::Null }),
        );
        fx.push(self.call(
            routes::save_web_session(&surface, body.clone()),
            Pending::WebSession {
                provider: provider.clone(),
                surface,
                cookie,
                body,
                choose: false,
            },
        ));
        fx
    }

    pub(super) fn cancel_flow(&mut self, provider: &str) -> Vec<Effect> {
        let Some(flow) = self.flow(provider).cloned() else {
            return Vec::new();
        };
        let job = flow.get("job").cloned().unwrap_or(Value::Null);
        let serial = self.flow_serial(provider);
        if flow.get("busy").and_then(Value::as_bool) == Some(true)
            && !job.is_object()
            && text(&flow, "type") == "job-add"
        {
            self.cancelled.insert(serial);
        }
        let job_id = text(&job, "id").to_string();
        if !job_id.is_empty() && !job_finished(&job) {
            return vec![self.call(
                routes::cancel_job(&job_id),
                Pending::CancelJob {
                    provider: provider.to_string(),
                    job,
                    close: true,
                },
            )];
        }
        self.close_flow(provider)
    }

    pub(super) fn on_cancel_job(
        &mut self,
        provider: String,
        job: Value,
        close: bool,
        result: Result<(u16, Value), ErrAnswer>,
    ) -> Vec<Effect> {
        let mut fx = Vec::new();
        match result {
            Ok((_, payload)) => {
                if text(&payload, "state") == "verifying" {
                    if let Some(flow) = self
                        .state
                        .flows
                        .get_mut(&provider)
                        .and_then(Value::as_object_mut)
                    {
                        flow.insert("job".into(), payload);
                    }
                    fx.push(Effect::Changed);
                    fx.push(self.info(
                        "Finishing the sign-in".into(),
                        "It was already approved, so it finishes saving first.".to_string(),
                    ));
                    return fx;
                }
                if close && text(&payload, "state") != "cancelled" {
                    let serial = self.flow_serial(&provider);
                    return self.on_job(provider, job, serial, Ok((200, payload)));
                }
                if close {
                    fx.push(
                        self.info("Sign-in cancelled".into(), "Nothing was saved.".to_string()),
                    );
                } else {
                    let id = text(&job, "id").to_string();
                    if !id.is_empty() {
                        self.dismissed.insert(id);
                    }
                }
            }
            Err(error) => {
                if error.status != 404 {
                    let (toast, _) = self.fail(
                        &error,
                        Ctx {
                            provider: &provider,
                            ..Default::default()
                        },
                        "err",
                    );
                    fx.push(toast);
                    if !close {
                        let base = self.flow(&provider).cloned().unwrap_or(Value::Null);
                        fx.extend(self.start_job(&provider, base, job));
                    }
                    return fx;
                }
            }
        }
        if close {
            fx.extend(self.close_flow(&provider));
        }
        fx
    }

    pub(super) fn retry(&mut self, provider: &str) -> Vec<Effect> {
        let Some(flow) = self.flow(provider).cloned() else {
            return Vec::new();
        };
        let kind = text(&flow, "type").to_string();
        if kind == "job-again" {
            let account = text(&flow, "accountId").to_string();
            let email = text(&flow, "email").to_string();
            let mut fx = self.close_flow(provider);
            fx.extend(self.sign_in_again(
                &account,
                Some(json!({ "type": "job-again", "accountId": account, "email": email })),
            ));
            return fx;
        }
        if kind == "job-add" {
            let name = text(&flow, "name").to_string();
            let name = if name.is_empty() {
                let taken = self.taken_profiles(provider);
                let taken: Vec<&str> = taken.iter().map(String::as_str).collect();
                checks::suggest_name(provider, &taken)
            } else {
                name
            };
            return self.set_flow(
                provider,
                json!({ "type": "job-add", "step": "name", "name": name }),
            );
        }
        Vec::new()
    }

    pub(super) fn recheck(&mut self, id: &str, in_flow: bool) -> Vec<Effect> {
        let provider = self.provider_of(id);
        self.state.busy_act = format!("recheck:{id}");
        let mut fx = vec![Effect::Changed];
        let has_flow = self.flow(&provider).is_some();
        if in_flow && has_flow {
            fx.extend(self.put_flow(
                &provider,
                self.flow_serial(&provider),
                json!({ "busy": true, "error": Value::Null }),
            ));
        }
        let platform = if provider == "claude" {
            self.flow(&provider)
                .map(|flow| text(flow, "host").to_string())
                .filter(|host| !host.is_empty())
        } else {
            None
        };
        let body = platform.map(|platform| json!({ "platform": platform }));
        fx.push(self.call(
            routes::recheck(id, body),
            Pending::Recheck {
                id: id.to_string(),
                in_flow,
            },
        ));
        fx
    }

    pub(super) fn on_recheck(
        &mut self,
        id: String,
        in_flow: bool,
        result: Result<(u16, Value), ErrAnswer>,
    ) -> Vec<Effect> {
        let provider = self.provider_of(&id);
        let mut fx = Vec::new();
        match result {
            Ok((_, payload)) => {
                let account = payload.get("account").cloned().unwrap_or(Value::Null);
                let found = ["ok", "cached"].contains(&text(&account, "status"));
                if in_flow && self.flow(&provider).is_some() {
                    fx.extend(self.put_flow(
                        &provider,
                        self.flow_serial(&provider),
                        json!({
                            "busy": false,
                            "checked": true,
                            "found": found,
                            "error": if found { Value::Null } else { json!({
                                "title": "No session found yet",
                                "body": recheck_words(&account, " there"),
                            }) },
                        }),
                    ));
                } else if found {
                    fx.push(self.ok(
                        format!("{} re-checked", provider_word(&provider)),
                        "Session found; readings continue on the refresh interval.".into(),
                    ));
                } else {
                    fx.push(self.info(
                        format!("{} re-checked", provider_word(&provider)),
                        recheck_words(&account, ""),
                    ));
                }
                fx.extend(self.reload());
            }
            Err(error) => {
                if in_flow && self.flow(&provider).is_some() {
                    let refusal = error.words(Ctx {
                        provider: &provider,
                        ..Default::default()
                    });
                    fx.extend(self.put_flow(
                        &provider,
                        self.flow_serial(&provider),
                        json!({ "busy": false, "error": { "title": refusal.title, "body": refusal.body } }),
                    ));
                } else {
                    let kind = if error.code() == "rate_limited" {
                        "info"
                    } else {
                        "err"
                    };
                    let (toast, _) = self.fail(
                        &error,
                        Ctx {
                            provider: &provider,
                            ..Default::default()
                        },
                        kind,
                    );
                    fx.push(toast);
                }
            }
        }
        self.state.busy_act.clear();
        fx.push(Effect::Changed);
        fx
    }

    pub(super) fn open_app(&mut self, provider: &str, platform: &str) -> Vec<Effect> {
        let Some(flow) = self.flow(provider).cloned() else {
            return Vec::new();
        };
        let account = text(&flow, "accountId").to_string();
        if account.is_empty() || !["mac", "windows"].contains(&platform) {
            return Vec::new();
        }
        self.state.busy_act = format!("open:{provider}:{platform}");
        vec![
            Effect::Changed,
            self.call(
                routes::open_app(&account, platform),
                Pending::OpenApp {
                    provider: provider.to_string(),
                    platform: platform.to_string(),
                },
            ),
        ]
    }

    pub(super) fn on_open_app(
        &mut self,
        provider: String,
        platform: String,
        result: Result<(u16, Value), ErrAnswer>,
    ) -> Vec<Effect> {
        let mut fx = Vec::new();
        match result {
            Ok(_) => fx.push(self.info(
                format!(
                    "Opening {} on {}",
                    provider_word(&provider),
                    if platform == "mac" {
                        "the Mac"
                    } else {
                        "Windows"
                    }
                ),
                "Sign in there, then re-check.".to_string(),
            )),
            Err(error) => {
                let (toast, _) = self.fail(
                    &error,
                    Ctx {
                        provider: &provider,
                        ..Default::default()
                    },
                    "err",
                );
                fx.push(toast);
            }
        }
        self.state.busy_act.clear();
        fx.push(Effect::Changed);
        fx
    }

    pub(super) fn create_claude(&mut self, host: &str) -> Vec<Effect> {
        let Some(flow) = self.flow("claude").cloned() else {
            return Vec::new();
        };
        if text(&flow, "type") != "claude-add"
            || text(&flow, "step") != "host"
            || flow.get("busy").and_then(Value::as_bool) == Some(true)
            || !["mac", "windows"].contains(&host)
        {
            return Vec::new();
        }
        let id = text(&flow, "name").trim().to_string();
        let email = text(&flow, "accountEmail").trim().to_string();
        let mut fx = self.put_flow(
            "claude",
            self.flow_serial("claude"),
            json!({ "host": host, "step": "creating", "busy": true, "error": Value::Null }),
        );
        let email_arg = (!email.is_empty()).then_some(email.as_str());
        fx.push(self.call(
            routes::add_claude(&id, None, email_arg),
            Pending::ClaudeAdd {
                id,
                host: host.to_string(),
            },
        ));
        fx
    }

    pub(super) fn on_claude_add(
        &mut self,
        id: String,
        host: String,
        result: Result<(u16, Value), ErrAnswer>,
    ) -> Vec<Effect> {
        if let Err(error) = result {
            let refusal = error.words(Ctx {
                provider: "claude",
                name: &id,
                ..Default::default()
            });
            return self.put_flow(
                "claude",
                self.flow_serial("claude"),
                json!({ "step": "host", "busy": false, "error": { "title": refusal.title, "body": refusal.body } }),
            );
        }
        vec![self.call(
            routes::open_claude(&id, &host),
            Pending::ClaudeOpen {
                creating: true,
                host,
            },
        )]
    }

    pub(super) fn on_claude_open(
        &mut self,
        creating: bool,
        _host: String,
        result: Result<(u16, Value), ErrAnswer>,
    ) -> Vec<Effect> {
        let Some(flow) = self.flow("claude").cloned() else {
            return Vec::new();
        };
        if text(&flow, "type") != "claude-add" {
            return Vec::new();
        }
        let serial = self.flow_serial("claude");
        if !creating {
            return match result {
                Ok(_) => {
                    let mut fx =
                        self.put_flow("claude", serial, json!({ "busy": false, "opened": true }));
                    let id = text(&flow, "name").trim().to_string();
                    fx.push(self.ok(
                        format!("Claude profile {id} opened"),
                        "Sign in in the Claude window that just opened.".to_string(),
                    ));
                    fx
                }
                Err(error) => {
                    let refusal = error.words(Ctx {
                        provider: "claude",
                        ..Default::default()
                    });
                    self.put_flow(
                        "claude",
                        serial,
                        json!({ "busy": false, "error": { "title": refusal.title, "body": refusal.body } }),
                    )
                }
            };
        }
        let opened = result.is_ok();
        let mut fx = Vec::new();
        if let Err(error) = result {
            let (toast, _) = self.fail(
                &error,
                Ctx {
                    provider: "claude",
                    ..Default::default()
                },
                "err",
            );
            fx.push(toast);
        }
        let id = text(&flow, "name").trim().to_string();
        let account_id = format!("claude:{id}");
        fx.extend(self.put_flow(
            "claude",
            serial,
            json!({ "step": "created", "busy": false, "accountId": account_id, "opened": opened,
                    "checked": false, "found": false, "error": Value::Null }),
        ));
        if opened {
            fx.push(self.ok(
                format!("Claude profile {id} created"),
                "Sign in in the Claude window that just opened.".to_string(),
            ));
        }
        fx.extend(self.reload());
        fx
    }

    pub(super) fn open_claude_again(&mut self) -> Vec<Effect> {
        let Some(flow) = self.flow("claude").cloned() else {
            return Vec::new();
        };
        if text(&flow, "type") != "claude-add"
            || text(&flow, "step") != "created"
            || flow.get("busy").and_then(Value::as_bool) == Some(true)
        {
            return Vec::new();
        }
        let id = text(&flow, "name").trim().to_string();
        let host = if text(&flow, "host") == "windows" {
            "windows"
        } else {
            "mac"
        };
        let mut fx = self.put_flow(
            "claude",
            self.flow_serial("claude"),
            json!({ "busy": true, "error": Value::Null }),
        );
        fx.push(self.call(
            routes::open_claude(&id, host),
            Pending::ClaudeOpen {
                creating: false,
                host: host.to_string(),
            },
        ));
        fx
    }

    pub(super) fn copy_code(&mut self, provider: &str) -> Vec<Effect> {
        let Some(flow) = self.flow(provider) else {
            return Vec::new();
        };
        let code = flow
            .get("job")
            .and_then(|job| job.get("verification"))
            .map(|verification| text(verification, "userCode").to_string())
            .unwrap_or_default();
        let from_code = !code.is_empty();
        let value = if from_code {
            code
        } else {
            text(flow, "command").to_string()
        };
        if value.is_empty() {
            return Vec::new();
        }
        self.copied_code = from_code;
        vec![Effect::Copy {
            text: value,
            code: from_code,
        }]
    }

    pub(super) fn copied(&mut self, ok: bool) -> Vec<Effect> {
        let code = self.copied_code;
        let (title, body) = match (ok, code) {
            (true, true) => ("Code copied", "Paste it on the verification page."),
            (true, false) => ("Command copied", "Run it on Ubuntu."),
            (false, true) => (
                "Copy the code by hand",
                "This browser did not allow copying.",
            ),
            (false, false) => (
                "Copy the command by hand",
                "This browser did not allow copying.",
            ),
        };
        vec![Effect::Toast {
            kind: if ok { "ok" } else { "info" },
            title: title.into(),
            body: body.into(),
            ms: 6400,
        }]
    }

    fn is_codex_step3(&self) -> bool {
        if self.dash.get("loginsStep3").and_then(Value::as_bool) == Some(true) {
            return true;
        }
        self.state
            .registry
            .get("providers")
            .and_then(Value::as_array)
            .is_some_and(|providers| {
                providers.iter().any(|provider| {
                    text(provider, "id") == "codex"
                        && provider.get("codexStep3").and_then(Value::as_bool) == Some(true)
                })
            })
    }

    fn suggest_codex_pin_name(&self, email: &str) -> String {
        let taken = self.taken_profiles("codex");
        let taken_refs: Vec<&str> = taken.iter().map(String::as_str).collect();
        let local = email.split('@').next().unwrap_or("");
        let mut sanitized = String::new();
        let mut prev_sep = false;
        for ch in local.chars().map(|c| c.to_ascii_lowercase()) {
            if ch.is_ascii_alphanumeric() {
                sanitized.push(ch);
                prev_sep = false;
            } else if matches!(ch, '-' | '_') {
                if !sanitized.is_empty() && !prev_sep {
                    sanitized.push(ch);
                    prev_sep = true;
                }
            } else if !sanitized.is_empty() && !prev_sep {
                sanitized.push('-');
                prev_sep = true;
            }
        }
        let trimmed: String = sanitized
            .trim_end_matches(['-', '_'])
            .chars()
            .take(48)
            .collect();
        let candidate = trimmed.trim_end_matches(['-', '_']);
        if !candidate.is_empty()
            && checks::profile_name_problem(candidate, &taken_refs, "codex").is_none()
        {
            candidate.to_owned()
        } else {
            checks::suggest_name("codex", &taken_refs)
        }
    }

    pub(super) fn refresh_codex_candidates(&mut self) -> Vec<Effect> {
        let Some(flow) = self.flow("codex").cloned() else {
            return Vec::new();
        };
        if text(&flow, "type") != "codex-pin"
            || flow.get("busy").and_then(Value::as_bool) == Some(true)
        {
            return Vec::new();
        }
        let serial = self.flow_serial("codex");
        let mut fx = self.put_flow(
            "codex",
            serial,
            json!({ "step": "loading", "busy": true, "error": Value::Null }),
        );
        fx.push(self.call(
            routes::codex_candidates(),
            Pending::CodexCandidates { serial },
        ));
        fx
    }

    pub(super) fn on_codex_candidates(
        &mut self,
        serial: i64,
        result: Result<(u16, Value), ErrAnswer>,
    ) -> Vec<Effect> {
        if self.flow_serial("codex") != serial {
            return Vec::new();
        }
        match result {
            Ok((_, payload)) => {
                if payload.get("step3").and_then(Value::as_bool) == Some(false) {
                    return self.put_flow(
                        "codex",
                        serial,
                        json!({
                            "step": "step3_off",
                            "busy": false,
                            "host": Value::Null,
                            "candidates": [],
                            "partialHosts": [],
                            "error": Value::Null,
                        }),
                    );
                }
                let host = text(&payload, "host").to_string();
                let partial_hosts: Vec<String> = payload
                    .get("partialHosts")
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(Value::as_str)
                            .filter(|host| !host.is_empty())
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default();
                let candidates: Vec<Value> = payload
                    .get("candidates")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if candidates.is_empty() {
                    return self.put_flow(
                        "codex",
                        serial,
                        json!({
                            "step": "empty",
                            "busy": false,
                            "host": host,
                            "candidates": [],
                            "partialHosts": partial_hosts,
                            "error": Value::Null,
                        }),
                    );
                }
                if candidates.len() == 1 {
                    let only = &candidates[0];
                    let identity = text(only, "identity").to_string();
                    let email = text(only, "email").to_string();
                    let plan = text(only, "plan").to_string();
                    let pinned_name = text(only, "pinnedName").to_string();
                    let name = if pinned_name.is_empty() {
                        self.suggest_codex_pin_name(&email)
                    } else {
                        pinned_name.clone()
                    };
                    return self.put_flow(
                        "codex",
                        serial,
                        json!({
                            "step": "name",
                            "busy": false,
                            "host": host,
                            "candidates": candidates,
                            "partialHosts": partial_hosts,
                            "identity": identity,
                            "email": email,
                            "plan": plan,
                            "name": name,
                            "pinnedName": pinned_name,
                            "error": Value::Null,
                        }),
                    );
                }
                self.put_flow(
                    "codex",
                    serial,
                    json!({
                        "step": "choose",
                        "busy": false,
                        "host": host,
                        "candidates": candidates,
                        "partialHosts": partial_hosts,
                        "error": Value::Null,
                    }),
                )
            }
            Err(error) => {
                let refusal = error.words(Ctx {
                    provider: "codex",
                    what: "add",
                    ..Default::default()
                });
                self.put_flow(
                    "codex",
                    serial,
                    json!({
                        "step": "empty",
                        "busy": false,
                        "host": Value::Null,
                        "candidates": [],
                        "partialHosts": [],
                        "error": { "title": refusal.title, "body": refusal.body },
                    }),
                )
            }
        }
    }

    pub(super) fn pick_codex_candidate(&mut self, identity: &str) -> Vec<Effect> {
        let Some(flow) = self.flow("codex").cloned() else {
            return Vec::new();
        };
        if text(&flow, "type") != "codex-pin"
            || flow.get("busy").and_then(Value::as_bool) == Some(true)
        {
            return Vec::new();
        }
        let chosen = flow
            .get("candidates")
            .and_then(Value::as_array)
            .and_then(|items| {
                items
                    .iter()
                    .find(|item| text(item, "identity") == identity)
                    .cloned()
            });
        let Some(chosen) = chosen else {
            return Vec::new();
        };
        let email = text(&chosen, "email").to_string();
        let plan = text(&chosen, "plan").to_string();
        let pinned_name = text(&chosen, "pinnedName").to_string();
        let name = if pinned_name.is_empty() {
            self.suggest_codex_pin_name(&email)
        } else {
            pinned_name.clone()
        };
        let serial = self.flow_serial("codex");
        self.put_flow(
            "codex",
            serial,
            json!({
                "step": "name",
                "identity": identity,
                "email": email,
                "plan": plan,
                "name": name,
                "pinnedName": pinned_name,
                "error": Value::Null,
            }),
        )
    }

    pub(super) fn on_codex_pin(
        &mut self,
        name: String,
        email: String,
        repair: bool,
        serial: i64,
        result: Result<(u16, Value), ErrAnswer>,
    ) -> Vec<Effect> {
        if self.flow_serial("codex") != serial {
            return Vec::new();
        }
        match result {
            Ok((_, payload)) => {
                let shown_email = payload
                    .get("account")
                    .map(|acct| text(acct, "email").to_string())
                    .filter(|e| !e.is_empty())
                    .unwrap_or(email);
                let mut fx = self.close_flow("codex");
                let title = if repair {
                    format!("{name} repaired")
                } else {
                    format!("{name} added")
                };
                let body = if repair {
                    if shown_email.is_empty() {
                        "Restored to the profile list under its existing step-3 pin.".into()
                    } else {
                        format!(
                            "Restored {shown_email} to the profile list under its existing step-3 pin."
                        )
                    }
                } else if shown_email.is_empty() {
                    "Pinned from its T3 Codex sign-in. Its first reading arrives on refresh.".into()
                } else {
                    format!(
                        "Pinned {shown_email} from its T3 Codex sign-in. Its first reading arrives on refresh."
                    )
                };
                fx.push(self.ok(title, body));
                fx.extend(self.reload());
                fx
            }
            Err(error) => {
                let refusal = error.words(Ctx {
                    provider: "codex",
                    what: "add",
                    name: &name,
                    ..Default::default()
                });
                self.put_flow(
                    "codex",
                    serial,
                    json!({
                        "step": "name",
                        "busy": false,
                        "error": { "title": refusal.title, "body": refusal.body },
                    }),
                )
            }
        }
    }
}

pub fn terminal_verified_at(inventory: &Value, account_id: &str) -> Option<String> {
    let profiles = inventory.get("profiles").and_then(Value::as_array)?;
    let name = account_id.rsplit(':').next().unwrap_or("");
    let found = profiles.iter().find(|profile| {
        let id = text(profile, "id");
        id == account_id || id == name
    })?;
    let verified = text(found, "verifiedAt");
    (!verified.is_empty()).then(|| verified.to_string())
}
