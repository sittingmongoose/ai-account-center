//! The Analytics route group served by the native front door: the capture setting on both
//! platforms (its file and admission are platform-free) and the composed analytics answer.
//! The admission order, the error bodies and the JSON encoding preserve the original route's
//! (`account-analytics-routes.ts`), so the recorded M0 contracts stay byte-equal: a browser or bar
//! session only, the dashboard origin for the analytics read and for a capture write, the exact
//! query keys, and the capture body `{"cwd": <boolean>}`.
use super::{DashboardAccess, DashboardPrincipal, Reply};
use aac_core::Cause;
use axum::{
    body::to_bytes,
    extract::Request,
    http::{Method, header},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// One request to the owner host (the running private service, or the in-process one a
/// worker-less boot starts): its [`super::owner_host::ServiceReply`], or `None` when no owner answers.
pub(super) type Hop = Arc<dyn Fn(String, String, Vec<(String, String)>) -> HopFuture + Send + Sync>;

/// The hop's future: the service reply, shared with the route's own `Send` requirement.
pub(super) type HopFuture =
    Pin<Box<dyn std::future::Future<Output = Option<super::owner_host::ServiceReply>> + Send>>;

/// The capture setting's file, from the one private-file registry (`analytics-capture`).
const CAPTURE: &str = "analytics-capture";
/// The query keys the Analytics read admits, in the route's order.
const QUERY_KEYS: [&str; 8] = [
    "platform", "range", "provider", "account", "refresh", "tz", "from", "to",
];
const PRESETS: [&str; 7] = ["24h", "7d", "30d", "90d", "month", "all", "custom"];
const MAX_CUSTOM_DAYS: i64 = 36_525;
const MAX_VIEW_CONTEXT_BYTES: usize = 4 * 1024 * 1024;

const INVALID_QUERY: &str =
    "Select a valid platform, time range, provider, account, and refresh flag.";
use crate::analytics_route::INVALID_RANGE;
const INVALID_TZ: &str = "Select a valid IANA time zone.";
const INVALID_PROVIDER: &str = "Select a provider that this server reports.";

/// The paths this owner answers (GET also covers HEAD).
pub(super) fn owns(method: &Method, path: &str) -> bool {
    if is_view(path) {
        return matches!(*method, Method::GET | Method::HEAD | Method::POST);
    }
    if path.contains("/api/accounts/analytics") {
        let path = path.strip_suffix('/').unwrap_or(path);
        let method = if *method == Method::HEAD {
            Some(Method::GET)
        } else {
            Some(method.clone())
        };
        return match path {
            "/api/accounts/analytics" => method.as_ref() == Some(&Method::GET),
            "/api/accounts/analytics/capture" => {
                method.as_ref() == Some(&Method::GET) || method.as_ref() == Some(&Method::PUT)
            }
            _ => false,
        };
    }
    false
}

pub(super) fn is_view(path: &str) -> bool {
    path.trim_end_matches('/') == "/api/views/analytics"
}

/// A read with a JSON body. The front door authenticates it before the view handler reads the body.
pub(super) fn view_post(method: &Method, path: &str) -> bool {
    *method == Method::POST && is_view(path)
}

fn no_store(mut reply: Reply) -> Reply {
    super::set_header(&mut reply, "cache-control", "no-store");
    reply
}

fn headless(reply: Reply, head: bool) -> Reply {
    if !head {
        return reply;
    }
    let mut reply = reply;
    *reply.body_mut() = axum::body::Body::empty();
    reply
}

fn refused(status: u16, code: &str, message: &str) -> Reply {
    no_store(super::error(status, code, message))
}

fn unavailable() -> Reply {
    let mut reply = refused(
        503,
        "analytics_unavailable",
        "Account analytics could not be read safely. Try again.",
    );
    super::set_header(&mut reply, "retry-after", "1");
    reply
}

/// The request's admitted principal, or the reply the TypeScript route gives it. An open-mode
/// read (auth off, GET/HEAD) is open to the network (owner's F4 = B); a write never is.
fn session(access: &DashboardAccess, method: &Method) -> Result<(), Reply> {
    match &access.principal {
        DashboardPrincipal::Anonymous if access.open_read(method) => Ok(()),
        DashboardPrincipal::Anonymous => {
            Err(refused(401, "auth_required", "Authentication required"))
        }
        DashboardPrincipal::Device { .. } => Err(refused(
            403,
            "device_scope",
            "This action needs a signed-in dashboard session.",
        )),
        DashboardPrincipal::Browser { .. } => Ok(()),
    }
}

/// `{cwd: <boolean>}` from the file. Missing or unreadable settings keep the default on.
fn read_capture(root: &Path) -> Value {
    json!({ "cwd": crate::analytics_route::capture_cwd(root) })
}

// The socket test subscribes only to its own fixture root. Signal after the real lease
// refuses a claim so the test can release it without guessing when the handler got there.
#[cfg(test)]
pub(super) static CAPTURE_LEASE_BLOCKED: std::sync::Mutex<
    Option<(PathBuf, tokio::sync::oneshot::Sender<()>)>,
> = std::sync::Mutex::new(None);

/// Keep the registered writer lease through cache cleanup and receipt construction. Persist
/// before clearing so a failed cleanup can be retried while capture is disabled.
fn save_capture(root: &Path, cwd: bool) -> Result<Value, ()> {
    let rows = aac_files::registry::rows().map_err(|_| ())?;
    let owners = super::native_settings::owners();
    let started = Instant::now();
    let file = loop {
        match owners.claim(rows, CAPTURE, root, None) {
            Ok(file) => break file,
            Err(error)
                if error.cause == Cause::Busy && started.elapsed() < Duration::from_secs(2) =>
            {
                #[cfg(test)]
                {
                    let mut observer = CAPTURE_LEASE_BLOCKED
                        .lock()
                        .expect("capture lease observer");
                    if observer.as_ref().is_some_and(|(path, _)| path == root)
                        && let Some((_, reached)) = observer.take()
                    {
                        let _ = reached.send(());
                    }
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(_) => return Err(()),
        }
    };
    let mut bytes = serde_json::to_vec(&json!({ "cwd": cwd })).map_err(|_| ())?;
    bytes.push(b'\n');
    file.replace_settings(&bytes).map_err(|_| ())?;
    let receipt = if cwd {
        json!({ "cwd": true })
    } else {
        let (mut folders, caches) = clear_remote_cwds(root)?;
        if let Some(engine) =
            crate::analytics_storage::host(root).and_then(|host| host.analytics_engine())
        {
            folders += aac_store::analytics_cache::clear_remote_folders(&engine).map_err(|_| ())?;
        }
        json!({ "cwd": false, "cleared": { "folders": folders, "caches": caches } })
    };
    drop(file);
    Ok(receipt)
}

/// `clearAnalyticsRemoteCwds`: every host's remote cache loses its saved working folders, and a
/// cache the loader would discard is removed. Returns `(folders, caches)`.
fn clear_remote_cwds(root: &Path) -> Result<(u64, u64), ()> {
    const REMOTE_CACHE_CAP: u64 = 32 * 1024 * 1024;
    let directory = root.join("cache").join("analytics-remote-v1");
    let computers = match serde_json::from_str::<Value>(include_str!(
        "../../../../web-dashboard/public/computers.json"
    )) {
        Ok(Value::Object(map)) => map.keys().cloned().collect::<Vec<_>>(),
        _ => return Err(()),
    };
    let mut folders = 0u64;
    let mut caches = 0u64;
    for host in computers {
        let file = directory.join(format!("{host}.json"));
        let meta = match std::fs::symlink_metadata(&file) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err(()),
        };
        if !meta.file_type().is_file() {
            continue;
        }
        use aac_files::read::{Ancestors, Read, ReadPolicy};

        let policy = ReadPolicy::capped(REMOTE_CACHE_CAP).ancestors(Ancestors::NoLinkBelow(root));
        let value = match aac_files::read::read(&file, &policy) {
            Read::Bytes(bytes, _) => serde_json::from_slice::<Value>(&bytes).ok(),
            Read::Absent => continue,
            Read::TooLarge | Read::Unreadable(_) => None,
            _ => return Err(()),
        };
        let Some(mut value) = value.filter(Value::is_object) else {
            match std::fs::remove_file(&file) {
                Ok(()) => caches += 1,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return Err(()),
            }
            continue;
        };
        let Some(sessions) = value.get_mut("sessions").and_then(Value::as_object_mut) else {
            continue;
        };
        let mut changed = 0u64;
        for evidence in sessions.values_mut() {
            let Some(item) = evidence.as_object_mut() else {
                continue;
            };
            if item.get("cwd").is_some_and(|cwd| !cwd.is_null()) {
                item.insert("cwd".into(), Value::Null);
                changed += 1;
            }
        }
        if changed == 0 {
            continue;
        }
        let body = aac_views::js_json::write(&value);
        aac_files::share::write_atomically(
            &directory,
            &format!("{host}.json"),
            &String::from_utf8_lossy(&body),
            0o600,
        )
        .map_err(|_| ())?;
        folders += changed;
    }
    Ok((folders, caches))
}

/// One query key's single string value; a repeated key is not a string, as Express's array is not.
fn query_pairs(query: Option<&str>) -> Option<Vec<(String, String)>> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    for (key, value) in url::form_urlencoded::parse(query.unwrap_or("").as_bytes()) {
        let key = key.into_owned();
        if pairs.iter().any(|(seen, _)| *seen == key) {
            return None;
        }
        pairs.push((key, value.into_owned()));
    }
    Some(pairs)
}

fn get<'a>(pairs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    pairs
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.as_str())
}

