//! HTTP fixture server for developing and photographing the Leptos dashboard.

mod analytics;
mod status;

use axum::Router;
use axum::body::{Body, Bytes, to_bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::{
    bundle,
    ui::{self, FRAME_ROUTES, SW_RUNTIME},
};

const DAY_MS: i64 = 86_400_000;

struct Fixtures {
    leptos: PathBuf,
    public: PathBuf,
    packaged_ui: Option<PackagedUi>,
    status_path: PathBuf,
    status: Mutex<Value>,
}

struct PackagedUi {
    files: BTreeMap<String, Bytes>,
}

impl PackagedUi {
    fn load(workspace: &Path) -> crate::build::Result<Option<Self>> {
        let dir = workspace.join("dist/ui");
        let path = dir.join("ui-build-manifest.json");
        if !path.is_file() {
            return Ok(None);
        }
        let manifest = crate::build::read_json(&path)?;
        if manifest["schemaVersion"] != 3 {
            return Err("Unsupported fixture UI manifest schema.".into());
        }
        let files = ui::list_files(&dir)?;
        bundle::verify_precompressed(&dir, &manifest, &files)?;
        let payload = bundle::read_manifest_payload(&dir, &manifest, &files)?;
        for name in ["app/index.html", "sw.js", SW_RUNTIME] {
            if !payload.contains_key(name) {
                return Err(format!("Missing packaged fixture file: {name}.").into());
            }
        }
        ui::validate_manifest_stamps(workspace, &manifest, || Ok(payload[SW_RUNTIME].clone()))?;
        Ok(Some(Self {
            files: payload
                .into_iter()
                .map(|(name, bytes)| (name, Bytes::from(bytes)))
                .collect(),
        }))
    }

    fn route(&self, path: &str) -> Option<Response> {
        let name = if FRAME_ROUTES.contains(&path) {
            "app/index.html"
        } else {
            path.strip_prefix('/')?
        };
        let bytes = self.files.get(name)?.clone();
        Some(
            (
                StatusCode::OK,
                [
                    (header::CONTENT_TYPE, mime(Path::new(name))),
                    (header::CACHE_CONTROL, "no-cache"),
                ],
                bytes,
            )
                .into_response(),
        )
    }
}

pub(crate) fn run(root: &Path, args: &[String]) -> Result<(), Box<dyn Error>> {
    let [command, rest @ ..] = args else {
        return Err("Usage: aac-xtask dev serve [port] [fixture.json]".into());
    };
    if command != "serve" || rest.len() > 2 {
        return Err("Usage: aac-xtask dev serve [port] [fixture.json]".into());
    }

    let port = rest.first().map_or(Ok(8790), |port| port.parse::<u16>())?;
    let dashboard = root.join("web-dashboard");
    let leptos = dashboard.join("leptos");
    let status_path = rest.get(1).map_or_else(
        || leptos.join("fixtures/status-design-view.json"),
        PathBuf::from,
    );
    let status = read_json(&status_path)?;
    let packaged_ui = PackagedUi::load(root).unwrap_or_else(|err| {
        eprintln!("Fixture server rejected the packaged UI: {err} Run bun run build.");
        None
    });
    let state = Arc::new(Fixtures {
        leptos,
        public: dashboard.join("public"),
        packaged_ui,
        status_path,
        status: Mutex::new(status),
    });
    let server = Router::new().fallback(serve_request).with_state(state);
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let listener = tokio::net::TcpListener::bind(("0.0.0.0", port)).await?;
            let port = listener.local_addr()?.port();
            println!("fixture server on http://0.0.0.0:{port}/app/status");
            axum::serve(listener, server).await
        })?;
    Ok(())
}

