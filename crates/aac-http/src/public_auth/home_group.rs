use super::lifecycle_host;
use super::owner_host::OwnerHost;
use super::{DashboardAccess, DashboardPrincipal, Reply, header, service_error, set_header};
use crate::account_usage::AccountUsageCache;
use crate::claude_open::open::ClaudeOpen;
use crate::feed::Feeds;
use crate::home_producer::{HomeProducer, Inputs};
use aac_views::decline::Decline;
use aac_views::home::fed;
use axum::{
    Router,
    extract::{Extension, Request},
    http::Method,
};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{Arc, Weak};

use crate::home_fed::CONTEXT_HEADER;
const UNREADABLE: &str = "Account usage could not be read safely.";
const INVALID_QUERY: &str = "Select a valid desktop platform and refresh value.";

pub(super) struct Home {
    host: Weak<OwnerHost>,
    root: PathBuf,
    open: Arc<ClaudeOpen>,
    collection: lifecycle_host::Routes,
    feeds: Feeds,
    producer: Arc<HomeProducer>,
}

struct ReadRequest<'a> {
    platform: &'static str,
    refresh: bool,
    page: Option<&'a str>,
    validators: Option<&'a str>,
    accept_gzip: bool,
    head: bool,
}

struct FedRequest<'a> {
    inputs: Inputs,
    platform: &'a str,
    now: i64,
    updated_at: &'a str,
    page: Option<&'a str>,
    validators: Option<&'a str>,
    accept_gzip: bool,
    head: bool,
    details: Option<&'a str>,
    version: &'a str,
}

impl Home {
    pub(super) fn new(
        host: &Arc<OwnerHost>,
        root: PathBuf,
        open: Arc<ClaudeOpen>,
        collection: lifecycle_host::Routes,
    ) -> Self {
        Self {
            host: Arc::downgrade(host),
            root,
            open,
            collection,
            feeds: Feeds::new(),
            producer: Arc::new(HomeProducer::default()),
        }
    }

    pub(super) fn router(self: &Arc<Self>, router: Router) -> Router {
        router
            .route("/api/views/home", axum::routing::any(home_route))
            .route("/api/views/home/", axum::routing::any(home_route))
            .route("/api/views/details", axum::routing::any(details_route))
            .route("/api/views/details/", axum::routing::any(details_route))
            .layer(Extension(self.clone()))
    }
}

async fn home_route(Extension(home): Extension<Arc<Home>>, request: Request) -> Reply {
    let Some(access) = request.extensions().get::<DashboardAccess>().cloned() else {
        return service_error();
    };
    home.get(&access, request).await
}

async fn details_route(Extension(home): Extension<Arc<Home>>, request: Request) -> Reply {
    let Some(access) = request.extensions().get::<DashboardAccess>().cloned() else {
        return service_error();
    };
    home.details(&access, request).await
}

struct DetailsQuery {
    platform: &'static str,
    id: String,
    at: String,
}

fn details_query(request: &Request) -> Option<DetailsQuery> {
    let mut platform = "mac";
    let mut seen_platform = false;
    let mut id: Option<String> = None;
    let mut at: Option<String> = None;
    let query = request.uri().query().unwrap_or_default();
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        match key.as_ref() {
            "platform" if !seen_platform => {
                platform = match value.as_ref() {
                    "mac" => "mac",
                    "windows" => "windows",
                    _ => return None,
                };
                seen_platform = true;
            }
            "id" if id.is_none() => {
                if value.is_empty() || value.len() > 512 {
                    return None;
                }
                id = Some(value.into_owned());
            }
            "at" if at.is_none() => {
                if value.is_empty() || value.len() > 64 {
                    return None;
                }
                at = Some(value.into_owned());
            }
            "" | "platform" | "id" | "at" => return None,
            _ => return None,
        }
    }
    Some(DetailsQuery {
        platform,
        id: id?,
        at: at?,
    })
}