/// `isCalendarDate`: a real `YYYY-MM-DD` day, 1970 or later.
fn calendar_date(value: &str) -> Option<i64> {
    let bytes = value.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    if !bytes
        .iter()
        .enumerate()
        .all(|(index, byte)| matches!(index, 4 | 7) || byte.is_ascii_digit())
    {
        return None;
    }
    let year: i64 = value.get(..4)?.parse().ok()?;
    let month: i64 = value.get(5..7)?.parse().ok()?;
    let day: i64 = value.get(8..10)?.parse().ok()?;
    if year < 1970 || !(1..=12).contains(&month) {
        return None;
    }
    let days = aac_num::civil::days_in_month(year, month);
    if day < 1 || day > days {
        return None;
    }
    Some(aac_num::civil::days_from_civil(year, month, day))
}

/// The route's query guard: `Some(path_and_query)` when admitted, else the 400 reply.
fn admitted_analytics(raw: Option<&str>, providers: &[&str]) -> Result<Option<String>, Reply> {
    let Some(pairs) = query_pairs(raw) else {
        return Err(refused(400, "invalid_query", INVALID_QUERY));
    };
    if pairs
        .iter()
        .any(|(key, _)| !QUERY_KEYS.contains(&key.as_str()))
    {
        return Err(refused(400, "invalid_query", INVALID_QUERY));
    }
    let platform = get(&pairs, "platform").unwrap_or("mac");
    let range = get(&pairs, "range").unwrap_or("7d");
    let provider = get(&pairs, "provider").unwrap_or("all");
    let account = get(&pairs, "account").unwrap_or("all");
    let refresh = get(&pairs, "refresh");
    let account_ok = !account.is_empty()
        && account.len() <= 320
        && account.as_bytes()[0].is_ascii_alphanumeric()
        && account.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b':' | b'@' | b'.' | b'_' | b'+' | b'-')
        });
    if !matches!(platform, "mac" | "windows")
        || !account_ok
        || !matches!(refresh, None | Some("true" | "false"))
    {
        return Err(refused(400, "invalid_query", INVALID_QUERY));
    }
    if !PRESETS.contains(&range) {
        return Err(refused(400, "invalid_range", INVALID_RANGE));
    }
    if provider != "all" && provider != "other" && !providers.contains(&provider) {
        return Err(refused(400, "invalid_provider", INVALID_PROVIDER));
    }
    // validateAccountAnalyticsRangeShape: the clock-free parts of the range.
    if let Some(tz) = get(&pairs, "tz")
        && crate::analytics_route::approved_time_zone(tz).is_none()
    {
        return Err(refused(400, "invalid_tz", INVALID_TZ));
    }
    let (from, to) = (get(&pairs, "from"), get(&pairs, "to"));
    if range == "custom" {
        let (Some(from), Some(to)) = (from.and_then(calendar_date), to.and_then(calendar_date))
        else {
            return Err(refused(400, "invalid_range", INVALID_RANGE));
        };
        if from > to || to - from + 1 > MAX_CUSTOM_DAYS {
            return Err(refused(400, "invalid_range", INVALID_RANGE));
        }
    } else if from.is_some() || to.is_some() {
        return Err(refused(400, "invalid_range", INVALID_RANGE));
    }
    Ok(raw.map(str::to_owned).filter(|query| !query.is_empty()))
}

/// Whether the path is the capture setting (the rest of the group is the composed read).
pub(super) fn is_capture(path: &str) -> bool {
    path.trim_end_matches('/')
        .ends_with("/api/accounts/analytics/capture")
}

