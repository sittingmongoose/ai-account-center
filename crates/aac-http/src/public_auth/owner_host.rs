//! The public front door's one owner host.
//!
//! Unix pins a compatible private service for the lifetime of the dashboard or starts the
//! same service in its own runtime. Windows runs the shared owners and store in-process.
//! Route groups keep public admission and encoding and use the host for owner operations.

#[cfg(unix)]
use super::service_link::ServiceLink;
use super::{HubCache, native_owners};
use crate::public_auth::DashboardEvents;
use axum::body::Bytes;
use axum::http::HeaderMap;
#[cfg(unix)]
use serde_json::Value as Json;
#[cfg(unix)]
use serde_json::json;
#[cfg(unix)]
use std::time::Duration;
use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

/// Set to `on` to let this boot answer its groups itself (the cutover switch).
pub(super) const SWITCH: &str = "AAC_RUST_CUT_NATIVE_ROUTES";

/// One service reply, as it crossed the socket (or an in-process owner's answer).
pub(super) struct ServiceReply {
    pub status: u16,
    pub headers: HeaderMap,
    pub body: Bytes,
}

pub(super) struct OwnerHost {
    root: PathBuf,
    /// The cut pins its private generation. The legacy composition fixture follows its
    /// reference supervisor's descriptor.
    #[cfg(unix)]
    embed: bool,
    #[cfg(unix)]
    link: Mutex<Option<ServiceLink>>,
    #[cfg(all(test, unix))]
    descriptor_lookups: std::sync::atomic::AtomicUsize,
    #[cfg(unix)]
    embedded: tokio::sync::Mutex<Option<Embedded>>,
    /// The in-process public owners this boot started (Accounts collection, Re-check,
    /// App Updates, settings/writes). One set, whichever platform; the groups ask it directly.
    public: Mutex<Option<PublicOwners>>,
    usage_samples: Mutex<crate::status_produce::UsageSamples>,
    /// Route groups registered on this host, mounted on the public API router before the guard.
    routes: Mutex<Vec<(&'static str, axum::Router)>>,
    /// The in-process owners for a platform without the private service (Windows).
    #[cfg(not(unix))]
    local: tokio::sync::Mutex<Option<std::sync::Arc<crate::owners::Owners>>>,
    #[cfg(not(unix))]
    local_stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    #[cfg(not(unix))]
    analytics_live: std::sync::Arc<crate::analytics_live::Live>,
    #[cfg(not(unix))]
    analytics_reads: crate::limits::Limits,
    #[cfg(not(unix))]
    cursor: std::sync::Arc<crate::account_usage::cursor::Reader>,
    #[cfg(not(unix))]
    analytics_cache: std::sync::Arc<crate::analytics_saved::Saved>,
    #[cfg(not(unix))]
    agents: Mutex<Option<std::sync::Arc<crate::agent_transport::Agents>>>,
}

struct PublicOwners {
    native: native_owners::NativeOwners,
    jobs: native_owners::Jobs,
}

#[cfg(unix)]
struct Embedded {
    stop: tokio::sync::oneshot::Sender<()>,
    task: tokio_util::task::AbortOnDropHandle<std::io::Result<()>>,
    descriptor: aac_files::OwnedStore,
    boot_id: String,
    link: ServiceLink,
}

/// Whether this boot answers its groups itself.
pub(super) fn enabled() -> bool {
    std::env::var(SWITCH).as_deref() == Ok("on")
}

#[cfg(unix)]
fn random_hex<const N: usize>() -> Option<String> {
    super::storage::random::<N>()
        .ok()
        .map(|bytes| super::storage::hex(&bytes))
}

impl OwnerHost {
    pub(super) fn new(root: PathBuf, embed: bool) -> std::sync::Arc<Self> {
        #[cfg(not(unix))]
        let _ = embed;
        std::sync::Arc::new(Self {
            root,
            #[cfg(unix)]
            embed,
            #[cfg(unix)]
            link: Mutex::new(None),
            #[cfg(all(test, unix))]
            descriptor_lookups: std::sync::atomic::AtomicUsize::new(0),
            #[cfg(unix)]
            embedded: tokio::sync::Mutex::new(None),
            public: Mutex::new(None),
            usage_samples: Mutex::default(),
            routes: Mutex::new(Vec::new()),
            #[cfg(not(unix))]
            local: tokio::sync::Mutex::new(None),
            #[cfg(not(unix))]
            local_stop: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            #[cfg(not(unix))]
            analytics_live: std::sync::Arc::default(),
            #[cfg(not(unix))]
            analytics_reads: crate::limits::Limits::new(),
            #[cfg(not(unix))]
            cursor: std::sync::Arc::default(),
            #[cfg(not(unix))]
            analytics_cache: std::sync::Arc::default(),
            #[cfg(not(unix))]
            agents: Mutex::new(None),
        })
    }

    pub(super) fn root(&self) -> &Path {
        &self.root
    }

    /// `agents` is the boot's one `Agents` pool, shared with the embedded private
    /// service so the local-work gate is not split (MEM7 lane 2).
    #[cfg(unix)]
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn start_cut(
        &self,
        adopted: Option<ServiceLink>,
        renewal: bool,
        agents: std::sync::Arc<crate::agent_transport::Agents>,
    ) -> std::io::Result<()> {
        let mut embedded = self.embedded.lock().await;
        let link = if let Some(link) = adopted {
            link
        } else {
            let boot = self.start_embedded(renewal, agents).await?;
            let link = boot.link.clone();
            *embedded = Some(boot);
            link
        };
        *self.link.lock().unwrap_or_else(|p| p.into_inner()) = Some(link);
        Ok(())
    }

