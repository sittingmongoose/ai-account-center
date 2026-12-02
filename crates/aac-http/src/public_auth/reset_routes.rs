//! Browser admission and HTTP presentation for the existing reset ledger and sources.
use super::{
    DashboardAccess, DashboardEvents, DashboardPrincipal, Method, Next, Reply, Request, State,
    decode_component, empty, header, json_bytes, middleware, now, set_header, storage,
};
use crate::{reset_claims, reset_source_route};
use aac_files::registry;
use axum::Router;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    runtime::Handle,
    sync::{OwnedSemaphorePermit, Semaphore},
    time::{Instant, timeout_at},
};

// The browser waits 120 seconds for a claim. Keep a margin for the response.
const TRANSACTION_BUDGET: Duration = Duration::from_secs(115);
const SOURCE_QUEUE_BUDGET: Duration = Duration::from_secs(5);
// Includes queue admission, the ticketed capture and the bounded provider read.
const SOURCE_READ_BUDGET: Duration = Duration::from_secs(36);
// The send uses the existing provider timeout (20s Codex, 12s Claude) plus source resolution.
const SOURCE_SEND_BUDGET: Duration = Duration::from_secs(24);
const LEDGER_RESERVE: Duration = Duration::from_secs(10);

struct Execution {
    route: Route,
    account: String,
    caller: String,
    body: Value,
    deadline: Instant,
    sent: AtomicBool,
}

impl Execution {
    fn sent(&self) -> bool {
        self.sent.load(Ordering::Acquire)
    }

    fn set_sent(&self, value: bool) {
        self.sent.store(value, Ordering::Release);
    }
}

#[derive(Clone, Copy)]
enum Route {
    Inventory,
    Prepare,
    Claim,
    Check,
    Options(&'static str),
}

fn route<'a>(method: &Method, path: &'a str) -> Option<(Route, &'a str)> {
    let path = path.strip_suffix('/').unwrap_or(path);
    let mut parts = path.strip_prefix("/api/accounts/")?.split('/');
    let account = parts.next().filter(|part| !part.is_empty())?;
    if parts.next()? != "reset-claims" {
        return None;
    }
    let tail = parts.next();
    if parts.next().is_some() {
        return None;
    }
    let route = match (method, tail) {
        (&Method::GET | &Method::HEAD, None) => Route::Inventory,
        (&Method::POST, None) => Route::Claim,
        (&Method::POST, Some("prepare")) => Route::Prepare,
        (&Method::POST, Some("check")) => Route::Check,
        (&Method::OPTIONS, None) => Route::Options("GET, HEAD, POST"),
        (&Method::OPTIONS, Some("prepare" | "check")) => Route::Options("POST"),
        _ => return None,
    };
    Some((route, account))
}

pub(super) fn bodyless(method: &Method, path: &str) -> bool {
    matches!(
        route(method, path),
        Some((Route::Inventory | Route::Options(_), _))
    )
}

pub(super) fn mount(
    router: Router,
    root: PathBuf,
    events: DashboardEvents,
    log: Arc<aac_log::Log>,
) -> Router {
    reset_source_route::reclaim_orphaned_codex_homes_from_env(&root);
    let owner = Arc::new(ResetRoutes {
        root,
        claims: reset_claims::ResetClaims::default(),
        events,
        log,
        requests: Arc::new(Semaphore::new(8)),
        sources: Arc::new(Semaphore::new(4)),
    });
    router.layer(middleware::from_fn_with_state(owner, handle))
}

struct ResetRoutes {
    root: PathBuf,
    claims: reset_claims::ResetClaims,
    events: DashboardEvents,
    log: Arc<aac_log::Log>,
    requests: Arc<Semaphore>,
    sources: Arc<Semaphore>,
}

fn response(status: u16, value: Value) -> Reply {
    let mut writer = aac_views::js_json::Writer::plain(256);
    writer.value(&value);
    json_bytes(status, writer.into_bytes())
}

fn code(status: u16, code: &str) -> Reply {
    response(status, json!({ "code": code }))
}

fn valid_keys(body: &Value, fields: &[&str]) -> bool {
    body.as_object().is_some_and(|body| {
        body.len() == fields.len()
            && fields.iter().all(|key| {
                body.get(*key).and_then(Value::as_str).is_some_and(|value| {
                    value.len() == 64
                        && value
                            .bytes()
                            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
                })
            })
    })
}