/// The capture setting: always answered here, on both platforms.
pub(super) async fn capture(
    request: Request,
    root: PathBuf,
    writes: Arc<tokio::sync::Mutex<()>>,
) -> Reply {
    let head = request.method() == Method::HEAD;
    let Some(access) = request.extensions().get::<DashboardAccess>().cloned() else {
        return super::service_error();
    };
    if let Err(reply) = session(&access, request.method()) {
        return headless(reply, head);
    }
    let raw_query = request.uri().query().map(str::to_owned);
    if raw_query.is_some_and(|query| !query.is_empty()) {
        return headless(
            refused(400, "invalid_query", "Unexpected capture settings query."),
            head,
        );
    }
    if matches!(*request.method(), Method::GET | Method::HEAD) {
        return headless(no_store(super::response(200, read_capture(&root))), head);
    }
    if !access.origin_present || !access.same_origin {
        return headless(
            refused(
                403,
                "origin_required",
                "Capture settings require the dashboard origin.",
            ),
            head,
        );
    }
    let is_json = request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|media| media.trim().eq_ignore_ascii_case("application/json"));
    if !is_json {
        return headless(
            no_store(super::response(
                415,
                json!({"error":"Capture settings require application/json."}),
            )),
            head,
        );
    }
    let body = axum::body::to_bytes(request.into_body(), 4096).await;
    let Ok(body) = body else {
        return headless(
            refused(
                400,
                "invalid_body",
                r#"Send {"cwd": true} or {"cwd": false}."#,
            ),
            head,
        );
    };
    let Some(cwd) = exact_cwd(&body) else {
        return headless(
            refused(
                400,
                "invalid_body",
                r#"Send {"cwd": true} or {"cwd": false}."#,
            ),
            head,
        );
    };
    let write = writes.lock_owned().await;
    let saved = tokio::task::spawn_blocking(move || {
        let _write = write;
        save_capture(&root, cwd)
    })
    .await;
    let reply = match saved {
        Ok(Ok(receipt)) => no_store(super::response(200, receipt)),
        _ => refused(500, "save_failed", "Capture settings could not be saved."),
    };
    headless(reply, head)
}

/// The composed read, including the public receipt when the native owner is unavailable.
#[allow(clippy::too_many_arguments)]
pub(super) async fn analytics(
    access: Option<DashboardAccess>,
    raw_query: Option<String>,
    head: bool,
    cross_site: bool,
    accept_gzip: bool,
    if_none_match: Option<String>,
    no_cache: bool,
    hop: Option<Hop>,
) -> Reply {
    let Some(access) = access else {
        return super::service_error();
    };
    headless(
        composed(
            access,
            raw_query.as_deref(),
            cross_site,
            head,
            accept_gzip,
            if_none_match.as_deref(),
            no_cache,
            hop,
        )
        .await,
        head,
    )
}

/// The exact one-field body `{"cwd": <boolean>}`. Like `JSON.parse`, a repeated key keeps the
/// last value; any other member or a non-object is refused.
fn exact_cwd(body: &[u8]) -> Option<bool> {
    let map = serde_json::from_slice::<serde_json::Map<String, Value>>(body).ok()?;
    (map.len() == 1)
        .then(|| map.get("cwd").and_then(Value::as_bool))
        .flatten()
}

#[allow(clippy::too_many_arguments)]
async fn composed(
    access: super::DashboardAccess,
    raw_query: Option<&str>,
    cross_site: bool,
    head: bool,
    accept_gzip: bool,
    if_none_match: Option<&str>,
    no_cache: bool,
    hop: Option<Hop>,
) -> Reply {
    if let Err(reply) = session(&access, &Method::GET) {
        return reply;
    }
    if !access.same_origin || cross_site {
        return refused(
            403,
            "origin_required",
            "Account analytics requires the dashboard origin.",
        );
    }
    let providers: Vec<&str> = aac_providers::analytics_provider_table()
        .into_iter()
        .map(|(id, _, _)| id)
        .collect();
    let query = match admitted_analytics(raw_query, &providers) {
        Ok(query) => query,
        Err(reply) => return reply,
    };
    let principal = access.read_principal().unwrap_or_else(|| {
        json!({
            "kind":"session",
            "id": access.session_key(),
            "role":"admin",
        })
        .to_string()
    });
    let uri = match query.as_deref() {
        Some(query) => format!("/api/accounts/analytics?{query}"),
        None => "/api/accounts/analytics".to_owned(),
    };
    let force_refresh =
        url::form_urlencoded::parse(query.as_deref().unwrap_or_default().as_bytes())
            .any(|(key, value)| key == "refresh" && value == "true");
    let reload = force_refresh || no_cache;
    let mut hop_headers: Vec<(String, String)> = Vec::new();
    if !head && accept_gzip {
        hop_headers.push((
            crate::compress::ACCEPT_GZIP_HEADER.to_owned(),
            "1".to_owned(),
        ));
    }
    if !reload && let Some(inm) = if_none_match {
        hop_headers.push(("if-none-match".to_owned(), inm.to_owned()));
    }
    if no_cache {
        hop_headers.push(("cache-control".to_owned(), "no-cache".to_owned()));
    }
    if let Some(hop) = hop
        && let Some(reply) = hop(uri, principal, hop_headers).await
    {
        if reply.status == 503 {
            return unavailable();
        }
        if reply.status == 304 {
            let mut out = super::empty(304);
            if let Some(etag) = reply
                .headers
                .get(header::ETAG)
                .and_then(|v| v.to_str().ok())
            {
                super::set_header(&mut out, "etag", etag);
            }
            if let Some(vary) = reply
                .headers
                .get(header::VARY)
                .and_then(|v| v.to_str().ok())
            {
                super::set_header(&mut out, "vary", vary);
            }
            return no_store(out);
        }
        let gzip = reply
            .headers
            .get(header::CONTENT_ENCODING)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|enc| enc.eq_ignore_ascii_case("gzip"));
        let raw_len = reply
            .headers
            .get(crate::compress::RAW_LENGTH_HEADER)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or_else(|| reply.body.len());
        let etag = reply
            .headers
            .get(header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
            .unwrap_or_else(|| crate::compress::weak_etag_sha1(&reply.body));
        if reply.status == 200 && !reload && crate::compress::not_modified(if_none_match, &etag) {
            let mut out = super::empty(304);
            super::set_header(&mut out, "etag", &etag);
            if raw_len >= crate::compress::MIN_COMPRESS_BYTES {
                crate::compress::append_vary(out.headers_mut(), "Accept-Encoding");
            }
            return no_store(out);
        }
        let mut out = super::json_bytes_tagged(reply.status, reply.body, raw_len, gzip, &etag);
        if raw_len >= crate::compress::MIN_COMPRESS_BYTES
            || reply.headers.contains_key(header::VARY)
        {
            crate::compress::append_vary(out.headers_mut(), "Accept-Encoding");
        }
        return no_store(out);
    }
    unavailable()
}

