use super::{
    Job, RETIRED_SINCE_RELEASE_77, SINCE_RELEASE_77, clock, expected_results, host_progress, hosts,
    rows,
};
use aac_core::{Cause, Failure, sha256_hex};
use aac_files::{
    BackupClass, Class, OwnedStore, Registry, StoreSpec,
    presence::{self, Presence},
    read::{self, Read, ReadPolicy},
};
use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, path::Path, time::Duration};

const LEGACY: &str = "dashboard-job.json";
const EXPANDED: &str = "dashboard-job-expanded.json";
const LEGACY_CAP: usize = 65_536;
const EXPANDED_CAP: usize = 1024 * 1024;

pub(super) struct Writer {
    legacy: OwnedStore,
    expanded: OwnedStore,
    _marker: Presence,
}

impl Writer {
    pub(super) fn claim(root: &Path) -> Result<Self, Failure> {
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
        let restart = root.join("t3-restart.lock");
        if alive(&restart)? {
            return Err(busy());
        }
        let lock = root.join("dashboard-update.lock");
        let pid = std::process::id();
        let bytes = serde_json::to_vec(&json!({"pid":pid,"identity":identity(pid)}))
            .map_err(|_| damaged())?;
        let marker = match Presence::claim(&lock, &bytes) {
            Ok(marker) => marker,
            Err(error) if error.cause == Cause::Busy => {
                let observed = presence::observe(&lock)?;
                if let Some(observed) = observed {
                    if current(&observed) {
                        return Err(busy());
                    }
                    presence::remove_observed(&lock, &observed)?;
                }
                Presence::claim(&lock, &bytes)?
            }
            Err(error) => return Err(error),
        };
        if alive(&restart)? {
            return Err(busy());
        }
        Ok(Self {
            legacy,
            expanded,
            _marker: marker,
        })
    }

