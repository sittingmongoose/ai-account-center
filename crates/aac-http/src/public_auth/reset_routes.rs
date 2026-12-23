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

const TRANSACTION_BUDGET: Duration = Duration::from_secs(115);
const SOURCE_QUEUE_BUDGET: Duration = Duration::from_secs(5);
const SOURCE_READ_BUDGET: Duration = Duration::from_secs(36);
const SOURCE_SEND_BUDGET: Duration = Duration::from_secs(24);
const LEDGER_RESERVE: Duration = Duration::from_secs(10);
const CLAUDE_INVENTORY_REUSE_MS: i64 = 29_000;
const CLAUDE_PREPARE_REUSE_MS: i64 = 29_000;
const CLAUDE_CLAIM_REUSE_MS: i64 = 29_000;

struct Execution {
    route: Route,
    account: String,
    caller: String,
    body: Value,
    hint_only: bool,
    deadline: Instant,
    sent: AtomicBool,
    mutated: AtomicBool,
}

impl Execution {
    fn sent(&self) -> bool {
        self.sent.load(Ordering::Acquire)
    }

    fn set_sent(&self, value: bool) {
        self.sent.store(value, Ordering::Release);
    }

    fn mutated(&self) -> bool {
        self.mutated.load(Ordering::Acquire)
    }

