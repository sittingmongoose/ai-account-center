use crate::agent_transport::{Agents, Call, FRONT_DOOR_MARGIN_MS, fallback, line, response};
use crate::signins::tool_inventory;
use aac_core::{Cause, Failure, UtcMs};
use aac_protocol::{Event, MAX_FRAME_BYTES, Request};
use aac_transport::{CallOptions, CancellationToken};
use aac_views::{
    decline::Decline,
    logins::tool_inventory::{Read, ToolProvider},
};
use axum::{body::Body, response::Response};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::{Semaphore, watch},
    time::Instant,
};

/// One request the dashboard sends to an agent, with its own limits. A request can only be sent by
/// naming one of these, so none can be sent that the collection does not know.
pub(crate) struct Verb {
    pub(crate) name: &'static str,
    deadline_ms: u64,
    cap: usize,
    asked_by: AskedBy,
}

/// Who may send a request.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AskedBy {
    /// Any part of the dashboard, also through the collection's own front door.
    Anyone,
    /// Only the dashboard's own code: this request spends something, and a ledger stands before it.
    OwnCode,
}

const fn verb(name: &'static str, deadline_ms: u64) -> Verb {
    Verb {
        name,
        deadline_ms,
        cap: MAX_FRAME_BYTES,
        asked_by: AskedBy::Anyone,
    }
}

pub(crate) static QUOTA_READ: Verb = verb("quota-read", 15_000);
pub(crate) static AGY_USAGE: Verb = verb("agy-usage", 45_000);
pub(crate) static AGY_BANKED: Verb = verb(aac_agent::agy_banked::VERB, 34_000);
pub(crate) static AGY_CLAIM: Verb = Verb {
    asked_by: AskedBy::OwnCode,
    ..verb(aac_agent::agy_reset::VERB, 22_000)
};
pub(crate) static SIGNIN_EXPIRY: Verb = verb("signin-expiry", 15_000);
pub(crate) static INVENTORY: Verb = verb("failover-inventory", 15_000);
pub(crate) static COLLECT: Verb = Verb {
    name: "failover-collect",
    deadline_ms: 35_000,
    cap: MAX_FRAME_BYTES * 2,
    asked_by: AskedBy::Anyone,
};
pub(crate) static CODEX_RENEW: Verb = verb(
    "codex-renew",
    crate::account_usage::producer::codex_renewal::DEADLINE_MS,
);

static VERBS: [&Verb; 8] = [
    &QUOTA_READ,
    &AGY_USAGE,
    &AGY_BANKED,
    &AGY_CLAIM,
    &SIGNIN_EXPIRY,
    &INVENTORY,
    &COLLECT,
    &CODEX_RENEW,
];

fn spec(name: &str) -> Option<&'static Verb> {
    VERBS.iter().find(|verb| verb.name == name).copied()
}

impl Verb {
    fn agent_name(&self) -> &'static str {
        if self.name.starts_with("failover-") {
            INVENTORY.name
        } else {
            self.name
        }
    }
}

/// The agent turned the request down before it did anything.
const REFUSED: &str = "refused";

/// Whether a request that brought no value surely never did anything: it did not leave the
/// dashboard, or the agent turned it down. Every other word may hide work that was done.
pub(crate) fn never_ran(reason: &str) -> bool {
    matches!(reason, "shape" | "busy" | "unavailable" | "unsupported") || reason == REFUSED
}

const MAX_PENDING: usize = 16;
type Key = [u8; 32];
enum Collected {
    Value(Value),
    Failure(Failure),
}
type Reply = Result<Arc<Collected>, &'static str>;
type Pending = watch::Sender<Option<Reply>>;

#[cfg(test)]
#[derive(Clone)]
pub(crate) struct Dispatch {
    pub(crate) platform: String,
    pub(crate) ssh_host: Option<String>,
    pub(crate) verb: String,
    pub(crate) args: Value,
}

pub(crate) struct Collection {
    alone: AtomicU64,
    pending: Mutex<HashMap<Key, Pending>>,
    timers: Semaphore,
    stop: CancellationToken,
    #[cfg(test)]
    dispatched: Mutex<Vec<Dispatch>>,
}

