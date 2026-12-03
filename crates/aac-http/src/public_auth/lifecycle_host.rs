//! Carry admitted dashboard requests to the private lifecycle and collection owner.
use super::{Reply, Request, lifecycle, native_owners::NativeOwners, owner_host::OwnerHost};
use axum::{Router, routing::any};
use std::sync::{Arc, Weak};

pub(crate) const ENDPOINT: &str = "/internal/accounts/lifecycle";
pub(crate) const COLLECTION_ENDPOINT: &str = "/internal/accounts/collection";
#[cfg(unix)]
pub(crate) use unix::{PACKET_CAP, receive};

#[derive(Clone)]
pub(super) struct Routes {
    host: Weak<OwnerHost>,
    #[cfg(unix)]
    private: Option<super::service_link::ServiceLink>,
}

impl Routes {
    pub(super) fn new(host: &Arc<OwnerHost>) -> Self {
        Self {
            host: Arc::downgrade(host),
            #[cfg(unix)]
            private: None,
        }
    }

    #[cfg(unix)]
    pub(super) fn with_private(
        mut self,
        private: Option<super::service_link::ServiceLink>,
    ) -> Self {
        self.private = private;
        self
    }

    pub(super) fn router(&self) -> Router {
        let mut router = Router::new();
        for path in [
            "/api/accounts/registry",
            "/api/accounts/logins",
            "/api/accounts/logins/delivery",
            "/api/accounts/logins/delivery/{action}",
            "/api/accounts/signin-command",
            "/api/accounts/signin-jobs/{id}",
            "/api/accounts/signin-jobs/{id}/cancel",
            "/api/accounts/signin-jobs/{id}/code",
            "/api/accounts/trash",
            "/api/accounts/trash/{id}/purge",
            "/api/accounts/trash/{id}/restore",
            "/api/accounts/add",
            "/api/accounts/{id}/open",
            "/api/accounts/{id}/remove",
            "/api/accounts/{id}/signin-again",
            "/api/accounts/{id}/key",
            "/api/accounts/web-session",
            "/api/accounts/web-session/{surface}",
        ] {
            let routes = self.clone();
            router = router.route(
                path,
                any(move |request: Request| async move { routes.handle(request).await }),
            );
        }
        router
    }

    pub(super) fn owns(&self, request: &Request) -> bool {
        #[cfg(unix)]
        if self.private.is_some()
            && NativeOwners::owns_collection(request.method(), request.uri().path())
        {
            return true;
        }
        NativeOwners::owns_lifecycle(request.method(), request.uri().path())
    }

    pub(super) async fn handle(&self, request: Request) -> Reply {
        if !self.owns(&request) {
            return super::plain(404, "API endpoint was not found.");
        }
        let Some(host) = self.host.upgrade() else {
            return super::service_error();
        };
        #[cfg(unix)]
        if let Some(link) = &self.private {
            return unix::public(link, request).await;
        }
        if let Some(route) = lifecycle::Route::of(request.method(), request.uri().path()) {
            return lifecycle::handle(host.root(), route, request).await;
        }
        let Some(owner) = host.public_owners() else {
            return super::service_error();
        };
        owner.handle(request).await
    }
}

#[cfg(unix)]
mod unix {
    use super::super::{
        DashboardAccess, DashboardPrincipal, Method, Reply, Request, lifecycle,
        native_owners::{NativeOwners, no_store, recheck},
    };
    use super::{COLLECTION_ENDPOINT, ENDPOINT};
    use aac_api::{PrincipalKind, PrincipalRole, VerifiedPrincipal};
    use axum::{
        body::{Body, to_bytes},
        http::{HeaderMap, HeaderName, HeaderValue, Uri, header},
        response::IntoResponse,
    };
    use base64::{Engine, engine::general_purpose::STANDARD};
    use serde::{Deserialize, Serialize};
    use serde_json::json;