    fn set_mutated(&self, value: bool) {
        self.mutated.store(value, Ordering::Release);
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
        if matches!(route, Route::Prepare | Route::Claim) && !destructive {
            return code(403, "secure_transport_required");
        }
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
    let hint_only = matches!(route, Route::Inventory)
        && header(&parts.headers, "x-aac-reset-hint").map(str::trim) == Some("1");
    let execution = Arc::new(Execution {
        route,
        account,
        caller,
        body,
        hint_only,
        deadline: Instant::now() + TRANSACTION_BUDGET,
        sent: AtomicBool::new(false),
        mutated: AtomicBool::new(false),
    });
    let work = execution.clone();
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

fn zai_used(db: &Path, account: &str) -> Value {
    if !account.starts_with("zai:") {
        return json!([]);
    }
    aac_status::reset::Store::open(db)
        .and_then(|store| store.zai_used_inventory(account))
        .unwrap_or_else(|_| json!([]))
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
    "reset-ineligible-surface",
    "reset-ineligible-cli-version",
    "reset-ineligible-config-off",
    "reset-ineligible-tier",
    "reset-ineligible-seat",
    "reset-ineligible-mobile",
    "reset-ineligible-tenure",
    "reset-ineligible-other-experiment",
    "reset-ineligible-other",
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
                if work.hint_only {
                    return aac_status::reset::Store::open(&db)
                        .and_then(|store| {
                            store.ledger_inventory(account, CLAUDE_INVENTORY_REUSE_MS)
                        })
                        .map(reset_claims::sorted);
                }
                if account.starts_with("claude:")
                    && let Ok(Some(cached)) =
                        aac_status::reset::Store::open(&db).and_then(|store| {
                            store.reusable_claude_inventory(account, CLAUDE_INVENTORY_REUSE_MS)
                        })
                {
                    return Ok(reset_claims::sorted(cached));
                }
                match self.read(&db, &source, account, work.deadline - LEDGER_RESERVE) {
                    Ok(snapshot) => ledger(&db, "inventory", account, json!({"snapshot":snapshot})),
                    Err(error) if account.starts_with("zai:") && error != "zai-quota-unavailable" => {
                        Ok(json!({"status":"unavailable","reason":safe_reason(error).unwrap_or("reset-inventory-unavailable"),"grants":zai_used(&db, account)}))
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
                        recovery["grants"] = zai_used(&db, account);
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
        let notify = reply.is_ok() || work.mutated();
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
        if notify {
            self.events.reset_claims_changed();
        }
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
        let reuse_ms = match route {
            Route::Prepare => Some(CLAUDE_PREPARE_REUSE_MS),
            Route::Claim => Some(CLAUDE_CLAIM_REUSE_MS),
            _ => None,
        };
        let reused = if account.starts_with("claude:") {
            reuse_ms
                .zip(key.as_str())
                .and_then(|(max_age, grant_key)| {
                    aac_status::reset::Store::open(db)
                        .ok()?
                        .reusable_claude_snapshot(account, grant_key, max_age)
                        .ok()
                        .flatten()
                })
                .and_then(|snapshot| serde_json::to_value(snapshot).ok())
        } else {
            None
        };
        let snapshot = match reused {
            Some(snapshot) => snapshot,
            None => {
                let before_binding = aac_status::reset::Store::open(db)
                    .ok()
                    .and_then(|store| store.route_binding(account).ok())
                    .flatten();
                let read_result = self.read(db, source, account, read_deadline);
                let after_binding = aac_status::reset::Store::open(db)
                    .ok()
                    .and_then(|store| store.route_binding(account).ok())
                    .flatten();
                if after_binding != before_binding {
                    work.set_mutated(true);
                }
                read_result?
            }
        };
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
                let reserve_until = latest_send - LEDGER_RESERVE;
                let send_slot = self.source_slot(reserve_until)?;
                if Instant::now() >= reserve_until {
                    return Err("source-deadline");
                }
                work.set_mutated(true);
                let write = ledger(
                    db,
                    "begin",
                    account,
                    json!({
                        "key":key,"caller":caller,"token":body["confirmationToken"],"snapshot":snapshot
                    }),
                )?;
                self.events.reset_claims_changed();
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

    fn trusted_plain_hop() -> DashboardAccess {
        DashboardAccess {
            plain_transport: true,
            trusted_peer: true,
            direct_loopback: false,
            credential_transport: "plain",
            ..access(true, true)
        }
    }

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

    #[test]
    fn used_zai_lines_are_read_without_a_live_inventory() {
        use aac_status::reset::{Grant, Identity, Snapshot, Store};
        use std::collections::BTreeMap;
        let root = tempfile::tempdir().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let db = root.path().join("claims.sqlite");
        let mut store = Store::open(&db).unwrap();
        let route = "zai:acct:00000001";
        let now = 1_795_098_400_000_i64;
        let snapshot = |listed: bool, weekly: f64, at: i64| Snapshot {
            identity: Identity {
                provider: "zai".into(),
                account: "123".into(),
                organization: "org-1".into(),
                profile: "slot".into(),
                host: "nas1".into(),
            },
            read_ticket: None,
            observed_at_ms: at,
            grants: vec![
                Grant {
                    id: Some("9007199254740993".into()),
                    kind: "weekly".into(),
                    clears: vec!["seven_day".into(), "five_hour".into()],
                    left: u32::from(listed),
                    expires_at_ms: Some(now + 86_400_000),
                    usable: listed,
                    words: None,
                    variant: Some("GLOBAL".into()),
                },
                Grant {
                    id: Some("42".into()),
                    kind: "unknown".into(),
                    clears: vec![],
                    left: 0,
                    expires_at_ms: None,
                    usable: false,
                    words: Some("HOUR".into()),
                    variant: Some("GLOBAL".into()),
                },
            ],
            windows: BTreeMap::from([("seven_day".into(), weekly)]),
            executor_ready: true,
            source_binding: "key".into(),
            account_label: "Z.ai".into(),
            weekly_reset_at_ms: Some(now + 700_000_000),
        };
        let (_, ticket) = store.capture_read(route, || Ok(())).unwrap();
        let mut listed = snapshot(true, 100., now);
        store
            .bind_zai_read(route, &ticket, &listed.identity)
            .unwrap();
        listed.read_ticket = Some(ticket);
        store
            .inventory(route, &listed, now, &"1".repeat(64))
            .unwrap();
        let (_, ticket) = store.capture_read(route, || Ok(())).unwrap();
        let mut gone = snapshot(false, 0., now + 23_000);
        store.bind_zai_read(route, &ticket, &gone.identity).unwrap();
        gone.read_ticket = Some(ticket);
        store
            .inventory(route, &gone, now + 23_000, &"2".repeat(64))
            .unwrap();
        let used = zai_used(&db, route);
        let rows = used.as_array().unwrap();
        assert_eq!(rows.len(), 1, "{used}");
        assert_eq!(rows[0]["lastUsedAtMs"], now + 23_000);
        assert_eq!(rows[0]["lastUsedSource"], "seen");
        assert!(
            zai_used(&db, "claude:fixture")
                .as_array()
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn claude_reset_ineligible_refusals_keep_allowlisted_reasons() {
        for reason in [
            "reset-ineligible-surface",
            "reset-ineligible-cli-version",
            "reset-ineligible-config-off",
            "reset-ineligible-tier",
            "reset-ineligible-seat",
            "reset-ineligible-mobile",
            "reset-ineligible-tenure",
            "reset-ineligible-other-experiment",
            "reset-ineligible-other",
        ] {
            assert_eq!(safe_reason(reason), Some(reason));
        }
        assert_eq!(safe_reason("reset-ineligible-secret"), None);
    }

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