fn query(request: &Request) -> Option<(&'static str, bool)> {
    let mut platform = "mac";
    let mut refresh = false;
    let mut seen_platform = false;
    let mut seen_refresh = false;
    let query = request.uri().query().unwrap_or_default();
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        match key.as_ref() {
            "platform" if !seen_platform => {
                platform = match value.as_ref() {
                    "mac" => "mac",
                    "windows" => "windows",
                    _ => return None,
                };
                seen_platform = true;
            }
            "refresh" if !seen_refresh => {
                refresh = match value.as_ref() {
                    "true" => true,
                    "false" => false,
                    _ => return None,
                };
                seen_refresh = true;
            }
            "" | "platform" | "refresh" => return None,
            _ => return None,
        }
    }
    Some((platform, refresh))
}

fn admit_read(access: &DashboardAccess, method: &Method) -> Option<Reply> {
    match access.principal {
        DashboardPrincipal::Anonymous if access.open_read(method) => None,
        DashboardPrincipal::Anonymous => Some(super::error(
            401,
            "auth_required",
            "Authentication required",
        )),
        DashboardPrincipal::Device { .. } => Some(super::error(
            403,
            "device_scope",
            "This action needs a signed-in dashboard session.",
        )),
        DashboardPrincipal::Browser { .. } => None,
    }
}

impl Home {
    async fn details(&self, access: &DashboardAccess, request: Request) -> Reply {
        if request.method() == Method::OPTIONS {
            return super::lifecycle::options("GET, HEAD", "9");
        }
        if let Some(refused) = admit_read(access, request.method()) {
            return refused;
        }
        if !matches!(*request.method(), Method::GET | Method::HEAD) {
            return super::plain(404, "API endpoint was not found.");
        }
        let Some(query) = details_query(&request) else {
            return super::plain(400, INVALID_QUERY);
        };
        let head = request.method() == Method::HEAD;
        let accept_gzip = crate::compress::accepts_gzip(request.headers());
        let page = header(request.headers(), CONTEXT_HEADER).map(str::to_owned);
        if page
            .as_deref()
            .and_then(|p| crate::home_fed::context(p, query.platform).ok())
            .is_none()
        {
            return super::plain(400, INVALID_QUERY);
        }
        self.read_details(access, &query, page.as_deref(), accept_gzip, head)
            .await
            .map(set_no_store)
            .unwrap_or_else(|| set_no_store(super::plain(404, "No account view is available.")))
    }

    async fn read_details(
        &self,
        access: &DashboardAccess,
        query: &DetailsQuery,
        page: Option<&str>,
        accept_gzip: bool,
        head: bool,
    ) -> Option<Reply> {
        let secure = access.secure_transport;
        let host = self.host.upgrade()?;
        let cache = host.public_owners().and_then(|owners| owners.usage_cache());
        let (dashboard, updated) = match cache.as_ref() {
            Some(cache) => dashboard_of(cache, query.platform, secure, false).await?,
            None => {
                self.adopted_dashboard(access, query.platform, false)
                    .await?
            }
        };
        if updated != query.at {
            return None;
        }
        let now = aac_core::UtcMs::now().ok()?.get() as i64;
        let dashboard = offered_views(dashboard);
        let root = self.root.clone();
        let antigravity = tokio::task::spawn_blocking(move || {
            crate::profile_reads::shown_antigravity_inventory(&root)
        })
        .await
        .ok()?;
        let inputs = Inputs {
            platform: query.platform.into(),
            secure,
            dashboard,
            opens: self.open.open_pairs(),
            antigravity,
        };
        self.fed(FedRequest {
            inputs,
            platform: query.platform,
            now,
            updated_at: &updated,
            page,
            validators: None,
            accept_gzip,
            head,
            details: Some(&query.id),
            version: "details@1",
        })
        .await
        .ok()
    }

