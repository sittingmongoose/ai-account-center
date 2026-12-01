//! T3 management facade backed only by published dashboard-cache rows.
mod projection;

use super::{
    Dashboard, PublicPeer, Reply, decode_component, error, header, response,
    routes::limits::{Limits, limited},
    set_header,
    storage::{is_hex, now, sha},
};
use aac_files::read::{Ancestors, Mode, Read, ReadPolicy};
use axum::{
    body::{Body, to_bytes},
    extract::Request,
    http::{HeaderMap, Method, StatusCode},
};
use projection::{Account, CLAUDE, CODEX, CREDITS};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;

const MOUNT: &str = "/v0/management";
pub(super) const KEY_FILE: &str = "auth/usage-hub-key.json";
const CACHE_LIMIT: u64 = 4 * 1024 * 1024;
#[derive(Clone, Default)]
/// Latest projection of the Mac and Windows dashboard cache, shared with the public router.
pub struct HubCache {
    accounts: Arc<RwLock<Arc<Vec<Account>>>>,
    collection_disabled: bool,
}

impl HubCache {
    pub(super) fn for_collection(enabled: bool) -> Self {
        Self {
            collection_disabled: !enabled,
            ..Self::default()
        }
    }

    /// Replaces the cached T3 answers from the existing dashboard snapshots in Mac, Windows order.
    /// Producers supply the public dashboard DTOs after applying their usual reset-time pass.
    pub fn publish_dashboard_cache(&self, dashboards: &[Value]) {
        let next = Arc::new(projection::project(dashboards));
        if let Ok(mut cache) = self.accounts.write() {
            *cache = next;
        }
    }

    fn accounts(&self) -> Arc<Vec<Account>> {
        self.accounts
            .read()
            .map_or_else(|_| Arc::default(), |accounts| accounts.clone())
    }
}

struct SnapshotFeed {
    path: PathBuf,
    next_poll: Mutex<Option<Instant>>,
}

impl SnapshotFeed {
    fn refresh(&self, cache: &HubCache) {
        let Ok(mut next_poll) = self.next_poll.lock() else {
            return;
        };
        let now = Instant::now();
        if next_poll.is_some_and(|next| now < next) {
            return;
        }
        *next_poll = Some(now + Duration::from_secs(5));
        if let Some(dashboards) = Self::read(&self.path) {
            cache.publish_dashboard_cache(&dashboards);
        }
    }

    fn read(path: &std::path::Path) -> Option<Vec<Value>> {
        let parent = path.parent()?;
        let policy = ReadPolicy::capped(CACHE_LIMIT)
            .ancestors(Ancestors::NoLinkBelow(parent))
            .mode(Mode::Private)
            .owner(aac_files::read::Owner::Mine);
        let Read::Bytes(bytes, _) = aac_files::read::read(path, &policy) else {
            return None;
        };
        let dashboards = match serde_json::from_slice::<Value>(&bytes).ok()? {
            Value::Array(dashboards) => dashboards,
            value => vec![value],
        };
        dashboards
            .iter()
            .all(|dashboard| dashboard["accounts"].is_array())
            .then_some(dashboards)
    }
}

#[derive(Default)]
struct Rate {
    requests: Limits,
    failures: Limits,
}

#[derive(Clone)]
pub(super) struct Hub {
    dashboard: Dashboard,
    cache: HubCache,
    feed: Option<Arc<SnapshotFeed>>,
    rate: Arc<Mutex<Rate>>,
}

impl Hub {
    pub(super) fn new(dashboard: Dashboard, cache: HubCache, snapshot: Option<PathBuf>) -> Self {
        let feed = snapshot.filter(|path| path.is_absolute()).map(|path| {
            Arc::new(SnapshotFeed {
                path,
                next_poll: Mutex::new(None),
            })
        });
        Self {
            dashboard,
            cache,
            feed,
            rate: Arc::default(),
        }
    }

    pub(super) fn owns(path: &str) -> bool {
        let path = path.to_ascii_lowercase();
        path == MOUNT
            || path
                .strip_prefix(MOUNT)
                .is_some_and(|suffix| suffix.starts_with('/'))
    }

