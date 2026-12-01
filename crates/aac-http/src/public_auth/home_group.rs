//! `GET /api/views/home` on the owner host: the page's one read, from this boot's own owners.
//!
//! The TypeScript handler answered one request with three reads — the Accounts dashboard before its per-response
//! pass, this process's Claude profile manifest and the Antigravity runtime's inventory — then composed the page's
//! view from them. Every owner now exists here: the Accounts generation is the one this boot publishes (the shared
//! `AccountUsageCache` the dashboard and tray read), the profile manifest is `profile_reads`' capped read, and the
//! inventory is the runtime host's own `inventory`. The view is the same code the private service ran
//! (`home_producer` → `home_fed`), so the bytes are `home@3`'s.
//!
//! Admission, guards and encoding are the TS route's, one for one: a signed-in browser session (a device gets
//! `device_scope`), the platform/refresh query contract, `x-aac-home-context` decoded and validated (an unreadable
//! context only means the answer has no view), `cache-control: no-store` from the query check onward, and
//! `{"error":"Account usage could not be read safely."}` when the dashboard has no generation. When the producer or
//! the fed view declines, the legacy shape answers with `view: null` and the reason's own line in `decline`: the
//! page draws that refusal (it has no composer of its own). A request with nothing to compose from says no reason,
//! and the page keeps its preparing state.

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
/// The one sentence every unreadable dashboard read answers.
const UNREADABLE: &str = "Account usage could not be read safely.";
const INVALID_QUERY: &str = "Select a valid desktop platform and refresh value.";

/// This group's state: the boot's owners and the one Home producer over them.
pub(super) struct Home {
    host: Weak<OwnerHost>,
    root: PathBuf,
    open: Arc<ClaudeOpen>,
    collection: lifecycle_host::Routes,
    feeds: Feeds,
    producer: HomeProducer,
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
            producer: HomeProducer::default(),
        }
    }

    /// The group's router for the owner host. One path; the handler keeps the method check so an
    /// unlisted method answers the cut's API 404 rather than a 405 no route of the cut produces.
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

/// One Details request's query: the platform, the account and the `updatedAt` of the dashboard data the page drew.
struct DetailsQuery {
    platform: &'static str,
    id: String,
    at: String,
}

/// `platform`, `id` and `at`, each at most once, and no other member.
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

/// `mac`/`windows` and `true`/`false`, and no other query member, exactly as the TS route checks.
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
            // An empty member (`?`) is what Express's query parser drops; a named one declines.
            "" | "platform" | "refresh" => return None,
            _ => return None,
        }
    }
    Some((platform, refresh))
}