    async fn get(&self, access: &DashboardAccess, request: Request) -> Reply {
        if request.method() == Method::OPTIONS {
            return super::lifecycle::options("GET, HEAD", "9");
        }
        if let Some(refused) = admit_read(access, request.method()) {
            return refused;
        }
        if !matches!(*request.method(), Method::GET | Method::HEAD) {
            return super::plain(404, "API endpoint was not found.");
        }
        let Some((platform, refresh)) = query(&request) else {
            return super::plain(400, INVALID_QUERY);
        };
        let head = request.method() == Method::HEAD;
        let accept_gzip = crate::compress::accepts_gzip(request.headers());
        let no_cache = crate::compress::has_no_cache(request.headers());
        let reload = refresh || no_cache;
        let page = header(request.headers(), CONTEXT_HEADER).map(str::to_owned);
        let validators = (!reload)
            .then(|| header(request.headers(), "if-none-match"))
            .flatten();
        let reply = self
            .read(
                access,
                ReadRequest {
                    platform,
                    refresh,
                    page: page.as_deref(),
                    validators,
                    accept_gzip,
                    head,
                },
            )
            .await
            .map(set_no_store)
            .unwrap_or_else(|| set_no_store(super::plain(503, UNREADABLE)));
        if reload {
            reply
        } else {
            super::revalidate_json(reply, request.headers())
        }
    }

    async fn read(&self, access: &DashboardAccess, request: ReadRequest<'_>) -> Option<Reply> {
        let ReadRequest {
            platform,
            refresh,
            page,
            validators,
            accept_gzip,
            head,
        } = request;
        let secure = access.secure_transport;
        let host = self.host.upgrade()?;
        let cache = host.public_owners().and_then(|owners| owners.usage_cache());
        let (dashboard, updated) = if let Some(cache) = cache.as_ref() {
            local_dashboard(cache, platform, secure, refresh).await?
        } else {
            self.adopted_dashboard(access, platform, refresh).await?
        };
        let now = aac_core::UtcMs::now().ok()?.get() as i64;
        let dashboard = offered_views(dashboard);
        let root = self.root.clone();
        let antigravity = tokio::task::spawn_blocking(move || {
            crate::profile_reads::shown_antigravity_inventory(&root)
        })
        .await
        .ok()?;
        let inputs = Inputs {
            platform: platform.into(),
            secure,
            dashboard,
            opens: self.open.open_pairs(),
            antigravity,
        };
        let reason = match self
            .fed(FedRequest {
                inputs: inputs.clone(),
                platform,
                now,
                updated_at: &updated,
                page,
                validators,
                accept_gzip,
                head,
                details: None,
                version: "home@3",
            })
            .await
        {
            Ok(answer) => return Some(answer),
            Err(decline) => Some(decline),
        };
        let dashboard_bytes = aac_views::js_json::write(&inputs.dashboard);
        Some(super::json_bytes(
            200,
            legacy(&dashboard_bytes, &inputs, &self.root, reason)?,
        ))
    }

    async fn adopted_dashboard(
        &self,
        access: &DashboardAccess,
        platform: &str,
        refresh: bool,
    ) -> Option<(Value, String)> {
        let mut request = Request::builder()
            .uri(format!(
                "/api/accounts/dashboard?platform={platform}&refresh={refresh}"
            ))
            .body(axum::body::Body::empty())
            .ok()?;
        request.extensions_mut().insert(access.clone());
        let reply = self.collection.handle(request).await;
        if reply.status() != axum::http::StatusCode::OK {
            return None;
        }
        let body = axum::body::to_bytes(reply.into_body(), 4 * 1024 * 1024)
            .await
            .ok()?;
        let dashboard: Value = serde_json::from_slice(&body).ok()?;
        let updated = dashboard.get("updatedAt")?.as_str()?.to_owned();
        Some((dashboard, updated))
    }

