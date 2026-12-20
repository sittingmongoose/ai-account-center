use super::desktop::MAX_BYTES;
use regex::Regex;
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::LazyLock,
    time::{Duration, Instant},
};

const ORIGIN: &str = "https://api.anthropic.com";
pub(crate) const PROFILE: &str = "/api/oauth/profile";
pub(crate) const USAGE: &str = "/api/oauth/usage?cedar_ember=1&at_wall=1";
const TOKEN_ORIGIN: &str = "https://platform.claude.com";
const TOKEN_ROUTE: &str = "/v1/oauth/token";
pub(crate) const CLAUDE_CODE_CLIENT_ID: &str = "9d1c250a-e61b-44d9-88aa-309b3274a973";
const READ_ONLY_USER_AGENT: &str = "CCS-ReadOnly-Usage/1.0";
const CLI_FLOOR: (u32, u32, u32) = (2, 1, 325);
static CLI_VERSION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A(\d{1,4})\.(\d{1,4})\.(\d{1,6})\z").expect("version"));

pub(crate) fn cli_version_dirs(home: &Path, profile_root: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = vec![home.join(".local/share/claude/versions")];
    if let Some(root) = profile_root {
        dirs.push(root.join("claude-code"));
    }
    dirs
}

pub(crate) fn cli_user_agent(dirs: &[PathBuf]) -> String {
    let mut best = CLI_FLOOR;
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.take(256).flatten() {
            let name = entry.file_name();
            let Some(c) = name.to_str().and_then(|n| CLI_VERSION.captures(n)) else {
                continue;
            };
            let v = (
                c[1].parse().unwrap_or(0),
                c[2].parse().unwrap_or(0),
                c[3].parse().unwrap_or(0),
            );
            best = best.max(v);
        }
    }
    format!(
        "claude-cli/{}.{}.{} (external, cli)",
        best.0, best.1, best.2
    )
}