/// The read admission both view routes share: main's rules, with open mode readable on the network for GET/HEAD
/// (owner's F4 = B) and every other request keeping its 401/403.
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
    /// `GET /api/views/details`: one account's Details view from this boot's own owners, for the dashboard data the
    /// page drew (`at` is that answer's `updatedAt`; a newer generation declines so the page draws its own).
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
        // The page must have sent a context this platform can read; the view is built in it.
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
        let antigravity =
            tokio::task::spawn_blocking(move || crate::profile_reads::antigravity_inventory(&root))
                .await
                .ok()
                .flatten()
                .unwrap_or(Value::Null);
        let inputs = Inputs {
            platform: query.platform.into(),
            secure,
            dashboard,
            opens: self.open.open_pairs(),
            antigravity,
        };
        let produced = self.producer.produce(&self.feeds, &inputs).ok()?;
        let feed = feed_header(query.platform, secure, now, &updated, &produced)?;
        self.fed(
            &feed,
            page,
            None,
            accept_gzip,
            head,
            Some(&query.id),
            "details@1",
        )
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
        // The page's context is passed through as the front door wrote it; the fed answer decodes
        // and validates it, and an unreadable one leaves the answer without a view.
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
                platform,
                refresh,
                page.as_deref(),
                validators,
                accept_gzip,
                head,
            )
            .await
            .map(set_no_store)
            .unwrap_or_else(|| set_no_store(super::plain(500, UNREADABLE)));
        if reload {
            reply
        } else {
            super::revalidate_json(reply, request.headers())
        }
    }

    /// The answer: the producer's three generations, the fed view, or the legacy shape with no view.
    /// `None` is an unreadable dashboard (the caller answers the 500).
    #[allow(clippy::too_many_arguments)]
    async fn read(
        &self,
        access: &DashboardAccess,
        platform: &'static str,
        refresh: bool,
        page: Option<&str>,
        validators: Option<&str>,
        accept_gzip: bool,
        head: bool,
    ) -> Option<Reply> {
        let secure = access.secure_transport;
        let host = self.host.upgrade()?;
        let cache = host.public_owners().and_then(|owners| owners.usage_cache());
        let (dashboard, updated) = if let Some(cache) = cache.as_ref() {
            local_dashboard(cache, platform, secure, refresh).await?
        } else {
            self.adopted_dashboard(access, platform, refresh).await?
        };
        let now = aac_core::UtcMs::now().ok()?.get() as i64;
        // `withOfferedViews` (`views/offered-views.ts`): this server builds Home, so the dashboard
        // names it. The TS route parses the answer, adds the field and serializes again; the same
        // parse-and-insert keeps the per-response pass and the key order.
        let dashboard = offered_views(dashboard);
        // The profile owner distinguishes an absent runtime from a failed inventory read.
        let root = self.root.clone();
        let antigravity =
            tokio::task::spawn_blocking(move || crate::profile_reads::antigravity_inventory(&root))
                .await
                .ok()
                .flatten()
                .unwrap_or(Value::Null);
        let inputs = Inputs {
            platform: platform.into(),
            secure,
            dashboard,
            opens: self.open.open_pairs(),
            antigravity,
        };
        // The fed view is the answer, or the reason it declined. A producer decline is that reason too: the input
        // it refused is exactly what the page would otherwise have to compose, and it never composes now.
        let reason = match self.producer.produce(&self.feeds, &inputs) {
            Err(decline) => Some(decline),
            Ok(produced) => match feed_header(platform, secure, now, &updated, &produced) {
                None => Some(aac_views::decline::Decline::Internal),
                Some(feed) => match self
                    .fed(&feed, page, validators, accept_gzip, head, None, "home@3")
                    .await
                {
                    Ok(answer) => return Some(answer),
                    Err(decline) => Some(decline),
                },
            },
        };
        // The legacy shape (no view): the rendered dashboard, the profile rows, the composed inventory, and the
        // decline's line when this request was declined. Lazily serialized only when the fed path has no answer.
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

    #[allow(clippy::too_many_arguments)]
    async fn fed(
        &self,
        feed: &str,
        page: Option<&str>,
        validators: Option<&str>,
        accept_gzip: bool,
        head: bool,
        details: Option<&str>,
        version: &str,
    ) -> Result<Reply, Decline> {
        let feeds = self.feeds.clone();
        let root = self.root.clone();
        let feed = feed.to_owned();
        let has_context = page.is_some();
        let page = page.map(str::to_owned);
        let details = details.map(str::to_owned);
        // A task that ended without an answer is the service's own failure; the fed view's own reason
        // travels with the page's answer, never as a header.
        let answer = tokio::task::spawn_blocking(move || {
            crate::home_fed::answer(&feeds, &root, &feed, page.as_deref(), details.as_deref())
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

/// The held dashboard, and whether this read may ask the collector for a refresh (a Details read never does).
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

/// `withOfferedViews`: the dashboard answer names the views this server builds.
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

/// The fed request's per-request facts, as `home-feed.ts` writes them.
fn feed_header(
    platform: &str,
    secure: bool,
    now: i64,
    updated_at: &str,
    produced: &Value,
) -> Option<String> {
    let mut feed = serde_json::Map::new();
    feed.insert("platform".into(), json!(platform));
    feed.insert("secure".into(), json!(secure));
    feed.insert("now".into(), json!(now));
    feed.insert("updatedAt".into(), json!(updated_at));
    for key in ["dashboard", "opens", "antigravity"] {
        feed.insert(key.into(), produced.get(key)?.clone());
    }
    String::from_utf8(aac_views::js_json::write(&Value::Object(feed))).ok()
}

/// The TS legacy answer's shape from the same reads: the rendered dashboard, the profile rows, the
/// composed inventory, `view: null`, and — when this request was declined — the reason's own line in
/// `decline`, which the page draws in place of a view. No reason means nothing was produced to decline.
fn legacy(
    dashboard: &[u8],
    inputs: &Inputs,
    root: &std::path::Path,
    decline: Option<Decline>,
) -> Option<Vec<u8>> {
    let manifest = crate::profile_reads::desktop_manifest(root)?;
    let composed = crate::profile_reads::compose_manifest(manifest.as_deref())?;
    let opens = match fed::prepare_opens(&aac_views::js_json::write(&inputs.opens)) {
        Ok(opens) => opens,
        Err(_) => return None,
    };
    let profiles = match fed::profiles_with_opens(&composed, &opens) {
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
        // The defaults: mac, and the account and the generation are both required.
        assert!(
            details_query(&request(
                Method::GET,
                "/api/views/details?platform=mac&id=a&at=2026-11-30T12:00:00.000Z"
            ))
            .is_some()
        );
        // No platform member reads mac, as Home's query does.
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
        // Nothing was produced to decline: no reason key, and the bytes are the ones the route always wrote.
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
        // The keys before it keep the route's order, and the page reads one answer, never a header of its own.
        let declined = legacy(b"{}", &inputs, root.path(), Some(Decline::Locale)).expect("answer");
        let text = String::from_utf8(declined).expect("UTF-8");
        assert!(
            text.ends_with(
                r#""view":null,"decline":"Home cannot be shown: this browser's number or date formats could not be proven. Refresh to try again."}"#
            ),
            "{text}"
        );
    }
}