    async fn fed(&self, request: FedRequest<'_>) -> Result<Reply, Decline> {
        let FedRequest {
            inputs,
            platform,
            now,
            updated_at,
            page,
            validators,
            accept_gzip,
            head,
            details,
            version,
        } = request;
        let root = self.root.clone();
        let feeds = self.feeds.clone();
        let producer = Arc::clone(&self.producer);
        let platform = platform.to_owned();
        let updated_at = updated_at.to_owned();
        let has_context = page.is_some();
        let page = page.map(str::to_owned);
        let details = details.map(str::to_owned);
        let answer = tokio::task::spawn_blocking(move || {
            let captured = producer.capture(&feeds, &inputs)?;
            crate::home_fed::answer_captured(crate::home_fed::AnswerRequest {
                root: &root,
                captured: &captured,
                platform: &platform,
                now,
                updated_at: &updated_at,
                page: page.as_deref(),
                details: details.as_deref(),
            })
        })
        .await
        .map_err(|_| Decline::Internal)??;
        if !has_context {
            let raw_len = answer.bytes.len();
            let etag = crate::compress::weak_etag_sha1(&answer.bytes);
            if crate::compress::not_modified(validators, &etag) {
                let mut out = super::empty(304);
                set_header(&mut out, "etag", &etag);
                if raw_len >= crate::compress::MIN_COMPRESS_BYTES {
                    set_header(&mut out, "vary", "Accept-Encoding");
                }
                return Ok(out);
            }
            if !head
                && accept_gzip
                && let Some(gz) = crate::compress::compress_for_tag(Some(&etag), &answer.bytes)
            {
                let mut out = super::json_bytes_tagged(200, gz, raw_len, true, &etag);
                crate::compress::append_vary(out.headers_mut(), "Accept-Encoding");
                return Ok(out);
            }
            let mut out = super::json_bytes_tagged(
                200,
                axum::body::Bytes::from(answer.bytes),
                raw_len,
                false,
                &etag,
            );
            if raw_len >= crate::compress::MIN_COMPRESS_BYTES {
                crate::compress::append_vary(out.headers_mut(), "Accept-Encoding");
            }
            return Ok(out);
        }
        Ok(super::native_group::fed_bytes(
            answer.bytes,
            &answer.etag,
            version,
            validators,
            accept_gzip,
            head,
        ))
    }
}

async fn local_dashboard(
    cache: &AccountUsageCache,
    platform: &str,
    secure: bool,
    refresh: bool,
) -> Option<(Value, String)> {
    dashboard_of(cache, platform, secure, refresh).await
}

async fn dashboard_of(
    cache: &AccountUsageCache,
    platform: &str,
    secure: bool,
    trigger: bool,
) -> Option<(Value, String)> {
    use crate::account_usage::Desktop;
    let desktop = match platform {
        "windows" => Desktop::Windows,
        _ => Desktop::Mac,
    };
    if trigger {
        cache.request_refresh();
    }
    if cache.generation(desktop, secure).is_none() {
        if !trigger {
            return None;
        }
        cache.request_refresh();
        if !cache
            .await_generation(desktop, secure, std::time::Duration::from_secs(12))
            .await
        {
            return None;
        }
    }
    let generation = cache
        .feeds
        .latest(&crate::account_usage::source(platform, secure))
        .ok()?;
    let updated = aac_num::ecma::to_iso_string(generation.id.parse::<i64>().ok()? / 1000)?;
    let prepared = crate::account_usage::prepared(
        &cache.feeds,
        &crate::account_usage::source(platform, secure),
        &generation,
    )
    .ok()?;
    let now = aac_core::UtcMs::now().ok()?.get() as i64;
    let dashboard = serde_json::from_slice(&prepared.render(&updated, now)).ok()?;
    Some((dashboard, updated))
}

fn offered_views(mut dashboard: Value) -> Value {
    match dashboard.get_mut("server").and_then(Value::as_object_mut) {
        Some(server) => {
            server.insert("views".into(), json!(["home"]));
        }
        None => {
            dashboard["server"] = json!({"version": "", "commit": null, "views": ["home"]});
        }
    }
    dashboard
}