    pub(super) fn save(&self, job: &Job) -> Result<(), Failure> {
        let mut legacy = job.clone();
        legacy.results = job
            .results
            .iter()
            .filter(|row| {
                hosts().any(|host| host.legacy && row["platform"] == host.id)
                    && row["appId"].as_str().is_some_and(rows::legacy)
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
                let count = scope_size(scope);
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
        let mut projected = json!({"job": legacy});
        if let Some(scope) = &job.scope {
            projected["retryScope"] = json!(scope);
        } else {
            let scope: BTreeMap<_, _> = hosts().map(|host| (host.id, job.apps(host))).collect();
            projected["fullScope"] = json!(scope);
        }
        let bytes = serde_json::to_vec(&projected).map_err(|_| damaged())?;
        let expanded = serde_json::to_vec(&json!({
            "legacyDigest": sha256_hex(&bytes),
            "job": release_76_view(job),
            RELEASE_77: {"job": job},
        }))
        .map_err(|_| damaged())?;
        self.legacy.write(&bytes)?;
        self.expanded.write(&expanded)
    }
}

const RELEASE_77: &str = "release77";

fn retain_legacy_scope(scope: &mut Map<String, Value>) {
    scope.retain(|id, apps| {
        hosts().any(|host| host.id == id && host.legacy)
            && apps.as_array_mut().is_some_and(|apps| {
                apps.retain(|app| {
                    app.as_str()
                        .is_some_and(|app| rows::legacy(app) && rows::app_known(app))
                });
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

fn release_76_view(job: &Job) -> Job {
    let newer = |app: &str| SINCE_RELEASE_77.contains(&app);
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

fn read_bytes(root: &Path, name: &str, cap: usize) -> Option<Vec<u8>> {
    let Read::Bytes(bytes, _) = read::read(&root.join(name), &ReadPolicy::capped(cap as u64))
    else {
        return None;
    };
    Some(bytes)
}

pub(super) fn load(root: &Path) -> Option<Job> {
    load_with_checkpoint(root, || {})
}

pub(super) fn load_with_checkpoint(root: &Path, checkpoint: impl FnOnce()) -> Option<Job> {
    let old = read_bytes(root, LEGACY, LEGACY_CAP);
    let expanded = read_bytes(root, EXPANDED, EXPANDED_CAP)
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .filter(|expanded| {
            let Some(digest) = expanded["legacyDigest"].as_str().filter(|digest| {
                digest.len() == 64
                    && digest
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            }) else {
                return false;
            };
            match &old {
                Some(old) => digest == sha256_hex(old),
                None => root
                    .join(LEGACY)
                    .symlink_metadata()
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound),
            }
        });
    let (mut job, has_recorded_scope) = expanded
        .and_then(|expanded| {
            let id = expanded["job"]["id"].clone();
            expanded
                .get(RELEASE_77)
                .cloned()
                .filter(|newer| newer["job"]["id"] == id)
                .and_then(|newer| decode(newer, Origin::Release77))
                .or_else(|| decode(expanded, Origin::Release76))
        })
        .or_else(|| {
            old.and_then(|raw| serde_json::from_slice(&raw).ok())
                .and_then(|saved| decode(saved, Origin::Legacy))
        })?;
    checkpoint();
    let interrupted = job.running() && !alive(&root.join("dashboard-update.lock")).unwrap_or(true);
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
    Some(job)
}

#[derive(Clone, Copy, PartialEq)]
enum Origin {
    Release77,
    Release76,
    Legacy,
}

fn release_76_scope(raw: &Value, origin: Origin) -> Option<Map<String, Value>> {
    let legacy = origin == Origin::Legacy;
    let saved_hosts = raw["hosts"].as_object();
    let apps = json!(
        rows::app_ids()
            .filter(|app| !SINCE_RELEASE_77.contains(app) && (!legacy || rows::legacy(app)))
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
    let full_scope = saved.get("fullScope").filter(|_| origin == Origin::Legacy);
    let retry_scope = saved.get("retryScope").filter(|_| origin == Origin::Legacy);
    let has_recorded_scope = full_scope.is_some() || retry_scope.is_some();
    let empty = raw["expectedResults"].as_u64() == Some(0)
        && raw["results"].as_array().is_some_and(Vec::is_empty);
    let (scope, retired, recovered) = match (raw.get("scope"), full_scope, retry_scope) {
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
        (None, None, None) if origin == Origin::Release77 => (None, 0, false),
        (None, None, None) => (Some(release_76_scope(raw, origin)?), 0, true),
        _ => return None,
    };
    let raw_results = raw["results"]
        .as_array()
        .filter(|rows| rows.len() <= expected_results())?;
    let mut results = Vec::new();
    for row in raw_results {
        let Some(host) = hosts().find(|host| row["platform"] == host.id) else {
            continue;
        };
        let Some(app) = row["appId"].as_str().filter(|app| rows::app_known(app)) else {
            continue;
        };
        if scope
            .as_ref()
            .is_some_and(|scope| !scope_owns(scope, host.id, app))
        {
            continue;
        }
        results.push(rows::restore(host, app, row));
    }
    let scoped_results = scope.as_ref().map_or_else(expected_results, scope_size);
    let expected_results = if retired > 0 || recovered {
        Some(scoped_results)
    } else {
        raw["expectedResults"]
            .as_u64()
            .map(|count| count as usize)
            .filter(|count| {
                *count >= results.len() && *count <= expected_results() && *count <= scoped_results
            })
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
    let job = Job {
        id: id.into(),
        state: state.into(),
        started_at,
        finished_at: date(&raw["finishedAt"]),
        active_platform: hosts()
            .filter(owns_host)
            .find(|host| raw["activePlatform"] == host.id)
            .map(|host| host.id.into()),
        hosts: hosts_map,
        cancel_requested: raw["cancelRequested"] == true,
        results,
        expected_results,
        scope,
        newer_agents: Default::default(),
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
        if apps.is_empty() || apps.len() > rows::app_ids().count() + RETIRED_SINCE_RELEASE_77.len()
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
            let app = Some(app).filter(|app| rows::app_known(app))?;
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

fn busy() -> Failure {
    Failure::new(Cause::Busy, "app update lease already active")
}
fn damaged() -> Failure {
    Failure::new(Cause::Damaged, "app update journal could not be encoded")
}

fn alive(path: &Path) -> Result<bool, Failure> {
    Ok(presence::observe(path)?.as_ref().is_some_and(current))
}

fn current(observed: &presence::Observed) -> bool {
    let fresh = || {
        observed
            .modified
            .and_then(|time| time.elapsed().ok())
            .is_none_or(|age| age < Duration::from_secs(5))
    };
    let raw = observed
        .bytes
        .as_ref()
        .and_then(|raw| serde_json::from_slice::<Value>(raw).ok());
    let Some(raw) = raw else {
        return fresh();
    };
    let Some(pid) = raw["pid"]
        .as_u64()
        .and_then(|value| i32::try_from(value).ok())
        .filter(|pid| *pid > 0)
    else {
        return fresh();
    };
    if let Some(expected) = raw["identity"].as_str()
        && let Some(actual) = identity(pid as u32)
        && expected != actual
    {
        return false;
    }
    !aac_files::process::is_dead(pid as u32)
}

#[cfg(unix)]
fn identity(pid: u32) -> Option<String> {
    let bytes = aac_files::read_bounded(Path::new(&format!("/proc/{pid}/stat")), 16 * 1024).ok()?;
    let stat = std::str::from_utf8(&bytes).ok()?;
    let start = stat.rsplit_once(')')?.1.split_whitespace().nth(19)?;
    let boot = aac_files::read_bounded(Path::new("/proc/sys/kernel/random/boot_id"), 128).ok()?;
    let boot = std::str::from_utf8(&boot).ok()?.trim();
    (!boot.is_empty()).then(|| format!("{boot}:{start}"))
}

#[cfg(not(unix))]
fn identity(_pid: u32) -> Option<String> {
    None
}