    /// An adopted owner keeps its own process and lease. Losing it shuts down the public
    /// listener so the next boot can reselect both the store and collection generations.
    #[cfg(unix)]
    pub(super) async fn watch_cut(&self, hub: &HubCache) {
        if self.embedded.lock().await.is_some() {
            loop {
                if self
                    .embedded
                    .lock()
                    .await
                    .as_ref()
                    .is_none_or(|boot| boot.task.is_finished())
                {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
        let Some(link) = self.published_link() else {
            return;
        };
        let mut misses = 0;
        while misses < 3 {
            if link.healthy().await {
                misses = 0;
                link.publish_hub(hub).await;
            } else {
                misses += 1;
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    }

    /// Register one named in-process route group. Its router is merged into the public API
    /// router before the dashboard guard, so its handlers see `Extension<DashboardAccess>`
    /// (the verified principal and the origin/transport facts) exactly as `edges` does; the
    /// group keeps its own admission sentences and encoding.
    pub(super) fn register(&self, name: &'static str, routes: axum::Router) {
        let mut held = self.routes.lock().unwrap_or_else(|p| p.into_inner());
        if !held.iter().any(|(held, _)| *held == name) {
            held.push((name, routes));
        }
    }

    /// The registered groups, merged onto the API router.
    pub(super) fn mount(&self, router: axum::Router) -> axum::Router {
        let held = self.routes.lock().unwrap_or_else(|p| p.into_inner());
        let mut router = router;
        for (_, routes) in held.iter() {
            router = router.merge(routes.clone());
        }
        router
    }

    /// The in-process owners this platform runs instead of a private service. Windows has no
    /// private service: its Status/Scoreboard/store/answers owners run here, once, with their
    /// jobs. Unix answers through the service (or its in-process start), so this is `None`.
    pub(super) async fn local(&self) -> Option<std::sync::Arc<crate::owners::Owners>> {
        #[cfg(unix)]
        {
            None
        }
        #[cfg(not(unix))]
        {
            let mut held = self.local.lock().await;
            if self.local_stop.load(std::sync::atomic::Ordering::Acquire) {
                return None;
            }
            if let Some(owners) = held.as_ref() {
                return Some(owners.clone());
            }
            let ccs = self.root.canonicalize().ok()?;
            let (reports, registry_dir) = share_roots(
                std::env::var("AAC_AGENT_REPORTS_DIR").ok().as_deref(),
                std::env::var("AAC_PM_MAIL_REGISTRY_DIR").ok().as_deref(),
            );
            let config = crate::owners::Config {
                ccs_dir: ccs.clone(),
                store: crate::store_host::StoreBoot::for_public(&ccs),
                owned: Some(crate::owners::OwnedBoot {
                    reports_root: reports.clone(),
                    registry_dir,
                    status: true,
                    scoreboard: true,
                }),
                files: None,
                agents: self
                    .agents
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .clone(),
            };
            let owners = std::sync::Arc::new(
                crate::owners::Owners::start(config, crate::feed::Feeds::new()).ok()?,
            );
            if let Some(store) = owners.store.clone() {
                let opener = store.clone();
                let _ = tokio::task::spawn_blocking(move || opener.open_at_boot()).await;
                tokio::spawn(store.jobs(self.local_stop.clone()));
            }
            crate::status_owned::initialize_reports(reports).await;
            if let Some(owner) = &owners.scoreboard_owned {
                owner.seed().await;
                owner.prepare_local().await;
            }
            if let Some(produce) = owners.status_produce.clone() {
                let stop = self.local_stop.clone();
                tokio::spawn(produce.jobs(stop));
            }
            if let Some(owner) = &owners.status_owned {
                let owner = owner.clone();
                let produce = owners.status_produce.clone();
                let stop = self.local_stop.clone();
                tokio::spawn(async move { crate::status_owned::jobs(owner, produce, stop).await });
            }
            if let Some(owner) = &owners.scoreboard_owned {
                let catalog = owner.clone();
                let stop = self.local_stop.clone();
                tokio::spawn(async move {
                    crate::scoreboard_owned::catalog_jobs(catalog, stop, false).await
                });
                let ingest = owner.clone();
                let stop = self.local_stop.clone();
                tokio::spawn(async move {
                    crate::scoreboard_owned::ingest_jobs(ingest, stop, false).await
                });
            }
            if let Some(answers) = &owners.answers_owned {
                let answers = answers.clone();
                let stop = self.local_stop.clone();
                tokio::spawn(async move { crate::answers_owned::jobs(answers, stop).await });
            }
            *held = Some(owners.clone());
            Some(owners)
        }
    }

    /// Start the platform's public owners (the same `NativeOwners` the direct call site used).
    /// The host is then the one place that owns them and their jobs. `agents` is the boot's
    /// one `Agents` pool, shared with the private service (MEM7 lane 2).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn start_public(
        self: &std::sync::Arc<Self>,
        groups: native_owners::Groups,
        hub: HubCache,
        events: DashboardEvents,
        agents: std::sync::Arc<crate::agent_transport::Agents>,
    ) -> std::io::Result<()> {
        #[cfg(not(unix))]
        {
            *self.agents.lock().unwrap_or_else(|p| p.into_inner()) = Some(agents.clone());
        }
        let (native, jobs) = native_owners::NativeOwners::start(
            self.root.clone(),
            groups,
            hub,
            events,
            std::sync::Arc::downgrade(self),
            agents,
        )?;
        *self.public.lock().unwrap_or_else(|p| p.into_inner()) =
            Some(PublicOwners { native, jobs });
        Ok(())
    }

    pub(super) async fn record_status_sample(
        &self,
        cache: &crate::account_usage::AccountUsageCache,
    ) {
        #[cfg(feature = "parity-fixtures")]
        if std::env::var("AAC_RUST_CUT_FIXTURE_NO_STATUS_USAGE").as_deref() == Ok("1") {
            return;
        }
        let usage = self
            .usage_samples
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .project(&self.root, cache);
        let Some(usage) = usage else {
            return;
        };
        #[cfg(not(unix))]
        if let Some(produce) = self
            .local()
            .await
            .and_then(|owner| owner.status_produce.clone())
        {
            produce.set_usage(Some(usage));
        }
        #[cfg(unix)]
        if let Ok(bytes) = serde_json::to_vec(&usage) {
            let principal = r#"{"kind":"session","id":"front-door","role":"service"}"#;
            self.request(
                "PUT",
                "/internal/status/usage",
                principal,
                &[("content-type", "application/json")],
                Some(&bytes),
            )
            .await;
        }
    }

    pub(super) async fn record_login_events(&self, records: &[aac_store::logins::Record]) -> bool {
        #[cfg(unix)]
        {
            let Ok(body) = serde_json::to_string(records) else {
                return false;
            };
            let principal = r#"{"kind":"session","id":"front-door","role":"service"}"#;
            self.request(
                "POST",
                "/internal/store/recordLoginEvents",
                principal,
                &[("content-type", "application/json")],
                Some(body.as_bytes()),
            )
            .await
            .is_some_and(|reply| reply.status == 200)
        }
        #[cfg(not(unix))]
        {
            let Some(store) = self.local().await.and_then(|owners| owners.store.clone()) else {
                return false;
            };
            store.submit_login_events(records).await
        }
    }

    /// The public owners this boot started, for the routes that answer from them.
    pub(super) fn public_owners(&self) -> Option<native_owners::NativeOwners> {
        self.public
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .map(|owners| owners.native.clone())
    }

    /// Stop the public owners' jobs (their collectors) at shutdown.
    pub(super) async fn stop_public(&self) {
        let owners = self.public.lock().unwrap_or_else(|p| p.into_inner()).take();
        if let Some(owners) = owners {
            owners.jobs.stop().await;
        }
    }

    #[cfg(unix)]
    fn published_link(&self) -> Option<ServiceLink> {
        let mut held = self.link.lock().unwrap_or_else(|p| p.into_inner());
        if held.is_none() && !self.embed {
            #[cfg(test)]
            self.descriptor_lookups
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            *held = ServiceLink::load(&self.root);
        }
        held.clone()
    }

    #[cfg(unix)]
    fn forget_link(&self, failed: &ServiceLink) {
        if self.embed {
            return;
        }
        let mut held = self.link.lock().unwrap_or_else(|p| p.into_inner());
        if held.as_ref() == Some(failed) {
            *held = None;
        }
    }

    /// The cut selects its owner before starting the listener. The reference can still be
    /// waiting on its own supervisor.
    #[cfg(unix)]
    async fn link(&self) -> Option<ServiceLink> {
        if let Some(link) = self.published_link() {
            return Some(link);
        }
        if self.embed {
            return None;
        }
        for _ in 0..100 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            if let Some(link) = self.published_link() {
                return Some(link);
            }
        }
        None
    }

    /// Whether a private service (running or started here) answers this boot.
    pub(super) async fn ready(&self) -> bool {
        #[cfg(unix)]
        {
            self.link().await.is_some()
        }
        #[cfg(not(unix))]
        {
            false
        }
    }

    #[cfg(not(unix))]
    pub(super) fn cursor(&self) -> std::sync::Arc<crate::account_usage::cursor::Reader> {
        self.cursor.clone()
    }

    /// One request a group already admitted: the service's reply, or `None` when no owner is
    /// reachable (the group answers its own decline). A failed hop drops the cached endpoint so
    /// the next request picks up a restarted service's descriptor.
    pub(super) async fn request(
        &self,
        method: &str,
        uri: &str,
        principal: &str,
        headers: &[(&str, &str)],
        body: Option<&[u8]>,
    ) -> Option<ServiceReply> {
        #[cfg(unix)]
        {
            let link = self.link().await?;
            let reply = link.request(method, uri, principal, headers, body).await;
            if reply.is_none() {
                self.forget_link(&link);
            }
            reply
        }
        #[cfg(not(unix))]
        {
            use aac_views::decline::Decline;
            use axum::http::{HeaderValue, header::CONTENT_TYPE};

            let _ = headers;
            let path = uri.split_once('?').map_or(uri, |(path, _)| path);
            if (method, path) != ("PUT", "/internal/collection-cursor") {
                return None;
            }
            let mut headers = HeaderMap::new();
            headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
            if principal.len() > 512
                || !crate::json_object::from_slice::<aac_api::VerifiedPrincipal>(
                    principal.as_bytes(),
                    &["kind", "id", "role"],
                )
                .is_ok_and(|principal| {
                    principal.valid() && principal.role == aac_api::PrincipalRole::Service
                })
            {
                return Some(ServiceReply {
                    status: 401,
                    headers,
                    body: Bytes::from_static(br#"{"error":"Authentication required"}"#),
                });
            }
            let result = match self
                .public_owners()
                .and_then(|native| native.cursor_owners())
            {
                Some(owners) => {
                    self.cursor
                        .answer(self.root.clone(), owners, body.unwrap_or_default())
                        .await
                }
                None => Err(Decline::Unsupported),
            };
            let (status, body) = match result {
                Ok(value) => (200, Bytes::from(serde_json::to_vec(value.as_ref()).ok()?)),
                Err(reason) => {
                    headers.insert("x-aac-decline", HeaderValue::from_static(reason.as_str()));
                    (
                        503,
                        Bytes::from_static(br#"{"error":"TypeScript read fallback required"}"#),
                    )
                }
            };
            Some(ServiceReply {
                status,
                headers,
                body,
            })
        }
    }

    pub(super) async fn analytics(
        &self,
        uri: &str,
        principal: &str,
        req_headers: &[(&str, &str)],
    ) -> Option<ServiceReply> {
        #[cfg(unix)]
        {
            self.request("GET", uri, principal, req_headers, None).await
        }
        #[cfg(not(unix))]
        {
            use axum::http::{HeaderName, HeaderValue, header};
            let _ = principal;
            let accept_gzip = req_headers.iter().any(|(k, v)| {
                k.eq_ignore_ascii_case(crate::compress::ACCEPT_GZIP_HEADER) && *v == "1"
            });
            let if_none_match = req_headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("if-none-match"))
                .map(|(_, v)| *v);
            let no_cache = req_headers.iter().any(|(k, v)| {
                k.eq_ignore_ascii_case("cache-control")
                    && v.split(',')
                        .any(|w| w.trim().eq_ignore_ascii_case("no-cache"))
            });
            let engine = self.local().await?.store.as_ref()?.analytics_engine()?;
            let query = uri.split_once('?').map(|(_, query)| query.to_owned());
            let force_refresh =
                url::form_urlencoded::parse(query.as_deref().unwrap_or_default().as_bytes())
                    .any(|(key, value)| key == "refresh" && value == "true");
            let reload = force_refresh || no_cache;
            let native = self.public_owners();
            let cache = native.as_ref().and_then(|owner| owner.usage_cache());
            let now_check = super::now();
            let inputs = format!(
                "{:?}:{:?}",
                cache
                    .as_ref()
                    .and_then(|c| c.generation(crate::account_usage::Desktop::Mac, false)),
                cache
                    .as_ref()
                    .and_then(|c| c.generation(crate::account_usage::Desktop::Windows, false))
            );
            let (filter, version) = crate::analytics_saved::keys(
                &engine,
                &self.root,
                query.as_deref(),
                &inputs,
                self.analytics_live.refreshing(),
                now_check,
            )
            .ok()?;
            let build_reply = |cached: &crate::compress::CachedBody,
                               raw_fallback: Option<Bytes>|
             -> Option<ServiceReply> {
                let mut headers = HeaderMap::new();
                if let Ok(val) = HeaderValue::from_str(&cached.etag) {
                    headers.insert(header::ETAG, val);
                }
                if cached.raw_len() >= crate::compress::MIN_COMPRESS_BYTES {
                    crate::compress::append_vary(&mut headers, "Accept-Encoding");
                }
                if !reload && crate::compress::not_modified(if_none_match, &cached.etag) {
                    return Some(ServiceReply {
                        status: 304,
                        headers,
                        body: Bytes::new(),
                    });
                }
                headers.insert(
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("application/json; charset=utf-8"),
                );
                let (body, gzip) = if !accept_gzip && let Some(raw) = raw_fallback {
                    (raw, false)
                } else {
                    cached.serve(accept_gzip).ok()?
                };
                if gzip {
                    headers.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
                    if let Ok(val) = HeaderValue::from_str(&cached.raw_len().to_string()) {
                        headers.insert(
                            HeaderName::from_static(crate::compress::RAW_LENGTH_HEADER),
                            val,
                        );
                    }
                }
                Some(ServiceReply {
                    status: 200,
                    headers,
                    body,
                })
            };
            let root = self.root.clone();
            let live = self.analytics_live.clone();
            let limits = self.analytics_reads.clone();
            let cursor = self.cursor();
            let owners = native.and_then(|n| n.cursor_owners());
            let build_engine = engine.clone();
            let (status, cached) = self
                .analytics_cache
                .answer(
                    engine,
                    filter,
                    version,
                    now_check,
                    reload,
                    move || async move {
                        let compose_root = root.clone();
                        let (mut answer, engine, now, query) = limits
                            .blocking(crate::table::Pool::Reads, move || {
                                let now = super::now();
                                let snapshot = cache.and_then(|cache| {
                                    crate::analytics_route::snapshot(&cache, now)
                                });
                                let answer = crate::analytics_route::compose(
                                    build_engine.clone(),
                                    &compose_root,
                                    snapshot.as_ref(),
                                    &live,
                                    query.as_deref(),
                                    now,
                                );
                                Ok((answer, build_engine, now, query))
                            })
                            .await?;
                        if let Some(owners) = owners
                            && let Ok(value) = &mut answer
                            && let Some(activity) = value["activity"].as_object_mut()
                            && let Some(status) = cursor
                                .analytics(root, owners, engine, now, force_refresh)
                                .await
                        {
                            activity.insert("cursorAccount".into(), status);
                        }
                        limits
                            .blocking(crate::table::Pool::Reads, move || {
                                crate::analytics_route::encode(answer, query.as_deref())
                            })
                            .await
                    },
                )
                .await
                .ok()?;
            if status != 200 {
                let mut headers = HeaderMap::new();
                headers.insert(
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("application/json"),
                );
                return Some(ServiceReply {
                    status,
                    headers,
                    body: cached.serve(false).ok()?.0,
                });
            }
            build_reply(&cached, None)
        }
    }

    #[cfg(unix)]
    async fn status_event_link(&self) -> Option<ServiceLink> {
        if self.embed {
            self.link().await
        } else {
            self.published_link()
        }
    }

    /// Forward the Status producer's hints without another producer or a worker subscriber.
    pub(super) async fn status_events(&self, events: DashboardEvents) {
        #[cfg(unix)]
        {
            let mut delay = Duration::from_secs(1);
            loop {
                let started = tokio::time::Instant::now();
                if let Some(link) = self.status_event_link().await {
                    link.follow_events(&events, self.embed).await;
                    self.forget_link(&link);
                }
                if started.elapsed() >= Duration::from_secs(30) {
                    delay = Duration::from_secs(1);
                }
                tokio::time::sleep(delay).await;
                delay = (delay * 2).min(Duration::from_secs(30));
            }
        }
        #[cfg(not(unix))]
        if let Some(owner) = self.local().await {
            let _ = events.read_owner_feed(owner.feeds.stream(), false).await;
        }
    }

    #[cfg(windows)]
    pub(super) async fn start_analytics_jobs(&self) {
        let Some((store, (agents, cache))) = self
            .local()
            .await
            .and_then(|owners| owners.store.clone())
            .zip(self.public_owners().map(|owners| owners.profile_inputs()))
        else {
            return;
        };
        tokio::spawn(crate::analytics_writers::analytics_jobs(
            store,
            move |now| crate::analytics_route::snapshot(cache.as_ref()?, now),
            agents,
            self.root.clone(),
            self.analytics_live.clone(),
            self.local_stop.clone(),
        ));
    }

    /// Stop the service this boot started, if any (a running one belongs to its own supervisor).
    pub(super) async fn stop(&self) {
        #[cfg(unix)]
        let embedded = self.embedded.lock().await.take();
        #[cfg(unix)]
        if let Some(embedded) = embedded {
            let _ = embedded.stop.send(());
            let _ = embedded.task.await;
            remove_descriptor(&embedded.descriptor, &embedded.boot_id);
        }
        #[cfg(not(unix))]
        {
            self.local_stop
                .store(true, std::sync::atomic::Ordering::Release);
            let local = self.local.lock().await.take();
            if let Some(store) = local.and_then(|owners| owners.store.clone())
                && let Ok(Err(error)) =
                    tokio::task::spawn_blocking(move || store.close_engine()).await
            {
                tracing::warn!(target: "aac_http", "store host did not close: {error}");
            }
        }
    }

    /// The private boot combines the store settings and share readers under one owner.
    #[cfg(unix)]
    fn boot_config(&self) -> Option<Json> {
        let reports = std::env::var("AAC_AGENT_REPORTS_DIR").ok();
        let registry = std::env::var("AAC_PM_MAIL_REGISTRY_DIR").ok();
        self.boot_config_from(reports.as_deref(), registry.as_deref())
    }

    /// M7: the store opens from its own configuration. Two optional share-directory overrides
    /// never decide whether a private local root has a store; each reader takes its default.
    #[cfg(unix)]
    fn boot_config_from(&self, reports: Option<&str>, registry: Option<&str>) -> Option<Json> {
        let (reports_root, registry_dir) = share_roots(reports, registry);
        let ccs = self.root.canonicalize().ok()?;
        let store = crate::store_host::StoreBoot::for_public(&ccs);
        let boot_id = random_hex::<12>()?;
        let secret = random_hex::<32>()?;
        let runtime_roots = ["AAC_RUST_RUN_DIR", "XDG_RUNTIME_DIR"]
            .into_iter()
            .filter_map(std::env::var_os)
            .map(PathBuf::from);
        let socket = socket_layout(&ccs, &boot_id, runtime_roots);
        Some(json!({
            "ccsDir": ccs,
            "socketPath": socket,
            "secret": secret,
            "bootId": boot_id,
            "embeddedDashboard": true,
            "store": store,
            "owned": {
                "reportsRoot": reports_root.to_string_lossy(),
                "registryDir": registry_dir.to_string_lossy(),
                "status": true,
                "scoreboard": true,
            },
        }))
    }

    #[cfg(unix)]
    async fn start_embedded(
        &self,
        renewal: bool,
        agents: std::sync::Arc<crate::agent_transport::Agents>,
    ) -> std::io::Result<Embedded> {
        use std::io::{Error, ErrorKind};
        use std::os::unix::fs::{FileTypeExt, MetadataExt};
        let mut config = self.boot_config().ok_or_else(|| {
            Error::other("could not build private dashboard boot settings from the CCS root")
        })?;
        if renewal && let Some(home) = renewal_home() {
            config["renewal"] = json!({"codexHome": home.join(".codex"), "homeDir": home});
        }
        let boot = crate::unix::Boot::from_json(config.to_string().as_bytes())
            .map_err(|error| Error::new(ErrorKind::InvalidData, error))?;
        let socket = boot.socket_path.clone();
        let ccs = boot.ccs_dir.clone();
        let uid = std::fs::metadata(&ccs)
            .map_err(|error| Error::other(format!("could not inspect the CCS root: {error}")))?
            .uid();
        let secret = boot.secret.clone();
        let boot_id = boot.boot_id.clone();
        let socket_dir = socket
            .parent()
            .ok_or_else(|| Error::other("the private dashboard socket has no parent directory"))?;
        prepare_run_dir(&ccs, &socket).map_err(|error| {
            Error::new(
                error.kind(),
                format!("could not prepare the private dashboard socket directories: {error}"),
            )
        })?;
        let descriptor = match aac_files::OwnedStore::claim_dashboard_service(&ccs) {
            Ok(descriptor) => descriptor,
            Err(error) => {
                let _ = std::fs::remove_dir(socket_dir);
                return Err(Error::other(format!(
                    "could not claim the private dashboard owner descriptor: {error}"
                )));
            }
        };
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
        let task = tokio_util::task::AbortOnDropHandle::new(tokio::spawn(async move {
            let result = crate::unix::serve_embedded(
                boot,
                async {
                    let _ = stopped.await;
                },
                ready_tx,
                agents,
            )
            .await;
            if let Err(error) = &result {
                tracing::warn!(%error, "the in-process private service stopped");
            }
            result
        }));
        let local = match tokio::time::timeout(Duration::from_secs(10), ready_rx).await {
            Ok(Ok(local)) => local,
            Ok(Err(_)) => {
                let result = task.await;
                let _ = std::fs::remove_dir(socket_dir);
                return Err(match result {
                    Ok(Err(error)) => error,
                    Ok(Ok(())) => {
                        Error::other("the private dashboard service exited before readiness")
                    }
                    Err(error) => Error::other(format!(
                        "the private dashboard service task stopped: {error}"
                    )),
                });
            }
            Err(_) => {
                task.abort();
                let _ = task.await;
                let _ = std::fs::remove_dir(socket_dir);
                return Err(Error::new(
                    ErrorKind::TimedOut,
                    "the private dashboard service did not become ready within 10 seconds",
                ));
            }
        };
        let socket_ok = std::fs::symlink_metadata(&socket).is_ok_and(|meta| {
            meta.file_type().is_socket() && meta.uid() == uid && meta.mode() & 0o777 == 0o600
        });
        if !socket_ok {
            task.abort();
            let _ = task.await;
            let _ = std::fs::remove_dir(socket_dir);
            return Err(Error::other(
                "the private dashboard service did not publish its owner-only socket",
            ));
        }
        let link = ServiceLink::embedded(socket.clone(), secret.clone(), boot_id.clone(), local);
        if let Err(error) = write_descriptor(&descriptor, &ccs, &socket, &secret, &boot_id) {
            let _ = stop.send(());
            let _ = task.await;
            remove_descriptor(&descriptor, &boot_id);
            return Err(Error::other(format!(
                "could not write the private dashboard owner descriptor: {error}"
            )));
        }
        Ok(Embedded {
            stop,
            task,
            descriptor,
            boot_id,
            link,
        })
    }
}

pub(super) fn renewal_home() -> Option<PathBuf> {
    let variables = if cfg!(windows) {
        &["USERPROFILE", "HOME"][..]
    } else {
        &["HOME"][..]
    };
    variables.iter().find_map(|variable| {
        std::env::var_os(variable)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    })
}

/// The supervisor's socket layout, including a private short path on deeply nested homes.
#[cfg(unix)]
#[allow(unsafe_code)]
fn socket_layout(
    ccs: &Path,
    boot_id: &str,
    runtime_roots: impl IntoIterator<Item = PathBuf>,
) -> PathBuf {
    let boot = format!("aac-http-{boot_id}");
    let fits = |path: &Path| path.as_os_str().as_encoded_bytes().len() <= 100;
    let classic = ccs.join("run").join(&boot).join("http.sock");
    if fits(&classic) {
        return classic;
    }
    let hash = crate::unix::short_name(ccs);
    for root in runtime_roots.into_iter().filter(|path| path.is_absolute()) {
        let path = root
            .join(format!("aac-{hash}"))
            .join(&boot)
            .join("http.sock");
        if fits(&path) && root.is_dir() {
            return path;
        }
    }
    let uid = unsafe { libc::geteuid() };
    Path::new("/tmp")
        .join(format!("aac-{uid}"))
        .join(hash)
        .join(boot)
        .join("http.sock")
}

/// Check every directory controlled by the service and create its boot leaf exclusively.
#[cfg(unix)]
#[allow(unsafe_code)]
fn prepare_run_dir(ccs: &Path, socket: &Path) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    use std::os::unix::fs::DirBuilderExt;
    let euid = unsafe { libc::geteuid() };
    let run = ccs.join("run");
    let leaf = socket
        .parent()
        .ok_or_else(|| Error::new(ErrorKind::InvalidInput, "socket path has no boot directory"))?;
    let parent = leaf
        .parent()
        .ok_or_else(|| Error::new(ErrorKind::InvalidInput, "boot directory has no parent"))?;
    let mut folders = vec![run.as_path()];
    if parent != run {
        if parent
            .file_name()
            .is_some_and(|name| name == crate::unix::short_name(ccs).as_str())
            && let Some(owner) = parent.parent()
        {
            folders.push(owner);
        }
        folders.push(parent);
    }
    for folder in folders {
        match std::fs::DirBuilder::new().mode(0o700).create(folder) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        let meta = std::fs::symlink_metadata(folder)?;
        if meta.file_type().is_symlink() {
            return Err(Error::new(
                ErrorKind::PermissionDenied,
                "private socket directories cannot be symlinks",
            ));
        }
        if !meta.is_dir() {
            return Err(Error::new(
                ErrorKind::NotADirectory,
                "a private socket directory path is not a directory",
            ));
        }
        if !owned_0700(&meta, euid) {
            return Err(Error::new(
                ErrorKind::PermissionDenied,
                "private socket directories must be owned by this user with mode 0700",
            ));
        }
    }
    std::fs::DirBuilder::new().mode(0o700).create(leaf)
}

/// A directory this user owns at exactly `0700`. Other modes are refused, never changed.
#[cfg(unix)]
fn owned_0700(meta: &std::fs::Metadata, euid: u32) -> bool {
    use std::os::unix::fs::MetadataExt;
    meta.is_dir() && meta.uid() == euid && meta.mode() & 0o777 == 0o700
}

/// The readers' roots for a boot that names none: each resolves the worker's default (the
/// shared folders) rather than keeping the store from opening (M7).
fn share_roots(reports: Option<&str>, registry: Option<&str>) -> (PathBuf, PathBuf) {
    (
        aac_status::share::agent_reports_root(reports),
        aac_status::share::pm_mail_registry_dir(registry),
    )
}

/// The supervisor's descriptor (`run/aac-http.json`), written the way the front door reads it:
/// private 0600, replaced atomically, holding the boot's own id and secret.
#[cfg(unix)]
fn write_descriptor(
    descriptor: &aac_files::OwnedStore,
    ccs: &Path,
    socket: &Path,
    secret: &str,
    boot_id: &str,
) -> std::io::Result<()> {
    let body = json!({
        "ccsDir": ccs,
        "socketPath": socket,
        "secret": secret,
        "bootId": boot_id,
    })
    .to_string();
    descriptor
        .write(body.as_bytes())
        .map_err(std::io::Error::other)
}

#[cfg(unix)]
fn remove_descriptor(descriptor: &aac_files::OwnedStore, boot_id: &str) {
    if let Ok(bytes) = descriptor.read()
        && serde_json::from_slice::<Json>(&bytes).is_ok_and(|row| row["bootId"] == boot_id)
    {
        let _ = descriptor.remove();
    }
}

#[cfg(all(test, unix))]
mod tests {
    #![allow(unsafe_code, clippy::unwrap_used)]
    use super::*;

    #[test]
    fn a_missing_runtime_root_keeps_a_long_home_bootable() {
        let scratch = tempfile::tempdir_in("/tmp").unwrap();
        let ccs = scratch.path().join("c".repeat(110));
        let missing = scratch.path().join("missing");
        let boot = "c".repeat(24);
        let socket = socket_layout(&ccs, &boot, [missing.clone(), scratch.path().to_path_buf()]);
        assert_eq!(
            socket,
            scratch
                .path()
                .join(format!("aac-{}", crate::unix::short_name(&ccs)))
                .join(format!("aac-http-{boot}"))
                .join("http.sock")
        );

        let fallback = socket_layout(&ccs, &boot, [missing]);
        assert!(fallback.starts_with("/tmp"));
        assert!(!fallback.starts_with(scratch.path()));
        assert!(fallback.ends_with(format!("aac-http-{boot}/http.sock")));
    }

    #[tokio::test(start_paused = true)]
    async fn status_event_lookup_returns_promptly_when_no_service_publishes() {
        let root = tempfile::tempdir().unwrap();
        let host = OwnerHost::new(root.path().to_path_buf(), false);
        let result = tokio::time::timeout(
            std::time::Duration::from_millis(10),
            host.status_event_link(),
        )
        .await;
        assert!(
            matches!(result, Ok(None)),
            "the event loop must own the retry cadence"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn status_events_back_off_when_no_service_publishes() {
        let root = tempfile::tempdir().unwrap();
        let host = OwnerHost::new(root.path().to_path_buf(), false);
        let events = DashboardEvents(tokio::sync::broadcast::channel(1).0);
        assert!(
            tokio::time::timeout(Duration::from_secs(60), host.status_events(events))
                .await
                .is_err()
        );
        assert_eq!(
            host.descriptor_lookups
                .load(std::sync::atomic::Ordering::Relaxed),
            6
        );
    }
    use serde_json::Value;

    /// The descriptor round-trips through the same checks the link applies.
    #[test]
    fn the_written_descriptor_is_the_one_the_link_reads() {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("ccs");
        let run = root.join("run");
        let boot = run.join(format!("aac-http-{}", "c".repeat(24)));
        for path in [&root, &run, &boot] {
            std::fs::create_dir_all(path).unwrap();
            std::fs::set_permissions(
                path,
                <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o700),
            )
            .unwrap();
        }
        let socket = boot.join("http.sock");
        std::fs::write(&socket, b"").unwrap();
        std::fs::set_permissions(
            &socket,
            <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o600),
        )
        .unwrap();
        let ccs = root.canonicalize().unwrap();
        let lease = aac_files::OwnedStore::claim_dashboard_service(&ccs).unwrap();
        assert!(aac_files::OwnedStore::claim_dashboard_service(&ccs).is_err());
        let descriptor = lease.path();
        let target = ccs.join("untouched");
        std::fs::write(&target, b"original").unwrap();
        std::os::unix::fs::symlink(&target, descriptor.with_extension("json.tmp")).unwrap();
        write_descriptor(&lease, &ccs, &socket, &"b".repeat(64), &"c".repeat(24)).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"original");
        let written: Value = serde_json::from_slice(&std::fs::read(descriptor).unwrap()).unwrap();
        assert_eq!(written["ccsDir"], ccs.to_str().unwrap());
        assert_eq!(written["socketPath"], socket.to_str().unwrap());
        let mode = std::os::unix::fs::PermissionsExt::mode(
            &std::fs::metadata(descriptor).unwrap().permissions(),
        );
        assert_eq!(mode & 0o777, 0o600);
        assert!(ServiceLink::load(&ccs).is_none());
        remove_descriptor(&lease, &"d".repeat(24));
        assert!(descriptor.exists());
        remove_descriptor(&lease, &"c".repeat(24));
        assert!(!descriptor.exists());
        drop(lease);
        assert!(aac_files::OwnedStore::claim_dashboard_service(&ccs).is_ok());
    }

    /// M7: an empty private local root with neither share override opens the store. The share
    /// directories are optional readers' roots; each resolves the worker's default.
    #[tokio::test]
    async fn an_empty_private_root_opens_its_store_without_share_overrides() {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("ccs");
        std::fs::create_dir_all(root.join("run")).unwrap();
        for path in [&root, &root.join("run")] {
            std::fs::set_permissions(
                path,
                <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o700),
            )
            .unwrap();
        }
        let host = OwnerHost::new(root.clone(), false);
        let boot = host
            .boot_config_from(None, None)
            .expect("a boot without share overrides");
        assert_eq!(boot["owned"]["reportsRoot"], "/mnt/Cursor/agent-reports");
        assert_eq!(boot["owned"]["registryDir"], "/mnt/Cursor/Inbox/registry");
        let (reports, registry) = share_roots(None, None);
        assert_eq!(reports, PathBuf::from("/mnt/Cursor/agent-reports"));
        assert_eq!(registry, PathBuf::from("/mnt/Cursor/Inbox/registry"));
        let ccs = root.canonicalize().unwrap();
        let owners = crate::owners::Owners::start(
            crate::owners::Config {
                ccs_dir: ccs.clone(),
                store: Some(crate::store_host::StoreBoot {
                    binding_identity: aac_store::build_identity(),
                    dir: ccs.join("store"),
                    retention_days: 0,
                    cache_bytes: None,
                    activity_retention_days: None,
                    snapshot_directory: None,
                    share_backup_dir: None,
                    share_backup_off: true,
                }),
                owned: Some(crate::owners::OwnedBoot {
                    reports_root: reports,
                    registry_dir: registry,
                    status: true,
                    scoreboard: true,
                }),
                files: None,
                agents: None,
            },
            crate::feed::Feeds::new(),
        )
        .unwrap();
        let store = owners
            .store
            .clone()
            .expect("the local store is constructed");
        tokio::task::spawn_blocking(move || store.open_at_boot())
            .await
            .unwrap();
        let status = owners
            .store
            .as_ref()
            .unwrap()
            .status_value()
            .expect("the opened store answers its status");
        assert!(status.get("openedAt").is_some(), "{status}");
    }

    /// M1: a fresh boot makes its run folder and leaf 0700; a leaf that already exists is
    /// never reused (it belongs to another boot).
    #[test]
    fn a_fresh_boot_makes_its_own_run_folder_and_leaf() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let scratch = tempfile::tempdir().unwrap();
        let ccs = scratch.path().join("ccs");
        std::fs::create_dir(&ccs).unwrap();
        std::fs::set_permissions(&ccs, std::fs::Permissions::from_mode(0o700)).unwrap();
        let socket = ccs
            .join("run")
            .join(format!("aac-http-{}", "c".repeat(24)))
            .join("http.sock");
        prepare_run_dir(&ccs, &socket).unwrap();
        let run = std::fs::symlink_metadata(ccs.join("run")).unwrap();
        let leaf = std::fs::symlink_metadata(socket.parent().unwrap()).unwrap();
        for meta in [&run, &leaf] {
            assert!(meta.is_dir());
            assert_eq!(meta.mode() & 0o777, 0o700);
            assert_eq!(meta.uid(), unsafe { libc::geteuid() });
        }
        assert_eq!(
            prepare_run_dir(&ccs, &socket).unwrap_err().kind(),
            std::io::ErrorKind::AlreadyExists
        );
    }