async fn handle(State(owner): State<Arc<ResetRoutes>>, request: Request, next: Next) -> Reply {
    let Some((route, account)) = route(request.method(), request.uri().path()) else {
        return next.run(request).await;
    };
    let mut reply = admitted(owner, route, account.to_owned(), request).await;
    set_header(&mut reply, "cache-control", "no-store");
    reply
}

async fn admitted(
    owner: Arc<ResetRoutes>,
    route: Route,
    account: String,
    request: Request,
) -> Reply {
    let Some(access) = request
        .extensions()
        .get::<DashboardAccess>()
        .filter(|access| matches!(access.principal, DashboardPrincipal::Browser { .. }))
    else {
        return code(403, "browser-session-required");
    };
    if request.uri().query().is_some() {
        return code(400, "unexpected-query");
    }
    let caller = access.session_id.as_ref().map_or_else(
        || "local".to_owned(),
        |id| format!("session:{}", storage::hex(&Sha256::digest(id))),
    );
    let origin = access.origin_present && access.same_origin;
    let destructive = super::lifecycle::destructive_hop(access);
    let (parts, body) = request.into_parts();
    let account = decode_component(&account);
    let fields: &[&str] = match route {
        Route::Options(allow) => {
            if account.is_none() {
                return super::plain(400, "The request could not be processed.");
            }
            let mut reply = axum::response::IntoResponse::into_response(allow);
            set_header(&mut reply, "allow", allow);
            set_header(&mut reply, "content-type", "text/plain");
            set_header(&mut reply, "content-length", &allow.len().to_string());
            set_header(&mut reply, "x-content-type-options", "nosniff");
            return reply;
        }
        Route::Inventory => &[],
        Route::Prepare => &["grantKey"],
        Route::Check => &["attemptKey"],
        Route::Claim => &["grantKey", "confirmationToken"],
    };
    let body = if matches!(route, Route::Inventory) {
        Value::Null
    } else {
        if !origin {
            return code(403, "origin-required");
        }
        if !header(&parts.headers, "content-type").is_some_and(|content| {
            content
                .split(';')
                .next()
                .is_some_and(|media| media.trim().eq_ignore_ascii_case("application/json"))
        }) {
            return code(415, "json-required");
        }
        // A grant or a claim spends a real provider reset and cannot be taken back; the origin
        // header only defends a browser, so the hop itself must be secure — and not a plain hop a
        // trusted network made look secure (AUTH-AUDIT F2, AU-1).
        if matches!(route, Route::Prepare | Route::Claim) && !destructive {
            return code(403, "secure_transport_required");
        }
        // The front door already applied the shared Express JSON limit before authentication.
        match super::parse_body(body, false).await {
            Ok((value, bytes)) if !bytes.is_empty() && valid_keys(&value, fields) => value,
            Ok(_) => return code(400, "invalid-body"),
            Err(reply) => return reply,
        }
    };
    let Some(account) = account else {
        return super::plain(400, "The request could not be processed.");
    };
    let Ok(permit) = owner.requests.clone().try_acquire_owned() else {
        return unavailable(route);
    };
    let execution = Arc::new(Execution {
        route,
        account,
        caller,
        body,
        deadline: Instant::now() + TRANSACTION_BUDGET,
        sent: AtomicBool::new(false),
    });
    let work = execution.clone();
    // A disconnected browser drops this JoinHandle, while an admitted claim runs to settlement.
    let operation = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        owner.execute(&work)
    });
    let reply = match timeout_at(execution.deadline, operation).await {
        Ok(Ok(reply)) => reply,
        _ if matches!(route, Route::Claim) => refusal(None, execution.sent(), Value::Null),
        _ => unavailable(route),
    };
    if matches!(parts.method, Method::GET | Method::HEAD)
        && reply.status().is_success()
        && let Some(etag) = header(reply.headers(), "etag")
        && super::static_ui::fresh(&parts.headers, etag, None)
    {
        let mut cached = empty(304);
        set_header(&mut cached, "etag", etag);
        return cached;
    }
    reply
}

type Result<T> = std::result::Result<T, &'static str>;

fn ledger(db: &Path, op: &str, account: &str, mut input: Value) -> Result<Value> {
    input["op"] = json!(op);
    input["account"] = json!(account);
    input["nowMs"] = json!(now());
    let entropy = storage::random::<32>().map_err(|_| "entropy")?;
    input["entropy"] = json!(storage::hex(&entropy));
    aac_status::reset::service_call(db, input.to_string().as_bytes()).map(reset_claims::sorted)
}

