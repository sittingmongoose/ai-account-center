use super::{
    Job, RETIRED_APP_UPDATE, RETIRED_SINCE_RELEASE_77, SINCE_RELEASE_77, SINCE_RELEASE_80, clock,
    expected_results, host_progress, hosts,
    lease::{self, Activity, Lease},
    rows,
};
use aac_core::{Cause, Failure, sha256_hex};
use aac_files::{
    BackupClass, Class, OwnedStore, Registry, StoreSpec,
    presence::Presence,
    read::{self, Read, ReadPolicy},
};
use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, path::Path};

const LEGACY: &str = "dashboard-job.json";
const EXPANDED: &str = "dashboard-job-expanded.json";
const LEGACY_CAP: usize = 65_536;
const EXPANDED_CAP: usize = 1024 * 1024;

pub(super) struct Writer {
    legacy: OwnedStore,
    expanded: OwnedStore,
    job_id: String,
    _marker: Presence,
}

impl Writer {
    pub(super) fn claim(root: &Path, job_id: &str) -> Result<Self, Failure> {
        let mut registry = Registry::default();
        for (name, cap) in [(LEGACY, LEGACY_CAP), (EXPANDED, EXPANDED_CAP)] {
            registry.register(StoreSpec {
                path: name.into(),
                class: Class::State,
                mode: 0o600,
                max_size: cap,
                owner: "app-updates".into(),
                schema: "dashboard-app-updates-v1".into(),
                backup: BackupClass::Snapshot,
            })?;
        }
        let legacy = registry.claim(root, Path::new(LEGACY), "app-updates")?;
        let expanded = registry.claim(root, Path::new(EXPANDED), "app-updates")?;
        Ok(Self {
            legacy,
            expanded,
            job_id: job_id.to_owned(),
            _marker: lease::claim(root, job_id)?,
        })
    }

    pub(super) fn save(&self, job: &Job) -> Result<(), Failure> {
        self.save_before_projection(job, || {})
    }

    pub(super) fn save_before_projection(
        &self,
        job: &Job,
        before_projection: impl FnOnce(),
    ) -> Result<(), Failure> {
        if self.job_id != job.id {
            return Err(damaged());
        }
        let mut recorded = job.clone();
        let mut scope = job.scope.clone().unwrap_or_else(|| {
            let all: BTreeMap<_, _> = hosts().map(|host| (host.id, job.apps(host))).collect();
            all.into_iter()
                .map(|(host, apps)| (host.into(), json!(apps)))
                .collect()
        });
        for row in &job.results {
            if row["appId"] == RETIRED_APP_UPDATE
                && let Some(host) = row["platform"].as_str()
                && scope.contains_key(host)
            {
                remember_scoped_result(&mut scope, host, RETIRED_APP_UPDATE);
            }
        }
        let full_scope = if job.scope.is_none() {
            Some(json!(scope))
        } else {
            recorded.expected_results = Some(scope_size(&scope));
            recorded.scope = Some(scope);
            None
        };
        let mut projected = json!({"job": legacy_projection(&recorded)});
        if let Some(scope) = &recorded.scope {
            projected["retryScope"] = json!(scope);
        } else if let Some(scope) = &full_scope {
            projected["fullScope"] = scope.clone();
        }
        let encode = |value: &Value| serde_json::to_vec(value).map_err(|_| damaged());
        let mut bytes = encode(&projected)?;
        if bytes.len() > LEGACY_CAP {
            bytes = encode(&json!({"job": projected["job"]}))?;
        }
        let previous = self.legacy.read().ok().and_then(|bytes| {
            let saved: Value = serde_json::from_slice(&bytes).ok()?;
            (saved["job"]["id"] == job.id && saved["job"]["startedAt"] == job.started_at)
                .then(|| sha256_hex(&bytes))
        });
        let expanded = encode(&json!({
            "legacyDigest": sha256_hex(&bytes),
            "previousLegacyDigest": previous,
            "fullScope": full_scope,
            "job": release_76_view(&recorded),
            RELEASE_77: {"job": release_77_view(&recorded)},
            RELEASE_80: {"job": recorded},
        }))?;
        if bytes.len() > LEGACY_CAP || expanded.len() > EXPANDED_CAP {
            return Err(Failure::new(
                Cause::OutputTooLarge,
                "app update journal exceeds its cap",
            ));
        }
        let write_projection = || {
            before_projection();
            self.legacy.write(&bytes)
        };
        if previous.is_some() {
            self.expanded.write(&expanded)?;
            write_projection()
        } else {
            write_projection()?;
            self.expanded.write(&expanded)
        }
    }
}