    pub(super) async fn handle(self, request: Request) -> Reply {
        let (mut parts, body) = request.into_parts();
        let head = parts.method == Method::HEAD;
        let json_content = header(&parts.headers, "content-type")
            .and_then(|value| value.split(';').next())
            .is_some_and(|media| media.trim().eq_ignore_ascii_case("application/json"));
        let value = if json_content {
            let Ok(Ok(bytes)) =
                tokio::time::timeout(Duration::from_secs(10), to_bytes(body, 100 * 1024)).await
            else {
                return response(
                    413,
                    json!({"error":"Request body is too large.","code":"body_too_large"}),
                );
            };
            if bytes.is_empty() {
                Value::Null
            } else {
                match serde_json::from_slice::<Value>(&bytes) {
                    Ok(value) if value.is_object() || value.is_array() => value,
                    _ => {
                        return response(
                            400,
                            json!({"error":"Invalid JSON in request body","code":"invalid_json"}),
                        );
                    }
                }
            }
        } else {
            Value::Null
        };
        if !parts.headers.contains_key("host")
            && let Some(authority) = parts.uri.authority()
            && let Ok(host) = authority.as_str().parse()
        {
            parts.headers.insert("host", host);
        }
        let Some(peer) = super::peer(&parts.extensions) else {
            return internal();
        };
        let Ok(permit) = self.dashboard.permits.clone().try_acquire_owned() else {
            return error(503, "auth_busy", "The dashboard is busy. Try again later.");
        };
        let mut reply = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            self.answer(&parts, peer, &value)
        })
        .await
        .unwrap_or_else(|_| internal());
        if head {
            *reply.body_mut() = Body::empty();
        }
        reply
    }

    fn answer(&self, parts: &axum::http::request::Parts, peer: PublicPeer, value: &Value) -> Reply {
        let (connection, origin) = {
            let Ok(state) = self.dashboard.runtime.lock() else {
                return internal();
            };
            let Ok(config) = state.load_config() else {
                return internal();
            };
            (
                config
                    .network
                    .connection(&parts.headers, peer.address.ip(), peer.tls),
                config.network.origin,
            )
        };
        if connection.lan_proxy {
            return error(
                404,
                "not_found",
                "The usage hub does not answer through a reverse proxy.",
            );
        }
        let at = now();
        let client = connection.client_key();
        let (request_budget, failure_budget) = {
            let Ok(mut rate) = self.rate.lock() else {
                return internal();
            };
            let budget = rate.requests.check(client.clone(), at, 120, 60_000);
            if budget.blocked() {
                return no_store(limited(
                    &budget,
                    &budget,
                    "Too many usage hub requests. Try again later.",
                ));
            }
            rate.requests.spend(&budget);
            let failed = rate.failures.check(client, at, 10, 900_000);
            if failed.blocked() {
                return no_store(limited(
                    &budget,
                    &failed,
                    "Too many wrong usage hub keys. Try again later.",
                ));
            }
            rate.failures.spend(&failed);
            (budget, failed)
        };
        let reply = if parts.uri.query().is_some_and(|query| {
            query.contains("aacu_")
                || decode_component(query).is_some_and(|query| query.contains("aacu_"))
        }) {
            error(
                400,
                "key_in_query",
                "Send the management key only in a request header.",
            )
        } else {
            self.authenticate(parts, value, connection.secure, origin)
        };
        if reply.status() != StatusCode::UNAUTHORIZED
            && let Ok(mut rate) = self.rate.lock()
        {
            rate.failures.refund(&failure_budget);
        }
        no_store(request_budget.headers(reply))
    }

    fn authenticate(
        &self,
        parts: &axum::http::request::Parts,
        value: &Value,
        secure: bool,
        origin: Option<String>,
    ) -> Reply {
        let key = {
            let Ok(state) = self.dashboard.runtime.lock() else {
                return internal();
            };
            state.files.read_json(KEY_FILE, 4096)
        };
        let key = match key {
            Ok(Some(key)) => key,
            Ok(None) => {
                return error(404, "usage_hub_off", "The usage hub is off.");
            }
            Err(_) => return unreadable(),
        };
        let Some(hash) = key["keySha256"]
            .as_str()
            .filter(|hash| is_hex(hash, 64) && !hash.bytes().any(|byte| byte.is_ascii_uppercase()))
        else {
            return unreadable();
        };
        if key["version"] != 1
            || !key["createdAt"]
                .as_str()
                .is_some_and(|date| chrono::DateTime::parse_from_rfc3339(date).is_ok())
        {
            return unreadable();
        }
        if !secure {
            return response(
                403,
                json!({
                    "error":"Use loopback, HTTPS or a trusted local network address for the usage hub (dashboard_network.trust_local_network).",
                    "code":"secure_transport_required", "secureOrigin":origin,
                }),
            );
        }
        let Some(presented) = presented_key(&parts.headers).filter(|key| !key.is_empty()) else {
            return error(
                401,
                "missing_management_key",
                "A management key is required.",
            );
        };
        if presented.len() > 512 || !bool::from(sha(presented).as_bytes().ct_eq(hash.as_bytes())) {
            return error(
                401,
                "invalid_management_key",
                "The management key is not valid.",
            );
        }
        let path = parts.uri.path().get(MOUNT.len()..).unwrap_or_default();
        let path = path.strip_suffix('/').unwrap_or(path);
        match (&parts.method, path) {
            (&Method::GET | &Method::HEAD, "/auth-files") | (&Method::POST, "/api-call")
                if self.cache.collection_disabled =>
            {
                super::native_owners::collection_unavailable()
            }
            (&Method::GET | &Method::HEAD, "/auth-files") => {
                let files = self
                    .accounts()
                    .iter()
                    .map(|account| account.file.clone())
                    .collect::<Vec<_>>();
                response(200, json!({"files":files}))
            }
            (&Method::POST, "/api-call") => self.api_call(value),
            (&Method::POST, "/reset-quota") => unsupported(
                "AI Account Center does not reset quotas for T3. It only reports usage.",
            ),
            _ => error(
                404,
                "not_found",
                "AI Account Center offers only auth-files and api-call usage reads here.",
            ),
        }
    }

    fn accounts(&self) -> Arc<Vec<Account>> {
        if let Some(feed) = &self.feed {
            feed.refresh(&self.cache);
        }
        self.cache.accounts()
    }

    fn api_call(&self, body: &Value) -> Reply {
        if !body.is_object() {
            return error(
                400,
                "invalid_request",
                "Send the api-call as a JSON object.",
            );
        }
        let Some(index) = body["auth_index"]
            .as_str()
            .filter(|index| !index.is_empty() && index.encode_utf16().count() <= 128)
        else {
            return error(
                400,
                "invalid_request",
                "auth_index must be a string from auth-files.",
            );
        };
        if body.get("method").is_some_and(|method| {
            !method
                .as_str()
                .is_some_and(|method| method.eq_ignore_ascii_case("GET"))
        }) || body.get("data").is_some()
        {
            return unsupported(
                "AI Account Center answers only GET usage reads. It is not a proxy and changes nothing.",
            );
        }
        let url = body["url"].as_str();
        if url.is_some_and(|url| url.starts_with(CREDITS)) {
            return unsupported("AI Account Center does not offer Codex reset credits to T3.");
        }
        if !matches!(url, Some(CODEX | CLAUDE)) {
            return unsupported(
                "AI Account Center answers only the Codex and Claude usage reads T3 makes. It is not a proxy.",
            );
        }
        let accounts = self.accounts();
        let Some(account) = accounts
            .iter()
            .find(|account| account.file["auth_index"] == index)
        else {
            return error(
                404,
                "unknown_auth_index",
                "No account has this auth_index. List auth-files.",
            );
        };
        let expected = if account.file["provider"] == "codex" {
            CODEX
        } else {
            CLAUDE
        };
        if url != Some(expected) {
            return unsupported("This usage read does not match the account provider.");
        }
        let (status, body) = account.usage.as_ref().map_or_else(|| {
            (503, json!({"error":{"type":"no_cached_reading","message":account.file["status_message"]}}).to_string())
        }, |usage| (200, usage.to_string()));
        response(
            200,
            json!({"status_code":status,"header":{"Content-Type":["application/json"]},"body":body}),
        )
    }
}

