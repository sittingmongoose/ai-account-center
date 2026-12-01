//! Public lifecycle routes on the authenticated Rust dashboard.
use super::{DashboardAccess, DashboardPrincipal, Reply, error, response};
use axum::{extract::Request, http::Method, response::IntoResponse};
use serde_json::json;
use std::path::Path;

#[derive(Clone, Copy)]
pub(super) enum Route {
    SigninCommand,
    Trash,
}

impl Route {
    pub(super) fn of(method: &Method, path: &str) -> Option<Self> {
        let path = path.strip_suffix('/').unwrap_or(path);
        if !matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS) {
            return None;
        }
        match path {
            "/api/accounts/signin-command" => Some(Self::SigninCommand),
            "/api/accounts/trash" => Some(Self::Trash),
            _ => None,
        }
    }
}

pub(super) fn admit(request: &Request) -> Result<&DashboardAccess, Reply> {
    let access = request
        .extensions()
        .get::<DashboardAccess>()
        .ok_or_else(super::service_error)?;
    match access.principal {
        DashboardPrincipal::Anonymous => {
            Err(error(401, "auth_required", "Authentication required"))
        }
        DashboardPrincipal::Device { .. } => Err(super::routes::device_scope()),
        DashboardPrincipal::Browser { .. } => Ok(access),
    }
}

pub(super) async fn mutation_body(
    request: Request,
) -> Result<serde_json::Map<String, serde_json::Value>, Reply> {
    mutation_body_class(request, BODY_CAP, Class::Ordinary).await
}

/// The admission for a change that deletes accounts, purges data, spends a provider reset or
/// installs software. Identical to [`mutation_body`] plus the secure-hop gate (AUTH-AUDIT F2).
pub(super) async fn destructive_body(
    request: Request,
) -> Result<serde_json::Map<String, serde_json::Value>, Reply> {
    mutation_body_class(request, BODY_CAP, Class::Destructive).await
}

pub(super) async fn mutation_body_capped(
    request: Request,
    cap: usize,
) -> Result<serde_json::Map<String, serde_json::Value>, Reply> {
    mutation_body_class(request, cap, Class::Ordinary).await
}

async fn mutation_body_class(
    request: Request,
    cap: usize,
    class: Class,
) -> Result<serde_json::Map<String, serde_json::Value>, Reply> {
    admission(&request, cap, class)?;
    // The front door already imposed Express's parser cap. Lifecycle also checks
    // the serialized object, including when the request was sent in chunks.
    let bytes = axum::body::to_bytes(request.into_body(), 100 * 1024)
        .await
        .map_err(|_| super::invalid_body())?;
    if bytes.is_empty() {
        return Ok(serde_json::Map::new());
    }
    let body: serde_json::Map<String, serde_json::Value> =
        serde_json::from_slice(&bytes).map_err(|_| super::invalid_body())?;
    if serde_json::to_vec(&body).map_or(true, |bytes| bytes.len() > cap) {
        return Err(super::invalid_body());
    }
    Ok(body)
}

const BODY_CAP: usize = 8 * 1024;
pub(super) const WEB_SESSION_BODY_CAP: usize = 48 * 1024;

/// What a lifecycle change may leave behind, and so how strong its hop must be.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Ordinary,
    Destructive,
}

pub(super) fn mutation_admission(request: &Request) -> Result<(), Reply> {
    admission(request, BODY_CAP, Class::Ordinary)
}

pub(super) fn mutation_admission_capped(request: &Request, cap: usize) -> Result<(), Reply> {
    admission(request, cap, Class::Ordinary)
}

