//! Read the installed account sources and publish a complete Accounts generation.
mod antigravity;
mod claude;
mod codex_instances;
mod codex_local;
mod failover;
mod history;
mod holds;
mod observations;
pub(super) mod reading;
pub mod recheck;
mod selection;
mod signin_state;
mod web_sessions;

use super::coordinator::FailoverCoordinator;
use super::{AccountUsageCache, Desktop, dashboard, rows, sampler, sources};
use crate::{agent_transport::Agents, collection::Collection};
use aac_core::UtcMs;
use aac_files::{
    login_rollback::CodexPin,
    read::{Ancestors, Read, ReadPolicy},
    registry::Owners,
};
use aac_transport::CancellationToken;
use aac_views::decline::Decline;
use observations::{Asked, Ending, Login};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Weak},
    time::Duration,
};
use tokio::sync::{Mutex, OnceCell, watch};

/// Inputs from the adjacent Rust owners. This contains no normalized dashboard
/// or provider rows collected by TypeScript.
#[derive(Clone, Default)]
pub struct CompanionInputs {
    /// Active sign-in jobs and available lifecycle routes.
    pub lifecycle: dashboard::Lifecycle,
    /// The native Antigravity bridge's public account rows.
    pub antigravity: Option<Vec<Value>>,
    /// Native sign-in health aggregation.
    pub signins: Option<Value>,
    /// Public listener information.
    pub server: Option<Value>,
}

/// Whom one collection pass may ask for new readings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asking {
    /// Everyone whose reading is due.
    Due,
    /// Everyone, because a person asked for a refresh.
    Forced,
    /// Nobody: show only what is already saved.
    Nobody,
}

/// The standalone collection, using the same L5 computer pool as the private service.
#[derive(Clone)]
pub struct Producer {
    root: PathBuf,
    home: Option<PathBuf>,
    agents: Arc<Agents>,
    collection: Arc<Collection>,
    owners: Owners,
    cursor: Arc<super::cursor::Reader>,
    visibility: Arc<Mutex<Value>>,
    active_identities: Arc<Mutex<HashMap<String, Weak<Mutex<()>>>>>,
    recheck_forced: Arc<std::sync::Mutex<HashMap<String, i64>>>,
    renewal_status: Arc<std::sync::Mutex<Option<RenewalSnapshot>>>,
    failover: Arc<FailoverCoordinator>,
    sign_in_state: signin_state::SignInCache,
    web_sessions: Arc<web_sessions::WebSessionState>,
    api_credits: super::api_credits::Loader,
    observations: Arc<observations::Observations>,
    holds: Arc<holds::Holds>,
    saved_only: Option<selection::KeyProof>,
    #[cfg(test)]
    mac_session_fixture: Option<signin_state::SessionFixture>,
    #[cfg(test)]
    dashboard_computer_fixture: Option<Option<&'static str>>,
    #[cfg(test)]
    ask_fixture: Option<AskFixture>,
}

#[cfg(test)]
pub(crate) type AskFixture =
    Arc<dyn Fn(&str, Option<&str>, &str, &Value) -> Result<Value, &'static str> + Send + Sync>;

type RenewalSnapshot = (
    i64,
    HashMap<String, aac_renewal::renewal::CodexProfileRenewalProfileStatus>,
);

struct FallbackComputer {
    id: String,
    label: String,
    inventory: OnceCell<(Asked, Option<Value>)>,
}

struct CodexFound<'a> {
    asked: Asked,
    computer: Option<&'a FallbackComputer>,
    login: &'a Value,
    sample: Option<Value>,
    failure: Option<String>,
    grade: reading::Grade,
    login_refused: bool,
}

impl<'a> CodexFound<'a> {
    fn new(
        asked: Asked,
        computer: Option<&'a FallbackComputer>,
        login: &'a Value,
        (mut sample, failure): (Option<Value>, Option<String>),
    ) -> Self {
        use reading::Grade;
        let grade = reading::grade(sample.as_ref(), failure.as_deref());
        let login_refused = reading::login_refused(sample.as_ref(), failure.as_deref());
        let claims_usage = sample
            .as_ref()
            .is_some_and(|reading| matches!(reading["status"].as_str(), Some("ok" | "cached")));
        match grade {
            Grade::Fresh => {}
            Grade::Stale => {
                if let Some(reading) = sample.as_mut() {
                    reading["status"] = json!("cached");
                }
            }
            _ if claims_usage => sample = None,
            _ => {}
        }
        Self {
            asked,
            computer,
            login,
            sample,
            failure,
            grade,
            login_refused,
        }
    }

    fn better(self, other: Self) -> Self {
        if other.grade > self.grade {
            other
        } else {
            self
        }
    }

    fn limited(&self) -> bool {
        self.failure.as_deref() == Some("rate_limited")
    }

    fn merged(
        primary: Result<Self, codex_instances::Unavailable>,
        searched: Result<Self, codex_instances::Unavailable>,
    ) -> Result<Self, codex_instances::Unavailable> {
        use codex_instances::Unavailable;
        use reading::Grade;
        match (primary, searched) {
            (primary, Ok(searched)) if searched.grade >= Grade::Stale => Ok(match primary {
                Ok(primary) => primary.better(searched),
                Err(_) => searched,
            }),
            (Ok(primary), _) => Ok(primary),
            (Err(Unavailable::NoLogin), searched) => searched,
            (Err(why), Ok(_)) => Err(why),
            (Err(Unavailable::NotListed), Err(why)) => Err(why.after_unlisted_primary()),
            (Err(_), Err(why)) => Err(why),
        }
    }
}

impl Producer {
    /// Open the production readers for the given canonical service root and file owners.
    pub fn new(root: PathBuf, owners: Owners) -> Self {
        let agents = Arc::new(Agents::with_default(root.clone(), true));
        Self::shared(root, owners, agents, Arc::default(), Arc::default())
    }