    /// M1: a `run` symlink is refused before anything is created or changed at its target.
    #[test]
    fn a_run_symlink_is_refused_and_its_target_is_untouched() {
        use std::os::unix::fs::PermissionsExt;
        let scratch = tempfile::tempdir().unwrap();
        let ccs = scratch.path().join("ccs");
        let target = scratch.path().join("target");
        for path in [&ccs, &target] {
            std::fs::create_dir(path).unwrap();
        }
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink(&target, ccs.join("run")).unwrap();
        let socket = ccs
            .join("run")
            .join(format!("aac-http-{}", "c".repeat(24)))
            .join("http.sock");
        assert_eq!(
            prepare_run_dir(&ccs, &socket).unwrap_err().kind(),
            std::io::ErrorKind::PermissionDenied
        );
        let meta = std::fs::symlink_metadata(&target).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o755);
        assert_eq!(std::fs::read_dir(&target).unwrap().count(), 0);
        assert!(
            std::fs::symlink_metadata(ccs.join("run"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }

    /// M1: a `run` regular file is refused and left exactly as it was.
    #[test]
    fn a_run_file_is_refused_and_kept() {
        let scratch = tempfile::tempdir().unwrap();
        let ccs = scratch.path().join("ccs");
        std::fs::create_dir(&ccs).unwrap();
        std::fs::write(ccs.join("run"), b"not a folder").unwrap();
        let socket = ccs
            .join("run")
            .join(format!("aac-http-{}", "c".repeat(24)))
            .join("http.sock");
        assert_eq!(
            prepare_run_dir(&ccs, &socket).unwrap_err().kind(),
            std::io::ErrorKind::NotADirectory
        );
        assert_eq!(std::fs::read(ccs.join("run")).unwrap(), b"not a folder");
    }

    /// M1: an existing run folder this boot did not make 0700 is refused, never chmodded.
    #[test]
    fn an_existing_run_folder_is_never_chmodded() {
        use std::os::unix::fs::PermissionsExt;
        let scratch = tempfile::tempdir().unwrap();
        let ccs = scratch.path().join("ccs");
        std::fs::create_dir(&ccs).unwrap();
        std::fs::create_dir(ccs.join("run")).unwrap();
        std::fs::set_permissions(ccs.join("run"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let socket = ccs
            .join("run")
            .join(format!("aac-http-{}", "c".repeat(24)))
            .join("http.sock");
        assert_eq!(
            prepare_run_dir(&ccs, &socket).unwrap_err().kind(),
            std::io::ErrorKind::PermissionDenied
        );
        let meta = std::fs::symlink_metadata(ccs.join("run")).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o755);
        assert!(!socket.parent().unwrap().exists());
    }

    /// M1: the owner rule is exact: our uid at 0700, nothing else.
    #[test]
    fn only_this_users_own_0700_folder_is_usable() {
        use std::os::unix::fs::PermissionsExt;
        let scratch = tempfile::tempdir().unwrap();
        let folder = scratch.path().join("run");
        std::fs::create_dir(&folder).unwrap();
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap();
        let meta = std::fs::symlink_metadata(&folder).unwrap();
        let euid = unsafe { libc::geteuid() };
        assert!(owned_0700(&meta, euid));
        assert!(!owned_0700(&meta, euid.wrapping_add(1)));
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o750)).unwrap();
        let meta = std::fs::symlink_metadata(&folder).unwrap();
        assert!(!owned_0700(&meta, euid));
    }

    /// M1, through the boot itself: a `run` symlink refuses to serve and its target is
    /// untouched (the pre-fix boot created a leaf there and changed the target to 0700).
    #[tokio::test]
    async fn the_embedded_boot_refuses_a_run_symlink_without_touching_its_target() {
        use std::os::unix::fs::PermissionsExt;
        let scratch = tempfile::tempdir().unwrap();
        let ccs = scratch.path().join("ccs");
        let target = scratch.path().join("target");
        for path in [&ccs, &target] {
            std::fs::create_dir(path).unwrap();
        }
        std::fs::set_permissions(&ccs, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink(&target, ccs.join("run")).unwrap();
        let host = OwnerHost::new(ccs.clone(), true);
        let result = host
            .start_cut(
                None,
                false,
                std::sync::Arc::new(crate::agent_transport::Agents::with_default(
                    ccs.clone(),
                    true,
                )),
            )
            .await;
        let error = result.unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
        assert!(error.to_string().contains("symlink"), "{error}");
        let meta = std::fs::symlink_metadata(&target).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o755);
        assert_eq!(std::fs::read_dir(&target).unwrap().count(), 0);
    }

    #[test]
    fn embedded_boot_invokes_private_service_in_process() {
        use std::os::unix::fs::PermissionsExt;
        const CHILD: &str = "AAC_TEST_EMBEDDED_BOOT_CCS";
        if let Some(ccs) = std::env::var_os(CHILD).map(PathBuf::from) {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(embedded_boot_in_process(ccs));
            return;
        }
        let scratch = crate::private_root::private_root("embedded").unwrap();
        let root = scratch.path();
        let ccs = root.join("ccs");
        for dir in ["ccs", "reports", "registry", "run"] {
            std::fs::create_dir(root.join(dir)).unwrap();
            std::fs::set_permissions(root.join(dir), std::fs::Permissions::from_mode(0o700))
                .unwrap();
        }
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "public_auth::owner_host::tests::embedded_boot_invokes_private_service_in_process",
                "--test-threads=1",
            ])
            .env(CHILD, &ccs)
            .env("CCS_HOME", &ccs)
            .env("AAC_AGENT_REPORTS_DIR", root.join("reports"))
            .env("AAC_PM_MAIL_REGISTRY_DIR", root.join("registry"))
            .env("AAC_RUST_RUN_DIR", root.join("run"))
            .env("XDG_RUNTIME_DIR", root.join("run"))
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&child.stdout);
        assert!(
            child.status.success() && stdout.contains("test result: ok. 1 passed"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&child.stderr)
        );
        assert!(
            root.join("reports").join("v1").is_dir(),
            "the embedded service prepared the temporary reports root"
        );
    }

    async fn embedded_boot_in_process(ccs: PathBuf) {
        let host = OwnerHost::new(ccs.clone(), true);
        host.start_cut(
            None,
            false,
            std::sync::Arc::new(crate::agent_transport::Agents::with_default(ccs, true)),
        )
        .await
        .expect("embedded boot");
        let link = host.published_link().expect("embedded link");
        assert!(
            link.is_in_process(),
            "embedded front door must use the direct in-process LocalService handle"
        );
        assert!(link.healthy().await, "in-process health check must succeed");
        host.stop().await;
    }
}