const SAFE_REASONS: &[&str] = &[
    "check-again-required",
    "claim-unproven",
    "claim-token-outstanding",
    "confirmation-invalid",
    "cooldown",
    "grant-changed",
    "identity-changed",
    "identity-unconfirmed",
    "no-matching-code-login",
    "ambiguous-code-login",
    "rate-limited",
    "already-running",
    "stale-inventory",
    "provider-read-only",
    "unknown-grant-kind",
    "no-fable-usage",
    "exact-grant-unavailable",
    "unsupported-grant-id",
    "credential-host-unavailable",
    "grant-unavailable",
    "redeeming",
    "refill-windows-unconfirmed",
    "no-weekly-usage",
    "signed-out",
    "step3-reset-unavailable",
    "step3-reset-renewal-due",
];

fn safe_reason(code: &str) -> Option<&str> {
    SAFE_REASONS.contains(&code).then_some(code)
}

fn refusal(reason: Option<&str>, sent: bool, evidence: Value) -> Reply {
    response(
        409,
        json!({
            "code": "reset-state-unavailable",
            "action": "check-again",
            "reason": reason,
            "sent": sent,
            "evidence": evidence,
        }),
    )
}

fn unavailable(route: Route) -> Reply {
    if matches!(route, Route::Inventory) {
        response(
            503,
            json!({"status":"unavailable","code":"reset-inventory-unavailable"}),
        )
    } else {
        refusal(None, false, Value::Null)
    }
}

impl ResetRoutes {
    fn path(&self) -> Result<PathBuf> {
        let rows = registry::rows().map_err(|_| "storage")?;
        let owners = reset_claims::public_owners(rows).map_err(|_| "storage")?;
        self.claims.path(&self.root, &owners).map_err(|_| "storage")
    }

    fn source_slot(&self, deadline: Instant) -> Result<OwnedSemaphorePermit> {
        let deadline = deadline.min(Instant::now() + SOURCE_QUEUE_BUDGET);
        Handle::current().block_on(async {
            timeout_at(deadline, self.sources.clone().acquire_owned())
                .await
                .map_err(|_| "source-busy")?
                .map_err(|_| "source-busy")
        })
    }

    fn read(
        &self,
        db: &Path,
        source: &reset_source_route::SourceContext,
        account: &str,
        deadline: Instant,
    ) -> Result<Value> {
        let deadline = deadline.min(Instant::now() + SOURCE_READ_BUDGET);
        let _permit = self.source_slot(deadline)?;
        if Instant::now() >= deadline {
            return Err("source-deadline");
        }
        let snapshot = reset_source_route::read(source, db, account)?;
        if Instant::now() >= deadline {
            return Err("source-deadline");
        }
        Ok(snapshot)
    }

    fn execute(&self, work: &Execution) -> Reply {
        let route = work.route;
        let account = &work.account;
        let result = self.path();
        let source =
            reset_source_route::SourceContext::from_env(&self.root, super::running_package_root())
                .with_log(self.log.clone());
        if matches!(route, Route::Inventory) {
            let inventory = result.and_then(|db| {
                match self.read(&db, &source, account, work.deadline - LEDGER_RESERVE) {
                    Ok(snapshot) => ledger(&db, "inventory", account, json!({"snapshot":snapshot})),
                    Err(error) if account.starts_with("zai:") && error != "zai-quota-unavailable" => {
                        // Without a proven current identity, do not recover the previous key's evidence.
                        Ok(json!({"status":"unavailable","reason":safe_reason(error).unwrap_or("reset-inventory-unavailable"),"grants":[]}))
                    }
                    Err(error) => {
                        let mut recovery = ledger(&db, "pending", account, json!({}))?;
                        let reason = recovery["reason"]
                            .as_str()
                            .or_else(|| safe_reason(error))
                            .unwrap_or("reset-inventory-unavailable")
                            .to_owned();
                        recovery["status"] = json!("unavailable");
                        recovery["reason"] = json!(reason);
                        recovery["grants"] = json!([]);
                        Ok(recovery)
                    }
                }
            });
            return inventory.map_or_else(|_| unavailable(route), |value| response(200, value));
        }
        let reply = result
            .as_ref()
            .map_err(|error| *error)
            .and_then(|db| self.write(db, &source, work));
        let reply = match reply {
            Ok(value) => response(200, value),
            Err(error) => {
                let evidence = result
                    .ok()
                    .filter(|_| !account.starts_with("zai:"))
                    .and_then(|db| ledger(&db, "pending", account, json!({})).ok())
                    .map_or(Value::Null, |mut recovery| recovery["evidence"].take());
                refusal(safe_reason(error), work.sent(), evidence)
            }
        };
        self.events.reset_claims_changed();
        reply
    }

