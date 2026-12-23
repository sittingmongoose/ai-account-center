use super::{
    Unavailable,
    desktop::{self, CodeLogin},
    http::{self, Client, HttpError},
    normalize,
};
use regex::Regex;
use serde_json::{Map, Value, json};
use std::{path::PathBuf, sync::LazyLock, time::Duration};

static GRANT_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[a-z0-9_-]{1,40}\z").expect("grant"));
static REQUEST_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[A-Za-z0-9_-]{1,64}\z").expect("request"));
const LOGIN_REASONS: [(&str, &str); 4] = [
    ("identity_unconfirmed", "identity-unconfirmed"),
    ("no_matching_code_login", "no-matching-code-login"),
    ("ambiguous_code_login", "ambiguous-code-login"),
    ("signed_out", "signed-out"),
];
fn login_reason(status: &str) -> Option<&'static str> {
    LOGIN_REASONS
        .iter()
        .find(|(s, _)| *s == status)
        .map(|(_, r)| *r)
}
fn unavailable() -> Unavailable {
    Unavailable::new("unavailable")
}

fn usage_error(e: HttpError) -> Unavailable {
    match e.status {
        Some(429) if !e.invalid => Unavailable {
            status: "rate_limited",
            retry_after: e.retry_after,
        },
        Some(403) if !e.invalid => Unavailable::new("forbidden"),
        Some(401) if !e.invalid => Unavailable::new("needs_sign_in"),
        _ => Unavailable::new("error"),
    }
}
fn client() -> Result<Client, Unavailable> {
    Client::new(Duration::from_secs(10), Duration::from_secs(4)).ok_or(Unavailable::new("error"))
}

#[derive(Clone)]
struct DesktopCheck {
    id: Value,
    dir: Value,
    is_default: bool,
    root: PathBuf,
    binding: String,
}
#[derive(Clone, Default)]
struct Checks {
    desktop: Option<DesktopCheck>,
    saved: Option<(Value, String)>,
}
impl Checks {
    fn desktop_root(d: &DesktopCheck) -> Result<(), Unavailable> {
        (desktop::resolve_profile_path(&d.id, &d.dir, &super::home(), d.is_default)? == d.root)
            .then_some(())
            .ok_or(unavailable())
    }
    fn saved(request: &Value, binding: &str) -> Result<(), Unavailable> {
        let codes = desktop::code_reset_logins(
            &request["expectedEmail"],
            &super::home(),
            super::now_ms() as f64,
        )?;
        (reset_logins(request, codes)?.binding == binding)
            .then_some(())
            .ok_or(unavailable())
    }
    fn root(&self) -> Result<(), Unavailable> {
        match (&self.desktop, &self.saved) {
            (Some(d), _) => Self::desktop_root(d),
            (None, Some((request, binding))) => Self::saved(request, binding),
            (None, None) => Ok(()),
        }
    }
    fn login(&self) -> Result<(), Unavailable> {
        if let Some(d) = &self.desktop {
            Self::desktop_root(d)?;
            let (account, cache) = desktop::decrypt_cache(&d.root)?;
            if desktop::login_binding(&json!(account), &Value::Object(cache)) != d.binding {
                return Err(unavailable());
            }
        }
        if let Some((request, binding)) = &self.saved {
            Self::saved(request, binding)?;
        }
        Ok(())
    }
}

struct Private {
    account: String,
    organization: String,
    usage: Value,
    token: String,
    observed_ms: i64,
    saved_binding: Option<String>,
    version_dirs: Option<Vec<PathBuf>>,
    checks: Checks,
}
#[derive(Default)]
struct Outcome {
    status: &'static str,
    reset_reason: Option<&'static str>,
    rate_limited: bool,
}

fn target_organization(request: &Value) -> Result<Option<String>, Unavailable> {
    if request["action"] == "claim" {
        return request["write"]["identity"]["organization"]
            .as_str()
            .map(|o| Some(o.to_owned()))
            .ok_or(unavailable());
    }
    Ok(organization_value(&request["expectedSavedOrganization"]))
}
fn organization_value(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        _ => Some("\0".into()),
    }
}

struct DesktopLogin {
    account: String,
    organization: String,
    binding: String,
}
fn desktop_login(request: &Value) -> Result<DesktopLogin, Unavailable> {
    if !cfg!(any(windows, target_os = "macos"))
        || !desktop::valid_profile_id(&request["profile"])
        || desktop::expected_email(&request["expectedEmail"]).is_none()
    {
        return Err(unavailable());
    }
    let organization = target_organization(request)?;
    let is_default = request["isDefault"] == true;
    let home = super::home();
    let root = desktop::resolve_profile_path(
        &request["profile"],
        &request["profileDir"],
        &home,
        is_default,
    )?;
    let (account, cache) = desktop::decrypt_cache(&root)?;
    let now = super::now_ms() as f64;
    let found = desktop::live_login_entries(&account, &cache, organization.as_deref(), now)?;
    let Some(first) = found.first() else {
        return Err(Unavailable::new("needs_sign_in"));
    };
    if desktop::resolve_profile_path(
        &request["profile"],
        &request["profileDir"],
        &home,
        is_default,
    )? != root
    {
        return Err(unavailable());
    }
    Ok(DesktopLogin {
        organization: first.identities[2].clone(),
        binding: desktop::login_binding(&json!(account), &Value::Object(cache)),
        account,
    })
}