async fn serve_request(State(fixtures): State<Arc<Fixtures>>, request: Request) -> Response {
    let now = Utc::now();
    let path = request.uri().path();
    if let Some(reply) = fixtures.static_route(path, request.headers()) {
        return reply;
    }

    match (request.method(), path) {
        (_, "/__reset") => status::reset(&fixtures),
        (_, "/api/auth/check") => success(json!({
            "authenticated": true, "authRequired": true, "username": "fixture", "accessMode": "password",
        })),
        (_, "/api/auth/setup") => success(json!({"configured": true, "sessionTimeoutHours": 720})),
        (&Method::GET, "/api/accounts/analytics") => {
            analytics::empty(request.uri().query().unwrap_or_default(), now)
        }
        (&Method::GET, "/api/views/analytics") => fixtures.analytics_view(request.headers(), now),
        (&Method::POST, "/api/views/analytics") => {
            let is_json = request
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.split(';').next())
                .is_some_and(|media| media.trim().eq_ignore_ascii_case("application/json"));
            if !is_json {
                return json_response(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    json!({
                        "error": "Send the Analytics view context as JSON.",
                        "code": "analytics_context_content_type",
                    }),
                );
            }
            let Ok(bytes) = to_bytes(request.into_body(), 4 * 1024 * 1024).await else {
                return StatusCode::PAYLOAD_TOO_LARGE.into_response();
            };
            if !serde_json::from_slice::<Value>(&bytes)
                .is_ok_and(analytics_context_has_object_shape)
            {
                return json_response(
                    StatusCode::BAD_REQUEST,
                    json!({
                        "error": "The page context is not the shape this view needs.",
                        "code": "analytics_context_invalid",
                    }),
                );
            }
            fixtures.analytics_view(&HeaderMap::new(), now)
        }
        (&Method::GET, "/api/scoreboard") => fixtures.scoreboard(),
        (&Method::GET, "/api/status") => status::view(&fixtures, now),
        (&Method::POST, "/api/status/answers") => {
            let Ok(bytes) = to_bytes(request.into_body(), 2 * 1024 * 1024).await else {
                return StatusCode::PAYLOAD_TOO_LARGE.into_response();
            };
            let data = if bytes.is_empty() {
                Ok(json!({}))
            } else {
                serde_json::from_slice(&bytes)
            };
            match data {
                Ok(data) => status::answers(&fixtures, &data),
                Err(_) => StatusCode::BAD_REQUEST.into_response(),
            }
        }
        (&Method::GET, path) => dashboard_read(path, now).unwrap_or_else(not_found),
        _ => not_found(),
    }
}

impl Fixtures {
    fn fixture(&self, name: &str) -> Result<Value, Box<dyn Error>> {
        read_json(&self.leptos.join("fixtures").join(name))
    }

    fn static_route(&self, path: &str, headers: &HeaderMap) -> Option<Response> {
        if let Some(reply) = self.packaged_ui.as_ref().and_then(|ui| ui.route(path)) {
            return Some(reply);
        }
        let reply = match path {
            path if path == "/__fixture/start-cover" || FRAME_ROUTES.contains(&path) => {
                match fs::read_to_string(self.leptos.join("index.html")) {
                    Ok(html) => response(
                        StatusCode::OK,
                        "text/html; charset=utf-8",
                        html.replace("{{PKG}}", "/app/pkg")
                            .replace("{{CSS}}", "/app/app.css"),
                    ),
                    Err(err) => fixture_error(&err),
                }
            }
            "/__fixture/offline-cover" => file(&self.leptos.join("fixtures/offline-cover.html")),
            "/sw.js" | "/sw-runtime.js" => not_found(),
            "/status-bar.css" | "/sw-route.js" | "/computers.json" | "/manifest.webmanifest" => {
                file(&self.public.join(&path[1..]))
            }
            "/app/app.css" => file(&self.leptos.join("style/app.css")),
            "/app/MartianMono.ttf" => file(&self.leptos.join("fonts/MartianMono.ttf")),
            _ => {
                let name = basename(path)?;
                if path.starts_with("/api/status/files/") {
                    return Some(media(
                        &self.leptos.join("fixtures/media").join(name),
                        headers,
                    ));
                }
                let dir = if path.starts_with("/app/marks/") {
                    self.leptos.join("src/ui/marks")
                } else if path.starts_with("/app/pkg/") {
                    self.leptos.join("pkg")
                } else if path.starts_with("/assets/") {
                    self.public.join("assets")
                } else if let Some(stem) = name.strip_suffix(".mjs")
                    && path.strip_prefix('/') == Some(name)
                    && !stem.is_empty()
                    && stem
                        .bytes()
                        .all(|byte| byte.is_ascii_lowercase() || byte == b'-')
                {
                    self.public.clone()
                } else {
                    return None;
                };
                file(&dir.join(name))
            }
        };
        Some(reply)
    }