fn legacy(
    dashboard: &[u8],
    inputs: &Inputs,
    root: &std::path::Path,
    decline: Option<Decline>,
) -> Option<Vec<u8>> {
    let manifest = crate::profile_reads::shown_manifest(root);
    let opens = match fed::prepare_opens(&aac_views::js_json::write(&inputs.opens)) {
        Ok(opens) => opens,
        Err(_) => return None,
    };
    let profiles = match fed::profiles_with_opens(&manifest.composed, &opens) {
        Ok(profiles) => profiles,
        Err(_) => return None,
    };
    let profiles_text = aac_views::js_json::write(&profiles);
    let antigravity = crate::home_producer::antigravity_envelope(&inputs.antigravity)
        .ok()
        .and_then(|envelope| fed::prepare_antigravity(&envelope).ok())
        .unwrap_or(Value::Null);
    let antigravity_text = aac_views::js_json::write(&antigravity);
    let mut out =
        Vec::with_capacity(dashboard.len() + profiles_text.len() + antigravity_text.len() + 96);
    out.extend_from_slice(br#"{"schemaVersion":1,"dashboard":"#);
    out.extend_from_slice(dashboard);
    out.extend_from_slice(br#","profiles":"#);
    out.extend_from_slice(&profiles_text);
    out.extend_from_slice(br#","antigravity":"#);
    out.extend_from_slice(&antigravity_text);
    out.extend_from_slice(br#","view":null"#);
    if let Some(decline) = decline {
        out.extend_from_slice(br#","decline":"#);
        out.extend_from_slice(&aac_views::js_json::write(&Value::String(
            decline.refusal().to_owned(),
        )));
    }
    out.push(b'}');
    Some(out)
}

fn set_no_store(mut reply: Reply) -> Reply {
    set_header(&mut reply, "cache-control", "no-store");
    reply
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Method;

    fn percent_encode(text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for byte in text.bytes() {
            if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                out.push(char::from(byte));
            } else {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
        out
    }

    fn access(auth_enabled: bool, principal: DashboardPrincipal) -> DashboardAccess {
        DashboardAccess {
            auth_enabled,
            principal,
            secure_transport: true,
            plain_transport: false,
            trusted_peer: false,
            same_origin: true,
            origin_present: true,
            local_access: false,
            session_id: None,
            credential_transport: "insecure",
            direct_loopback: false,
            lan_proxy: false,
            client_address: Some("192.168.1.50".to_owned()),
        }
    }

    fn request(method: Method, uri: &str) -> Request {
        Request::builder()
            .method(method)
            .uri(uri)
            .body(axum::body::Body::empty())
            .expect("request")
    }

    #[test]
    fn the_details_query_is_the_contract_the_page_sends() {
        let q = details_query(&request(
            Method::GET,
            "/api/views/details?platform=windows&id=codex%3Aone&at=2026-11-30T12%3A00%3A00.000Z",
        ))
        .expect("a valid query");
        assert_eq!(q.platform, "windows");
        assert_eq!(q.id, "codex:one");
        assert_eq!(q.at, "2026-11-30T12:00:00.000Z");
        assert!(
            details_query(&request(
                Method::GET,
                "/api/views/details?platform=mac&id=a&at=2026-11-30T12:00:00.000Z"
            ))
            .is_some()
        );
        assert!(
            details_query(&request(
                Method::GET,
                "/api/views/details?id=a&at=2026-11-30T12:00:00.000Z"
            ))
            .is_some()
        );
        for bad in [
            "/api/views/details?platform=mac&at=x",
            "/api/views/details?platform=mac&id=a",
            "/api/views/details?platform=mac&id=&at=x",
            "/api/views/details?platform=linux&id=a&at=x",
            "/api/views/details?platform=mac&id=a&id=b&at=x",
            "/api/views/details?platform=mac&id=a&at=x&refresh=true",
        ] {
            assert!(details_query(&request(Method::GET, bad)).is_none(), "{bad}");
        }
        let long = "x".repeat(513);
        assert!(
            details_query(&request(
                Method::GET,
                &format!("/api/views/details?platform=mac&id={long}&at=x")
            ))
            .is_none(),
            "an oversized id is refused"
        );
    }

    #[test]
    fn open_mode_reads_reach_the_details_route_and_writes_keep_the_gate() {
        let open = access(false, DashboardPrincipal::Anonymous);
        assert!(admit_read(&open, &Method::GET).is_none());
        assert!(admit_read(&open, &Method::HEAD).is_none());
        assert_eq!(
            admit_read(&open, &Method::POST).map(|r| r.status().as_u16()),
            Some(401)
        );
        let auth_on = access(true, DashboardPrincipal::Anonymous);
        assert_eq!(
            admit_read(&auth_on, &Method::GET).map(|r| r.status().as_u16()),
            Some(401)
        );
        let device = access(
            false,
            DashboardPrincipal::Device {
                id: "d".into(),
                platform: "mac".into(),
            },
        );
        assert_eq!(
            admit_read(&device, &Method::GET).map(|r| r.status().as_u16()),
            Some(403)
        );
        let browser = access(
            true,
            DashboardPrincipal::Browser {
                username: "owner".into(),
            },
        );
        assert!(admit_read(&browser, &Method::GET).is_none());
    }

    #[test]
    fn an_unavailable_antigravity_inventory_stays_null() {
        let root = tempfile::tempdir().expect("temporary profile root");
        let inputs = Inputs {
            platform: "mac".into(),
            secure: true,
            dashboard: json!({}),
            opens: json!([]),
            antigravity: Value::Null,
        };
        let body =
            legacy(b"{}", &inputs, root.path(), None).expect("the other data is still readable");
        assert_eq!(
            serde_json::from_slice::<Value>(&body).expect("JSON response"),
            json!({"schemaVersion": 1, "dashboard": {}, "profiles": [], "antigravity": null, "view": null})
        );
        assert_eq!(
            body.as_slice(),
            br#"{"schemaVersion":1,"dashboard":{},"profiles":[],"antigravity":null,"view":null}"#
                .as_slice()
        );
    }

    #[test]
    fn a_declined_request_names_its_reason_in_the_legacy_answer() {
        let root = tempfile::tempdir().expect("temporary profile root");
        let inputs = Inputs {
            platform: "mac".into(),
            secure: true,
            dashboard: json!({}),
            opens: json!([]),
            antigravity: Value::Null,
        };
        for reason in Decline::ALL {
            let body = legacy(b"{}", &inputs, root.path(), Some(reason))
                .expect("the other data is still readable");
            let answer: Value = serde_json::from_slice(&body).expect("JSON response");
            assert_eq!(answer["view"], Value::Null, "{reason:?}");
            assert_eq!(
                answer["decline"],
                Value::String(reason.refusal().to_owned()),
                "{reason:?}"
            );
        }
        let declined = legacy(b"{}", &inputs, root.path(), Some(Decline::Locale)).expect("answer");
        let text = String::from_utf8(declined).expect("UTF-8");
        assert!(
            text.ends_with(
                r#""view":null,"decline":"Home cannot be shown: this browser's number or date formats could not be proven. Refresh to try again."}"#
            ),
            "{text}"
        );
    }

    #[tokio::test]
    async fn home_read_answers_the_route_the_browser_uses() {
        let dir = tempfile::tempdir().expect("root");
        let root = dir.path().canonicalize().expect("canonical root");
        let host = OwnerHost::new(root.clone(), false);
        let agents = Arc::new(crate::agent_transport::Agents::with_default(
            root.clone(),
            true,
        ));
        let groups = crate::public_auth::native_owners::Groups::from_config(&json!({
            "rustService": {
                "store": "off",
                "groups": {
                    "collection": "on", "home": "on", "writes": "off", "renewal": "off"
                }
            }
        }));
        host.start_public(
            groups,
            crate::public_auth::HubCache::default(),
            crate::public_auth::DashboardEvents(tokio::sync::broadcast::channel(4).0),
            Arc::clone(&agents),
        )
        .expect("public owners");
        let cache = host
            .public_owners()
            .and_then(|owners| owners.usage_cache())
            .expect("usage cache");
        cache
            .publish(
                crate::account_usage::Desktop::Mac,
                true,
                1,
                json!({
                    "schemaVersion": 1,
                    "updatedAt": "2026-01-01T00:00:00.000Z",
                    "accounts": [{
                        "id": "claude:a", "provider": "claude", "label": "A",
                        "email": "a@example.invalid", "plan": "pro", "message": null,
                        "source": "fixture", "platform": "mac", "host": "mac",
                        "sampledAt": "2026-01-01T00:00:00.000Z",
                        "fetchedAt": "2026-01-01T00:00:00.000Z",
                        "providerLabel": "Claude", "capabilities": {},
                        "status": "ok", "windows": [],
                        "listProblem": "The Claude account list cannot be read."
                    }]
                }),
                json!({"order": {"claude:a": 0}, "epochs": {}}),
            )
            .expect("dashboard published");
        let remote = Arc::new(crate::claude_open::remote::AgentRemote::new(
            Arc::clone(&agents),
            root.clone(),
        ));
        let open = Arc::new(ClaudeOpen::new(root.clone(), remote, Box::new(|| true)));
        let collection = lifecycle_host::Routes::new(&host);
        let home = Home::new(&host, root.clone(), open, collection);
        let now = 1_794_650_400_000_i64;
        let context = aac_api::home::HomeContext {
            now,
            time_zone: "UTC".into(),
            platform: "mac".into(),
            interval_seconds: 60,
            username: "fixture".into(),
            host: "fixture".into(),
            format_probe: aac_num::intl::probe(aac_num::intl::STYLES[0]),
            zone: aac_api::home::HomeZone {
                from: 0,
                to: 4_102_444_800_000,
                offsets: vec![[0, 0]],
            },
        };
        let context = percent_encode(&serde_json::to_string(&context).expect("context"));
        let reply = home
            .read(
                &access(
                    true,
                    DashboardPrincipal::Browser {
                        username: "owner".into(),
                    },
                ),
                ReadRequest {
                    platform: "mac",
                    refresh: false,
                    page: Some(&context),
                    validators: None,
                    accept_gzip: false,
                    head: false,
                },
            )
            .await
            .expect("Home answers");
        assert_eq!(reply.status(), 200);
        let body = axum::body::to_bytes(reply.into_body(), 4 * 1024 * 1024)
            .await
            .expect("body");
        let value: Value = serde_json::from_slice(&body).expect("JSON");
        assert_eq!(value["view"]["version"], 3, "{value}");
        assert_eq!(value["dashboard"]["accounts"][0]["id"], "claude:a");
        let foot = &value["view"]["sections"][0]["foot"];
        assert_eq!(foot["shown"], true, "{foot}");
        assert_eq!(foot["warn"], true, "{foot}");
        assert_eq!(
            foot["runs"][0]["text"],
            "The Claude account list cannot be read."
        );
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::PermissionsExt;
            let directory = root.join("antigravity-profiles");
            std::fs::create_dir(&directory).expect("registry directory");
            let file = directory.join("registry-000000000001.json");
            std::fs::write(&file, b"not json").expect("broken registry");
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600))
                .expect("private mode");
            let reply = home
                .read(
                    &access(
                        true,
                        DashboardPrincipal::Browser {
                            username: "owner".into(),
                        },
                    ),
                    ReadRequest {
                        platform: "mac",
                        refresh: false,
                        page: Some(&context),
                        validators: None,
                        accept_gzip: false,
                        head: false,
                    },
                )
                .await
                .expect("Home answers beside a damaged Antigravity list");
            assert_eq!(reply.status(), 200);
            let body = axum::body::to_bytes(reply.into_body(), 4 * 1024 * 1024)
                .await
                .expect("body");
            let value: Value = serde_json::from_slice(&body).expect("JSON");
            assert_eq!(value["view"]["version"], 3, "{value}");
            assert_ne!(value["dashboard"]["accounts"], json!([]), "{value}");

            let manifest = root.join("claude-desktop-profiles.json");
            std::fs::write(&manifest, b"not json").expect("broken Claude list");
            std::fs::set_permissions(&manifest, std::fs::Permissions::from_mode(0o600))
                .expect("private mode");
            for (page, shows) in [(context.as_str(), true), ("unreadable", false)] {
                let reply = home
                    .read(
                        &access(
                            true,
                            DashboardPrincipal::Browser {
                                username: "owner".into(),
                            },
                        ),
                        ReadRequest {
                            platform: "mac",
                            refresh: false,
                            page: Some(page),
                            validators: None,
                            accept_gzip: false,
                            head: false,
                        },
                    )
                    .await
                    .expect("Home answers beside a damaged Claude list");
                assert_eq!(reply.status(), 200);
                let body = axum::body::to_bytes(reply.into_body(), 4 * 1024 * 1024)
                    .await
                    .expect("body");
                let value: Value = serde_json::from_slice(&body).expect("JSON");
                assert_ne!(value["dashboard"]["accounts"], json!([]), "{value}");
                assert_eq!(value["view"]["version"] == 3, shows, "{value}");
                assert_eq!(value["decline"].is_string(), !shows, "{value}");
            }
        }
        host.stop_public().await;
    }
}