struct Login {
    account: String,
    organization: String,
    binding: String,
    desktop: Option<DesktopLogin>,
    code: Option<CodeLogin>,
    code_ambiguous: bool,
}
fn reset_logins(request: &Value, codes: Vec<CodeLogin>) -> Result<Login, Unavailable> {
    let mut organization = organization_value(&request["expectedSavedOrganization"]);
    let mut account: Option<String> = None;
    if request["action"] == "claim" {
        let target = &request["write"]["identity"];
        organization = organization_value(&target["organization"]);
        account = organization_value(&target["account"]);
        if target.get("organization").is_none() || target.get("account").is_none() {
            return Err(unavailable());
        }
    }
    let matches = |a: &str, o: &str| {
        organization.as_deref().is_none_or(|x| x == o) && account.as_deref().is_none_or(|x| x == a)
    };
    let mut seen: Vec<(String, String)> = vec![];
    let codes: Vec<CodeLogin> = codes
        .into_iter()
        .filter(|c| matches(&c.account, &c.organization))
        .filter(|c| {
            let pair = (c.account.clone(), c.organization.clone());
            if seen.contains(&pair) {
                false
            } else {
                seen.push(pair);
                true
            }
        })
        .collect();
    let mut found_desktop = desktop_login(request).ok();
    if let Some(d) = &found_desktop
        && (!matches(&d.account, &d.organization)
            || (!codes.is_empty() && !codes.iter().any(|c| c.account == d.account)))
    {
        found_desktop = None;
    }
    let (account, organization, codes) = if let Some(d) = &found_desktop {
        let same: Vec<CodeLogin> = codes
            .into_iter()
            .filter(|c| c.account == d.account && c.organization == d.organization)
            .collect();
        (d.account.clone(), d.organization.clone(), same)
    } else if codes.len() == 1 {
        (
            codes[0].account.clone(),
            codes[0].organization.clone(),
            codes,
        )
    } else {
        return Err(Unavailable::new(if codes.is_empty() {
            "no_matching_code_login"
        } else {
            "ambiguous_code_login"
        }));
    };
    let code = (codes.len() == 1).then(|| codes[0].clone());
    let binding = match (&found_desktop, &code) {
        (Some(d), Some(c)) => desktop::sha256(&desktop::py_dumps(
            &json!(["claude-reset-login-v2", d.binding, c.binding]),
            false,
        )),
        (Some(d), None) => d.binding.clone(),
        (None, Some(c)) => c.binding.clone(),
        (None, None) => return Err(unavailable()),
    };
    Ok(Login {
        account,
        organization,
        binding,
        desktop: found_desktop,
        code,
        code_ambiguous: codes.len() > 1,
    })
}

fn capture(request: &Value) -> Result<Value, Unavailable> {
    let codes = desktop::code_reset_logins(
        &request["expectedEmail"],
        &super::home(),
        super::now_ms() as f64,
    )?;
    let pinned = match &request["expectedSavedOrganization"] {
        Value::Null | Value::Bool(false) => false,
        Value::String(s) => !s.is_empty(),
        _ => true,
    };
    let (account, organization, binding) = if !codes.is_empty() || pinned {
        let login = reset_logins(request, codes)?;
        (login.account, login.organization, login.binding)
    } else {
        let login = desktop_login(request).map_err(|e| {
            if e.status == "needs_sign_in" {
                Unavailable::new("signed_out")
            } else {
                e
            }
        })?;
        (login.account, login.organization, login.binding)
    };
    Ok(
        json!({"account":account,"organization":organization,"savedLoginBinding":binding,"observedAtMs":super::now_ms()}),
    )
}