impl Default for Collection {
    fn default() -> Self {
        Self {
            alone: AtomicU64::new(0),
            pending: Mutex::default(),
            timers: Semaphore::new(4),
            stop: CancellationToken::new(),
            #[cfg(test)]
            dispatched: Mutex::default(),
        }
    }
}

fn call_bytes(
    platform: &str,
    ssh_host: Option<&str>,
    args: &Value,
    deadline_ms: u64,
    max_bytes: usize,
) -> Result<Vec<u8>, &'static str> {
    serde_json::to_vec(&json!({
        "computer":{"platform":platform,"sshHost":ssh_host},
        "args":args,"deadlineMs":deadline_ms,"timeoutMs":deadline_ms+1000,
        "maxBytes":max_bytes,"callId":"native-account-usage",
    }))
    .map_err(|_| "shape")
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Tick {
    interval_ms: u64,
}

impl Collection {
    pub(crate) async fn next_tick(&self, bytes: &[u8]) -> Result<(), Decline> {
        let tick = crate::json_object::from_slice::<Tick>(bytes, &["intervalMs"])
            .map_err(|_| Decline::Shape)?;
        if !(30_000..=3_600_000).contains(&tick.interval_ms) {
            return Err(Decline::Shape);
        }
        let _permit = self.timers.try_acquire().map_err(|_| Decline::Busy)?;
        tokio::select! {
            () = self.stop.cancelled() => Err(Decline::Unsupported),
            () = tokio::time::sleep(Duration::from_millis(tick.interval_ms)) => Ok(()),
        }
    }

    pub(crate) fn stop(&self) {
        self.stop.cancel();
    }

    #[cfg(test)]
    pub(crate) fn dispatched(&self) -> Vec<Dispatch> {
        self.dispatched
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
    }