    const INPUT_CAP: usize = 100 * 1024;
    pub(crate) const PACKET_CAP: usize = (INPUT_CAP / 3 + 1) * 4 + 16 * 1024;

    /// An older peer omits the hop's own transport. Assuming the plain hop refuses a destructive
    /// change it may have carried, which is the only safe direction to guess in.
    fn unstated_hop_is_plain() -> bool {
        true
    }

    #[derive(Clone, Deserialize, Serialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Packet {
        method: String,
        target: String,
        content_type: Option<String>,
        content_length: Option<String>,
        transfer_encoding: bool,
        body: String,
        secure: bool,
        /// The hop itself is plain (no TLS, no loopback socket) even when the front door trusts
        /// the network, so a destructive change replayed here meets the same AU-1 refusal. An
        /// older front door does not send it: the absence means plain, the only safe guess.
        #[serde(default = "unstated_hop_is_plain")]
        plain: bool,
        /// The request's own peer sits in the install's trusted networks. A plain hop may only
        /// carry a destructive change when this is true; an older front door does not send it,
        /// and an absent fact must guess the refusing way.
        #[serde(default)]
        trusted: bool,
        local: bool,
        origin_present: bool,
        same_origin: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        if_none_match: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        cache_control: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device_platform: Option<String>,
    }

    pub(in crate::public_auth) async fn public(
        link: &super::super::service_link::ServiceLink,
        request: Request,
    ) -> Reply {
        if request.method() == Method::OPTIONS {
            return options(request.uri().path());
        }
        let collection = NativeOwners::owns_collection(request.method(), request.uri().path());
        let dashboard = collection
            && NativeOwners::dashboard_route(
                request.method(),
                request.uri().path().trim_end_matches('/'),
            );
        let Some(access) = request.extensions().get::<DashboardAccess>().cloned() else {
            return super::super::service_error();
        };
        if collection
            && !dashboard
            && let Err(reply) = recheck::admission(&access, &request)
        {
            return no_store(reply);
        }
        if !collection && let Err(reply) = lifecycle::admit(&request) {
            return reply;
        }
        if !collection
            && !matches!(*request.method(), Method::GET | Method::HEAD)
            && let Err(reply) = if request
                .uri()
                .path()
                .starts_with("/api/accounts/web-session/")
            {
                lifecycle::mutation_admission_capped(&request, lifecycle::WEB_SESSION_BODY_CAP)
            } else {
                lifecycle::mutation_admission(&request)
            }
        {
            return reply;
        }
        if !collection
            && !matches!(*request.method(), Method::GET | Method::HEAD)
            && request
                .uri()
                .path()
                .starts_with("/api/accounts/logins/delivery/")
            && !lifecycle::destructive_hop(&access)
        {
            return super::super::error(
                403,
                "secure_transport_required",
                "Use the secure dashboard address (HTTPS or a tunnel) for keys and sign-in codes.",
            );
        }
        let (principal, device_platform) = match &access.principal {
            DashboardPrincipal::Browser { .. } => {
                let Some(session) = &access.session_id else {
                    return super::super::service_error();
                };
                (json!({"kind":"session","id":session,"role":"admin"}), None)
            }
            // Open mode's reads are readable on the network (owner's F4 = B). They carry the
            // explicit read identity, never a session, so the owner reconstructs an anonymous
            // open-mode read and can refuse any write that tries to ride the same packet.
            DashboardPrincipal::Anonymous if access.open_read(request.method()) => (
                json!({"kind":"session","id":super::super::OPEN_READ_ID,"role":"admin"}),
                None,
            ),
            DashboardPrincipal::Device { id, platform } if dashboard => (
                json!({"kind":"device","id":id,"role":"device"}),
                Some(platform.clone()),
            ),
            _ => return no_store(super::super::plain(401, "Authentication required")),
        };
        let (parts, body) = request.into_parts();
        let bytes = if dashboard {
            axum::body::Bytes::new()
        } else {
            let Ok(bytes) = to_bytes(body, INPUT_CAP).await else {
                return super::super::invalid_body();
            };
            bytes
        };
        let (if_none_match, cache_control) = if dashboard {
            (
                header_values(&parts.headers, header::IF_NONE_MATCH),
                header_values(&parts.headers, header::CACHE_CONTROL),
            )
        } else {
            Default::default()
        };
        let packet = Packet {
            method: parts.method.to_string(),
            target: parts
                .uri
                .path_and_query()
                .map_or("/", |target| target.as_str())
                .to_owned(),
            content_type: parts
                .headers
                .get(header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned),
            content_length: parts
                .headers
                .get(header::CONTENT_LENGTH)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned),
            transfer_encoding: parts.headers.contains_key(header::TRANSFER_ENCODING),
            body: STANDARD.encode(bytes),
            secure: access.secure_transport,
            plain: access.plain_transport,
            trusted: access.trusted_peer,
            local: access.local_access,
            origin_present: access.origin_present,
            same_origin: access.same_origin,
            if_none_match,
            cache_control,
            device_platform,
        };
        let Ok(bytes) = serde_json::to_vec(&packet) else {
            return super::super::service_error();
        };
        let endpoint = if collection {
            COLLECTION_ENDPOINT
        } else {
            ENDPOINT
        };
        let principal = principal.to_string();
        let Some(answer) = link
            .request(
                "POST",
                endpoint,
                &principal,
                &[("content-type", "application/json")],
                Some(&bytes),
            )
            .await
        else {
            return super::super::decline();
        };
        if answer.status == 503 && answer.headers.contains_key("x-aac-decline") {
            return super::super::decline();
        }
        let mut reply = (
            axum::http::StatusCode::from_u16(answer.status)
                .unwrap_or(axum::http::StatusCode::INTERNAL_SERVER_ERROR),
            answer.body,
        )
            .into_response();
        reply.headers_mut().clear();
        for name in [
            header::ALLOW,
            header::CACHE_CONTROL,
            header::CONTENT_LENGTH,
            header::CONTENT_TYPE,
            header::ETAG,
            header::RETRY_AFTER,
            header::VARY,
            header::X_CONTENT_TYPE_OPTIONS,
        ] {
            if let Some(value) = answer.headers.get(&name) {
                reply.headers_mut().insert(name, value.clone());
            }
        }
        reply
    }

    fn header_values(headers: &HeaderMap, name: HeaderName) -> Vec<String> {
        headers
            .get_all(name)
            .iter()
            .filter_map(|value| value.to_str().ok().map(str::to_owned))
            .collect()
    }

    fn options(path: &str) -> Reply {
        let path = path.trim_end_matches('/');
        if NativeOwners::owns_lifecycle(&Method::GET, path) {
            return lifecycle::options("GET, HEAD", "9");
        }
        if path.starts_with("/api/accounts/web-session/") {
            return lifecycle::options("PUT, DELETE", "11");
        }
        if NativeOwners::owns_lifecycle(&Method::PUT, path) {
            return lifecycle::options("PUT", "3");
        }
        if NativeOwners::owns_lifecycle(&Method::PATCH, path) {
            return lifecycle::options("PATCH", "5");
        }
        lifecycle::options("POST", "4")
    }

    pub(crate) async fn receive(
        native: &NativeOwners,
        principal: &VerifiedPrincipal,
        bytes: &[u8],
        collection: bool,
    ) -> Reply {
        let browser = principal.dashboard_session() && principal.kind == PrincipalKind::Session;
        let device = collection && principal.role == PrincipalRole::Device;
        if !principal.valid() || !(browser || device) {
            return super::super::error(401, "auth_required", "Authentication required");
        }
        let Ok(packet) = serde_json::from_slice::<Packet>(bytes) else {
            return super::super::invalid_body();
        };
        let Some(request) = decode(packet, principal, collection) else {
            return super::super::invalid_body();
        };
        if collection {
            return native.handle(request).await;
        }
        let root = native.root();
        if let Some(route) = lifecycle::Route::of(request.method(), request.uri().path()) {
            return lifecycle::handle(root, route, request).await;
        }
        native.handle(request).await
    }

    fn decode(packet: Packet, principal: &VerifiedPrincipal, collection: bool) -> Option<Request> {
        let method = Method::from_bytes(packet.method.as_bytes()).ok()?;
        let uri = packet.target.parse::<Uri>().ok()?;
        if uri.scheme().is_some() || uri.authority().is_some() {
            return None;
        }
        let owned = if collection {
            NativeOwners::owns_collection(&method, uri.path())
        } else {
            NativeOwners::owns_lifecycle(&method, uri.path())
        };
        if !owned {
            return None;
        }
        // The open-mode read identity is never a session: reconstruct it as an anonymous
        // open-mode read, and only for a read method, so a write can never ride this packet.
        let open_read =
            principal.kind == PrincipalKind::Session && principal.id == super::super::OPEN_READ_ID;
        if open_read && !matches!(method, Method::GET | Method::HEAD) {
            return None;
        }
        let (identity, session_id) = if open_read {
            (DashboardPrincipal::Anonymous, None)
        } else if principal.role == PrincipalRole::Device {
            if !NativeOwners::dashboard_route(&method, uri.path().trim_end_matches('/')) {
                return None;
            }
            let platform = packet
                .device_platform
                .filter(|value| matches!(value.as_str(), "mac" | "windows"))?;
            (
                DashboardPrincipal::Device {
                    id: principal.id.clone(),
                    platform,
                },
                None,
            )
        } else {
            (
                DashboardPrincipal::Browser {
                    username: String::new(),
                },
                Some(principal.id.clone()),
            )
        };
        let bytes = STANDARD.decode(packet.body).ok()?;
        if bytes.len() > INPUT_CAP {
            return None;
        }
        let mut builder = axum::http::Request::builder()
            .method(method)
            .uri(uri)
            .extension(DashboardAccess {
                auth_enabled: !open_read,
                principal: identity,
                secure_transport: packet.secure,
                plain_transport: packet.plain,
                trusted_peer: packet.trusted,
                origin_present: packet.origin_present,
                same_origin: packet.same_origin,
                local_access: packet.local,
                session_id,
                credential_transport: if packet.secure { "https" } else { "insecure" },
                direct_loopback: packet.local,
                lan_proxy: false,
                client_address: None,
            });
        if let Some(content_len) = packet.content_length {
            builder = builder.header(header::CONTENT_LENGTH, content_len);
        }
        if packet.transfer_encoding {
            builder = builder.header(
                header::TRANSFER_ENCODING,
                HeaderValue::from_static("chunked"),
            );
        }
        if let Some(content_type) = packet.content_type {
            builder = builder.header(header::CONTENT_TYPE, content_type);
        }
        for value in packet.if_none_match {
            builder = builder.header(header::IF_NONE_MATCH, value);
        }
        for value in packet.cache_control {
            builder = builder.header(header::CACHE_CONTROL, value);
        }
        builder.body(Body::from(bytes)).ok()
    }

    #[cfg(test)]
    mod tests {
        #![allow(clippy::unwrap_used)]
        use super::*;
        use crate::public_auth::{DashboardEvents, HubCache, native_owners::Groups};

        fn principal() -> VerifiedPrincipal {
            VerifiedPrincipal {
                kind: PrincipalKind::Session,
                id: "fixture-session".into(),
                role: PrincipalRole::Admin,
            }
        }

        fn open_read() -> VerifiedPrincipal {
            VerifiedPrincipal {
                kind: PrincipalKind::Session,
                id: "open-read".to_owned(),
                role: PrincipalRole::Admin,
            }
        }

        fn open_packet(method: &str, target: &str) -> Packet {
            Packet {
                method: method.to_owned(),
                target: target.to_owned(),
                content_type: None,
                content_length: None,
                transfer_encoding: false,
                body: String::new(),
                secure: true,
                plain: false,
                trusted: false,
                local: false,
                origin_present: true,
                same_origin: true,
                if_none_match: Vec::new(),
                cache_control: Vec::new(),
                device_platform: None,
            }
        }

        /// F4 (owner's B): the open-mode read identity crosses the private hop as an anonymous
        /// open-mode read, never as a browser session, and a write cannot ride it.
        #[test]
        fn the_open_read_identity_stays_a_read_across_the_private_hop() {
            let request = decode(
                open_packet("GET", "/api/accounts/dashboard"),
                &open_read(),
                true,
            )
            .expect("the open-mode dashboard read decodes");
            let access = request
                .extensions()
                .get::<DashboardAccess>()
                .expect("the hop reconstructs the access");
            assert!(matches!(access.principal, DashboardPrincipal::Anonymous));
            assert!(!access.auth_enabled);
            assert!(access.session_id.is_none());

            assert!(
                decode(
                    open_packet("POST", "/api/accounts/alpha/recheck"),
                    &open_read(),
                    true,
                )
                .is_none(),
                "a write never decodes from the open read identity"
            );
        }

        /// The bytes the front door sends for one request. `plain` is the hop's own transport and
        /// `trusted` the peer's own standing, which an older front door does not send at all.
        fn packet(
            method: &str,
            target: &str,
            body: &str,
            secure: bool,
            plain: Option<bool>,
            trusted: Option<bool>,
        ) -> Vec<u8> {
            let mut value = json!({
                "method": method,
                "target": target,
                "contentType": "application/json",
                "contentLength": body.len().to_string(),
                "transferEncoding": false,
                "body": STANDARD.encode(body.as_bytes()),
                "secure": secure,
                "local": false,
                "originPresent": true,
                "sameOrigin": true,
            });
            if let Some(plain) = plain {
                value["plain"] = json!(plain);
            }
            if let Some(trusted) = trusted {
                value["trusted"] = json!(trusted);
            }
            serde_json::to_vec(&value).unwrap()
        }

        async fn owner(
            root: &std::path::Path,
        ) -> (NativeOwners, crate::public_auth::native_owners::Jobs) {
            let root = root.canonicalize().unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
            }
            let mut groups = Groups::from_config(&json!({}));
            groups.lifecycle = true;
            NativeOwners::start(
                root.clone(),
                groups,
                HubCache::default(),
                DashboardEvents(tokio::sync::broadcast::channel(4).0),
                Default::default(),
                std::sync::Arc::new(crate::agent_transport::Agents::with_default(root, true)),
            )
            .unwrap()
        }

        /// B2: the front door sends the hop's own transport and the peer's own trust, and the
        /// private side reads them back instead of assuming a secure hop. Both the in-process
        /// link and the adopted socket deliver these bytes to `receive`, so one packet pins the
        /// facts on both. A trusted plain hop (the owner's LAN case) may carry the change; the
        /// same plain hop from an untrusted peer may not.
        #[test]
        fn the_private_hop_carries_the_hop_and_the_peers_trust() {
            let plain = Packet {
                method: "DELETE".into(),
                target: "/api/accounts/web-session/opencode-wallet".into(),
                content_type: Some("application/json".into()),
                content_length: Some("2".into()),
                transfer_encoding: false,
                body: STANDARD.encode("{}"),
                secure: true,
                plain: true,
                trusted: false,
                local: false,
                origin_present: true,
                same_origin: true,
                if_none_match: Vec::new(),
                cache_control: Vec::new(),
                device_platform: None,
            };
            let value = serde_json::to_value(&plain).unwrap();
            assert_eq!(value["plain"], json!(true), "the front door sends the hop");
            assert_eq!(
                value["trusted"],
                json!(false),
                "the front door sends the peer's trust"
            );
            let decoded = decode(serde_json::from_value(value).unwrap(), &principal(), false)
                .expect("the packet decodes");
            let access = decoded
                .extensions()
                .get::<DashboardAccess>()
                .expect("the hop is described");
            assert!(access.plain_transport, "the plain hop survives the hop");
            assert!(!access.trusted_peer, "an untrusted peer stays untrusted");
            assert!(
                !lifecycle::destructive_hop(access),
                "so a destructive change is refused on the private side"
            );

            let trusted_plain = Packet {
                trusted: true,
                ..plain.clone()
            };
            let decoded = decode(trusted_plain, &principal(), false).expect("the packet decodes");
            let access = decoded
                .extensions()
                .get::<DashboardAccess>()
                .expect("the hop is described");
            assert!(access.trusted_peer, "a trusted peer stays trusted");
            assert!(
                lifecycle::destructive_hop(access),
                "the owner's signed-in LAN hop may carry the change"
            );

            let secure = Packet {
                plain: false,
                trusted: false,
                ..plain
            };
            let decoded = decode(secure, &principal(), false).expect("the packet decodes");
            let access = decoded
                .extensions()
                .get::<DashboardAccess>()
                .expect("the hop is described");
            assert!(!access.plain_transport, "a secure hop stays secure");
            assert!(lifecycle::destructive_hop(access));
        }

        /// B2, in-process owner: the same plain hop is refused for deleting the stored session
        /// when the peer is outside the trusted networks, and the refusal carries the destructive
        /// routes' code.
        #[tokio::test]
        async fn an_in_process_owner_refuses_a_plain_deletion_from_an_untrusted_peer() {
            let dir = tempfile::tempdir().unwrap();
            let (native, jobs) = owner(dir.path()).await;
            let bytes = packet(
                "DELETE",
                "/api/accounts/web-session/opencode-wallet",
                r#"{"accountId":"opencode-go:usage"}"#,
                true,
                Some(true),
                Some(false),
            );
            let reply = receive(&native, &principal(), &bytes, false).await;
            assert_eq!(reply.status(), 403);
            let text = String::from_utf8(to_bytes(reply.into_body(), 8192).await.unwrap().to_vec())
                .unwrap();
            assert!(text.contains("secure_transport_required"), "{text}");
            jobs.stop().await;
        }

        /// B2, in-process owner, the owner's LAN case: a signed-in peer the install trusts passes
        /// the destructive gate over the plain hop, so the deletion runs.
        #[tokio::test]
        async fn an_in_process_owner_deletes_for_a_plain_request_from_a_trusted_peer() {
            let dir = tempfile::tempdir().unwrap();
            let (native, jobs) = owner(dir.path()).await;
            let bytes = packet(
                "DELETE",
                "/api/accounts/web-session/opencode-wallet",
                r#"{"accountId":"opencode-go:usage"}"#,
                true,
                Some(true),
                Some(true),
            );
            let reply = receive(&native, &principal(), &bytes, false).await;
            let status = reply.status();
            let text = String::from_utf8(to_bytes(reply.into_body(), 8192).await.unwrap().to_vec())
                .unwrap();
            assert_eq!(status, 200, "{text}");
            let body: serde_json::Value = serde_json::from_str(&text).unwrap();
            assert_eq!(
                body["deleted"], false,
                "the empty store had nothing to delete"
            );
            jobs.stop().await;
        }

        /// B2, an older front door: no `plain` field at all. The hop reads as plain and the peer
        /// as untrusted, so the deletion is refused, while a read still answers on the same shape.
        #[tokio::test]
        async fn an_older_front_doors_packet_is_read_as_a_plain_hop() {
            let dir = tempfile::tempdir().unwrap();
            let (native, jobs) = owner(dir.path()).await;
            let bytes = packet(
                "DELETE",
                "/api/accounts/web-session/opencode-wallet",
                r#"{"accountId":"opencode-go:usage"}"#,
                true,
                None,
                None,
            );
            let reply = receive(&native, &principal(), &bytes, false).await;
            assert_eq!(reply.status(), 403, "an unstated hop is a plain hop");
            let bytes = packet("GET", "/api/accounts/web-session", "", true, None, None);
            let reply = receive(&native, &principal(), &bytes, false).await;
            assert_eq!(reply.status(), 200, "a read still answers");
            jobs.stop().await;
        }

        #[tokio::test]
        async fn m2_login_delivery_refuses_a_plain_untrusted_or_unstated_hop() {
            let dir = tempfile::tempdir().unwrap();
            let (native, jobs) = owner(dir.path()).await;
            let cases = [
                (
                    "never-deliver",
                    r#"{"account":"claude:me","neverDeliver":false,"confirm":"never-deliver"}"#,
                ),
                (
                    "put",
                    r#"{"kind":"claude-token","provider":"claude","account":"claude:me","secret":"sk-ant-oat01-TESTONLY-hop-0000","targets":[{"computer":"ubuntu","expect":"absent"}],"confirm":"deliver"}"#,
                ),
                (
                    "remove",
                    r#"{"loginId":"0a1b2c3d","from":[{"computer":"ubuntu","fingerprint":"sha256:00"}],"confirm":"remove"}"#,
                ),
            ];
            for (action, body) in cases {
                let target = format!("/api/accounts/logins/delivery/{action}");
                for (plain, trusted) in [(Some(true), Some(false)), (None, None)] {
                    let bytes = packet("POST", &target, body, true, plain, trusted);
                    let reply = receive(&native, &principal(), &bytes, false).await;
                    let status = reply.status();
                    let text = String::from_utf8(
                        to_bytes(reply.into_body(), 8192).await.unwrap().to_vec(),
                    )
                    .unwrap();
                    assert_eq!(status, 403, "{action} {plain:?} {trusted:?}: {text}");
                    assert!(
                        text.contains("secure_transport_required"),
                        "{action} {plain:?} {trusted:?}: {text}"
                    );
                }
                let bytes = packet("POST", &target, body, true, Some(true), Some(true));
                let reply = receive(&native, &principal(), &bytes, false).await;
                let text =
                    String::from_utf8(to_bytes(reply.into_body(), 8192).await.unwrap().to_vec())
                        .unwrap();
                assert!(
                    !text.contains("secure_transport_required"),
                    "{action}: a trusted LAN hop passes the gate: {text}"
                );
            }
            jobs.stop().await;
        }

        /// B2, adopted owner: the same untrusted plain bytes over the socket the front door uses
        /// to reach a service that is already running in another process.
        #[tokio::test]
        async fn an_adopted_owner_refuses_a_plain_deletion_from_an_untrusted_peer() {
            let dir = tempfile::tempdir().unwrap();
            let (native, jobs) = owner(dir.path()).await;
            let handler = native.clone();
            let app = axum::Router::new().route(
                ENDPOINT,
                axum::routing::post(move |body: axum::body::Bytes| {
                    let native = handler.clone();
                    async move {
                        receive(&native, &principal(), body.as_ref(), false)
                            .await
                            .into_response()
                    }
                }),
            );
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                let _ = axum::serve(listener, app).await;
            });
            let bytes = packet(
                "DELETE",
                "/api/accounts/web-session/opencode-wallet",
                r#"{"accountId":"opencode-go:usage"}"#,
                true,
                Some(true),
                None,
            );
            let reply = reqwest::Client::new()
                .post(format!("http://{address}{ENDPOINT}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(bytes)
                .send()
                .await
                .unwrap();
            assert_eq!(reply.status(), 403);
            assert!(
                reply
                    .text()
                    .await
                    .unwrap()
                    .contains("secure_transport_required"),
                "the adopted owner refuses the plain hop"
            );
            server.abort();
            jobs.stop().await;
        }
    }
}