    fn write(
        &self,
        db: &Path,
        source: &reset_source_route::SourceContext,
        work: &Execution,
    ) -> Result<Value> {
        let Execution {
            route,
            account,
            caller,
            body,
            ..
        } = work;
        let key = &body["grantKey"];
        match route {
            Route::Prepare => ledger(db, "prepareGate", account, json!({"key":key}))?,
            Route::Claim => ledger(db, "claimGate", account, json!({"key":key}))?,
            _ => Value::Null,
        };
        let latest_send = work.deadline - LEDGER_RESERVE - SOURCE_READ_BUDGET - SOURCE_SEND_BUDGET;
        let read_deadline = if matches!(route, Route::Claim) {
            latest_send - LEDGER_RESERVE
        } else {
            work.deadline - LEDGER_RESERVE
        };
        let snapshot = self.read(db, source, account, read_deadline)?;
        match route {
            Route::Prepare => ledger(
                db,
                "prepare",
                account,
                json!({"key":key,"caller":caller,"snapshot":snapshot}),
            ),
            Route::Check => ledger(
                db,
                "check",
                account,
                json!({"key":body["attemptKey"],"snapshot":snapshot}),
            ),
            Route::Claim => {
                // Queue for a send before authorising it, leaving time for the durable begin.
                let reserve_until = latest_send - LEDGER_RESERVE;
                let send_slot = self.source_slot(reserve_until)?;
                if Instant::now() >= reserve_until {
                    return Err("source-deadline");
                }
                let write = ledger(
                    db,
                    "begin",
                    account,
                    json!({
                        "key":key,"caller":caller,"token":body["confirmationToken"],"snapshot":snapshot
                    }),
                )?;
                self.events.reset_claims_changed();
                // Begin consumed the confirmation and committed the pending attempt. If disk
                // contention consumed the reserved time, the server can prove it sent nothing.
                let mut result = if Instant::now() >= latest_send {
                    json!({"outcome":"not-sent"})
                } else {
                    work.set_sent(true);
                    match reset_source_route::send_claim(source, db, &write) {
                        Ok(reset_source_route::SendOutcome::PreConsumeNotSent { reason }) => {
                            work.set_sent(false);
                            json!({"outcome": "not-sent", "reason": reason})
                        }
                        Ok(reset_source_route::SendOutcome::Dispatched(value)) => value,
                        Err(_) => json!({"outcome": "ambiguous"}),
                    }
                };
                drop(send_slot);
                if work.sent() && result["outcome"] == "not-sent" {
                    if account.starts_with("claude:") || account.starts_with("zai:") {
                        work.set_sent(false);
                    } else {
                        result = json!({"outcome":"ambiguous"});
                    }
                }
                let after = if work.sent() {
                    self.read(db, source, account, work.deadline - LEDGER_RESERVE)
                        .unwrap_or(Value::Null)
                } else {
                    Value::Null
                };
                ledger(
                    db,
                    "finish",
                    account,
                    json!({
                        "key":write["attemptKey"],"outcome":result["outcome"],
                        "retryAfterMs":result["retryAfterMs"],
                        // The proven no-send names one allowlisted cause; the ledger drops
                        // anything else, so provider text never reaches the receipt.
                        "reason":result["reason"].as_str().and_then(safe_reason),
                        "snapshot":after
                    }),
                )
            }
            _ => Err("shape"),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use serde_json::{Value, json};

    fn access(origin_present: bool, same_origin: bool) -> DashboardAccess {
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
            credential_transport: "https",
            direct_loopback: true,
            lan_proxy: false,
            client_address: None,
        }
    }

    /// A trusted LAN peer on plain HTTP: `secure_transport` is true because the network is
    /// trusted, the transport it recorded is plain, and the peer itself is inside
    /// `trusted_networks`.
    fn trusted_plain_hop() -> DashboardAccess {
        DashboardAccess {
            plain_transport: true,
            trusted_peer: true,
            direct_loopback: false,
            credential_transport: "plain",
            ..access(true, true)
        }
    }

    /// The same plain hop from a peer the trust ranges do not cover: `secure_transport` is false
    /// and the change must still refuse.
    fn public_plain_hop() -> DashboardAccess {
        DashboardAccess {
            secure_transport: false,
            plain_transport: true,
            direct_loopback: false,
            credential_transport: "plain",
            ..access(true, true)
        }
    }

    fn post(path: &str, access: DashboardAccess) -> Request {
        let mut request = Request::builder()
            .method(Method::POST)
            .uri(path)
            .header("content-type", "application/json")
            .header("content-length", "2")
            .body(axum::body::Body::from("{}"))
            .unwrap();
        request.extensions_mut().insert(access);
        request
    }

    fn owner(root: &Path) -> Arc<ResetRoutes> {
        Arc::new(ResetRoutes {
            root: root.to_path_buf(),
            claims: reset_claims::ResetClaims::default(),
            events: DashboardEvents(tokio::sync::broadcast::channel(4).0),
            log: Arc::new(aac_log::Log::new(root.join("log"))),
            requests: Arc::new(Semaphore::new(1)),
            sources: Arc::new(Semaphore::new(1)),
        })
    }

    /// B1 + the owner's LAN case: a grant (prepare) and a claim spend a real provider reset, so
    /// both ask the shared destructive predicate. A signed-in request from a private peer the
    /// install trusts may spend one over plain HTTP (the owner's `trust_local_network` LAN
    /// dashboard); the same plain hop from a peer the trust ranges do not cover may not. The
    /// session, origin and body checks still answer first, in their order.
    #[tokio::test]
    async fn a_trusted_plain_hop_prepares_or_claims_a_reset_but_a_public_one_cannot() {
        let root = tempfile::tempdir().unwrap();
        let owner = owner(root.path());
        for path in [
            "/api/accounts/codex:fixture/reset-claims/prepare",
            "/api/accounts/codex:fixture/reset-claims",
        ] {
            let Some((route, account)) = route(&Method::POST, path) else {
                panic!("the public route serves {path}")
            };
            // The owner's hop passes the gate: the empty body is what refuses it next, which
            // pins that the hop was not the refusal.
            let reply = admitted(
                Arc::clone(&owner),
                route,
                account.to_owned(),
                post(path, trusted_plain_hop()),
            )
            .await;
            assert_eq!(reply.status(), 400, "{path}");
            let bytes = axum::body::to_bytes(reply.into_body(), 2048).await.unwrap();
            assert!(
                String::from_utf8_lossy(&bytes).contains("invalid-body"),
                "{path}: {bytes:?}"
            );
            // AU-1: the same plain hop from a peer outside `trusted_networks` is refused before
            // any ledger or provider work, with the destructive routes' code.
            let reply = admitted(
                Arc::clone(&owner),
                route,
                account.to_owned(),
                post(path, public_plain_hop()),
            )
            .await;
            assert_eq!(reply.status(), 403, "{path}");
            let bytes = axum::body::to_bytes(reply.into_body(), 2048).await.unwrap();
            assert!(
                String::from_utf8_lossy(&bytes).contains("secure_transport_required"),
                "{path}: {bytes:?}"
            );
            // An encrypted hop passes the same gate.
            let reply = admitted(
                Arc::clone(&owner),
                route,
                account.to_owned(),
                post(path, access(true, true)),
            )
            .await;
            assert_eq!(reply.status(), 400, "{path}");
            let bytes = axum::body::to_bytes(reply.into_body(), 2048).await.unwrap();
            assert!(
                String::from_utf8_lossy(&bytes).contains("invalid-body"),
                "{path}: {bytes:?}"
            );
            // The origin gate still answers a plain request first: a plain hop with a foreign
            // origin is refused for its origin, not for its transport.
            let reply = admitted(
                Arc::clone(&owner),
                route,
                account.to_owned(),
                post(
                    path,
                    DashboardAccess {
                        same_origin: false,
                        ..public_plain_hop()
                    },
                ),
            )
            .await;
            assert_eq!(reply.status(), 403, "{path}");
            let bytes = axum::body::to_bytes(reply.into_body(), 2048).await.unwrap();
            assert!(
                String::from_utf8_lossy(&bytes).contains("origin-required"),
                "{path}: {bytes:?}"
            );
            // ...as does the session gate, before both.
            let reply = admitted(
                Arc::clone(&owner),
                route,
                account.to_owned(),
                post(
                    path,
                    DashboardAccess {
                        principal: DashboardPrincipal::Anonymous,
                        ..trusted_plain_hop()
                    },
                ),
            )
            .await;
            assert_eq!(reply.status(), 403, "{path}");
            let bytes = axum::body::to_bytes(reply.into_body(), 2048).await.unwrap();
            assert!(
                String::from_utf8_lossy(&bytes).contains("browser-session-required"),
                "{path}: {bytes:?}"
            );
        }
    }

    /// X2: a claim with same-origin assumed and no Origin header must be refused by the
    /// origin gate, before the body is read. The suite sent only foreign or absent-and-
    /// cross-site origins, so either half of the guard alone refused them all.
    #[tokio::test]
    async fn a_claim_without_an_origin_header_is_refused_before_the_body() {
        let root = tempfile::tempdir().unwrap();
        let owner = Arc::new(ResetRoutes {
            root: root.path().to_path_buf(),
            claims: reset_claims::ResetClaims::default(),
            events: DashboardEvents(tokio::sync::broadcast::channel(4).0),
            log: Arc::new(aac_log::Log::new(root.path().join("log"))),
            requests: Arc::new(Semaphore::new(1)),
            sources: Arc::new(Semaphore::new(1)),
        });
        let mut request = Request::builder()
            .method(Method::POST)
            .uri("/api/accounts/codex:fixture/reset-claims/prepare")
            .body(axum::body::Body::empty())
            .unwrap();
        request.extensions_mut().insert(access(false, true));
        let reply = admitted(owner, Route::Prepare, "codex:fixture".into(), request).await;
        assert_eq!(reply.status(), 403);
        let bytes = axum::body::to_bytes(reply.into_body(), 2048).await.unwrap();
        assert!(
            String::from_utf8_lossy(&bytes).contains("origin-required"),
            "{bytes:?}"
        );
    }

    #[test]
    fn claude_code_login_refusals_keep_their_public_reasons() {
        for reason in ["no-matching-code-login", "ambiguous-code-login"] {
            assert_eq!(safe_reason(reason), Some(reason));
        }
    }

    #[test]
    fn not_sent_refusals_keep_their_public_reasons() {
        // The reasons a proven no-send can carry into the finish ledger and receipt.
        for reason in [
            "identity-unconfirmed",
            "signed-out",
            "rate-limited",
            "step3-reset-renewal-due",
        ] {
            assert_eq!(safe_reason(reason), Some(reason));
        }
        assert_eq!(safe_reason("provider said no"), None);
    }

    #[test]
    fn fable_usage_refusals_keep_their_public_reason() {
        assert_eq!(safe_reason("no-fable-usage"), Some("no-fable-usage"));
    }

    /// L4: the composed replay fixture records this route's real no-backend answer (503 with
    /// `reset-inventory-unavailable`), not the retired TypeScript reader's 200/provider-read-only
    /// shape. The fixture is the one `m6-public-contract` replays against the native binary.
    #[tokio::test]
    async fn the_composed_fixture_records_the_native_no_backend_inventory_answer() {
        let reply = unavailable(Route::Inventory);
        let status = reply.status().as_u16();
        let bytes = axum::body::to_bytes(reply.into_body(), 4096)
            .await
            .expect("inventory refusal body");
        let body: Value = serde_json::from_slice(&bytes).expect("inventory refusal json");
        assert_eq!(status, 503);
        assert_eq!(
            body,
            json!({"status":"unavailable","code":"reset-inventory-unavailable"})
        );
        for (name, text) in [
            (
                "unix",
                include_str!("../../../../tests/spec/contract/m0-composed-unix.json"),
            ),
            (
                "windows",
                include_str!("../../../../tests/spec/contract/m0-composed-windows.json"),
            ),
        ] {
            let rows: Value = serde_json::from_str(text).expect("composed fixture");
            let rows = rows.as_object().expect("contract rows");
            let mut seen = 0;
            for (key, row) in rows {
                if !key.contains("003-") {
                    continue;
                }
                assert!(
                    row["request"]["path"]
                        .as_str()
                        .is_some_and(|path| path.ends_with("/reset-claims")),
                    "{name} {key}"
                );
                seen += 1;
                assert_eq!(
                    row["response"]["status"].as_u64(),
                    Some(503),
                    "{name} {key}"
                );
                assert_eq!(row["response"]["body"], body, "{name} {key}");
            }
            assert_eq!(seen, 2, "{name} records the session and bar rows");
        }
    }
}