    fn scoreboard(&self) -> Response {
        let result = self.fixture("scoreboard-view.json").and_then(|mut view| {
            view["byModel"] = self.fixture("scoreboard-by-model.json")?;
            Ok(view)
        });
        match result {
            Ok(view) => success(view),
            Err(err) => fixture_error(err.as_ref()),
        }
    }

    fn analytics_view(&self, headers: &HeaderMap, now: DateTime<Utc>) -> Response {
        let view = match self.fixture("analytics-view.json") {
            Ok(view) => view,
            Err(err) => return fixture_error(err.as_ref()),
        };
        let now = now.timestamp_millis();
        let facts = json!({
            "key": "7d", "updatedAt": iso(now - 60_000), "asOf": now - 60_000, "stale": false,
            "refreshError": null, "refreshing": false, "activity": {
                "status": "ok", "refreshing": false, "totals": true, "scanning": false,
            },
            "refreshingRemote": [], "scanning": [], "rangeFrom": now - 7 * DAY_MS,
            "resolution": "hour", "availableFrom": now - 30 * DAY_MS, "accountIds": [],
        });
        let head = &view["usage"]["head"];
        let head_only = headers
            .get("x-aac-analytics-context")
            .and_then(|header| header.to_str().ok())
            .is_some_and(|text| text.contains("\"headOnly\":true"));
        success(if head_only {
            json!({"head": head, "facts": facts})
        } else {
            json!({"view": view, "head": head, "facts": facts})
        })
    }
}

fn analytics_context_has_object_shape(context: Value) -> bool {
    context["zone"].is_object()
        && context
            .get("dashboard")
            .filter(|dashboard| !dashboard.is_null())
            .is_none_or(|dashboard| {
                dashboard.is_object() && dashboard.get("accounts").is_none_or(Value::is_array)
            })
}

fn dashboard_read(path: &str, now: DateTime<Utc>) -> Option<Response> {
    let value = match path {
        "/api/accounts/dashboard" => json!({
            "schemaVersion": 1, "updatedAt": iso(now.timestamp_millis()), "accounts": [], "providers": [],
            "settings": {"refreshIntervalSeconds": 60, "hiddenProviders": [], "hiddenAccountIds": [], "trayHiddenProviders": []},
        }),
        "/api/accounts/settings" => json!({"refreshIntervalSeconds": 60}),
        "/api/accounts/preferences" => json!({"timeZone": "America/New_York"}),
        "/api/claude/desktop-profiles" => json!({"profiles": []}),
        "/api/antigravity/profiles" => {
            json!({"schemaVersion": 1, "hostId": "ubuntu", "profiles": []})
        }
        "/api/app-updates/status" => json!({"job": null}),
        "/api/accounts/logins" => json!({
            "version": 1, "generatedAt": iso(now.timestamp_millis()), "rows": [],
            "counts": {"total": 0, "needsYou": 0, "expiring": 0}, "notes": [],
        }),
        "/api/accounts/logins/delivery" => json!({
            "version": 1, "generatedAt": iso(now.timestamp_millis()), "checkedAt": null,
            "computers": [], "accounts": [], "kinds": [], "logins": [],
        }),
        "/api/accounts/registry" => {
            json!({"providers": [], "accounts": [], "jobs": [], "trash": []})
        }
        "/api/auth/session" => json!({
            "username": "fixture", "otherBrowsers": 0, "secureTransport": true, "managedBy": "config",
        }),
        "/api/auth/devices" => json!({"devices": []}),
        "/api/auth/network" => json!({
            "trustLocalNetwork": false, "connection": {"peer": "127.0.0.1", "trusted": true}, "canTurnOn": false,
        }),
        path if path
            .strip_prefix("/api/accounts/")
            .and_then(|rest| rest.strip_suffix("/reset-claims"))
            .is_some_and(|account| !account.is_empty() && !account.contains('/')) =>
        {
            json!({"status": "ok", "grants": [], "history": [], "pendingAttempt": null})
        }
        _ => return None,
    };
    Some(success(value))
}