    pub(crate) fn shared(
        root: PathBuf,
        owners: Owners,
        agents: Arc<Agents>,
        collection: Arc<Collection>,
        cursor: Arc<super::cursor::Reader>,
    ) -> Self {
        let failover = failover::coordinator(agents.clone(), collection.clone(), owners.clone());
        let api_credits = super::api_credits::Loader::new(root.clone());
        Self {
            root,
            home: std::env::var_os("HOME").map(PathBuf::from),
            agents,
            collection,
            owners,
            cursor,
            visibility: Arc::new(Mutex::new(dashboard::empty_visibility())),
            active_identities: Arc::default(),
            recheck_forced: Arc::default(),
            renewal_status: Arc::default(),
            failover,
            sign_in_state: Arc::default(),
            web_sessions: Arc::default(),
            api_credits,
            observations: Arc::default(),
            holds: Arc::default(),
            saved_only: None,
            #[cfg(test)]
            mac_session_fixture: None,
            #[cfg(test)]
            dashboard_computer_fixture: None,
            #[cfg(test)]
            ask_fixture: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_failover(
        mut self,
        failover: Arc<crate::account_usage::coordinator::FailoverCoordinator>,
    ) -> Self {
        self.failover = failover;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_home(mut self, home: Option<PathBuf>) -> Self {
        self.home = home;
        self
    }

    fn dashboard_computer(&self) -> Option<&'static str> {
        #[cfg(test)]
        if let Some(fixture) = self.dashboard_computer_fixture {
            return fixture;
        }
        crate::dashboard_host::this_computer()
    }

    fn cursor_key(&self) -> selection::KeyProof {
        let reader = super::cursor::Reader::default();
        let root = self.root.clone();
        selection::KeyProof::new(async move {
            reader
                .command(super::cursor::Command::KeyStatus, root)
                .await
                .unwrap_or_default()
        })
    }

    #[cfg(test)]
    fn saved_view(&self) -> Self {
        self.saved_view_with(self.cursor_key())
    }

    fn saved_view_with(&self, cursor_key: selection::KeyProof) -> Self {
        Self {
            saved_only: Some(cursor_key),
            ..self.clone()
        }
    }

    fn asking(&self, force: bool) -> Asking {
        match (self.saved_only.is_some(), force) {
            (true, _) => Asking::Nobody,
            (false, true) => Asking::Forced,
            (false, false) => Asking::Due,
        }
    }

    async fn account_row(
        &self,
        target: &super::coordinator::UsageFailoverTarget,
        template: &Value,
    ) -> Value {
        if self.saved_only.is_some() {
            self.failover.peek(target, template)
        } else {
            self.failover.collect(target, template).await
        }
    }

    async fn ask(
        &self,
        platform: &str,
        alias: Option<&str>,
        verb: &str,
        args: &Value,
    ) -> Result<Value, &'static str> {
        if self.saved_only.is_some() {
            return Err("only saved readings are shown");
        }
        #[cfg(test)]
        if let Some(fixture) = &self.ask_fixture {
            return fixture(platform, alias, verb, args);
        }
        self.collection
            .read_value(self.agents.clone(), platform, alias, verb, args)
            .await
    }

    /// Read the saved Codex profiles through the collector's existing quota and renewal readers.
    pub async fn codex_profile_rows(&self, now: i64) -> Vec<Value> {
        let root = self.root.clone();
        let Ok(Ok(profiles)) = tokio::task::spawn_blocking(move || codex_names(&root)).await else {
            return Vec::new();
        };
        let entries = self.renewal_entries(now).await;
        let root = self.root.clone();
        let mode = tokio::task::spawn_blocking(move || {
            codex_instances::mode(Some(aac_files::login_rollback::read_switch(&root)))
        })
        .await
        .unwrap_or(codex_instances::Mode::Damaged);
        self.codex_rows(profiles, &entries, now, mode).await
    }

    /// Build all desktop/transport variants in one pass. Only the presentation
    /// differs between variants, so a provider is read once per generation.
    pub async fn collect(
        &self,
        companions: CompanionInputs,
    ) -> Result<Vec<sampler::DashboardSample>, Decline> {
        self.collect_with_refresh(companions, false).await
    }

    async fn collect_with_refresh(
        &self,
        companions: CompanionInputs,
        force: bool,
    ) -> Result<Vec<sampler::DashboardSample>, Decline> {
        let root = self.root.clone();
        let disk = tokio::task::spawn_blocking(move || Disk::load(&root))
            .await
            .map_err(|_| Decline::Internal)??;
        let now = UtcMs::now().map_err(|_| Decline::Date)?.get() as i64;
        self.retry_observations().await;
        self.retry_holds(now as f64).await;
        let visibility_available = disk.visibility.is_some();
        let visibility = {
            let mut current = self.visibility.lock().await;
            if let Some(visibility) = disk.visibility {
                *current = visibility;
            }
            current.clone()
        };

        let additional = self.additional(
            disk.sources,
            disk.legacy,
            disk.source_problem,
            companions.antigravity.is_some(),
            now,
            force,
        );
        let history = self.mac_history_rows(&disk.claude_private, now).await;
        let claude = self.claude_rows(&disk.claude, &disk.claude_private, &history, force);
        let entries = self.renewal_entries(now).await;
        let logins_mode = disk.logins_mode.clone();
        let logins_step3 = logins_mode != codex_instances::Mode::Saved;
        let codex = self.codex_rows(disk.codex, &entries, now, logins_mode);
        let credits_fut = self.api_credits.load_bounded(now, Duration::ZERO);
        let antigravity = async {
            match &companions.antigravity {
                Some(shown) => Some(self.antigravity_rows(shown, now).await),
                None => None,
            }
        };
        let (additional, codex, claude, api_credits, antigravity) =
            tokio::join!(additional, codex, claude, credits_fut, antigravity);
        let mut samples = Vec::with_capacity(4);
        for (selected, desktop) in [Desktop::Mac, Desktop::Windows].into_iter().enumerate() {
            let mut rows = codex.clone();
            rows.extend(claude.iter().filter_map(|pair| pair[selected].clone()));
            for profile in &disk.claude_pending {
                let pending = rows::pending_claude(profile, desktop);
                if !rows.iter().any(|row| row["id"] == pending["id"]) {
                    rows.push(pending);
                }
            }
            rows.extend(additional.iter().cloned());
            if let Some(antigravity) = &antigravity {
                rows.extend(antigravity.iter().cloned());
            }
            if self.saved_only.is_some() {
                rows.iter_mut().for_each(reading::not_asked_yet);
            }
            api_credits.attach_rows(&mut rows);
            for secure in [false, true] {
                samples.push(dashboard::build(
                    desktop,
                    secure,
                    dashboard::Input {
                        rows: rows.clone(),
                        visibility: &visibility,
                        visibility_available,
                        refresh_seconds: disk.refresh,
                        lifecycle: &companions.lifecycle,
                        signins: companions.signins.as_ref(),
                        server: companions.server.as_ref(),
                        logins_step3,
                    },
                )?);
            }
        }
        Ok(samples)
    }

    /// Run production sampling until cancellation. A settings edit replaces the
    /// pending wait and publication hands the same cache to the listener and store.
    pub async fn run<C, Inputs, P, Publish>(
        &self,
        cache: AccountUsageCache,
        cancel: CancellationToken,
        companions: C,
        published: P,
    ) where
        C: Fn(Asking) -> Inputs,
        Inputs: std::future::Future<Output = CompanionInputs>,
        P: FnMut(AccountUsageCache) -> Publish,
        Publish: std::future::Future<Output = ()>,
    {
        self.run_from(self.cursor_key(), cache, cancel, companions, published)
            .await;
    }

    async fn run_from<C, Inputs, P, Publish>(
        &self,
        cursor_key: selection::KeyProof,
        cache: AccountUsageCache,
        cancel: CancellationToken,
        companions: C,
        published: P,
    ) where
        C: Fn(Asking) -> Inputs,
        Inputs: std::future::Future<Output = CompanionInputs>,
        P: FnMut(AccountUsageCache) -> Publish,
        Publish: std::future::Future<Output = ()>,
    {
        let saved = self.saved_view_with(cursor_key.clone());
        let root = self.root.clone();
        let initial = read_refresh(&root) * 1000;
        let (settings, interval) = watch::channel(initial);
        let monitor = async move {
            let mut last_mtime = std::fs::metadata(root.join("account-refresh-settings.json"))
                .and_then(|m| m.modified())
                .ok();
            loop {
                tokio::time::sleep(Duration::from_secs(10)).await;
                let mtime = std::fs::metadata(root.join("account-refresh-settings.json"))
                    .and_then(|m| m.modified())
                    .ok();
                if mtime == last_mtime {
                    continue;
                }
                last_mtime = mtime;
                let scope = root.clone();
                let next = tokio::task::spawn_blocking(move || read_refresh(&scope) * 1000).await;
                if let Ok(next) = next {
                    settings.send_if_modified(|previous| {
                        let changed = *previous != next;
                        *previous = next;
                        changed
                    });
                }
            }
        };
        let sampling = sampler::run(
            cache,
            interval,
            cancel,
            |force| {
                let inputs = companions(self.asking(force));
                async move {
                    self.collect_with_refresh(inputs.await, force)
                        .await
                        .unwrap_or_default()
                }
            },
            || async {
                let inputs = companions(Asking::Nobody).await;
                saved.collect(inputs).await.unwrap_or_default()
            },
            || cursor_key.late(),
            published,
        );
        tokio::select! {
            () = sampling => {},
            () = monitor => {},
        }
    }

    async fn renewal_entries(
        &self,
        now: i64,
    ) -> HashMap<String, aac_renewal::renewal::CodexProfileRenewalProfileStatus> {
        const STATUS_TTL_MS: i64 = 15_000;
        {
            let held = self
                .renewal_status
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some((at, entries)) = held.as_ref()
                && now.saturating_sub(*at) < STATUS_TTL_MS
            {
                return entries.clone();
            }
        }
        let root = self.root.clone();
        let home = self.home.clone();
        let entries: HashMap<String, aac_renewal::renewal::CodexProfileRenewalProfileStatus> =
            tokio::task::spawn_blocking(move || {
                let mut env = aac_renewal::planner::CodexRenewalEnvironment {
                    ccs_dir: root,
                    ..Default::default()
                };
                if let Some(home) = &home {
                    env.codex_home = Some(home.join(".codex"));
                    env.home_dir = Some(home.clone());
                }
                let options = aac_renewal::renewal::CodexProfileRenewalOptions {
                    env,
                    ..Default::default()
                };
                aac_renewal::renewal::get_codex_profile_renewal_status(&options)
                    .map(|status| {
                        status
                            .profiles
                            .into_iter()
                            .map(|entry| (entry.name.clone(), entry))
                            .collect()
                    })
                    .unwrap_or_default()
            })
            .await
            .unwrap_or_default();
        let mut held = self
            .renewal_status
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        held.replace((now, entries.clone()));
        entries
    }

    async fn codex_rows(
        &self,
        profiles: Vec<SavedCodex>,
        entries: &HashMap<String, aac_renewal::renewal::CodexProfileRenewalProfileStatus>,
        now: i64,
        mode: codex_instances::Mode,
    ) -> Vec<Value> {
        use futures_util::{StreamExt, stream};
        match mode {
            codex_instances::Mode::Saved => {
                if profiles.is_empty() {
                    return vec![];
                }
            }
            mode => {
                if profiles.is_empty()
                    && !matches!(&mode, codex_instances::Mode::Instance(pins) if !pins.is_empty())
                {
                    return vec![];
                }
                return self.instance_codex_rows(profiles, mode, now).await;
            }
        }
        let platform = if cfg!(target_os = "macos") {
            "mac"
        } else if cfg!(windows) {
            "windows"
        } else {
            "ubuntu"
        };
        let args = json!({"version":1,"action":"inventory","provider":"codex","ccsDir":self.root});
        let inventory = self
            .ask(platform, None, "failover-inventory", &args)
            .await
            .ok();
        let candidate = |name: &str| pick(&inventory, "codex", &format!("codex-profile:{name}"));
        let active = candidate("default").map(|row| row["identity"].clone());
        let active = profiles
            .iter()
            .filter(|profile| {
                candidate(&profile.name)
                    .is_some_and(|row| Some(&row["identity"]) == active.as_ref())
            })
            .reduce(|best, next| {
                if next.last_used > best.last_used {
                    next
                } else {
                    best
                }
            })
            .map(|profile| profile.name.clone());

        let requests = profiles.into_iter().map(|profile| {
            let candidate = candidate(&profile.name).cloned();
            let active = active.as_deref() == Some(&profile.name);
            (profile.name, profile.label, candidate, active)
        });
        let inventory = &inventory;
        stream::iter(requests)
            .map(move |(name, label, candidate, active)| async move {
                let (sample, failure) = match &candidate {
                    Some(candidate) => {
                        self.read_primary_reply(platform, None, "codex", candidate, now)
                            .await
                    }
                    None => (None, None),
                };
                let sample = if name == "default"
                    && failure.as_deref() != Some("needs_sign_in")
                    && candidate.is_some()
                    && sample.as_ref().is_none_or(|reading| {
                        !matches!(
                            reading["status"].as_str(),
                            Some("needs_sign_in" | "ok" | "cached")
                        ) || (reading["status"] != "needs_sign_in"
                            && rows::windows(&reading["windows"], 256).is_empty())
                    }) {
                    let root = self.root.clone();
                    tokio::task::spawn_blocking(move || codex_local::read(&root, now))
                        .await
                        .ok()
                        .flatten()
                        .or(sample)
                } else {
                    sample
                };
                let missing = format!("codex-profile:{name}");
                let signed_out = inventory_complete(inventory, &missing) && candidate.is_none();
                let needs_reauth =
                    row_needs_reauth(signed_out, failure.as_deref(), sample.as_ref());
                let note = renewal_row_note(entries, &name, active, needs_reauth, now);
                rows::codex(
                    &name,
                    active,
                    needs_reauth,
                    candidate.as_ref(),
                    sample.as_ref(),
                    note.as_ref(),
                    label.as_deref(),
                )
            })
            .buffered(3)
            .collect()
            .await
    }

    async fn instance_inventory(
        &self,
        provider: &str,
        platform: &str,
        computer: Option<&str>,
    ) -> Option<Value> {
        let mut args = json!({"version":1,"action":"inventory","provider":provider});
        if computer.is_none() {
            args["ccsDir"] = json!(self.root);
        }
        self.ask(platform, computer, "failover-inventory", &args)
            .await
            .ok()
    }

    async fn codex_fallback_read<'a>(
        &self,
        computers: &'a [FallbackComputer],
        pin: &CodexPin,
        now: i64,
    ) -> Result<CodexFound<'a>, codex_instances::Unavailable> {
        use codex_instances::Unavailable;
        use reading::Grade;
        let on = |computer: &'a FallbackComputer| Login {
            computer: Some(&computer.id),
            own: false,
        };
        let mut unreadable = Vec::new();
        let mut best: Option<CodexFound<'a>> = None;
        for computer in computers {
            let (listed, inventory) = self.fallback_inventory(computer, "codex").await;
            match codex_instances::own_login(inventory, pin) {
                Ok(login) => {
                    let asked = self.asked();
                    let reply = self
                        .read_primary_reply("ubuntu", Some(&computer.id), "codex", login, now)
                        .await;
                    let found = CodexFound::new(asked, Some(computer), login, reply);
                    if found.login_refused {
                        self.end_codex_reading(pin, Ending::Refused(on(computer)), asked)
                            .await;
                    }
                    if found.grade == Grade::Fresh {
                        return Ok(found);
                    }
                    if found.limited() {
                        return Ok(match best {
                            Some(best) => found.better(best),
                            None => found,
                        });
                    }
                    best = Some(match best {
                        Some(best) => best.better(found),
                        None => found,
                    });
                }
                Err(Unavailable::NotListed) => unreadable.push(computer.label.clone()),
                Err(Unavailable::NoLogin) => {
                    self.end_codex_reading(pin, Ending::SignedOut(on(computer)), *listed)
                        .await;
                }
                Err(why) => return Err(why),
            }
        }
        match best {
            Some(found) => Ok(found),
            None if unreadable.is_empty() => Err(Unavailable::NoLogin),
            None => Err(Unavailable::FallbackComputersUnreadable(unreadable)),
        }
    }

    fn codex_identity_key(&self, pin: &CodexPin) -> String {
        identity_key(
            &self.root,
            "codex",
            &json!({"kind":"codex-principal-v1","key":pin.identity}),
        )
    }

    async fn fallback_inventory<'a>(
        &self,
        computer: &'a FallbackComputer,
        provider: &str,
    ) -> &'a (Asked, Option<Value>) {
        computer
            .inventory
            .get_or_init(|| async { (self.asked(), self.listed_on(computer, provider).await) })
            .await
    }

    async fn listed_on(&self, computer: &FallbackComputer, provider: &str) -> Option<Value> {
        if self.saved_only.is_some() {
            return None;
        }
        let root = self.root.clone();
        let id = computer.id.clone();
        let route = tokio::task::spawn_blocking(move || {
            aac_status::computers::resolve_ssh_route(&root, &id)
        })
        .await
        .ok()?
        .ok()?;
        if route.os != "linux" {
            return None;
        }
        self.instance_inventory(provider, "ubuntu", Some(&computer.id))
            .await
    }

    async fn held(&self, key: &str, now: i64) -> bool {
        let now = now_at_least(now) as f64;
        if self.held_here(key, now) {
            return true;
        }
        let (root, key) = (self.root.clone(), key.to_owned());
        tokio::task::spawn_blocking(move || {
            super::failover::persisted(&root, &key, now)
                .is_ok_and(|held| held.is_some_and(|held| held.until > now))
        })
        .await
        .unwrap_or(false)
    }

    async fn save_codex_last_good(
        &self,
        pin: &CodexPin,
        found: &CodexFound<'_>,
        primary: (&str, &str),
    ) {
        let Some(reading) = found.sample.as_ref() else {
            return;
        };
        let key = self.codex_identity_key(pin);
        let record = codex_instances::last_good_record(
            &key,
            pin,
            found.login,
            reading,
            found.computer.map_or(primary, |computer| {
                (computer.id.as_str(), computer.label.as_str())
            }),
        );
        self.keep_observation(key, record, found.asked).await;
    }

    async fn end_codex_reading(&self, pin: &CodexPin, ending: Ending<'_>, asked: Asked) {
        self.end_reading(
            &self.codex_identity_key(pin),
            &codex_instances::identity(pin),
            ending,
            asked,
        )
        .await;
    }

    async fn codex_last_good(
        &self,
        pin: &CodexPin,
        now: i64,
        computers: &codex_instances::Computers,
        primary: (&str, &str),
    ) -> Option<codex_instances::LastGood> {
        let key = self.codex_identity_key(pin);
        codex_instances::last_good(
            self.saved_observation(&key).await,
            &key,
            pin,
            now_at_least(now),
            computers,
            primary,
        )
    }

    fn fallback_computers(
        computers: &codex_instances::Computers,
        skip: &[&str],
    ) -> Option<Vec<FallbackComputer>> {
        Some(
            computers
                .configured
                .as_ref()?
                .iter()
                .filter(|(id, _)| !skip.contains(&id.as_str()))
                .map(|(id, label)| FallbackComputer {
                    id: id.clone(),
                    label: label.clone(),
                    inventory: OnceCell::new(),
                })
                .collect(),
        )
    }

    async fn instance_codex_rows(
        &self,
        profiles: Vec<SavedCodex>,
        mode: codex_instances::Mode,
        now: i64,
    ) -> Vec<Value> {
        use codex_instances::{Mode, Unavailable};
        use futures_util::{StreamExt, stream};
        use reading::Grade;
        let Mode::Instance(pins) = mode else {
            return profiles
                .iter()
                .map(|p| {
                    codex_instances::unavailable_row(
                        &p.name,
                        Unavailable::Damaged,
                        None,
                        p.label.as_deref(),
                    )
                })
                .collect();
        };
        let registered_names: std::collections::HashSet<String> =
            profiles.iter().map(|p| p.name.clone()).collect();
        let pin_only_rows: Vec<Value> = pins
            .iter()
            .filter(|(name, _)| !registered_names.contains(*name))
            .map(|(name, pin)| {
                codex_instances::unavailable_row(name, Unavailable::PinOnly, Some(pin), None)
            })
            .collect();
        if profiles.is_empty() {
            return pin_only_rows;
        }
        let here = self.dashboard_computer();
        let (platform, alias): (&'static str, Option<String>) = if here.is_some() {
            let (p, a) =
                crate::dashboard_host::codex_t3_target(here, crate::dashboard_host::this_os());
            (p, a.map(str::to_owned))
        } else {
            let id = aac_status::computers::t3_codex_computer_id();
            match aac_status::computers::resolve_ssh_route(&self.root, id) {
                Ok(route) => {
                    let platform = match route.os.as_str() {
                        "mac" => "mac",
                        "windows" => "windows",
                        _ => "ubuntu",
                    };
                    (platform, Some(route.id))
                }
                Err(why) => {
                    let mut rows: Vec<Value> = profiles
                        .iter()
                        .map(|p| {
                            codex_instances::unavailable_row(
                                &p.name,
                                Unavailable::RouteRefused(why),
                                pins.get(&p.name),
                                p.label.as_deref(),
                            )
                        })
                        .collect();
                    rows.extend(pin_only_rows);
                    return rows;
                }
            }
        };
        let alias_ref = alias.as_deref();
        let listed = self.asked();
        let inventory = self.instance_inventory("codex", platform, alias_ref).await;
        let computers = &codex_instances::Computers::new(self.agents.linux_usage_computers().await);
        let primary = computers.named(
            alias_ref
                .or(here)
                .unwrap_or(aac_status::computers::t3_codex_computer_id()),
        );
        let primary_host = (primary.0.as_str(), primary.1.as_str());
        let own = Login {
            computer: Some(primary_host.0),
            own: true,
        };
        let fallback = &OnceCell::new();
        let active = codex_instances::active(
            &inventory,
            &pins,
            profiles
                .iter()
                .map(|p| (p.name.as_str(), p.last_used.as_str())),
        );
        let inventory = &inventory;
        let pins = &pins;
        let active = active.as_deref();
        let mut rows: Vec<Value> = stream::iter(profiles)
            .map(move |profile| async move {
                let name = profile.name;
                let label = profile.label;
                let Some(pin) = pins.get(&name) else {
                    return codex_instances::unavailable_row(
                        &name,
                        Unavailable::Unpinned,
                        None,
                        label.as_deref(),
                    );
                };
                let primary = match codex_instances::own_login(inventory, pin) {
                    Ok(login) => {
                        let asked = self.asked();
                        let found = CodexFound::new(
                            asked,
                            None,
                            login,
                            self.read_primary_reply(platform, alias_ref, "codex", login, now)
                                .await,
                        );
                        if found.login_refused {
                            self.end_codex_reading(pin, Ending::Refused(own), asked)
                                .await;
                        }
                        Ok(found)
                    }
                    Err(Unavailable::NoLogin) => {
                        self.end_codex_reading(pin, Ending::SignedOut(own), listed)
                            .await;
                        Err(Unavailable::NoLogin)
                    }
                    Err(Unavailable::NotListed) => Err(Unavailable::NotListed),
                    Err(why) => {
                        return codex_instances::unavailable_row(
                            &name,
                            why,
                            Some(pin),
                            label.as_deref(),
                        );
                    }
                };
                let found = match primary {
                    Ok(found)
                        if matches!(found.grade, Grade::Fresh | Grade::Refused)
                            || found.limited() =>
                    {
                        Ok(found)
                    }
                    primary if self.held(&self.codex_identity_key(pin), now).await => primary
                        .map_err(|why| match why {
                            Unavailable::NoLogin => Unavailable::Held,
                            why => why,
                        }),
                    primary => {
                        let searched = match fallback
                            .get_or_init(|| async {
                                Self::fallback_computers(
                                    computers,
                                    &[here.unwrap_or_default(), primary_host.0],
                                )
                            })
                            .await
                        {
                            Some(computers) => self.codex_fallback_read(computers, pin, now).await,
                            None => Err(Unavailable::FallbackListUnreadable),
                        };
                        CodexFound::merged(primary, searched)
                    }
                };
                let is_active = active == Some(name.as_str());
                let show_last_good = match &found {
                    Ok(found) => {
                        found.grade == Grade::Failed
                            || (found.grade == Grade::Refused && found.computer.is_some())
                    }
                    Err(why) => why.may_show_last_good(),
                };
                if show_last_good
                    && let Some(cached) = self
                        .codex_last_good(pin, now, computers, primary_host)
                        .await
                {
                    return codex_instances::last_good_row(
                        &name,
                        is_active,
                        &cached,
                        label.as_deref(),
                    );
                }
                let found = match found {
                    Ok(found) => found,
                    Err(why) => {
                        return codex_instances::unavailable_row(
                            &name,
                            why,
                            Some(pin),
                            label.as_deref(),
                        );
                    }
                };
                if found.grade == Grade::Fresh {
                    self.save_codex_last_good(pin, &found, primary_host).await;
                }
                let mut row = codex_instances::read_row(
                    &name,
                    is_active,
                    found.login,
                    found.sample.as_ref(),
                    found.failure.as_deref(),
                    label.as_deref(),
                );
                let (id, label) = found.computer.map_or(primary_host, |computer| {
                    (computer.id.as_str(), computer.label.as_str())
                });
                codex_instances::from_computer(&mut row, id, label);
                row
            })
            .buffered(3)
            .collect()
            .await;
        rows.extend(pin_only_rows);
        rows
    }

    async fn read_primary_reply(
        &self,
        platform: &str,
        alias: Option<&str>,
        provider: &str,
        candidate: &Value,
        now: i64,
    ) -> (Option<Value>, Option<String>) {
        self.read_reply(platform, alias, provider, candidate, now)
            .await
            .unwrap_or((None, None))
    }

    async fn read_reply(
        &self,
        platform: &str,
        alias: Option<&str>,
        provider: &str,
        candidate: &Value,
        now: i64,
    ) -> Option<(Option<Value>, Option<String>)> {
        let reply = self
            .attempt(platform, alias, provider, candidate, None, now)
            .await?;
        let failure = if limited(&reply) {
            Some("rate_limited".to_owned())
        } else {
            reply["failureCode"].as_str().map(str::to_owned)
        };
        let sample = confirmed(&reply, candidate)
            .then(|| {
                reply
                    .get("sample")
                    .filter(|sample| sample.is_object())
                    .cloned()
            })
            .flatten();
        Some(reading::screened(
            sample,
            failure,
            candidate,
            now_at_least(now),
        ))
    }

    async fn lock_identities(
        &self,
        key: &str,
        peer: Option<&str>,
    ) -> Vec<tokio::sync::OwnedMutexGuard<()>> {
        let mut keys = std::iter::once(key).chain(peer).collect::<Vec<_>>();
        keys.sort_unstable();
        keys.dedup();
        let locks = {
            let mut active = self.active_identities.lock().await;
            active.retain(|_, lock| lock.strong_count() > 0);
            keys.into_iter()
                .map(|key| {
                    let slot = active.entry(key.to_owned()).or_default();
                    slot.upgrade().unwrap_or_else(|| {
                        let lock = Arc::new(Mutex::new(()));
                        *slot = Arc::downgrade(&lock);
                        lock
                    })
                })
                .collect::<Vec<_>>()
        };
        let mut held = Vec::with_capacity(locks.len());
        for lock in locks {
            held.push(lock.lock_owned().await);
        }
        held
    }

    async fn attempt(
        &self,
        platform: &str,
        alias: Option<&str>,
        provider: &str,
        candidate: &Value,
        anchor: Option<&str>,
        now: i64,
    ) -> Option<Value> {
        let key = identity_key(&self.root, provider, &candidate["identity"]);
        let _active = self.lock_identities(&key, anchor).await;
        let now = now_at_least(now);
        for key in std::iter::once(key.as_str()).chain(anchor) {
            if self.held_here(key, now as f64) {
                return None;
            }
            let held = super::failover::persisted(&self.root, key, now as f64)
                .ok()?
                .unwrap_or_default();
            if held.until > now as f64 {
                return None;
            }
        }
        let mut args =
            json!({"version":1,"action":"collect","provider":provider,"candidate":candidate});
        if alias.is_none() {
            args["ccsDir"] = json!(self.root);
        }
        let reply = self
            .ask(platform, alias, "failover-collect", &args)
            .await
            .ok()?;
        if limited(&reply) {
            let now = now_at_least(now);
            let seconds = reply["retryAfterSeconds"]
                .as_f64()
                .unwrap_or(60.0)
                .clamp(60.0, 86_400.0);
            let until = now as f64 + seconds * 1000.0;
            for key in std::iter::once(key.as_str()).chain(anchor) {
                self.hold(key, now as f64, until).await;
            }
        }
        Some(reply)
    }
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UnpinnedCodexInventory {
    pub host: String,
    pub candidates: Vec<codex_instances::UnpinnedCodexCandidate>,
}

impl Producer {
    #[cfg(test)]
    pub(crate) fn set_test_codex_inventory_fixture(
        &mut self,
        computer: Option<&'static str>,
        ask: AskFixture,
    ) {
        self.dashboard_computer_fixture = Some(computer);
        self.ask_fixture = Some(ask);
    }

    pub(crate) async fn unpinned_codex_candidates(
        &self,
    ) -> Result<UnpinnedCodexInventory, &'static str> {
        let root = self.root.clone();
        let (pins, orphan_pins, existing_emails) = tokio::task::spawn_blocking(move || {
            let sw = match aac_files::login_rollback::read_switch(&root) {
                Ok(Some(sw)) => sw,
                Ok(None) => return Err("step3_off"),
                Err(_) => return Err("step3_damaged"),
            };
            let Some(pins) = sw.codex else {
                return Err("step3_off");
            };
            let reg_path = root.join("codex-profiles.yaml");
            let registry = match aac_files::read::entry_exists(&reg_path) {
                Ok(false) => aac_files::codex_registry::Registry::empty(),
                Ok(true) => {
                    aac_files::codex_registry::read(&reg_path).ok_or("registry_unavailable")?
                }
                Err(_) => return Err("registry_unavailable"),
            };
            let emails: Vec<String> = registry
                .profiles
                .iter()
                .filter_map(|(_, meta)| {
                    meta.iter()
                        .find(|(k, _)| k == "email")
                        .and_then(|(_, v)| match v {
                            aac_files::codex_registry::Field::Str(s) if !s.is_empty() => {
                                Some(s.clone())
                            }
                            _ => None,
                        })
                })
                .collect();
            let mut complete_pins = std::collections::BTreeMap::new();
            let mut orphan_pins = std::collections::BTreeMap::new();
            for (name, pin) in pins {
                if registry.has(&name) {
                    complete_pins.insert(name, pin);
                } else {
                    orphan_pins.insert(name, pin);
                }
            }
            Ok((complete_pins, orphan_pins, emails))
        })
        .await
        .map_err(|_| "inventory_failed")??;

        let here = self.dashboard_computer();
        let (platform, alias, primary_host, primary_label): (
            &'static str,
            Option<String>,
            String,
            String,
        ) = if let Some(local) = here {
            let (p, a) = crate::dashboard_host::codex_t3_target(
                Some(local),
                crate::dashboard_host::this_os(),
            );
            let host = a.unwrap_or(local).to_owned();
            let label = host.clone();
            (p, a.map(str::to_owned), host, label)
        } else {
            let id = aac_status::computers::t3_codex_computer_id();
            let root = self.root.clone();
            let route = tokio::task::spawn_blocking(move || {
                aac_status::computers::resolve_ssh_route(&root, id)
            })
            .await
            .map_err(|_| "inventory_failed")?
            .map_err(|_| "inventory_failed")?;
            let platform = match route.os.as_str() {
                "mac" => "mac",
                "windows" => "windows",
                _ => "ubuntu",
            };
            let label = route.id.clone();
            (platform, Some(route.id.clone()), route.id, label)
        };

        let mut seen = std::collections::BTreeMap::new();
        let primary_inv = self
            .instance_inventory("codex", platform, alias.as_deref())
            .await;
        let primary_ok = codex_instances::collect_unpinned_from_inventory(
            &primary_inv,
            &pins,
            &existing_emails,
            &primary_host,
            &primary_label,
            &mut seen,
        );