async fn collect_desktop(
    request: &Value,
    expected_binding: Option<&str>,
    expected_organization: Option<&str>,
    sink: &mut Vec<Private>,
) -> Outcome {
    let expected = desktop::expected_email(&request["expectedEmail"]);
    let platform_ok = cfg!(any(windows, target_os = "macos"));
    if !desktop::valid_profile_id(&request["profile"]) || expected.is_none() || !platform_ok {
        return Outcome {
            status: "unavailable",
            ..Default::default()
        };
    }
    let expected = expected.unwrap_or_default();
    match collect_desktop_inner(
        request,
        &expected,
        expected_binding,
        expected_organization,
        sink,
    )
    .await
    {
        Ok(()) => Outcome {
            status: "ok",
            ..Default::default()
        },
        Err(e) => Outcome {
            status: match e.status {
                "rate_limited" => "error",
                "identity_unconfirmed" => "unavailable",
                s => s,
            },
            reset_reason: (e.status == "identity_unconfirmed").then_some("identity-unconfirmed"),
            rate_limited: e.status == "rate_limited",
        },
    }
}
async fn collect_desktop_inner(
    request: &Value,
    expected: &str,
    expected_binding: Option<&str>,
    expected_organization: Option<&str>,
    sink: &mut Vec<Private>,
) -> Result<(), Unavailable> {
    let home = super::home();
    let is_default = request["isDefault"] == true;
    let root = desktop::resolve_profile_path(
        &request["profile"],
        &request["profileDir"],
        &home,
        is_default,
    )?;
    let (account, cache) = desktop::decrypt_cache(&root)?;
    let now = super::now_ms() as f64;
    let candidates = desktop::live_login_entries(&account, &cache, expected_organization, now);
    let saved_binding = desktop::login_binding(&json!(account), &Value::Object(cache.clone()));
    if expected_binding.is_some_and(|b| b != saved_binding) {
        return Err(unavailable());
    }
    let candidates = candidates?;
    let checks = Checks {
        desktop: Some(DesktopCheck {
            id: request["profile"].clone(),
            dir: request["profileDir"].clone(),
            is_default,
            root: root.clone(),
            binding: saved_binding.clone(),
        }),
        saved: None,
    };
    let client = client()?;
    let mut forbidden = false;
    for entry in candidates {
        checks.root()?;
        let profile = match client
            .get(http::PROFILE, &entry.token)
            .await
            .map_err(usage_error)
        {
            Ok(p) => p,
            Err(e) if e.status == "forbidden" => {
                forbidden = true;
                continue;
            }
            Err(e) if e.status == "needs_sign_in" => continue,
            Err(e) => return Err(e),
        };
        let (Some(live), Some(org)) = (
            profile["account"].as_object(),
            profile["organization"].as_object(),
        ) else {
            continue;
        };
        let Some(org_id) = org.get("uuid").and_then(Value::as_str) else {
            continue;
        };
        if live.get("email") != Some(&json!(expected))
            || live.get("uuid") != Some(&json!(account))
            || org_id != entry.identities[2]
        {
            continue;
        }
        checks.root()?;
        let observed = super::now_ms();
        checks.login()?;
        let version_dirs = http::cli_version_dirs(&home, Some(&root));
        let user_agent = http::cli_user_agent(&version_dirs);
        let usage = client
            .usage(&entry.token, &user_agent)
            .await
            .map_err(usage_error)?;
        checks.root()?;
        checks.login()?;
        let mut windows = normalize::normalize_windows(&usage);
        windows.extend(normalize::normalize_reset_credits(
            &usage["cedar_ember"],
            super::now_ms() as f64 / 1000.0,
        ));
        windows.extend(normalize::normalize_session_reset_allowance(
            &usage["juniper_tide"],
        ));
        if windows.is_empty() {
            return Err(unavailable());
        }
        checks.root()?;
        sink.push(Private {
            account: account.clone(),
            organization: org_id.to_owned(),
            usage,
            token: entry.token,
            observed_ms: observed,
            saved_binding: Some(saved_binding),
            version_dirs: Some(version_dirs),
            checks,
        });
        return Ok(());
    }
    Err(Unavailable::new(if forbidden {
        "forbidden"
    } else {
        "needs_sign_in"
    }))
}

async fn collect_code(
    login: &CodeLogin,
    request: &Value,
    saved: &str,
    sink: &mut Vec<Private>,
) -> Outcome {
    let checks = Checks {
        desktop: None,
        saved: Some((request.clone(), saved.to_owned())),
    };
    let run = async {
        let expected = desktop::expected_email(&request["expectedEmail"]).ok_or(unavailable())?;
        let client = client()?;
        checks.root()?;
        let profile = client
            .get(http::PROFILE, &login.token)
            .await
            .map_err(usage_error)?;
        let email_ok = profile["account"]["email"].as_str().is_some_and(|e| {
            normalize::py_strip(e).to_lowercase() == normalize::py_strip(&expected).to_lowercase()
        });
        if !profile["account"].is_object()
            || !profile["organization"].is_object()
            || !email_ok
            || profile["account"]["uuid"] != json!(login.account)
            || profile["organization"]["uuid"] != json!(login.organization)
        {
            return Ok::<bool, Unavailable>(false);
        }
        checks.root()?;
        let observed = super::now_ms();
        let version_dirs = http::cli_version_dirs(&super::home(), None);
        let user_agent = http::cli_user_agent(&version_dirs);
        let usage = client
            .usage(&login.token, &user_agent)
            .await
            .map_err(usage_error)?;
        checks.root()?;
        sink.push(Private {
            account: login.account.clone(),
            organization: login.organization.clone(),
            usage,
            token: login.token.clone(),
            observed_ms: observed,
            saved_binding: None,
            version_dirs: Some(version_dirs),
            checks: checks.clone(),
        });
        Ok::<bool, Unavailable>(true)
    };
    match run.await {
        Ok(true) => Outcome {
            status: "ok",
            ..Default::default()
        },
        Ok(false) => Outcome {
            status: "unavailable",
            reset_reason: Some("identity-unconfirmed"),
            ..Default::default()
        },
        Err(e) if e.status == "rate_limited" => Outcome {
            status: "error",
            rate_limited: true,
            ..Default::default()
        },
        Err(e) => match login_reason(e.status) {
            Some(r) => Outcome {
                status: "unavailable",
                reset_reason: Some(r),
                ..Default::default()
            },
            None => Outcome {
                status: if e.status == "needs_sign_in" {
                    "needs_sign_in"
                } else {
                    "unavailable"
                },
                ..Default::default()
            },
        },
    }
}

fn read_refusal(result: &Outcome) -> Value {
    if let Some(r) = result.reset_reason {
        return json!({"unavailable":true,"reason":r});
    }
    if result.rate_limited {
        return json!({"unavailable":true,"reason":"rate-limited"});
    }
    if result.status == "needs_sign_in" {
        return json!({"unavailable":true,"reason":"signed-out"});
    }
    json!({"unavailable":true})
}