/// The URI-encoded JSON page-state facts the frame sends with the view request (`x-aac-analytics-context`).
pub(super) const CONTEXT_HEADER: &str = "x-aac-analytics-context";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ZoneFacts {
    from: i64,
    to: i64,
    offsets: Vec<[i64; 2]>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BoxSpec {
    w: f64,
    h: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct HeatSpec {
    w: Option<f64>,
    #[serde(default)]
    h: Option<f64>,
    #[serde(default)]
    cell_w: Option<f64>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ViewSizes {
    trend: Option<BoxSpec>,
    daily: Option<BoxSpec>,
    heat: Option<HeatSpec>,
    focus: Option<BoxSpec>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PageCtx {
    range: String,
    #[serde(default)]
    from: Option<i64>,
    #[serde(default)]
    to: Option<i64>,
    #[serde(default)]
    prov: String,
    #[serde(default)]
    split: bool,
    #[serde(default)]
    cache: bool,
    #[serde(default)]
    donut: String,
    #[serde(default)]
    heat: String,
    #[serde(default)]
    cbm_sort: String,
    #[serde(default)]
    open: Vec<String>,
    #[serde(default)]
    compare: Vec<String>,
    #[serde(default)]
    collapsed: Vec<String>,
    #[serde(default)]
    donut_open: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ViewContext {
    probe: Vec<String>,
    zone: ZoneFacts,
    #[serde(default)]
    zone_name: String,
    #[serde(default)]
    now: Option<i64>,
    page: PageCtx,
    #[serde(default)]
    sizes: ViewSizes,
    #[serde(default)]
    dashboard: Option<Value>,
}

/// The answer's shape, for both the public route and the private fixture read: the version-7 view, the header words
/// the page draws between refreshes, and the facts the frame decides freshness, coverage and polling from.
fn envelope(view: Value, head: Value, facts: Value) -> Value {
    json!({ "view": view, "head": head, "facts": facts })
}

fn view_unavailable() -> Reply {
    refused(
        503,
        "analytics_view_unavailable",
        "The Analytics view could not be composed safely. Try again.",
    )
}

/// The version-7 Analytics view. POST carries the context as JSON so account data fits through proxies.
/// GET and HEAD keep accepting the old context header for already open dashboards.
pub(super) async fn analytics_view(request: Request, hop: Option<Hop>) -> Reply {
    let Some(access) = request.extensions().get::<DashboardAccess>() else {
        return super::service_error();
    };
    if let Err(reply) = session(access, &Method::GET) {
        return reply;
    }
    let post = request.method() == Method::POST;
    let cross_site = super::header(request.headers(), "sec-fetch-site") == Some("cross-site");
    if !access.same_origin || cross_site || (post && !access.origin_present) {
        return refused(
            403,
            "origin_required",
            "Account analytics requires the dashboard origin.",
        );
    }
    let providers: Vec<&str> = aac_providers::analytics_provider_table()
        .into_iter()
        .map(|(id, _, _)| id)
        .collect();
    let query = match admitted_analytics(request.uri().query(), &providers) {
        Ok(query) => query,
        Err(reply) => return reply,
    };
    let principal = json!({
        "kind":"session",
        "id": access.session_key(),
        "role":"admin",
    })
    .to_string();
    let head = request.method() == Method::HEAD;
    let context = if post {
        let json = super::header(request.headers(), "content-type")
            .and_then(|value| value.split(';').next())
            .is_some_and(|media| media.trim().eq_ignore_ascii_case("application/json"));
        if !json {
            return refused(
                415,
                "analytics_context_content_type",
                "Send the Analytics view context as JSON.",
            );
        }
        match tokio::time::timeout(
            Duration::from_secs(10),
            to_bytes(request.into_body(), MAX_VIEW_CONTEXT_BYTES),
        )
        .await
        {
            Ok(Ok(bytes)) => parse_view_context(&bytes),
            Ok(Err(error)) => {
                if std::error::Error::source(&error)
                    .is_some_and(|source| source.is::<http_body_util::LengthLimitError>())
                {
                    return context_too_large();
                }
                return refused(
                    400,
                    "analytics_context_read_failed",
                    "The page context could not be read. Try again.",
                );
            }
            Err(_) => {
                return refused(
                    408,
                    "analytics_context_timeout",
                    "The page context took too long to arrive. Try again.",
                );
            }
        }
    } else {
        let Some(context) = super::header(request.headers(), CONTEXT_HEADER) else {
            return refused(
                400,
                "analytics_context_required",
                "The Analytics view needs the page's context.",
            );
        };
        if context.len() > MAX_VIEW_CONTEXT_BYTES {
            return context_too_large();
        }
        // An open dashboard from before the upgrade may still send plain ASCII JSON.
        let decoded;
        let context = if context.trim_start().starts_with('{') {
            context
        } else if let Some(text) = crate::home_fed::uri_decode(context) {
            decoded = text;
            &decoded
        } else {
            return invalid_context();
        };
        parse_view_context(context.as_bytes())
    };
    let Some(context) = context else {
        return invalid_context();
    };
    let uri = match query.as_deref() {
        Some(query) => format!("/api/accounts/analytics?{query}"),
        None => "/api/accounts/analytics".to_owned(),
    };
    let Some(hop) = hop else { return unavailable() };
    let Some(reply) = hop(uri, principal, Vec::new()).await else {
        return unavailable();
    };
    if reply.status != 200 {
        return unavailable();
    }
    let payload: Value = match serde_json::from_slice(&reply.body) {
        Ok(payload) => payload,
        Err(_) => return unavailable(),
    };
    let server_now = aac_core::UtcMs::now().ok().map(|t| t.get() as i64);
    // The page's own clock titles its own words, exactly as its composer did; without one the server's clock.
    let Some(now) = context.now.or(server_now) else {
        return super::service_error();
    };
    let composed = tokio::task::spawn_blocking(move || compose(&payload, &context, now)).await;
    let Some(Some(answer)) = composed.ok() else {
        return view_unavailable();
    };
    let mut out = no_store(super::json_bytes(200, aac_views::js_json::write(&answer)));
    if head {
        *out.body_mut() = axum::body::Body::empty();
    }
    out
}

fn context_too_large() -> Reply {
    refused(
        413,
        "analytics_context_too_large",
        "The page context is too large.",
    )
}

fn invalid_context() -> Reply {
    refused(
        400,
        "analytics_context_invalid",
        "The page context is not the shape this view needs.",
    )
}

fn parse_view_context(bytes: &[u8]) -> Option<ViewContext> {
    let shape: Value = serde_json::from_slice(bytes).ok()?;
    if !shape["zone"].is_object()
        || shape
            .get("dashboard")
            .filter(|dashboard| !dashboard.is_null())
            .is_some_and(|dashboard| {
                !dashboard.is_object() || dashboard.get("accounts").is_some_and(|a| !a.is_array())
            })
    {
        return None;
    }
    serde_json::from_slice(bytes).ok()
}

/// The page state the composition runs on.
fn page_state(context: &ViewContext) -> aac_views::analytics_usage::PageState {
    aac_views::analytics_usage::PageState {
        range: context.page.range.clone(),
        from: context.page.from,
        to: context.page.to,
        prov: context.page.prov.clone(),
        heat: if context.page.heat.is_empty() {
            "cost".into()
        } else {
            context.page.heat.clone()
        },
        donut: if context.page.donut.is_empty() {
            "tokens".into()
        } else {
            context.page.donut.clone()
        },
        cbm_sort: if context.page.cbm_sort.is_empty() {
            "cost".into()
        } else {
            context.page.cbm_sort.clone()
        },
        donut_open: context.page.donut_open.clone(),
        split: context.page.split,
        cache: context.page.cache,
    }
}

fn sizes(context: &ViewContext) -> aac_views::analytics_usage_view::Sizes {
    aac_views::analytics_usage_view::Sizes {
        trend: context.sizes.trend.as_ref().map(|b| (b.w, b.h)),
        daily: context.sizes.daily.as_ref().map(|b| (b.w, b.h)),
        heat: context.sizes.heat.as_ref().map(|h| (h.w, h.h, h.cell_w)),
    }
}

/// `compose`: the version-7 view (or only the header, for the tick) and the frame's facts, from one answer and the
/// page's own facts. A locale or zone the layer cannot prove is `None`, never an invented view.
fn compose(payload: &Value, context: &ViewContext, now: i64) -> Option<Value> {
    let style = aac_num::intl::proven_style(&context.probe)?;
    let zone =
        aac_num::intl::Zone::proven(context.zone.from, context.zone.to, &context.zone.offsets)?;
    let page = page_state(context);
    let minute = now.div_euclid(60_000) * 60_000;
    let dashboard = context.dashboard.as_ref();
    let (usage, paths, data) = aac_views::analytics_usage_view::usage_view_with_data(
        payload,
        &page,
        now,
        &context.zone_name,
        &zone,
        style,
        &sizes(context),
    )
    .ok()?;
    let head = usage.get("head")?.clone();
    let hidden = dashboard
        .map(|d| aac_views::analytics_accounts::hidden_providers(Some(d)))
        .unwrap_or_default();
    let open: std::collections::HashSet<String> = context.page.open.iter().cloned().collect();
    let compare: std::collections::HashSet<String> = context.page.compare.iter().cloned().collect();
    let collapsed: std::collections::HashSet<String> =
        context.page.collapsed.iter().cloned().collect();
    let quota_ctx = aac_views::analytics_quota_view::Ctx {
        now: minute,
        dashboard,
        hidden: Some(&hidden),
        open: &open,
        collapsed: &collapsed,
        focus_width: context.sizes.focus.as_ref().map(|b| b.w),
        focus_height: context.sizes.focus.as_ref().map(|b| b.h),
        compare: &compare,
    };
    let quota =
        aac_views::analytics_quota_view::quota_view(payload, &quota_ctx, &zone, style).ok()?;
    let accounts =
        aac_views::analytics_accounts::accounts(payload, dashboard, Some(&hidden), minute).ok()?;
    let agenda =
        aac_views::analytics_accounts::agenda_view(&accounts, minute, &zone, style).ok()?;
    let view = aac_views::analytics_usage_view::analytics_slint_model(
        &page,
        &usage,
        &quota,
        &aac_views::analytics_accounts::agenda_json(&agenda),
        &paths,
    );
    Some(envelope(view, head, facts(payload, &data)))
}

/// The facts the frame decides freshness, coverage, polling and check-in from, in the shape its page rules read.
fn facts(payload: &Value, data: &aac_views::analytics_usage::ActivityData) -> Value {
    let parse = |text: Option<&Value>| {
        text.and_then(Value::as_str)
            .and_then(aac_num::ecma::parse_instant)
    };
    let as_of = match payload.get("asOf") {
        Some(value) => parse(Some(value)),
        None => parse(payload.get("updatedAt")),
    }
    .or(data.fetched);
    let activity = payload.get("activity").cloned().unwrap_or(Value::Null);
    let scanning = activity
        .get("sources")
        .and_then(Value::as_array)
        .is_some_and(|sources| {
            sources
                .iter()
                .any(|source| source.get("state").and_then(Value::as_str) == Some("scanning"))
        });
    let totals = match activity.get("totals") {
        Some(Value::Null) | None => false,
        Some(Value::Bool(false)) => false,
        Some(_) => true,
    };
    let scanning_tools: Vec<Value> = aac_views::analytics_usage_head::host_progress(payload)
        .into_iter()
        .filter(|progress| progress.scanning > 0)
        .map(|progress| json!({ "done": progress.done, "total": progress.total }))
        .collect();
    let account_ids: Vec<&str> = payload
        .get("accounts")
        .and_then(Value::as_array)
        .map(|accounts| {
            accounts
                .iter()
                .filter_map(|account| account.get("id").and_then(Value::as_str))
                .collect()
        })
        .unwrap_or_default();
    json!({
        "key": data.api_key.clone(),
        "updatedAt": payload.get("updatedAt").cloned().unwrap_or(Value::Null),
        "asOf": as_of,
        "stale": payload.get("stale").and_then(Value::as_bool).unwrap_or(false),
        "refreshError": payload.get("refreshError").cloned().unwrap_or(Value::Null),
        "refreshing": payload.get("refreshing").and_then(Value::as_bool).unwrap_or(false) || data.refreshing,
        "activity": { "status": data.status.clone(), "refreshing": data.refreshing, "totals": totals, "scanning": scanning },
        "refreshingRemote": data.refreshing_remote.clone(),
        "scanning": scanning_tools,
        "readAt": data.fetched,
        "rangeFrom": data.api_from,
        "resolution": data.resolution,
        "availableFrom": data.available_from,
        "accountIds": account_ids,
    })
}

/// The private fixture read (the kit's own `aac-http`): `{"payload": <answer>, "context": <the page's context>}`
/// composes exactly what the public route serves, so a check can draw a view the server under test could not
/// build from its own empty store. Made-up data only; the service's boot secret and principal admit it.
pub(crate) fn compose_envelope(bytes: &[u8]) -> Result<Vec<u8>, aac_views::decline::Decline> {
    use aac_views::decline::Decline;
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Envelope {
        payload: Value,
        context: String,
    }
    let envelope: Envelope = crate::json_object::from_slice(bytes, &["payload", "context"])
        .map_err(|_| Decline::Shape)?;
    let context: ViewContext =
        serde_json::from_str(&envelope.context).map_err(|_| Decline::Shape)?;
    let now = context
        .now
        .or_else(|| aac_core::UtcMs::now().ok().map(|t| t.get() as i64))
        .ok_or(Decline::Unsupported)?;
    compose(&envelope.payload, &context, now)
        .map(|answer| aac_views::js_json::write(&answer))
        .ok_or(Decline::Unsupported)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    const PROVIDERS: [&str; 3] = ["claude", "codex", "zai"];

    fn access() -> DashboardAccess {
        access_with(true, true)
    }

    fn access_with(origin_present: bool, same_origin: bool) -> DashboardAccess {
        DashboardAccess {
            auth_enabled: true,
            principal: DashboardPrincipal::Browser {
                username: "fixture".into(),
            },
            secure_transport: true,
            plain_transport: false,
            trusted_peer: false,
            same_origin,
            origin_present,
            local_access: true,
            session_id: Some("fixture".into()),
            credential_transport: "direct-loopback",
            direct_loopback: true,
            lan_proxy: false,
            client_address: None,
        }
    }

    async fn post_view_body(body: axum::body::Body) -> Reply {
        let request = Request::builder()
            .method(Method::POST)
            .uri("/api/views/analytics")
            .extension(access())
            .header(header::CONTENT_TYPE, "application/json")
            .body(body)
            .expect("Analytics POST request");
        analytics_view(request, None).await
    }

    #[tokio::test(start_paused = true)]
    async fn analytics_post_that_stalls_mid_body_times_out() {
        use axum::body::{Body, Bytes};
        use futures_util::{StreamExt, stream};

        let initial = stream::iter([Ok::<_, std::io::Error>(Bytes::from_static(b"{"))]);
        let reply = post_view_body(Body::from_stream(initial.chain(stream::pending()))).await;
        assert_eq!(reply.status(), 408);
        let body = to_bytes(reply.into_body(), 4096).await.unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["code"], "analytics_context_timeout");
    }

    #[tokio::test]
    async fn analytics_post_with_an_interrupted_body_is_a_bad_request() {
        use axum::body::{Body, Bytes};
        use futures_util::stream;

        let reply = post_view_body(Body::from_stream(stream::iter([
            Ok(Bytes::from_static(b"{")),
            Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "fixture stream interrupted",
            )),
        ])))
        .await;
        assert_eq!(reply.status(), 400);
        let body = to_bytes(reply.into_body(), 4096).await.unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["code"], "analytics_context_read_failed");
    }

    /// X2: the capture write's origin gate, with same-origin assumed and no Origin header.
    /// The fixture used to set origin_present from same_origin, so dropping the
    /// origin_present half of the guard kept every test green.
    #[tokio::test]
    async fn a_capture_write_without_an_origin_header_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let mut request = Request::builder()
            .method(Method::POST)
            .uri("/api/accounts/analytics/capture")
            .body(axum::body::Body::from("{}"))
            .unwrap();
        request.extensions_mut().insert(access_with(false, true));
        let reply = capture(
            request,
            dir.path().to_path_buf(),
            Arc::new(tokio::sync::Mutex::new(())),
        )
        .await;
        assert_eq!(reply.status(), 403);
        let bytes = axum::body::to_bytes(reply.into_body(), 4096).await.unwrap();
        assert!(
            String::from_utf8_lossy(&bytes).contains("origin_required"),
            "{bytes:?}"
        );
    }

    async fn assert_retryable_unavailable(hop: Option<Hop>) {
        let reply = composed(
            access(),
            Some("range=all"),
            false,
            false,
            false,
            None,
            false,
            hop,
        )
        .await;
        assert_eq!(reply.status(), axum::http::StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(reply.headers()["cache-control"], "no-store");
        assert_eq!(reply.headers()["retry-after"], "1");
        let bytes = axum::body::to_bytes(reply.into_body(), 4096)
            .await
            .expect("unavailable body");
        assert_eq!(
            serde_json::from_slice::<Value>(&bytes).expect("unavailable json"),
            json!({
                "error": "Account analytics could not be read safely. Try again.",
                "code": "analytics_unavailable"
            })
        );
    }

    #[tokio::test]
    async fn the_view_route_serves_the_recorded_page_view() {
        let record: Value = serde_json::from_str(include_str!(
            "../../../../tests/spec/views/analytics/cases.json"
        ))
        .expect("the recorded cases parse");
        let case = &record["cases"][0];
        let page = &case["page"];
        let context = json!({
            "probe": record["probe"].clone(),
            "zone": record["zone"].clone(),
            "zoneName": record["zoneName"].clone(),
            "now": record["now"].clone(),
            "page": {
                "range": page["range"].clone(),
                "from": page["from"].clone(),
                "to": page["to"].clone(),
                "prov": page["prov"].clone(),
                "split": page["split"].clone(),
                "cache": page["cache"].clone(),
                "donut": page["donut"].clone(),
                "heat": page["heat"].clone(),
                "cbmSort": page["cbmSort"].clone(),
                "open": page["open"].clone(),
                "compare": page["compare"].clone(),
                "collapsed": page["collapsed"].clone(),
                "donutOpen": page["donutOpen"].clone(),
            },
            "sizes": page["sizes"].clone(),
            "dashboard": case["dashboard"].clone(),
        });
        let body = std::sync::Arc::new(
            serde_json::to_vec(&case["payload"]).expect("the recorded answer serialises"),
        );
        let hop: Hop = Arc::new(move |_, _, _| {
            let body = body.clone();
            Box::pin(async move {
                Some(super::super::owner_host::ServiceReply {
                    status: 200,
                    headers: axum::http::HeaderMap::new(),
                    body: axum::body::Bytes::from((*body).clone()),
                })
            })
        });
        let mut request = Request::builder()
            .uri("/api/views/analytics?range=7d&platform=mac&provider=all&account=all")
            .header(CONTEXT_HEADER, context.to_string())
            .body(axum::body::Body::empty())
            .unwrap();
        request.extensions_mut().insert(access());
        let reply = analytics_view(request, Some(hop)).await;
        assert_eq!(reply.status(), axum::http::StatusCode::OK);
        assert_eq!(reply.headers()["cache-control"], "no-store");
        let bytes = axum::body::to_bytes(reply.into_body(), 4 * 1024 * 1024)
            .await
            .expect("the view body");
        let answer: Value = serde_json::from_slice(&bytes).expect("the answer parses");
        assert_eq!(
            answer["view"], case["views"]["view"],
            "the served view is the recorded one"
        );
        assert_eq!(
            answer["head"], case["views"]["head"],
            "the header words are the recorded ones"
        );
        assert_eq!(answer["facts"]["key"], "7d");
        assert_eq!(answer["facts"]["resolution"], "hour");
        assert_eq!(
            answer["facts"]["accountIds"],
            json!([
                "claude-1",
                "claude-2",
                "codex-1",
                "codex-2",
                "zai-1",
                "muse-1",
                "qwen-1",
                "kimi-1",
                "opencode-1",
                "mistral-1",
                "antigravity-1",
                "claude-3",
                "cursor-1"
            ])
        );
        assert!(
            answer["facts"]["asOf"].as_i64().is_some(),
            "the answer's own instant"
        );
        assert_eq!(answer["facts"]["refreshing"], false);
        assert_eq!(answer["facts"]["stale"], false);
        assert!(
            answer["facts"]["readAt"].as_i64().is_some(),
            "the instant the header's relative words are written from"
        );
    }

    /// The page's recorded context, in the header's shape.
    fn recorded_context(record: &Value, case: &Value) -> Value {
        let page = &case["page"];
        json!({
            "probe": record["probe"].clone(),
            "zone": record["zone"].clone(),
            "zoneName": record["zoneName"].clone(),
            "now": record["now"].clone(),
            "page": {
                "range": page["range"].clone(),
                "from": page["from"].clone(),
                "to": page["to"].clone(),
                "prov": page["prov"].clone(),
                "split": page["split"].clone(),
                "cache": page["cache"].clone(),
                "donut": page["donut"].clone(),
                "heat": page["heat"].clone(),
                "cbmSort": page["cbmSort"].clone(),
                "open": page["open"].clone(),
                "compare": page["compare"].clone(),
                "collapsed": page["collapsed"].clone(),
                "donutOpen": page["donutOpen"].clone(),
            },
            "sizes": page["sizes"].clone(),
            "dashboard": case["dashboard"].clone(),
        })
    }

    #[test]
    fn the_fixture_read_composes_the_recorded_page_view() {
        let record: Value = serde_json::from_str(include_str!(
            "../../../../tests/spec/views/analytics/cases.json"
        ))
        .expect("the recorded cases parse");
        let case = &record["cases"][1];
        let body = json!({
            "payload": case["payload"].clone(),
            "context": recorded_context(&record, case).to_string(),
        })
        .to_string();
        let bytes = compose_envelope(body.as_bytes()).expect("the fixture composer answers");
        let answer: Value = serde_json::from_slice(&bytes).expect("the fixture answer parses");
        first_difference(&answer["view"], &case["views"]["view"]);
        assert_eq!(answer["view"], case["views"]["view"]);
        assert_eq!(answer["head"], case["views"]["head"]);
        assert_eq!(answer["facts"]["key"], "7d");
    }

    /// Prints the path of the first difference between two JSON documents (a failing comparison's map is unreadable).
    fn first_difference(left: &Value, right: &Value) {
        fn walk(left: &Value, right: &Value, path: &str) -> Option<String> {
            match (left, right) {
                (Value::Object(a), Value::Object(b)) => {
                    for (key, value) in a {
                        let at = format!("{path}/{key}");
                        match b.get(key) {
                            None => return Some(format!("{at}: only left")),
                            Some(other) => {
                                if let Some(seen) = walk(value, other, &at) {
                                    return Some(seen);
                                }
                            }
                        }
                    }
                    for key in b.keys() {
                        if !a.contains_key(key) {
                            return Some(format!("{path}/{key}: only right"));
                        }
                    }
                    None
                }
                (Value::Array(a), Value::Array(b)) => {
                    if a.len() != b.len() {
                        return Some(format!("{path}: {} vs {} items", a.len(), b.len()));
                    }
                    a.iter()
                        .zip(b)
                        .enumerate()
                        .find_map(|(i, (x, y))| walk(x, y, &format!("{path}/{i}")))
                }
                (a, b) if a == b => None,
                (a, b) => Some(format!(
                    "{path}: {} vs {}",
                    a.to_string().chars().take(160).collect::<String>(),
                    b.to_string().chars().take(160).collect::<String>()
                )),
            }
        }
        if let Some(path) = walk(left, right, "") {
            panic!("the fixture read's view differs at {path}");
        }
    }

    #[test]
    fn the_fixture_read_refuses_a_body_that_is_not_the_envelope() {
        for body in [
            br#"{}"#.as_slice(),
            br#"{"payload":{}}"#,
            br#"{"context":"{}"}"#,
            br#"{"payload":{},"context":"{}"}"#,
            br#"{"payload":{},"context":"{}","extra":1}"#,
        ] {
            assert!(
                compose_envelope(body).is_err(),
                "{}",
                String::from_utf8_lossy(body)
            );
        }
    }

    #[tokio::test]
    async fn the_view_route_requires_the_page_context_and_the_origin() {
        for (site, status) in [("same-origin", 400), ("cross-site", 403)] {
            let mut request = Request::builder()
                .uri("/api/views/analytics?range=7d")
                .header("sec-fetch-site", site)
                .body(axum::body::Body::empty())
                .unwrap();
            request.extensions_mut().insert(access());
            assert_eq!(analytics_view(request, None).await.status(), status);
        }
    }

    #[tokio::test]
    async fn an_owner_decline_is_a_retryable_public_unavailable_reply() {
        let hop: Hop = Arc::new(|_, _, _| {
            Box::pin(async {
                Some(super::super::owner_host::ServiceReply {
                    status: 503,
                    headers: axum::http::HeaderMap::new(),
                    body: axum::body::Bytes::from_static(
                        br#"{"error":"TypeScript read fallback required"}"#,
                    ),
                })
            })
        });
        assert_retryable_unavailable(Some(hop)).await;
    }

    #[tokio::test]
    async fn a_missing_owner_is_a_retryable_public_unavailable_reply() {
        assert_retryable_unavailable(None).await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn analytics_deep_delivers_a_completed_large_owner_reply() {
        use axum::body::to_bytes;
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        use tokio::net::UnixListener;

        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("owner socket directory");
        let root = dir.path().canonicalize().expect("owner root");
        let boot = "0123456789abcdef01234567";
        let secret = "a".repeat(64);
        let run = root.join("run");
        let endpoint = root.join(format!("aac-http-{boot}"));
        std::fs::create_dir(&run).expect("run directory");
        std::fs::create_dir(&endpoint).expect("owner socket directory");
        std::fs::set_permissions(&endpoint, std::fs::Permissions::from_mode(0o700))
            .expect("owner directory mode");
        let socket = endpoint.join("http.sock");
        let listener = UnixListener::bind(&socket).expect("owner socket");
        std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600))
            .expect("owner socket mode");
        let descriptor = run.join("aac-http.json");
        std::fs::write(
            &descriptor,
            json!({
                "ccsDir": root, "socketPath": socket, "secret": secret, "bootId": boot
            })
            .to_string(),
        )
        .expect("owner descriptor");
        std::fs::set_permissions(&descriptor, std::fs::Permissions::from_mode(0o600))
            .expect("descriptor mode");
        let link =
            super::super::service_link::ServiceLink::load(&root).expect("fixture owner link");
        let size = 16 * 1024 * 1024;
        let owner = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.expect("public connection");
            let mut stream = BufReader::new(stream);
            let expected = format!("x-aac-boot-secret: {secret}\r\n");
            let mut authenticated = false;
            loop {
                let mut line = String::new();
                assert!(
                    stream
                        .read_line(&mut line)
                        .await
                        .expect("owner request header")
                        > 0
                );
                if line == "\r\n" {
                    break;
                }
                authenticated |= line == expected;
            }
            assert!(authenticated);
            let body = format!(r#"{{"points":["{}",42]}}"#, "a".repeat(size));
            let headers = format!(
                "HTTP/1.1 200 OK\r\nx-aac-service-boot: {boot}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            stream
                .write_all(headers.as_bytes())
                .await
                .expect("owner headers");
            let _ = stream.write_all(body.as_bytes()).await;
        });
        let hop: Hop = Arc::new(move |uri, principal, _| {
            let link = link.clone();
            Box::pin(async move { link.request("GET", &uri, &principal, &[], None).await })
        });
        let reply = composed(
            access(),
            Some("range=all"),
            false,
            false,
            false,
            None,
            false,
            Some(hop),
        )
        .await;
        assert_eq!(reply.status(), 200);
        let bytes = to_bytes(reply.into_body(), size + 1024)
            .await
            .expect("complete public response");
        assert!(bytes.len() > size);
        assert!(bytes.ends_with(b",42]}"));
        owner.await.expect("owner task");
    }

    #[test]
    fn the_guard_admits_the_route_defaults() {
        assert!(matches!(admitted_analytics(None, &PROVIDERS), Ok(None)));
        assert_eq!(
            admitted_analytics(Some("range=7d&tz=UTC"), &PROVIDERS).ok(),
            Some(Some("range=7d&tz=UTC".to_owned()))
        );
        assert_eq!(
            admitted_analytics(
                Some("range=custom&from=2026-11-01&to=2026-11-19"),
                &PROVIDERS
            )
            .ok(),
            Some(Some(
                "range=custom&from=2026-11-01&to=2026-11-19".to_owned()
            ))
        );
    }

    #[test]
    fn the_guard_refuses_each_named_error() {
        for query in [
            "fixture=invalid",
            "range=7d&range=30d",
            "platform=linux",
            "account=-bad",
            "refresh=yes",
        ] {
            assert!(admitted_analytics(Some(query), &PROVIDERS).is_err());
        }
        for query in [
            "range=8d",
            "range=custom",
            "range=custom&from=2026-11-02&to=2026-11-01",
        ] {
            assert!(
                admitted_analytics(Some(query), &PROVIDERS).is_err(),
                "{query}"
            );
        }
        assert!(admitted_analytics(Some("range=7d&from=2026-11-01"), &PROVIDERS).is_err());
        assert!(admitted_analytics(Some("tz=+05:00"), &PROVIDERS).is_err());
        assert!(admitted_analytics(Some("provider=retired"), &PROVIDERS).is_err());
        assert!(admitted_analytics(Some("provider=other"), &PROVIDERS).is_ok());
        assert!(admitted_analytics(Some("provider=all"), &PROVIDERS).is_ok());
    }

    #[test]
    fn the_capture_body_is_exactly_one_boolean() {
        assert_eq!(exact_cwd(br#"{"cwd":true}"#), Some(true));
        assert_eq!(exact_cwd(br#"{"cwd":false}"#), Some(false));
        for body in [
            &br#"{}"#[..],
            br#"{"cwd":1}"#,
            br#"{"cwd":true,"x":1}"#,
            br#"[]"#,
        ] {
            assert_eq!(exact_cwd(body), None, "{}", String::from_utf8_lossy(body));
        }
    }

    #[test]
    fn capture_round_trips_and_turning_off_clears_remote_folders() {
        let dir = tempfile::tempdir().expect("temp");
        let root = dir.path();
        assert_eq!(read_capture(root), json!({ "cwd": true }));
        save_capture(root, false).expect("write");
        assert_eq!(read_capture(root), json!({ "cwd": false }));
        let caches = root.join("cache/analytics-remote-v1");
        std::fs::create_dir_all(&caches).expect("caches");
        std::fs::write(
            caches.join("mac.json"),
            br#"{"sessions":{"s1":{"cwd":"/x"},"s2":{"cwd":null}}}"#,
        )
        .expect("cache");
        assert_eq!(clear_remote_cwds(root), Ok((1, 0)));
        let saved: Value =
            serde_json::from_slice(&std::fs::read(caches.join("mac.json")).expect("read"))
                .expect("json");
        assert_eq!(saved["sessions"]["s1"]["cwd"], Value::Null);
        // A cache the loader would discard is removed, never left holding folders.
        std::fs::write(caches.join("windows.json"), b"not json").expect("cache");
        assert_eq!(clear_remote_cwds(root), Ok((0, 1)));
        assert!(!caches.join("windows.json").exists());
    }

    #[test]
    fn calendar_dates_are_real_days_from_1970() {
        assert!(calendar_date("2026-11-19").is_some());
        assert!(calendar_date("2024-02-29").is_some());
        for value in [
            "1969-12-31",
            "2026-02-29",
            "2026-13-01",
            "2026-1-01",
            "2026-11-32",
        ] {
            assert!(calendar_date(value).is_none(), "{value}");
        }
    }

    /// F4 (owner's B): the capture read answers a LAN peer in open mode; the same peer's write
    /// keeps main's 401. REVIEW-r12 B4 was this gate widened before its read/write split.
    #[tokio::test]
    async fn capture_reads_in_open_mode_and_refuses_the_write() {
        let root = tempfile::tempdir().expect("temporary root");
        let open = DashboardAccess {
            auth_enabled: false,
            principal: DashboardPrincipal::Anonymous,
            session_id: None,
            ..access()
        };
        let read = Request::builder()
            .method(Method::GET)
            .uri("/api/accounts/analytics/capture")
            .extension(open.clone())
            .body(axum::body::Body::empty())
            .expect("read request");
        let reply = capture(
            read,
            root.path().to_owned(),
            Arc::new(tokio::sync::Mutex::new(())),
        )
        .await;
        assert_eq!(reply.status(), 200, "the open-mode read is served");

        let write = Request::builder()
            .method(Method::POST)
            .uri("/api/accounts/analytics/capture")
            .extension(open)
            .body(axum::body::Body::from(r#"{"cwd":false}"#))
            .expect("write request");
        let reply = capture(
            write,
            root.path().to_owned(),
            Arc::new(tokio::sync::Mutex::new(())),
        )
        .await;
        assert_eq!(
            reply.status(),
            401,
            "the open-mode write keeps auth_required"
        );
    }
}