    /// One request's answer. The same request already on its way answers for both.
    pub(crate) async fn read_value(
        self: &Arc<Self>,
        agents: Arc<Agents>,
        platform: &str,
        ssh_host: Option<&str>,
        verb: &'static Verb,
        args: &Value,
    ) -> Result<Value, &'static str> {
        self.value_of(agents, (platform, ssh_host), verb, args, None)
            .await
    }

    /// The answer to a request that began now: it never joins one already on its way.
    pub(crate) async fn read_value_alone(
        self: &Arc<Self>,
        agents: Arc<Agents>,
        platform: &str,
        ssh_host: Option<&str>,
        verb: &'static Verb,
        args: &Value,
    ) -> Result<Value, &'static str> {
        let own = self.alone.fetch_add(1, Ordering::Relaxed);
        self.value_of(agents, (platform, ssh_host), verb, args, Some(own))
            .await
    }

    async fn value_of(
        self: &Arc<Self>,
        agents: Arc<Agents>,
        (platform, ssh_host): (&str, Option<&str>),
        verb: &'static Verb,
        args: &Value,
        alone: Option<u64>,
    ) -> Result<Value, &'static str> {
        #[cfg(test)]
        self.dispatched
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push(Dispatch {
                platform: platform.to_owned(),
                ssh_host: ssh_host.map(str::to_owned),
                verb: verb.name.to_owned(),
                args: args.clone(),
            });
        let bytes = call_bytes(platform, ssh_host, args, verb.deadline_ms, verb.cap)?;
        let call = Call::parse(&bytes).ok_or("shape")?;
        let request = call.collection_request(verb).ok_or("shape")?;
        let result = self
            .collect(agents, &call, verb, request, Instant::now(), alone)
            .await?;
        match result.as_ref() {
            Collected::Value(value) => Ok(value.clone()),
            Collected::Failure(failure) if failure.cause == Cause::Refused => Err(REFUSED),
            Collected::Failure(_) => Err("reply"),
        }
    }

    pub(crate) async fn read(
        self: &Arc<Self>,
        agents: Arc<Agents>,
        verb: &str,
        bytes: &[u8],
    ) -> Response {
        let started = Instant::now();
        let Some(call) = Call::parse(bytes) else {
            return response(Body::from(fallback("", "shape")));
        };
        let asked = spec(verb)
            .filter(|verb| verb.asked_by == AskedBy::Anyone)
            .and_then(|verb| Some((verb, call.collection_request(verb)?)));
        let reply = match asked {
            Some((verb, request)) => {
                self.collect(agents, &call, verb, request, started, None)
                    .await
            }
            None => Err("shape"),
        };
        let bytes = match reply {
            Ok(outcome) => match outcome.as_ref() {
                Collected::Value(value) => line(&json!({
                    "type": "result", "protocol": 1, "id": call.call_id, "value": value
                })),
                Collected::Failure(failure) => line(&json!({
                    "type": "failure", "protocol": 1, "id": call.call_id, "failure": failure
                })),
            },
            Err(reason) => fallback(&call.call_id, reason),
        };
        if bytes.len() <= call.max_bytes {
            response(Body::from(bytes))
        } else {
            response(Body::from(fallback(&call.call_id, "reply")))
        }
    }

    async fn collect(
        self: &Arc<Self>,
        agents: Arc<Agents>,
        call: &Call,
        verb: &'static Verb,
        request: Request,
        started: Instant,
        alone: Option<u64>,
    ) -> Reply {
        let key: Key = Sha256::digest(
            serde_json::to_vec(&(
                &request.verb,
                &call.computer,
                call.args.get(),
                call.deadline_ms,
                call.timeout_ms,
                call.max_bytes,
                alone,
            ))
            .map_err(|_| "shape")?,
        )
        .into();
        let deadline = started + Duration::from_millis(call.timeout_ms - FRONT_DOOR_MARGIN_MS);
        let mut receiver = {
            let mut pending = self.pending.lock().map_err(|_| "internal")?;
            if let Some(entry) = pending.get(&key) {
                entry.subscribe()
            } else {
                if pending.len() >= MAX_PENDING {
                    return Err("busy");
                }
                let (sender, receiver) = watch::channel(None);
                pending.insert(key, sender.clone());
                let collection = self.clone();
                let computer = call.computer.clone();
                let cap = call.max_bytes;
                let route = verb.agent_name();
                let wire = call.wire(route);
                let inventory = inventory_provider(&request, &computer, agents.root());
                tokio::spawn(async move {
                    let started_at = stamp();
                    let inventory = if let Some(provider) = inventory {
                        agents
                            .login_inventory_host(&computer, deadline)
                            .await
                            .map(|host| (host, provider))
                    } else {
                        None
                    };
                    let mut request = request;
                    request.verb = route.into();
                    let result = read_agent(&agents, computer, request, wire, deadline, cap).await;
                    if let Some((host, provider)) = inventory {
                        let read_at = stamp();
                        let read = match result.as_deref() {
                            Ok(Collected::Value(value)) => {
                                tool_inventory::project(value, provider, read_at).map(|rows| Read {
                                    started_at,
                                    read_at,
                                    rows,
                                })
                            }
                            _ => None,
                        };
                        let root = agents.root().to_owned();
                        tokio::task::spawn_blocking(move || {
                            tool_inventory::record(&root, &host, provider, started_at, read);
                        });
                    }
                    let mut pending = collection.pending.lock().unwrap_or_else(|e| e.into_inner());
                    sender.send_replace(Some(result));
                    pending.remove(&key);
                });
                receiver
            }
        };
        tokio::time::timeout_at(deadline + Duration::from_millis(100), async {
            receiver
                .wait_for(Option::is_some)
                .await
                .map_err(|_| "transport")?
                .clone()
                .ok_or("transport")?
        })
        .await
        .unwrap_or(Err("transport"))
    }
}

fn inventory_provider(
    request: &Request,
    computer: &crate::agent_transport::Selector,
    root: &Path,
) -> Option<ToolProvider> {
    if request.verb != "failover-inventory" || !request.args["homeDir"].is_null() {
        return None;
    }
    if !request.args["ccsDir"].is_null()
        && (!computer.is_local() || request.args["ccsDir"].as_str().map(Path::new) != Some(root))
    {
        return None;
    }
    ToolProvider::find(request.args["provider"].as_str()?)
}