fn legacy_projection(job: &Job) -> Job {
    let mut legacy = job.clone();
    legacy.results = job
        .results
        .iter()
        .filter(|row| {
            hosts().any(|host| host.legacy && row["platform"] == host.id)
                && row["appId"]
                    .as_str()
                    .is_some_and(|app| app == RETIRED_APP_UPDATE || legacy_projection_app(app))
        })
        .map(rows::legacy_row)
        .collect();
    if let Some(hosts_map) = legacy.hosts.as_mut() {
        hosts_map.retain(|id, _| hosts().any(|host| host.id == id && host.legacy));
        for value in hosts_map.values_mut() {
            if value["currentApp"]
                .as_str()
                .is_some_and(|app| !rows::legacy(app))
            {
                value["currentApp"] = Value::Null;
                value["phase"] = Value::Null;
                value["phaseSince"] = Value::Null;
            }
        }
    }
    legacy.active_platform = legacy
        .active_platform
        .filter(|id| hosts().any(|host| host.id == id && host.legacy));
    let legacy_count = match legacy.scope.as_mut() {
        Some(scope) => {
            retain_legacy_scope(scope);
            let count = active_scope_size(scope);
            if scope.is_empty() {
                legacy.scope = None;
            }
            count
        }
        None => {
            hosts().filter(|host| host.legacy).count()
                * rows::app_ids().filter(|app| rows::legacy(app)).count()
        }
    };
    legacy.expected_results = job.expected_results.map(|n| n.min(legacy_count));
    legacy
}

const RELEASE_77: &str = "release77";
const RELEASE_80: &str = "release80";

fn legacy_projection_app(app: &str) -> bool {
    rows::legacy(app) && rows::app_known(app)
}

fn retain_legacy_scope(scope: &mut Map<String, Value>) {
    scope.retain(|id, apps| {
        hosts().any(|host| host.id == id && host.legacy)
            && apps.as_array_mut().is_some_and(|apps| {
                apps.retain(|app| app.as_str().is_some_and(legacy_projection_app));
                !apps.is_empty()
            })
    });
}

fn scope_size(scope: &Map<String, Value>) -> usize {
    scope
        .values()
        .filter_map(Value::as_array)
        .map(Vec::len)
        .sum()
}

fn active_scope_size(scope: &Map<String, Value>) -> usize {
    scope
        .values()
        .filter_map(Value::as_array)
        .flatten()
        .filter(|app| app.as_str().is_some_and(rows::app_known))
        .count()
}

fn release_76_view(job: &Job) -> Job {
    view_without(job, &[SINCE_RELEASE_77, SINCE_RELEASE_80])
}

fn release_77_view(job: &Job) -> Job {
    view_without(job, &[SINCE_RELEASE_80])
}