/// M2: the local owner honours the explicit store switch, as the Unix boot does.
#[cfg(all(test, not(unix)))]
mod windows_tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn the_windows_owner_preserves_store_cache_retention_and_share_backup() {
        const FIXTURE: &str = "AAC_TEST_WINDOWS_STORE_ROOT";
        if let Some(root) = std::env::var_os(FIXTURE).map(PathBuf::from) {
            let host = OwnerHost::new(root.clone(), true);
            let owners = host.local().await.expect("Windows owners");
            let store = owners.store.as_ref().expect("Windows store");
            let boot = store.boot_for_test();
            assert_eq!(boot.cache_bytes, Some(48 * 1024 * 1024));
            assert_eq!(boot.activity_retention_days, Some(400));
            assert_eq!(
                boot.snapshot_directory.as_deref(),
                Some(root.join("snapshot").as_path())
            );
            assert!(!boot.share_backup_off);
            let hour = 3_600_000;
            let sampled = (aac_store::engine::now_ms() as i64 / hour - 48) * hour;
            let at = aac_num::ecma::to_iso_string(sampled).expect("sample timestamp");
            let event = serde_json::json!({
                "now": sampled,
                "accounts": [{
                    "id": "codex:fixture", "provider": "codex", "email": null,
                    "status": "ok", "platform": "windows", "source": "Fixture",
                    "isActive": true, "sampledAt": at, "windows": [{
                        "key": "five_hour", "label": "Five hours", "usedPercent": 27,
                        "windowMinutes": 300
                    }]
                }]
            });
            store
                .call("recordDashboard".into(), event.to_string())
                .await
                .expect("seed Store reading");
            let backup = root.join("share/ai-account-center/store-backups");
            tokio::time::advance(std::time::Duration::from_secs(181)).await;
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
            loop {
                let answer = store
                    .call("hostJobs".into(), "{}".into())
                    .await
                    .expect("job state");
                let state: serde_json::Value = serde_json::from_str(&answer).expect("job JSON");
                if state["jobs"]["passes"]
                    .as_u64()
                    .is_some_and(|passes| passes > 0)
                {
                    assert!(state["jobs"]["lastError"].is_null(), "{state}");
                    break;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "the owner never ran Store jobs"
                );
                tokio::task::spawn_blocking(|| {
                    std::thread::sleep(std::time::Duration::from_millis(20))
                })
                .await
                .expect("wait for job");
            }
            let query = serde_json::json!({"windowKey": "five_hour", "resolution": "hour",
                "fromMs": sampled, "toMs": sampled + hour - 1});
            let answer = store
                .call("seriesPoints".into(), query.to_string())
                .await
                .expect("hourly rollup");
            let rollup: serde_json::Value = serde_json::from_str(&answer).expect("rollup JSON");
            assert!(
                rollup["series"][0]["points"]
                    .as_array()
                    .is_some_and(|points| !points.is_empty()),
                "{rollup}"
            );
            assert!(
                backup.read_dir().unwrap().next().is_some(),
                "a backup reached the fixture share"
            );
            host.stop().await;
            return;
        }
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path();
        std::fs::create_dir_all(root.join("share/ai-account-center")).unwrap();
        std::fs::create_dir(root.join("snapshot")).unwrap();
        std::fs::write(
            root.join("agent-usage-snapshot.json"),
            serde_json::json!({"version": 1, "directory": root.join("snapshot")}).to_string(),
        )
        .unwrap();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "public_auth::owner_host::windows_tests::the_windows_owner_preserves_store_cache_retention_and_share_backup", "--nocapture"])
            .env(FIXTURE, root)
            .env("CCS_HOME", root)
            .env("AAC_AGENT_REPORTS_DIR", root.join("reports"))
            .env("AAC_PM_MAIL_REGISTRY_DIR", root.join("registry"))
            .env("AAC_T3_STATE_DB", root.join("pins.sqlite"))
            .env("AAC_STATUS_DOORBELL", "off")
            .env("AAC_STORE_CACHE_MB", "48")
            .env("AAC_ANALYTICS_RETENTION_DAYS", "400")
            .env_remove("AAC_STORE")
            .env_remove("AAC_RUST_STORE")
            .env_remove("AAC_STORE_SHARE_BACKUP_DIR")
            .output().unwrap();
        assert!(
            child.status.success() && String::from_utf8_lossy(&child.stdout).contains("1 passed"),
            "{}\n{}",
            String::from_utf8_lossy(&child.stdout),
            String::from_utf8_lossy(&child.stderr)
        );
    }

    fn cursor_fixture(root: &Path, collection: bool) -> std::sync::Arc<OwnerHost> {
        let host = OwnerHost::new(root.to_path_buf(), true);
        let mut groups = native_owners::Groups::default();
        groups.collection = collection;
        host.start_public(
            groups,
            HubCache::for_collection(collection),
            DashboardEvents(tokio::sync::broadcast::channel(8).0),
            std::sync::Arc::new(crate::agent_transport::Agents::with_default(
                root.to_path_buf(),
                true,
            )),
        )
        .unwrap();
        host
    }

    #[tokio::test]
    async fn windows_cursor_private_route_respects_collection_ownership_and_shape() {
        let scratch = tempfile::tempdir().unwrap();
        for (collection, decline) in [(true, "shape"), (false, "unsupported")] {
            let root = scratch.path().join(decline);
            std::fs::create_dir(&root).unwrap();
            let host = cursor_fixture(&root, collection);
            let reply = host
                .request(
                    "PUT",
                    "/internal/collection-cursor",
                    r#"{"kind":"session","id":"front-door","role":"service"}"#,
                    &[("content-type", "application/json")],
                    Some(br#"{"command":"key-put"}"#),
                )
                .await
                .expect("Windows private Cursor route");
            assert_eq!(reply.status, 503);
            assert_eq!(reply.headers["x-aac-decline"], decline);
            let denied = host
                .request(
                    "PUT",
                    "/internal/collection-cursor",
                    r#"{"kind":"session","id":"fixture-admin","role":"admin"}"#,
                    &[],
                    Some(br#"{"command":"quota"}"#),
                )
                .await
                .expect("Windows private Cursor route");
            assert_eq!(denied.status, 401);
            host.stop().await;
        }
    }

    #[tokio::test]
    async fn windows_cursor_observation_reaches_the_private_read_and_analytics() {
        use serde_json::{Value, json};

        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path();
        let host = cursor_fixture(root, true);
        let local = host.local().await.unwrap();
        let now = super::super::now();
        let at = aac_num::ecma::to_iso_string(now).unwrap();
        let observation = json!({"state":"read","checkedAt":at,"readAt":at,"rows":[],
            "unmeasured":2,"unrecognizedModels":1});
        let store = local.store.as_ref().unwrap();
        let engine = store.analytics_engine().unwrap();
        aac_store::analytics_cache::put(
            &engine,
            "live/cursor-account-v1.json",
            observation.to_string().as_bytes(),
        )
        .unwrap();
        let input = json!({"sinceMs":0,"untilMs":now,"force":false}).to_string();
        let reply = host
            .request(
                "PUT",
                "/internal/collection-cursor",
                r#"{"kind":"session","id":"front-door","role":"service"}"#,
                &[("content-type", "application/json")],
                Some(input.as_bytes()),
            )
            .await
            .expect("Windows private Cursor read");
        assert_eq!(reply.status, 200);
        let read: Value = serde_json::from_slice(&reply.body).unwrap();
        assert_eq!(read["checkedAt"], at);
        assert_eq!(read["unmeasured"], 2);
        let reply = host
            .analytics("/api/accounts/analytics?tz=UTC", "fixture", &[])
            .await
            .expect("Windows Analytics answer");
        assert_eq!(reply.status, 200);
        let analytics: Value = serde_json::from_slice(&reply.body).unwrap();
        assert_eq!(analytics["activity"]["cursorAccount"]["state"], "read");
        assert_eq!(analytics["activity"]["cursorAccount"]["unmeasured"], 2);
        assert_eq!(
            analytics["activity"]["cursorAccount"]["unrecognizedModels"],
            1
        );
        host.stop().await;
    }

    #[tokio::test]
    async fn the_local_owner_opens_no_store_with_the_switch_off() {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("ccs");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("config.yaml"), "rustService:\n  store: 'off'\n").unwrap();
        let host = OwnerHost::new(root.clone(), true);
        let owners = host
            .local()
            .await
            .expect("the owners still start with the store off");
        assert!(
            owners.store.is_none(),
            "the store is not opened with the switch off"
        );
        assert!(
            !root.join("store").exists(),
            "the switch off creates no store folder"
        );
        host.stop().await;
        assert!(host.local().await.is_none());
    }
}