pub(crate) async fn reset_host(request: &Value) -> Value {
    let mut started = false;
    let result = run(request, &mut started).await;
    if request["action"] == "claim" && !started {
        return not_sent(&result);
    }
    result
}
const PRE_SEND_REASONS: [&str; 15] = [
    "rate-limited",
    "identity-changed",
    "grant-unavailable",
    "no-weekly-usage",
    "no-fable-usage",
    "refill-windows-unconfirmed",
    "reset-ineligible-surface",
    "reset-ineligible-cli-version",
    "reset-ineligible-config-off",
    "reset-ineligible-tier",
    "reset-ineligible-seat",
    "reset-ineligible-mobile",
    "reset-ineligible-tenure",
    "reset-ineligible-other-experiment",
    "reset-ineligible-other",
];
fn not_sent(result: &Value) -> Value {
    match result["reason"].as_str() {
        Some(r) if LOGIN_REASONS.iter().any(|(_, w)| *w == r) || PRE_SEND_REASONS.contains(&r) => {
            json!({"outcome":"not-sent","reason":r})
        }
        _ => json!({"outcome":"not-sent"}),
    }
}
fn identity_changed() -> Value {
    json!({"outcome":"identity-changed","reason":"identity-changed"})
}
fn grant_unavailable() -> Value {
    json!({"outcome":"unavailable","reason":"grant-unavailable"})
}
fn ambiguous() -> Value {
    json!({"unavailable":true,"outcome":"ambiguous"})
}
fn bridge_unavailable(started: bool) -> Value {
    if started {
        ambiguous()
    } else {
        json!({"unavailable":true})
    }
}
async fn run(request: &Value, started: &mut bool) -> Value {
    if super::keychain_bridge::needed() {
        if let Some(bridged) = super::keychain_bridge::run(request, started) {
            return bridged;
        }
        return bridge_unavailable(*started);
    }
    match host(request, started).await {
        Ok(v) => v,
        Err(e) => match login_reason(e.status) {
            Some(r) => json!({"unavailable":true,"reason":r}),
            None => ambiguous(),
        },
    }
}
async fn host(request: &Value, started: &mut bool) -> Result<Value, Unavailable> {
    let Some(profile) = request.get("profile").filter(|_| request.is_object()) else {
        return Ok(ambiguous());
    };
    if request["action"] == "capture" {
        return capture(request);
    }
    if request.get("expectedEmail").is_none() {
        return Ok(ambiguous());
    }
    let mut captured: Vec<Private> = vec![];
    let codes = desktop::code_reset_logins(
        &request["expectedEmail"],
        &super::home(),
        super::now_ms() as f64,
    )?;
    let result = if codes.is_empty() {
        let organization = target_organization(request).map_err(|_| unavailable());
        let organization = match organization {
            Ok(o) => o,
            Err(_) => return Ok(ambiguous()),
        };
        let binding = request["expectedSavedBinding"].as_str().map(str::to_owned);
        if !request["expectedSavedBinding"].is_null() && binding.is_none() {
            Outcome {
                status: "unavailable",
                ..Default::default()
            }
        } else {
            collect_desktop(
                request,
                binding.as_deref(),
                organization.as_deref(),
                &mut captured,
            )
            .await
        }
    } else {
        let login = reset_logins(request, codes)?;
        if (!request["expectedSavedBinding"].is_null()
            && request["expectedSavedBinding"] != json!(login.binding))
            || (!request["expectedSavedOrganization"].is_null()
                && request["expectedSavedOrganization"] != json!(login.organization))
        {
            return Ok(json!({"unavailable":true}));
        }
        let mut result = Outcome {
            status: "needs_sign_in",
            ..Default::default()
        };
        if let Some(d) = &login.desktop {
            result = collect_desktop(
                request,
                Some(&d.binding),
                Some(&login.organization),
                &mut captured,
            )
            .await;
        }
        if ["needs_sign_in", "forbidden"].contains(&result.status) && captured.is_empty() {
            if login.code_ambiguous {
                return Ok(json!({"unavailable":true,"reason":"ambiguous-code-login"}));
            }
            if let Some(code) = &login.code {
                result = collect_code(code, request, &login.binding, &mut captured).await;
            }
        }
        if captured.len() == 1 {
            captured[0].checks.saved = Some((request.clone(), login.binding.clone()));
            captured[0].saved_binding = Some(login.binding.clone());
        }
        result
    };
    if result.status != "ok" || captured.len() != 1 {
        return Ok(read_refusal(&result));
    }
    let private = captured.remove(0);
    let cedar = &private.usage["cedar_ember"];
    if let Some(reason) = normalize::reset_ineligible_reason(cedar) {
        return Ok(json!({
            "unavailable": true,
            "reason": normalize::reset_ineligible_wire_reason(reason),
        }));
    }
    if !cedar.is_object() || cedar["eligible"] != true || !cedar["grants"].is_array() {
        return Ok(json!({"unavailable":true}));
    }
    let identity = json!({"provider":"claude","account":private.account,"organization":private.organization,
        "profile":profile,"host":request.get("host").cloned().unwrap_or(Value::Null)});
    let binding = desktop::sha256(&desktop::py_dumps(&json!([identity, cedar]), true));
    let windows = normalize::reset_windows(&private.usage);
    let mut expiries = vec![];
    for grant in cedar["grants"].as_array().into_iter().flatten() {
        let raw = if grant.is_object() {
            &grant["ends_at"]
        } else {
            &Value::Null
        };
        let end = normalize::reset_at(raw);
        if !raw.is_null() && end.is_null() {
            return Ok(json!({"unavailable":true}));
        }
        expiries.push(
            normalize::reset_ms(&end)
                .map(Value::from)
                .unwrap_or(Value::Null),
        );
    }
    if request["action"] == "read" {
        private.checks.login()?;
        return Ok(
            json!({"identity":identity,"observedAtMs":private.observed_ms,"savedLoginBinding":private.saved_binding,
            "raw":cedar,"expiries":expiries,"windows":Value::Object(windows),"sourceBinding":binding,
            "accountLabel":request["expectedEmail"]}),
        );
    }
    let write = request.get("write").cloned().unwrap_or_else(|| json!({}));
    let Some(write) = write.as_object() else {
        return Ok(ambiguous());
    };
    let empty = Map::new();
    let body = write
        .get("body")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let body_value = write.get("body").cloned().unwrap_or_else(|| json!({}));
    if !body_value.is_object() && write.contains_key("body") {
        return Ok(ambiguous());
    }
    let keys_ok = body.len() == 3
        && ["program", "grant_id", "request_id"]
            .iter()
            .all(|k| body.contains_key(*k));
    if request["action"] != "claim"
        || !write
            .get("identity")
            .is_some_and(|i| normalize::py_eq(i, &identity))
        || write.get("sourceBinding") != Some(&json!(binding))
        || write.get("method") != Some(&json!("claude.reset_rate_limits"))
        || !keys_ok
        || body.get("program") != Some(&json!("cedar_ember"))
        || !body
            .get("grant_id")
            .and_then(Value::as_str)
            .is_some_and(|g| GRANT_ID.is_match(g))
        || !body
            .get("request_id")
            .and_then(Value::as_str)
            .is_some_and(|r| REQUEST_ID.is_match(r))
    {
        return Ok(identity_changed());
    }
    let matches: Vec<&Value> = cedar["grants"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|g| g.is_object() && g.get("id") == body.get("grant_id"))
        .collect();
    if matches.len() != 1 || matches[0]["usable_now"] != true || matches[0]["paused"] != false {
        return Ok(grant_unavailable());
    }
    let ends: Vec<Option<i64>> = expiries.iter().map(Value::as_i64).collect();
    let live_refusal = match aac_status::reset_inventory::claude(cedar, &ends) {
        Ok(grants) => {
            let granted = body.get("grant_id").and_then(Value::as_str);
            match grants.iter().find(|grant| grant.id.as_deref() == granted) {
                Some(grant) => {
                    aac_status::reset_rules::claude_blocked(&grant.kind, &grant.clears, |key| {
                        windows.get(key).and_then(Value::as_f64)
                    })
                }
                None => Some("refill-windows-unconfirmed"),
            }
        }
        Err(_) => Some("refill-windows-unconfirmed"),
    };
    if let Some(reason) = live_refusal {
        return Ok(json!({"unavailable":true,"reason":reason}));
    }
    if !desktop::is_uuid(&private.organization) {
        return Ok(identity_changed());
    }
    if !desktop::token_ok(&private.token) {
        return Ok(json!({"outcome":"unavailable"}));
    }
    let dirs = match &private.version_dirs {
        Some(d) => d.clone(),
        None => {
            let root = desktop::resolve_profile_path(
                profile,
                &request["profileDir"],
                &super::home(),
                request["isDefault"] == true,
            )
            .map_err(|_| unavailable());
            let Ok(root) = root else {
                return Ok(ambiguous());
            };
            http::cli_version_dirs(&super::home(), Some(&root))
        }
    };
    let user_agent = http::cli_user_agent(&dirs);
    private.checks.root()?;
    private.checks.login()?;
    let payload = desktop::py_dumps(&body_value, false).into_bytes();
    let Some(client) = Client::new(Duration::from_secs(10), Duration::from_secs(8)) else {
        return Ok(ambiguous());
    };
    *started = true;
    match client
        .claim(&private.organization, &private.token, payload, &user_agent)
        .await
    {
        Err(()) => Ok(ambiguous()),
        Ok((status, answer, _)) if (200..300).contains(&status) => Ok(match answer {
            Some(a) => json!({"outcome":normalize::claim_outcome(&a)}),
            None => ambiguous(),
        }),
        Ok((429, _, retry_after)) => Ok(
            json!({"outcome":"rate-limited","retryAfterMs":retry_after.filter(|r| *r != 0).unwrap_or(60) * 1000}),
        ),
        Ok((401 | 403, _, _)) => Ok(json!({"outcome":"signed-out"})),
        Ok(_) => Ok(json!({"outcome":"ambiguous"})),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn bridge_unavailable_before_any_start_is_honest_unavailable() {
        assert_eq!(bridge_unavailable(false), json!({"unavailable":true}));
        assert_eq!(
            bridge_unavailable(true),
            json!({"unavailable":true,"outcome":"ambiguous"})
        );
    }

    #[test]
    fn claim_user_agent_names_the_newest_installed_cli_above_the_floor() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            http::cli_user_agent(&[dir.path().join("missing")]),
            "claude-cli/2.1.325 (external, cli)"
        );
        for name in ["2.1.300", "2.2.1", "10.0.0.1", "notes", "2.10.3"] {
            std::fs::create_dir_all(dir.path().join(name)).unwrap();
        }
        assert_eq!(
            http::cli_user_agent(&[dir.path().to_path_buf()]),
            "claude-cli/2.10.3 (external, cli)"
        );
    }

    #[test]
    fn a_pre_send_refusal_keeps_its_specific_reason_or_none() {
        for (before_send, reason) in [
            (
                json!({"unavailable":true,"reason":"signed-out"}),
                json!("signed-out"),
            ),
            (
                json!({"unavailable":true,"reason":"rate-limited"}),
                json!("rate-limited"),
            ),
            (
                json!({"unavailable":true,"reason":"identity-unconfirmed"}),
                json!("identity-unconfirmed"),
            ),
            (
                json!({"unavailable":true,"reason":"no-matching-code-login"}),
                json!("no-matching-code-login"),
            ),
            (
                json!({"unavailable":true,"reason":"ambiguous-code-login"}),
                json!("ambiguous-code-login"),
            ),
            (identity_changed(), json!("identity-changed")),
            (grant_unavailable(), json!("grant-unavailable")),
            (
                json!({"unavailable":true,"reason":"reset-ineligible-surface"}),
                json!("reset-ineligible-surface"),
            ),
            (
                json!({"unavailable":true,"reason":"reset-ineligible-cli-version"}),
                json!("reset-ineligible-cli-version"),
            ),
            (json!({"outcome":"unavailable"}), Value::Null),
            (json!({"unavailable":true}), Value::Null),
            (ambiguous(), Value::Null),
            (
                json!({"unavailable":true,"reason":"provider text"}),
                Value::Null,
            ),
        ] {
            let answer = not_sent(&before_send);
            assert_eq!(answer["outcome"], "not-sent", "{before_send}");
            assert_eq!(answer["reason"], reason, "{before_send}");
            assert_eq!(
                answer.as_object().unwrap().len(),
                1 + usize::from(!reason.is_null())
            );
        }
    }

    #[test]
    fn a_forbidden_usage_reply_after_a_verified_profile_is_never_signed_out() {
        let forbidden = usage_error(HttpError {
            status: Some(403),
            retry_after: None,
            invalid: false,
        });
        assert_eq!(forbidden.status, "forbidden");
        assert_eq!(
            read_refusal(&Outcome {
                status: forbidden.status,
                ..Default::default()
            }),
            json!({"unavailable":true})
        );
        let unauthorized = usage_error(HttpError {
            status: Some(401),
            retry_after: None,
            invalid: false,
        });
        assert_eq!(
            read_refusal(&Outcome {
                status: unauthorized.status,
                ..Default::default()
            }),
            json!({"unavailable":true,"reason":"signed-out"})
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_claim_that_never_reaches_the_provider_is_not_sent() {
        let request = json!({"action":"claim","profile":"work","expectedEmail":"user@example.test","host":"windows:x",
            "write":{"identity":{"provider":"claude","account":"a","organization":"o","profile":"work","host":"windows:x"}}});
        assert_eq!(reset_host(&request).await, json!({"outcome":"not-sent"}));
        let read = json!({"action":"read","profile":"work","expectedEmail":"user@example.test","host":"windows:x"});
        assert_eq!(reset_host(&read).await["unavailable"], true);
        assert_eq!(
            reset_host(&json!({"action":"read"})).await,
            json!({"unavailable":true,"outcome":"ambiguous"})
        );
    }

    struct HostTestGuards;
    impl Drop for HostTestGuards {
        fn drop(&mut self) {
            super::super::TEST_HOME.with(|h| *h.borrow_mut() = None);
            http::TEST_ORIGIN.with(|o| *o.borrow_mut() = None);
        }
    }

    fn header_value(request: &str, name: &str) -> Option<String> {
        let prefix = format!("{}:", name.to_ascii_lowercase());
        request.lines().find_map(|line| {
            let trimmed = line.trim_end_matches('\r');
            let lower = trimmed.to_ascii_lowercase();
            lower
                .strip_prefix(&prefix)
                .map(|_| trimmed[prefix.len()..].trim().to_owned())
        })
    }

    fn host_code_fixture(version: Option<&str>) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::write(
            home.join(".claude.json"),
            json!({"oauthAccount":{
                "accountUuid":"11111111-1111-1111-1111-111111111111",
                "organizationUuid":"33333333-3333-3333-3333-333333333333",
                "emailAddress":"user@example.test"
            }})
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            home.join(".claude/.credentials.json"),
            json!({"claudeAiOauth":{
                "accessToken":"synthetic-token",
                "expiresAt":9_000_000_000_000_i64,
                "scopes":["user:profile"]
            }})
            .to_string(),
        )
        .unwrap();
        if let Some(ver) = version {
            std::fs::create_dir_all(home.join(".local/share/claude/versions").join(ver)).unwrap();
        }
        dir
    }

    fn mock_oauth_server(
        count: usize,
        respond: impl Fn(&str) -> (&'static str, String) + Send + 'static,
    ) -> (String, std::thread::JoinHandle<Vec<String>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let worker = std::thread::spawn(move || {
            listener.set_nonblocking(true).unwrap();
            let deadline = std::time::Instant::now() + Duration::from_secs(30);
            let mut seen = vec![];
            for _ in 0..count {
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(_) if std::time::Instant::now() < deadline => {
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        Err(_) => return seen,
                    }
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(30)))
                    .unwrap();
                let mut input = vec![0; 8192];
                let size = stream.read(&mut input).unwrap();
                let raw = String::from_utf8_lossy(&input[..size]).into_owned();
                let (status, body) = respond(&raw);
                seen.push(raw);
                let reply = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(reply.as_bytes()).unwrap();
            }
            seen
        });
        (format!("http://{addr}"), worker)
    }

    #[tokio::test]
    async fn host_reset_read_sends_claude_code_client_name_and_returns_grants() {
        let dir = host_code_fixture(Some("2.1.334"));
        let profile = json!({
            "account":{"uuid":"11111111-1111-1111-1111-111111111111","email":"user@example.test"},
            "organization":{"uuid":"33333333-3333-3333-3333-333333333333"}
        })
        .to_string();
        let (origin, worker) = mock_oauth_server(2, move |req| {
            let line = req.lines().next().unwrap_or("");
            if line.starts_with("GET /api/oauth/profile ") {
                ("200 OK", profile.clone())
            } else {
                let ua = header_value(req, "user-agent").unwrap_or_default();
                let cedar = if ua == "claude-cli/2.1.334 (external, cli)" {
                    json!({"eligible":true,"grants":[{"id":"g1","resets_left":1,"resets_total":1,"paused":false,"usable_now":true,"clears":["seven_day"]}]})
                } else {
                    json!({"eligible":false,"ineligible_reason":"surface","grants":[]})
                };
                (
                    "200 OK",
                    json!({"seven_day":{"utilization":10,"resets_at":"2026-12-10T20:00:00Z"},"cedar_ember":cedar}).to_string(),
                )
            }
        });
        super::super::TEST_HOME.with(|h| *h.borrow_mut() = Some(dir.path().to_path_buf()));
        http::TEST_ORIGIN.with(|o| *o.borrow_mut() = Some(origin));
        let _guards = HostTestGuards;
        let read = json!({"action":"read","profile":"work","expectedEmail":"user@example.test","host":"windows:x"});
        let out = reset_host(&read).await;
        let requests = worker.join().unwrap();
        assert!(out.get("unavailable").is_none(), "{out}");
        assert_eq!(out["raw"]["eligible"], true);
        assert_eq!(out["raw"]["grants"][0]["id"], "g1");
        assert_eq!(
            header_value(&requests[0], "user-agent").as_deref(),
            Some("CCS-ReadOnly-Usage/1.0")
        );
        assert_eq!(
            header_value(&requests[1], "user-agent").as_deref(),
            Some("claude-cli/2.1.334 (external, cli)")
        );
    }

    #[tokio::test]
    async fn host_reset_read_carries_allowlisted_ineligible_reason_and_never_raw_text() {
        let dir = host_code_fixture(Some("2.1.334"));
        let profile = json!({
            "account":{"uuid":"11111111-1111-1111-1111-111111111111","email":"user@example.test"},
            "organization":{"uuid":"33333333-3333-3333-3333-333333333333"}
        })
        .to_string();
        for (raw_reason, expected) in [
            (
                Some("surface"),
                json!({"unavailable":true,"reason":"reset-ineligible-surface"}),
            ),
            (
                Some("cli_version"),
                json!({"unavailable":true,"reason":"reset-ineligible-cli-version"}),
            ),
            (
                Some("secret_provider_msg"),
                json!({"unavailable":true,"reason":"reset-ineligible-other"}),
            ),
            (None, json!({"unavailable":true})),
        ] {
            let profile_reply = profile.clone();
            let usage_reply = match raw_reason {
                Some(reason) => json!({
                    "seven_day":{"utilization":10,"resets_at":"2026-12-10T20:00:00Z"},
                    "cedar_ember":{"eligible":false,"ineligible_reason":reason,"grants":[]}
                }),
                None => json!({"seven_day":{"utilization":10,"resets_at":"2026-12-10T20:00:00Z"}}),
            }
            .to_string();
            let (origin, worker) = mock_oauth_server(2, move |req| {
                if req.starts_with("GET /api/oauth/profile ") {
                    ("200 OK", profile_reply.clone())
                } else {
                    ("200 OK", usage_reply.clone())
                }
            });
            super::super::TEST_HOME.with(|h| *h.borrow_mut() = Some(dir.path().to_path_buf()));
            http::TEST_ORIGIN.with(|o| *o.borrow_mut() = Some(origin));
            let _guards = HostTestGuards;
            let read = json!({"action":"read","profile":"work","expectedEmail":"user@example.test","host":"windows:x"});
            let out = reset_host(&read).await;
            worker.join().unwrap();
            assert_eq!(out, expected, "raw={raw_reason:?}");
            assert!(!out.to_string().contains("secret_provider_msg"));
        }
    }

    fn live_claim_fixture(
        kind: &str,
        seven_day: Option<f64>,
        fable: Option<f64>,
        missing_week: bool,
        invalid_inventory: bool,
        claim_requests: usize,
    ) -> (
        tempfile::TempDir,
        String,
        Value,
        std::thread::JoinHandle<Vec<String>>,
    ) {
        let dir = host_code_fixture(Some("2.1.334"));
        let profile = json!({
            "account":{"uuid":"11111111-1111-1111-1111-111111111111","email":"user@example.test"},
            "organization":{"uuid":"33333333-3333-3333-3333-333333333333"}
        });
        let mut grant = match kind {
            "session" => json!({"id":"g1","type":"session","clears":["five_hour"],
                "resets_left":1,"resets_total":1,"paused":false,"usable_now":true}),
            "weekly" => json!({"id":"g1","type":"weekly","clears":["seven_day"],
                "resets_left":1,"resets_total":1,"paused":false,"usable_now":true}),
            "full" => json!({"id":"g1","type":"full","clears":["five_hour","seven_day"],
                "resets_left":1,"resets_total":1,"paused":false,"usable_now":true}),
            _ => json!({"id":"g1","type":"fable","clears":["seven_day_overage_included"],
                "resets_left":1,"resets_total":1,"paused":false,"usable_now":true}),
        };
        if invalid_inventory {
            grant["clears"] = json!(["not-valid"]);
        }
        let cedar = json!({"eligible":true,"grants":[grant]});
        let mut usage = json!({"cedar_ember": cedar});
        if !missing_week {
            usage["seven_day"] = json!({
                "utilization": seven_day.map_or(Value::Null, |n| json!(n)),
                "resets_at": "2026-12-10T20:00:00Z"
            });
        }
        if kind == "session" {
            usage["five_hour"] = json!({
                "utilization": 5.0,
                "resets_at": "2026-12-10T20:00:00Z"
            });
        }
        if let Some(fable) = fable {
            usage["seven_day_overage_included"] = json!({
                "utilization": fable,
                "resets_at": "2026-12-10T20:00:00Z"
            });
        }
        let usage_text = usage.to_string();
        let profile_text = profile.to_string();
        let (origin, worker) = mock_oauth_server(2 + claim_requests, move |req| {
            let line = req.lines().next().unwrap_or("");
            if line.starts_with("GET /api/oauth/profile ") {
                ("200 OK", profile_text.clone())
            } else if line.starts_with("GET /api/oauth/usage?") {
                ("200 OK", usage_text.clone())
            } else {
                ("200 OK", json!({"result":"reset"}).to_string())
            }
        });
        let identity = json!({
            "provider":"claude",
            "account":"11111111-1111-1111-1111-111111111111",
            "organization":"33333333-3333-3333-3333-333333333333",
            "profile":"work",
            "host":"windows:x"
        });
        let binding = desktop::sha256(&desktop::py_dumps(&json!([&identity, &cedar]), true));
        let request = json!({
            "action":"claim","profile":"work","expectedEmail":"user@example.test","host":"windows:x",
            "write":{
                "identity": identity,
                "sourceBinding": binding,
                "method": "claude.reset_rate_limits",
                "body": {"program":"cedar_ember","grant_id":"g1","request_id":"req-1"}
            }
        });
        (dir, origin, request, worker)
    }

    #[tokio::test]
    async fn a_claim_refuses_when_live_usage_has_nothing_to_reset() {
        for (kind, weekly, fable, missing_week, invalid_inventory, expected) in [
            (
                "weekly",
                None,
                None,
                false,
                false,
                "refill-windows-unconfirmed",
            ),
            (
                "weekly",
                Some(100.0),
                None,
                true,
                false,
                "refill-windows-unconfirmed",
            ),
            (
                "full",
                None,
                None,
                false,
                false,
                "refill-windows-unconfirmed",
            ),
            (
                "full",
                Some(100.0),
                None,
                true,
                false,
                "refill-windows-unconfirmed",
            ),
            (
                "fable",
                None,
                Some(50.0),
                false,
                false,
                "refill-windows-unconfirmed",
            ),
            (
                "fable",
                Some(100.0),
                Some(50.0),
                true,
                false,
                "refill-windows-unconfirmed",
            ),
            ("weekly", Some(0.0), None, false, false, "no-weekly-usage"),
            ("full", Some(0.0), None, false, false, "no-weekly-usage"),
            (
                "fable",
                Some(0.0),
                Some(50.0),
                false,
                false,
                "no-weekly-usage",
            ),
            (
                "fable",
                Some(50.0),
                Some(0.0),
                false,
                false,
                "no-fable-usage",
            ),
            (
                "weekly",
                Some(100.0),
                None,
                false,
                true,
                "refill-windows-unconfirmed",
            ),
        ] {
            let (dir, origin, request, worker) =
                live_claim_fixture(kind, weekly, fable, missing_week, invalid_inventory, 0);
            super::super::TEST_HOME.with(|h| *h.borrow_mut() = Some(dir.path().to_path_buf()));
            http::TEST_ORIGIN.with(|o| *o.borrow_mut() = Some(origin));
            let _guards = HostTestGuards;
            let out = reset_host(&request).await;
            let requests = worker.join().unwrap();
            assert_eq!(
                out,
                json!({"outcome":"not-sent","reason":expected}),
                "{kind}: {out}"
            );
            assert_eq!(requests.len(), 2, "{kind}: {requests:?}");
            assert!(
                requests.iter().all(|r| r.starts_with("GET ")),
                "{kind}: {requests:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_claim_with_live_usage_still_reaches_the_provider() {
        for (kind, weekly, fable) in [
            ("weekly", Some(1.0), None),
            ("full", Some(1.0), None),
            ("fable", Some(1.0), Some(50.0)),
            ("session", Some(0.0), None),
        ] {
            let (dir, origin, request, worker) =
                live_claim_fixture(kind, weekly, fable, false, false, 1);
            super::super::TEST_HOME.with(|h| *h.borrow_mut() = Some(dir.path().to_path_buf()));
            http::TEST_ORIGIN.with(|o| *o.borrow_mut() = Some(origin));
            let _guards = HostTestGuards;
            let out = reset_host(&request).await;
            let requests = worker.join().unwrap();
            assert_eq!(out, json!({"outcome":"reset"}), "{kind}: {out}");
            assert_eq!(requests.len(), 3, "{kind}: {requests:?}");
            assert!(
                requests[2].starts_with(
                    "POST /api/organizations/33333333-3333-3333-3333-333333333333/reset_rate_limits "
                ),
                "{kind}: {requests:?}"
            );
        }
    }
}