fn stamp() -> i64 {
    UtcMs::now().map_or(0, |now| now.get() as i64)
}

impl Call {
    fn collection_request(&self, spec: &Verb) -> Option<Request> {
        let verb = spec.name;
        if !self.within_limits(verb)
            || self.deadline_ms > spec.deadline_ms
            || self.timeout_ms <= FRONT_DOOR_MARGIN_MS
            || self.max_bytes < 256
            || self.max_bytes > spec.cap
        {
            return None;
        }
        let request = serde_json::from_str::<Request>(&self.wire(verb)).ok()?;
        request.validate().ok()?;
        if (verb == "failover-inventory" && request.args["action"] != "inventory")
            || (verb == "failover-collect" && request.args["action"] != "collect")
        {
            return None;
        }
        Some(request)
    }
}

async fn read_agent(
    agents: &Agents,
    computer: crate::agent_transport::Selector,
    request: Request,
    wire: String,
    deadline: Instant,
    cap: usize,
) -> Reply {
    let _permit = agents.permit().ok_or("busy")?;
    let _local_permit = agents
        .local_agent_permit(&computer, deadline)
        .await
        .map_err(|_| "busy")?;
    let client = agents
        .client(&computer, deadline)
        .await
        .ok_or("unavailable")?;
    let mut options = CallOptions::new(Duration::ZERO, cap);
    options.deadline = deadline;
    let (input, controls) = tokio::sync::mpsc::channel(1);
    let (progress, mut events) = tokio::sync::mpsc::channel(4);
    let result =
        client.call_controlled_encoded(&request, wire.as_bytes(), &options, controls, progress);
    tokio::pin!(result);
    let events = loop {
        tokio::select! {
            result = &mut result => break result.map_err(|_| "transport")?,
            Some(_) = events.recv() => {}
        }
    };
    drop(input);
    match events.into_iter().last() {
        Some(Event::Result { value, .. }) if value == json!({"fallback": "python"}) => {
            Err("unsupported")
        }
        Some(Event::Result { value, .. }) => Ok(Arc::new(Collected::Value(value))),
        Some(Event::Failure { failure, .. }) => Ok(Arc::new(Collected::Failure(failure))),
        _ => Err("reply"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn refusal(verb: &'static Verb) -> Option<&'static str> {
        let dir = aac_test_support::tempfile::tempdir().expect("root");
        let agents = Arc::new(Agents::new(dir.path().to_path_buf()).with_fixture_registry());
        Arc::new(Collection::default())
            .read_value(agents, "ubuntu", None, verb, &json!({}))
            .await
            .err()
    }

    #[tokio::test]
    async fn r1agb_1a_the_list_request_is_let_through_to_the_agent() {
        assert_ne!(refusal(&AGY_BANKED).await, Some("shape"));
    }

    #[tokio::test]
    async fn a_claim_is_let_through_to_the_agent_with_less_time_than_the_page_gives_its_send() {
        assert_ne!(refusal(&AGY_CLAIM).await, Some("shape"));
        assert!(AGY_CLAIM.deadline_ms < 24_000);
        assert!(AGY_BANKED.deadline_ms < 36_000);
    }

    #[tokio::test]
    async fn the_front_door_takes_a_list_request_and_never_a_claim() {
        let answered = async |verb: &Verb| {
            let dir = aac_test_support::tempfile::tempdir().expect("root");
            let agents = Arc::new(Agents::new(dir.path().to_path_buf()).with_fixture_registry());
            let bytes = call_bytes("ubuntu", None, &json!({}), 15_000, 4_096).expect("call");
            let reply = Arc::new(Collection::default())
                .read(agents, verb.name, &bytes)
                .await;
            let bytes = axum::body::to_bytes(reply.into_body(), 4_096)
                .await
                .expect("reply");
            String::from_utf8_lossy(&bytes).contains("\"shape\"")
        };
        assert!(answered(&AGY_CLAIM).await);
        assert!(!answered(&AGY_BANKED).await);
    }

    #[tokio::test]
    async fn a_request_of_its_own_never_joins_one_already_on_its_way() {
        let dir = aac_test_support::tempfile::tempdir().expect("root");
        let agents = Arc::new(Agents::new(dir.path().to_path_buf()).with_fixture_registry());
        let collection = Arc::new(Collection::default());
        let args = json!({});
        let shared = || collection.read_value(agents.clone(), "ubuntu", None, &AGY_BANKED, &args);
        let alone =
            || collection.read_value_alone(agents.clone(), "ubuntu", None, &AGY_BANKED, &args);
        let on_their_way = async {
            tokio::task::yield_now().await;
            collection.pending.lock().expect("pending").len()
        };
        let (_, _, _, _, waiting) =
            tokio::join!(shared(), shared(), alone(), alone(), on_their_way);
        assert_eq!(waiting, 3);
    }

    #[tokio::test]
    async fn r1agb_1b_the_usage_request_is_let_through_to_the_agent() {
        assert_ne!(refusal(&AGY_USAGE).await, Some("shape"));
    }
    #[test]
    fn every_failover_action_uses_the_native_agent_verb() {
        assert_eq!(
            spec("failover-inventory").map(Verb::agent_name),
            Some("failover-inventory")
        );
        assert_eq!(
            spec("failover-collect").map(Verb::agent_name),
            Some("failover-inventory")
        );
        assert_eq!(spec("quota-read").map(Verb::agent_name), Some("quota-read"));
        assert_eq!(
            spec("signin-expiry").map(Verb::agent_name),
            Some("signin-expiry")
        );
        assert_eq!(spec("unknown").map(Verb::agent_name), None);
    }

    #[test]
    fn the_renewal_is_allowed_with_its_own_limit_and_every_asked_verb_makes_a_request() {
        let renewal = spec("codex-renew").expect("the renewal is a collection verb");
        assert_eq!(renewal.deadline_ms, 75_000);
        assert_eq!(
            spec("codex-renew").map(Verb::agent_name),
            Some("codex-renew")
        );
        for (verb, args) in [
            (
                "failover-inventory",
                json!({"version":1,"action":"inventory","provider":"codex"}),
            ),
            (
                "failover-collect",
                json!({"version":1,"action":"collect","provider":"codex",
                      "candidate":{"locator":"1".repeat(64)}}),
            ),
            (
                "codex-renew",
                json!({"pinIdentity":"a".repeat(64),"pinEmail":"fixture@example.test"}),
            ),
        ] {
            let allowed = spec(verb).expect(verb);
            let bytes = call_bytes("ubuntu", None, &args, allowed.deadline_ms, allowed.cap)
                .expect("the call the producer sends");
            let call = Call::parse(&bytes).expect(verb);
            let request = call
                .collection_request(allowed)
                .unwrap_or_else(|| panic!("{verb} is refused by the collection gate"));
            assert_eq!(request.verb, verb);
        }
        assert!(spec("codex-renew-but-not-yet").is_none());
        let list = spec(aac_agent::agy_banked::VERB).expect("the banked list is a collection verb");
        let claim =
            spec(aac_agent::agy_reset::VERB).expect("the banked claim is a collection verb");
        assert!(list.deadline_ms >= 30_000 && claim.deadline_ms >= 20_000);
    }

    #[tokio::test(start_paused = true)]
    async fn schedules_the_exact_configured_interval_and_releases_waiters_on_stop() {
        let collection = Arc::new(Collection::default());
        let schedule = || {
            let collection = collection.clone();
            tokio::spawn(async move { collection.next_tick(br#"{"intervalMs":45000}"#).await })
        };
        let tick = schedule();
        tokio::task::yield_now().await;
        tokio::time::advance(Duration::from_millis(44_999)).await;
        assert!(!tick.is_finished());
        tokio::time::advance(Duration::from_millis(1)).await;
        assert_eq!(tick.await.expect("timer"), Ok(()));
        let tick = schedule();
        collection.stop();
        assert_eq!(tick.await.expect("timer"), Err(Decline::Unsupported));
        assert_eq!(
            collection.next_tick(br#"{"intervalMs":29999}"#).await,
            Err(Decline::Shape)
        );
    }
}