        if !primary_ok {
            return Err("inventory_failed");
        }
        let computers = codex_instances::Computers::new(self.agents.linux_usage_computers().await);
        let skip = [here.unwrap_or_default(), primary_host.as_str()];
        if let Some(fallbacks) = Self::fallback_computers(&computers, &skip) {
            for computer in fallbacks {
                let root = self.root.clone();
                let cid = computer.id.clone();
                let route_ok = tokio::task::spawn_blocking(move || {
                    aac_status::computers::resolve_ssh_route(&root, &cid)
                        .ok()
                        .is_some_and(|r| r.os == "linux")
                })
                .await
                .unwrap_or(false);
                if !route_ok {
                    continue;
                }
                let inv = self
                    .instance_inventory("codex", "ubuntu", Some(&computer.id))
                    .await;
                let _ = codex_instances::collect_unpinned_from_inventory(
                    &inv,
                    &pins,
                    &existing_emails,
                    &computer.id,
                    &computer.label,
                    &mut seen,
                );
            }
        }
        let mut candidates: Vec<codex_instances::UnpinnedCodexCandidate> = seen
            .into_values()
            .map(|(_, mut cand)| {
                cand.pinned_name = orphan_pins
                    .iter()
                    .find(|(_, pin)| {
                        pin.identity == cand.identity && pin.email.eq_ignore_ascii_case(&cand.email)
                    })
                    .map(|(name, _)| name.clone());
                cand
            })
            .collect();
        candidates.sort_by(|a, b| {
            a.email
                .to_ascii_lowercase()
                .cmp(&b.email.to_ascii_lowercase())
                .then_with(|| a.identity.cmp(&b.identity))
        });
        Ok(UnpinnedCodexInventory {
            host: primary_host,
            candidates,
        })
    }
}

fn now_at_least(started: i64) -> i64 {
    UtcMs::now()
        .ok()
        .map_or(started, |now| started.max(now.get() as i64))
}

fn row_needs_reauth(signed_out: bool, failure: Option<&str>, sample: Option<&Value>) -> bool {
    signed_out
        || failure == Some("needs_sign_in")
        || sample.is_some_and(|reading| reading["status"] == "needs_sign_in")
}

fn renewal_row_note(
    entries: &HashMap<String, aac_renewal::renewal::CodexProfileRenewalProfileStatus>,
    name: &str,
    active: bool,
    needs_reauth: bool,
    now: i64,
) -> Option<aac_renewal::notes::CodexRenewalNote> {
    entries
        .get(name)
        .filter(|_| !active)
        .filter(|entry| entry.reason != aac_renewal::CodexRenewalReason::Live)
        .and_then(|entry| aac_renewal::notes::codex_renewal_note(needs_reauth, entry, now))
}

fn identity_key(root: &Path, provider: &str, identity: &Value) -> String {
    aac_core::sha256_hex(aac_views::js_json::write(&json!([
        root, provider, {"kind":identity["kind"],"key":identity["key"]}
    ])))
}

fn limited(reply: &Value) -> bool {
    reply["failureCode"] == "rate_limited"
        || (reply["failureCode"] == "source_changed" && reply["rateLimited"] == true)
}

fn confirmed(reply: &Value, candidate: &Value) -> bool {
    let final_candidate = &reply["candidate"];
    reply["version"] == 1
        && reply["action"] == "collect"
        && ["identity", "revision", "locator"]
            .iter()
            .all(|field| final_candidate[*field] == candidate[*field])
}

fn inventory_complete(inventory: &Option<Value>, selector: &str) -> bool {
    let Some(raw) = inventory else { return false };
    raw["version"] == 1
        && raw["action"] == "inventory"
        && raw["failed"] != true
        && raw["candidates"].is_array()
        && !raw["incompleteSelectors"].as_array().is_some_and(|items| {
            items.iter().any(|item| {
                item == selector
                    || item
                        .as_str()
                        .and_then(|s| s.strip_suffix('*'))
                        .is_some_and(|prefix| selector.starts_with(prefix))
            })
        })
}

fn inventory_whole(inventory: &Option<Value>) -> bool {
    inventory_complete(inventory, "")
        && inventory
            .as_ref()
            .is_some_and(|raw| match &raw["incompleteSelectors"] {
                Value::Null => true,
                Value::Array(items) => items.is_empty(),
                _ => false,
            })
}

fn pick<'a>(inventory: &'a Option<Value>, provider: &str, selector: &str) -> Option<&'a Value> {
    if !inventory_complete(inventory, selector) {
        return None;
    }
    let mut matches = inventory.as_ref()?["candidates"]
        .as_array()?
        .iter()
        .filter(|row| {
            row["selectors"]
                .as_array()
                .is_some_and(|items| items.iter().any(|item| item == selector))
                && valid_candidate(row, provider)
        });
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

fn valid_candidate(row: &Value, provider: &str) -> bool {
    let Some(kinds) = aac_providers::provider(provider).map(|config| config.failover.kinds) else {
        return false;
    };
    row["identity"]
        .as_object()
        .is_some_and(|identity| identity.len() == 2)
        && row["identity"]["kind"]
            .as_str()
            .is_some_and(|kind| kinds.contains(&kind))
        && ["locator", "revision"]
            .iter()
            .map(|key| &row[*key])
            .chain([&row["identity"]["key"]])
            .all(|value| {
                value.as_str().is_some_and(|text| {
                    text.len() == 64
                        && text
                            .bytes()
                            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                })
            })
}

struct Disk {
    visibility: Option<Value>,
    refresh: u64,
    sources: Vec<sources::Source>,
    legacy: bool,
    source_problem: Option<(&'static str, &'static str)>,
    claude: Vec<Value>,
    claude_private: Vec<Value>,
    claude_pending: Vec<Value>,
    codex: Vec<SavedCodex>,
    logins_mode: codex_instances::Mode,
}

impl Disk {
    fn load(root: &Path) -> Result<Self, Decline> {
        let visibility =
            crate::account_reads::visibility(root).map(|mut result| result["visibility"].take());
        let (sources, legacy, source_problem) = match sources::read_registry(root) {
            Ok(sources::Sources::Legacy) => {
                let (sources, valid) = sources::legacy(Some(root));
                (
                    sources,
                    true,
                    (!valid).then_some(("error", "Account usage source configuration is invalid.")),
                )
            }
            Ok(sources::Sources::V2(rows)) => (rows, false, None),
            Err(_) => (
                sources::legacy(None).0,
                false,
                Some(("unavailable", "Account list could not be read safely.")),
            ),
        };
        let manifest = crate::profile_reads::desktop_manifest(root).ok_or(Decline::Unsupported)?;
        let claude = crate::profile_reads::compose_manifest(manifest.as_deref())
            .ok_or(Decline::Unsupported)?;
        let claude_private = manifest
            .as_deref()
            .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok())
            .and_then(|mut value| value["profiles"].take().as_array().cloned())
            .unwrap_or_default();
        Ok(Self {
            visibility,
            refresh: read_refresh(root),
            sources,
            legacy,
            source_problem,
            claude: claude["profiles"].as_array().ok_or(Decline::Shape)?.clone(),
            claude_private,
            claude_pending: claude::pending(root).unwrap_or_default(),
            codex: codex_names(root)?,
            logins_mode: codex_instances::mode(Some(aac_files::login_rollback::read_switch(root))),
        })
    }
}

fn read_refresh(root: &Path) -> u64 {
    let valid = |bytes: Vec<u8>| -> Option<u64> {
        let value: Value = serde_json::from_slice(&bytes).ok()?;
        if value.as_object()?.len() != 1 {
            return None;
        }
        value["refreshIntervalSeconds"]
            .as_u64()
            .filter(|seconds| (30..=3600).contains(seconds))
    };
    aac_files::read_bounded(&root.join("account-refresh-settings.json"), 4096)
        .ok()
        .and_then(valid)
        .unwrap_or(60)
}

struct SavedCodex {
    name: String,
    last_used: String,
    label: Option<String>,
}

