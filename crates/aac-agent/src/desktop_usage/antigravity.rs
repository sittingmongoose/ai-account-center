//! Antigravity desktop usage through the agy CLI alone. Google is never called:
//! limits come from `agy usage`, and the credential is discovered locally.
use crate::desktop_usage::{
    AGY_REQUIRED_BUDGET_SECONDS, Credential, DesktopEnv, UsageError, helpers::from_internal_cred,
};
use crate::failover_additional::{
    desktop::{
        self, ReadTracker, antigravity_service_label, credential_from_omp, jwt_claims,
        normalize_antigravity, now_unix_secs, parse_iso_utc_strict, read_json_file, reset_at,
        secret,
    },
    sqlite,
};
use serde_json::{Value, json};
use std::{path::Path, time::Instant};

/// Discover Antigravity credentials from native consumer file or OMP `agent.db`.
pub fn antigravity_credentials(home: &Path, tracker: &mut ReadTracker) -> Option<Credential> {
    let path = home.join(".gemini/antigravity-cli/antigravity-oauth-token");
    if let Some(value) = read_json_file(&path, tracker)
        && value.get("auth_method").and_then(Value::as_str) == Some("consumer")
        && let Some(token) = value.get("token").and_then(Value::as_object)
        && let Some(access) = token.get("access_token").and_then(secret)
    {
        let id_tok = value.get("id_token").and_then(Value::as_str).unwrap_or("");
        let claims = jwt_claims(id_tok);
        let expiry = token
            .get("expiry")
            .and_then(reset_at)
            .and_then(|iso| parse_iso_utc_strict(&iso))
            .map(|dt| (dt.timestamp() as f64) * 1000.0);
        let refresh = token
            .get("refresh_token")
            .and_then(secret)
            .unwrap_or_default();
        return Some(Credential {
            access,
            source: "Antigravity CLI".to_owned(),
            refresh,
            expires: expiry,
            email: claims.get("email").and_then(desktop::email),
            project: None,
            plan: None,
            google_client: Some("consumer".to_owned()),
        });
    }
    for row in sqlite::omp_desktop_oauth_rows(home, "google-antigravity", tracker) {
        if let Some(cred) = credential_from_omp("antigravity", &row) {
            return Some(from_internal_cred(cred));
        }
    }
    None
}

/// Fetch Antigravity quota by running `agy usage` (`desktop_usage.fetch_antigravity`).
pub async fn fetch_antigravity(
    credential: &Credential,
    result: &mut Value,
    home: &Path,
    env: &DesktopEnv<'_>,
) -> Result<(), UsageError> {
    let started = Instant::now();
    let home_owned = home.to_path_buf();
    let bin_owned = env.agy_binary.clone();
    let access_owned = credential.access.clone();
    let expiry_ms = credential
        .expires
        .filter(|v| v.is_finite())
        .map(|v| v as i64);
    let now_ms = (now_unix_secs(env.now_secs) * 1000.0) as i64;
    let timeout_ms = crate::agy_usage::remaining_timeout_ms(
        AGY_REQUIRED_BUDGET_SECONDS,
        started.elapsed().as_secs_f64(),
    );
    let outcome = tokio::task::spawn_blocking(move || {
        crate::agy_usage::run_agy_usage_for_home(
            &home_owned,
            bin_owned.as_deref(),
            &access_owned,
            expiry_ms,
            now_ms,
            timeout_ms,
        )
    })
    .await
    .unwrap_or(crate::agy_usage::AgyUsageOutcome::Unavailable);

    use crate::agy_usage::AgyUsageOutcome as Outcome;
    match outcome {
        Outcome::Ok { summary } | Outcome::Empty { summary } => {
            let windows = antigravity_service_label(normalize_antigravity(&summary), "cli");
            result["windows"] = Value::Array(windows);
            result["quotaMethod"] = json!(crate::agy_usage::METHOD_AGY_USAGE);
            Ok(())
        }
        Outcome::NoQuotaPlan => Err(UsageError::new(
            "unavailable",
            "The signed-in Antigravity account reports no quota plan.",
        )),
        Outcome::NotSignedIn => Err(UsageError::new(
            "needs_sign_in",
            "The saved Antigravity account needs a renewed sign-in.",
        )),
        Outcome::UnsupportedVersion => Err(UsageError::new(
            "unavailable",
            "The installed agy is too old to report Antigravity usage.",
        )),
        Outcome::UnsupportedPlatform => Err(UsageError::new(
            "unavailable",
            "Antigravity usage through agy is only supported on Linux.",
        )),
        Outcome::Timeout => Err(UsageError::new(
            "unavailable",
            "The agy usage read timed out.",
        )),
        Outcome::UnsafeBinary
        | Outcome::StagingUnavailable
        | Outcome::InvalidOutput
        | Outcome::OversizedOutput
        | Outcome::Unavailable => Err(UsageError::new(
            "unavailable",
            "The agy usage read could not be completed.",
        )),
    }
}