fn view_without(job: &Job, excluded: &[&[&str]]) -> Job {
    let newer = |app: &str| excluded.iter().any(|apps| apps.contains(&app));
    let mut view = job.clone();
    view.results
        .retain(|row| row["appId"].as_str().is_none_or(|app| !newer(app)));
    if let Some(hosts_map) = view.hosts.as_mut() {
        for value in hosts_map.values_mut() {
            if value["currentApp"].as_str().is_some_and(newer) {
                value["currentApp"] = Value::Null;
            }
        }
    }
    if let Some(scope) = view.scope.as_mut() {
        for apps in scope.values_mut() {
            if let Some(list) = apps.as_array_mut() {
                list.retain(|app| app.as_str().is_some_and(|app| !newer(app)));
            }
        }
        scope.retain(|_, apps| apps.as_array().is_some_and(|apps| !apps.is_empty()));
        let remaining = scope_size(scope);
        view.expected_results = Some(remaining);
        if scope.is_empty() {
            view.scope = None;
            view.hosts = Some(Map::new());
            view.active_platform = None;
        } else if let Some(hosts_map) = view.hosts.as_mut() {
            hosts_map.retain(|id, _| scope.contains_key(id));
        }
    }
    view
}

#[derive(PartialEq, Eq)]
enum Checkpoint {
    Bytes(Vec<u8>),
    Missing,
    Unreadable,
}

impl Checkpoint {
    fn read(root: &Path, name: &str, cap: usize) -> Self {
        match read::read(&root.join(name), &ReadPolicy::capped(cap as u64)) {
            Read::Bytes(bytes, _) => Self::Bytes(bytes),
            Read::Absent => Self::Missing,
            _ => Self::Unreadable,
        }
    }

    fn json(&self) -> Option<Value> {
        let Self::Bytes(bytes) = self else {
            return None;
        };
        serde_json::from_slice(bytes).ok()
    }

    fn digest(&self) -> Option<String> {
        let Self::Bytes(bytes) = self else {
            return None;
        };
        Some(sha256_hex(bytes))
    }
}

#[derive(PartialEq, Eq)]
struct Journal {
    legacy: Checkpoint,
    expanded: Checkpoint,
}

impl Journal {
    fn read(root: &Path) -> Self {
        Self {
            legacy: Checkpoint::read(root, LEGACY, LEGACY_CAP),
            expanded: Checkpoint::read(root, EXPANDED, EXPANDED_CAP),
        }
    }

    fn decode(&self) -> Option<(Job, bool)> {
        let legacy = self.legacy.json();
        if let Some(expanded) = self.expanded.json()
            && let Some(digest) = valid_digest(&expanded["legacyDigest"])
        {
            let observed_digest = self.legacy.digest();
            let matched =
                observed_digest.as_deref() == Some(digest) || self.legacy == Checkpoint::Missing;
            let ahead = observed_digest.as_deref().is_some_and(|observed| {
                Some(observed) == valid_digest(&expanded["previousLegacyDigest"])
            });
            if let Some((job, recorded)) = decode_expanded(expanded) {
                if matched {
                    return Some((job, recorded));
                }
                if let Some(legacy) = legacy.as_ref()
                    && legacy["job"]["id"] == job.id
                    && date(&legacy["job"]["startedAt"]).as_deref() == Some(&job.started_at)
                {
                    if ahead {
                        return Some((job, recorded));
                    }
                    if let Some((newer, _)) = decode(legacy.clone(), Origin::Legacy) {
                        return Some((merge_checkpoints(job, newer), true));
                    }
                }
            }
        }
        legacy.and_then(|saved| decode(saved, Origin::Legacy))
    }
}