fn codex_names(root: &Path) -> Result<Vec<SavedCodex>, Decline> {
    let file = root.join("codex-profiles.yaml");
    let policy = ReadPolicy::capped(256 * 1024).ancestors(Ancestors::NoLinkBelow(root));
    match aac_files::read::read(&file, &policy) {
        Read::Absent => Ok(vec![]),
        Read::Bytes(bytes, _) => {
            let value: Value = serde_yaml::from_slice(&bytes).map_err(|_| Decline::Shape)?;
            let profiles = value["profiles"].as_object().ok_or(Decline::Shape)?;
            if profiles.len() > 64
                || profiles.keys().any(|name| {
                    !(1..=64).contains(&name.len())
                        || !name.as_bytes()[0].is_ascii_alphanumeric()
                        || !name
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
                })
            {
                return Err(Decline::Shape);
            }
            Ok(profiles
                .iter()
                .map(|(name, metadata)| SavedCodex {
                    name: name.clone(),
                    last_used: metadata["last_used"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                    label: metadata["label"]
                        .as_str()
                        .filter(|label| !label.is_empty())
                        .map(str::to_owned),
                })
                .collect())
        }
        _ => Err(Decline::Unsupported),
    }
}

pub(crate) fn has_codex_profile(root: &Path, name: &str) -> bool {
    codex_names(root).is_ok_and(|profiles| profiles.iter().any(|profile| profile.name == name))
}

pub(crate) fn source_host(platform: &str, alias: Option<&str>) -> (String, String) {
    let table: Value =
        serde_json::from_str(crate::account_reads::COMPUTERS).expect("bundled computers");
    let known = table.as_object().and_then(|entries| {
        entries.iter().find(|(_, row)| {
            alias.is_some_and(|alias| row["sshAlias"] == alias)
                && (row["os"] == platform || (platform == "ubuntu" && row["os"] == "linux"))
        })
    });
    let host = known.map(|(id, _)| id.as_str()).unwrap_or(platform);
    let name = table[host]["label"].as_str().unwrap_or(platform);
    (host.into(), name.into())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use aac_renewal::renewal::CodexProfileRenewalProfileStatus;
    use aac_renewal::{CodexRenewalReason, CodexRenewalState};
    use std::fs;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    fn set_mode(path: &Path, mode: u32) {
        #[cfg(unix)]
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("fixture mode");
        #[cfg(not(unix))]
        let _ = (path, mode);
    }

    fn private_bytes(file: &Path, bytes: &[u8]) {
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent).expect("fixture folder");
            set_mode(parent, 0o700);
        }
        fs::write(file, bytes).expect("fixture file");
        set_mode(file, 0o600);
    }

    fn state(word: &str) -> CodexRenewalState {
        match word {
            "ok" => CodexRenewalState::Ok,
            "due" => CodexRenewalState::Due,
            "renewing" => CodexRenewalState::Renewing,
            "retrying" => CodexRenewalState::Retrying,
            "failed" => CodexRenewalState::Failed,
            _ => CodexRenewalState::Skipped,
        }
    }

    #[test]
    fn the_disk_read_carries_the_step_3_switch_state_for_rows_and_the_view() {
        let dir = tempfile::tempdir().expect("fixture root");
        let root = fs::canonicalize(dir.path()).expect("canonical root");
        set_mode(&root, 0o700);
        assert_eq!(
            Disk::load(&root).expect("load disk").logins_mode,
            codex_instances::Mode::Saved
        );

        let identity = "a".repeat(64);
        private_bytes(
            &root.join("logins-step3.json"),
            format!(
                r#"{{"version":1,"since":"2026-11-27T18:00:00Z","codex":{{"work":{{"identity":"{identity}","email":"work@example.test"}}}}}}"#
            )
            .as_bytes(),
        );
        assert!(matches!(
            Disk::load(&root).expect("load disk").logins_mode,
            codex_instances::Mode::Instance(_)
        ));

        private_bytes(&root.join("logins-step3.json"), b"not json");
        assert_eq!(
            Disk::load(&root).expect("load disk").logins_mode,
            codex_instances::Mode::Damaged,
            "a damaged switch is an error, never off"
        );
    }

    #[test]
    fn a_parked_or_rejected_login_keeps_the_ts_reauth_status() {
        assert!(row_needs_reauth(true, None, None));
        assert!(row_needs_reauth(false, Some("needs_sign_in"), None));
        assert!(row_needs_reauth(
            false,
            None,
            Some(&json!({"status":"needs_sign_in"}))
        ));
        assert!(!row_needs_reauth(false, Some("unavailable"), None));
        assert!(!row_needs_reauth(
            false,
            None,
            Some(&json!({"status":"cached"}))
        ));
    }

    #[test]
    fn codex_rows_match_the_ts_renewal_overlay() {
        let fixture: Value =
            serde_json::from_str(include_str!("../../tests/fixtures/codex-renewal-rows.json"))
                .expect("renewal row fixture parses");
        assert_eq!(fixture["version"], 1);
        let now = fixture["now"].as_i64().expect("fixture clock");
        let cases = fixture["cases"].as_array().expect("fixture cases");
        assert!(!cases.is_empty());
        for case in cases {
            let input = &case["input"];
            let name = input["name"].as_str().expect("profile name");
            let active = input["active"].as_bool().expect("active flag");
            let needs_reauth = !input["authValid"].as_bool().expect("auth flag")
                || input["needsReauth"].as_bool().expect("reauth flag");
            let mut entries = HashMap::new();
            let note = match input["renewal"].as_object() {
                None => None,
                Some(entry) => {
                    let reason =
                        CodexRenewalReason::from_code(entry["reason"].as_str().expect("reason"))
                            .expect("known renewal reason");
                    entries.insert(
                        name.to_owned(),
                        CodexProfileRenewalProfileStatus {
                            name: name.to_owned(),
                            state: state(entry["state"].as_str().expect("state")),
                            reason,
                            message: reason.message(),
                            last_renewed_at: None,
                            last_attempt_at: None,
                            last_outcome: None,
                            next_attempt_at: None,
                            access_expires_at: entry
                                .get("accessExpiresAt")
                                .and_then(Value::as_str)
                                .map(str::to_owned),
                        },
                    );
                    renewal_row_note(&entries, name, active, needs_reauth, now)
                }
            };
            let sample = json!({
                "status": if needs_reauth {
                    "needs_sign_in"
                } else if input["cached"] == true {
                    "cached"
                } else {
                    "ok"
                },
                "usageSource": input["quotaSource"],
                "windows": input["windows"],
                "fetchedAt": input["fetchedAt"],
                "sampledAt": input["sampledAt"],
            });
            let candidate = json!({"email": input["email"], "plan": input["plan"]});
            let row = rows::codex(
                name,
                active,
                needs_reauth,
                Some(&candidate),
                Some(&sample),
                note.as_ref(),
                None,
            );
            assert_eq!(
                aac_views::js_json::write(&row),
                aac_views::js_json::write(&case["row"]),
                "{}",
                case["name"]
            );
        }
    }

    #[tokio::test]
    async fn renewal_entries_read_custom_codex_homes_like_the_ts_planner() {
        use aac_renewal::parity::{Account, LoginSpec, login_buffer};

        let dir = tempfile::tempdir().expect("fixture root");
        let ccs = dir.path().join(".ccs");
        let home = dir.path().join("home");
        let now = aac_core::UtcMs::now().expect("clock").get() as i64;
        let day = 86_400_000;
        let login = |account: &str, refresh: &str| LoginSpec {
            account: Account::Word(account.into()),
            refresh: refresh.into(),
            label: account.into(),
            session: Some(Some(format!("sess-{account}"))),
            auth_time: None,
            access_exp: Some(Some(now + 2 * day)),
            last_refresh: None,
            access_account_id: None,
        };
        let alpha = login("alpha", "refresh-alpha");
        let bravo = login("bravo", "refresh-bravo");
        private_bytes(
            &ccs.join("codex-profiles.yaml"),
            b"version: '1.0'\ndefault: null\nprofiles:\n  gmail:\n    type: codex\n    created: '2026-10-01T00:00:00Z'\n    last_used: null\n  party:\n    type: codex\n    created: '2026-10-01T00:00:00Z'\n    last_used: null\n",
        );
        private_bytes(
            &ccs.join("codex-instances/gmail/auth.json"),
            &login_buffer(&alpha),
        );
        private_bytes(
            &ccs.join("codex-instances/party/auth.json"),
            &login_buffer(&bravo),
        );
        private_bytes(&home.join(".codex/auth.json"), &login_buffer(&bravo));
        private_bytes(
            &home.join(".codex-t3/gmail/auth.json"),
            &login_buffer(&alpha),
        );
        let owners = aac_files::registry::Owners::defaults(
            aac_files::registry::rows().expect("bundled private files"),
        );
        let producer = Producer::new(ccs, owners).with_home(Some(home));
        let entries = producer.renewal_entries(now).await;

        assert_eq!(
            entries["gmail"].reason,
            CodexRenewalReason::SharedFamily,
            "{entries:?}"
        );
        assert_eq!(entries["gmail"].state, CodexRenewalState::Skipped);
        assert_eq!(entries["party"].reason, CodexRenewalReason::Live);
        let note = renewal_row_note(&entries, "gmail", false, false, now)
            .expect("a shared saved login names itself on its row");
        assert_eq!(note.message, CodexRenewalReason::SharedFamily.message());
        assert!(
            renewal_row_note(&entries, "gmail", true, false, now).is_none(),
            "the login Codex uses never gets a note"
        );
        assert!(
            renewal_row_note(&entries, "party", false, false, now).is_none(),
            "a live source never gets a note"
        );
    }

    #[tokio::test]
    async fn a_saved_bare_opencode_go_hide_never_hides_per_key_rows_or_rewrites_visibility() {
        struct StoredKeys {
            keys: std::sync::Mutex<Vec<&'static str>>,
            now: std::sync::atomic::AtomicI64,
        }

        impl crate::account_usage::coordinator::FailoverDeps for StoredKeys {
            fn transport<'a>(
                &'a self,
                _host: &'a crate::account_usage::coordinator::UsageHost,
                request: &'a Value,
            ) -> std::pin::Pin<Box<dyn Future<Output = Result<Value, ()>> + Send + 'a>>
            {
                Box::pin(async move {
                    if request["provider"] != "opencode-go" {
                        return Ok(json!({"version":1,"action":"inventory","candidates":[]}));
                    }
                    let stored = |locator: &str, key: &str| {
                        json!({
                            "locator":locator.repeat(64),"selectors":["discover"],
                            "revision":"2".repeat(64),
                            "identity":{"kind":"opencode-go-credential","key":key.repeat(64)}
                        })
                    };
                    let keys = self.keys.lock().unwrap_or_else(|e| e.into_inner()).clone();
                    if request["action"] == "inventory" {
                        let candidates: Vec<Value> = keys
                            .iter()
                            .enumerate()
                            .map(|(index, key)| stored(if index == 0 { "1" } else { "3" }, key))
                            .collect();
                        return Ok(json!({
                            "version":1,"action":"inventory","candidates":candidates
                        }));
                    }
                    let used = if request["candidate"]["identity"]["key"]
                        .as_str()
                        .is_some_and(|key| key.starts_with('a'))
                    {
                        11
                    } else {
                        22
                    };
                    let at = aac_num::ecma::to_iso_string(
                        self.now.load(std::sync::atomic::Ordering::Relaxed),
                    )
                    .unwrap_or_else(|| "2026-11-21T17:00:00.000Z".into());
                    Ok(json!({
                        "version":1,"action":"collect","candidate":request["candidate"],
                        "failureCode":null,
                        "sample":{"status":"ok","sampledAt":at,"fetchedAt":at,
                            "windows":[{"key":"weekly","label":"Weekly","usedPercent":used}]}
                    }))
                })
            }

            fn hosts<'a>(
                &'a self,
            ) -> std::pin::Pin<
                Box<
                    dyn Future<Output = Vec<crate::account_usage::coordinator::UsageHost>>
                        + Send
                        + 'a,
                >,
            > {
                Box::pin(async { Vec::new() })
            }

            fn now(&self) -> f64 {
                self.now.load(std::sync::atomic::Ordering::Relaxed) as f64
            }
        }

        let dir = tempfile::tempdir().expect("fixture root");
        let root = fs::canonicalize(dir.path()).expect("canonical root");
        set_mode(&root, 0o700);
        private_bytes(
            &root.join("account-usage-accounts.json"),
            &serde_json::to_vec(&json!({
                "version": 2,
                "accounts": [{
                    "id": "opencode-go:usage",
                    "provider": "opencode-go",
                    "platform": "ubuntu",
                    "sshHost": null,
                    "label": "OpenCode Go",
                    "credential": {"kind": "discover"},
                    "createdAt": null,
                    "createdBy": "migration"
                }]
            }))
            .expect("registry"),
        );
        let visibility_file = root.join("account-visibility.json");
        let saved = serde_json::to_vec(&json!({
            "version": 1,
            "hiddenProviders": [],
            "hiddenAccountIds": ["codex:party", "opencode-go:usage"],
            "trayHiddenProviders": [],
            "trayHiddenAccountIds": []
        }))
        .expect("visibility");
        private_bytes(&visibility_file, &saved);

        let rows = aac_files::registry::rows().expect("bundled private files");
        let files: std::collections::BTreeMap<String, String> = rows
            .iter()
            .map(|row| {
                let owner = if matches!(row.moves_with.as_deref(), Some("collection" | "writes")) {
                    "rust-service"
                } else {
                    row.owner.word()
                };
                (row.id.clone(), owner.to_owned())
            })
            .collect();
        let owners = aac_files::registry::Owners::from_boot(rows, &files).expect("owners");
        let mut producer = Producer::new(root.clone(), owners.clone()).with_home(None);
        let deps = Arc::new(StoredKeys {
            keys: std::sync::Mutex::new(vec!["a"]),
            now: std::sync::atomic::AtomicI64::new(1_795_280_400_000),
        });
        producer.failover = Arc::new(FailoverCoordinator::new(deps.clone(), owners));

        for (pass, keys, rows) in [
            (1, vec!["a"], vec!["opencode-go:usage:aaaaaaaa"]),
            (
                2,
                vec!["a", "b"],
                vec!["opencode-go:usage:aaaaaaaa", "opencode-go:usage:bbbbbbbb"],
            ),
        ] {
            *deps.keys.lock().unwrap_or_else(|e| e.into_inner()) = keys;
            deps.now
                .fetch_add(120_000, std::sync::atomic::Ordering::Relaxed);
            let samples = producer
                .collect(CompanionInputs::default())
                .await
                .expect("collect");
            assert_eq!(samples.len(), 4);
            for sample in &samples {
                for id in &rows {
                    let row = sample.dashboard["accounts"]
                        .as_array()
                        .and_then(|accounts| accounts.iter().find(|row| row["id"] == *id))
                        .unwrap_or_else(|| panic!("pass {pass}: row {id} missing"));
                    assert_eq!(row["hidden"], false, "pass {pass}: {id} hidden");
                    assert_eq!(row["trayHidden"], false, "pass {pass}: {id} trayHidden");
                }
                assert_eq!(
                    sample.dashboard["settings"]["hiddenAccountIds"],
                    json!(["codex:party", "opencode-go:usage"]),
                    "pass {pass}: the saved bare id stays exactly as written"
                );
                assert_eq!(
                    sample.dashboard["settings"]["trayHiddenAccountIds"],
                    json!([])
                );
            }
            assert_eq!(
                fs::read(&visibility_file).expect("visibility bytes"),
                saved,
                "pass {pass}: the visibility file is not rewritten"
            );
        }
    }

    #[tokio::test]
    async fn step3_codex_usage_routes_to_ubuntu_vm_over_ssh_when_off_host_and_keeps_local_on_host()
    {
        let dir = tempfile::tempdir().expect("fixture root");
        let root = fs::canonicalize(dir.path()).expect("canonical root");
        set_mode(&root, 0o700);
        let owners = aac_files::registry::Owners::defaults(
            aac_files::registry::rows().expect("bundled private files"),
        );
        let now = 1_795_280_400_000i64;
        let pin_id = "a".repeat(64);
        let locator = "1".repeat(64);
        let revision = "2".repeat(64);
        let t3_candidate = json!({
            "locator": locator,
            "selectors": ["t3"],
            "identity": {"kind": "codex-principal-v1", "key": pin_id},
            "revision": revision,
            "email": "work@example.test",
            "plan": "pro"
        });
        let saved_candidate = json!({
            "locator": "3".repeat(64),
            "selectors": ["codex-profile:work"],
            "identity": {"kind": "codex-principal-v1", "key": pin_id},
            "revision": revision,
            "email": "work@example.test",
            "plan": "pro"
        });
        let sample = json!({
            "provider": "codex",
            "platform": "ubuntu",
            "email": "work@example.test",
            "plan": "pro",
            "status": "ok",
            "sampledAt": "2026-11-29T14:00:00.000Z",
            "fetchedAt": "2026-11-29T14:00:00.000Z",
            "windows": [{
                "key": "five_hour",
                "label": "5-hour usage",
                "usedPercent": 18.0,
                "remainingPercent": 82.0,
                "resetAt": "2026-11-29T19:00:00.000Z",
                "windowMinutes": 300
            }]
        });
        let profiles = || {
            vec![SavedCodex {
                name: "work".into(),
                last_used: String::new(),
                label: Some("Work".into()),
            }]
        };
        let pins = || {
            std::collections::BTreeMap::from([(
                "work".to_owned(),
                aac_files::login_rollback::CodexPin {
                    identity: pin_id.clone(),
                    email: "work@example.test".into(),
                },
            )])
        };

        let calls = Arc::new(std::sync::Mutex::new(Vec::<(
            String,
            Option<String>,
            String,
            Value,
        )>::new()));
        let recorded = calls.clone();
        let t3_c = t3_candidate.clone();
        let samp = sample.clone();
        let mut offhost = Producer::new(root.clone(), owners.clone()).with_home(None);
        offhost.dashboard_computer_fixture = Some(None);
        offhost.ask_fixture = Some(Arc::new(move |platform, alias, verb, args| {
            recorded.lock().unwrap().push((
                platform.to_owned(),
                alias.map(str::to_owned),
                verb.to_owned(),
                args.clone(),
            ));
            if alias != Some("ubuntu") {
                return Ok(json!({"version":1,"action":"inventory","candidates":[]}));
            }
            if verb == "failover-inventory" {
                Ok(json!({"version":1,"action":"inventory","candidates":[t3_c]}))
            } else {
                Ok(json!({
                    "version": 1,
                    "action": "collect",
                    "candidate": args["candidate"],
                    "failureCode": null,
                    "sample": samp
                }))
            }
        }));
        let rows = offhost
            .codex_rows(
                profiles(),
                &HashMap::new(),
                now,
                codex_instances::Mode::Instance(pins()),
            )
            .await;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["status"], "ok", "{}", rows[0]);
        assert_eq!(rows[0]["email"], "work@example.test");
        let calls_off = calls.lock().unwrap().clone();
        assert_eq!(calls_off.len(), 2, "{calls_off:?}");
        assert_eq!(calls_off[0].0, "ubuntu");
        assert_eq!(calls_off[0].1.as_deref(), Some("ubuntu"));
        assert_eq!(calls_off[0].2, "failover-inventory");
        assert!(
            calls_off[0].3.get("ccsDir").is_none(),
            "remote inventory must omit container ccsDir: {}",
            calls_off[0].3
        );
        assert_eq!(calls_off[1].0, "ubuntu");
        assert_eq!(calls_off[1].1.as_deref(), Some("ubuntu"));
        assert_eq!(calls_off[1].2, "failover-collect");
        assert!(
            calls_off[1].3.get("ccsDir").is_none(),
            "remote collect must omit container ccsDir: {}",
            calls_off[1].3
        );

        let no_ssh_dir = tempfile::tempdir().unwrap();
        std::fs::write(
            no_ssh_dir.path().join("computers.json"),
            json!({"ubuntu": {"label": "Ubuntu", "os": "linux", "sshAlias": null}}).to_string(),
        )
        .unwrap();
        let no_ssh_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = no_ssh_calls.clone();
        let mut offhost_no_ssh =
            Producer::new(no_ssh_dir.path().to_path_buf(), owners.clone()).with_home(None);
        offhost_no_ssh.dashboard_computer_fixture = Some(None);
        offhost_no_ssh.ask_fixture = Some(Arc::new(move |_, _, _, _| {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(json!({}))
        }));
        let rows_no_ssh = offhost_no_ssh
            .codex_rows(
                profiles(),
                &HashMap::new(),
                now,
                codex_instances::Mode::Instance(pins()),
            )
            .await;
        assert_eq!(rows_no_ssh[0]["status"], "unavailable");
        assert_eq!(no_ssh_calls.load(std::sync::atomic::Ordering::SeqCst), 0);

        let calls_on = Arc::new(std::sync::Mutex::new(Vec::<(
            String,
            Option<String>,
            String,
            Value,
        )>::new()));
        let recorded = calls_on.clone();
        let t3_c = t3_candidate.clone();
        let samp = sample.clone();
        let mut onhost = Producer::new(root.clone(), owners.clone()).with_home(None);
        onhost.dashboard_computer_fixture = Some(Some("ubuntu"));
        onhost.ask_fixture = Some(Arc::new(move |platform, alias, verb, args| {
            recorded.lock().unwrap().push((
                platform.to_owned(),
                alias.map(str::to_owned),
                verb.to_owned(),
                args.clone(),
            ));
            if verb == "failover-inventory" {
                Ok(json!({"version":1,"action":"inventory","candidates":[t3_c]}))
            } else {
                Ok(json!({
                    "version": 1,
                    "action": "collect",
                    "candidate": args["candidate"],
                    "failureCode": null,
                    "sample": samp
                }))
            }
        }));
        let rows = onhost
            .codex_rows(
                profiles(),
                &HashMap::new(),
                now,
                codex_instances::Mode::Instance(pins()),
            )
            .await;
        assert_eq!(rows[0]["status"], "ok", "{}", rows[0]);
        let calls_on = calls_on.lock().unwrap().clone();
        assert_eq!(calls_on.len(), 2);
        assert_eq!(calls_on[0].1, None);
        assert_eq!(calls_on[0].3["ccsDir"], json!(root));
        assert_eq!(calls_on[1].1, None);
        assert_eq!(calls_on[1].3["ccsDir"], json!(root));

        let calls_saved = Arc::new(std::sync::Mutex::new(Vec::<(
            String,
            Option<String>,
            String,
            Value,
        )>::new()));
        let recorded = calls_saved.clone();
        let mut saved_offhost = Producer::new(root.clone(), owners).with_home(None);
        saved_offhost.dashboard_computer_fixture = Some(None);
        saved_offhost.ask_fixture = Some(Arc::new(move |platform, alias, verb, args| {
            recorded.lock().unwrap().push((
                platform.to_owned(),
                alias.map(str::to_owned),
                verb.to_owned(),
                args.clone(),
            ));
            if verb == "failover-inventory" {
                Ok(json!({"version":1,"action":"inventory","candidates":[saved_candidate]}))
            } else {
                Ok(json!({
                    "version": 1,
                    "action": "collect",
                    "candidate": args["candidate"],
                    "failureCode": null,
                    "sample": sample
                }))
            }
        }));
        let rows = saved_offhost
            .codex_rows(
                profiles(),
                &HashMap::new(),
                now,
                codex_instances::Mode::Saved,
            )
            .await;
        assert_eq!(rows[0]["status"], "ok", "{}", rows[0]);
        let calls_saved = calls_saved.lock().unwrap().clone();
        assert_eq!(calls_saved.len(), 2);
        assert_eq!(calls_saved[0].1, None);
        assert_eq!(calls_saved[0].3["ccsDir"], json!(root));
        assert_eq!(calls_saved[1].1, None);
        assert_eq!(calls_saved[1].3["ccsDir"], json!(root));
    }

    #[tokio::test]
    async fn step3_codex_looks_for_missing_pins_on_the_next_registered_computer() {
        let dir = tempfile::tempdir().expect("fixture root");
        let pins = ["work", "primary", "unavailable"]
            .into_iter()
            .zip(['a', 'b', 'c'])
            .map(|(name, key)| {
                (
                    name.to_owned(),
                    aac_files::login_rollback::CodexPin {
                        identity: key.to_string().repeat(64),
                        email: "fixture@example.test".into(),
                    },
                )
            })
            .collect();
        let profiles = ["work", "primary", "unavailable"]
            .into_iter()
            .map(|name| SavedCodex {
                name: name.into(),
                last_used: String::new(),
                label: None,
            })
            .collect();
        let login = |key: char, locator: char, selectors: &[&str]| {
            json!({
                "locator": locator.to_string().repeat(64),
                "selectors": selectors,
                "identity": {"kind": "codex-principal-v1", "key": key.to_string().repeat(64)},
                "revision": "9".repeat(64),
                "email": "fixture@example.test",
                "plan": "pro"
            })
        };
        let mut producer = codex_fallback_producer(dir.path());
        producer.dashboard_computer_fixture = Some(None);
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded = calls.clone();
        producer.ask_fixture = Some(Arc::new(move |platform, alias, verb, args| {
            assert_eq!(platform, "ubuntu");
            assert!(args.get("ccsDir").is_none());
            let host = alias.expect("off-host computer");
            recorded
                .lock()
                .unwrap()
                .push((host.to_owned(), verb.to_owned()));
            if verb == "failover-inventory" {
                let candidates = match host {
                    "ubuntu" => vec![login('b', '2', &["t3"])],
                    "odroid" => vec![
                        login('a', '3', &["codex-profile:work", "t3"]),
                        login('d', '4', &["t3"]),
                    ],
                    "1070ti" => vec![login('a', '5', &["t3"]), login('b', '6', &["t3"])],
                    "nas1" => return Err("transport fixture unavailable"),
                    _ => panic!("unexpected host"),
                };
                return Ok(json!({"version":1,"action":"inventory","candidates":candidates}));
            }
            let locator = args["candidate"]["locator"]
                .as_str()
                .expect("collect locator");
            let failure = match host {
                "ubuntu" if locator == "2".repeat(64) => Some("needs_sign_in"),
                "1070ti" if locator == "5".repeat(64) => None,
                _ => panic!("wrong host or login for collect"),
            };
            Ok(json!({
                "version": 1,
                "action": "collect",
                "candidate": args["candidate"],
                "failureCode": failure,
                "sample": failure.is_none().then(|| json!({
                    "provider": "codex",
                    "platform": "ubuntu",
                    "status": "ok",
                    "sampledAt": "2026-11-29T14:00:00.000Z",
                    "fetchedAt": "2026-11-29T14:00:00.000Z",
                    "windows": [{
                        "key": "five_hour",
                        "label": "5-hour usage",
                        "usedPercent": 18.0,
                        "remainingPercent": 82.0,
                        "resetAt": "2026-11-29T19:00:00.000Z",
                        "windowMinutes": 300
                    }]
                }))
            }))
        }));

        let rows = producer
            .codex_rows(
                profiles,
                &HashMap::new(),
                1_795_280_400_000,
                codex_instances::Mode::Instance(pins),
            )
            .await;
        assert_eq!(rows[0]["status"], "ok");
        assert_eq!(rows[0]["source"], "Codex T3 login on 1070ti");
        assert_eq!(rows[0]["host"], "1070ti");
        assert_eq!(rows[0]["hostLabel"], "1070ti");
        assert_eq!(rows[0]["platform"], "ubuntu");
        assert_eq!(rows[0]["windows"][0]["usedPercent"], 18.0);
        assert_eq!(rows[1]["status"], "needs_sign_in");
        assert_codex_fallback_unavailable(&rows[2], "unreadComputers");
        let calls = calls.lock().unwrap();
        let inventories: Vec<_> = calls
            .iter()
            .filter(|(_, verb)| verb == "failover-inventory")
            .map(|(host, _)| host.as_str())
            .collect();
        assert_eq!(inventories, ["ubuntu", "nas1", "odroid", "1070ti"]);
        assert_eq!(
            calls
                .iter()
                .filter(|(_, verb)| verb == "failover-collect")
                .count(),
            2
        );
    }

    pub(super) fn collection_owners() -> Owners {
        let rows = aac_files::registry::rows().unwrap();
        let files = rows
            .iter()
            .map(|row| {
                let owner = if row.moves_with.as_deref() == Some("collection") {
                    aac_files::registry::Role::RustService
                } else {
                    row.owner
                };
                (row.id.clone(), owner.word().to_owned())
            })
            .collect();
        Owners::from_boot(rows, &files).unwrap()
    }

    fn codex_fallback_producer(root: &Path) -> Producer {
        codex_fallback_producer_owned(root, collection_owners())
    }

    fn codex_fallback_producer_owned(root: &Path, owners: Owners) -> Producer {
        let agents = Agents::new(root.to_path_buf()).with_fixture_registry();
        Producer::shared(
            root.to_path_buf(),
            owners,
            Arc::new(agents),
            Arc::default(),
            Arc::default(),
        )
        .with_home(None)
    }

    fn assert_codex_fallback_unavailable(row: &Value, reason: &str) {
        let messages: Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/codex-instance-fallback.json"
        ))
        .unwrap();
        assert_eq!(row["status"], "unavailable");
        assert_eq!(row["windows"], json!([]));
        assert!(row["fetchedAt"].is_null());
        assert!(row["sampledAt"].is_null());
        assert_eq!(row["message"], messages[reason]);
    }

    async fn codex_fallback_fixture(computers: &[u8], ask: AskFixture) -> Value {
        let dir = tempfile::tempdir().expect("fixture root");
        private_bytes(&dir.path().join("computers.json"), computers);
        let mut producer = codex_fallback_producer(dir.path());
        producer.dashboard_computer_fixture = Some(Some("ubuntu"));
        producer.ask_fixture = Some(ask);
        producer
            .instance_codex_rows(
                vec![SavedCodex {
                    name: "work".into(),
                    last_used: String::new(),
                    label: None,
                }],
                codex_instances::Mode::Instance(std::collections::BTreeMap::from([(
                    "work".into(),
                    aac_files::login_rollback::CodexPin {
                        identity: "a".repeat(64),
                        email: "fixture@example.test".into(),
                    },
                )])),
                1_795_280_400_000,
            )
            .await
            .remove(0)
    }

    #[tokio::test]
    async fn step3_codex_uses_configured_linux_order_and_labels() {
        let computers = br#"{
            "mac": {"label":"Mac", "os":"mac", "sshAlias":"mac"},
            "z-lab": {"label":"Linux lab", "os":"linux", "sshAlias":"lab-route"},
            "odroid": {"label":"Configured Odroid", "os":"linux", "sshAlias":"odroid"}
        }"#;
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded = calls.clone();
        let row = codex_fallback_fixture(
            computers,
            Arc::new(move |_, alias, verb, args| {
                recorded
                    .lock()
                    .unwrap()
                    .push((alias.map(str::to_owned), verb.to_owned()));
                if verb == "failover-inventory" {
                    let candidates = alias
                        .map(|_| {
                            json!({
                                "locator": "1".repeat(64),
                                "selectors": ["t3"],
                                "identity": {"kind":"codex-principal-v1", "key":"a".repeat(64)},
                                "revision": "9".repeat(64),
                                "email": "fixture@example.test"
                            })
                        })
                        .into_iter()
                        .collect::<Vec<_>>();
                    Ok(json!({"version":1,"action":"inventory","candidates":candidates}))
                } else {
                    Ok(json!({
                        "version": 1,
                        "action": "collect",
                        "candidate": args["candidate"],
                        "sample": {
                            "status": "ok",
                            "sampledAt": "2026-11-29T14:00:00.000Z",
                            "fetchedAt": "2026-11-29T14:00:00.000Z",
                            "windows": [{
                                "key": "five_hour",
                                "label": "5-hour usage",
                                "usedPercent": 18.0,
                                "remainingPercent": 82.0,
                                "resetAt": "2026-11-29T19:00:00.000Z",
                                "windowMinutes": 300
                            }]
                        }
                    }))
                }
            }),
        )
        .await;
        assert_eq!(row["source"], "Codex T3 login on Linux lab");
        assert_eq!(row["host"], "z-lab");
        assert_eq!(row["hostLabel"], "Linux lab");
        assert_eq!(row["platform"], "ubuntu");
        assert_eq!(row["status"], "ok");
        assert_eq!(row["windows"][0]["usedPercent"], 18.0);
        assert_eq!(
            *calls.lock().unwrap(),
            [
                (None, "failover-inventory".into()),
                (Some("z-lab".into()), "failover-inventory".into()),
                (Some("z-lab".into()), "failover-collect".into()),
            ]
        );
    }

    #[tokio::test]
    async fn step3_codex_reports_a_damaged_fallback_computer_list() {
        let row = codex_fallback_fixture(
            b"{not JSON",
            Arc::new(|_, alias, verb, _| {
                assert_eq!(alias, None);
                assert_eq!(verb, "failover-inventory");
                Ok(json!({"version":1,"action":"inventory","candidates":[]}))
            }),
        )
        .await;
        assert_codex_fallback_unavailable(&row, "unreadList");
    }

    #[tokio::test]
    async fn step3_codex_reports_fallback_route_and_inventory_failures() {
        let computers = br#"{
            "offline": {"label":"Offline lab", "os":"linux", "sshAlias":"offline"},
            "no-route": {"label":"No SSH route", "os":"linux"},
            "incomplete": {"label":"Incomplete lab", "os":"linux", "sshAlias":"incomplete"}
        }"#;
        let row = codex_fallback_fixture(computers, Arc::new(|_, alias, verb, _| {
            assert_eq!(verb, "failover-inventory");
            match alias {
                None => Ok(json!({"version":1,"action":"inventory","candidates":[]})),
                Some("offline") => Err("transport fixture unavailable"),
                Some("incomplete") => Ok(json!({
                    "version":1,"action":"inventory","candidates":[],"incompleteSelectors":["t3"]
                })),
                _ => panic!("unexpected host"),
            }
        })).await;
        assert_codex_fallback_unavailable(&row, "unreadConfiguredComputers");
    }

    fn fallback_inventory(listed: bool) -> Value {
        let candidates = listed
            .then(|| {
                json!({
                    "locator": "1".repeat(64),
                    "selectors": ["t3"],
                    "identity": {"kind":"codex-principal-v1", "key":"a".repeat(64)},
                    "revision": "9".repeat(64),
                    "email": "fixture@example.test"
                })
            })
            .into_iter()
            .collect::<Vec<_>>();
        json!({"version":1,"action":"inventory","candidates":candidates})
    }

    fn fallback_collect(args: &Value) -> Value {
        json!({
            "version": 1,
            "action": "collect",
            "candidate": args["candidate"],
            "sample": {
                "status": "ok",
                "sampledAt": "2026-11-29T14:00:00.000Z",
                "fetchedAt": "2026-11-29T14:00:00.000Z",
                "windows": [{
                    "key": "five_hour",
                    "label": "5-hour usage",
                    "usedPercent": 18.0,
                    "remainingPercent": 82.0,
                    "resetAt": "2026-11-29T19:00:00.000Z",
                    "windowMinutes": 300
                }]
            }
        })
    }

    #[tokio::test]
    async fn step3_codex_tries_the_next_fallback_computer_after_a_failed_usage_read() {
        let computers = br#"{
            "nas-lab": {"label":"Nas lab", "os":"linux", "sshAlias":"nas-lab"},
            "odroid-lab": {"label":"Odroid lab", "os":"linux", "sshAlias":"odroid-lab"},
            "spare-lab": {"label":"Spare lab", "os":"linux", "sshAlias":"spare-lab"}
        }"#;
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded = calls.clone();
        let row = codex_fallback_fixture(
            computers,
            Arc::new(move |_, alias, verb, args| {
                recorded
                    .lock()
                    .unwrap()
                    .push((alias.map(str::to_owned), verb.to_owned()));
                match (alias, verb) {
                    (None, _) => Ok(fallback_inventory(false)),
                    (Some(_), "failover-inventory") => Ok(fallback_inventory(true)),
                    (Some("nas-lab"), _) => Err("transport fixture unavailable"),
                    (Some("odroid-lab"), _) => Ok(fallback_collect(args)),
                    _ => panic!("unexpected call"),
                }
            }),
        )
        .await;
        assert_eq!(row["status"], "ok");
        assert_eq!(row["windows"][0]["usedPercent"], 18.0);
        assert_eq!(row["source"], "Codex T3 login on Odroid lab");
        assert_eq!(row["host"], "odroid-lab");
        assert_eq!(row["hostLabel"], "Odroid lab");
        assert_eq!(row["platform"], "ubuntu");
        assert_eq!(
            *calls.lock().unwrap(),
            [
                (None, "failover-inventory".into()),
                (Some("nas-lab".into()), "failover-inventory".into()),
                (Some("nas-lab".into()), "failover-collect".into()),
                (Some("odroid-lab".into()), "failover-inventory".into()),
                (Some("odroid-lab".into()), "failover-collect".into()),
            ]
        );
    }

    #[tokio::test]
    async fn step3_codex_names_blank_and_repeated_fallback_labels_by_their_ids() {
        let computers = br#"{
            "lab-a": {"label":"Lab", "os":"linux", "sshAlias":"lab-a"},
            "lab-b": {"label":" Lab ", "os":"linux", "sshAlias":"lab-b"},
            "blank": {"label":" ", "os":"linux", "sshAlias":"blank"},
            "spare": {"label":"  Spare  ", "os":"linux", "sshAlias":"spare"}
        }"#;
        let row = codex_fallback_fixture(
            computers,
            Arc::new(|_, alias, verb, _| {
                assert_eq!(verb, "failover-inventory");
                match alias {
                    None | Some("lab-a") => Ok(fallback_inventory(false)),
                    _ => Err("transport fixture unavailable"),
                }
            }),
        )
        .await;
        assert_eq!(row["status"], "unavailable");
        assert_eq!(
            row["message"],
            "Codex logins could not be checked on these fallback computers: Lab (lab-b), blank, Spare."
        );
    }

    fn outage_login(key: char, locator: char) -> Value {
        json!({
            "locator": locator.to_string().repeat(64),
            "selectors": ["t3"],
            "identity": {"kind": "codex-principal-v1", "key": key.to_string().repeat(64)},
            "revision": "9".repeat(64),
            "email": "fixture@example.test",
            "plan": "pro"
        })
    }

    fn outage_inventory(logins: Vec<Value>) -> Result<Value, &'static str> {
        Ok(json!({"version":1,"action":"inventory","candidates":logins}))
    }

    fn outage_collect(
        args: &Value,
        failure: Option<&str>,
        used: f64,
        at: &str,
    ) -> Result<Value, &'static str> {
        Ok(json!({
            "version": 1,
            "action": "collect",
            "candidate": args["candidate"],
            "failureCode": failure,
            "sample": failure.is_none().then(|| json!({
                "provider": "codex",
                "platform": "ubuntu",
                "status": "ok",
                "sampledAt": at,
                "fetchedAt": at,
                "windows": [{
                    "key": "five_hour",
                    "label": "5-hour usage",
                    "usedPercent": used,
                    "remainingPercent": 100.0 - used,
                    "resetAt": "2026-11-29T19:00:00.000Z",
                    "windowMinutes": 300
                }]
            }))
        }))
    }

    async fn outage_rows(
        root: &Path,
        pins: &[(&str, char)],
        reply: impl Fn(&str, &str, &Value) -> Result<Value, &'static str> + Send + Sync + 'static,
    ) -> (Vec<Value>, Vec<(String, String)>) {
        outage_rows_owned(root, collection_owners(), pins, reply).await
    }

    async fn outage_rows_owned(
        root: &Path,
        owners: Owners,
        pins: &[(&str, char)],
        reply: impl Fn(&str, &str, &Value) -> Result<Value, &'static str> + Send + Sync + 'static,
    ) -> (Vec<Value>, Vec<(String, String)>) {
        let mut producer = codex_fallback_producer_owned(root, owners);
        outage_pass(&mut producer, pins, reply).await
    }

    async fn outage_pass(
        producer: &mut Producer,
        pins: &[(&str, char)],
        reply: impl Fn(&str, &str, &Value) -> Result<Value, &'static str> + Send + Sync + 'static,
    ) -> (Vec<Value>, Vec<(String, String)>) {
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded = calls.clone();
        producer.dashboard_computer_fixture = Some(None);
        producer.ask_fixture = Some(Arc::new(move |platform, alias, verb, args| {
            assert_eq!(platform, "ubuntu");
            let host = alias.expect("off-host computer");
            recorded
                .lock()
                .unwrap()
                .push((host.to_owned(), verb.to_owned()));
            reply(host, verb, args)
        }));
        let rows = producer
            .instance_codex_rows(
                pins.iter()
                    .map(|(name, _)| SavedCodex {
                        name: (*name).into(),
                        last_used: String::new(),
                        label: None,
                    })
                    .collect(),
                codex_instances::Mode::Instance(
                    pins.iter()
                        .map(|(name, key)| {
                            (
                                (*name).to_owned(),
                                aac_files::login_rollback::CodexPin {
                                    identity: key.to_string().repeat(64),
                                    email: "fixture@example.test".into(),
                                },
                            )
                        })
                        .collect(),
                ),
                1_795_280_400_000,
            )
            .await;
        let calls = calls.lock().unwrap().clone();
        (rows, calls)
    }

    fn outage_call(host: &str, verb: &str) -> (String, String) {
        (host.to_owned(), format!("failover-{verb}"))
    }

    #[tokio::test]
    async fn step3_codex_reads_another_computer_when_the_t3_computer_is_unreachable() {
        let dir = tempfile::tempdir().expect("fixture root");
        let (rows, calls) = outage_rows(dir.path(), &[("work", 'a')], |host, verb, args| {
            match (host, verb) {
                ("ubuntu", _) => Err("transport fixture unavailable"),
                ("nas1" | "odroid", "failover-inventory") => outage_inventory(vec![]),
                ("1070ti", "failover-inventory") => outage_inventory(vec![outage_login('a', '5')]),
                ("1070ti", "failover-collect") => {
                    outage_collect(args, None, 18.0, "2026-11-29T14:00:00.000Z")
                }
                _ => panic!("unexpected call {host} {verb}"),
            }
        })
        .await;
        assert_eq!(rows[0]["status"], "ok", "{}", rows[0]);
        assert_eq!(rows[0]["source"], "Codex T3 login on 1070ti");
        assert_eq!(rows[0]["host"], "1070ti");
        assert_eq!(rows[0]["windows"][0]["usedPercent"], 18.0);
        assert_eq!(
            calls,
            [
                outage_call("ubuntu", "inventory"),
                outage_call("nas1", "inventory"),
                outage_call("odroid", "inventory"),
                outage_call("1070ti", "inventory"),
                outage_call("1070ti", "collect"),
            ]
        );
    }

    #[tokio::test]
    async fn step3_codex_reads_another_computer_after_the_t3_computers_read_fails() {
        let dir = tempfile::tempdir().expect("fixture root");
        let (rows, calls) = outage_rows(dir.path(), &[("work", 'a')], |host, verb, args| {
            match (host, verb) {
                ("ubuntu" | "1070ti", "failover-inventory") => {
                    outage_inventory(vec![outage_login('a', '5')])
                }
                ("ubuntu", "failover-collect") => Err("transport fixture unavailable"),
                ("nas1" | "odroid", "failover-inventory") => outage_inventory(vec![]),
                ("1070ti", "failover-collect") => {
                    outage_collect(args, None, 31.0, "2026-11-29T14:00:00.000Z")
                }
                _ => panic!("unexpected call {host} {verb}"),
            }
        })
        .await;
        assert_eq!(rows[0]["status"], "ok", "{}", rows[0]);
        assert_eq!(rows[0]["source"], "Codex T3 login on 1070ti");
        assert_eq!(rows[0]["windows"][0]["usedPercent"], 31.0);
        assert_eq!(calls.len(), 6, "{calls:?}");
    }

    #[tokio::test]
    async fn step3_codex_does_not_leave_a_working_t3_computer() {
        let dir = tempfile::tempdir().expect("fixture root");
        let (rows, calls) = outage_rows(
            dir.path(),
            &[("work", 'a'), ("other", 'b')],
            |host, verb, args| match (host, verb) {
                ("ubuntu", "failover-inventory") => {
                    outage_inventory(vec![outage_login('a', '1'), outage_login('b', '2')])
                }
                ("ubuntu", "failover-collect")
                    if args["candidate"]["locator"] == "1".repeat(64) =>
                {
                    outage_collect(args, None, 12.0, "2026-11-29T14:00:00.000Z")
                }
                ("ubuntu", "failover-collect") => {
                    outage_collect(args, Some("needs_sign_in"), 0.0, "")
                }
                _ => panic!("unexpected call {host} {verb}"),
            },
        )
        .await;
        assert_eq!(rows[0]["status"], "ok");
        assert_eq!(rows[0]["source"], "Codex T3 login on Ubuntu");
        assert_eq!(rows[1]["status"], "needs_sign_in");
        assert!(calls.iter().all(|(host, _)| host == "ubuntu"), "{calls:?}");
    }

    #[tokio::test]
    async fn step3_codex_keeps_searching_past_a_fallback_login_that_cannot_be_read() {
        let dir = tempfile::tempdir().expect("fixture root");
        let reply = |rest: bool| {
            move |host: &str, verb: &str, args: &Value| match (host, verb) {
                ("ubuntu", "failover-inventory") => outage_inventory(vec![]),
                ("nas1", "failover-inventory") => outage_inventory(vec![outage_login('a', '3')]),
                ("nas1", "failover-collect") => {
                    outage_collect(args, Some("needs_sign_in"), 0.0, "")
                }
                ("odroid", "failover-inventory") => outage_inventory(vec![outage_login('a', '4')]),
                ("odroid", "failover-collect") => {
                    outage_collect(args, Some("network_error"), 0.0, "")
                }
                ("1070ti", "failover-inventory") => outage_inventory(if rest {
                    vec![outage_login('a', '5')]
                } else {
                    vec![]
                }),
                ("1070ti", "failover-collect") => {
                    outage_collect(args, None, 44.0, "2026-11-29T14:00:00.000Z")
                }
                _ => panic!("unexpected call {host} {verb}"),
            }
        };
        let (rows, _) = outage_rows(dir.path(), &[("work", 'a')], reply(true)).await;
        assert_eq!(rows[0]["status"], "ok", "{}", rows[0]);
        assert_eq!(rows[0]["source"], "Codex T3 login on 1070ti");
        assert_eq!(rows[0]["windows"][0]["usedPercent"], 44.0);
        let fresh = tempfile::tempdir().expect("fixture root");
        let (rows, _) = outage_rows(fresh.path(), &[("work", 'a')], reply(false)).await;
        assert_eq!(rows[0]["status"], "needs_sign_in", "{}", rows[0]);
        assert_eq!(rows[0]["source"], "Codex T3 login on Nas1");
    }

    #[tokio::test]
    async fn step3_codex_shows_the_last_good_reading_only_while_reads_fail() {
        let dir = tempfile::tempdir().expect("fixture root");
        let pins = [("work", 'a'), ("other", 'b')];
        let (rows, _) = outage_rows(dir.path(), &pins, |host, verb, args| match (host, verb) {
            ("ubuntu", "failover-inventory") => outage_inventory(vec![outage_login('a', '1')]),
            ("ubuntu", "failover-collect") => {
                outage_collect(args, None, 24.0, "2026-11-29T13:00:00.000Z")
            }
            (_, "failover-inventory") => outage_inventory(vec![]),
            _ => panic!("unexpected call {host} {verb}"),
        })
        .await;
        assert_eq!(rows[0]["status"], "ok");
        assert_eq!(rows[1]["status"], "unavailable");

        let (rows, _) = outage_rows(dir.path(), &pins, |_, _, _| {
            Err("transport fixture unavailable")
        })
        .await;
        let cached = &rows[0];
        assert_eq!(cached["status"], "cached", "{cached}");
        assert_eq!(cached["cacheReason"], "read_failed");
        assert_eq!(cached["sampledAt"], "2026-11-29T13:00:00.000Z");
        assert_eq!(cached["windows"][0]["usedPercent"], 24.0);
        assert_eq!(cached["email"], "fixture@example.test");
        assert_eq!(cached["source"], "Codex T3 login on Ubuntu");
        assert_eq!(cached["host"], "ubuntu", "{cached}");
        assert_eq!(cached["hostLabel"], "Ubuntu", "{cached}");
        let other = &rows[1];
        assert_eq!(
            other["status"], "unavailable",
            "another account's reading is never shown"
        );
        assert!(other["sampledAt"].is_null());
        assert_eq!(
            other["message"],
            "The Codex logins on this computer could not be listed. Codex logins could not be checked on these fallback computers: Nas1, Odroid, 1070ti."
        );

        let (rows, _) = outage_rows(dir.path(), &pins, |_, verb, _| {
            assert_eq!(verb, "failover-inventory");
            outage_inventory(vec![])
        })
        .await;
        assert_eq!(
            rows[0]["status"], "unavailable",
            "a login gone everywhere is not hidden"
        );
        assert!(rows[0]["sampledAt"].is_null());

        let (rows, _) = outage_rows(dir.path(), &pins, |host, verb, args| match (host, verb) {
            ("ubuntu", "failover-inventory") => outage_inventory(vec![outage_login('a', '1')]),
            ("ubuntu", "failover-collect") => {
                outage_collect(args, Some("inactive_subscription"), 0.0, "")
            }
            (_, "failover-inventory") => outage_inventory(vec![]),
            _ => panic!("unexpected call {host} {verb}"),
        })
        .await;
        assert_eq!(
            rows[0]["status"], "unavailable",
            "a refused plan is not hidden"
        );
        assert!(rows[0]["sampledAt"].is_null());

        let (rows, _) = outage_rows(dir.path(), &pins, |host, verb, args| match (host, verb) {
            ("ubuntu", _) => Err("transport fixture unavailable"),
            ("1070ti", "failover-inventory") => outage_inventory(vec![outage_login('a', '5')]),
            ("1070ti", "failover-collect") => {
                outage_collect(args, None, 57.0, "2026-11-29T15:00:00.000Z")
            }
            (_, "failover-inventory") => outage_inventory(vec![]),
            _ => panic!("unexpected call {host} {verb}"),
        })
        .await;
        assert_eq!(rows[0]["status"], "ok");
        let (rows, _) = outage_rows(dir.path(), &pins, |_, _, _| {
            Err("transport fixture unavailable")
        })
        .await;
        assert_eq!(rows[0]["status"], "cached");
        assert_eq!(rows[0]["sampledAt"], "2026-11-29T15:00:00.000Z");
        assert_eq!(rows[0]["source"], "Codex T3 login on 1070ti");
        assert_eq!(rows[0]["host"], "1070ti");
    }

    fn saved_files(root: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
        fs::read_dir(root.join("account-usage-failover"))
            .into_iter()
            .flatten()
            .map(|entry| {
                let entry = entry.expect("saved entry");
                (
                    entry.file_name().to_string_lossy().into_owned(),
                    fs::read(entry.path()).expect("saved bytes"),
                )
            })
            .collect()
    }

    #[tokio::test]
    async fn step3_codex_saved_view_after_a_restart_asks_nobody_and_saves_nothing() {
        let dir = tempfile::tempdir().expect("fixture root");
        seed_codex_reading(dir.path()).await;
        let before = saved_files(dir.path());
        assert!(!before.is_empty());

        let mut restarted = codex_fallback_producer(dir.path()).saved_view();
        let pins = [("work", 'a'), ("other", 'b')];
        let (rows, calls) = outage_pass(&mut restarted, &pins, |host, verb, _| {
            panic!("the saved view asked {host} for {verb}")
        })
        .await;
        assert_seeded_reading(&rows[0]);
        assert_eq!(rows[1]["status"], "unavailable", "{}", rows[1]);
        assert_eq!(rows[1]["windows"], json!([]), "{}", rows[1]);
        assert!(calls.is_empty(), "{calls:?}");
        assert_eq!(saved_files(dir.path()), before);
    }

    async fn seed_codex_reading(root: &Path) {
        let (rows, _) = outage_rows(root, &[("work", 'a')], |host, verb, args| {
            match (host, verb) {
                ("ubuntu", "failover-inventory") => outage_inventory(vec![outage_login('a', '1')]),
                ("ubuntu", "failover-collect") => {
                    outage_collect(args, None, 24.0, "2026-11-29T13:00:00.000Z")
                }
                (_, "failover-inventory") => outage_inventory(vec![]),
                _ => panic!("unexpected call {host} {verb}"),
            }
        })
        .await;
        assert_eq!(rows[0]["status"], "ok", "{}", rows[0]);
    }

    fn assert_seeded_reading(row: &Value) {
        assert_eq!(row["status"], "cached", "{row}");
        assert_eq!(row["sampledAt"], "2026-11-29T13:00:00.000Z");
        assert_eq!(row["windows"][0]["usedPercent"], 24.0);
        assert_eq!(row["source"], "Codex T3 login on Ubuntu");
    }

    #[tokio::test]
    async fn step3_codex_fallback_refusals_never_replace_the_t3_computers_answer() {
        let dir = tempfile::tempdir().expect("fixture root");
        seed_codex_reading(dir.path()).await;
        let refusing = |host: &str, verb: &str, args: &Value| match (host, verb) {
            ("nas1", "failover-inventory") => outage_inventory(vec![outage_login('a', '3')]),
            ("nas1", "failover-collect") => outage_collect(args, Some("needs_sign_in"), 0.0, ""),
            ("odroid", "failover-inventory") => outage_inventory(vec![outage_login('a', '4')]),
            ("odroid", "failover-collect") => outage_collect(args, Some("not_installed"), 0.0, ""),
            ("1070ti", "failover-inventory") => outage_inventory(vec![]),
            _ => panic!("unexpected call {host} {verb}"),
        };

        let (rows, _) = outage_rows(dir.path(), &[("work", 'a')], move |host, verb, args| {
            if host == "ubuntu" {
                Err("transport fixture unavailable")
            } else {
                refusing(host, verb, args)
            }
        })
        .await;
        assert_seeded_reading(&rows[0]);

        let (rows, _) = outage_rows(
            dir.path(),
            &[("work", 'a')],
            move |host, verb, args| match (host, verb) {
                ("ubuntu", "failover-inventory") => outage_inventory(vec![outage_login('a', '1')]),
                ("ubuntu", "failover-collect") => {
                    outage_collect(args, Some("network_error"), 0.0, "")
                }
                _ => refusing(host, verb, args),
            },
        )
        .await;
        assert_seeded_reading(&rows[0]);

        let (rows, _) = outage_rows(
            dir.path(),
            &[("work", 'a')],
            move |host, verb, args| match (host, verb) {
                ("ubuntu", "failover-inventory") => outage_inventory(vec![outage_login('a', '1')]),
                ("ubuntu", "failover-collect") => {
                    outage_collect(args, Some("inactive_subscription"), 0.0, "")
                }
                _ => refusing(host, verb, args),
            },
        )
        .await;
        assert_eq!(rows[0]["status"], "unavailable", "{}", rows[0]);
        assert_eq!(rows[0]["source"], "Codex T3 login on Ubuntu");
        assert!(rows[0]["sampledAt"].is_null());
    }

    #[tokio::test]
    async fn step3_codex_never_searches_other_computers_while_the_account_is_rate_limited() {
        let limited = |host: &str, verb: &str, args: &Value| match (host, verb) {
            ("ubuntu", "failover-inventory") => outage_inventory(vec![outage_login('a', '1')]),
            ("ubuntu", "failover-collect") => Ok(json!({
                "version": 1, "action": "collect", "candidate": args["candidate"],
                "failureCode": "rate_limited", "retryAfterSeconds": 600, "sample": null
            })),
            _ => panic!("rate-limited account searched {host} {verb}"),
        };
        let unwritable = tempfile::tempdir().expect("fixture root");
        let (_, calls) = outage_rows_owned(
            unwritable.path(),
            Owners::defaults(aac_files::registry::rows().expect("bundled private files")),
            &[("work", 'a')],
            limited,
        )
        .await;
        assert_eq!(
            calls,
            [
                outage_call("ubuntu", "inventory"),
                outage_call("ubuntu", "collect")
            ]
        );

        let dir = tempfile::tempdir().expect("fixture root");
        let (_, calls) = outage_rows(dir.path(), &[("work", 'a')], limited).await;
        assert_eq!(calls.len(), 2, "{calls:?}");
        let (_, calls) = outage_rows(dir.path(), &[("work", 'a')], limited).await;
        assert_eq!(
            calls,
            [outage_call("ubuntu", "inventory")],
            "the hold stops both the read and the search"
        );

        let fresh = tempfile::tempdir().expect("fixture root");
        let (_, calls) = outage_rows(fresh.path(), &[("work", 'a')], |host, verb, args| {
            match (host, verb) {
                ("ubuntu", _) => Err("transport fixture unavailable"),
                ("nas1", "failover-inventory") => outage_inventory(vec![outage_login('a', '3')]),
                ("nas1", "failover-collect") => outage_collect(args, Some("rate_limited"), 0.0, ""),
                _ => panic!("search continued after a rate limit: {host} {verb}"),
            }
        })
        .await;
        assert_eq!(
            calls,
            [
                outage_call("ubuntu", "inventory"),
                outage_call("nas1", "inventory"),
                outage_call("nas1", "collect")
            ]
        );
    }

    fn graded_collect(
        args: &Value,
        status: &str,
        used: f64,
        at: &str,
    ) -> Result<Value, &'static str> {
        let mut reply = outage_collect(args, None, used, at)?;
        reply["sample"]["status"] = json!(status);
        Ok(reply)
    }

    #[tokio::test]
    async fn step3_codex_keeps_an_earlier_fallback_reading_when_a_later_computer_is_rate_limited() {
        let dir = tempfile::tempdir().expect("fixture root");
        let (rows, calls) = outage_rows(dir.path(), &[("work", 'a')], |host, verb, args| {
            match (host, verb) {
                ("ubuntu", _) => Err("transport fixture unavailable"),
                ("nas1", "failover-inventory") => outage_inventory(vec![outage_login('a', '3')]),
                ("nas1", "failover-collect") => {
                    graded_collect(args, "cached", 41.0, "2026-11-29T12:00:00.000Z")
                }
                ("odroid", "failover-inventory") => outage_inventory(vec![outage_login('a', '4')]),
                ("odroid", "failover-collect") => {
                    outage_collect(args, Some("rate_limited"), 0.0, "")
                }
                _ => panic!("search continued after a rate limit: {host} {verb}"),
            }
        })
        .await;
        assert_eq!(rows[0]["status"], "cached", "{}", rows[0]);
        assert_eq!(rows[0]["windows"][0]["usedPercent"], 41.0, "{}", rows[0]);
        assert_eq!(rows[0]["source"], "Codex T3 login on Nas1");
        assert_eq!(calls.last(), Some(&outage_call("odroid", "collect")));

        let fresh = tempfile::tempdir().expect("fixture root");
        let (rows, _) = outage_rows(fresh.path(), &[("work", 'a')], |host, verb, args| {
            match (host, verb) {
                ("ubuntu", _) => Err("transport fixture unavailable"),
                ("nas1", "failover-inventory") => outage_inventory(vec![outage_login('a', '3')]),
                ("nas1", "failover-collect") => outage_collect(args, Some("rate_limited"), 0.0, ""),
                _ => panic!("search continued after a rate limit: {host} {verb}"),
            }
        })
        .await;
        assert_ne!(rows[0]["status"], "ok", "{}", rows[0]);
        assert!(rows[0]["sampledAt"].is_null(), "{}", rows[0]);
    }

    #[tokio::test]
    async fn step3_codex_saves_a_hold_it_could_not_save_at_first() {
        let limited = |host: &str, verb: &str, args: &Value| match (host, verb) {
            ("ubuntu", "failover-inventory") => outage_inventory(vec![outage_login('a', '1')]),
            ("ubuntu", "failover-collect") => Ok(json!({
                "version": 1, "action": "collect", "candidate": args["candidate"],
                "failureCode": "rate_limited", "retryAfterSeconds": 600, "sample": null
            })),
            _ => panic!("unexpected call {host} {verb}"),
        };
        let down = |host: &str, verb: &str, args: &Value| match (host, verb) {
            ("ubuntu", "failover-inventory") => outage_inventory(vec![outage_login('a', '1')]),
            ("ubuntu", "failover-collect") => Err("transport fixture unavailable"),
            (_, "failover-inventory") => outage_inventory(vec![outage_login('a', '3')]),
            (_, "failover-collect") => outage_collect(args, None, 30.0, "2026-11-29T13:00:00.000Z"),
            _ => panic!("unexpected call {host} {verb}"),
        };
        let dir = tempfile::tempdir().expect("fixture root");
        let owners = collection_owners();
        let key = identity_key(
            dir.path(),
            "codex",
            &json!({"kind":"codex-principal-v1","key":"a".repeat(64)}),
        );
        let busy = owners
            .claim(
                aac_files::registry::rows().expect("bundled private files"),
                super::super::failover::ROW,
                dir.path(),
                Some(&format!("cooldown-{key}.json")),
            )
            .expect("cooldown lease");
        let mut producer = codex_fallback_producer_owned(dir.path(), owners.clone());
        outage_pass(&mut producer, &[("work", 'a')], limited).await;
        let (rows, calls) = outage_pass(&mut producer, &[("work", 'a')], down).await;
        assert_eq!(calls, [outage_call("ubuntu", "inventory")], "{rows:?}");
        let now = UtcMs::now().expect("clock").get() as f64;
        assert_eq!(
            super::super::failover::persisted(dir.path(), &key, now).expect("cooldown read"),
            None,
            "the cooldown file was busy, so nothing reached the disk yet"
        );

        drop(busy);
        producer.saved_view().retry_holds(now).await;
        assert_eq!(
            super::super::failover::persisted(dir.path(), &key, now).expect("cooldown read"),
            None,
            "a saved view writes nothing"
        );
        producer.retry_holds(now).await;
        let mut restarted = codex_fallback_producer_owned(dir.path(), owners);
        let (rows, calls) = outage_pass(&mut restarted, &[("work", 'a')], down).await;
        assert_eq!(calls, [outage_call("ubuntu", "inventory")], "{rows:?}");
        assert_ne!(rows[0]["status"], "ok", "{}", rows[0]);
    }

    #[tokio::test]
    async fn step3_codex_keeps_a_fallback_only_reading_while_the_account_is_held() {
        let at_nas1 = |reply: fn(&Value) -> Result<Value, &'static str>| {
            move |host: &str, verb: &str, args: &Value| match (host, verb) {
                ("ubuntu", "failover-inventory") => outage_inventory(vec![]),
                ("nas1", "failover-inventory") => outage_inventory(vec![outage_login('a', '3')]),
                ("nas1", "failover-collect") => reply(args),
                (_, "failover-inventory") => outage_inventory(vec![]),
                _ => panic!("unexpected call {host} {verb}"),
            }
        };
        let fresh: fn(&Value) -> Result<Value, &'static str> =
            |args| outage_collect(args, None, 42.0, "2026-11-29T13:00:00.000Z");
        let limited: fn(&Value) -> Result<Value, &'static str> = |args| {
            Ok(json!({
                "version": 1, "action": "collect", "candidate": args["candidate"],
                "failureCode": "rate_limited", "retryAfterSeconds": 600, "sample": null
            }))
        };
        let dir = tempfile::tempdir().expect("fixture root");
        let mut producer = codex_fallback_producer_owned(dir.path(), collection_owners());
        let (rows, _) = outage_pass(&mut producer, &[("work", 'a')], at_nas1(fresh)).await;
        assert_eq!(rows[0]["status"], "ok", "{}", rows[0]);
        let (rows, _) = outage_pass(&mut producer, &[("work", 'a')], at_nas1(limited)).await;
        assert_eq!(rows[0]["status"], "cached", "{}", rows[0]);
        let (rows, calls) = outage_pass(&mut producer, &[("work", 'a')], at_nas1(limited)).await;
        assert_eq!(calls, [outage_call("ubuntu", "inventory")]);
        assert_eq!(rows[0]["status"], "cached", "{}", rows[0]);
        assert_eq!(rows[0]["windows"][0]["usedPercent"], 42.0, "{}", rows[0]);
        assert_eq!(rows[0]["source"], "Codex T3 login on Nas1");

        let unseen = tempfile::tempdir().expect("fixture root");
        let mut producer = codex_fallback_producer_owned(unseen.path(), collection_owners());
        outage_pass(&mut producer, &[("work", 'a')], at_nas1(limited)).await;
        let (rows, _) = outage_pass(&mut producer, &[("work", 'a')], at_nas1(limited)).await;
        assert_eq!(rows[0]["status"], "unavailable", "{}", rows[0]);
        assert_eq!(
            rows[0]["message"],
            "This Codex account is rate limited, so AAC waits before looking for it on other computers."
        );
    }

    fn hold_observations(root: &Path) -> aac_files::OwnedStore {
        collection_owners()
            .claim(
                aac_files::registry::rows().expect("bundled private files"),
                crate::collection_cache::OBSERVATIONS,
                root,
                Some(&format!("{}.json", "0".repeat(64))),
            )
            .expect("observation folder lease")
    }

    #[tokio::test]
    async fn step3_codex_keeps_a_reading_it_could_not_save_and_saves_it_later() {
        let dir = tempfile::tempdir().expect("fixture root");
        let mut producer = codex_fallback_producer_owned(dir.path(), collection_owners());
        let reading = |host: &str, verb: &str, args: &Value| match (host, verb) {
            ("ubuntu", "failover-inventory") => outage_inventory(vec![outage_login('a', '1')]),
            ("ubuntu", "failover-collect") => {
                outage_collect(args, None, 24.0, "2026-11-29T13:00:00.000Z")
            }
            (_, "failover-inventory") => outage_inventory(vec![]),
            _ => panic!("unexpected call {host} {verb}"),
        };
        let down = |_: &str, _: &str, _: &Value| Err("transport fixture unavailable");
        let held = hold_observations(dir.path());
        let (rows, _) = outage_pass(&mut producer, &[("work", 'a')], reading).await;
        assert_eq!(rows[0]["status"], "ok", "{}", rows[0]);
        let (rows, _) = outage_pass(&mut producer, &[("work", 'a')], down).await;
        assert_seeded_reading(&rows[0]);
        assert_eq!(
            unreachable_everywhere(dir.path()).await["status"],
            "unavailable",
            "the folder was busy, so nothing reached the disk yet"
        );
        drop(held);
        producer.saved_view().retry_observations().await;
        assert_eq!(
            unreachable_everywhere(dir.path()).await["status"],
            "unavailable",
            "a saved view writes nothing"
        );
        producer.retry_observations().await;
        assert_seeded_reading(&unreachable_everywhere(dir.path()).await);
    }

    #[tokio::test]
    async fn step3_codex_keeps_the_reading_it_was_given_last_whatever_time_it_carries() {
        let dir = tempfile::tempdir().expect("fixture root");
        seed_codex_reading(dir.path()).await;
        let (rows, _) = outage_rows(dir.path(), &[("work", 'a')], |host, verb, args| {
            match (host, verb) {
                ("ubuntu", _) => Err("transport fixture unavailable"),
                ("nas1", "failover-inventory") => outage_inventory(vec![outage_login('a', '3')]),
                ("nas1", "failover-collect") => {
                    outage_collect(args, None, 9.0, "2026-11-29T12:00:00.000Z")
                }
                _ => panic!("unexpected call {host} {verb}"),
            }
        })
        .await;
        assert_eq!(rows[0]["status"], "ok", "{}", rows[0]);
        assert_eq!(rows[0]["windows"][0]["usedPercent"], 9.0);
        let row = unreachable_everywhere(dir.path()).await;
        assert_eq!(row["windows"][0]["usedPercent"], 9.0, "{row}");
        assert_eq!(row["sampledAt"], "2026-11-29T12:00:00.000Z", "{row}");

        let (rows, _) = outage_rows(dir.path(), &[("work", 'a')], |host, verb, args| {
            match (host, verb) {
                ("ubuntu", _) => Err("transport fixture unavailable"),
                ("nas1", "failover-inventory") => outage_inventory(vec![outage_login('a', '3')]),
                ("nas1", "failover-collect") => {
                    outage_collect(args, None, 52.0, "2026-11-29T14:00:00.000Z")
                }
                _ => panic!("unexpected call {host} {verb}"),
            }
        })
        .await;
        assert_eq!(rows[0]["status"], "ok", "{}", rows[0]);
        let row = unreachable_everywhere(dir.path()).await;
        assert_eq!(
            row["windows"][0]["usedPercent"], 52.0,
            "a newer reading replaces it: {row}"
        );
        assert_eq!(row["source"], "Codex T3 login on Nas1");
    }

    #[tokio::test]
    async fn step3_codex_forgets_a_saved_reading_once_its_computer_refuses_the_login() {
        let refused_on = |refusing: &'static str| {
            move |host: &str, verb: &str, args: &Value| match (host, verb) {
                ("ubuntu", "failover-inventory") if refusing == "ubuntu" => {
                    outage_inventory(vec![outage_login('a', '1')])
                }
                ("ubuntu", "failover-collect") => {
                    outage_collect(args, Some("needs_sign_in"), 0.0, "")
                }
                ("ubuntu", _) => Err("transport fixture unavailable"),
                (host, "failover-inventory") if host == refusing => {
                    outage_inventory(vec![outage_login('a', '3')])
                }
                (_, "failover-inventory") => outage_inventory(vec![]),
                (_, "failover-collect") => outage_collect(args, Some("needs_sign_in"), 0.0, ""),
                _ => panic!("unexpected call {host} {verb}"),
            }
        };
        let dir = tempfile::tempdir().expect("fixture root");
        seed_codex_reading(dir.path()).await;
        let (rows, _) = outage_rows(dir.path(), &[("work", 'a')], refused_on("ubuntu")).await;
        assert_eq!(rows[0]["status"], "needs_sign_in", "{}", rows[0]);
        let row = unreachable_everywhere(dir.path()).await;
        assert_eq!(
            row["status"], "unavailable",
            "the refused login's old reading is not shown: {row}"
        );
        let mut restarted = codex_fallback_producer(dir.path()).saved_view();
        let (rows, _) = outage_pass(&mut restarted, &[("work", 'a')], |host, verb, _| {
            panic!("the saved view asked {host} for {verb}")
        })
        .await;
        assert_eq!(rows[0]["windows"], json!([]), "{}", rows[0]);

        let dir = tempfile::tempdir().expect("fixture root");
        seed_codex_reading(dir.path()).await;
        outage_rows(dir.path(), &[("work", 'a')], refused_on("nas1")).await;
        assert_seeded_reading(&unreachable_everywhere(dir.path()).await);
    }

    #[tokio::test]
    async fn step3_codex_another_pin_or_a_damaged_file_costs_only_its_own_row() {
        let dir = tempfile::tempdir().expect("fixture root");
        let (seeded, _) = outage_rows(
            dir.path(),
            &[("work", 'a'), ("other", 'b')],
            |host, verb, args| match (host, verb) {
                ("ubuntu", "failover-inventory") => {
                    outage_inventory(vec![outage_login('a', '1'), outage_login('b', '2')])
                }
                ("ubuntu", "failover-collect")
                    if args["candidate"]["locator"] == "1".repeat(64) =>
                {
                    outage_collect(args, None, 24.0, "2026-11-29T13:00:00.000Z")
                }
                ("ubuntu", "failover-collect") => {
                    outage_collect(args, None, 55.0, "2026-11-29T13:00:00.000Z")
                }
                (_, "failover-inventory") => outage_inventory(vec![]),
                _ => panic!("unexpected {host} {verb}"),
            },
        )
        .await;
        assert_eq!(seeded[0]["windows"][0]["usedPercent"], 24.0);
        assert_eq!(seeded[1]["windows"][0]["usedPercent"], 55.0);

        let mut swapped = codex_fallback_producer(dir.path()).saved_view();
        let (rows, _) = outage_pass(
            &mut swapped,
            &[("work", 'c'), ("other", 'b')],
            |host, verb, _| panic!("saved_view asked {host} for {verb}"),
        )
        .await;
        assert_eq!(
            rows[0]["status"], "unavailable",
            "another account: {}",
            rows[0]
        );
        assert_eq!(rows[0]["windows"], json!([]));
        assert_eq!(rows[1]["status"], "cached");
        assert_eq!(rows[1]["windows"][0]["usedPercent"], 55.0);

        let work_key = identity_key(
            dir.path(),
            "codex",
            &json!({"kind":"codex-principal-v1","key":"a".repeat(64)}),
        );
        let work_file = dir
            .path()
            .join("account-usage-failover")
            .join(format!("{work_key}.json"));
        fs::write(&work_file, b"{corrupt json").expect("corrupt work file");
        let mut damaged = codex_fallback_producer(dir.path()).saved_view();
        let (rows, _) = outage_pass(
            &mut damaged,
            &[("work", 'a'), ("other", 'b')],
            |host, verb, _| panic!("saved_view asked {host} for {verb}"),
        )
        .await;
        assert_eq!(
            rows[0]["status"], "unavailable",
            "a damaged file: {}",
            rows[0]
        );
        assert_eq!(rows[0]["windows"], json!([]));
        assert_eq!(rows[1]["status"], "cached");
        assert_eq!(rows[1]["windows"][0]["usedPercent"], 55.0);
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub(super) enum State {
        Reads { clock: i64 },
        Refuses,
        SignedOut,
        Unreachable,
    }

    pub(super) fn others() -> Vec<[State; 2]> {
        use State::{Reads, Refuses, SignedOut, Unreachable};
        let reads = [Reads { clock: -3_000 }, Reads { clock: 3_000 }];
        let silent = [Refuses, SignedOut, Unreachable];
        let mut worlds: Vec<[State; 2]> = reads.map(|first| [first, Unreachable]).into();
        for first in silent {
            worlds.extend(
                reads
                    .into_iter()
                    .chain(silent)
                    .map(|second| [first, second]),
            );
        }
        worlds
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn step3_codex_keeps_the_rule_through_every_two_passes_and_restarts() {
        use futures_util::{StreamExt, stream};
        use observations::tests::{Answer, Model, OWN};
        let owns = [
            State::Reads { clock: 0 },
            State::Refuses,
            State::SignedOut,
            State::Unreachable,
        ];
        let worlds: Vec<(State, [State; 2])> = owns
            .into_iter()
            .flat_map(|own| {
                let asked_on = matches!(own, State::SignedOut | State::Unreachable);
                let others = match asked_on {
                    true => others(),
                    false => vec![[State::Unreachable; 2]],
                };
                others.into_iter().map(move |others| (own, others))
            })
            .collect();
        let mut walks = Vec::new();
        for first in &worlds {
            for second in &worlds {
                for restart in [false, true] {
                    walks.push(([*first, *second], restart));
                }
            }
        }
        assert_eq!(walks.len(), 2_592);
        let walk = |(passes, restart): ([(State, [State; 2]); 2], bool)| async move {
            let dir = tempfile::tempdir().expect("fixture root");
            let mut producer = codex_fallback_producer(dir.path());
            let mut model = Model::default();
            let mut asked = 0;
            for (pass, (own, others)) in passes.into_iter().enumerate() {
                if restart && pass == 1 {
                    producer = codex_fallback_producer(dir.path());
                }
                let state = move |host: &str| match host {
                    "ubuntu" => own,
                    "nas1" => others[0],
                    "1070ti" => others[1],
                    _ => State::SignedOut,
                };
                let used = move |host: &str| match host {
                    "ubuntu" => 10 * pass as u32 + 11,
                    "nas1" => 10 * pass as u32 + 12,
                    _ => 10 * pass as u32 + 13,
                };
                let now = UtcMs::now().expect("clock").get() as i64;
                let reply = move |host: &str, verb: &str, args: &Value| {
                    let listed = verb == "failover-inventory";
                    match state(host) {
                        State::Unreachable => Err("transport fixture unavailable"),
                        State::SignedOut => outage_inventory(vec![]),
                        _ if listed => outage_inventory(vec![outage_login('a', '1')]),
                        State::Refuses => outage_collect(args, Some("needs_sign_in"), 0.0, ""),
                        State::Reads { clock } => {
                            let at = aac_num::ecma::to_iso_string(now + clock).expect("time");
                            outage_collect(args, None, f64::from(used(host)), &at)
                        }
                    }
                };
                outage_pass(&mut producer, &[("work", 'a')], reply).await;
                for (host, login) in [("ubuntu", OWN), ("nas1", "nas1"), ("1070ti", "1070ti")] {
                    asked += 1;
                    match state(host) {
                        State::Unreachable => continue,
                        State::SignedOut => model.hear(login, Answer::SignedOut, asked),
                        State::Refuses => model.hear(login, Answer::Refused, asked),
                        State::Reads { .. } => {
                            model.hear(login, Answer::Reading { used: used(host) }, asked);
                        }
                    }
                    if matches!(state(host), State::Reads { .. })
                        || (login == OWN && state(host) == State::Refuses)
                    {
                        break;
                    }
                }
            }
            for at in 1..=2 {
                let saved = saved_codex_row(dir.path()).await;
                let used = saved["windows"][0]["usedPercent"].as_f64();
                let kept = model
                    .before_anyone_is_asked()
                    .map(|kept| f64::from(kept.used));
                assert_eq!(
                    used, kept,
                    "restart {at} after {passes:?} {restart}: {saved}"
                );
            }
        };
        stream::iter(walks)
            .map(|case| tokio::spawn(walk(case)))
            .buffer_unordered(8)
            .for_each(|done| async { done.expect("one walk") })
            .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn step3_codex_an_answer_asked_before_the_sign_out_ends_with_it() {
        for (signed_out_first, why) in [(false, "asked before"), (true, "asked after")] {
            let dir = tempfile::tempdir().expect("fixture root");
            let producer = codex_fallback_producer(dir.path());
            let other_pass = producer.clone();
            let sign_out = move || {
                let mut producer = other_pass.clone();
                tokio::task::block_in_place(|| {
                    tokio::runtime::Handle::current().block_on(outage_pass(
                        &mut producer,
                        &[("work", 'a')],
                        |host, _, _| match host {
                            "ubuntu" => Err("transport fixture unavailable"),
                            _ => outage_inventory(vec![]),
                        },
                    ))
                });
            };
            if signed_out_first {
                sign_out();
            }
            let mut asking = producer.clone();
            let (rows, _) =
                outage_pass(
                    &mut asking,
                    &[("work", 'a')],
                    move |host, verb, args| match (host, verb) {
                        ("ubuntu", _) => Err("transport fixture unavailable"),
                        ("1070ti", "failover-inventory") => {
                            outage_inventory(vec![outage_login('a', '5')])
                        }
                        ("1070ti", "failover-collect") => {
                            if !signed_out_first {
                                sign_out();
                            }
                            let now = UtcMs::now().expect("clock").get() as i64;
                            let at = aac_num::ecma::to_iso_string(now + 3_000).expect("time");
                            outage_collect(args, None, 33.0, &at)
                        }
                        _ => outage_inventory(vec![]),
                    },
                )
                .await;
            assert_eq!(rows[0]["status"], "ok", "{why}: {}", rows[0]);
            let saved = saved_codex_row(dir.path()).await;
            let kept = saved["windows"][0]["usedPercent"] == 33.0;
            assert_eq!(kept, signed_out_first, "{why}: {saved}");
        }
    }

    async fn saved_codex_row(root: &Path) -> Value {
        let mut restarted = codex_fallback_producer(root).saved_view();
        let (rows, _) = outage_pass(&mut restarted, &[("work", 'a')], |host, verb, _| {
            panic!("the saved view asked {host} for {verb}")
        })
        .await;
        rows[0].clone()
    }

    async fn assert_codex_reading_stays_away(root: &Path, why: &str) {
        for restart in 1..=2 {
            let saved = saved_codex_row(root).await;
            assert_eq!(saved["windows"], json!([]), "{why} {restart}: {saved}");
            assert_ne!(saved["status"], "cached", "{why} {restart}: {saved}");
            let failing = unreachable_everywhere(root).await;
            assert_eq!(failing["windows"], json!([]), "{why} {restart}: {failing}");
        }
    }

    #[tokio::test]
    async fn step3_codex_signed_out_stays_signed_out_through_two_restarts() {
        let dir = tempfile::tempdir().expect("fixture root");
        seed_codex_reading(dir.path()).await;
        let (rows, _) = outage_rows(dir.path(), &[("work", 'a')], |_, verb, _| {
            assert_eq!(verb, "failover-inventory");
            outage_inventory(vec![])
        })
        .await;
        assert_eq!(rows[0]["status"], "unavailable", "{}", rows[0]);
        assert_codex_reading_stays_away(dir.path(), "signed out").await;

        type Listing = fn(&str) -> Result<Value, &'static str>;
        let kept_when: [(&str, Listing); 3] = [
            ("its computer is unreachable", |host| match host {
                "ubuntu" => Err("transport fixture unavailable"),
                _ => outage_inventory(vec![]),
            }),
            ("its computer cannot list every login", |host| match host {
                "ubuntu" => Ok(json!({"version":1,"action":"inventory","candidates":[],
                    "incompleteSelectors":["t3"]})),
                _ => outage_inventory(vec![]),
            }),
            ("nobody answers", |_| Err("transport fixture unavailable")),
        ];
        for (why, inventory) in kept_when {
            let dir = tempfile::tempdir().expect("fixture root");
            seed_codex_reading(dir.path()).await;
            outage_rows(dir.path(), &[("work", 'a')], move |host, _, _| {
                inventory(host)
            })
            .await;
            assert_seeded_reading(&saved_codex_row(dir.path()).await);
            let live = unreachable_everywhere(dir.path()).await;
            assert_eq!(live["status"], "cached", "{why}: {live}");
        }
    }

    #[tokio::test]
    async fn step3_codex_reading_ends_with_each_definite_answer_and_no_passing_failure() {
        let answer = |code: &'static str| {
            move |host: &str, verb: &str, args: &Value| match (host, verb) {
                ("ubuntu", "failover-inventory") => outage_inventory(vec![outage_login('a', '1')]),
                ("ubuntu", "failover-collect") => outage_collect(args, Some(code), 0.0, ""),
                (_, "failover-inventory") => outage_inventory(vec![]),
                _ => panic!("unexpected call {host} {verb}"),
            }
        };
        for code in [
            "needs_sign_in",
            "account_mismatch",
            "team_mismatch",
            "inactive_subscription",
        ] {
            let dir = tempfile::tempdir().expect("fixture root");
            seed_codex_reading(dir.path()).await;
            outage_rows(dir.path(), &[("work", 'a')], answer(code)).await;
            assert_codex_reading_stays_away(dir.path(), code).await;
        }
        for code in [
            "network_error",
            "provider_error",
            "source_changed",
            "identity_unavailable",
        ] {
            let dir = tempfile::tempdir().expect("fixture root");
            seed_codex_reading(dir.path()).await;
            outage_rows(dir.path(), &[("work", 'a')], answer(code)).await;
            assert_seeded_reading(&saved_codex_row(dir.path()).await);
        }
    }

    #[tokio::test]
    async fn step3_codex_refused_on_the_t3_computer_is_not_shown_from_another_after_a_restart() {
        let on_1070ti = |then: Result<f64, &'static str>| {
            move |host: &str, verb: &str, args: &Value| match (host, verb) {
                ("ubuntu", _) => Err("transport fixture unavailable"),
                ("1070ti", "failover-inventory") => outage_inventory(vec![outage_login('a', '5')]),
                ("1070ti", "failover-collect") => {
                    outage_collect(args, None, then?, "2026-11-29T15:00:00.000Z")
                }
                (_, "failover-inventory") => outage_inventory(vec![]),
                _ => panic!("unexpected call {host} {verb}"),
            }
        };
        let dir = tempfile::tempdir().expect("fixture root");
        outage_rows(dir.path(), &[("work", 'a')], on_1070ti(Ok(57.0))).await;
        assert_eq!(saved_codex_row(dir.path()).await["status"], "cached");
        let (rows, _) = outage_rows(dir.path(), &[("work", 'a')], |host, verb, args| {
            match (host, verb) {
                ("ubuntu", "failover-inventory") => outage_inventory(vec![outage_login('a', '1')]),
                ("ubuntu", "failover-collect") => {
                    outage_collect(args, Some("needs_sign_in"), 0.0, "")
                }
                _ => panic!("unexpected call {host} {verb}"),
            }
        })
        .await;
        assert_eq!(rows[0]["status"], "needs_sign_in", "{}", rows[0]);
        for _ in 1..=2 {
            let saved = saved_codex_row(dir.path()).await;
            assert_ne!(saved["status"], "cached", "{saved}");
            assert_eq!(saved["windows"], json!([]), "{saved}");
        }
        let live = unreachable_everywhere(dir.path()).await;
        assert_eq!(
            live["source"], "Codex T3 login on 1070ti",
            "the 1070ti's own login was never refused: {live}"
        );
    }

    #[tokio::test]
    async fn step3_codex_forgets_a_reading_stamped_ahead_once_its_login_is_refused() {
        let ahead =
            aac_num::ecma::to_iso_string(UtcMs::now().expect("clock").get() as i64 + 120_000)
                .expect("fixture time");
        let dir = tempfile::tempdir().expect("fixture root");
        let (rows, _) = outage_rows(
            dir.path(),
            &[("work", 'a')],
            move |host, verb, args| match (host, verb) {
                ("ubuntu", "failover-inventory") => outage_inventory(vec![outage_login('a', '1')]),
                ("ubuntu", "failover-collect") => outage_collect(args, None, 30.0, &ahead),
                (_, "failover-inventory") => outage_inventory(vec![]),
                _ => panic!("unexpected call {host} {verb}"),
            },
        )
        .await;
        assert_eq!(rows[0]["status"], "ok", "{}", rows[0]);
        let row = unreachable_everywhere(dir.path()).await;
        assert_eq!(row["status"], "cached", "kept while reads fail: {row}");
        let (rows, _) = outage_rows(dir.path(), &[("work", 'a')], |host, verb, args| {
            match (host, verb) {
                ("ubuntu", "failover-inventory") => outage_inventory(vec![outage_login('a', '1')]),
                ("ubuntu", "failover-collect") => {
                    outage_collect(args, Some("needs_sign_in"), 0.0, "")
                }
                _ => panic!("unexpected call {host} {verb}"),
            }
        })
        .await;
        assert_eq!(rows[0]["status"], "needs_sign_in", "{}", rows[0]);
        let row = unreachable_everywhere(dir.path()).await;
        assert_eq!(
            row["status"], "unavailable",
            "the refusal covers a reading stamped ahead of it: {row}"
        );
    }

    #[tokio::test]
    async fn step3_codex_keeps_a_working_computers_reading_when_another_computers_login_is_refused()
    {
        let search = |at_1070ti: fn(&Value) -> Result<Value, &'static str>| {
            move |host: &str, verb: &str, args: &Value| match (host, verb) {
                ("ubuntu", "failover-inventory") => outage_inventory(vec![]),
                ("nas1", "failover-inventory") => outage_inventory(vec![outage_login('a', '3')]),
                ("nas1", "failover-collect") => {
                    outage_collect(args, Some("needs_sign_in"), 0.0, "")
                }
                ("odroid", "failover-inventory") => outage_inventory(vec![]),
                ("1070ti", "failover-inventory") => outage_inventory(vec![outage_login('a', '4')]),
                ("1070ti", "failover-collect") => at_1070ti(args),
                _ => panic!("unexpected call {host} {verb}"),
            }
        };
        let fresh: fn(&Value) -> Result<Value, &'static str> =
            |args| outage_collect(args, None, 45.0, "2026-11-29T13:00:00.000Z");
        let unreachable: fn(&Value) -> Result<Value, &'static str> =
            |_| Err("transport fixture unavailable");
        let limited: fn(&Value) -> Result<Value, &'static str> = |args| {
            Ok(json!({
                "version": 1, "action": "collect", "candidate": args["candidate"],
                "failureCode": "rate_limited", "retryAfterSeconds": 600, "sample": null
            }))
        };
        for (why, then) in [("unreachable", unreachable), ("rate limited", limited)] {
            let dir = tempfile::tempdir().expect("fixture root");
            let mut producer = codex_fallback_producer_owned(dir.path(), collection_owners());
            let (rows, _) = outage_pass(&mut producer, &[("work", 'a')], search(fresh)).await;
            assert_eq!(rows[0]["status"], "ok", "{}", rows[0]);
            assert_eq!(rows[0]["source"], "Codex T3 login on 1070ti");
            for pass in ["first", "next"] {
                let (rows, _) = outage_pass(&mut producer, &[("work", 'a')], search(then)).await;
                assert_eq!(
                    rows[0]["status"], "cached",
                    "{why}, {pass} pass: {}",
                    rows[0]
                );
                assert_eq!(rows[0]["windows"][0]["usedPercent"], 45.0);
                assert_eq!(rows[0]["source"], "Codex T3 login on 1070ti");
            }
        }

        let dir = tempfile::tempdir().expect("fixture root");
        let only_nas1 = |reply: fn(&Value) -> Result<Value, &'static str>| {
            move |host: &str, verb: &str, args: &Value| match (host, verb) {
                ("nas1", "failover-inventory") => outage_inventory(vec![outage_login('a', '3')]),
                ("nas1", "failover-collect") => reply(args),
                (_, "failover-inventory") => outage_inventory(vec![]),
                _ => panic!("unexpected call {host} {verb}"),
            }
        };
        let refused: fn(&Value) -> Result<Value, &'static str> =
            |args| outage_collect(args, Some("needs_sign_in"), 0.0, "");
        outage_rows(dir.path(), &[("work", 'a')], only_nas1(fresh)).await;
        let (rows, _) = outage_rows(dir.path(), &[("work", 'a')], only_nas1(refused)).await;
        assert_eq!(
            rows[0]["status"], "needs_sign_in",
            "the refusing computer held the only reading: {}",
            rows[0]
        );
    }

    fn save_codex_record(root: &Path, record: impl FnOnce(&str) -> Value) {
        let key = identity_key(
            root,
            "codex",
            &json!({"kind":"codex-principal-v1","key":"a".repeat(64)}),
        );
        crate::collection_cache::write(
            &collection_owners(),
            root,
            crate::collection_cache::OBSERVATIONS,
            &key,
            &aac_views::js_json::write(&record(&key)),
        )
        .expect("saved fixture record");
    }

    fn saved_codex_record(key: &str, sampled: Value, shown_email: &str, host: Value) -> Value {
        json!({
            "version": 1, "key": key,
            "identity": {"kind": "codex-principal-v1", "key": "a".repeat(64)},
            "primary": null,
            "saved": {
                "reading": {
                    "provider": "codex", "platform": "ubuntu", "status": "ok",
                    "sampledAt": sampled, "fetchedAt": sampled,
                    "windows": [{"key": "five_hour", "label": "5-hour usage", "usedPercent": 24.0,
                        "remainingPercent": 76.0, "resetAt": "2026-11-29T19:00:00.000Z",
                        "windowMinutes": 300}]
                },
                "shown": {"email": shown_email, "plan": "pro"},
                "host": host
            },
            "nextAttempt": 0
        })
    }

    async fn unreachable_everywhere(root: &Path) -> Value {
        let (rows, _) = outage_rows(root, &[("work", 'a')], |_, _, _| {
            Err("transport fixture unavailable")
        })
        .await;
        rows[0].clone()
    }

    #[tokio::test]
    async fn step3_codex_shows_only_well_formed_saved_readings() {
        let fixture = |sampled: Value, email: &'static str, host: Value| {
            let dir = tempfile::tempdir().expect("fixture root");
            save_codex_record(dir.path(), |key| {
                saved_codex_record(key, sampled, email, host)
            });
            dir
        };
        let at = json!("2026-11-29T13:00:00.000Z");
        for (why, dir) in [
            (
                "no sample time",
                fixture(Value::Null, "fixture@example.test", Value::Null),
            ),
            (
                "blank sample time",
                fixture(json!(""), "fixture@example.test", Value::Null),
            ),
            (
                "host without a label",
                fixture(at.clone(), "fixture@example.test", json!({"id":"1070ti"})),
            ),
            (
                "blank host label",
                fixture(
                    at.clone(),
                    "fixture@example.test",
                    json!({"id":"1070ti","label":" "}),
                ),
            ),
        ] {
            let row = unreachable_everywhere(dir.path()).await;
            assert_eq!(row["status"], "unavailable", "{why}: {row}");
            assert!(row["sampledAt"].is_null(), "{why}: {row}");
        }

        for (why, dir) in [
            (
                "a computer that is not configured",
                fixture(
                    at.clone(),
                    "fixture@example.test",
                    json!({"id":"mars","label":"Mars"}),
                ),
            ),
            (
                "a sample time in the future",
                fixture(
                    json!("2099-01-01T00:00:00.000Z"),
                    "fixture@example.test",
                    json!({"id":"nas1","label":"Nas1"}),
                ),
            ),
        ] {
            let row = unreachable_everywhere(dir.path()).await;
            assert_eq!(row["status"], "unavailable", "{why}: {row}");
            assert!(row["sampledAt"].is_null(), "{why}: {row}");
        }

        let blank_email = fixture(at.clone(), "", json!({"id":"1070ti","label":"1070ti"}));
        let row = unreachable_everywhere(blank_email.path()).await;
        assert_eq!(row["status"], "cached", "{row}");
        assert_eq!(row["email"], "fixture@example.test");
        assert_eq!(row["source"], "Codex T3 login on 1070ti");

        let relabeled = fixture(
            at.clone(),
            "someone@example.test",
            json!({"id":"nas1","label":"Odroid"}),
        );
        let row = unreachable_everywhere(relabeled.path()).await;
        assert_eq!(row["status"], "cached", "{row}");
        assert_eq!(row["source"], "Codex T3 login on Nas1", "{row}");
        assert_eq!(row["hostLabel"], "Nas1", "{row}");
        assert_eq!(
            row["email"], "fixture@example.test",
            "the pinned account names the row"
        );

        let cased = fixture(
            at.clone(),
            "Fixture@Example.test",
            json!({"id":"nas1","label":"Nas1"}),
        );
        let row = unreachable_everywhere(cased.path()).await;
        assert_eq!(row["email"], "Fixture@Example.test", "{row}");

        let timeless = tempfile::tempdir().expect("fixture root");
        let (rows, _) = outage_rows(
            timeless.path(),
            &[("work", 'a')],
            |host, verb, args| match (host, verb) {
                ("ubuntu", "failover-inventory") => outage_inventory(vec![outage_login('a', '1')]),
                ("ubuntu", "failover-collect") => outage_collect(args, None, 24.0, ""),
                (_, "failover-inventory") => outage_inventory(vec![]),
                _ => panic!("unexpected call {host} {verb}"),
            },
        )
        .await;
        assert_ne!(
            rows[0]["status"], "ok",
            "a reading without a time is not fresh: {}",
            rows[0]
        );
        let row = unreachable_everywhere(timeless.path()).await;
        assert_eq!(
            row["status"], "unavailable",
            "nothing timeless was saved: {row}"
        );
    }

    #[test]
    fn a_reading_that_came_with_a_failure_is_shown_as_cached() {
        let login = json!({});
        let sample = json!({
            "status": "ok", "sampledAt": "2026-11-29T13:00:00.000Z",
            "windows": [{"key": "five_hour", "usedPercent": 24.0}]
        });
        let found = CodexFound::new(
            Asked::default(),
            None,
            &login,
            (Some(sample.clone()), Some("source_changed".into())),
        );
        assert_eq!(found.grade, reading::Grade::Stale);
        assert_eq!(found.sample.expect("kept")["status"], "cached");
        let found = CodexFound::new(Asked::default(), None, &login, (Some(sample), None));
        assert_eq!(found.grade, reading::Grade::Fresh);
        assert_eq!(found.sample.expect("kept")["status"], "ok");
    }

    #[tokio::test]
    async fn step3_offhost_usage_refuses_overrides_ipv6_and_renewal_mismatch_with_plain_reason() {
        let owners = aac_files::registry::Owners::defaults(
            aac_files::registry::rows().expect("bundled private files"),
        );
        let now = 1_795_280_400_000i64;
        let pin_id = "a".repeat(64);
        let profiles = || {
            vec![SavedCodex {
                name: "work".into(),
                last_used: String::new(),
                label: Some("Work".into()),
            }]
        };
        let pins = || {
            std::collections::BTreeMap::from([(
                "work".to_owned(),
                aac_files::login_rollback::CodexPin {
                    identity: pin_id.clone(),
                    email: "work@example.test".into(),
                },
            )])
        };

        let cases = [
            (
                "yaml-sequence",
                Some(
                    "computers:\n- id: ubuntu\n  label: Replacement VM\n  os: linux\n  transport:\n    kind: ssh\n    host: replacement-vm\n    key: /keys/id\n",
                ),
                None,
                None,
            ),
            (
                "hostname-override",
                None,
                Some(
                    r#"{"ubuntu":{"label":"Replacement VM","os":"linux","sshAlias":"ubuntu-vm","transport":{"kind":"ssh","host":"replacement-vm","key":"/keys/id"}}}"#,
                ),
                None,
            ),
            (
                "ipv6-unbracketed",
                None,
                Some(r#"{"ubuntu":{"label":"Ubuntu","os":"linux","sshAlias":"2001:db8::1"}}"#),
                None,
            ),
            (
                "ipv6-bracketed",
                None,
                Some(r#"{"ubuntu":{"label":"Ubuntu","os":"linux","sshAlias":"[::1]"}}"#),
                None,
            ),
            (
                "renewal-mismatch",
                None,
                Some(
                    r#"{"ubuntu":{"label":"Replacement VM","os":"linux","sshAlias":"replacement-vm"}}"#,
                ),
                Some(r#"{"hosts":[{"name":"ubuntu","os":"linux","ssh":"ubuntu-vm"}]}"#),
            ),
        ];

        for (label, config_yaml, computers_json, renew_json) in cases {
            let dir = tempfile::tempdir().unwrap();
            if let Some(yaml) = config_yaml {
                fs::write(dir.path().join("config.yaml"), yaml).unwrap();
            }
            if let Some(comp) = computers_json {
                fs::write(dir.path().join("computers.json"), comp).unwrap();
            }
            if let Some(renew) = renew_json {
                fs::create_dir_all(dir.path().join("claude-renew")).unwrap();
                fs::write(dir.path().join("claude-renew/config.json"), renew).unwrap();
            }
            let asks = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let counter = asks.clone();
            let mut producer =
                Producer::new(dir.path().to_path_buf(), owners.clone()).with_home(None);
            producer.dashboard_computer_fixture = Some(None);
            producer.ask_fixture = Some(Arc::new(move |_, _, _, _| {
                counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(json!({"version":1,"action":"inventory","candidates":[]}))
            }));
            let rows = producer
                .codex_rows(
                    profiles(),
                    &HashMap::new(),
                    now,
                    codex_instances::Mode::Instance(pins()),
                )
                .await;
            assert_eq!(rows.len(), 1, "{label}");
            assert_eq!(rows[0]["status"], "unavailable", "{label}: {}", rows[0]);
            assert_eq!(
                asks.load(std::sync::atomic::Ordering::SeqCst),
                0,
                "{label}: refused off-host route must make zero agent calls"
            );
            let msg = rows[0]["message"].as_str().unwrap_or("");
            assert!(
                !msg.is_empty() && msg != "The Codex logins on this computer could not be listed.",
                "{label}: usage must report the plain route refusal reason, got {msg:?}"
            );
        }

        let ok_dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(ok_dir.path().join("claude-renew")).unwrap();
        fs::write(
            ok_dir.path().join("claude-renew/config.json"),
            r#"{"hosts":[{"name":"ubuntu","os":"linux","ssh":"ubuntu-vm"}]}"#,
        )
        .unwrap();
        let t3_candidate = json!({
            "locator": "1".repeat(64),
            "selectors": ["t3"],
            "identity": {"kind": "codex-principal-v1", "key": pin_id},
            "revision": "2".repeat(64),
            "email": "work@example.test",
            "plan": "pro"
        });
        let sample = json!({
            "provider": "codex",
            "platform": "ubuntu",
            "email": "work@example.test",
            "plan": "pro",
            "status": "ok",
            "sampledAt": "2026-11-29T14:00:00.000Z",
            "fetchedAt": "2026-11-29T14:00:00.000Z",
            "windows": [{
                "key": "five_hour",
                "label": "5-hour usage",
                "usedPercent": 12.0,
                "remainingPercent": 88.0,
                "resetAt": "2026-11-29T19:00:00.000Z",
                "windowMinutes": 300
            }]
        });
        let mut ok_prod = Producer::new(ok_dir.path().to_path_buf(), owners).with_home(None);
        ok_prod.dashboard_computer_fixture = Some(None);
        ok_prod.ask_fixture = Some(Arc::new(move |_, alias, verb, args| {
            assert_eq!(alias, Some("ubuntu"));
            if verb == "failover-inventory" {
                Ok(json!({"version":1,"action":"inventory","candidates":[t3_candidate]}))
            } else {
                Ok(json!({
                    "version": 1,
                    "action": "collect",
                    "candidate": args["candidate"],
                    "failureCode": null,
                    "sample": sample
                }))
            }
        }));
        let ok_rows = ok_prod
            .codex_rows(
                profiles(),
                &HashMap::new(),
                now,
                codex_instances::Mode::Instance(pins()),
            )
            .await;
        assert_eq!(ok_rows[0]["status"], "ok", "{}", ok_rows[0]);
    }

    #[tokio::test]
    async fn unpinned_codex_candidates_refuses_when_primary_is_incomplete_even_if_fallback_answers()
    {
        let dir = tempfile::tempdir().expect("fixture root");
        let ccs = dir.path().canonicalize().expect("canon").join("ccs");
        std::fs::create_dir_all(&ccs).expect("mkdir");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&ccs, std::fs::Permissions::from_mode(0o700)).expect("mode");
        }
        let computers = br#"{
            "nas-lab": {"label":"Nas lab", "os":"linux", "sshAlias":"nas-lab"}
        }"#;
        private_bytes(&ccs.join("computers.json"), computers);
        let sw = aac_files::login_rollback::Switch {
            version: 1,
            since: "2026-11-29T22:41:20Z".into(),
            codex: Some(std::collections::BTreeMap::from([(
                "work".into(),
                aac_files::login_rollback::CodexPin {
                    identity: "a".repeat(64),
                    email: "work@example.test".into(),
                },
            )])),
            claude_renewal_host: Some("ubuntu".into()),
        };
        private_bytes(
            &ccs.join("logins-step3.json"),
            &serde_json::to_vec_pretty(&sw).expect("encode switch"),
        );

        for primary_reply in [
            Err("transport fixture unavailable"),
            Ok(json!({
                "version": 1,
                "action": "inventory",
                "incompleteSelectors": ["t3"],
                "candidates": []
            })),
        ] {
            let mut producer = codex_fallback_producer(&ccs);
            producer.dashboard_computer_fixture = Some(Some("ubuntu"));
            let reply = primary_reply.clone();
            producer.ask_fixture = Some(Arc::new(move |_, alias, verb, _| {
                assert_eq!(verb, "failover-inventory");
                match alias {
                    None => reply.clone(),
                    Some("nas-lab") => Ok(json!({
                        "version": 1,
                        "action": "inventory",
                        "incompleteSelectors": [],
                        "candidates": []
                    })),
                    _ => panic!("unexpected host"),
                }
            }));
            assert_eq!(
                producer.unpinned_codex_candidates().await.unwrap_err(),
                "inventory_failed"
            );
        }
    }

    #[tokio::test]
    async fn unpinned_codex_candidates_surfaces_orphan_pin_for_repair() {
        let dir = tempfile::tempdir().expect("fixture root");
        let ccs = dir.path().canonicalize().expect("canon").join("ccs");
        std::fs::create_dir_all(&ccs).expect("mkdir");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&ccs, std::fs::Permissions::from_mode(0o700)).expect("mode");
        }
        let work_id = "a".repeat(64);
        let orphan_id = "b".repeat(64);
        let sw = aac_files::login_rollback::Switch {
            version: 1,
            since: "2026-11-29T22:41:20Z".into(),
            codex: Some(std::collections::BTreeMap::from([
                (
                    "work".into(),
                    aac_files::login_rollback::CodexPin {
                        identity: work_id.clone(),
                        email: "work@example.test".into(),
                    },
                ),
                (
                    "extra".into(),
                    aac_files::login_rollback::CodexPin {
                        identity: orphan_id.clone(),
                        email: "extra@example.test".into(),
                    },
                ),
            ])),
            claude_renewal_host: Some("ubuntu".into()),
        };
        private_bytes(
            &ccs.join("logins-step3.json"),
            &serde_json::to_vec_pretty(&sw).expect("encode switch"),
        );
        let mut reg = aac_files::codex_registry::Registry::empty();
        reg.create(
            "work",
            "2026-11-29T22:41:20Z",
            vec![(
                "email".into(),
                aac_files::codex_registry::Field::Str("work@example.test".into()),
            )],
        )
        .expect("create work");
        private_bytes(
            &ccs.join("codex-profiles.yaml"),
            aac_files::codex_registry::emit(&reg)
                .expect("emit registry")
                .as_bytes(),
        );

        let mut producer = codex_fallback_producer(&ccs);
        let wid = work_id.clone();
        let oid = orphan_id.clone();
        producer.set_test_codex_inventory_fixture(
            Some("ubuntu"),
            Arc::new(move |_, _, verb, _| {
                assert_eq!(verb, "failover-inventory");
                Ok(json!({
                    "version": 1,
                    "action": "inventory",
                    "incompleteSelectors": [],
                    "candidates": [
                        {
                            "locator": "1".repeat(64),
                            "selectors": ["t3"],
                            "identity": {"kind": "codex-principal-v1", "key": wid},
                            "revision": "c".repeat(64),
                            "email": "work@example.test",
                            "plan": "pro"
                        },
                        {
                            "locator": "2".repeat(64),
                            "selectors": ["t3"],
                            "identity": {"kind": "codex-principal-v1", "key": oid},
                            "revision": "d".repeat(64),
                            "email": "extra@example.test",
                            "plan": "pro"
                        }
                    ]
                }))
            }),
        );
        let listed = producer
            .unpinned_codex_candidates()
            .await
            .expect("orphan pin should be surfaced");
        assert_eq!(listed.candidates.len(), 1);
        assert_eq!(listed.candidates[0].identity, orphan_id);
        assert_eq!(listed.candidates[0].email, "extra@example.test");
        assert_eq!(listed.candidates[0].pinned_name.as_deref(), Some("extra"));
    }

    #[tokio::test]
    async fn instance_codex_rows_lists_pin_only_entries_as_unavailable_without_usage() {
        let dir = tempfile::tempdir().expect("fixture root");
        let ccs = dir.path().canonicalize().expect("canon").join("ccs");
        std::fs::create_dir_all(&ccs).expect("mkdir");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&ccs, std::fs::Permissions::from_mode(0o700)).expect("mode");
        }
        let pins = std::collections::BTreeMap::from([(
            "team".into(),
            aac_files::login_rollback::CodexPin {
                identity: "b".repeat(64),
                email: "team@example.test".into(),
            },
        )]);
        let producer = codex_fallback_producer(&ccs);
        let rows = producer
            .codex_rows(
                Vec::new(),
                &HashMap::new(),
                1_763_121_600_000,
                codex_instances::Mode::Instance(pins),
            )
            .await;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["id"], "codex:team");
        assert_eq!(rows[0]["label"], "team");
        assert_eq!(rows[0]["email"], "team@example.test");
        assert!(rows[0]["plan"].is_null());
        assert_eq!(rows[0]["status"], "unavailable");
        assert_eq!(rows[0]["windows"], json!([]));
        assert!(rows[0]["fetchedAt"].is_null());
        assert!(rows[0]["sampledAt"].is_null());
        assert_eq!(rows[0]["capabilities"]["codexProfile"], "team");
        assert!(
            rows[0]["message"]
                .as_str()
                .expect("message")
                .contains("Pinned in step 3 but missing from the profile list")
        );
    }
}