fn presented_key(headers: &HeaderMap) -> Option<&str> {
    if headers.contains_key("authorization") {
        let mut values = headers.get_all("authorization").iter();
        let mut words = values.next()?.to_str().ok()?.split_whitespace();
        let result = match (words.next(), words.next(), words.next()) {
            (Some(scheme), Some(key), None) if scheme.eq_ignore_ascii_case("bearer") => Some(key),
            _ => None,
        };
        return result.filter(|_| values.next().is_none());
    }
    let mut values = headers.get_all("x-management-key").iter();
    let value = values.next()?.to_str().ok()?.trim();
    values.next().is_none().then_some(value)
}

fn no_store(mut reply: Reply) -> Reply {
    set_header(&mut reply, "cache-control", "no-store");
    reply
}

fn unsupported(message: &str) -> Reply {
    error(403, "unsupported_api_call", message)
}

fn unreadable() -> Reply {
    error(
        503,
        "usage_hub_key_unreadable",
        "The usage hub key cannot be read safely.",
    )
}

fn internal() -> Reply {
    error(
        500,
        "internal_error",
        "The usage hub could not answer safely.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// F17: the hub and the dashboard's auth guard never see each other's paths. `/v0/management` is the hub's
    /// whole surface, and every one of those paths is outside the guard's `/api` tree, so a hub request is
    /// authorized only by the hub's own key check and a dashboard request only by the guard.
    #[test]
    fn the_hub_and_the_guard_own_disjoint_paths() {
        for path in [
            "/v0/management",
            "/v0/management/auth-files",
            "/v0/management/api-call",
            "/V0/MANAGEMENT/reset-quota",
        ] {
            assert!(Hub::owns(path), "{path} is the hub's");
            assert!(
                !super::super::api_path(path),
                "{path} must not reach the guard"
            );
        }
        for path in [
            "/api",
            "/api/accounts/dashboard",
            "/api/auth/check",
            "/app/home",
            "/",
            "/v0/managementx",
            "/v0/management.evil",
        ] {
            assert!(!Hub::owns(path), "{path} is not the hub's");
        }
        assert!(super::super::api_path("/api/accounts/dashboard"));
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn windows_hub_refuses_a_key_readable_by_an_unrelated_group() {
        let root = tempfile::tempdir().expect("root");
        let auth = super::super::DashboardAuth::open(root.path().to_path_buf()).expect("auth");
        let key_path = root.path().join(KEY_FILE);
        std::fs::create_dir_all(root.path().join("auth")).expect("fixture auth folder");
        let fixture_key = "fixture-management-key";
        std::fs::write(
            &key_path,
            json!({"version":1,"createdAt":"2026-01-01T00:00:00Z","keySha256":sha(fixture_key)})
                .to_string(),
        )
        .expect("fixture key file");
        let set_acl = |broad| {
            let script = r#"
                $ErrorActionPreference = 'Stop'
                $file = [System.IO.FileInfo]::new($env:AAC_TEST_HUB_KEY_PATH)
                $owner = [Security.Principal.WindowsIdentity]::GetCurrent().User
                $acl = [Security.AccessControl.FileSecurity]::new()
                $acl.SetOwner($owner)
                $acl.SetAccessRuleProtection($true, $false)
                $acl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new(
                    $owner, 'FullControl', 'Allow'))
                if ($env:AAC_TEST_HUB_BROAD -eq 'yes') {
                    $group = [Security.Principal.SecurityIdentifier]::new('S-1-1-0')
                    $acl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new(
                        $group, 'ReadData', 'Allow'))
                }
                $file.SetAccessControl($acl)
            "#;
            let status = std::process::Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-Command", script])
                .env("AAC_TEST_HUB_KEY_PATH", &key_path)
                .env("AAC_TEST_HUB_BROAD", if broad { "yes" } else { "no" })
                .status()
                .expect("set the fixture key ACL");
            assert!(status.success());
        };
        let hub = Hub::new(auth.0, HubCache::default(), None);
        let request = || {
            axum::http::Request::builder()
                .uri("http://127.0.0.1/v0/management/auth-files")
                .header("x-management-key", fixture_key)
                .extension(PublicPeer {
                    address: "127.0.0.1:54321".parse().expect("loopback"),
                    tls: false,
                })
                .body(Body::empty())
                .expect("fixture request")
        };
        set_acl(false);
        assert_eq!(hub.clone().handle(request()).await.status(), StatusCode::OK);
        set_acl(true);
        let reply = hub.handle(request()).await;
        assert_eq!(reply.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = to_bytes(reply.into_body(), 4096).await.expect("error body");
        let error: Value = serde_json::from_slice(&body).expect("error JSON");
        assert_eq!(error["code"], "usage_hub_key_unreadable");
    }

    /// F17: the key file is read as a private store file, so a group- or world-readable key is refused by the
    /// read policy (crates/aac-files/src/read.rs `loose`); the hub answers `unreadable` rather than serving it.
    /// The policy itself is covered by aac-files' own mode test.
    #[test]
    fn the_hub_key_is_read_as_a_private_file() {
        let root = tempfile::tempdir().expect("root");
        std::fs::create_dir_all(root.path().join("auth")).expect("auth");
        let key = root.path().join(KEY_FILE);
        std::fs::write(
            &key,
            br#"{"version":1,"createdAt":"2026-01-01T00:00:00Z","keySha256":"ff"}"#,
        )
        .expect("write");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o644)).expect("mode");
            let policy = aac_files::read::ReadPolicy::capped(4096)
                .mode(aac_files::read::Mode::Private)
                .owner(aac_files::read::Owner::Mine);
            assert!(
                matches!(
                    aac_files::read::read(&key, &policy),
                    aac_files::read::Read::BadMode
                ),
                "a 0644 key file must be refused"
            );
            std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).expect("mode");
            assert!(matches!(
                aac_files::read::read(&key, &policy),
                aac_files::read::Read::Bytes(..)
            ));
        }
    }
}