fn read_json(path: &Path) -> Result<Value, Box<dyn Error>> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

fn iso(ms: i64) -> Option<String> {
    aac_num::ecma::to_iso_string(ms)
}

fn success(value: Value) -> Response {
    json_response(StatusCode::OK, value)
}

fn json_response(status: StatusCode, value: Value) -> Response {
    response(status, "application/json", value.to_string())
}

fn response(status: StatusCode, mime: &'static str, body: impl Into<Body>) -> Response {
    (
        status,
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, "no-store"),
        ],
        body.into(),
    )
        .into_response()
}

fn fixture_error(err: &dyn Error) -> Response {
    eprintln!("fixture server: {err}");
    StatusCode::INTERNAL_SERVER_ERROR.into_response()
}

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, Body::from("not found")).into_response()
}

fn basename(path: &str) -> Option<&str> {
    let name = path.trim_end_matches('/').rsplit('/').next()?;
    (!matches!(name, "" | "." | "..") && !name.contains(['\\', ':'])).then_some(name)
}

fn mime(path: &Path) -> &'static str {
    match path.extension().and_then(|ext| ext.to_str()) {
        Some("mjs" | "js") => "text/javascript",
        Some("webmanifest") => "application/manifest+json",
        Some("mp4") => "video/mp4",
        Some("jpg") => "image/jpeg",
        Some("png") => "image/png",
        Some("wasm") => "application/wasm",
        Some("css") => "text/css",
        Some("ttf") => "font/ttf",
        Some("svg") => "image/svg+xml",
        Some("html") => "text/html; charset=utf-8",
        Some("json") => "application/json",
        _ => "application/octet-stream",
    }
}

fn file(path: &Path) -> Response {
    match fs::read(path) {
        Ok(bytes) => response(StatusCode::OK, mime(path), bytes),
        Err(_) => not_found(),
    }
}

fn media(path: &Path, headers: &HeaderMap) -> Response {
    let Ok(bytes) = fs::read(path) else {
        return not_found();
    };
    let total = bytes.len();
    let mut reply = Response::builder()
        .header(header::CONTENT_TYPE, mime(path))
        .header(header::ACCEPT_RANGES, "bytes");
    let (start, end) = match headers
        .get(header::RANGE)
        .and_then(|value| value.to_str().ok())
        .and_then(byte_range)
    {
        None => {
            return reply
                .header(header::CONTENT_LENGTH, total)
                .body(Body::from(bytes))
                .unwrap_or_else(|err| fixture_error(&err));
        }
        Some(range) => range,
    };
    let last = total.saturating_sub(1);
    let (start, end) = match (start, end) {
        (Some(start), end) => (start, end.map_or(last, |end| end.min(last))),
        (None, Some(suffix)) => (total.saturating_sub(suffix), last),
        (None, None) => (0, last),
    };
    let body = if let Some(part) = bytes.get(start..=end).filter(|part| !part.is_empty()) {
        reply = reply
            .status(StatusCode::PARTIAL_CONTENT)
            .header(
                header::CONTENT_RANGE,
                format!("bytes {start}-{end}/{total}"),
            )
            .header(header::CONTENT_LENGTH, part.len());
        Body::from(part.to_vec())
    } else {
        reply = reply
            .status(StatusCode::RANGE_NOT_SATISFIABLE)
            .header(header::CONTENT_RANGE, format!("bytes */{total}"));
        Body::empty()
    };
    reply.body(body).unwrap_or_else(|err| fixture_error(&err))
}

fn byte_range(raw: &str) -> Option<(Option<usize>, Option<usize>)> {
    let first = raw.split(',').next()?.trim();
    let (start, end) = first.strip_prefix("bytes=")?.split_once('-')?;
    let number = |text: &str| {
        if text.is_empty() {
            Some(None)
        } else {
            text.parse().ok().map(Some)
        }
    };
    Some((number(start)?, number(end)?))
}