fn admission(request: &Request, cap: usize, class: Class) -> Result<(), Reply> {
    use axum::http::header::{CONTENT_LENGTH, TRANSFER_ENCODING};

    let access = admit(request)?;
    if request.uri().query().is_some() {
        return Err(unexpected_query());
    }
    if !access.origin_present || !access.same_origin {
        return Err(error(
            403,
            "origin_required",
            "This change requires the dashboard origin.",
        ));
    }
    let declared = request.headers().get(CONTENT_LENGTH);
    if (declared.is_none() && !request.headers().contains_key(TRANSFER_ENCODING))
        || !super::native_owners::json_content(request)
    {
        return Err(error(
            415,
            "json_required",
            "This change requires application/json.",
        ));
    }
    if declared
        .and_then(|length| length.to_str().ok()?.parse::<usize>().ok())
        .is_some_and(|length| length > cap)
    {
        return Err(super::invalid_body());
    }
    if class == Class::Destructive {
        secure_hop(access)?;
    }
    Ok(())
}

/// The origin header defends a browser; any other client chooses both `Origin` and `Host`, so
/// the hop itself must be secure before a change deletes, purges, spends or installs. Direct
/// loopback is secure by construction (`policy.rs`), so the dashboard computer keeps working.
///
/// A trusted local network is not a hop: `Connection::secure` counts `trusted` for the credential
/// rules, so with `trust_local_network: true` a plain LAN peer reads as secure — and a session
/// minted on that hop can be replayed from a peer the trust ranges do not cover, where the
/// transport it recorded is `plain` (AU-1). So the peer's own standing decides: a plain hop from a
/// peer inside `trusted_networks` carries the change (the owner's signed-in LAN dashboard), and a
/// plain hop from any other peer never does.
pub(super) fn secure_hop(access: &DashboardAccess) -> Result<(), Reply> {
    if destructive_hop(access) {
        return Ok(());
    }
    Err(error(
        403,
        "secure_transport_required",
        "This change needs the secure dashboard address (HTTPS or a tunnel).",
    ))
}

/// Whether this hop may carry a destructive change (AU-1): secure and not a plain network hop, or
/// a plain hop whose own peer is inside the install's `trusted_networks`.
///
/// Every destructive route asks this one question, so none can answer it differently: the
/// lifecycle bodies through [`secure_hop`], the reset grant and claim in `reset_routes`, the saved
/// web-session deletion in `native_owners::lifecycle_sessions`, and the settings, preferences and
/// visibility saves in `native_settings`.
pub(super) fn destructive_hop(access: &DashboardAccess) -> bool {
    access.secure_transport && (!access.plain_transport || access.trusted_peer)
}

fn signin_command(query: &str) -> Reply {
    let mut provider = None;
    let mut profile = None;
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        match key.as_ref() {
            "provider" if provider.is_none() => provider = Some(value),
            "profile" if profile.is_none() => profile = Some(value),
            _ => return invalid_action_body(),
        }
    }
    let Some(profile) = profile.filter(|name| crate::antigravity_runtime::profile_id_ok(name))
    else {
        return invalid_action_body();
    };
    if provider.as_deref() != Some("antigravity") {
        return invalid_action_body();
    }
    response(
        200,
        json!({"host":"ubuntu","command":format!("ai-account-center antigravity signin {profile}")}),
    )
}

pub(super) fn invalid_action_body() -> Reply {
    error(400, "invalid_body", "The request could not be completed.")
}