pub(crate) fn prepaid_route(organization: &str) -> Option<String> {
    super::desktop::is_uuid(organization)
        .then(|| format!("/api/oauth/organizations/{organization}/prepaid/credits"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HttpError {
    pub status: Option<u16>,
    pub retry_after: Option<i64>,
    pub invalid: bool,
}
impl HttpError {
    fn transport() -> Self {
        Self {
            status: None,
            retry_after: None,
            invalid: false,
        }
    }
}

pub(crate) fn retry_after(value: Option<&str>, now_ms: i64) -> Option<i64> {
    let value = value.filter(|v| v.len() <= 128)?;
    let trimmed = super::normalize::py_strip(value);
    let seconds = if !trimmed.is_empty() && trimmed.bytes().all(|b| b.is_ascii_digit()) {
        let digits = trimmed.trim_start_matches('0');
        if digits.len() > 6 {
            86400
        } else {
            digits.parse::<i64>().unwrap_or(0)
        }
    } else {
        let at = chrono::DateTime::parse_from_rfc2822(value)
            .ok()?
            .timestamp_millis();
        ((at - now_ms) as f64 / 1000.0).ceil() as i64
    };
    Some(seconds.clamp(0, 86400))
}

#[cfg(test)]
thread_local! {
    pub(crate) static TEST_ORIGIN: std::cell::RefCell<Option<String>> =
        const { std::cell::RefCell::new(None) };
}

pub(crate) struct Client {
    client: reqwest::Client,
    deadline: Instant,
    per_request: Duration,
    origin: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RefreshError {
    pub status: Option<u16>,
    pub retry_after: Option<i64>,
    pub invalid_grant: bool,
}
impl RefreshError {
    fn transport() -> Self {
        Self {
            status: None,
            retry_after: None,
            invalid_grant: false,
        }
    }
}

impl Client {
    pub(crate) fn new(total: Duration, per_request: Duration) -> Option<Self> {
        Some(Self {
            client: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .ok()?,
            deadline: Instant::now() + total,
            per_request,
            #[cfg(test)]
            origin: TEST_ORIGIN
                .with(|o| o.borrow().clone())
                .unwrap_or_else(|| ORIGIN.into()),
            #[cfg(not(test))]
            origin: ORIGIN.into(),
        })
    }
    fn remaining(&self) -> Option<Duration> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        (!left.is_zero()).then_some(left)
    }
    fn allowed(route: &str) -> bool {
        route == PROFILE
    }
    async fn body(&self, mut response: reqwest::Response) -> Result<Vec<u8>, HttpError> {
        let mut bytes = Vec::new();
        loop {
            if Instant::now() >= self.deadline {
                return Err(HttpError::transport());
            }
            let Some(chunk) = response.chunk().await.map_err(|_| HttpError::transport())? else {
                return Ok(bytes);
            };
            if bytes.len() + chunk.len() > MAX_BYTES {
                return Err(HttpError {
                    status: Some(200),
                    retry_after: None,
                    invalid: true,
                });
            }
            bytes.extend_from_slice(&chunk);
        }
    }
    pub(crate) async fn get(&self, route: &str, token: &str) -> Result<Value, HttpError> {
        if !Self::allowed(route) {
            return Err(HttpError::transport());
        }
        self.send(route, token, None, READ_ONLY_USER_AGENT).await
    }
    pub(crate) async fn usage(&self, token: &str, user_agent: &str) -> Result<Value, HttpError> {
        self.send(USAGE, token, None, user_agent).await
    }
    pub(crate) async fn refresh_token(
        &self,
        refresh_token: &str,
        client_id: &str,
    ) -> Result<Value, RefreshError> {
        #[cfg(test)]
        let origin = TEST_ORIGIN
            .with(|o| o.borrow().clone())
            .unwrap_or_else(|| TOKEN_ORIGIN.into());
        #[cfg(not(test))]
        let origin = TOKEN_ORIGIN;
        let Some(remaining) = self.remaining() else {
            return Err(RefreshError::transport());
        };
        let form = [
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
            ("client_id", client_id),
        ];
        let response = self
            .client
            .post(format!("{origin}{TOKEN_ROUTE}"))
            .timeout(remaining.min(self.per_request))
            .header("User-Agent", READ_ONLY_USER_AGENT)
            .header("Accept", "application/json")
            .form(&form)
            .send()
            .await
            .map_err(|_| RefreshError::transport())?;
        let status = response.status().as_u16();
        let retry = retry_after(
            response
                .headers()
                .get("Retry-After")
                .and_then(|h| h.to_str().ok()),
            aac_core::UtcMs::now().map(|t| t.get() as i64).unwrap_or(0),
        );
        let bytes = self.body(response).await.map_err(|e| RefreshError {
            status: e.status,
            retry_after: e.retry_after,
            invalid_grant: false,
        })?;
        let parsed: Option<Value> = serde_json::from_slice::<Value>(&bytes)
            .ok()
            .filter(|v| v.is_object());
        if !(200..300).contains(&status) {
            let invalid_grant = parsed.as_ref().is_some_and(|v| {
                v["error"]
                    .as_str()
                    .is_some_and(|e| e.contains("invalid_grant"))
                    || v["error"]["type"]
                        .as_str()
                        .is_some_and(|e| e.contains("invalid_grant"))
            });
            return Err(RefreshError {
                status: Some(status),
                retry_after: retry,
                invalid_grant,
            });
        }
        match parsed {
            Some(v) => Ok(v),
            None => Err(RefreshError {
                status: Some(status),
                retry_after: None,
                invalid_grant: false,
            }),
        }
    }
    pub(crate) async fn prepaid(
        &self,
        organization: &str,
        token: &str,
    ) -> Result<Value, HttpError> {
        let Some(route) = prepaid_route(organization) else {
            return Err(HttpError::transport());
        };
        self.send(&route, token, Some(organization), READ_ONLY_USER_AGENT)
            .await
    }
    async fn send(
        &self,
        route: &str,
        token: &str,
        organization: Option<&str>,
        user_agent: &str,
    ) -> Result<Value, HttpError> {
        let Some(remaining) = self.remaining() else {
            return Err(HttpError::transport());
        };
        let mut request = self
            .client
            .get(format!("{}{route}", self.origin))
            .timeout(remaining.min(self.per_request))
            .header("Authorization", format!("Bearer {token}"))
            .header("anthropic-beta", "oauth-2025-04-20")
            .header("User-Agent", user_agent)
            .header("Accept", "application/json");
        if let Some(organization) = organization {
            request = request.header("x-organization-uuid", organization);
        }
        let response = request.send().await.map_err(|_| HttpError::transport())?;
        let status = response.status().as_u16();
        let retry = retry_after(
            response
                .headers()
                .get("Retry-After")
                .and_then(|h| h.to_str().ok()),
            aac_core::UtcMs::now().map(|t| t.get() as i64).unwrap_or(0),
        );
        if !(200..300).contains(&status) {
            return Err(HttpError {
                status: Some(status),
                retry_after: retry,
                invalid: false,
            });
        }
        let bytes = self.body(response).await?;
        match serde_json::from_slice::<Value>(&bytes) {
            Ok(v) if v.is_object() => Ok(v),
            _ => Err(HttpError {
                status: Some(status),
                retry_after: None,
                invalid: true,
            }),
        }
    }
    pub(crate) async fn claim(
        &self,
        organization: &str,
        token: &str,
        body: Vec<u8>,
        user_agent: &str,
    ) -> Result<(u16, Option<Value>, Option<i64>), ()> {
        if !super::desktop::is_uuid(organization) {
            return Err(());
        }
        let response = self
            .client
            .post(format!(
                "{}/api/organizations/{organization}/reset_rate_limits",
                self.origin
            ))
            .timeout(Duration::from_secs(8))
            .header("Authorization", format!("Bearer {token}"))
            .header("anthropic-beta", "oauth-2025-04-20")
            .header("Content-Type", "application/json")
            .header("Accept", "application/json")
            .header("User-Agent", user_agent)
            .body(body)
            .send()
            .await
            .map_err(|_| ())?;
        let status = response.status().as_u16();
        let retry = retry_after(
            response
                .headers()
                .get("Retry-After")
                .and_then(|h| h.to_str().ok()),
            aac_core::UtcMs::now().map(|t| t.get() as i64).unwrap_or(0),
        );
        if !(200..300).contains(&status) {
            return Ok((status, None, retry));
        }
        let mut response = response;
        let mut bytes = vec![];
        while let Some(chunk) = response.chunk().await.map_err(|_| ())? {
            if bytes.len() + chunk.len() > MAX_BYTES {
                return Ok((status, None, None));
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok((status, serde_json::from_slice(&bytes).ok(), None))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn prepaid_route_takes_only_a_canonical_organization() {
        assert_eq!(
            prepaid_route("33333333-3333-3333-3333-333333333333").as_deref(),
            Some("/api/oauth/organizations/33333333-3333-3333-3333-333333333333/prepaid/credits")
        );
        for bad in [
            "",
            "../profile",
            "33333333-3333-3333-3333-33333333333g",
            "x/../y",
        ] {
            assert_eq!(prepaid_route(bad), None, "{bad}");
        }
    }

    #[test]
    fn retry_after_is_bounded() {
        assert_eq!(retry_after(Some("30"), 0), Some(30));
        assert_eq!(retry_after(Some(" 999999999 "), 0), Some(86400));
        assert_eq!(retry_after(Some("soon"), 0), None);
        assert_eq!(retry_after(None, 0), None);
        let at = chrono::DateTime::parse_from_rfc2822("Thu, 26 Nov 2026 20:00:00 GMT")
            .unwrap()
            .timestamp_millis();
        assert_eq!(
            retry_after(Some("Thu, 26 Nov 2026 20:00:00 GMT"), at - 90_500),
            Some(91)
        );
        assert_eq!(
            retry_after(Some("Thu, 26 Nov 2026 20:00:00 GMT"), at + 5),
            Some(0)
        );
    }

    #[test]
    fn cli_user_agent_reads_installed_versions_with_floor_across_dirs() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let root = dir.path().join("desktop-profile");
        let dirs = cli_version_dirs(&home, Some(&root));
        assert_eq!(cli_user_agent(&dirs), "claude-cli/2.1.325 (external, cli)");
        std::fs::create_dir_all(home.join(".local/share/claude/versions/2.1.334")).unwrap();
        assert_eq!(cli_user_agent(&dirs), "claude-cli/2.1.334 (external, cli)");
        std::fs::create_dir_all(root.join("claude-code/2.1.340")).unwrap();
        assert_eq!(cli_user_agent(&dirs), "claude-cli/2.1.340 (external, cli)");
    }
}
