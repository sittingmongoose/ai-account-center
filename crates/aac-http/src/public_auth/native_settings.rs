use super::{
    DashboardAccess, DashboardEvent, DashboardEvents, DashboardPrincipal, Reply, set_header,
};
use crate::{
    preferences_write::{LEASE_WAIT, retry_busy_lease},
    registered,
    table::Pool,
};
use aac_core::Cause;
use aac_files::registry::{self, Owners, Role};
use aac_views::decline::Decline;
use axum::{
    body::{Body, Bytes},
    extract::Request,
    http::Method,
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::{sync::Arc, time::Instant};
use tokio::sync::{Mutex, OwnedMutexGuard};

const SETTINGS_CAP: usize = 4096;
const VISIBILITY_CAP: usize = 8 * 1024;

pub(super) fn route(method: &Method, path: &str) -> Option<Family> {
    let method = if *method == Method::HEAD {
        &Method::GET
    } else {
        method
    };
    let family = match path.trim_end_matches('/') {
        "/api/accounts/settings" => Family::Settings,
        "/api/accounts/preferences" => Family::Preferences,
        "/api/accounts/visibility" => Family::Visibility,
        _ => return None,
    };
    let allowed = match family {
        Family::Settings => matches!(*method, Method::GET | Method::PUT),
        Family::Preferences | Family::Visibility => {
            matches!(*method, Method::GET | Method::PUT | Method::PATCH)
        }
    };
    allowed.then_some(family)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Family {
    Settings,
    Preferences,
    Visibility,
}

#[cfg(test)]
#[derive(Default)]
pub(super) struct WriteGate {
    state: std::sync::Mutex<(bool, bool)>,
    wake: std::sync::Condvar,
}

#[cfg(test)]
impl WriteGate {
    pub(super) const WAIT_CAP: std::time::Duration = std::time::Duration::from_secs(10);

    fn lock_state(&self) -> std::sync::MutexGuard<'_, (bool, bool)> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn enter(&self) {
        let mut state = self.lock_state();
        state.0 = true;
        self.wake.notify_all();
        let (state, _) = self
            .wake
            .wait_timeout_while(state, Self::WAIT_CAP, |state| !state.1)
            .unwrap_or_else(|poison| poison.into_inner());
        assert!(
            state.1,
            "the settings write gate was not released within 10 seconds"
        );
    }

    pub(super) fn wait_entered(&self) {
        let (state, _) = self
            .wake
            .wait_timeout_while(self.lock_state(), Self::WAIT_CAP, |state| !state.0)
            .unwrap_or_else(|poison| poison.into_inner());
        assert!(
            state.0,
            "no settings save entered the write gate within 10 seconds"
        );
    }

    pub(super) fn release(&self) {
        let mut state = self.lock_state();
        state.1 = true;
        self.wake.notify_all();
    }
}

#[derive(Clone)]
pub(super) struct Settings {
    root: PathBuf,
    events: DashboardEvents,
    owners: Owners,
    limits: crate::limits::Limits,
    write_turns: [Arc<Mutex<()>>; 3],
    #[cfg(test)]
    write_gate: Option<Arc<WriteGate>>,
}

impl Settings {
    pub(super) fn new(root: PathBuf, events: DashboardEvents) -> Self {
        Self {
            root,
            events,
            owners: owners(),
            limits: crate::limits::Limits::new(),
            write_turns: Default::default(),
            #[cfg(test)]
            write_gate: None,
        }
    }

    #[cfg(test)]
    pub(super) fn set_write_gate(&mut self, gate: Arc<WriteGate>) {
        self.write_gate = Some(gate);
    }

    async fn write_turn(&self, family: Family) -> Result<(OwnedMutexGuard<()>, Instant), Reply> {
        let deadline = Instant::now() + LEASE_WAIT;
        let lock = self.write_turns[family as usize].clone();
        let turn = tokio::time::timeout_at(deadline.into(), lock.lock_owned())
            .await
            .map_err(|_| writer_busy(family))?;
        Ok((turn, deadline))
    }

    #[cfg(test)]
    pub(super) fn read_limits(&self) -> crate::limits::Limits {
        self.limits.clone()
    }

    pub(super) fn router(&self, router: axum::Router) -> axum::Router {
        let settings = Arc::new(self.clone());
        router
            .route("/api/accounts/settings", axum::routing::any(owner_route))
            .route("/api/accounts/preferences", axum::routing::any(owner_route))
            .route("/api/accounts/visibility", axum::routing::any(owner_route))
            .layer(axum::Extension(settings))
    }

    pub(super) async fn handle(
        &self,
        access: &DashboardAccess,
        family: Family,
        request: Request,
    ) -> Reply {
        let head = request.method() == Method::HEAD;
        let read = access.open_read(request.method());
        let reply = match access.principal {
            DashboardPrincipal::Anonymous if read => match family {
                Family::Settings => self.settings(request).await,
                Family::Preferences => self.preferences(request).await,
                Family::Visibility => self.visibility(request).await,
            },
            DashboardPrincipal::Anonymous => {
                super::error(401, "auth_required", "Authentication required")
            }
            DashboardPrincipal::Device { .. } => super::error(
                403,
                "device_scope",
                "This action needs a signed-in dashboard session.",
            ),
            DashboardPrincipal::Browser { .. } => match family {
                Family::Settings => self.settings(request).await,
                Family::Preferences => self.preferences(request).await,
                Family::Visibility => self.visibility(request).await,
            },
        };
        truncate(reply, head)
    }

    async fn settings(&self, request: Request) -> Reply {
        if request.uri().query().is_some_and(|query| {
            url::form_urlencoded::parse(query.as_bytes()).any(|(key, _)| !key.is_empty())
        }) {
            return no_store(super::plain(400, "Unexpected settings query."));
        }
        if matches!(*request.method(), Method::GET | Method::HEAD) {
            let root = self.root.clone();
            let reply = match self
                .limits
                .blocking(crate::table::Pool::Reads, move || Ok(settings_read(&root)))
                .await
            {
                Ok(value) => super::response(200, value),
                Err(_) => super::plain(500, "Usage refresh settings could not be read."),
            };
            return no_store(reply);
        }
        let body = match self.write(request, Family::Settings, SETTINGS_CAP).await {
            Ok(body) => body,
            Err(reply) => return reply,
        };
        let Some(seconds) = settings_interval(&body) else {
            return no_store(body_refusal(Family::Settings));
        };
        let (turn, deadline) = match self.write_turn(Family::Settings).await {
            Ok(admitted) => admitted,
            Err(reply) => return reply,
        };
        let root = self.root.clone();
        let owners = self.owners.clone();
        #[cfg(test)]
        let write_gate = self.write_gate.clone();
        let saved = self
            .limits
            .blocking(Pool::Reads, move || {
                let _turn = turn;
                #[cfg(test)]
                if let Some(gate) = write_gate {
                    gate.enter();
                }
                Ok(settings_write(&root, &owners, seconds, deadline))
            })
            .await;
        match saved {
            Ok(Ok(value)) => no_store(super::response(200, value)),
            Ok(Err(Decline::Busy)) => writer_busy(Family::Settings),
            Err(Decline::Busy) => save_pool_busy("settings_busy"),
            _ => no_store(super::plain(
                500,
                "Usage refresh settings could not be saved.",
            )),
        }
    }

    async fn preferences(&self, request: Request) -> Reply {
        if request.uri().query().is_some_and(|query| !query.is_empty()) {
            return no_store(super::plain(400, "Unexpected preferences query."));
        }
        if matches!(*request.method(), Method::GET | Method::HEAD) {
            let root = self.root.clone();
            let reply = match self
                .limits
                .blocking(crate::table::Pool::Reads, move || {
                    Ok(crate::account_reads::preferences(&root)
                        .or_else(|| crate::preferences_write::pending(&root))
                        .unwrap_or_else(|| Value::Object(crate::account_reads::defaults())))
                })
                .await
            {
                Ok(value) => super::response(200, value),
                Err(_) => super::plain(500, "Dashboard preferences could not be read."),
            };
            return no_store(reply);
        }
        let patch = request.method() == Method::PATCH;
        let body = match self
            .write(
                request,
                Family::Preferences,
                crate::preferences_write::INPUT_CAP,
            )
            .await
        {
            Ok(body) => body,
            Err(reply) => return reply,
        };
        let (turn, deadline) = match self.write_turn(Family::Preferences).await {
            Ok(admitted) => admitted,
            Err(reply) => return reply,
        };
        let root = self.root.clone();
        let owners = self.owners.clone();
        #[cfg(test)]
        let write_gate = self.write_gate.clone();
        let saved = self
            .limits
            .blocking(crate::table::Pool::Reads, move || {
                let _turn = turn;
                #[cfg(test)]
                if let Some(gate) = write_gate {
                    gate.enter();
                }
                Ok(crate::preferences_write::save_public(
                    &root, &owners, patch, &body, deadline,
                ))
            })
            .await;
        match saved {
            Ok(Ok(value)) => no_store(super::response(200, value)),
            Ok(Err(crate::preferences_write::PublicError::Refused(message))) => {
                no_store(super::plain(400, &message))
            }
            Ok(Err(crate::preferences_write::PublicError::Invalid)) => {
                no_store(super::plain(400, "Preferences are not valid."))
            }
            Ok(Err(crate::preferences_write::PublicError::Busy)) => {
                writer_busy(Family::Preferences)
            }
            Err(Decline::Busy) => save_pool_busy("preferences_busy"),
            _ => no_store(super::plain(
                500,
                "Dashboard preferences could not be saved.",
            )),
        }
    }

    async fn visibility(&self, request: Request) -> Reply {
        if request.uri().query().is_some() {
            return no_store(super::error(
                400,
                "unexpected_query",
                "This request does not take a query string.",
            ));
        }
        if matches!(*request.method(), Method::GET | Method::HEAD) {
            let root = self.root.clone();
            let reply = match self
                .limits
                .blocking(crate::table::Pool::Reads, move || {
                    Ok(crate::account_reads::visibility(&root))
                })
                .await
            {
                Ok(Some(value)) => super::response(200, value["visibility"].clone()),
                _ => super::error(
                    500,
                    "visibility_unavailable",
                    "Account visibility could not be read safely.",
                ),
            };
            return no_store(reply);
        }
        let patch = request.method() == Method::PATCH;
        let body = match self
            .write(request, Family::Visibility, VISIBILITY_CAP)
            .await
        {
            Ok(body) => body,
            Err(reply) => return reply,
        };
        if !crate::visibility_write::body_valid(patch, &body) {
            return no_store(body_refusal(Family::Visibility));
        }
        let (turn, deadline) = match self.write_turn(Family::Visibility).await {
            Ok(admitted) => admitted,
            Err(reply) => return reply,
        };
        let root = self.root.clone();
        let owners = self.owners.clone();
        #[cfg(test)]
        let write_gate = self.write_gate.clone();
        let saved = self
            .limits
            .blocking(crate::table::Pool::Reads, move || {
                let _turn = turn;
                #[cfg(test)]
                if let Some(gate) = write_gate {
                    gate.enter();
                }
                Ok(crate::visibility_write::save_public(
                    &root, &owners, patch, &body, deadline,
                ))
            })
            .await;
        let reply = match saved {
            Ok(Ok(value)) if value["state"] == "saved" => {
                super::response(200, value["visibility"].clone())
            }
            Ok(Err(Decline::Shape)) | Ok(Ok(_)) => super::error(
                500,
                "visibility_unavailable",
                "Account visibility could not be read safely.",
            ),
            Ok(Err(Decline::Busy)) => writer_busy(Family::Visibility),
            Err(Decline::Busy) => save_pool_busy("visibility_busy"),
            Ok(Err(_)) | Err(_) => super::error(
                500,
                "visibility_write_failed",
                "Account visibility could not be saved.",
            ),
        };
        if reply.status() == 200 {
            self.events.publish(DashboardEvent::AccountsChanged {});
        }
        no_store(reply)
    }

    async fn write(&self, request: Request, family: Family, cap: usize) -> Result<Bytes, Reply> {
        let origin = request
            .headers()
            .get("origin")
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        let access = request.extensions().get::<DashboardAccess>().cloned();
        let same = access
            .as_ref()
            .is_some_and(|access| access.origin_present && access.same_origin);
        if origin.is_empty() || !same {
            return Err(no_store(origin_refusal(family)));
        }
        if !access
            .as_ref()
            .is_some_and(super::lifecycle::destructive_hop)
        {
            return Err(no_store(secure_refusal(family)));
        }
        if !json_content(&request) {
            return Err(no_store(media_refusal(family)));
        }
        match body(request, cap).await {
            Some(body) => Ok(body),
            None => Err(no_store(body_refusal(family))),
        }
    }
}

fn writer_busy(family: Family) -> Reply {
    let (code, message) = match family {
        Family::Settings => (
            "settings_busy",
            "Another settings save is in progress. Try again.",
        ),
        Family::Preferences => (
            "preferences_busy",
            "Another preferences save is in progress. Try again.",
        ),
        Family::Visibility => (
            "visibility_busy",
            "Another visibility save is in progress. Try again.",
        ),
    };
    super::error(409, code, message)
}

fn save_pool_busy(code: &str) -> Reply {
    super::error(409, code, "The dashboard is busy. Try again.")
}

fn origin_refusal(family: Family) -> Reply {
    match family {
        Family::Settings => super::plain(403, "Settings require the dashboard origin."),
        Family::Preferences => super::plain(403, "Preferences require the dashboard origin."),
        Family::Visibility => super::error(
            403,
            "origin_required",
            "This change requires the dashboard origin.",
        ),
    }
}

fn secure_refusal(family: Family) -> Reply {
    match family {
        Family::Settings => super::plain(
            403,
            "Settings need the secure dashboard address (HTTPS or a tunnel).",
        ),
        Family::Preferences => super::plain(
            403,
            "Preferences need the secure dashboard address (HTTPS or a tunnel).",
        ),
        Family::Visibility => super::error(
            403,
            "secure_transport_required",
            "This change needs the secure dashboard address (HTTPS or a tunnel).",
        ),
    }
}

fn media_refusal(family: Family) -> Reply {
    match family {
        Family::Settings => super::plain(415, "Settings require application/json."),
        Family::Preferences => super::plain(415, "Preferences require application/json."),
        Family::Visibility => super::error(
            415,
            "json_required",
            "This change requires application/json.",
        ),
    }
}

fn body_refusal(family: Family) -> Reply {
    match family {
        Family::Settings => super::plain(400, "Choose a whole number of seconds from 30 to 3600."),
        Family::Preferences => super::plain(400, "Preferences are not valid."),
        Family::Visibility => super::error(
            400,
            "invalid_body",
            "Send visibility lists with known providers and at most 128 valid ids each.",
        ),
    }
}

pub(super) fn owners() -> Owners {
    let Ok(rows) = registry::rows() else {
        return Owners::defaults(&[]);
    };
    let files = rows
        .iter()
        .map(|row| {
            let owner = if row.moves_with.as_deref() == Some("writes") {
                Role::RustService
            } else {
                row.owner
            };
            (row.id.clone(), owner.word().to_owned())
        })
        .collect();
    Owners::from_boot(rows, &files).unwrap_or_else(|_| Owners::defaults(&[]))
}

fn settings_read(root: &Path) -> Value {
    json!({"refreshIntervalSeconds": refresh_interval_seconds(root)})
}

pub(crate) fn refresh_interval_seconds(root: &Path) -> u64 {
    fn read(root: &Path) -> Option<u64> {
        let (file, policy) = registered::file(root, "account-refresh-settings")?;
        let aac_files::read::Read::Bytes(bytes, _) = aac_files::read::read(&file, &policy) else {
            return None;
        };
        let value =
            crate::json_object::from_slice::<Value>(&bytes, &["refreshIntervalSeconds"]).ok()?;
        value["refreshIntervalSeconds"]
            .as_u64()
            .filter(|seconds| (30..=3600).contains(seconds))
    }
    read(root).unwrap_or(60)
}

fn settings_interval(body: &[u8]) -> Option<i64> {
    let value: Value = crate::json_object::from_slice(body, &["refreshIntervalSeconds"]).ok()?;
    value["refreshIntervalSeconds"]
        .as_i64()
        .filter(|seconds| (30..=3600).contains(seconds))
}

fn settings_write(
    root: &Path,
    owners: &Owners,
    seconds: i64,
    deadline: Instant,
) -> Result<Value, Decline> {
    let rows = registry::rows().map_err(|_| Decline::Internal)?;
    let file = retry_busy_lease(deadline, || {
        owners
            .claim(rows, "account-refresh-settings", root, None)
            .map_err(|error| {
                if error.cause == Cause::Busy {
                    Decline::Busy
                } else {
                    Decline::Unsupported
                }
            })
    })?;
    let value = json!({"refreshIntervalSeconds": seconds});
    let mut bytes = serde_json::to_vec(&value).map_err(|_| Decline::Internal)?;
    bytes.push(b'\n');
    file.replace_settings(&bytes)
        .map_err(|_| Decline::Internal)?;
    file.clean_settings_temporaries();
    Ok(value)
}

fn json_content(request: &Request) -> bool {
    super::header(request.headers(), "content-type")
        .and_then(|value| value.split(';').next())
        .is_some_and(|media| media.trim().eq_ignore_ascii_case("application/json"))
}

async fn body(request: Request, cap: usize) -> Option<Bytes> {
    let declared = request
        .headers()
        .get("content-length")
        .and_then(|size| size.to_str().ok())
        .and_then(|size| size.parse::<usize>().ok());
    if declared.is_some_and(|size| size > cap) {
        return None;
    }
    axum::body::to_bytes(request.into_body(), cap).await.ok()
}

fn truncate(mut reply: Reply, head: bool) -> Reply {
    if head {
        *reply.body_mut() = Body::empty();
    }
    reply
}

fn no_store(mut reply: Reply) -> Reply {
    set_header(&mut reply, "cache-control", "no-store");
    reply
}

async fn owner_route(
    axum::extract::Extension(settings): axum::extract::Extension<Arc<Settings>>,
    request: Request,
) -> Reply {
    let Some(family) = route(request.method(), request.uri().path()) else {
        return super::plain(404, "API endpoint was not found.");
    };
    let Some(access) = request.extensions().get::<DashboardAccess>().cloned() else {
        return super::service_error();
    };
    settings.handle(&access, family, request).await
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use axum::body::Body;

    fn admitted(plain: bool, trusted: bool, body: &'static str) -> Request {
        let mut access = DashboardAccess::test_browser();
        access.plain_transport = plain;
        access.trusted_peer = trusted;
        let mut request = Request::builder()
            .method(Method::PUT)
            .header("origin", "http://127.0.0.1:3000")
            .header("content-type", "application/json")
            .body(axum::body::Body::from(body))
            .unwrap();
        request.extensions_mut().insert(access);
        request
    }

    #[tokio::test]
    async fn a_trusted_plain_hop_saves_and_an_untrusted_one_cannot() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let settings = Settings::new(root, DashboardEvents(tokio::sync::broadcast::channel(4).0));
        let bodies = [
            (Family::Settings, "{\"refreshIntervalSeconds\":120}", 4096),
            (Family::Preferences, "{}", 8 * 1024),
            (Family::Visibility, "{}", 8 * 1024),
        ];
        for (family, body, cap) in bodies {
            for (plain, trusted) in [(false, false), (true, true), (true, false)] {
                let reply = settings
                    .write(admitted(plain, trusted, body), family, cap)
                    .await;
                if plain && !trusted {
                    let reply = reply.expect_err("an untrusted plain hop must not change settings");
                    assert_eq!(reply.status(), 403);
                } else {
                    reply.expect("a loopback or trusted-LAN hop still saves");
                }
            }
        }
    }

    fn access_fixture(auth_enabled: bool, principal: DashboardPrincipal) -> DashboardAccess {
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

    fn settings() -> (tempfile::TempDir, Settings) {
        let root = tempfile::tempdir().expect("temporary root");
        let events = DashboardEvents(tokio::sync::broadcast::channel(4).0);
        let settings = Settings::new(root.path().to_owned(), events);
        (root, settings)
    }

    fn request(method: Method, body: &'static str) -> Request {
        Request::builder()
            .method(method)
            .uri("/api/accounts/settings")
            .header(axum::http::header::CONTENT_TYPE, "application/json")
            .body(Body::from(body))
            .expect("request")
    }

    #[tokio::test]
    async fn open_mode_reads_the_settings_and_refuses_a_write() {
        let (_root, settings) = settings();
        let open = access_fixture(false, DashboardPrincipal::Anonymous);
        let reply = settings
            .handle(&open, Family::Settings, request(Method::GET, ""))
            .await;
        assert_eq!(reply.status(), 200, "the open-mode read is served");
        let reply = settings
            .handle(&open, Family::Settings, request(Method::PUT, "{}"))
            .await;
        assert_eq!(
            reply.status(),
            401,
            "the open-mode write keeps auth_required"
        );

        let signed_out = access_fixture(true, DashboardPrincipal::Anonymous);
        let reply = settings
            .handle(&signed_out, Family::Settings, request(Method::GET, ""))
            .await;
        assert_eq!(reply.status(), 401, "auth on keeps the read refused");
    }
}