pub(super) fn options(allow: &'static str, length: &'static str) -> Reply {
    (
        [
            (axum::http::header::ALLOW, allow),
            (axum::http::header::CONTENT_TYPE, "text/plain"),
            (axum::http::header::CONTENT_LENGTH, length),
            (axum::http::header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        allow,
    )
        .into_response()
}

pub(super) fn unexpected_query() -> Reply {
    error(
        400,
        "unexpected_query",
        "This request does not take a query string.",
    )
}

pub(super) async fn handle(root: &Path, route: Route, request: Request) -> Reply {
    if request.method() == Method::OPTIONS {
        return options("GET, HEAD", "9");
    }
    if let Err(reply) = admit(&request) {
        return reply;
    }
    let query = request.uri().query();
    if query.is_some() && matches!(route, Route::Trash) {
        return unexpected_query();
    }
    let mut reply = match route {
        Route::SigninCommand => signin_command(query.unwrap_or_default()),
        Route::Trash => {
            let root = root.to_path_buf();
            let entries =
                tokio::task::spawn_blocking(move || crate::claude_account_store::list_trash(&root))
                    .await
                    .ok()
                    .flatten();
            match entries {
                Some(entries) => response(200, json!({"entries":entries})),
                None => error(
                    500,
                    "registry_unavailable",
                    "Account list could not be read safely.",
                ),
            }
        }
    };
    super::set_header(&mut reply, "cache-control", "no-store");
    reply
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use axum::body::{Body, to_bytes};

    fn access() -> DashboardAccess {
        DashboardAccess {
            auth_enabled: true,
            principal: DashboardPrincipal::Browser {
                username: "fixture".into(),
            },
            secure_transport: true,
            plain_transport: false,
            trusted_peer: false,
            same_origin: true,
            origin_present: true,
            local_access: true,
            session_id: Some("fixture".into()),
            credential_transport: "direct-loopback",
            direct_loopback: true,
            lan_proxy: false,
            client_address: None,
        }
    }

    async fn request(root: &Path, uri: &str, status: u16, expected: &str) {
        let mut request = Request::builder().uri(uri).body(Body::empty()).unwrap();
        request.extensions_mut().insert(access());
        let route = Route::of(request.method(), request.uri().path()).unwrap();
        let reply = handle(root, route, request).await;
        assert_eq!(reply.status(), status);
        assert_eq!(reply.headers()["cache-control"], "no-store");
        assert_eq!(
            reply.headers()["content-type"],
            "application/json; charset=utf-8"
        );
        assert_eq!(
            reply.headers()["content-length"].to_str().unwrap(),
            expected.len().to_string()
        );
        assert_eq!(
            to_bytes(reply.into_body(), 2048).await.unwrap().as_ref(),
            expected.as_bytes()
        );
    }

    /// AU-1 and the owner's LAN deployment: `Connection::secure` counts a trusted local network,
    /// so with `trust_local_network` on a plain LAN peer is "secure" for the credential rules. A
    /// signed-in peer that is itself inside `trusted_networks` may therefore carry a destructive
    /// change over plain HTTP (the owner's dashboard at `http://<server IP>:port`). A plain hop
    /// from any other peer may not: a session minted on the trusted hop and replayed from outside
    /// the ranges records a plain transport, and that is where AU-1 refused it. Loopback and TLS
    /// always may.
    #[tokio::test]
    async fn only_a_trusted_peer_may_carry_a_destructive_change_over_a_plain_hop() {
        assert!(
            secure_hop(&access()).is_ok(),
            "a direct loopback hop still carries a destructive change"
        );
        let mut encrypted = access();
        encrypted.direct_loopback = false;
        encrypted.credential_transport = "encrypted";
        assert!(
            secure_hop(&encrypted).is_ok(),
            "an encrypted hop still carries a destructive change"
        );

        // The owner's hop: a private-LAN peer on plain HTTP, inside `trusted_networks`.
        let mut trusted_plain = access();
        trusted_plain.plain_transport = true;
        trusted_plain.trusted_peer = true;
        trusted_plain.direct_loopback = false;
        trusted_plain.credential_transport = "plain";
        assert!(
            secure_hop(&trusted_plain).is_ok(),
            "a signed-in peer the install trusts may save over plain HTTP"
        );

        // A plain hop the trust ranges do not cover: refused, with the destructive routes' code.
        let mut public_plain = trusted_plain.clone();
        public_plain.secure_transport = false;
        public_plain.trusted_peer = false;
        let reply = secure_hop(&public_plain).expect_err("a public plain hop must be refused");
        assert_eq!(reply.status(), 403);
        let text = to_bytes(reply.into_body(), 2048).await.unwrap();
        assert!(
            String::from_utf8_lossy(&text).contains("secure_transport_required"),
            "{text:?}"
        );

        // The AU-1 replay shape: the front door never produces a secure plain hop from an
        // untrusted peer, but the predicate must ask the peer's own trust rather than assume it
        // from `secure_transport`.
        let mut replay = trusted_plain.clone();
        replay.trusted_peer = false;
        assert!(
            secure_hop(&replay).is_err(),
            "a plain hop is not trusted just because it is secure"
        );
    }

    /// X2: the mutation admission's origin half was unmeasurable — every fixture set
    /// origin_present with same_origin, and a request with no Origin header is refused by
    /// either half alone. Same-origin assumed with no Origin header must be refused.
    #[tokio::test]
    async fn an_absent_origin_is_refused_even_when_the_request_looks_same_origin() {
        let mut request = Request::builder()
            .method(axum::http::Method::POST)
            .uri("/api/accounts/signin-command")
            .header("content-type", "application/json")
            .header("content-length", "2")
            .body(Body::from("{}"))
            .unwrap();
        request.extensions_mut().insert(DashboardAccess {
            origin_present: false,
            ..access()
        });
        let reply = match mutation_admission(&request) {
            Ok(()) => panic!("an absent origin must be refused"),
            Err(reply) => reply,
        };
        assert_eq!(reply.status(), 403);
        let bytes = to_bytes(reply.into_body(), 2048).await.unwrap();
        assert!(
            String::from_utf8_lossy(&bytes).contains("origin_required"),
            "{bytes:?}"
        );
    }

    #[tokio::test]
    async fn command_uses_only_the_two_validated_query_fields() {
        let root = tempfile::tempdir().unwrap();
        request(
            root.path(),
            "/api/accounts/signin-command?provider=antigravity&profile=a%2Db",
            200,
            r#"{"host":"ubuntu","command":"ai-account-center antigravity signin a-b"}"#,
        )
        .await;
        for query in [
            "",
            "?provider=antigravity&profile=a&profile=b",
            "?provider=antigravity&profile=a%3Bcommand",
            "?provider=antigravity&profile=a&extra=b",
        ] {
            request(
                root.path(),
                &format!("/api/accounts/signin-command{query}"),
                400,
                r#"{"error":"The request could not be completed.","code":"invalid_body"}"#,
            )
            .await;
        }
    }

    #[tokio::test]
    async fn trash_serializes_only_the_public_fields_and_refuses_a_malformed_store() {
        let root = tempfile::tempdir().unwrap();
        let route = "/api/accounts/trash";
        request(root.path(), route, 200, r#"{"entries":[]}"#).await;
        let directory = root.path().join("accounts");
        std::fs::create_dir(&directory).unwrap();
        let row = json!({
            "trashId":"tr_0123456789abcdef","provider":"claude","accountId":"claude:work",
            "label":"Work","source":"inventory","hosts":{"mac":{"trashName":"work-20261119T000000Z",
            "launcher":{"launcherName":"Example","profilePath":"/fixture/profile","sshHost":"test-mac"}}},
            "entry":{"email":"example@example.test","privatePath":"/fixture/profile"},
            "trashedAt":"2026-11-19T00:00:00Z","purgeAfter":"2026-12-19T00:00:00.000Z",
            "state":"deleting"
        });
        let file = directory.join("trash.json");
        std::fs::write(&file, json!({"version":1,"entries":[row]}).to_string()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        request(root.path(),route,200,
            r#"{"entries":[{"trashId":"tr_0123456789abcdef","provider":"claude","label":"Work","trashedAt":"2026-11-19T00:00:00Z","purgeAfter":"2026-12-19T00:00:00.000Z","state":"deleting"}]}"#).await;
        request(
            root.path(),
            "/api/accounts/trash?refresh=true",
            400,
            r#"{"error":"This request does not take a query string.","code":"unexpected_query"}"#,
        )
        .await;
        std::fs::write(file, "{").unwrap();
        request(
            root.path(),
            route,
            500,
            r#"{"error":"Account list could not be read safely.","code":"registry_unavailable"}"#,
        )
        .await;
    }
}