fn valid_digest(value: &Value) -> Option<&str> {
    value.as_str().filter(|digest| {
        digest.len() == 64
            && digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

fn decode_expanded(expanded: Value) -> Option<(Job, bool)> {
    let id = expanded["job"]["id"].clone();
    let tier = |key: &str, origin: Origin| {
        expanded
            .get(key)
            .filter(|newer| newer["job"]["id"] == id)
            .and_then(|newer| {
                let recovered = expanded
                    .get("fullScope")
                    .filter(|scope| !scope.is_null())
                    .and_then(|scope| {
                        let mut with_scope = newer.clone();
                        with_scope["fullScope"] = scope.clone();
                        decode(with_scope, origin)
                    });
                recovered.or_else(|| decode(newer.clone(), origin))
            })
    };
    tier(RELEASE_80, Origin::Release80)
        .or_else(|| tier(RELEASE_77, Origin::Release77))
        .or_else(|| decode(expanded, Origin::Release76))
}

fn merge_checkpoints(mut full: Job, newer: Job) -> Job {
    full.state = newer.state;
    full.finished_at = newer.finished_at;
    full.cancel_requested = newer.cancel_requested;
    full.hosts = newer.hosts.map(|mut projected| {
        projected.retain(|host, _| {
            hosts().any(|candidate| candidate.id == host && full.in_scope(candidate))
        });
        let mut known = full.hosts.take().unwrap_or_default();
        known.extend(projected);
        known
    });
    if full.running() {
        full.refresh_active();
    } else {
        full.active_platform = None;
    }

    for row in newer.results {
        let Some(host) = hosts().find(|host| row["platform"] == host.id) else {
            continue;
        };
        let Some(app) = row["appId"].as_str() else {
            continue;
        };
        if let Some(index) = full.has(host, app) {
            if rows::legacy_row(&full.results[index]) != rows::legacy_row(&row) {
                full.results[index] = row;
            }
        } else {
            if app != RETIRED_APP_UPDATE
                && let Some(scope) = full.scope.as_mut()
            {
                remember_scoped_result(scope, host.id, app);
            }
            full.results.push(row);
        }
    }
    full.expected_results = Some(
        full.scope
            .as_ref()
            .map_or_else(expected_results, active_scope_size),
    );
    full
}

pub(super) fn load(root: &Path) -> Option<Job> {
    load_with_checkpoint(root, || {})
}

pub(super) fn load_with_checkpoint(root: &Path, mut checkpoint: impl FnMut()) -> Option<Job> {
    for _ in 0..3 {
        let before = Lease::read(root);
        let journal = Journal::read(root);
        checkpoint();
        let after = Lease::read(root);
        if before != after {
            continue;
        }
        let (mut job, has_recorded_scope) = journal.decode()?;
        let activity = after.activity(&job);
        if activity != Activity::Active && Journal::read(root) != journal {
            continue;
        }
        let interrupted = match activity {
            Activity::Gone => job.running(),
            Activity::Uncertain if job.running() => return None,
            _ => false,
        };
        if interrupted {
            job.state = "failed".into();
            job.finished_at = Some(clock());
            job.active_platform = None;
            job.hosts = None;
        }
        if interrupted || (has_recorded_scope && !job.running()) {
            for host in hosts() {
                if job.in_scope(host) {
                    job.fill(host, "unknown", "host_unknown");
                }
            }
        }
        return Some(job);
    }
    None
}

#[derive(Clone, Copy, PartialEq)]
enum Origin {
    Release80,
    Release77,
    Release76,
    Legacy,
}

fn release_76_scope(raw: &Value, origin: Origin) -> Option<Map<String, Value>> {
    let legacy = origin == Origin::Legacy;
    let saved_hosts = raw["hosts"].as_object();
    let apps = json!(
        rows::app_ids()
            .filter(|app| {
                !SINCE_RELEASE_77.contains(app)
                    && !SINCE_RELEASE_80.contains(app)
                    && (!legacy || rows::legacy(app))
            })
            .chain((!legacy).then_some(RETIRED_APP_UPDATE))
            .collect::<Vec<_>>()
    );
    let scope: Map<_, _> = hosts()
        .filter(|host| {
            !legacy || (host.legacy && saved_hosts.is_some_and(|saved| saved.contains_key(host.id)))
        })
        .map(|host| (host.id.to_owned(), apps.clone()))
        .collect();
    if legacy && scope.is_empty() {
        return None;
    }
    Some(scope)
}

fn decode(saved: Value, origin: Origin) -> Option<(Job, bool)> {
    let raw = &saved["job"];
    let id = raw["id"].as_str()?;
    let state = raw["state"].as_str()?;
    if id.len() != 36
        || !id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
        || !matches!(state, "running" | "completed" | "failed")
    {
        return None;
    }
    let started_at = date(&raw["startedAt"])?;
    let full_scope = saved
        .get("fullScope")
        .filter(|_| origin != Origin::Release76);
    let retry_scope = saved.get("retryScope").filter(|_| origin == Origin::Legacy);
    let has_recorded_scope =
        origin == Origin::Legacy && (full_scope.is_some() || retry_scope.is_some());
    let empty = raw["expectedResults"].as_u64() == Some(0)
        && raw["results"].as_array().is_some_and(Vec::is_empty);
    let (mut scope, retired, recovered) = match (raw.get("scope"), full_scope, retry_scope) {
        (Some(value), None, None) => {
            let (scope, retired) = decode_scope(value)?;
            (Some(scope), retired, false)
        }
        (None, Some(value), None) => {
            let (scope, retired) = decode_scope(value)?;
            (Some(scope), retired, true)
        }
        (projected, None, Some(value)) => {
            let (scope, retired) = decode_scope(value)?;
            let mut legacy = scope.clone();
            retain_legacy_scope(&mut legacy);
            let legacy = (!legacy.is_empty()).then_some(Value::Object(legacy));
            if projected != legacy.as_ref() {
                return None;
            }
            (Some(scope), retired, true)
        }
        (None, None, None) if empty => (Some(Map::new()), 0, false),
        (None, None, None) if matches!(origin, Origin::Release77 | Origin::Release80) => {
            (None, 0, false)
        }
        (None, None, None) => (Some(release_76_scope(raw, origin)?), 0, true),
        _ => return None,
    };
    let raw_results = raw["results"]
        .as_array()
        .filter(|rows| rows.len() <= expected_results() + hosts().count())?;
    let mut results = Vec::new();
    for row in raw_results {
        let Some(host) = hosts().find(|host| row["platform"] == host.id) else {
            continue;
        };
        let Some(app) = row["appId"].as_str().filter(|app| rows::recorded_app(app)) else {
            continue;
        };
        if let Some(scope) = scope.as_mut()
            && !scope_owns(scope, host.id, app)
            && !(app == RETIRED_APP_UPDATE && scope.contains_key(host.id))
        {
            if full_scope.is_none() {
                continue;
            }
            remember_scoped_result(scope, host.id, app);
        }
        if !results
            .iter()
            .any(|saved: &Value| saved["platform"] == host.id && saved["appId"] == app)
        {
            results.push(rows::restore(host, app, row));
        }
    }
    let catalog_results = expected_results();
    let scoped_results = scope.as_ref().map_or(catalog_results, active_scope_size);
    let active_results = results
        .iter()
        .filter(|row| row["appId"] != RETIRED_APP_UPDATE)
        .count();
    let recorded_catalog = scope
        .as_ref()
        .map_or(catalog_results + hosts().count(), scope_size);
    let expected_results = if retired > 0 || recovered {
        Some(scoped_results)
    } else {
        raw["expectedResults"]
            .as_u64()
            .map(|count| count as usize)
            .filter(|count| *count >= active_results && *count <= recorded_catalog)
            .map(|count| count.min(scoped_results))
    };
    let owns_host = |host: &super::Host| {
        scope
            .as_ref()
            .is_none_or(|scope| scope.contains_key(host.id))
    };
    let hosts_map = match &raw["hosts"] {
        Value::Null => None,
        Value::Object(saved) => {
            let mut map = Map::new();
            for host in hosts().filter(owns_host) {
                let progress = match saved.get(host.id) {
                    Some(state) => restore_progress(state),
                    None if has_recorded_scope && !host.legacy => host_progress("waiting"),
                    None => return None,
                };
                map.insert(host.id.to_owned(), progress);
            }
            Some(map)
        }
        _ => return None,
    };
    let active_platform = hosts()
        .filter(owns_host)
        .find(|host| raw["activePlatform"] == host.id)
        .map(|host| host.id.into());
    let scope =
        if matches!(origin, Origin::Release77 | Origin::Release80)
            && full_scope.is_some()
            && scoped_results == catalog_results
        {
            None
        } else {
            scope.map(|mut active| {
                active.retain(|_, apps| {
                    apps.as_array_mut().is_some_and(|apps| {
                        apps.retain(|app| app != RETIRED_APP_UPDATE);
                        !apps.is_empty()
                    })
                });
                active
            })
        };
    let job = Job {
        id: id.into(),
        state: state.into(),
        started_at,
        finished_at: date(&raw["finishedAt"]),
        active_platform,
        hosts: hosts_map,
        cancel_requested: raw["cancelRequested"] == true,
        results,
        expected_results,
        scope,
        newer_agents: Default::default(),
        vibe_agents: Default::default(),
    };
    Some((job, has_recorded_scope))
}

fn restore_progress(state: &Value) -> Value {
    match state["state"].as_str() {
        Some("done") => host_progress("done"),
        Some("running") => {
            let app = state["currentApp"]
                .as_str()
                .filter(|app| rows::app_known(app));
            let phase = state["phase"]
                .as_str()
                .filter(|phase| ["checking", "updating", "downloading"].contains(phase));
            json!({"state":"running","currentApp":app,"phase":phase,"phaseSince":date(&state["phaseSince"])})
        }
        _ => host_progress("waiting"),
    }
}

fn decode_scope(value: &Value) -> Option<(Map<String, Value>, usize)> {
    let saved = value.as_object().filter(|saved| !saved.is_empty())?;
    let mut scope = Map::new();
    let mut retired = 0;
    for (id, apps) in saved {
        let host = hosts().find(|host| host.id == id)?;
        let apps = apps.as_array()?;
        if apps.is_empty()
            || apps.len() > rows::app_ids().count() + RETIRED_SINCE_RELEASE_77.len() + 1
        {
            return None;
        }
        let mut kept = Vec::with_capacity(apps.len());
        let mut dropped: Vec<&str> = Vec::new();
        for app in apps {
            let app = app.as_str()?;
            if RETIRED_SINCE_RELEASE_77.contains(&app) {
                if dropped.contains(&app) {
                    return None;
                }
                dropped.push(app);
                continue;
            }
            let app = Some(app).filter(|app| rows::recorded_app(app))?;
            if kept.iter().any(|saved: &String| saved.as_str() == app) {
                return None;
            }
            kept.push(app.to_owned());
        }
        retired += dropped.len();
        if !kept.is_empty() {
            scope.insert(host.id.to_owned(), json!(kept));
        }
    }
    Some((scope, retired))
}

fn remember_scoped_result(scope: &mut Map<String, Value>, host: &str, app: &str) {
    let apps = scope.entry(host).or_insert_with(|| json!([]));
    if let Some(apps) = apps.as_array_mut()
        && !apps.iter().any(|saved| saved == app)
    {
        apps.push(json!(app));
    }
}

fn scope_owns(scope: &Map<String, Value>, host: &str, app: &str) -> bool {
    scope
        .get(host)
        .and_then(Value::as_array)
        .is_some_and(|apps| apps.iter().any(|saved| saved.as_str() == Some(app)))
}

fn date(value: &Value) -> Option<String> {
    chrono::DateTime::parse_from_rfc3339(value.as_str().filter(|v| v.len() <= 40)?)
        .ok()
        .map(|time| {
            time.with_timezone(&chrono::Utc)
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
        })
}

fn damaged() -> Failure {
    Failure::new(Cause::Damaged, "app update journal could not be encoded")
}
