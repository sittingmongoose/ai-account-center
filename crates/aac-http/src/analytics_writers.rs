use crate::store_host::StoreHost;
use crate::usage_findings::{Judged, UsageFindings};
use aac_status::usage_findings::FindingKind;
use aac_store::activity;
use aac_store::collect::{self, Pricing, PricingResolution};
use aac_store::report::{self, Ingestor, OwnedReportArgs};
use aac_store::sampler::{self, BackfillSource};
use scan_answer::Answer;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

mod analytics_jsonl;
mod claude_contributions;
mod claude_mirrors;
mod experiment_roots;
mod experiment_signatures;
mod fixed_scanner;
mod history;
#[cfg(all(test, target_os = "linux"))]
mod isolated_child;
mod local_inventory;
#[cfg(all(test, feature = "memory-twin"))]
pub(crate) mod memory_twin;
mod migration;
#[cfg(test)]
mod r77_codexscan_tests;
#[cfg(test)]
mod r77_wincodex_tests;
#[cfg(test)]
mod r82_quiet_tests;
#[cfg(test)]
mod record_evidence_tests;
mod scan_answer;
mod scan_ledger;
mod scan_print;
mod scan_state;
#[cfg(test)]
mod whole_file_evidence_tests;
#[cfg(test)]
pub(crate) mod zai_fixture;
#[cfg(test)]
mod zai_seen_tests;

const TICK_MS: u64 = 15_000;
const FIRST_PASS_MS: u64 = 20_000;
const DAY: i64 = 86_400_000;
const CONVERGE_WINDOW_MS: i64 = 10 * 60_000;
const CONVERGE_INTERVAL_MS: i64 = 60_000;
const SCAN_DEADLINE_MS: u64 = 120_000;
const SCANNER_BUDGET_MS: u64 = 90_000;
const SCAN_MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_ARCHIVE_FILES: usize = 2000;
const MAX_ARCHIVE_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Default)]
struct WriterState {
    ingestor: Ingestor,
    states: Vec<Value>,
    fetched_at: i64,
    scanning_since: Option<i64>,
    generation: u64,
    experiments: Option<Arc<experiment_roots::Snapshot>>,
    live_revisions: history::LiveRevisions,
}

#[derive(Default)]
struct QuotaState {
    backfilled: bool,
    archives: Vec<(String, String)>,
    last_quota_ms: i64,
}

struct ResolverPricing {
    resolver: Mutex<aac_views::pricing::Resolver>,
    resolved: Mutex<HashMap<(String, Option<String>), PricingResolution>>,
}

impl ResolverPricing {
    fn new(ccs_dir: &Path) -> Self {
        ResolverPricing {
            resolver: Mutex::new(aac_views::pricing::Resolver::new(ccs_dir)),
            resolved: Mutex::new(HashMap::new()),
        }
    }
}

impl Pricing for ResolverPricing {
    fn resolve(&self, model: &str, provider: Option<&str>) -> PricingResolution {
        let key = (model.to_owned(), provider.map(str::to_owned));
        if let Some(found) = self
            .resolved
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&key)
        {
            return found.clone();
        }
        let mut resolver = self.resolver.lock().unwrap_or_else(|p| p.into_inner());
        let resolution = resolver.get_model_pricing_with_source(model, provider, None);
        let price = collect::price_of(&resolution.pricing.holdings_of_four());
        let found = PricingResolution {
            price,
            source: resolution.source.as_str().to_string(),
        };
        self.resolved
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(key, found.clone());
        found
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn archive_files(directory: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 3 || out.len() >= MAX_ARCHIVE_FILES {
        return;
    }
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if out.len() >= MAX_ARCHIVE_FILES {
            return;
        }
        let Ok(kind) = path.symlink_metadata().map(|meta| meta.file_type()) else {
            continue;
        };
        if kind.is_dir() {
            archive_files(&path, depth + 1, out);
        } else if kind.is_file() {
            out.push(path);
        }
    }
}

fn read_archive_file(root: &Path, file: &Path) -> Option<Vec<u8>> {
    use aac_files::read::{Ancestors, Read, ReadPolicy};
    let policy = ReadPolicy::capped(MAX_ARCHIVE_BYTES).ancestors(Ancestors::NoLinkBelow(root));
    let Read::Bytes(bytes, _) = aac_files::read::read(file, &policy) else {
        return None;
    };
    if file.extension().and_then(|e| e.to_str()) == Some("gz") {
        use std::io::Read;
        let decoder = flate2::read::GzDecoder::new(&bytes[..]);
        let mut out = Vec::new();
        decoder
            .take(MAX_ARCHIVE_BYTES + 1)
            .read_to_end(&mut out)
            .ok()?;
        if out.len() as u64 > MAX_ARCHIVE_BYTES {
            return None;
        }
        Some(out)
    } else {
        Some(bytes)
    }
}

fn backfill_sources(
    engine: &aac_store::engine::Engine,
    ccs_dir: &Path,
    staged: &[(String, String)],
) -> (Vec<BackfillSource>, u64) {
    let base = ccs_dir.join("account-analytics");
    let archive = base.join("archive");
    let mut files = Vec::new();
    if [&base, &archive].iter().all(|path| {
        path.symlink_metadata()
            .is_ok_and(|meta| meta.file_type().is_dir())
    }) {
        archive_files(&archive, 0, &mut files);
    }
    let mut sources = Vec::new();
    let mut unreadable = 0u64;
    for file in files {
        let Some(bytes) = read_archive_file(ccs_dir, &file) else {
            unreadable += 1;
            continue;
        };
        let Ok(text) = std::str::from_utf8(&bytes) else {
            unreadable += 1;
            continue;
        };
        let (records, parsed) = sampler::records_from_text(text);
        if !parsed {
            unreadable += 1;
            continue;
        }
        let rel = file
            .strip_prefix(&archive)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        sources.push(BackfillSource {
            label: format!("archive/{rel}"),
            sha256: sha256_hex(&bytes),
            records,
        });
    }
    for (key, digest) in staged {
        if engine
            .get_meta(&format!("ts:backfill:{digest}"))
            .is_ok_and(|receipt| receipt.is_some())
        {
            continue;
        }
        let Ok(Some(bytes)) = aac_store::analytics_cache::archived(engine, key) else {
            unreadable += 1;
            continue;
        };
        if sha256_hex(&bytes) != *digest {
            unreadable += 1;
            continue;
        }
        let (records, parsed) = std::str::from_utf8(&bytes)
            .map(sampler::records_from_text)
            .unwrap_or_default();
        if parsed {
            sources.push(BackfillSource {
                label: key
                    .trim_start_matches("legacy/account-analytics/")
                    .to_owned(),
                sha256: digest.clone(),
                records,
            });
        } else if key == migration::QUOTA {
            unreadable += 1;
        }
    }
    let mut seen = HashSet::new();
    sources.retain(|source| seen.insert(source.sha256.clone()));
    (sources, unreadable)
}

fn instant_ms(value: &Value) -> Option<i64> {
    match value {
        Value::String(text) => aac_num::ecma::parse_instant(text),
        Value::Number(number) => number.as_i64(),
        _ => None,
    }
}

fn zai_ambient_from_account(row: &Value) -> Option<aac_status::reset_zai::AmbientReading> {
    let sampled = row["sampledAt"]
        .as_str()
        .or_else(|| row["fetchedAt"].as_str())
        .and_then(aac_num::ecma::parse_instant)?;
    let mut windows = Vec::new();
    for window in row["windows"].as_array()? {
        let Some(key) = window["key"].as_str() else {
            continue;
        };
        windows.push(aac_status::reset_zai::AmbientWindow {
            key: key.to_owned(),
            used_pct: window["usedPercent"].as_f64(),
            reset_at_ms: instant_ms(&window["resetAt"]),
            expires_at_ms: instant_ms(&window["expiresAt"]),
            remaining: window["remaining"].as_f64(),
            limit: window["limit"].as_f64(),
        });
    }
    Some(aac_status::reset_zai::AmbientReading {
        sampled_at_ms: sampled,
        plan: row["plan"].as_str().map(str::to_owned),
        windows,
    })
}

static ZAI_STORAGE_REPORTED: std::sync::LazyLock<Mutex<HashSet<PathBuf>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashSet::new()));

pub(crate) fn warn_zai_storage_once(db: &Path, error: &str) {
    let Ok(mut reported) = ZAI_STORAGE_REPORTED.lock() else {
        return;
    };
    if reported.insert(db.to_path_buf()) {
        tracing::warn!(error, "Z.ai seen-use storage unavailable");
    }
}

pub(crate) fn detect_zai_uses(accounts: &[Value], ccs_dir: &Path) {
    let readings: Vec<(&str, aac_status::reset_zai::AmbientReading)> = accounts
        .iter()
        .filter(|row| {
            row["provider"].as_str() == Some("zai") && row["status"].as_str() == Some("ok")
        })
        .filter_map(|row| {
            let account = row["id"].as_str().filter(|id| id.starts_with("zai:"))?;
            Some((account, zai_ambient_from_account(row)?))
        })
        .collect();
    if readings.is_empty() {
        return;
    }
    let root = ccs_dir.join("account-usage");
    let dir = root.join("reset-claims");
    if !dir.is_dir() && std::fs::create_dir_all(&dir).is_ok() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700));
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        }
    }
    let db = dir.join("claims.sqlite");
    let mut store = match aac_status::reset::Store::open(&db) {
        Ok(store) => store,
        Err(error) => {
            warn_zai_storage_once(&db, error);
            return;
        }
    };
    for (account, reading) in &readings {
        if let Err(error) = store.observe_zai_reading(account, reading) {
            warn_zai_storage_once(&db, error);
        }
    }
}

fn quota_pass(
    engine: &aac_store::engine::Engine,
    snapshot: Option<&Value>,
    ccs_dir: &Path,
    state: &mut QuotaState,
    now: i64,
) {
    let dashboards: Vec<Value> = snapshot
        .and_then(|doc| doc["dashboards"].as_array())
        .into_iter()
        .flatten()
        .map(|entry| {
            entry
                .get("dashboard")
                .cloned()
                .unwrap_or_else(|| entry.clone())
        })
        .collect();
    let merged = sampler::merge_accounts(&dashboards);
    if merged.is_empty() {
        return;
    }
    if let Ok(staged) = aac_store::analytics_cache::archived_index(engine, migration::QUOTA)
        && (!state.backfilled || staged != state.archives)
    {
        let (sources, unreadable) = backfill_sources(engine, ccs_dir, &staged);
        let providers = sampler::providers_of(&merged);
        if sampler::backfill(engine, &sources, &providers, now, unreadable).is_ok() {
            state.backfilled = true;
            state.archives = staged;
        }
    }
    detect_zai_uses(&merged, ccs_dir);
    if sampler::record_sample(engine, &merged, now).is_ok() {
        state.last_quota_ms = now;
    }
}

fn quota_interval_ms(refresh_seconds: i64) -> i64 {
    let configured = refresh_seconds.saturating_mul(1000);
    configured.clamp(30_000, 3_600_000)
}

struct ReportFrame<'a> {
    window_from_ms: i64,
    now: i64,
    local_complete: &'a HashSet<String>,
    scanner_owned: &'a HashSet<String>,
}

#[derive(Default)]
struct Shaped {
    reports: std::collections::BTreeMap<usize, (aac_store::contract::Report, report::Remember)>,
    built: HashSet<usize>,
    refused: bool,
}

impl Shaped {
    fn build(
        frame: &ReportFrame<'_>,
        states: &[Value],
        indexes: Vec<usize>,
        local: HashMap<String, Vec<Value>>,
        remote: Vec<Value>,
    ) -> Vec<(usize, Value)> {
        if indexes.is_empty() {
            return Vec::new();
        }
        let sources: Vec<Value> = indexes.iter().map(|&index| states[index].clone()).collect();
        let reports = report::build_activity_reports_owned(OwnedReportArgs {
            local,
            remote,
            states: &sources,
            window_from_ms: frame.window_from_ms,
            now: frame.now,
            local_complete: frame.local_complete,
            scanner_owned: frame.scanner_owned,
        });
        indexes.into_iter().zip(reports).collect()
    }

    fn keep(&mut self, ingestor: &Ingestor, built: Vec<(usize, Value)>) {
        for (index, built) in built {
            self.built.insert(index);
            match serde_json::from_value::<aac_store::contract::Report>(built) {
                Ok(typed) => {
                    self.reports
                        .insert(index, ingestor.trim_scanner_report(typed));
                }
                Err(_) => self.refused = true,
            }
        }
    }

    fn keep_scanned<'h>(
        &mut self,
        frame: &ReportFrame<'_>,
        ingestor: &Ingestor,
        states: &[Value],
        start: usize,
        applied: Applied<'h>,
    ) -> Option<ClaudePart<'h>> {
        let Applied {
            claude,
            remote,
            grok,
            revised: _,
            judged: _,
        } = applied;
        let mut indexes = Self::computer_sources(states, start, frame.scanner_owned);
        indexes.retain(|index| !grok.contains_key(index));
        self.keep(
            ingestor,
            Self::build(frame, states, indexes, HashMap::new(), remote),
        );
        for (index, rows) in grok {
            self.built.insert(index);
            match report::build_scanner_report(
                &states[index],
                frame.window_from_ms,
                frame.now,
                rows,
            ) {
                Ok(report) => {
                    self.reports
                        .insert(index, ingestor.trim_scanner_report(report));
                }
                Err(_) => self.refused = true,
            }
        }
        claude
    }

    fn merge(&mut self, other: Shaped) {
        self.reports.extend(other.reports);
        self.built.extend(other.built);
        self.refused |= other.refused;
    }

    fn is_built(&self, index: usize) -> bool {
        self.built.contains(&index)
    }

    fn computer_sources(
        states: &[Value],
        start: usize,
        scanner_owned: &HashSet<String>,
    ) -> Vec<usize> {
        (start..states.len())
            .filter(|&index| {
                states[index]["tool"]
                    .as_str()
                    .is_some_and(|tool| tool != "claude" && scanner_owned.contains(tool))
            })
            .collect()
    }

    fn claude_sources(&self, states: &[Value], host: &str) -> Vec<usize> {
        (0..states.len())
            .filter(|&index| {
                !self.is_built(index)
                    && states[index]["tool"] == "claude"
                    && states[index]["host"].as_str() == Some(host)
            })
            .collect()
    }

    fn rest_sources(&self, states: &[Value]) -> Vec<usize> {
        (0..states.len())
            .filter(|&index| !self.is_built(index))
            .collect()
    }

    fn finish(self) -> Option<(Vec<aac_store::contract::Report>, Vec<report::Remember>)> {
        if self.refused {
            return None;
        }
        Some(self.reports.into_values().unzip())
    }
}

fn worker_entry(tool: &str, host: &str, worker: Value) -> Value {
    let mut entry = Map::new();
    entry.insert("tool".into(), json!(tool));
    entry.insert("host".into(), json!(host));
    entry.insert("data".into(), worker);
    Value::Object(entry)
}

enum ClaudePart<'h> {
    Saved {
        host: &'h str,
        state_index: usize,
        parts: scan_state::KeptParts,
    },
    Parked(claude_mirrors::Parked<'h>),
}

impl<'h> ClaudePart<'h> {
    fn state_index(&self) -> usize {
        match self {
            ClaudePart::Saved { state_index, .. } => *state_index,
            ClaudePart::Parked(parked) => parked.state_index(),
        }
    }

    fn read(
        &self,
        engine: &aac_store::engine::Engine,
    ) -> aac_store::error::Result<claude_mirrors::Part<'h>> {
        match self {
            ClaudePart::Saved {
                host,
                state_index,
                parts,
            } => {
                let (rows, sessions, identities) = scan_state::read_kept(engine, parts)?;
                Ok(claude_mirrors::Part {
                    host,
                    state_index: *state_index,
                    rows,
                    sessions,
                    identities,
                })
            }
            ClaudePart::Parked(parked) => parked.read(),
        }
    }

    fn restore(
        self,
        engine: &aac_store::engine::Engine,
    ) -> aac_store::error::Result<claude_mirrors::Part<'h>> {
        match self {
            ClaudePart::Parked(parked) => parked.restore(),
            saved => saved.read(engine),
        }
    }
}

fn shape_claude(
    engine: &aac_store::engine::Engine,
    parked: Vec<ClaudePart<'_>>,
    states: &mut [Value],
    pricing: &dyn Pricing,
    frame: &ReportFrame<'_>,
    shaped: &mut Shaped,
    ingestor: &Ingestor,
) {
    let indexes: Vec<usize> = parked.iter().map(ClaudePart::state_index).collect();
    let mut claude = Shaped::default();
    let result = (|| -> aac_store::error::Result<()> {
        let mut reconcile = claude_contributions::Reconcile::start(engine)?;
        let mut choice = claude_mirrors::Choice::new(states);
        for part in &parked {
            let part = part.read(engine)?;
            reconcile.part(engine, &part, frame.now, pricing)?;
            choice.observe(&part, states);
        }
        reconcile.finish(engine)?;
        let previous = claude_mirrors::load(engine, claude_mirrors::LIVE)?;
        let historical = claude_mirrors::load(engine, claude_mirrors::HISTORY)?;
        let owners = choice.owners(&previous, &historical);
        if owners != *previous {
            claude_mirrors::save(engine, claude_mirrors::LIVE, &owners)?;
        }
        for part in parked {
            let mut part = part.restore(engine)?;
            choice.keep(&owners, &mut part, states);
            scan_state::prune_claude_mirror_messages(engine, part.host, |name| {
                choice.keeps_mirror(&owners, part.host, name)
            })?;
            claude_contributions::remember(engine, &part, "live", frame.now, pricing)?;
            let group = shaped.claude_sources(states, part.host);
            let remote = vec![worker_entry(
                "claude",
                part.host,
                part.report_worker(frame.now, pricing),
            )];
            drop(part);
            let built = Shaped::build(frame, states, group, HashMap::new(), remote);
            claude.keep(ingestor, built);
        }
        Ok(())
    })();
    match result {
        Ok(()) => shaped.merge(claude),
        Err(error) => {
            tracing::warn!(
                code = error.code,
                "Claude mirror owners could not be updated"
            );
            for index in indexes {
                states[index]["state"] = json!("unreadable");
                states[index]["cause"] = json!("store_unavailable");
            }
        }
    }
}

struct PassClock {
    started_ms: i64,
    started: std::time::Instant,
}

impl PassClock {
    fn start(now: i64) -> Self {
        PassClock {
            started_ms: now,
            started: std::time::Instant::now(),
        }
    }

    fn finish(&self, state: &mut WriterState) {
        let elapsed = i64::try_from(self.started.elapsed().as_millis()).unwrap_or(i64::MAX);
        state.fetched_at = self.started_ms.saturating_add(elapsed);
    }
}

fn activity_due(state: &WriterState, now: i64, refresh_interval_ms: i64) -> bool {
    let interval = match state.scanning_since {
        Some(since) if now - since < CONVERGE_WINDOW_MS => {
            refresh_interval_ms.min(CONVERGE_INTERVAL_MS)
        }
        _ => refresh_interval_ms,
    };
    now - state.fetched_at >= interval
}

fn settle_lines(
    engine: &aac_store::engine::Engine,
    host: &str,
    kinds: &[String],
    now: i64,
) -> HashMap<String, u64> {
    const HOUR: i64 = 3_600_000;
    let Ok(mut lines) = activity::settled_before(engine, host) else {
        return HashMap::new();
    };
    let before_a_complete_read =
        (now.div_euclid(HOUR) - i64::from(activity::SETTLE_HOURS)).max(0) * HOUR;
    for kind in kinds {
        lines
            .entry(kind.clone())
            .or_insert(before_a_complete_read as u64);
    }
    lines
}

fn valid_scan_answer(answer: &Answer, kinds: &[String]) -> bool {
    if answer.version.as_u64() != Some(2) {
        return false;
    }
    if answer.reader["name"].as_str() != Some("aac-usage-scan") {
        return false;
    }
    let Some(answer_kinds) = answer.kinds.as_ref() else {
        return false;
    };
    let mut requested: Vec<&str> = kinds.iter().map(String::as_str).collect();
    requested.sort_unstable();
    requested.dedup();
    let mut answered: Vec<&str> = answer_kinds.keys().map(String::as_str).collect();
    answered.sort_unstable();
    requested == answered
}

fn extra_roots(preferences: Option<&Value>, host: &str) -> (Value, HashSet<&'static str>, bool) {
    let mut roots: Map<String, Value> = Map::new();
    let mut overflow = HashSet::new();
    let mut generic = false;
    for source in preferences
        .and_then(|prefs| prefs["usageLogSources"].as_array())
        .into_iter()
        .flatten()
    {
        if source["host"].as_str() != Some(host) {
            continue;
        }
        let kind = match source["tool"].as_str() {
            Some("claude-code") => "claude",
            Some("codex") => "codex",
            Some("omp") => "omp",
            Some("muse") => "muse",
            Some("zcode") => "zcode",
            Some("jsonl") => {
                generic = true;
                continue;
            }
            _ => continue,
        };
        let paths = roots.entry(kind.to_owned()).or_insert_with(|| json!([]));
        if let Some(paths) = paths.as_array_mut() {
            if paths.contains(&source["path"]) {
                continue;
            }
            if paths.len() == 16 {
                overflow.insert(kind);
            } else {
                paths.push(source["path"].clone());
            }
        }
    }
    (Value::Object(roots), overflow, generic)
}

fn scan_state(answer: &Answer, kind: &str, readable: bool) -> (&'static str, Option<&'static str>) {
    let read = answer.read(kind);
    let state = read["state"].as_str();
    if read["unreadable"] == true
        || ["readFailures", "unreadableFolders"]
            .iter()
            .any(|key| read[key].as_u64().is_some_and(|count| count > 0))
    {
        return ("unreadable", Some("read_failed"));
    }
    let unreadable_records = read["unreadableRecords"]
        .as_u64()
        .is_some_and(|count| count > 0);
    if unreadable_records && !readable {
        return ("unreadable", Some("read_failed"));
    }
    if read["partial"] == true || unreadable_records || state == Some("pending") {
        return ("scanning", None);
    }
    match state {
        Some("ok") => ("ok", None),
        Some("empty") => ("no_usage", None),
        Some("absent" | "not_installed") => ("not_installed", None),
        Some("unreadable") => ("unreadable", Some("read_failed")),
        _ => ("scan_failed", None),
    }
}

fn has_readable_records(answer: &Answer, cache: &scan_state::Cache, kind: &str) -> bool {
    answer.had_rows(kind)
        || cache
            .rows
            .iter()
            .chain(cache.srows.iter())
            .any(|row| &*row.kind == kind)
}

fn answer_incomplete(answer: &Answer, kind: &str) -> bool {
    let read = answer.read(kind);
    read["unreadable"] == true
        || ["readFailures", "unreadableFolders", "unreadableRecords"]
            .iter()
            .any(|key| read[key].as_u64().is_some_and(|count| count > 0))
        || read["partial"] == true
        || matches!(
            read["state"].as_str(),
            Some("pending" | "error" | "unreadable")
        )
}

#[cfg(test)]
fn scanned_kind(
    answer: &mut Answer,
    kind: &str,
    host: &str,
    (now, cutoff): (i64, i64),
    flags: (bool, bool, bool),
    cache: &mut scan_state::Cache,
) -> Value {
    let applied = scanned_kind_with(
        answer,
        kind,
        host,
        (now, cutoff),
        (flags.0, false, flags.1, flags.2),
        cache,
        |cache, answer, complete| {
            cache.expand_unlisted(kind, answer);
            Ok(cache.apply(kind, answer, complete, cutoff))
        },
    );
    applied.expect("an apply in memory does not fail")
}

fn scanned_kind_with(
    answer: &mut Answer,
    kind: &str,
    host: &str,
    (now, cutoff): (i64, i64),
    (packed, ledger, limited, discovering): (bool, bool, bool, bool),
    cache: &mut scan_state::Cache,
    apply: impl FnOnce(&mut scan_state::Cache, &mut Answer, bool) -> aac_store::error::Result<bool>,
) -> aac_store::error::Result<Value> {
    let settle = |answer: &Answer, readable: bool| -> (&'static str, Option<&'static str>) {
        let (state, cause) = source_state(answer, kind, readable, cutoff);
        if limited {
            ("unreadable", Some("source_limit"))
        } else if matches!(state, "ok" | "not_installed" | "no_usage") && discovering {
            ("scanning", None)
        } else {
            (state, cause)
        }
    };
    let had_grok =
        kind == aac_usage::read::grok::KIND && cache.rows.iter().any(|row| &*row.kind == kind);
    let (state, cause) = settle(answer, has_readable_records(answer, cache, kind));
    let complete = matches!(state, "ok" | "no_usage");
    let clean_absent = !discovering
        && (matches!(state, "not_installed" | "installed_no_logs")
            || state == "no_reader" && cause == Some("no_local_usage_records"));
    let compatible = (!packed || answer.read(kind)["settledPacked"] == true)
        && (!ledger || answer.read(kind)["settledLedger"].is_object());
    let incomplete = answer_incomplete(answer, kind);
    let recovery_deferred = answer.read(kind)["messageRecoveryDeferred"] == true;
    let verified_grok_window = had_grok
        && compatible
        && !limited
        && answer.read(kind)["verifiedGrokOwnership"] == true
        && !answer
            .kinds
            .as_ref()
            .and_then(|kinds| kinds.get(kind))
            .and_then(|reading| reading.fingerprints.as_ref())
            .is_some_and(|prints| {
                prints
                    .0
                    .values()
                    .any(|print| scan_print::as_u64(print.fields().read_through).is_some())
            });
    let applied = apply(
        cache,
        answer,
        (complete || clean_absent) && compatible && !incomplete,
    )?;
    let (mut state, mut cause) = settle(answer, has_readable_records(answer, cache, kind));
    if (!applied || recovery_deferred) && complete {
        (state, cause) = (
            "scanning",
            (applied && recovery_deferred).then_some("message_recovery"),
        );
    }
    let holds = |rows: &[aac_store::scan_row::ScanRow]| rows.iter().any(|r| &*r.kind == kind);
    if state == "ok" && !holds(&cache.rows) && !holds(&cache.srows) {
        state = "no_usage";
    }
    let mut source = scan_source_state(answer, kind, host, now, state, cause);
    if verified_grok_window {
        source["verifiedGrokWindow"] = json!(true);
    }
    Ok(source)
}

fn scan_source_state(
    answer: &Answer,
    kind: &str,
    host: &str,
    now: i64,
    state: &str,
    cause: Option<&str>,
) -> Value {
    use aac_store::contract::{Counts, Freshness, MAX_FILE_COUNT};

    let discovery = &answer.discovery["kinds"][kind];
    let freshness = serde_json::from_value::<Freshness>(discovery["freshness"].clone())
        .ok()
        .filter(Freshness::valid_clocks);
    let unmeasured_files = discovery["unmeasuredFiles"]
        .as_u64()
        .filter(|count| (1..=MAX_FILE_COUNT).contains(count));
    let files_found = discovery["counts"]["filesFound"]
        .as_u64()
        .filter(|count| *count <= MAX_FILE_COUNT);
    let unread_usage = (discovery["unreadUsage"] == true).then_some(true);
    let estimated_clock = (discovery["estimatedClock"] == true).then_some(true);
    let unreadable_records = answer.read(kind)["unreadableRecords"]
        .as_u64()
        .filter(|count| (1..=MAX_FILE_COUNT).contains(count));
    let mut source = json!({
        "tool": kind,
        "host": host,
        "state": state,
        "cause": cause,
        "computerAnswered": true,
        "lastScanAt": aac_num::ecma::to_iso_string(now).unwrap_or_default(),
    });
    if let Some(detail) = cut_words(&answer.cuts, kind) {
        source["detail"] = json!(detail);
    }
    if freshness.is_some()
        || unmeasured_files.is_some()
        || unread_usage.is_some()
        || estimated_clock.is_some()
        || unreadable_records.is_some()
    {
        source["counts"] = json!(Counts {
            files_found,
            freshness,
            unmeasured_files,
            unread_usage,
            estimated_clock,
            unreadable_records,
            ..Counts::default()
        });
    }
    source
}

fn cut_words(cuts: &Value, kind: &str) -> Option<String> {
    use aac_usage::collector::ScanLimit;

    let cut = cuts.get(kind)?;
    let limit = ScanLimit::of_name(cut["limit"].as_str()?)?;
    let of = aac_num::intl::decimal0(cut["of"].as_u64()? as f64)?;
    let reached = aac_num::intl::decimal0(cut["reached"].as_u64()? as f64)?;
    Some(match limit {
        ScanLimit::Entries => {
            format!("The search ended at its {of}-entry limit; it had walked {reached} entries.")
        }
        ScanLimit::Folders => {
            format!("The search ended at its {of}-folder limit; it had visited {reached} folders.")
        }
        ScanLimit::Files => {
            format!("The search ended at its {of}-file limit; it had {reached} files to read.")
        }
        ScanLimit::Bytes => {
            format!("The search ended at its {of}-byte limit; it had read {reached} bytes.")
        }
        ScanLimit::Time => {
            let used = cut["usedSeconds"]
                .as_u64()
                .unwrap_or(cut["reached"].as_u64()? * 60);
            if used < 120 {
                format!(
                    "The search ended at its {of}-minute time limit; it had used {used} seconds."
                )
            } else {
                let minutes = aac_num::intl::decimal0((used / 60) as f64)?;
                format!(
                    "The search ended at its {of}-minute time limit; it had used {minutes} minutes."
                )
            }
        }
    })
}

fn presence_state(
    answer: &Answer,
    kind: &str,
    cutoff: i64,
) -> Option<(&'static str, Option<&'static str>)> {
    let tool = answer.discovery.get("tools")?.get(kind)?;
    if tool.get("installed") != Some(&Value::Bool(true)) {
        return None;
    }
    match tool.get("cause").and_then(Value::as_str) {
        Some("no_local_usage_records") if unused_since(tool, cutoff) => Some(("no_usage", None)),
        Some("no_local_usage_records") => Some(("no_reader", Some("no_local_usage_records"))),
        Some("no_reader_yet") => Some(("no_reader", Some("no_reader_yet"))),
        _ => Some(("installed_no_logs", None)),
    }
}

fn unused_since(tool: &Value, cutoff: i64) -> bool {
    let counts = &tool["counts"];
    tool["listingWhole"] == true
        && tool["partial"] != true
        && match counts["filesFound"].as_u64() {
            Some(0) => true,
            Some(_) => counts["newestMtime"]
                .as_i64()
                .is_some_and(|newest| newest < cutoff),
            None => false,
        }
}

fn source_state(
    answer: &Answer,
    kind: &str,
    readable: bool,
    cutoff: i64,
) -> (&'static str, Option<&'static str>) {
    let (state, cause) = scan_state(answer, kind, readable);
    if matches!(state, "not_installed")
        && let Some(presence) = presence_state(answer, kind, cutoff)
    {
        return presence;
    }
    (state, cause)
}

fn scan_request(
    kinds: &[String],
    cutoff: i64,
    extra: Value,
    cwd: bool,
    experiment_roots: Option<&Map<String, Value>>,
    messages: bool,
) -> Value {
    let mut request = json!({
        "kinds": kinds,
        "minDateMs": cutoff,
        "immutableSqlite": false,
        "extraRoots": extra,
        "cwd": cwd,
        "deadlineMs": SCANNER_BUDGET_MS,
        "presence": true,
    });
    if messages {
        request["messages"] = json!(true);
    }
    if let Some(roots) = experiment_roots.filter(|roots| !roots.is_empty()) {
        request["experimentRoots"] = json!(roots);
    }
    request
}

async fn scan_host(
    agents: &Arc<crate::agent_transport::Agents>,
    host: &crate::agent_transport::UsageHost,
    args: Arc<crate::agent_transport::ArgsText>,
    timeout_ms: u64,
    call_id: &str,
) -> Result<Vec<u8>, aac_core::Cause> {
    let answer = if host.agent_available {
        agents
            .scan_usage(
                host.platform,
                host.alias.as_deref(),
                Arc::clone(&args),
                timeout_ms,
                SCAN_MAX_BYTES,
                call_id,
            )
            .await
    } else {
        Err(aac_core::Cause::AgentMissing)
    };
    if matches!(
        answer,
        Err(aac_core::Cause::AgentMissing | aac_core::Cause::AgentMismatch)
    ) {
        let fallback = fixed_scanner::scan(agents, host, args, timeout_ms, SCAN_MAX_BYTES).await;
        match fallback {
            Err(aac_core::Cause::AgentMissing)
                if matches!(answer, Err(aac_core::Cause::AgentMismatch)) =>
            {
                answer
            }
            other => other,
        }
    } else {
        answer
    }
}

type LaterKinds = (Option<Arc<crate::agent_transport::ArgsText>>, Vec<String>);

fn without_later_kinds(args: &crate::agent_transport::ArgsText) -> Option<LaterKinds> {
    let mut request: Map<String, Value> = serde_json::from_str(args.get()).ok()?;
    let (refused, kept): (Vec<String>, Vec<String>) = request
        .get("kinds")?
        .as_array()?
        .iter()
        .filter_map(|kind| kind.as_str().map(str::to_owned))
        .partition(|kind| aac_providers::LATER_SCANNER_KINDS.contains(&kind.as_str()));
    if refused.is_empty() {
        return None;
    }
    if kept.is_empty() {
        return Some((None, refused));
    }
    request.insert("kinds".into(), json!(kept));
    let forget = |map: Option<&mut Value>| {
        if let Some(Value::Object(map)) = map {
            for kind in &refused {
                map.remove(kind);
            }
        }
    };
    for key in ["extraRoots", "experimentRoots", "fingerprints"] {
        forget(request.get_mut(key));
    }
    if let Some(Value::Object(prints)) = request.get_mut("fingerprints") {
        for key in ["settledBefore", "settledPacked"] {
            forget(prints.get_mut(key));
        }
    }
    let text = serde_json::value::to_raw_value(&request).ok()?;
    Some((
        Some(Arc::new(crate::agent_transport::ArgsText::new(text))),
        refused,
    ))
}

async fn scan_live_host(
    agents: &Arc<crate::agent_transport::Agents>,
    host: &crate::agent_transport::UsageHost,
    args: Arc<crate::agent_transport::ArgsText>,
    call_id: &str,
) -> Result<scan_answer::Held, aac_core::Cause> {
    use aac_core::Cause;

    let first = scan_host(agents, host, Arc::clone(&args), SCAN_DEADLINE_MS, call_id)
        .await
        .map(scan_answer::Held::plain);
    if matches!(first, Err(Cause::Refused))
        && let Some((retry, refused)) = without_later_kinds(&args)
    {
        return match retry {
            Some(retry) => scan_live_once(agents, host, retry, call_id)
                .await
                .map(|held| held.refusing(refused)),
            None => Ok(scan_answer::Held::refusing_all(refused)),
        };
    }
    let answer = hours_only_unless_answered(agents, host, &args, call_id, first).await;
    if !matches!(answer, Err(Cause::Refused | Cause::Damaged)) {
        return answer;
    }
    let Some((Some(retry), refused)) = without_later_kinds(&args) else {
        return answer;
    };
    scan_live_once(agents, host, retry, call_id)
        .await
        .map(|held| held.refusing(refused))
}

async fn scan_live_once(
    agents: &Arc<crate::agent_transport::Agents>,
    host: &crate::agent_transport::UsageHost,
    args: Arc<crate::agent_transport::ArgsText>,
    call_id: &str,
) -> Result<scan_answer::Held, aac_core::Cause> {
    let answer = scan_host(agents, host, Arc::clone(&args), SCAN_DEADLINE_MS, call_id)
        .await
        .map(scan_answer::Held::plain);
    hours_only_unless_answered(agents, host, &args, call_id, answer).await
}

async fn hours_only_unless_answered(
    agents: &Arc<crate::agent_transport::Agents>,
    host: &crate::agent_transport::UsageHost,
    args: &crate::agent_transport::ArgsText,
    call_id: &str,
    answer: Result<scan_answer::Held, aac_core::Cause>,
) -> Result<scan_answer::Held, aac_core::Cause> {
    use aac_core::Cause;
    use serde_json::value::RawValue;
    use std::collections::BTreeMap;

    if !matches!(
        answer,
        Err(Cause::OutputTooLarge | Cause::AgentMismatch | Cause::Refused | Cause::Damaged)
    ) {
        return answer;
    }
    let Ok(mut retry) = serde_json::from_str::<BTreeMap<&str, &RawValue>>(args.get()) else {
        return answer;
    };
    if !retry
        .remove("messages")
        .is_some_and(|value| value.get() == "true")
    {
        return answer;
    }
    let Ok(text) = serde_json::value::to_raw_value(&retry) else {
        return answer;
    };
    scan_host(
        agents,
        host,
        Arc::new(crate::agent_transport::ArgsText::new(text)),
        SCAN_DEADLINE_MS,
        call_id,
    )
    .await
    .map(scan_answer::Held::hours_only)
}

fn refused_scan_states(host: &str, kinds: &[String]) -> Vec<Value> {
    kinds
        .iter()
        .map(|kind| {
            json!({
                "tool": kind,
                "host": host,
                "state": "unreadable",
                "cause": "scanner_refused",
                "detail": "scan-usage unavailable",
            })
        })
        .collect()
}

fn failed_scan_states(
    host: &str,
    kinds: &[String],
    agent_missing: bool,
    answered: bool,
) -> Vec<Value> {
    kinds
        .iter()
        .map(|kind| {
            json!({
                "tool": kind,
                "host": host,
                "state": if host == "ubuntu" && !agent_missing { "scan_failed" } else { "unreadable" },
                "cause": agent_missing.then_some("agent_missing"),
                "computerAnswered": answered,
                "detail": "scan-usage unavailable",
            })
        })
        .collect()
}

enum Call {
    Skipped,
    Answered {
        packed: HashSet<String>,
        ledger: HashSet<String>,
        answer: Result<scan_answer::Held, aac_core::Cause>,
    },
}

struct Applied<'h> {
    claude: Option<ClaudePart<'h>>,
    remote: Vec<Value>,
    grok: std::collections::BTreeMap<usize, report::ScannerReportRows>,
    revised: Vec<String>,
    judged: Vec<Judged>,
}

fn note_messages(source: &mut Value, count: &str, messages: u64) {
    if messages > 0 {
        source["counts"][count] = json!(messages);
    }
}

#[derive(Default)]
struct UsableMessages {
    staged: Vec<scan_state::StagedMessage>,
    more_than_a_day_ahead: std::collections::BTreeMap<i64, u64>,
    unusable: u64,
}

fn usable_messages(
    source: &Value,
    msgs: &[aac_store::scan_row::ScanMessage],
    (now, cutoff): (i64, i64),
    pricing: &dyn Pricing,
    claude_identities: Option<&scan_print::Identities>,
) -> UsableMessages {
    use aac_store::contract::{Message, REPORT_SCHEMA, Report};

    const STAGE_MESSAGE_BATCH: usize = 4_096;

    if msgs.is_empty() {
        return UsableMessages::default();
    }
    let cutoff_hour = cutoff.div_euclid(3_600_000) * 3_600_000;
    let mut groups: std::collections::BTreeMap<
        Option<&str>,
        Vec<&aac_store::scan_row::ScanMessage>,
    > = std::collections::BTreeMap::new();
    for msg in msgs {
        if msg.at.is_some_and(|at| at < cutoff_hour) {
            continue;
        }
        let mirror = claude_identities
            .and_then(|ids| ids.get(&msg.file))
            .and_then(|(name, is_mirror)| is_mirror.then_some(name));
        groups.entry(mirror).or_default().push(msg);
    }
    if groups.is_empty() {
        return UsableMessages::default();
    }
    let computer = source["host"].as_str().unwrap_or_default().to_owned();
    let tool = source["tool"].as_str().unwrap_or_default().to_owned();
    let read_at = aac_store::usage::iso(now);
    let now_u64 = now.max(0) as u64;
    let latest = now + collect::CLOCK_WAIT_MS;
    let mut refused = collect::RefusedMessages::default();
    let mut staged = Vec::new();
    let mut skipped = 0u64;
    let make_report = |messages: Vec<Message>| Report {
        schema: REPORT_SCHEMA.into(),
        computer: computer.clone(),
        tool: tool.clone(),
        read_at: read_at.clone(),
        state: "partial".into(),
        messages,
        ..Default::default()
    };
    for (mirror, refs) in groups {
        let mirror_tag = mirror.map(str::to_owned);
        let mut stage = |chunk| {
            let batch = make_report(chunk);
            if batch.check_at(now_u64).is_ok() {
                staged.extend(batch.messages.into_iter().map(|message| {
                    scan_state::StagedMessage {
                        message,
                        claude_mirror: mirror_tag.clone(),
                    }
                }));
                return;
            }
            for message in batch.messages {
                let single = make_report(vec![message]);
                if single.check_at(now_u64).is_ok() {
                    if let Some(message) = single.messages.into_iter().next() {
                        staged.push(scan_state::StagedMessage {
                            message,
                            claude_mirror: mirror_tag.clone(),
                        });
                    }
                } else {
                    skipped += 1;
                }
            }
        };
        let mut chunk = Vec::with_capacity(STAGE_MESSAGE_BATCH.min(refs.len()));
        let group = collect::each_report_message(&refs, latest, pricing, |message| {
            chunk.push(message);
            if chunk.len() == STAGE_MESSAGE_BATCH {
                stage(std::mem::replace(
                    &mut chunk,
                    Vec::with_capacity(STAGE_MESSAGE_BATCH),
                ));
            }
        });
        if !chunk.is_empty() {
            stage(chunk);
        }
        refused.future += group.future;
        refused.unusable += group.unusable;
    }
    if skipped > 0 || refused != collect::RefusedMessages::default() {
        tracing::warn!(
            host = computer.as_str(),
            tool = tool.as_str(),
            invalid = skipped,
            unusable = refused.unusable,
            more_than_a_day_ahead = refused.future,
            "Refused Analytics messages during scan staging"
        );
    }
    let mut more_than_a_day_ahead = std::collections::BTreeMap::new();
    if refused.future > 0 {
        for at in msgs
            .iter()
            .filter_map(|msg| msg.at.filter(|at| *at > latest))
        {
            *more_than_a_day_ahead
                .entry(at.div_euclid(3_600_000))
                .or_default() += 1;
        }
    }
    UsableMessages {
        staged,
        more_than_a_day_ahead,
        unusable: refused.unusable + skipped,
    }
}

fn judge_usage(
    findings: &UsageFindings,
    engine: &aac_store::engine::Engine,
    host: &str,
    judged: Vec<Judged>,
    now: i64,
) {
    findings.judge(host, judged, now, |tool| {
        activity::dated_ahead_since(engine, host, tool)
            .ok()
            .flatten()
            .map(|since| since as i64)
    });
}

fn whole_read_words(note: &activity::WholeReadNote) -> String {
    let since = aac_num::ecma::to_iso_string(note.since as i64).unwrap_or_default();
    if note.whole {
        return format!(
            "Analytics source {} on {} is read whole again; it had gone more than 6 hours without a whole read since {since}.",
            note.source, note.computer
        );
    }
    let reason = match note.cause.as_deref() {
        Some(cause) => format!("{} ({cause})", note.state),
        None => note.state.clone(),
    };
    format!(
        "Analytics source {} on {} has had no whole read for more than 6 hours while its computer answers; nothing has been whole since {since}; the source says {reason}.",
        note.source, note.computer
    )
}

fn log_whole_read_notes(notes: &[activity::WholeReadNote]) {
    for note in notes {
        let message = whole_read_words(note);
        let since = aac_num::ecma::to_iso_string(note.since as i64).unwrap_or_default();
        if note.whole {
            tracing::info!(
                target: "aac_http",
                event = "analytics.source_whole_again",
                computer = note.computer.as_str(),
                source = note.source.as_str(),
                since = since.as_str(),
                state = note.state.as_str(),
                "{}",
                message
            );
            continue;
        }
        let hours = (note.at.saturating_sub(note.since) / 3_600_000) as i64;
        tracing::warn!(
            target: "aac_http",
            event = "analytics.source_without_a_whole_read",
            computer = note.computer.as_str(),
            source = note.source.as_str(),
            since = since.as_str(),
            hours,
            state = note.state.as_str(),
            cause = note.cause.as_deref(),
            "{}",
            message
        );
    }
}

#[cfg(test)]
fn ingest_live_reports(
    engine: &aac_store::engine::Engine,
    reports: Vec<aac_store::contract::Report>,
) -> aac_store::error::Result<activity::IngestResult> {
    ingest_live_reports_at(
        engine,
        reports,
        aac_store::engine::now_ms(),
        &UsageFindings::default(),
    )
}

fn ingest_live_reports_at(
    engine: &aac_store::engine::Engine,
    mut reports: Vec<aac_store::contract::Report>,
    now_ms: u64,
    findings: &UsageFindings,
) -> aac_store::error::Result<activity::IngestResult> {
    use aac_store::contract::Report;
    const PUBLISH_WINDOW: usize = 65_536;
    let result = activity::ingest_scanner_reports(engine, &reports)?;
    log_whole_read_notes(&result.late);
    for report in &mut reports {
        report.cells = Vec::new();
        report.sessions = Vec::new();
        report.messages = Vec::new();
    }
    let refused = result.refused_indices();
    for (index, report) in reports.iter().enumerate() {
        let publishable = matches!(report.state.as_str(), "ok" | "partial")
            || (report.state == "no_usage" && report.complete);
        if refused.contains(&index) || !publishable {
            continue;
        }
        let publish = || -> aac_store::error::Result<()> {
            let complete = report.complete && report.cover_from.is_some();
            let read = Report {
                schema: report.schema.clone(),
                computer: report.computer.clone(),
                tool: report.tool.clone(),
                read_at: report.read_at.clone(),
                state: if complete { "ok" } else { "partial" }.into(),
                complete,
                cover_from: report.cover_from.clone().filter(|_| complete),
                ..Default::default()
            };
            let mut pending = activity::PendingMessages::at(&read, now_ms)?;
            let Some(outbox) =
                scan_state::read_outbox(engine, &read.computer, &read.tool, |key, at| {
                    pending.place(key, at)
                })?
            else {
                return Ok(());
            };
            let published = pending.publish(engine, PUBLISH_WINDOW, |window| {
                outbox.messages(engine, window)
            })?;
            if published.refused_without_usage > 0 {
                tracing::warn!(
                    host = read.computer.as_str(),
                    tool = read.tool.as_str(),
                    without_usage_in_their_hour = published.refused_without_usage,
                    "Refused pending Analytics messages"
                );
            }
            scan_state::acknowledge_messages(
                engine,
                &read.computer,
                &read.tool,
                &published.entries,
                outbox.receipt,
            )?;
            if published.refused_without_usage > 0 {
                let count = published.refused_without_usage as u64;
                let judged = Judged {
                    kind: FindingKind::WithoutUsageInTheirHour,
                    tool: read.tool.clone(),
                    count,
                };
                judge_usage(
                    findings,
                    engine,
                    &read.computer,
                    vec![judged],
                    now_ms as i64,
                );
                activity::note_messages_without_usage(engine, &read.computer, &read.tool, count)?;
            }
            Ok(())
        };
        if let Err(error) = publish() {
            tracing::warn!(
                code = error.code,
                "Pending Analytics messages could not be saved"
            );
        }
    }
    Ok(result)
}

type Saved = Option<aac_store::error::Result<(scan_state::Written, Option<[u8; 32]>)>>;

#[allow(clippy::too_many_arguments)]
fn apply_calls<'h>(
    checkpoint: &mut scan_state::Checkpoint,
    engine: &aac_store::engine::Engine,
    host: &'h str,
    (now, cutoff): (i64, i64),
    calls: Vec<(Vec<String>, Call)>,
    flags: &dyn Fn(&str) -> (bool, bool),
    pricing: &dyn Pricing,
    states: &mut Vec<Value>,
) -> aac_store::error::Result<(Applied<'h>, Saved)> {
    checkpoint
        .change(engine, host, cutoff, Some("claude"), |change| {
            let mut scanned = false;
            let mut claude_state = None;
            let mut applied = Applied {
                claude: None,
                remote: Vec::new(),
                grok: std::collections::BTreeMap::new(),
                revised: Vec::new(),
                judged: Vec::new(),
            };
            for (batch, call) in calls {
                let (packed, ledger, answer) = match call {
                    Call::Skipped => {
                        for kind in batch {
                            states.push(json!({
                                "tool": kind, "host": host, "state": "unreadable",
                                "cause": "source_limit",
                            }));
                        }
                        continue;
                    }
                    Call::Answered {
                        packed,
                        ledger,
                        answer,
                    } => (packed, ledger, answer),
                };
                let refused = match &answer {
                    Ok(held) => held.refused.clone(),
                    Err(_) => Vec::new(),
                };
                let batch: Vec<String> = batch
                    .into_iter()
                    .filter(|kind| !refused.contains(kind))
                    .collect();
                states.extend(refused_scan_states(host, &refused));
                if batch.is_empty() {
                    continue;
                }
                let answer = answer.and_then(|held| {
                    let hours_only_retry = held.hours_only_retry;
                    let bytes = held.bytes().map_err(|_| aac_core::Cause::Damaged)?;
                    Answer::parse(&bytes, change.strings())
                        .map(|answer| (answer, hours_only_retry))
                        .map_err(|_| aac_core::Cause::Damaged)
                });
                match answer {
                    Ok((mut answer, hours_only_retry)) if valid_scan_answer(&answer, &batch) => {
                        for kind in &batch {
                            if kind == aac_usage::read::grok::KIND && !answer.grok_fits_projection()
                            {
                                states.push(scan_source_state(
                                    &answer,
                                    kind,
                                    host,
                                    now,
                                    "scanning",
                                    Some("source_limit"),
                                ));
                                continue;
                            }
                            scanned = true;
                            let (limited, discovering) = flags(kind);
                            let mut cache = change.tool(kind)?;
                            let claude_identities = (kind == "claude").then(|| {
                                answer
                                    .kinds
                                    .as_ref()
                                    .and_then(|kinds| kinds.get("claude"))
                                    .and_then(|read| read.fingerprints.as_ref())
                                    .map(scan_print::Identities::of)
                                    .unwrap_or_default()
                            });
                            let mut source = scanned_kind_with(
                                &mut answer,
                                kind,
                                host,
                                (now, cutoff),
                                (
                                    packed.contains(kind),
                                    ledger.contains(kind),
                                    limited,
                                    discovering,
                                ),
                                &mut cache,
                                |cache, answer, complete| {
                                    change.expand_unlisted(kind, answer)?;
                                    change.apply(kind, cache, answer, complete)
                                },
                            )?;
                            if change.revised() {
                                applied.revised.push(kind.clone());
                            }
                            let msgs: Vec<_> = answer
                                .take_messages(kind)
                                .into_iter()
                                .filter(|msg| change.accepted_file(&msg.file))
                                .collect();
                            let usable = usable_messages(
                                &source,
                                &msgs,
                                (now, cutoff),
                                pricing,
                                claude_identities.as_ref(),
                            );
                            drop(msgs);
                            let waiting = change.stage_tool_messages(kind, &usable.staged, now)?;
                            drop(usable.staged);
                            let mut judge = |finding, count| {
                                applied.judged.push(Judged {
                                    kind: finding,
                                    tool: kind.clone(),
                                    count,
                                });
                            };
                            judge(FindingKind::ClockAhead, waiting.not_yet_due.values().sum());
                            if waiting.accepted && !hours_only_retry {
                                judge(
                                    FindingKind::ClockMoreThanADayAhead,
                                    usable.more_than_a_day_ahead.values().sum(),
                                );
                                judge(FindingKind::Unusable, usable.unusable);
                                note_messages(&mut source, "unusableMessages", usable.unusable);
                            }
                            let mut ahead = waiting.not_yet_due;
                            for (hour, messages) in usable.more_than_a_day_ahead {
                                *ahead.entry(hour).or_default() += messages;
                            }
                            let not_noted_yet = if ahead.is_empty() {
                                0
                            } else {
                                let rows = scan_state::of_kind(&cache.rows, kind);
                                collect::not_noted_by_their_hours(&ahead, &rows, now)
                            };
                            note_messages(&mut source, "futureDated", not_noted_yet);
                            if hours_only_retry {
                                change.defer_retry_messages();
                            }
                            if kind == "claude" {
                                claude_state = Some(states.len());
                            } else if kind == aac_usage::read::grok::KIND {
                                let rows = collect::scanner_rows_for_report(
                                    &scan_state::of_kind(&cache.rows, kind),
                                    &scan_state::of_kind(&cache.srows, kind),
                                    now,
                                    pricing,
                                );
                                applied.grok.insert(states.len(), rows);
                            } else {
                                let worker = collect::worker_for_report(
                                    &scan_state::of_kind(&cache.rows, kind),
                                    &scan_state::of_kind(&cache.srows, kind),
                                    host,
                                    now,
                                    pricing,
                                );
                                applied.remote.push(worker_entry(kind, host, worker));
                            }
                            states.push(source);
                            change.put(kind, cache)?;
                            if let (Some(state_index), Some(kept)) =
                                (claude_state, change.take_kept())
                            {
                                applied.claude = Some(claude_part(host, state_index, kept));
                            }
                        }
                    }
                    Err(aac_core::Cause::AgentMissing) => {
                        states.extend(failed_scan_states(host, &batch, true, true))
                    }
                    _ => states.extend(failed_scan_states(host, &batch, false, false)),
                }
            }
            Ok(((applied, claude_state), scanned))
        })
        .map(|changed| {
            let ((mut applied, claude_state), kept) = (changed.out, changed.kept);
            if let (Some(state_index), Some(kept)) = (claude_state, kept) {
                applied.claude = Some(claude_part(host, state_index, kept));
            }
            if let (Some(state_index), Some(parts)) = (claude_state, changed.kept_parts) {
                applied.claude = Some(ClaudePart::Saved {
                    host,
                    state_index,
                    parts,
                });
            }
            (applied, changed.saved)
        })
}

fn claude_part<'h>(
    host: &'h str,
    state_index: usize,
    (rows, sessions, identities): (
        Vec<aac_store::scan_row::ScanRow>,
        Vec<aac_store::scan_row::ScanRow>,
        claude_mirrors::Identities,
    ),
) -> ClaudePart<'h> {
    ClaudePart::Parked(
        claude_mirrors::Part {
            host,
            state_index,
            rows,
            sessions,
            identities,
        }
        .park(),
    )
}

async fn activity_pass(
    engine: &aac_store::engine::Engine,
    agents: &Arc<crate::agent_transport::Agents>,
    state: &Mutex<WriterState>,
    ccs_dir: &Path,
    models_dev: &Arc<crate::models_dev::ModelsDevRefresh>,
    live: &Arc<crate::analytics_live::Live>,
    now: i64,
) {
    let (generation, experiments) = {
        let mut guard = state.lock().unwrap_or_else(|p| p.into_inner());
        if !activity_due(&guard, now, quota_interval_ms(refresh_seconds(ccs_dir))) {
            return;
        }
        guard.generation += 1;
        (guard.generation, guard.experiments.clone())
    };
    let _reclaim = crate::allocator::reclaim_on_drop();
    let clock = PassClock::start(now);
    let computers = agents.usage_hosts().await;
    if computers.is_empty() {
        let _pass = live.pass();
        clock.finish(&mut state.lock().unwrap_or_else(|p| p.into_inner()));
        return;
    }
    let cutoff = now - 31 * DAY;
    let _pass = live.pass();
    live.findings().keep_computers(
        &computers
            .iter()
            .map(|computer| computer.id.as_str())
            .collect(),
    );
    if computers
        .iter()
        .any(|host| host.agent_available || fixed_scanner::eligible(host))
    {
        let refresh = Arc::clone(models_dev);
        let now_ms = now as f64;
        tokio::task::spawn_blocking(move || {
            refresh.ensure(false, now_ms);
        });
    }
    let pricing = ResolverPricing::new(ccs_dir);
    let mut claude = Vec::new();
    let mut states: Vec<Value> = Vec::new();
    let preferences = crate::account_reads::preferences(ccs_dir);
    let kinds = aac_providers::scanner_kinds()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let scanner_owned: HashSet<String> = kinds.iter().cloned().collect();
    let no_local: HashSet<String> = HashSet::new();
    let frame = ReportFrame {
        window_from_ms: cutoff,
        now,
        local_complete: &no_local,
        scanner_owned: &scanner_owned,
    };
    let mut shaped = Shaped::default();
    let mut mapped: Vec<Value> = Vec::new();
    let mut mapped_state = false;
    let mut mapped_complete = false;
    let mut revised: Vec<(&str, Vec<String>)> = Vec::new();
    'computers: for computer in &computers {
        let host = computer.id.as_str();
        let mut checkpoint = match scan_state::Checkpoint::load(engine, host) {
            Ok(checkpoint) => checkpoint,
            Err(error) => {
                tracing::warn!(
                    code = error.code,
                    "Stored Analytics scanner state could not be loaded"
                );
                states.extend(failed_scan_states(host, &kinds, false, true));
                continue;
            }
        };
        let (mut extra_roots, mut overflow, generic) = extra_roots(preferences.as_ref(), host);
        let local = computer.alias.is_none();
        let experiments = experiments.as_deref().filter(|_| local);
        if let Some(experiments) = experiments {
            experiments.add_zcode_paths(&mut extra_roots, &mut overflow);
        }
        if generic {
            let read = if local {
                analytics_jsonl::read(preferences.as_ref(), host, cutoff, now, &pricing)
            } else {
                analytics_jsonl::not_in_place(preferences.as_ref(), host, now)
            };
            mapped_state |= read.state.is_some();
            mapped_complete = read.complete;
            if let Some(state) = read.state {
                states.push(state);
            }
            mapped = read.data;
        }
        let args = scan_request(
            &kinds,
            cutoff,
            extra_roots,
            crate::analytics_route::capture_cwd(ccs_dir),
            experiments
                .map(experiment_roots::Snapshot::scanner_roots)
                .as_ref(),
            true,
        );
        let settled_before = settle_lines(engine, host, &kinds, now);
        let start_state = states.len();
        let unavailable = |states: &mut Vec<Value>, kinds: &[String]| {
            states.truncate(start_state);
            states.extend(kinds.iter().map(|kind| {
                json!({
                    "tool": kind, "host": host, "state": "unreadable",
                    "cause": "store_unavailable",
                })
            }));
        };
        let requests = match checkpoint.requests(engine, host, args, &kinds, &settled_before, now) {
            Ok(requests) => requests,
            Err(error) => {
                tracing::warn!(
                    code = error.code,
                    "Stored Analytics scanner state could not be read"
                );
                unavailable(&mut states, &kinds);
                continue;
            }
        };
        let batch_kinds: Vec<String> = requests.batches.iter().flatten().cloned().collect();
        let mut calls: Vec<(Vec<String>, Call)> = Vec::new();
        for batch in &requests.batches {
            let args = match checkpoint.args(engine, host, &requests, batch) {
                Ok(args) => args,
                Err(error) => {
                    tracing::warn!(
                        code = error.code,
                        "Stored Analytics scanner state could not be read"
                    );
                    unavailable(&mut states, &batch_kinds);
                    continue 'computers;
                }
            };
            let Some(scan_state::ScanArgs {
                text,
                packed,
                ledger,
            }) = args
            else {
                calls.push((batch.clone(), Call::Skipped));
                continue;
            };
            for (_, call) in &mut calls {
                if let Call::Answered {
                    answer: Ok(held), ..
                } = call
                {
                    held.squeeze();
                }
            }
            let call_id = format!("g14-activity-{generation}-{host}-{}", batch[0]);
            let answer = scan_live_host(agents, computer, text, &call_id).await;
            calls.push((
                batch.clone(),
                Call::Answered {
                    packed,
                    ledger,
                    answer,
                },
            ));
        }
        let answered_at = aac_store::engine::now_ms() as i64;
        let guard = state.lock().unwrap_or_else(|p| p.into_inner());
        if guard.generation != generation {
            return;
        }
        let flags = |kind: &str| {
            let limited = overflow.contains(kind)
                || experiments.is_some_and(|snapshot| snapshot.limited(kind));
            let discovering = local
                && experiments.map_or_else(
                    || experiment_roots::tracks(kind),
                    |snapshot| snapshot.discovering(kind),
                );
            (limited, discovering)
        };
        let changed = apply_calls(
            &mut checkpoint,
            engine,
            host,
            (answered_at, cutoff),
            calls,
            &flags,
            &pricing,
            &mut states,
        );
        let (mut applied, saved) = match changed {
            Ok(changed) => changed,
            Err(error) => {
                tracing::warn!(
                    code = error.code,
                    "Stored Analytics scanner state could not be read back"
                );
                unavailable(&mut states, &batch_kinds);
                continue;
            }
        };
        match saved {
            None => {}
            Some(Ok((written, _))) => {
                tracing::debug!(
                    keys = written.keys,
                    bytes = written.bytes,
                    "Analytics scanner state saved"
                );
                judge_usage(
                    live.findings(),
                    engine,
                    host,
                    std::mem::take(&mut applied.judged),
                    answered_at,
                );
            }
            Some(Err(error)) if error.code != "source_limit" => tracing::warn!(
                code = error.code,
                "Analytics scanner state could not be saved"
            ),
            Some(Err(error)) => {
                tracing::warn!(
                    code = error.code,
                    "Analytics scanner state could not be saved"
                );
                for source in &mut states[start_state..] {
                    if matches!(source["state"].as_str(), Some("ok" | "no_usage")) {
                        source["state"] = json!("unreadable");
                        source["cause"] = json!("source_limit");
                    }
                }
            }
        }
        drop(checkpoint);
        revised.push((host, std::mem::take(&mut applied.revised)));
        let frame = ReportFrame {
            now: answered_at,
            ..frame
        };
        claude.extend(shaped.keep_scanned(&frame, &guard.ingestor, &states, start_state, applied));
    }
    let mut guard = state.lock().unwrap_or_else(|p| p.into_inner());
    if generation != guard.generation {
        return;
    }
    for (host, tools) in revised {
        history::note_live_revisions(&mut guard.live_revisions, host, &tools);
    }
    let frame = ReportFrame {
        now: aac_store::engine::now_ms() as i64,
        ..frame
    };
    shape_claude(
        engine,
        claude,
        &mut states,
        &pricing,
        &frame,
        &mut shaped,
        &guard.ingestor,
    );
    let mut local: HashMap<String, Vec<Value>> = HashMap::new();
    let mut local_complete: HashSet<String> = HashSet::new();
    if mapped_state {
        local.insert("jsonl".into(), mapped);
        if mapped_complete {
            local_complete.insert("jsonl".into());
        }
    }
    let rest = shaped.rest_sources(&states);
    let frame = ReportFrame {
        local_complete: &local_complete,
        ..frame
    };
    let built = Shaped::build(&frame, &states, rest, local, Vec::new());
    shaped.keep(&guard.ingestor, built);
    if let Some((typed, remember)) = shaped.finish()
        && !typed.is_empty()
    {
        let now_ms = aac_store::engine::now_ms();
        match ingest_live_reports_at(engine, typed, now_ms, live.findings()) {
            Ok(result) => {
                guard.ingestor.accept(remember, &result);
            }
            Err(_) => guard.ingestor.forget(&remember),
        }
    }
    guard.states = states;
    clock.finish(&mut guard);
    if guard
        .states
        .iter()
        .any(|source| source["state"] == "scanning")
    {
        guard.scanning_since.get_or_insert(now);
    } else {
        guard.scanning_since = None;
    }
}

fn refresh_seconds(ccs_dir: &Path) -> i64 {
    crate::registered::file(ccs_dir, "account-refresh-settings")
        .and_then(|(file, policy)| {
            let aac_files::read::Read::Bytes(bytes, _) = aac_files::read::read(&file, &policy)
            else {
                return None;
            };
            serde_json::from_slice::<Value>(&bytes).ok()
        })
        .and_then(|v| v["refreshIntervalSeconds"].as_i64())
        .filter(|s| (30..=3600).contains(s))
        .unwrap_or(60)
}

async fn migrate_files(
    engine: Arc<aac_store::engine::Engine>,
    agents: &crate::agent_transport::Agents,
    root: &Path,
) -> bool {
    let local = agents
        .usage_hosts()
        .await
        .into_iter()
        .find(|host| host.alias.is_none())
        .map(|host| host.id)
        .or_else(|| crate::dashboard_host::this_computer().map(str::to_owned));
    let root = root.to_path_buf();
    tokio::task::spawn_blocking(move || {
        if matches!(migration::Migration::needed(&engine), Ok(false)) {
            return true;
        }
        let env =
            aac_usage::discover::env_from(std::env::vars_os().filter_map(|(key, value)| {
                Some((key.into_string().ok()?, value.into_string().ok()?))
            }));
        let local_originals = local.as_deref().zip(aac_usage::home_dir(&env)).map_or_else(
            std::collections::BTreeSet::new,
            |(host, home)| {
                let prefs = crate::account_reads::preferences(&root);
                let (configured, _, _) = extra_roots(prefs.as_ref(), host);
                let experiments =
                    experiment_roots::run_slice(&engine, &home, aac_store::engine::now_ms() as i64)
                        .scanner_roots();
                let extras: Vec<_> = [
                    &configured["claude"],
                    experiments.get("claude").unwrap_or(&Value::Null),
                ]
                .into_iter()
                .flat_map(|roots| roots.as_array().into_iter().flatten())
                .filter_map(Value::as_str)
                .map(std::path::PathBuf::from)
                .collect();
                local_inventory::original_names(&home, &env, &extras)
            },
        );
        let migration = migration::Migration {
            store: &engine,
            root: &root,
            local: local.as_deref(),
            local_originals,
            now: aac_store::engine::now_ms() as i64,
            pricing: ResolverPricing::new(&root),
        };
        match migration.run() {
            Ok(done) => done,
            Err(error) => {
                tracing::warn!(code = error.code, "Analytics file migration incomplete");
                false
            }
        }
    })
    .await
    .unwrap_or(false)
}

pub(crate) async fn analytics_jobs(
    store: Arc<StoreHost>,
    dashboard: impl Fn(i64) -> Option<Value> + Send + Sync + 'static,
    agents: Arc<crate::agent_transport::Agents>,
    ccs_dir: PathBuf,
    live: Arc<crate::analytics_live::Live>,
    stop: Arc<AtomicBool>,
) {
    tokio::time::sleep(Duration::from_millis(FIRST_PASS_MS)).await;
    let mut migrated = loop {
        if stop.load(Ordering::Acquire) {
            return;
        }
        if let Some(engine) = store.analytics_engine() {
            break migrate_files(engine, &agents, &ccs_dir).await;
        }
        tokio::time::sleep(Duration::from_millis(TICK_MS)).await;
    };
    let state = Arc::new(Mutex::new(WriterState::default()));
    let quota_store = Arc::clone(&store);
    let quota_stop = Arc::clone(&stop);
    let quota_root = ccs_dir.clone();
    let quota = async move {
        let state = Arc::new(Mutex::new(QuotaState::default()));
        let dashboard = Arc::new(dashboard);
        while !quota_stop.load(Ordering::Acquire) {
            if let Some(engine) = quota_store.analytics_engine() {
                let state = state.clone();
                let dashboard = dashboard.clone();
                let root = quota_root.clone();
                if let Err(error) = tokio::task::spawn_blocking(move || {
                    let now = aac_store::engine::now_ms() as i64;
                    let mut state = state.lock().unwrap_or_else(|p| p.into_inner());
                    if now - state.last_quota_ms >= quota_interval_ms(refresh_seconds(&root)) {
                        quota_pass(&engine, dashboard(now).as_ref(), &root, &mut state, now);
                    }
                })
                .await
                {
                    report_writer_failure("quota", &error);
                }
            }
            tokio::time::sleep(Duration::from_millis(TICK_MS)).await;
        }
    };
    let activity_store = Arc::clone(&store);
    let activity_stop = Arc::clone(&stop);
    let activity_root = ccs_dir.clone();
    let activity_state = Arc::clone(&state);
    let activity_live = Arc::clone(&live);
    let activity = async move {
        let models_dev = Arc::new(crate::models_dev::ModelsDevRefresh::new(&activity_root));
        let mut folders_cleared = false;
        let mut checkpoint_gate = CheckpointGate::default();
        let mut history = history::Job::default();
        let mut migration_retry = aac_store::engine::now_ms() + 120_000;
        while !activity_stop.load(Ordering::Acquire) {
            if let Some(engine) = activity_store.analytics_engine()
                && activity_checkpoint_ready(&mut checkpoint_gate, &activity_live, || {
                    scan_state::clear_codex_tail_bytes(&engine)
                })
            {
                let now = aac_store::engine::now_ms();
                if !migrated && now >= migration_retry {
                    migrated = migrate_files(engine.clone(), &agents, &activity_root).await;
                    migration_retry = now + 120_000;
                }
                if crate::analytics_route::capture_cwd(&activity_root) {
                    folders_cleared = false;
                } else if !folders_cleared {
                    folders_cleared =
                        aac_store::analytics_cache::clear_remote_folders(&engine).is_ok();
                }
                if activity_live.take_refresh() {
                    activity_state
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .fetched_at = 0;
                }
                activity_pass(
                    &engine,
                    &agents,
                    &activity_state,
                    &activity_root,
                    &models_dev,
                    &activity_live,
                    now as i64,
                )
                .await;
                if !activity_stop.load(Ordering::Acquire) {
                    let (experiments, live) = {
                        let state = activity_state.lock().unwrap_or_else(|p| p.into_inner());
                        (
                            state.experiments.clone(),
                            history::live_sources(&state.states, &state.live_revisions),
                        )
                    };
                    history
                        .run(
                            &engine,
                            &agents,
                            &activity_root,
                            experiments.as_deref(),
                            &live,
                            aac_store::engine::now_ms() as i64,
                        )
                        .await;
                }
            }
            tokio::time::sleep(Duration::from_millis(TICK_MS)).await;
        }
    };
    let discovery = async move {
        let Some(home) = std::env::home_dir() else {
            return;
        };
        let mut next = 0;
        while !stop.load(Ordering::Acquire) {
            let now = aac_store::engine::now_ms() as i64;
            if now >= next
                && let Some(engine) = store.analytics_engine()
            {
                let home = home.clone();
                match tokio::task::spawn_blocking(move || {
                    experiment_roots::run_slice(&engine, &home, now)
                })
                .await
                {
                    Ok(snapshot) => {
                        next = snapshot.next_slice(now);
                        let done = next > now;
                        state.lock().unwrap_or_else(|p| p.into_inner()).experiments =
                            Some(Arc::new(snapshot));
                        if done {
                            live.request_refresh();
                        }
                    }
                    Err(error) => report_writer_failure("experiment discovery", &error),
                }
            }
            tokio::time::sleep(Duration::from_millis(TICK_MS)).await;
        }
    };
    tokio::join!(
        run_writer("quota", quota),
        run_writer("experiment discovery", discovery),
        run_writer("activity", activity),
    );
}

const CHECKPOINT_FAILURES_SHOWN: u32 = 4;

#[derive(Default)]
struct CheckpointGate {
    cleared: bool,
    failures: u32,
}

fn activity_checkpoint_ready(
    gate: &mut CheckpointGate,
    live: &Arc<crate::analytics_live::Live>,
    clear: impl FnOnce() -> aac_store::error::Result<Vec<String>>,
) -> bool {
    if !gate.cleared {
        match clear() {
            Ok(keys) => {
                if !keys.is_empty() {
                    tracing::info!(
                        keys = keys.len(),
                        "Analytics scanner checkpoints: release 67 Codex tail bytes cleared"
                    );
                }
                gate.cleared = true;
                gate.failures = 0;
                live.set_collection_stopped(false);
            }
            Err(error) => {
                tracing::warn!(
                    code = error.code,
                    "Analytics scanner checkpoints: release 67 Codex tail bytes not cleared yet"
                );
                gate.failures = gate.failures.saturating_add(1);
                if gate.failures >= CHECKPOINT_FAILURES_SHOWN {
                    live.set_collection_stopped(true);
                    if live.take_refresh() {
                        drop(live.pass());
                    }
                }
            }
        }
    }
    gate.cleared
}

async fn run_writer(name: &'static str, writer: impl Future<Output = ()> + Send + 'static) {
    if let Err(error) = tokio::spawn(writer).await {
        report_writer_failure(name, &error);
    }
}

fn report_writer_failure(name: &'static str, error: &tokio::task::JoinError) {
    use std::io::Write as _;

    let cause = if error.is_panic() {
        "panicked"
    } else {
        "cancelled"
    };
    let _ = writeln!(
        std::io::stderr(),
        "aac-http: Analytics {name} writer task {cause}"
    );
}

#[cfg(test)]
mod tests {
    mod grok_ownership_tests;
    use aac_store::collect::{Price, Rates};

    #[test]
    fn the_price_the_server_files_keeps_every_moment_it_holds_from() {
        let root = tempfile::tempdir().expect("tempdir");
        let pricing = super::ResolverPricing::new(root.path());
        let price = pricing.resolve("gemini-3.8-flash", None).price;
        let december = aac_num::ecma::parse_instant("2026-12-01T00:00:00Z").expect("an instant");
        let january = aac_num::ecma::parse_instant("2027-01-02T00:00:00Z").expect("an instant");
        assert_eq!(
            price.at(december).input,
            0.75,
            "December keeps the December price"
        );
        assert_eq!(
            price.at(january).input,
            1.5,
            "January keeps the January price"
        );
    }

    struct TwoPriceTable {
        from: Option<i64>,
    }

    impl super::Pricing for TwoPriceTable {
        fn resolve(&self, _model: &str, _provider: Option<&str>) -> super::PricingResolution {
            let rates = |input: f64| Rates {
                input,
                output: 0.0,
                cache_creation: 0.0,
                cache_read: 0.0,
            };
            super::PricingResolution {
                price: match self.from {
                    Some(from) => Price::new(rates(2.0), vec![(from, rates(4.0))]),
                    None => Price::one(rates(4.0)),
                },
                source: "builtin".to_owned(),
            }
        }
    }

    fn session_costs_over_passes(
        pricing: &TwoPriceTable,
        passes: &[(&str, Option<&str>)],
    ) -> Vec<(u64, f64)> {
        let instant = |text: &str| aac_num::ecma::parse_instant(text).expect("an instant");
        let home = tempfile::tempdir().expect("fixture home");
        let folder = home.path().join(".omp/agent/sessions");
        std::fs::create_dir_all(&folder).expect("sessions folder");
        let turn = |id: &str, at: &str| {
            serde_json::json!({"type": "message", "id": id, "timestamp": at,
                "message": {"role": "assistant", "model": "model-nine", "provider": "google",
                    "usage": {"input": 1_000_000, "output": 0, "cacheRead": 0, "cacheWrite": 0}}})
            .to_string()
                + "\n"
        };
        let log = folder.join("2026-10-31T20-00-00_over-the-change.jsonl");
        std::fs::write(
            &log,
            turn("turn-old", "2026-10-31T20:00:00.000Z")
                + &turn("turn-new", "2026-11-02T12:00:00.000Z"),
        )
        .expect("the session's log");
        let written_at = |last: &str| {
            let at = std::time::UNIX_EPOCH
                + std::time::Duration::from_millis(instant(last) as u64 + 1_000);
            std::fs::File::options()
                .write(true)
                .open(&log)
                .expect("the log")
                .set_times(std::fs::FileTimes::new().set_modified(at))
                .expect("the log's own time");
        };
        written_at("2026-11-02T12:00:00.000Z");
        let engine = aac_store::ops::open_engine(
            home.path().join("store").to_str().expect("store path"),
            None,
            None,
        )
        .expect("open the store");
        let kinds = ["omp".to_owned()];
        let mut cache = super::scan_state::Cache::default();
        let mut saved = Vec::new();
        for (now, added) in passes {
            let now = instant(now);
            if let Some(added) = added {
                use std::io::Write as _;
                std::fs::File::options()
                    .append(true)
                    .open(&log)
                    .expect("the log")
                    .write_all(turn(&format!("turn-{added}"), added).as_bytes())
                    .expect("a later turn");
                written_at(added);
            }
            let cutoff = now - 31 * 86_400_000;
            let args =
                super::scan_request(&kinds, cutoff, serde_json::json!({}), false, None, false);
            let [(_, request)] = super::scan_state::requests(
                args,
                &kinds,
                &cache.fingerprints,
                &super::HashMap::new(),
                now,
            )
            .try_into()
            .expect("one request");
            let request = aac_usage::protocol::parse_request(
                request.expect("arguments").to_string().as_bytes(),
            )
            .expect("the scan request");
            let answer = aac_usage::protocol::scan(
                &request,
                home.path(),
                &aac_usage::discover::Env::default(),
            );
            let (source, rows, srows) = scanned_kind(
                &answer,
                "omp",
                "ubuntu",
                (now, cutoff),
                (false, false, false),
                &mut cache,
            );
            let worker =
                aac_store::collect::worker_from_scan(&rows, &srows, "omp", "ubuntu", now, pricing);
            let reports =
                aac_store::report::build_activity_reports(&aac_store::report::ReportArgs {
                    local: &super::HashMap::new(),
                    remote: &[serde_json::json!({"tool": "omp", "host": "ubuntu", "data": worker})],
                    states: &[source],
                    window_from_ms: cutoff,
                    now,
                    local_complete: &super::HashSet::new(),
                    scanner_owned: &kinds.iter().cloned().collect(),
                });
            let ingested = ingest_reports(&engine, &reports).expect("ingest");
            assert_eq!(ingested["refused"], serde_json::json!([]), "{ingested}");
            let range = aac_store::ops::call(
                &engine,
                "activityRange",
                &serde_json::json!({"fromMs": instant("2026-10-01T00:00:00Z"), "toMs": now,
                    "resolution": "hour", "sessionSample": 10})
                .to_string(),
            )
            .expect("the saved session");
            let part = &range["sessions"]["sample"][0]["parts"][0];
            saved.push((
                part["inputTokens"].as_u64().expect("tokens"),
                part["costUsd"].as_f64().expect("a cost"),
            ));
        }
        saved
    }

    const REV3_CHANGE: &str = "2026-11-01T08:00:00Z";

    #[test]
    fn real_road_a_session_that_grows_after_its_old_hours_left_costs_each_turn_at_its_own_price() {
        let pricing = TwoPriceTable {
            from: aac_num::ecma::parse_instant(REV3_CHANGE),
        };
        let saved = session_costs_over_passes(
            &pricing,
            &[
                ("2026-11-20T00:00:00Z", None),
                ("2026-12-02T18:00:00Z", Some("2026-12-02T12:00:00.000Z")),
            ],
        );
        assert_eq!(saved, [(2_000_000, 6.0), (3_000_000, 10.0)]);
    }

    #[test]
    fn real_road_a_session_that_grows_for_weeks_costs_each_turn_at_its_own_price() {
        let pricing = TwoPriceTable {
            from: aac_num::ecma::parse_instant(REV3_CHANGE),
        };
        let saved = session_costs_over_passes(
            &pricing,
            &[
                ("2026-11-20T00:00:00Z", None),
                ("2026-12-02T18:00:00Z", Some("2026-12-02T12:00:00.000Z")),
                ("2026-12-20T18:00:00Z", Some("2026-12-20T12:00:00.000Z")),
            ],
        );
        assert_eq!(
            saved,
            [(2_000_000, 6.0), (3_000_000, 10.0), (4_000_000, 14.0)]
        );
    }

    #[test]
    fn real_road_a_growing_session_at_one_price_costs_every_turn_alike() {
        let pricing = TwoPriceTable { from: None };
        let saved = session_costs_over_passes(
            &pricing,
            &[
                ("2026-11-20T00:00:00Z", None),
                ("2026-12-02T18:00:00Z", Some("2026-12-02T12:00:00.000Z")),
                ("2026-12-20T18:00:00Z", Some("2026-12-20T12:00:00.000Z")),
            ],
        );
        assert_eq!(
            saved,
            [(2_000_000, 8.0), (3_000_000, 12.0), (4_000_000, 16.0)]
        );
    }

    #[test]
    fn real_road_a_saved_session_over_a_change_keeps_its_cost_when_its_old_hours_age_out() {
        let pricing = TwoPriceTable {
            from: aac_num::ecma::parse_instant(REV3_CHANGE),
        };
        let saved = session_costs_over_passes(
            &pricing,
            &[
                ("2026-11-20T00:00:00Z", None),
                ("2026-12-02T18:00:00Z", None),
            ],
        );
        assert_eq!(saved, [(2_000_000, 6.0), (2_000_000, 6.0)]);
    }

    #[test]
    fn real_road_a_saved_session_keeps_its_cost_while_all_its_hours_are_held() {
        let pricing = TwoPriceTable {
            from: aac_num::ecma::parse_instant(REV3_CHANGE),
        };
        let saved = session_costs_over_passes(
            &pricing,
            &[
                ("2026-11-20T00:00:00Z", None),
                ("2026-11-29T18:00:00Z", None),
            ],
        );
        assert_eq!(saved, [(2_000_000, 6.0), (2_000_000, 6.0)]);
    }

    #[test]
    fn real_road_a_saved_session_at_one_price_keeps_its_cost_when_hours_age_out() {
        let pricing = TwoPriceTable { from: None };
        let saved = session_costs_over_passes(
            &pricing,
            &[
                ("2026-11-20T00:00:00Z", None),
                ("2026-12-02T18:00:00Z", None),
            ],
        );
        assert_eq!(saved, [(2_000_000, 8.0), (2_000_000, 8.0)]);
    }

    use aac_store::scan_row::ScanRow;

    fn scanned_kind(
        answer: &serde_json::Value,
        kind: &str,
        host: &str,
        times: (i64, i64),
        flags: (bool, bool, bool),
        cache: &mut super::scan_state::Cache,
    ) -> (
        serde_json::Value,
        Vec<serde_json::Value>,
        Vec<serde_json::Value>,
    ) {
        let source = super::scanned_kind(
            &mut super::Answer::from_value(answer),
            kind,
            host,
            times,
            flags,
            cache,
        );
        let values = |rows: &[ScanRow]| {
            super::scan_state::of_kind(rows, kind)
                .into_iter()
                .map(ScanRow::to_value)
                .collect()
        };
        (source, values(&cache.rows), values(&cache.srows))
    }

    fn typed(rows: &[serde_json::Value]) -> Vec<ScanRow> {
        rows.iter()
            .map(|row| serde_json::from_value(row.clone()).expect("scanner row"))
            .collect()
    }

    #[test]
    fn the_activity_tick_waits_until_codex_checkpoint_cleanup_succeeds() {
        let live = Arc::new(crate::analytics_live::Live::default());
        let mut gate = CheckpointGate::default();
        assert!(!activity_checkpoint_ready(&mut gate, &live, || {
            Err(aac_store::error::Error::new("io", "fixture write failed"))
        }));
        assert!(activity_checkpoint_ready(&mut gate, &live, || Ok(vec![])));
        assert!(activity_checkpoint_ready(&mut gate, &live, || panic!(
            "already cleared"
        )));
    }

    #[test]
    fn a_cleanup_that_keeps_failing_says_collection_stopped_and_answers_the_refresh() {
        let live = Arc::new(crate::analytics_live::Live::default());
        let mut gate = CheckpointGate::default();
        live.request_refresh();
        let fail = || Err(aac_store::error::Error::new("io", "fixture disk full"));
        for _ in 1..CHECKPOINT_FAILURES_SHOWN {
            assert!(!activity_checkpoint_ready(&mut gate, &live, fail));
            assert!(!live.collection_stopped());
            assert!(live.refreshing());
        }
        assert!(!activity_checkpoint_ready(&mut gate, &live, fail));
        assert!(live.collection_stopped());
        assert!(!live.refreshing());
        assert!(activity_checkpoint_ready(&mut gate, &live, || Ok(vec![])));
        assert!(!live.collection_stopped());
    }

    #[test]
    fn a_long_activity_pass_waits_a_full_interval_after_it_ends() {
        let Some(started) =
            std::time::Instant::now().checked_sub(std::time::Duration::from_secs(65))
        else {
            return;
        };
        let start = 1_800_000_000_000;
        let mut state = super::WriterState::default();
        super::PassClock {
            started_ms: start,
            started,
        }
        .finish(&mut state);
        assert!(!super::activity_due(&state, start + 60_000, 60_000));
        assert!(!super::activity_due(&state, start + 120_000, 60_000));
        assert!(super::activity_due(&state, start + 126_000, 60_000));
    }

    #[test]
    fn the_scanner_budget_leaves_room_inside_the_scan_call() {
        let request = scan_request(
            &["codex".to_owned()],
            0,
            serde_json::json!({}),
            false,
            None,
            false,
        );
        let budget = request["deadlineMs"].as_u64().expect("deadlineMs");
        assert!(budget <= 120_000, "the scanner refuses budgets over 120 s");
        assert!(
            budget + 20_000 <= SCAN_DEADLINE_MS,
            "budget {budget} leaves no margin"
        );
    }

    use super::*;
    use aac_store::report::ReportArgs;

    #[tokio::test]
    async fn analytics_writer_failure_leaves_a_later_quota_pass_running() {
        let (failed, after_failure) = tokio::sync::oneshot::channel();
        let (sampled, sample) = tokio::sync::oneshot::channel();
        let activity = async {
            run_writer("activity", async { panic!("fixture activity failure") }).await;
            failed.send(()).expect("quota still waiting");
        };
        let quota = run_writer("quota", async {
            after_failure.await.expect("activity failure observed");
            sampled.send(()).expect("later quota pass observed");
        });
        tokio::join!(activity, quota);
        sample.await.expect("quota ran after the activity panic");
    }

    #[test]
    fn analytics_local_scan_request_carries_experiment_folders() {
        let home = tempfile::tempdir().expect("fixture home");
        let ccs = tempfile::tempdir().expect("fixture CCS_HOME");
        let root = home.path().join(
            [
                "PM-Experiments",
                "exp-1",
                "retained-usage",
                "run-1",
                "codex",
            ]
            .iter()
            .collect::<PathBuf>(),
        );
        std::fs::create_dir_all(&root).expect("experiment folder");
        std::fs::write(
            root.join("rollout-fixture.jsonl"),
            concat!(
                r#"{"type":"session_meta","payload":{"id":"pm-fixture","originator":"codex_cli_rs","cli_version":"1"}}"#, "\n",
                r#"{"timestamp":"2026-11-15T13:00:00Z","type":"turn_context","payload":{"model":"gpt-6.1-sol"}}"#, "\n",
                r#"{"timestamp":"2026-11-15T13:00:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":123,"output_tokens":4}}}}"#, "\n",
            ),
        )
        .expect("fixture rollout");
        let store =
            aac_store::ops::open_engine(&ccs.path().join("store").to_string_lossy(), None, None)
                .expect("open fixture store");
        let snapshot = experiment_roots::run_slice(&store, home.path(), 1);
        let roots = snapshot.scanner_roots();
        let kinds = aac_providers::scanner_kinds()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let request = scan_request(&kinds, 0, json!({}), false, Some(&roots), false);
        assert_eq!(request["experimentRoots"], json!({"codex": [root]}));
        assert_eq!(request["cwd"], false);
        assert_eq!(request["presence"], true);
        let native_scan = |request: &Value| {
            let args = aac_usage::protocol::parse_request(request.to_string().as_bytes())
                .expect("native scanner request");
            aac_usage::protocol::scan(&args, home.path(), &aac_usage::discover::Env::default())
        };
        let local = native_scan(&request);
        assert_eq!(local["rows"].as_array().expect("usage rows").len(), 1);
        let remote = scan_request(&kinds, 0, json!({}), false, None, false);
        assert_eq!(remote["experimentRoots"], Value::Null);
        assert_eq!(native_scan(&remote)["rows"], json!([]));
    }

    #[test]
    fn analytics_projects_scanner_coverage_through_store_to_view() {
        let dir = tempfile::tempdir().expect("fixture home");
        let engine = Arc::new(
            aac_store::ops::open_engine(dir.path().to_str().expect("fixture path"), None, None)
                .expect("open activity store"),
        );
        let now = aac_store::engine::now_ms() as i64 - 60_000;
        let data_at = now - 3_600_000;
        let hour = aac_num::ecma::to_iso_string(data_at).expect("hour");
        let mut answer = json!({
            "version": 2, "reader": {"name": "aac-usage-scan"},
            "rows": [{"f": "sdk", "k": "cursor", "p": "anthropic", "m": "claude-opus-4-5",
                "h": hour[..13].replace('T', " ") + ":00", "i": 100, "o": 0, "n": 1}],
            "srows": [],
            "kinds": {"cursor": {"state":"ok"}},
            "discovery": {"kinds": {"cursor": {
                "freshness": {"state":"current", "newestDataMs":data_at,
                    "newestActivityMs":data_at, "activityComplete":true},
                "unmeasuredFiles":4
            }}}
        });
        let pass = |answer: &Value, now| {
            let typed = Answer::from_value(answer);
            assert!(valid_scan_answer(&typed, &["cursor".into()]));
            let readable = answer["rows"]
                .as_array()
                .is_some_and(|rows| rows.iter().any(|row| row["k"].as_str() == Some("cursor")));
            let (state, cause) = scan_state(&typed, "cursor", readable);
            let source = scan_source_state(&typed, "cursor", "ubuntu", now, state, cause);
            let worker = collect::worker_from_scan(
                answer["rows"].as_array().expect("scanner hourly rows"),
                &[],
                "cursor",
                "ubuntu",
                now,
                &ResolverPricing::new(dir.path()),
            );
            let reports = report::build_activity_reports(&ReportArgs {
                local: &HashMap::new(),
                remote: &[json!({"tool":"cursor", "host":"ubuntu", "data":worker})],
                states: &[source],
                window_from_ms: now - DAY,
                now,
                local_complete: &HashSet::new(),
                scanner_owned: &["cursor".into()].into_iter().collect(),
            });
            let receipt = ingest_reports(&engine, &reports).expect("ingest scanner report");
            assert_eq!(receipt["refused"], json!([]));
            let range = aac_store::ops::call(
                &engine,
                "activityRange",
                &json!({"fromMs": now - DAY, "toMs": now}).to_string(),
            )
            .expect("stored activity range");
            let tokens: u64 = range["rows"]
                .as_array()
                .expect("range rows")
                .iter()
                .map(|row| row[5].as_u64().expect("input tokens"))
                .sum();
            assert_eq!(tokens, 100, "keep the last measured SDK activity");
            crate::analytics_route::compose(
                engine.clone(),
                dir.path(),
                None,
                &crate::analytics_live::Live::default(),
                Some("range=7d&tz=UTC"),
                now,
            )
            .expect("native Analytics answer")["activity"]
                .clone()
        };
        let current = pass(&answer, now);
        assert_eq!(current["sources"][0]["state"], "ok");
        assert_eq!(current["sources"][0]["unmeasuredFiles"], 4);
        assert!(
            current["sources"][0]["detail"]
                .as_str()
                .expect("unmeasured disclosure")
                .contains("4 local chat data files expose no numeric usage")
        );

        let measured = answer["rows"].clone();
        answer["rows"] = json!([]);
        let freshness = &mut answer["discovery"]["kinds"]["cursor"]["freshness"];
        freshness["state"] = json!("unknown");
        freshness["activityComplete"] = json!(false);
        let unknown = pass(&answer, now + 1);
        assert_eq!(unknown["sources"][0]["state"], "cached");
        assert_eq!(unknown["sources"][0]["cause"], "freshness_unverified");
        assert_eq!(
            unknown["history"]["sources"][0]["freshness"]["newestDataMs"],
            data_at
        );
        assert_eq!(
            unknown["sources"][0]["lastScanAt"],
            current["sources"][0]["lastScanAt"]
        );

        let discovery = &mut answer["discovery"]["kinds"]["cursor"];
        discovery["unreadUsage"] = json!(true);
        discovery["estimatedClock"] = json!(true);
        let disclosed = pass(&answer, now + 2);
        assert_eq!(disclosed["sources"][0]["state"], "cached");
        assert_eq!(disclosed["sources"][0]["cause"], "freshness_unverified");
        let detail = disclosed["sources"][0]["detail"]
            .as_str()
            .expect("coverage disclosure");
        assert!(detail.contains("current usage coverage is unverified"));
        assert!(detail.contains(
            "a usage-shaped record could not be read; its tokens are not counted until a later scan reads it"
        ));
        assert!(detail.contains(
            "some usage records carry no event timestamp; their file times are not used as usage dates"
        ));
        assert_eq!(disclosed["sources"][0]["unmeasuredFiles"], 4);
        assert_eq!(
            disclosed["history"]["sources"][0]["freshness"]["newestDataMs"], data_at,
            "measured date kept while the new evidence is incomplete"
        );
        assert_eq!(
            disclosed["history"]["sources"][0]["unreadUsage"],
            json!(true)
        );
        assert_eq!(
            disclosed["history"]["sources"][0]["estimatedClock"],
            json!(true)
        );

        let discovery = &mut answer["discovery"]["kinds"]["cursor"];
        discovery["unreadUsage"] = Value::Null;
        discovery["freshness"]["state"] = json!("current");
        discovery["freshness"]["activityComplete"] = json!(true);
        answer["rows"] = measured;
        let estimated = pass(&answer, now + 3);
        assert_eq!(estimated["sources"][0]["state"], "ok");
        assert_eq!(estimated["sources"][0]["cause"], Value::Null);
        let detail = estimated["sources"][0]["detail"]
            .as_str()
            .expect("estimate disclosure");
        assert!(detail.contains("no event timestamp"));
        assert!(!detail.contains("usage-shaped record"));
        assert_eq!(
            estimated["history"]["sources"][0]["unreadUsage"],
            Value::Null,
            "a verified read clears the disclosure"
        );

        let freshness = &mut answer["discovery"]["kinds"]["cursor"]["freshness"];
        freshness["state"] = json!("stale");
        freshness["newestActivityMs"] = json!(now);
        let stale = pass(&answer, now + 4);
        assert_eq!(stale["sources"][0]["state"], "stale");
        assert_eq!(stale["sources"][0]["cause"], "newer_activity");
        let detail = stale["sources"][0]["detail"]
            .as_str()
            .expect("stale disclosure");
        assert!(detail.contains("newer activity"));
        assert!(detail.contains("no numeric usage"));

        answer["rows"] = json!([]);
        answer["kinds"]["cursor"]["readFailures"] = json!(1);
        let failed = pass(&answer, now + 5);
        assert_eq!(failed["sources"][0]["state"], "unreadable");
        assert_eq!(failed["sources"][0]["cause"], "read_failed");
        let detail = failed["sources"][0]["detail"]
            .as_str()
            .expect("failure disclosure");
        assert!(detail.contains("its logs were found but could not be read"));
        assert!(detail.contains("no numeric usage"));
    }

    #[test]
    fn unreadable_records_project_to_a_partial_source_with_the_count() {
        let dir = tempfile::tempdir().expect("fixture home");
        let engine = Arc::new(
            aac_store::ops::open_engine(dir.path().to_str().expect("fixture path"), None, None)
                .expect("open activity store"),
        );
        let now = aac_store::engine::now_ms() as i64 - 60_000;
        let data_at = now - 3_600_000;
        let hour = aac_num::ecma::to_iso_string(data_at).expect("hour");
        let answer = json!({
            "version": 2, "reader": {"name": "aac-usage-scan"},
            "rows": [{"f": "sdk", "k": "cursor", "p": "anthropic", "m": "claude-opus-4-5",
                "h": hour[..13].replace('T', " ") + ":00", "i": 100, "o": 0, "n": 1}],
            "srows": [],
            "kinds": {"cursor": {"state":"ok", "partial":true, "unreadableRecords":2}},
            "discovery": {"kinds": {"cursor": {
                "freshness": {"state":"current", "newestDataMs":data_at,
                    "newestActivityMs":data_at, "activityComplete":true}
            }}}
        });
        assert!(valid_scan_answer(
            &Answer::from_value(&answer),
            &["cursor".into()]
        ));
        let (state, cause) = scan_state(&Answer::from_value(&answer), "cursor", true);
        let source = scan_source_state(
            &Answer::from_value(&answer),
            "cursor",
            "ubuntu",
            now,
            state,
            cause,
        );
        let worker = collect::worker_from_scan(
            answer["rows"].as_array().expect("scanner hourly rows"),
            &[],
            "cursor",
            "ubuntu",
            now,
            &ResolverPricing::new(dir.path()),
        );
        let reports = report::build_activity_reports(&ReportArgs {
            local: &HashMap::new(),
            remote: &[json!({"tool":"cursor", "host":"ubuntu", "data":worker})],
            states: &[source],
            window_from_ms: now - DAY,
            now,
            local_complete: &HashSet::new(),
            scanner_owned: &["cursor".into()].into_iter().collect(),
        });
        assert_eq!(reports.len(), 1);
        assert_eq!(
            reports[0]["state"], "partial",
            "readable usage stays partial"
        );
        assert_eq!(reports[0]["cause"], Value::Null);
        assert_eq!(
            reports[0]["counts"]["unreadableRecords"],
            json!(2),
            "the unreadable count reaches the report"
        );
        assert_eq!(
            reports[0]["cells"].as_array().expect("report cells").len(),
            1,
            "the readable hour is kept"
        );
        let receipt = ingest_reports(&engine, &reports).expect("ingest scanner report");
        assert_eq!(receipt["refused"], json!([]));
        let activity = crate::analytics_route::compose(
            engine.clone(),
            dir.path(),
            None,
            &crate::analytics_live::Live::default(),
            Some("range=7d&tz=UTC"),
            now,
        )
        .expect("native Analytics answer")["activity"]
            .clone();
        assert_eq!(activity["sources"][0]["state"], "ok");
        assert_eq!(activity["sources"][0]["cause"], Value::Null);
        assert_eq!(
            activity["sources"][0]["lastScanAt"], activity["history"]["sources"][0]["lastReadAt"],
            "a source read with unreadable records shows its last read"
        );
        let detail = activity["sources"][0]["detail"]
            .as_str()
            .expect("partial disclosure");
        assert!(
            detail.contains("2 records unreadable"),
            "the page names the count: {detail}"
        );
        assert_eq!(activity["history"]["sources"][0]["state"], "partial");
        assert_eq!(
            activity["history"]["sources"][0]["unreadableRecords"],
            json!(2)
        );
        let range = aac_store::ops::call(
            &engine,
            "activityRange",
            &json!({"fromMs": now - DAY, "toMs": now}).to_string(),
        )
        .expect("stored activity range");
        let tokens: u64 = range["rows"]
            .as_array()
            .expect("range rows")
            .iter()
            .map(|row| row[5].as_u64().expect("input tokens"))
            .sum();
        assert_eq!(tokens, 100, "the readable usage is still counted");
    }

    #[test]
    fn an_installed_cursor_cli_with_chats_is_not_uninstalled() {
        let home = tempfile::tempdir().expect("fixture home");
        let chat = home.path().join(".cursor/chats/x/store.db");
        std::fs::create_dir_all(chat.parent().expect("chat folder")).expect("chat folder");
        std::fs::write(&chat, "").expect("chat store");
        let env = aac_usage::discover::Env::from([
            (
                "HOME".to_string(),
                home.path().to_string_lossy().into_owned(),
            ),
            ("PATH".to_string(), String::new()),
        ]);
        let request = scan_request(
            &["cursor".to_owned()],
            1_790_000_000_000,
            json!({}),
            false,
            None,
            false,
        );
        let answer = aac_usage::protocol::scan(
            &aac_usage::protocol::parse_request(request.to_string().as_bytes())
                .expect("native scanner request"),
            home.path(),
            &env,
        );
        assert_eq!(answer["kinds"]["cursor"]["state"], "not_installed");
        assert_eq!(
            answer["discovery"]["tools"]["cursor"]["cause"],
            "no_local_usage_records"
        );
        assert_eq!(
            source_state(
                &Answer::from_value(&answer),
                "cursor",
                false,
                1_790_000_000_000
            ),
            ("no_reader", Some("no_local_usage_records"))
        );
        assert_eq!(
            scan_state(&Answer::from_value(&answer), "cursor", false),
            ("not_installed", None)
        );
    }

    #[test]
    fn analytics_missing_agent_replaces_a_previous_ok_report() {
        let dir = tempfile::tempdir().expect("temp dir");
        let engine = aac_store::ops::open_engine(dir.path().to_str().expect("path"), None, None)
            .expect("open engine");
        let before = json!({
            "schema": report::USAGE_REPORT_SCHEMA, "computer": "mac", "tool": "codex",
            "state": "ok", "readAt": "2026-11-15T12:00:00.000Z", "complete": true,
            "coverFrom": "2026-11-14T00:00:00.000Z", "sessions": [],
            "cells": [{
                "hour": "2026-11-15T11:00:00.000Z", "route": "openai", "modelRaw": "gpt-6.1-sol",
                "inputTokens": 123, "outputTokens": 4, "cacheCreationTokens": 0, "cacheReadTokens": 0,
                "costUsd": 0.01, "events": 1,
            }],
        });
        assert_eq!(
            ingest_reports(&engine, &[before]).expect("seed")["refused"],
            json!([])
        );
        let now = chrono::DateTime::parse_from_rfc3339("2026-11-15T13:00:00Z")
            .expect("clock")
            .timestamp_millis();
        let source = || {
            let body = aac_store::ops::call(
                &engine,
                "activitySources",
                &json!({ "fromMs": now - DAY, "toMs": now }).to_string(),
            )
            .expect("activitySources");
            body["sources"][0].clone()
        };
        assert_eq!(source()["state"], "ok");
        let states = failed_scan_states("mac", &["codex".to_owned()], true, true);
        let reports = report::build_activity_reports(&ReportArgs {
            local: &HashMap::new(),
            remote: &[],
            states: &states,
            window_from_ms: now - DAY,
            now,
            local_complete: &HashSet::new(),
            scanner_owned: &HashSet::new(),
        });
        assert_eq!(
            ingest_reports(&engine, &reports).expect("ingest")["refused"],
            json!([])
        );
        let source = source();
        assert_eq!(source["state"], "unreadable");
        assert_eq!(source["cause"], "agent_missing");
    }
    #[cfg(unix)]
    #[test]
    fn analytics_empty_and_unreadable_sources_reach_the_store() {
        use std::os::unix::fs::PermissionsExt;
        let store_dir = tempfile::tempdir().expect("fixture store");
        let engine = aac_store::ops::open_engine(
            store_dir.path().to_str().expect("fixture path"),
            None,
            None,
        )
        .expect("open activity store");
        let now = aac_store::engine::now_ms() as i64 - 60_000;
        let cutoff = now - 31 * DAY;
        let kinds = ["codex".to_owned(), "claude".to_owned()];
        let empty = tempfile::tempdir().expect("empty home");
        let unreadable = tempfile::tempdir().expect("unreadable home");
        let mut locked = Vec::new();
        for folder in [".codex/sessions", ".claude/projects"] {
            std::fs::create_dir_all(empty.path().join(folder)).expect("empty log folder");
            let inner = unreadable.path().join(folder).join("held");
            std::fs::create_dir_all(&inner).expect("held log folder");
            std::fs::set_permissions(&inner, std::fs::Permissions::from_mode(0o000))
                .expect("lock folder");
            locked.push(inner);
        }
        let pricing = ResolverPricing::new(store_dir.path());
        let mut states: Vec<Value> = Vec::new();
        let mut remote: Vec<Value> = Vec::new();
        let mut claude = Vec::new();
        for (host, home) in [("mac", empty.path()), ("nas1", unreadable.path())] {
            let mut cache = scan_state::Cache::default();
            let args = scan_request(&kinds, cutoff, json!({}), false, None, false);
            let [(batch, request)] =
                scan_state::requests(args, &kinds, &cache.fingerprints, &HashMap::new(), now)
                    .try_into()
                    .expect("one scanner request");
            let request = aac_usage::protocol::parse_request(
                request.expect("scanner arguments").to_string().as_bytes(),
            )
            .expect("scanner request");
            let answer =
                aac_usage::protocol::scan(&request, home, &aac_usage::discover::Env::default());
            assert!(valid_scan_answer(&Answer::from_value(&answer), &batch));
            for kind in &batch {
                let (source, rows, srows) = scanned_kind(
                    &answer,
                    kind,
                    host,
                    (now, cutoff),
                    (false, false, false),
                    &mut cache,
                );
                if kind == "claude" {
                    claude.push(claude_mirrors::Part {
                        host,
                        state_index: states.len(),
                        rows: typed(&rows),
                        sessions: typed(&srows),
                        identities: cache
                            .fingerprints
                            .get("claude")
                            .map(claude_mirrors::Identities::of)
                            .unwrap_or_default(),
                    });
                } else {
                    let worker =
                        collect::worker_from_scan(&rows, &srows, kind, host, now, &pricing);
                    remote.push(json!({ "tool": kind, "host": host, "data": worker }));
                }
                states.push(source);
            }
        }
        for folder in &locked {
            std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700))
                .expect("unlock folder");
        }
        claude_mirrors::select_live(&engine, &mut claude, &mut states).expect("mirror owners");
        for part in claude {
            let worker = part.worker(now, &pricing);
            remote.push(json!({ "tool": "claude", "host": part.host, "data": worker }));
        }
        let reports = report::build_activity_reports(&ReportArgs {
            local: &HashMap::new(),
            remote: &remote,
            states: &states,
            window_from_ms: cutoff,
            now,
            local_complete: &HashSet::new(),
            scanner_owned: &kinds.iter().cloned().collect(),
        });
        assert_eq!(
            ingest_reports(&engine, &reports).expect("ingest")["refused"],
            json!([])
        );
        let sources = aac_store::ops::call(
            &engine,
            "activitySources",
            &json!({ "fromMs": cutoff, "toMs": now }).to_string(),
        )
        .expect("activitySources");
        let source = |host: &str, tool: &str| {
            sources["sources"]
                .as_array()
                .expect("sources")
                .iter()
                .find(|s| s["computer"] == host && s["tool"] == tool)
                .cloned()
                .unwrap_or_else(|| panic!("no {tool} source on {host}"))
        };
        for tool in ["codex", "claude"] {
            let idle = source("mac", tool);
            assert_eq!(
                (&idle["state"], &idle["cause"], &idle["complete"]),
                (&json!("no_usage"), &Value::Null, &json!(true)),
                "{tool} idle install"
            );
            assert!(idle["lastCompleteMs"].is_number(), "{tool} complete read");
            assert_eq!(idle["counts"]["freshness"]["activityComplete"], true);
            let held = source("nas1", tool);
            assert_eq!(held["state"], "unreadable", "{tool} unreadable folder");
            assert_eq!(held["cause"], "read_failed", "{tool} unreadable folder");
            assert_eq!(held["complete"], false, "{tool} unreadable folder");
            assert!(held["lastCompleteMs"].is_null(), "{tool} unreadable folder");
        }
    }

    fn source_states(state: &Mutex<WriterState>) -> Vec<Value> {
        state.lock().map(|s| s.states.clone()).unwrap_or_default()
    }

    fn ingest_reports(
        engine: &aac_store::engine::Engine,
        reports: &[Value],
    ) -> Result<Value, String> {
        let typed = report::contract_reports(reports).map_err(|e| e.to_string())?;
        let result = activity::ingest(engine, &typed).map_err(|e| e.to_string())?;
        serde_json::to_value(result).map_err(|e| e.to_string())
    }

    fn interval_for(refresh_seconds: i64) -> i64 {
        quota_interval_ms(refresh_seconds)
    }

    #[test]
    fn quota_cadence_clamps_the_refresh_interval() {
        assert_eq!(interval_for(60), 60_000);
        assert_eq!(interval_for(10), 30_000);
        assert_eq!(interval_for(7200), 3_600_000);
        assert_eq!(interval_for(3600), 3_600_000);
    }

    #[test]
    fn analytics_backfill_waits_for_the_account_dashboard() {
        let dir = tempfile::tempdir().expect("temp dir");
        let engine = aac_store::ops::open_engine(dir.path().to_str().expect("path"), None, None)
            .expect("open engine");
        let mut state = QuotaState::default();
        quota_pass(&engine, None, dir.path(), &mut state, 1_794_700_800_000);
        assert!(!state.backfilled);
        assert_eq!(state.last_quota_ms, 0);
    }

    #[test]
    fn activity_converge_shortens_the_interval() {
        let mut state = WriterState::default();
        let now = 1_000_000_000;
        assert!(activity_due(&state, now, 300_000));
        state.fetched_at = now;
        assert!(!activity_due(&state, now + 1000, 300_000));
        assert!(activity_due(&state, now + 300_000, 300_000));
        state.scanning_since = Some(now);
        assert!(activity_due(&state, now + CONVERGE_INTERVAL_MS, 300_000));
        assert!(!activity_due(&state, now + 1000, 300_000));
    }

    #[test]
    fn scan_answer_validation_checks_version_reader_and_kinds() {
        let kinds = vec!["claude".to_string(), "codex".to_string()];
        let good = json!({
            "version": 2,
            "reader": { "name": "aac-usage-scan" },
            "kinds": { "claude": {}, "codex": {} },
        });
        assert!(valid_scan_answer(&Answer::from_value(&good), &kinds));
        let wrong_version = json!({ "version": 1, "reader": { "name": "aac-usage-scan" }, "kinds": { "claude": {}, "codex": {} } });
        assert!(!valid_scan_answer(
            &Answer::from_value(&wrong_version),
            &kinds
        ));
        let wrong_kinds = json!({ "version": 2, "reader": { "name": "aac-usage-scan" }, "kinds": { "claude": {} } });
        assert!(!valid_scan_answer(
            &Answer::from_value(&wrong_kinds),
            &kinds
        ));
    }

    #[test]
    fn a_dropped_writer_keeps_messages_after_saving_the_scan_cursor() {
        let dir = tempfile::tempdir().expect("temp dir");
        let open = || {
            aac_store::ops::open_engine(dir.path().to_str().expect("store path"), None, None)
                .expect("open store")
        };
        let engine = open();
        let now = 1_795_000_000_000;
        let key = "0123456789abcdef";
        let kinds = vec!["codex".into()];
        let answer = json!({
            "version": 2,
            "reader": {"name": "aac-usage-scan"},
            "kinds": {"codex": {"state": "ok", "fingerprints": {"file": {
                "size": 640, "mtimeMs": now, "msgThrough": 640, "msgHead": "head"
            }}}},
            "messages": [{"k":"codex", "f":"file", "key":key, "at":now-1000, "m":"gpt-6", "i":7}]
        });
        let mut checkpoint = scan_state::Checkpoint::load(&engine, "ubuntu").expect("load cp");
        let (_, saved) = apply_calls(
            &mut checkpoint,
            &engine,
            "ubuntu",
            (now, now - 31 * DAY),
            vec![(
                kinds.clone(),
                Call::Answered {
                    packed: HashSet::new(),
                    ledger: HashSet::new(),
                    answer: Ok(scan_answer::Held::plain(
                        serde_json::to_vec(&answer).expect("encode answer"),
                    )),
                },
            )],
            &|_| (false, false),
            &ResolverPricing::new(dir.path()),
            &mut Vec::new(),
        )
        .expect("apply calls");
        saved.expect("saved option").expect("saved checkpoint");
        assert!(
            activity::dump_messages(&engine)
                .expect("dump messages")
                .is_empty()
        );
        engine.close().expect("close engine");
        drop(engine);

        let engine = open();
        let mut checkpoint = scan_state::Checkpoint::load(&engine, "ubuntu").expect("reload cp");
        let req = checkpoint
            .requests(&engine, "ubuntu", json!({}), &kinds, &HashMap::new(), now)
            .expect("build requests");
        let args = checkpoint
            .args(&engine, "ubuntu", &req, &kinds)
            .expect("build args")
            .expect("scan args");
        assert_eq!(
            args.value()["fingerprints"]["codex"]["file"]["msgThrough"],
            640
        );
        let pending = || scan_state::pending_messages(&engine, "ubuntu", "codex").expect("pending");
        assert_eq!(pending().len(), 1);
        let mut report: aac_store::contract::Report = serde_json::from_value(json!({
            "schema": aac_store::contract::REPORT_SCHEMA,
            "computer": "ubuntu", "tool": "codex", "readAt": aac_store::usage::iso(now),
            "state": "partial",
        }))
        .expect("partial report");
        assert!(
            ingest_live_reports(&engine, vec![report.clone()])
                .expect("ingest partial")
                .refused
                .is_empty()
        );
        assert!(
            activity::dump_messages(&engine)
                .expect("dump messages")
                .is_empty()
        );
        assert_eq!(pending().len(), 1);

        let hour = (now - 1000).div_euclid(DAY / 24) * (DAY / 24);
        report.cells = serde_json::from_value(json!([{
            "hour": aac_store::usage::iso(hour), "modelRaw": "gpt-6",
            "inputTokens": 7, "outputTokens": 0, "cacheCreationTokens": 0, "cacheReadTokens": 0,
            "costUsd": 0.0
        }]))
        .expect("report cells");
        assert_eq!(
            activity::ingest(&engine, std::slice::from_ref(&report))
                .expect("ingest cells")
                .put,
            1
        );
        engine.close().expect("close engine");
        drop(engine);
        let engine = open();
        assert!(
            activity::dump_messages(&engine)
                .expect("dump messages")
                .is_empty()
        );
        assert_eq!(
            scan_state::pending_messages(&engine, "ubuntu", "codex")
                .expect("pending messages")
                .len(),
            1
        );
        assert!(
            ingest_live_reports(&engine, vec![report.clone()])
                .expect("ingest live")
                .refused
                .is_empty()
        );
        assert!(
            scan_state::pending_messages(&engine, "ubuntu", "codex")
                .expect("pending messages")
                .is_empty()
        );
        assert!(
            ingest_live_reports(&engine, vec![report])
                .expect("ingest live again")
                .refused
                .is_empty()
        );
        let kept = activity::dump_messages(&engine).expect("dump messages");
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].2.k, key);
        assert_eq!(kept[0].2.i, 7);
    }

    #[test]
    fn a_revision_beyond_the_first_window_is_the_only_one_ever_saved() {
        const WINDOW: usize = 65_536;
        let home = tempfile::tempdir().expect("revision fixture home");
        let engine =
            aac_store::ops::open_engine(&home.path().join("store").to_string_lossy(), None, None)
                .expect("open store");
        let hour = DAY / 24;
        let now = 1_794_996_000_000_i64;
        let (earlier, later) = (now - 3 * hour, now - 2 * hour);
        let revised = "ffffffffffffffff";
        let staged = |at: i64, key: &str, tokens: u64| {
            json!({ "at": aac_store::usage::iso(at), "key": key, "modelRaw": "gpt-6",
                "inputTokens": tokens, "outputTokens": 0, "cacheCreationTokens": 0, "cacheReadTokens": 0 })
        };
        let mut outbox = vec![staged(earlier, revised, 10)];
        outbox.extend((1..WINDOW).map(|n| staged(later, &format!("{n:016x}"), 1)));
        outbox.push(staged(later, revised, 99));
        aac_store::analytics_cache::put(
            &engine,
            &scan_state::messages_key("ubuntu", "codex"),
            &serde_json::to_vec(&outbox).expect("encode the outbox"),
        )
        .expect("save the outbox");
        for hours in [vec![later], vec![earlier, later]] {
            let cells: Vec<Value> = hours
                .into_iter()
                .map(|at| {
                    json!({ "hour": aac_store::usage::iso(at), "modelRaw": "gpt-6",
                        "inputTokens": 7, "outputTokens": 0, "cacheCreationTokens": 0,
                        "cacheReadTokens": 0, "costUsd": 0.0 })
                })
                .collect();
            let report = serde_json::from_value(json!({
                "schema": aac_store::contract::REPORT_SCHEMA, "computer": "ubuntu", "tool": "codex",
                "readAt": aac_store::usage::iso(now), "state": "partial", "cells": cells,
            }))
            .expect("partial report");
            let result = ingest_live_reports(&engine, vec![report]).expect("ingest");
            assert!(result.refused.is_empty(), "{:?}", result.refused);
            let left = scan_state::pending_messages(&engine, "ubuntu", "codex").expect("pending");
            assert!(left.is_empty(), "{} messages stayed behind", left.len());
            let saved = activity::dump_messages(&engine).expect("saved messages");
            assert_eq!(saved.len(), WINDOW);
            let kept: Vec<_> = saved
                .iter()
                .filter(|(_, _, message)| message.k == revised)
                .map(|(_, _, message)| (message.at, message.i))
                .collect();
            assert_eq!(kept, [(later as u64, 99)]);
        }
    }

    #[test]
    fn partial_and_failed_scans_do_not_claim_empty_usage() {
        let answer = json!({"kinds": {
            "claude": {"state":"ok", "partial":true},
            "codex": {"state":"ok", "readFailures":1},
            "antigravity": {"state":"unreadable"},
            "omp": {"state":"ok"},
        }});
        assert_eq!(
            scan_state(&Answer::from_value(&answer), "claude", true),
            ("scanning", None)
        );
        assert_eq!(
            scan_state(&Answer::from_value(&answer), "codex", true),
            ("unreadable", Some("read_failed"))
        );
        assert_eq!(
            scan_state(&Answer::from_value(&answer), "antigravity", false),
            ("unreadable", Some("read_failed"))
        );
        assert_eq!(
            scan_state(&Answer::from_value(&answer), "omp", false),
            ("ok", None)
        );
    }

    #[test]
    fn a_refused_newer_kind_is_asked_again_without_its_kind_roots_and_prints() {
        let kinds = ["codex", "grok"].map(str::to_owned).to_vec();
        let mut request = scan_request(
            &kinds,
            0,
            json!({"codex": ["/c"], "grok": ["/g"]}),
            false,
            None,
            true,
        );
        request["fingerprints"] = json!({
            "codex": {"f1": {}}, "grok": {"f2": {}},
            "settledBefore": {"codex": 1, "grok": 2},
        });
        let text = crate::agent_transport::ArgsText::new(
            serde_json::value::to_raw_value(&request).expect("raw"),
        );
        let (Some(retry), refused) = without_later_kinds(&text).expect("a retry") else {
            panic!("the shared kinds are asked again");
        };
        assert_eq!(refused, ["grok"]);
        let retry: Value = serde_json::from_str(retry.get()).expect("retry json");
        assert_eq!(retry["kinds"], json!(["codex"]));
        assert_eq!(retry["extraRoots"], json!({"codex": ["/c"]}));
        assert_eq!(
            retry["fingerprints"],
            json!({"codex": {"f1": {}}, "settledBefore": {"codex": 1}})
        );
        assert_eq!(retry["messages"], true);
        let only = |kind: &str| {
            crate::agent_transport::ArgsText::new(
                serde_json::value::to_raw_value(&scan_request(
                    &[kind.to_owned()],
                    0,
                    json!({}),
                    false,
                    None,
                    false,
                ))
                .expect("raw"),
            )
        };
        assert!(without_later_kinds(&only("codex")).is_none());
        let (retry, refused) =
            without_later_kinds(&only("grok")).expect("a Grok Build batch is refused whole");
        assert!(retry.is_none(), "no empty request is sent");
        assert_eq!(refused, ["grok"]);
    }

    #[test]
    fn a_refused_newer_kind_reads_scanner_refused_while_the_shared_kinds_apply() {
        let dir = tempfile::tempdir().expect("store root");
        let engine = aac_store::ops::open_engine(
            dir.path().join("store").to_str().expect("store path"),
            None,
            None,
        )
        .expect("open store");
        let now = aac_store::engine::now_ms() as i64;
        let answer = json!({
            "version": 2, "reader": {"name": "aac-usage-scan"}, "truncated": false,
            "discoveryTruncated": false, "kinds": {"codex": {"state": "ok", "fingerprints": {}}},
            "rows": [], "srows": [], "discovery": {"kinds": {}}, "sessions": {},
        });
        let held = scan_answer::Held::plain(serde_json::to_vec(&answer).expect("bytes"))
            .refusing(vec!["grok".to_owned()]);
        let mut checkpoint = scan_state::Checkpoint::load(&engine, "mac").expect("checkpoint");
        let mut states = Vec::new();
        apply_calls(
            &mut checkpoint,
            &engine,
            "mac",
            (now, now - 31 * DAY),
            vec![(
                vec!["codex".to_owned(), "grok".to_owned()],
                Call::Answered {
                    packed: HashSet::new(),
                    ledger: HashSet::new(),
                    answer: Ok(held),
                },
            )],
            &|_| (false, false),
            &ResolverPricing::new(dir.path()),
            &mut states,
        )
        .expect("apply");
        let state = |tool: &str| {
            states
                .iter()
                .find(|source| source["tool"] == tool)
                .cloned()
                .unwrap_or_else(|| panic!("{tool}: {states:?}"))
        };
        assert_eq!(state("grok")["state"], "unreadable");
        assert_eq!(state("grok")["cause"], "scanner_refused");
        assert_ne!(state("codex")["state"], "unreadable", "{states:?}");
        assert_eq!(states.len(), 2);

        let engine = Arc::new(engine);
        let pricing = ResolverPricing::new(dir.path());
        let worker = collect::worker_from_scan(&[], &[], "grok", "mac", now, &pricing);
        let reports = report::build_activity_reports(&ReportArgs {
            local: &HashMap::new(),
            remote: &[json!({"tool": "grok", "host": "mac", "data": worker})],
            states: &[state("grok")],
            window_from_ms: now - DAY,
            now,
            local_complete: &HashSet::new(),
            scanner_owned: &["grok".into()].into_iter().collect(),
        });
        let receipt = ingest_reports(&engine, &reports).expect("ingest the refusal");
        assert_eq!(receipt["refused"], json!([]));
        let activity = crate::analytics_route::compose(
            engine.clone(),
            dir.path(),
            None,
            &crate::analytics_live::Live::default(),
            Some("range=7d&tz=UTC"),
            now,
        )
        .expect("native Analytics answer")["activity"]
            .clone();
        let grok = activity["sources"]
            .as_array()
            .expect("sources")
            .iter()
            .find(|source| source["tool"] == "grok" && source["host"] == "mac")
            .cloned()
            .unwrap_or_else(|| panic!("grok source: {}", activity["sources"]));
        assert_eq!(grok["state"], "unreadable");
        assert_eq!(grok["cause"], "scanner_refused");
        assert_eq!(grok["detail"], Value::Null, "no explanatory line: {grok}");
    }

    #[test]
    fn unreadable_records_with_readable_rows_is_partial() {
        let answer = json!({
            "rows": [{"k": "devin", "f": "sessions.db"}],
            "srows": [],
            "kinds": {"devin": {"state": "ok", "partial": true, "unreadableRecords": 2}},
            "discovery": {"kinds": {"devin": {}}},
        });
        assert_eq!(
            scan_state(&Answer::from_value(&answer), "devin", true),
            ("scanning", None)
        );
        let source = scan_source_state(
            &Answer::from_value(&answer),
            "devin",
            "ubuntu",
            1_700_000_000_000,
            "scanning",
            None,
        );
        assert_eq!(source["state"], "scanning");
        assert_eq!(source["counts"]["unreadableRecords"], json!(2));
    }

    #[test]
    fn deferred_message_recovery_marks_the_source_cause() {
        let now = 1_796_300_000_000;
        let cutoff = now - 31 * 86_400_000;
        let mut cache = scan_state::Cache::default();
        let paging = json!({
            "rows": [{"f": "f1", "k": "claude", "p": "anthropic", "m": "claude-opus-4-6", "h": "2026-12-03 12:00", "i": 100, "o": 20, "n": 1}],
            "srows": [],
            "kinds": {"claude": {"state": "ok", "messageRecoveryDeferred": true, "fingerprints": {"f1": {"size": 10, "mtimeMs": now, "head": "h", "tail": "t"}}}},
            "discovery": {"kinds": {"claude": {}}},
        });
        let (source, _, _) = scanned_kind(
            &paging,
            "claude",
            "ubuntu",
            (now, cutoff),
            (false, false, false),
            &mut cache,
        );
        assert_eq!(source["state"], "scanning");
        assert_eq!(source["cause"], "message_recovery");

        let caught_up = json!({
            "rows": [],
            "srows": [],
            "kinds": {"claude": {"state": "ok", "fingerprints": {"f1": {"size": 10, "mtimeMs": now, "head": "h", "tail": "t"}}}},
            "discovery": {"kinds": {"claude": {}}},
        });
        let (done, _, _) = scanned_kind(
            &caught_up,
            "claude",
            "ubuntu",
            (now + 60_000, cutoff),
            (false, false, false),
            &mut cache,
        );
        assert_eq!(done["state"], "ok");
        assert_eq!(done["cause"], Value::Null);
    }

    #[test]
    fn a_read_failure_never_gains_the_mixed_record_note() {
        let dir = tempfile::tempdir().expect("fixture home");
        let engine = Arc::new(
            aac_store::ops::open_engine(dir.path().to_str().expect("fixture path"), None, None)
                .expect("open activity store"),
        );
        let now = aac_store::engine::now_ms() as i64 - 60_000;
        let data_at = now - 3_600_000;
        let hour = aac_num::ecma::to_iso_string(data_at).expect("hour");
        let answer = json!({
            "version": 2, "reader": {"name": "aac-usage-scan"},
            "rows": [{"f": "store.db", "k": "cursor", "p": "anthropic", "m": "claude-opus-4-5",
                "h": hour[..13].replace('T', " ") + ":00", "i": 100, "o": 0, "n": 1}],
            "srows": [],
            "kinds": {"cursor": {"state":"ok", "partial":true, "unreadableRecords":2, "readFailures":1}},
            "discovery": {"kinds": {"cursor": {
                "freshness": {"state":"current", "newestDataMs":data_at,
                    "newestActivityMs":data_at, "activityComplete":true}
            }}}
        });
        assert!(valid_scan_answer(
            &Answer::from_value(&answer),
            &["cursor".into()]
        ));
        assert_eq!(
            scan_state(&Answer::from_value(&answer), "cursor", true),
            ("unreadable", Some("read_failed"))
        );
        let source = scan_source_state(
            &Answer::from_value(&answer),
            "cursor",
            "ubuntu",
            now,
            "unreadable",
            Some("read_failed"),
        );
        let worker = collect::worker_from_scan(
            answer["rows"].as_array().expect("scanner hourly rows"),
            &[],
            "cursor",
            "ubuntu",
            now,
            &ResolverPricing::new(dir.path()),
        );
        let reports = report::build_activity_reports(&ReportArgs {
            local: &HashMap::new(),
            remote: &[json!({"tool":"cursor", "host":"ubuntu", "data":worker})],
            states: &[source],
            window_from_ms: now - DAY,
            now,
            local_complete: &HashSet::new(),
            scanner_owned: &["cursor".into()].into_iter().collect(),
        });
        assert_eq!(
            reports[0]["state"], "partial",
            "verified cells stay partial"
        );
        assert_eq!(reports[0]["cause"], json!("read_failed"));
        assert_eq!(reports[0]["counts"]["unreadableRecords"], json!(2));
        let receipt = ingest_reports(&engine, &reports).expect("ingest scanner report");
        assert_eq!(receipt["refused"], json!([]));
        let activity = crate::analytics_route::compose(
            engine.clone(),
            dir.path(),
            None,
            &crate::analytics_live::Live::default(),
            Some("range=7d&tz=UTC"),
            now,
        )
        .expect("native Analytics answer")["activity"]
            .clone();
        assert_eq!(activity["sources"][0]["state"], "cached");
        assert_eq!(activity["sources"][0]["cause"], json!("read_failed"));
        let detail = activity["sources"][0]["detail"]
            .as_str()
            .expect("failure disclosure");
        assert!(
            detail.contains("could not be read"),
            "the failure stands: {detail}"
        );
        assert!(
            !detail.contains("records unreadable"),
            "no mixed-record note on a read failure: {detail}"
        );
    }

    #[test]
    fn a_worker_dropped_row_leaves_no_readable_usage_claim() {
        let dir = tempfile::tempdir().expect("fixture home");
        let engine = Arc::new(
            aac_store::ops::open_engine(
                dir.path().join("store").to_str().expect("fixture path"),
                None,
                None,
            )
            .expect("open activity store"),
        );
        let now = chrono::DateTime::parse_from_rfc3339("2026-11-25T12:50:00Z")
            .expect("clock")
            .timestamp_millis();
        let db = dir.path().join(".local/share/devin/cli/sessions.db");
        std::fs::create_dir_all(db.parent().expect("fixture parent")).expect("fixture folder");
        let conn = rusqlite::Connection::open(&db).expect("open fixture db");
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS sessions (id TEXT, working_directory TEXT, model TEXT);
             CREATE TABLE IF NOT EXISTS message_nodes (session_id TEXT, chat_message TEXT, created_at INTEGER);",
        )
        .expect("fixture schema");
        conn.execute(
            "INSERT INTO sessions VALUES ('s1', '/tmp', 'devin-model')",
            [],
        )
        .expect("fixture session");
        for (id, at, metrics) in [
            ("m1", now - 600_000, json!({"output_tokens": 5})),
            (
                "m2",
                now + 600_000,
                json!({"input_tokens": 100, "output_tokens": 10, "cache_read_tokens": 0, "cache_creation_tokens": 0}),
            ),
        ] {
            let message = json!({
                "message_id": id,
                "metadata": {
                    "request_id": id,
                    "created_at": aac_num::ecma::to_iso_string(at).expect("reply date"),
                    "generation_model": "devin-model",
                    "metrics": metrics,
                },
            })
            .to_string();
            conn.execute(
                "INSERT INTO message_nodes VALUES ('s1', ?, ?)",
                rusqlite::params![message, at / 1000],
            )
            .expect("fixture reply");
        }
        conn.close().expect("close fixture db");
        let env = aac_usage::discover::Env::from([
            (
                "HOME".to_string(),
                dir.path().to_string_lossy().into_owned(),
            ),
            ("PATH".to_string(), String::new()),
        ]);
        let answer = aac_usage::protocol::scan(
            &aac_usage::protocol::parse_request(
                json!({"kinds":["devin"],"minDateMs":now - DAY,"fingerprints":{}})
                    .to_string()
                    .as_bytes(),
            )
            .expect("scanner request"),
            dir.path(),
            &env,
        );
        assert!(
            valid_scan_answer(&Answer::from_value(&answer), &["devin".into()]),
            "the backend answer is valid: {answer}"
        );
        assert_eq!(answer["kinds"]["devin"]["unreadableRecords"], json!(1));
        assert_eq!(
            answer["rows"].as_array().expect("scanner rows").len(),
            1,
            "the 13:00 row reaches the writer"
        );
        let mut cache = scan_state::Cache::default();
        let (source, kind_rows, _) = scanned_kind(
            &answer,
            "devin",
            "ubuntu",
            (now, now - 31 * DAY),
            (false, false, false),
            &mut cache,
        );
        assert_eq!(
            source["state"], "scanning",
            "the cache still holds the 13:00 row"
        );
        assert_eq!(kind_rows.len(), 1);
        let worker = collect::worker_from_scan(
            &kind_rows,
            &[],
            "devin",
            "ubuntu",
            now,
            &ResolverPricing::new(dir.path()),
        );
        assert!(
            worker["cells"].as_array().expect("worker cells").is_empty(),
            "the worker drops the future-dated hour"
        );
        let reports = report::build_activity_reports(&ReportArgs {
            local: &HashMap::new(),
            remote: &[json!({"tool":"devin", "host":"ubuntu", "data":worker})],
            states: &[source],
            window_from_ms: now - DAY,
            now,
            local_complete: &HashSet::new(),
            scanner_owned: &["devin".into()].into_iter().collect(),
        });
        assert_eq!(reports[0]["state"], "unreadable");
        assert_eq!(reports[0]["cause"], json!("read_failed"));
        let receipt = ingest_reports(&engine, &reports).expect("ingest scanner report");
        assert_eq!(receipt["refused"], json!([]));
        let activity = crate::analytics_route::compose(
            engine.clone(),
            dir.path(),
            None,
            &crate::analytics_live::Live::default(),
            Some("range=7d&tz=UTC"),
            now,
        )
        .expect("native Analytics answer")["activity"]
            .clone();
        assert_eq!(activity["sources"][0]["state"], "unreadable");
        assert_eq!(activity["sources"][0]["cause"], json!("read_failed"));
        let detail = activity["sources"][0]["detail"]
            .as_str()
            .expect("failure disclosure");
        assert!(
            detail.contains("could not be read"),
            "the failure detail stands: {detail}"
        );
        assert!(
            !detail.contains("readable usage included"),
            "no readable-usage claim without published cells: {detail}"
        );
    }

    fn grok_turn_activity(turn: Value) -> Value {
        struct Rated;
        impl Pricing for Rated {
            fn resolve(&self, _model: &str, _provider: Option<&str>) -> PricingResolution {
                PricingResolution {
                    price: Price::one(Rates {
                        input: 3.0,
                        output: 15.0,
                        cache_creation: 3.75,
                        cache_read: 0.3,
                    }),
                    source: "catalog".into(),
                }
            }
        }
        let dir = tempfile::tempdir().expect("fixture home");
        let engine = Arc::new(
            aac_store::ops::open_engine(
                dir.path().join("store").to_str().expect("fixture path"),
                None,
                None,
            )
            .expect("open activity store"),
        );
        let now = chrono::DateTime::parse_from_rfc3339("2026-11-25T12:50:00Z")
            .expect("clock")
            .timestamp_millis();
        let id = "78eef469-7f05-41ae-a0c8-8289db557342";
        let session = dir.path().join(".grok/agent-host/sessions").join(id);
        std::fs::create_dir_all(&session).expect("fixture folder");
        let mut turn = turn;
        turn["endedAt"] =
            json!(aac_num::ecma::to_iso_string(now - 2 * 3_600_000).expect("turn date"));
        std::fs::write(
            session.join("usage.json"),
            json!({"sessionId": id, "turns": [turn]}).to_string(),
        )
        .expect("fixture usage");
        let env = aac_usage::discover::Env::from([
            (
                "HOME".to_string(),
                dir.path().to_string_lossy().into_owned(),
            ),
            ("PATH".to_string(), String::new()),
        ]);
        let answer = aac_usage::protocol::scan(
            &aac_usage::protocol::parse_request(
                json!({"kinds":["grok"],"minDateMs":now - DAY,"fingerprints":{}})
                    .to_string()
                    .as_bytes(),
            )
            .expect("scanner request"),
            dir.path(),
            &env,
        );
        let mut cache = scan_state::Cache::default();
        let (source, kind_rows, _) = scanned_kind(
            &answer,
            "grok",
            "ubuntu",
            (now, now - 31 * DAY),
            (false, false, false),
            &mut cache,
        );
        let worker = collect::worker_from_scan(&kind_rows, &[], "grok", "ubuntu", now, &Rated);
        let reports = report::build_activity_reports(&ReportArgs {
            local: &HashMap::new(),
            remote: &[json!({"tool":"grok", "host":"ubuntu", "data":worker})],
            states: &[source],
            window_from_ms: now - DAY,
            now,
            local_complete: &HashSet::new(),
            scanner_owned: &["grok".into()].into_iter().collect(),
        });
        let receipt = ingest_reports(&engine, &reports).expect("ingest scanner report");
        assert_eq!(receipt["refused"], json!([]), "{receipt}");
        crate::analytics_route::compose(
            engine.clone(),
            dir.path(),
            None,
            &crate::analytics_live::Live::default(),
            Some("range=7d&tz=UTC"),
            now,
        )
        .expect("native Analytics answer")["activity"]
            .clone()
    }

    fn grok_model_usage(input: u64, read: u64, output: u64, ticks: Option<u64>) -> Value {
        let mut usage = json!({"inputTokens": input, "outputTokens": output, "cachedReadTokens": read,
            "cacheCreationTokens": 0, "reasoningTokens": 0, "totalTokens": input + output, "modelCalls": 1});
        if let Some(ticks) = ticks {
            usage["costUsdTicks"] = json!(ticks);
        }
        usage
    }

    fn grok_two_model_turn(first: Value, second: Value, ticks: Option<u64>) -> Value {
        let mut row = json!({"turnId": "t-1", "turnNumber": 1, "primaryModelId": "grok-4.6",
            "modelUsage": {"grok-4.6": first, "grok-code-fast-1": second}});
        for key in [
            "inputTokens",
            "outputTokens",
            "cachedReadTokens",
            "cacheCreationTokens",
            "reasoningTokens",
            "totalTokens",
        ] {
            row[key] = json!(
                row["modelUsage"]["grok-4.6"][key].as_u64().unwrap_or(0)
                    + row["modelUsage"]["grok-code-fast-1"][key]
                        .as_u64()
                        .unwrap_or(0)
            );
        }
        if let Some(ticks) = ticks {
            row["costUsdTicks"] = json!(ticks);
        }
        row
    }

    fn grok_cost(activity: &Value) -> f64 {
        activity["providers"]
            .as_array()
            .expect("providers")
            .iter()
            .find(|row| row["provider"] == "grok")
            .unwrap_or_else(|| panic!("grok provider: {activity}"))["totals"]["estimatedCostUsd"]
            .as_f64()
            .expect("cost")
    }

    #[test]
    fn the_scanner_and_the_views_name_unallocated_spend_alike() {
        assert_eq!(
            aac_usage::read::grok::UNALLOCATED_MODEL,
            aac_views::analytics_activity::UNALLOCATED_COST_MODEL
        );
    }

    #[test]
    fn a_complete_grok_build_turn_stamp_covered_by_one_model_leaves_the_other_at_a_known_zero() {
        let activity = grok_turn_activity(grok_two_model_turn(
            grok_model_usage(1_000, 0, 10, Some(100_000_000)),
            grok_model_usage(300, 100, 20, None),
            Some(100_000_000),
        ));
        let cost = grok_cost(&activity);
        assert!(
            (cost - 0.01).abs() < 1e-12,
            "the stamped turn cost is the Store's cost, with nothing estimated beside it: {cost}"
        );
    }

    #[test]
    fn a_grok_build_turn_stamp_changes_only_the_cost_never_the_models_or_events() {
        let models = |activity: &Value| -> Vec<(String, u64, u64, u64)> {
            let mut rows: Vec<(String, u64, u64, u64)> = activity["models"]
                .as_array()
                .expect("models")
                .iter()
                .map(|row| {
                    (
                        row["model"].as_str().expect("model").to_owned(),
                        row["inputTokens"].as_u64().expect("input"),
                        row["outputTokens"].as_u64().expect("output"),
                        row["cacheReadTokens"].as_u64().expect("cache read"),
                    )
                })
                .collect();
            rows.sort();
            rows
        };
        let events = |activity: &Value| activity["providers"][0]["usageEvents"].clone();
        let plain = grok_turn_activity(grok_two_model_turn(
            grok_model_usage(1_000, 0, 10, None),
            grok_model_usage(300, 100, 20, None),
            None,
        ));
        let stamped = grok_turn_activity(grok_two_model_turn(
            grok_model_usage(1_000, 0, 10, None),
            grok_model_usage(300, 100, 20, None),
            Some(100_000_000),
        ));
        assert_eq!(
            models(&stamped),
            vec![
                ("grok-4.6".to_owned(), 1_000, 10, 0),
                ("grok-code-fast-1".to_owned(), 200, 20, 100),
            ],
            "{stamped}"
        );
        assert_eq!(models(&stamped), models(&plain));
        assert_eq!(events(&stamped), json!(2));
        assert!(
            !stamped
                .to_string()
                .contains(aac_usage::read::grok::UNALLOCATED_MODEL),
            "{stamped}"
        );
        assert_eq!(events(&stamped), events(&plain));
        let cost = grok_cost(&stamped);
        assert!(
            (cost - 0.01).abs() < 1e-12,
            "the turn stamp is the cost: {cost}"
        );
        assert!(
            (grok_cost(&plain) - 0.01).abs() > 1e-6,
            "without it the rates price the turn"
        );
    }

    fn grok_scan_pass(engine: &Arc<aac_store::engine::Engine>, home: &Path, at: i64) -> Value {
        grok_pass(engine, home, at, &["grok"], None)
    }

    fn grok_pass(
        engine: &Arc<aac_store::engine::Engine>,
        home: &Path,
        at: i64,
        tools: &[&str],
        cap: Option<usize>,
    ) -> Value {
        grok_pass_with(engine, home, at, tools, cap, true)
    }

    fn grok_pass_with(
        engine: &Arc<aac_store::engine::Engine>,
        home: &Path,
        at: i64,
        tools: &[&str],
        cap: Option<usize>,
        messages: bool,
    ) -> Value {
        grok_pass_counted(engine, home, at, tools, cap, messages).0
    }

    fn test_scan_budget_secs() -> f64 {
        (SCANNER_BUDGET_MS as f64 / 1000.0) * 4.0
    }

    fn grok_pass_counted(
        engine: &Arc<aac_store::engine::Engine>,
        home: &Path,
        at: i64,
        tools: &[&str],
        cap: Option<usize>,
        messages: bool,
    ) -> (Value, usize) {
        let mut sent = 0;
        let env = aac_usage::discover::Env::from([
            ("HOME".to_string(), home.to_string_lossy().into_owned()),
            ("PATH".to_string(), String::new()),
        ]);
        let cutoff = at - 31 * DAY;
        let kinds: Vec<String> = tools.iter().map(|tool| (*tool).to_owned()).collect();
        let owned: HashSet<String> = kinds.iter().cloned().collect();
        let mut checkpoint =
            scan_state::Checkpoint::load(engine, "ubuntu").expect("load checkpoint");
        let args = scan_request(&kinds, cutoff, json!({}), false, None, messages);
        let settled = activity::settled_before(engine, "ubuntu").unwrap_or_default();
        let requests = checkpoint
            .requests(engine, "ubuntu", args, &kinds, &settled, at)
            .expect("requests");
        let mut calls = Vec::new();
        for batch in &requests.batches {
            let scan_args = checkpoint
                .args(engine, "ubuntu", &requests, batch)
                .expect("args")
                .expect("a request");
            let mut request = aac_usage::protocol::parse_request(scan_args.text.get().as_bytes())
                .expect("scanner request");
            request.budget = test_scan_budget_secs();
            let bytes = match cap {
                Some(cap) => {
                    aac_usage::protocol::scan_persistent_bounded_bytes(request, home, &env, cap)
                }
                None => serde_json::to_vec(&aac_usage::protocol::scan(&request, home, &env))
                    .expect("answer bytes"),
            };
            let answer: Value = serde_json::from_slice(&bytes).expect("answer json");
            sent += answer["rows"].as_array().map_or(0, Vec::len)
                + answer["srows"].as_array().map_or(0, Vec::len);
            calls.push((
                batch.clone(),
                Call::Answered {
                    packed: scan_args.packed,
                    ledger: scan_args.ledger,
                    answer: Ok(scan_answer::Held::plain(bytes)),
                },
            ));
        }
        let activity = land_calls(
            engine,
            home,
            "ubuntu",
            (at, cutoff),
            checkpoint,
            calls,
            &owned,
        )
        .1;
        (activity, sent)
    }

    fn land_calls(
        engine: &Arc<aac_store::engine::Engine>,
        home: &Path,
        host: &str,
        time: (i64, i64),
        checkpoint: scan_state::Checkpoint,
        calls: Vec<(Vec<String>, Call)>,
        owned: &HashSet<String>,
    ) -> (Vec<Value>, Value) {
        let findings = UsageFindings::default();
        land_calls_and_judge(
            engine, home, host, time, checkpoint, calls, owned, &findings,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn land_calls_and_judge(
        engine: &Arc<aac_store::engine::Engine>,
        home: &Path,
        host: &str,
        (at, cutoff): (i64, i64),
        mut checkpoint: scan_state::Checkpoint,
        calls: Vec<(Vec<String>, Call)>,
        owned: &HashSet<String>,
        findings: &UsageFindings,
    ) -> (Vec<Value>, Value) {
        let pricing = ResolverPricing::new(home);
        let none: HashSet<String> = HashSet::new();
        let mut states = Vec::new();
        let (mut applied, saved) = apply_calls(
            &mut checkpoint,
            engine,
            host,
            (at, cutoff),
            calls,
            &|_| (false, false),
            &pricing,
            &mut states,
        )
        .expect("apply");
        if let Some(Err(error)) = saved {
            panic!("checkpoint not saved: {}", error.code);
        }
        judge_usage(
            findings,
            engine,
            host,
            std::mem::take(&mut applied.judged),
            at,
        );
        drop(checkpoint);
        let frame = ReportFrame {
            window_from_ms: cutoff,
            now: at,
            local_complete: &none,
            scanner_owned: owned,
        };
        let ingestor = Ingestor::default();
        let mut shaped = Shaped::default();
        shaped.keep_scanned(&frame, &ingestor, &states, 0, applied);
        if let Some((typed, _)) = shaped.finish() {
            ingest_live_reports_at(engine, typed, at as u64, findings).expect("ingest");
        }
        let activity = crate::analytics_route::compose(
            engine.clone(),
            home,
            None,
            &crate::analytics_live::Live::default(),
            Some("range=7d&tz=UTC"),
            at,
        )
        .expect("native Analytics answer")["activity"]
            .clone();
        (states, activity)
    }

    fn late_answer(host: &str, at: i64) -> Value {
        let hour = aac_num::ecma::to_iso_string(at).expect("hour");
        json!({
            "version": 2,
            "reader": {"name": "aac-usage-scan"},
            "kinds": {"codex": {"state": "ok", "fingerprints": {host: {
                "size": 640, "mtimeMs": at, "msgThrough": 640, "msgHead": "head"
            }}}},
            "rows": [{"k": "codex", "f": host, "m": "gpt-6",
                "h": hour[..13].replace('T', " ") + ":00", "i": 7, "o": 0, "n": 1}],
            "messages": [{"k": "codex", "f": host, "key": "0123456789abcdef",
                "at": at, "m": "gpt-6", "i": 7}]
        })
    }

    fn early_in_an_hour() -> i64 {
        const HOUR: i64 = 3_600_000;
        (aac_store::engine::now_ms() as i64).div_euclid(HOUR) * HOUR - 3 * HOUR + 60_000
    }

    fn land_codex(
        engine: &Arc<aac_store::engine::Engine>,
        home: &Path,
        clock: i64,
        answer: &Value,
    ) -> Value {
        land_codex_and_judge(engine, home, clock, answer, &UsageFindings::default())
    }

    fn land_codex_and_judge(
        engine: &Arc<aac_store::engine::Engine>,
        home: &Path,
        clock: i64,
        answer: &Value,
        findings: &UsageFindings,
    ) -> Value {
        let kinds = vec!["codex".to_owned()];
        let (states, _) = land_calls_and_judge(
            engine,
            home,
            "ubuntu",
            (clock, clock - 31 * DAY),
            scan_state::Checkpoint::load(engine, "ubuntu").expect("load checkpoint"),
            vec![(
                kinds.clone(),
                Call::Answered {
                    packed: HashSet::new(),
                    ledger: HashSet::new(),
                    answer: Ok(scan_answer::Held::plain(
                        serde_json::to_vec(answer).expect("encode answer"),
                    )),
                },
            )],
            &kinds.into_iter().collect(),
            findings,
        );
        states[0].clone()
    }

    fn judged_so_far(findings: &UsageFindings) -> Vec<(FindingKind, u64)> {
        findings
            .subscribe()
            .borrow()
            .values()
            .flatten()
            .map(|held| (held.kind, held.count))
            .collect()
    }

    fn scratch_store(dir: &Path) -> Arc<aac_store::engine::Engine> {
        Arc::new(
            aac_store::ops::open_engine(
                dir.join("store").to_str().expect("store path"),
                None,
                None,
            )
            .expect("open store"),
        )
    }

    fn with_message(answer: &mut Value, key: &str, at: i64) {
        let messages = answer["messages"].as_array_mut().expect("messages");
        let mut message = messages[0].clone();
        message["key"] = json!(key);
        message["at"] = json!(at);
        messages.push(message);
    }

    fn stored_message_times(engine: &aac_store::engine::Engine) -> Vec<u64> {
        activity::dump_messages(engine)
            .expect("dump messages")
            .into_iter()
            .map(|(_, _, message)| message.at)
            .collect()
    }

    fn codex_source(engine: &aac_store::engine::Engine, clock: i64) -> Value {
        aac_store::ops::call(
            engine,
            "activitySources",
            &json!({"fromMs": clock - DAY, "toMs": clock}).to_string(),
        )
        .expect("stored sources")["sources"][0]
            .clone()
    }

    #[test]
    fn a_message_ahead_of_the_clock_waits_and_counts_once_when_its_time_comes() {
        let dir = tempfile::tempdir().expect("temp dir");
        let engine = Arc::new(
            aac_store::ops::open_engine(
                dir.path().join("store").to_str().expect("store path"),
                None,
                None,
            )
            .expect("open store"),
        );
        let clock = early_in_an_hour();
        let ahead = clock + 10 * 60_000;
        let answer = late_answer("file", ahead);
        let source = land_codex(&engine, dir.path(), clock, &answer);
        assert_eq!(source["counts"]["futureDated"], 1);
        assert_eq!(codex_source(&engine, clock)["futureDated"], 1);
        assert!(stored_message_times(&engine).is_empty());
        let saved = |clock| {
            let kinds = vec!["codex".to_owned()];
            let mut checkpoint =
                scan_state::Checkpoint::load(&engine, "ubuntu").expect("load checkpoint");
            let requests = checkpoint
                .requests(&engine, "ubuntu", json!({}), &kinds, &HashMap::new(), clock)
                .expect("requests");
            checkpoint
                .args(&engine, "ubuntu", &requests, &kinds)
                .expect("args")
                .expect("scan args")
                .value()["fingerprints"]["codex"]["file"]["msgThrough"]
                .clone()
        };
        assert_eq!(saved(clock), 640);

        let mut unchanged = answer.clone();
        unchanged["messages"] = json!([]);
        let waiting = clock + 60_000;
        let source = land_codex(&engine, dir.path(), waiting, &unchanged);
        assert_eq!(source["counts"]["futureDated"], 1);
        assert!(stored_message_times(&engine).is_empty());

        for clock in [ahead, ahead + 60_000] {
            let source = land_codex(&engine, dir.path(), clock, &unchanged);
            assert_eq!(source["counts"]["futureDated"], Value::Null);
            assert_eq!(codex_source(&engine, clock)["futureDated"], Value::Null);
            assert_eq!(stored_message_times(&engine).len(), 1);
            assert!(
                scan_state::pending_messages(&engine, "ubuntu", "codex")
                    .expect("pending")
                    .is_empty()
            );
        }
    }

    #[test]
    fn a_waiting_message_never_holds_up_the_ones_whose_time_has_come() {
        let dir = tempfile::tempdir().expect("temp dir");
        let engine = Arc::new(
            aac_store::ops::open_engine(
                dir.path().join("store").to_str().expect("store path"),
                None,
                None,
            )
            .expect("open store"),
        );
        let clock = early_in_an_hour();
        let mut answer = late_answer("file", clock - 1_000);
        let messages = answer["messages"].as_array_mut().expect("messages");
        for (key, at) in [
            ("1111111111111111", clock + 10 * 60_000),
            ("2222222222222222", clock + 23 * 3_600_000),
            ("3333333333333333", clock + 25 * 3_600_000),
        ] {
            let mut message = messages[0].clone();
            message["key"] = json!(key);
            message["at"] = json!(at);
            messages.push(message);
        }
        let source = land_codex(&engine, dir.path(), clock, &answer);
        assert_eq!(source["counts"]["futureDated"], 3);
        assert_eq!(stored_message_times(&engine), [(clock - 1_000) as u64]);
        let mut waiting: Vec<String> = scan_state::pending_messages(&engine, "ubuntu", "codex")
            .expect("pending")
            .into_iter()
            .map(|message| message.key)
            .collect();
        waiting.sort();
        assert_eq!(waiting, ["1111111111111111", "2222222222222222"]);
    }

    #[test]
    fn a_message_read_again_after_the_clock_was_set_right_is_kept_with_its_final_counts() {
        let dir = tempfile::tempdir().expect("temp dir");
        let engine = scratch_store(dir.path());
        let clock = early_in_an_hour();
        let ahead = clock + 2 * 3_600_000;
        land_codex(&engine, dir.path(), clock, &late_answer("file", ahead));
        assert!(stored_message_times(&engine).is_empty());

        let written = clock + 60_000;
        let mut answer = late_answer("file", written);
        answer["kinds"]["codex"]["fingerprints"]["file"]["size"] = json!(700);
        answer["rows"][0]["i"] = json!(9);
        answer["messages"][0]["i"] = json!(9);
        let other = late_answer("another file", ahead);
        for part in ["rows", "messages"] {
            let mut entry = other[part][0].clone();
            entry["i"] = json!(1);
            if part == "messages" {
                entry["key"] = json!("1111111111111111");
            }
            answer[part].as_array_mut().expect("entries").push(entry);
        }
        answer["kinds"]["codex"]["fingerprints"]["another file"] =
            other["kinds"]["codex"]["fingerprints"]["another file"].clone();
        for later in [written, ahead, ahead + 3_600_000] {
            land_codex(&engine, dir.path(), later, &answer);
            answer["messages"] = json!([]);
            let stored: Vec<_> = activity::dump_messages(&engine)
                .expect("dump messages")
                .into_iter()
                .map(|(_, _, message)| (message.at, message.i))
                .collect();
            let mut due = vec![(written as u64, 9)];
            if later >= ahead {
                due.push((ahead as u64, 1));
            }
            assert_eq!(stored, due);
        }
    }

    #[test]
    fn a_waiting_message_is_noted_once_with_or_without_its_hours_sum() {
        for sums_of_the_later_hour in [0, 1, 2] {
            let dir = tempfile::tempdir().expect("temp dir");
            let engine = scratch_store(dir.path());
            let findings = UsageFindings::default();
            let clock = early_in_an_hour();
            let mut answer = late_answer("file", clock + 2 * 3_600_000);
            if sums_of_the_later_hour == 0 {
                answer["rows"] = json!([]);
            } else {
                answer["rows"][0]["n"] = json!(sums_of_the_later_hour);
            }
            for _ in 0..2 {
                land_codex_and_judge(&engine, dir.path(), clock, &answer, &findings);
                answer["messages"] = json!([]);
                assert_eq!(
                    codex_source(&engine, clock)["futureDated"],
                    sums_of_the_later_hour.max(1)
                );
                assert_eq!(judged_so_far(&findings), [(FindingKind::ClockAhead, 1)]);
            }
        }
    }

    #[test]
    fn the_most_messages_more_than_a_day_ahead_in_one_pass_are_shown() {
        let dir = tempfile::tempdir().expect("temp dir");
        let engine = scratch_store(dir.path());
        let findings = UsageFindings::default();
        let clock = early_in_an_hour();
        for (pass, refused, so_far) in [(0, 3, 3), (1, 1, 3), (2, 0, 3)] {
            let mut answer = late_answer("file", clock - 1_000);
            answer["kinds"]["codex"]["fingerprints"]["file"]["size"] = json!(640 + pass);
            for message in 0..refused {
                with_message(
                    &mut answer,
                    &format!("{pass}{message:015}"),
                    clock + 25 * 3_600_000,
                );
            }
            land_codex_and_judge(&engine, dir.path(), clock + pass, &answer, &findings);
            assert_eq!(
                judged_so_far(&findings),
                [(FindingKind::ClockMoreThanADayAhead, so_far)]
            );
        }
        assert_eq!(stored_message_times(&engine), [(clock - 1_000) as u64]);
    }

    #[test]
    fn a_refused_message_read_again_in_every_pass_stays_one_missing_record() {
        let clock = early_in_an_hour();
        for (kind, key, at) in [
            (
                FindingKind::ClockMoreThanADayAhead,
                "1111111111111111",
                clock + 25 * 3_600_000,
            ),
            (FindingKind::Unusable, "not-a-key", clock - 1_000),
            (
                FindingKind::WithoutUsageInTheirHour,
                "2222222222222222",
                clock - 5 * 3_600_000,
            ),
        ] {
            let dir = tempfile::tempdir().expect("temp dir");
            let engine = scratch_store(dir.path());
            let findings = UsageFindings::default();
            let mut answer = late_answer("file", clock - 1_000);
            with_message(&mut answer, key, at);
            for pass in 0..10 {
                answer["kinds"]["codex"]["fingerprints"]["file"]["size"] = json!(640 + pass);
                land_codex_and_judge(&engine, dir.path(), clock + pass, &answer, &findings);
                assert_eq!(judged_so_far(&findings), [(kind, 1)], "pass {pass}");
            }
        }
    }

    #[test]
    fn every_refused_message_is_noted_in_the_store_and_on_status() {
        let dir = tempfile::tempdir().expect("temp dir");
        let engine = scratch_store(dir.path());
        let findings = UsageFindings::default();
        let clock = early_in_an_hour();
        let noted = || {
            let source = codex_source(&engine, clock);
            let counts = &source["counts"];
            (
                counts["unusable_messages"].clone(),
                counts["messages_without_usage"].clone(),
            )
        };
        let mut answer = late_answer("file", clock - 1_000);
        land_codex_and_judge(&engine, dir.path(), clock, &answer, &findings);
        assert_eq!(noted(), (Value::Null, Value::Null));
        assert!(judged_so_far(&findings).is_empty());

        with_message(&mut answer, "not-a-key", clock - 1_000);
        with_message(&mut answer, "2222222222222222", clock - 5 * 3_600_000);
        with_message(&mut answer, "3333333333333333", clock - 5 * 3_600_000);
        land_codex_and_judge(&engine, dir.path(), clock + 1, &answer, &findings);
        assert_eq!(noted(), (json!(1), json!(2)));
        let missing = [
            (FindingKind::Unusable, 1),
            (FindingKind::WithoutUsageInTheirHour, 2),
        ];
        assert_eq!(judged_so_far(&findings), missing);

        answer["messages"] = json!([]);
        land_codex_and_judge(&engine, dir.path(), clock + 2, &answer, &findings);
        assert_eq!(noted(), (Value::Null, Value::Null));
        assert_eq!(judged_so_far(&findings), missing);
        assert_eq!(stored_message_times(&engine), [(clock - 1_000) as u64]);
    }

    #[test]
    fn an_unusable_message_is_named_and_the_usable_one_beside_it_is_kept() {
        let message = |key: &str, at: Value, input: u64| {
            aac_store::scan_row::ScanMessage::from_value(
                &json!({"k": "codex", "f": "file", "key": key, "at": at, "m": "gpt-6", "i": input}),
                &mut Default::default(),
            )
        };
        let clock = aac_store::engine::now_ms() as i64;
        let messages = [
            message("0123456789abcdef", json!(clock), 7),
            message("not-a-key", json!(clock), 7),
            message("1111111111111111", Value::Null, 7),
            message(
                "2222222222222222",
                json!(clock),
                aac_store::contract::MAX_TOKENS + 1,
            ),
            message("3333333333333333", json!(clock + 1), 7),
            message("4444444444444444", json!(clock), 0),
        ];
        let home = tempfile::tempdir().expect("home");
        let mut kept = Vec::new();
        let refused = collect::each_report_message(
            &messages.iter().collect::<Vec<_>>(),
            clock,
            &ResolverPricing::new(home.path()),
            |message| kept.push(message.key),
        );
        assert_eq!(kept, ["0123456789abcdef"]);
        assert_eq!(
            refused,
            collect::RefusedMessages {
                future: 1,
                unusable: 3
            }
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_slow_pass_keeps_the_newest_messages_and_only_a_clock_ahead_is_a_finding() {
        let dir = tempfile::tempdir().expect("fixture root");
        let root = dir.path().canonicalize().expect("canonical fixture root");
        let mac = fixture_hosts()[0].1.alias.clone().expect("mac alias");
        let script = |written_ms_from_now: i64| {
            format!(
                r#"#!/usr/bin/python3
import json, os, re, shlex, sys, time
from pathlib import Path
SSH = Path(sys.argv[0]).name == "ssh"
with open({groups:?}, "a") as groups:
    groups.write(str(os.getpgrp()) + "\n")
if SSH:
    if "-G" in sys.argv[1:]:
        sys.exit(0)
    stage = re.search(r"case '(probe|run)'", shlex.split(sys.argv[-1])[-1]).group(1)
    target = {mac_target:?} if {mac:?} in sys.argv[1:] else {linux_target:?}
else:
    stage = "probe" if sys.argv[1:] == ["--version"] else "run"
    target = {local_target:?}
if stage == "probe":
    print(json.dumps({{"name": "aac-agent", "version": "0.1.0", "protocol": 1, "target": target}}))
    sys.exit(0)
req = json.loads(sys.stdin.buffer.readline())
kinds = req["args"]["kinds"]
at = int(time.time() * 1000) + ({written_ms_from_now})
hour = time.strftime("%Y-%m-%d %H:00", time.gmtime(at / 1000))
asked = "codex" in kinds
answer = {{
    "version": 2, "truncated": False, "discoveryTruncated": False,
    "kinds": {{kind: {{"state": "ok", "fingerprints": {{"file": {{"size": 640, "mtimeMs": at, "msgThrough": 640, "msgHead": "head"}}}} if kind == "codex" else {{}}}} for kind in kinds}},
    "rows": [{{"k": "codex", "f": "file", "m": "gpt-6", "h": hour, "i": 7, "o": 0, "n": 1}}] if asked else [],
    "messages": [{{"k": "codex", "f": "file", "key": "0123456789abcdef", "at": at, "m": "gpt-6", "i": 7}}] if asked else [],
    "srows": [], "discovery": {{"kinds": {{}}}},
    "reader": {{"name": "aac-usage-scan"}}, "sessions": {{}},
}}
print(json.dumps({{"type": "result", "protocol": 1, "id": req["id"], "value": answer}}, separators=(",", ":")), flush=True)
"#,
                groups = fixture_groups_file(&root).to_string_lossy(),
                mac_target = FIXTURE_MAC_TARGET,
                linux_target = "x86_64-unknown-linux-gnu",
                local_target = fixture_local_target(),
            )
        };
        for (name, slow_by_ms, written_ms_from_now) in [
            ("quick", 0, -30_000),
            ("slow", 360_000, -30_000),
            ("clock-ahead", 0, 600_000),
        ] {
            let case = root.join(name);
            std::fs::create_dir(&case).expect("case root");
            run_agent_fixture_child(
                &case,
                &script(written_ms_from_now),
                "0.1.0",
                "analytics_writers::tests::a_slow_pass_child",
                &[
                    ("AAC_TEST_PASS_SLOW_BY_MS", slow_by_ms.to_string()),
                    (
                        "AAC_TEST_WRITTEN_MS_FROM_NOW",
                        written_ms_from_now.to_string(),
                    ),
                    (
                        crate::dashboard_host::ENV,
                        fixture_local_platform().to_owned(),
                    ),
                    (
                        "AAC_MODELS_DEV_URL",
                        "http://127.0.0.1:9/api.json".to_owned(),
                    ),
                ],
            );
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    #[ignore = "driven by a_slow_pass_keeps_the_newest_messages_and_only_a_clock_ahead_is_a_finding"]
    async fn a_slow_pass_child() {
        let root = PathBuf::from(
            std::env::var_os("AAC_TEST_LEGACY_SCAN_ROOT").expect("AAC_TEST_LEGACY_SCAN_ROOT"),
        );
        let milliseconds = |name: &str| -> i64 {
            std::env::var(name)
                .expect("the case")
                .parse()
                .expect("milliseconds")
        };
        let slow_by = milliseconds("AAC_TEST_PASS_SLOW_BY_MS");
        let clock_ahead = milliseconds("AAC_TEST_WRITTEN_MS_FROM_NOW") > 0;
        let engine = aac_store::ops::open_engine(
            root.join("store").to_str().expect("store path"),
            None,
            None,
        )
        .expect("open store");
        let agents = Arc::new(crate::agent_transport::Agents::new(root.clone()));
        let live = Arc::new(crate::analytics_live::Live::default());
        let started = aac_store::engine::now_ms() as i64 - slow_by;
        activity_pass(
            &engine,
            &agents,
            &Mutex::new(WriterState::default()),
            &root,
            &Arc::new(crate::models_dev::ModelsDevRefresh::new(&root)),
            &live,
            started,
        )
        .await;
        let mut read: Vec<String> = activity::dump_messages(&engine)
            .expect("dump messages")
            .into_iter()
            .map(|(computer, _, _)| computer)
            .collect();
        read.sort();
        let mut hosts = vec!["mac".to_owned(), fixture_local_platform().to_owned()];
        hosts.sort();
        hosts.dedup();
        let now = aac_store::engine::now_ms() as i64;
        let sources = aac_store::ops::call(
            &engine,
            "activitySources",
            &json!({"fromMs": now - DAY, "toMs": now}).to_string(),
        )
        .expect("stored sources");
        let mut noted: Vec<String> = sources["sources"]
            .as_array()
            .expect("sources")
            .iter()
            .filter(|source| source["tool"] == "codex" && !source["futureDated"].is_null())
            .map(|source| source["computer"].as_str().expect("computer").to_owned())
            .collect();
        noted.sort();
        let found: Vec<(String, FindingKind, String, u64)> = live
            .findings()
            .subscribe()
            .borrow()
            .iter()
            .flat_map(|(host, found)| {
                found
                    .iter()
                    .map(move |f| (host.clone(), f.kind, f.tool.clone(), f.count))
            })
            .collect();
        if clock_ahead {
            assert!(read.is_empty(), "they wait for their time: {read:?}");
            assert_eq!(noted, hosts);
            assert_eq!(
                found,
                hosts
                    .into_iter()
                    .map(|host| (host, FindingKind::ClockAhead, "codex".to_owned(), 1))
                    .collect::<Vec<_>>()
            );
        } else {
            assert_eq!(read, hosts, "every newest message must be stored");
            assert!(noted.is_empty(), "no clock runs ahead here: {noted:?}");
            assert!(found.is_empty(), "no clock runs ahead here: {found:?}");
        }
    }

    fn grok_session(home: &Path, id: &str, turns: Vec<Value>) -> PathBuf {
        let folder = home.join(".grok/agent-host/sessions").join(id);
        std::fs::create_dir_all(&folder).expect("session folder");
        std::fs::write(
            folder.join("usage.json"),
            json!({"sessionId": id, "turns": turns}).to_string(),
        )
        .expect("session usage");
        folder
    }

    #[cfg(unix)]
    struct Denied {
        path: PathBuf,
        mode: u32,
    }

    #[cfg(unix)]
    impl Denied {
        fn arrange(path: &Path, mode: u32, still_open: impl Fn() -> bool) -> Self {
            use std::os::unix::fs::PermissionsExt;
            let before = std::fs::metadata(path)
                .expect("the path to deny")
                .permissions()
                .mode()
                & 0o7777;
            let guard = Denied {
                path: path.to_path_buf(),
                mode: before,
            };
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
                .expect("deny the path");
            assert!(
                !still_open(),
                "cannot arrange a denial on {}: this runner reads it anyway; run the tests unprivileged",
                path.display()
            );
            guard
        }

        fn read(file: &Path) -> Self {
            Self::arrange(file, 0o000, || std::fs::read(file).is_ok())
        }

        fn search(folder: &Path, inside: &Path) -> Self {
            Self::arrange(folder, 0o600, || std::fs::metadata(inside).is_ok())
        }
    }

    #[cfg(unix)]
    impl Drop for Denied {
        fn drop(&mut self) {
            use std::os::unix::fs::PermissionsExt;
            let _ =
                std::fs::set_permissions(&self.path, std::fs::Permissions::from_mode(self.mode));
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_denial_that_cannot_be_arranged_fails_loudly_and_every_denial_is_undone_on_panic() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("fixture root");
        let file = dir.path().join("usage.json");
        std::fs::write(&file, "{}").expect("fixture file");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640))
            .expect("fixture mode");
        let mode = || {
            std::fs::metadata(&file)
                .expect("fixture file")
                .permissions()
                .mode()
                & 0o7777
        };
        let setup = std::panic::catch_unwind(|| Denied::arrange(&file, 0o000, || true));
        let message = setup
            .err()
            .and_then(|panic| panic.downcast_ref::<String>().cloned())
            .expect("a setup that cannot deny the read fails loudly");
        assert!(message.contains("cannot arrange a denial"), "{message}");
        assert_eq!(mode(), 0o640, "the failed setup put the mode back");
        let failing = std::panic::catch_unwind(|| {
            let _denied = Denied::arrange(&file, 0o000, || false);
            assert_eq!(mode(), 0o000);
            panic!("an assertion fails while the file is denied");
        });
        assert!(failing.is_err());
        assert_eq!(mode(), 0o640, "the panic put the mode back");
    }

    #[cfg(unix)]
    #[test]
    fn a_grok_build_turn_stamp_without_a_model_survives_rescans_saves_and_the_partial_hour_rule() {
        let dir = tempfile::tempdir().expect("fixture home");
        let engine = Arc::new(
            aac_store::ops::open_engine(
                dir.path().join("store").to_str().expect("fixture path"),
                None,
                None,
            )
            .expect("open activity store"),
        );
        let now = aac_store::engine::now_ms() as i64 - 60_000;
        let hour = (now - 2 * 3_600_000) / 3_600_000 * 3_600_000 + 60_000;
        let at = |row: &mut Value, ms: i64, id: &str| {
            row["turnId"] = json!(id);
            row["endedAt"] = json!(aac_num::ecma::to_iso_string(ms).expect("turn date"));
        };
        let stamped = |ticks: u64| {
            let mut row = grok_two_model_turn(
                grok_model_usage(1_000, 0, 10, None),
                grok_model_usage(300, 100, 20, None),
                Some(ticks),
            );
            at(&mut row, hour, "t-1");
            row
        };
        let single = |id: &str, ms: i64, ticks: u64| {
            let mut row = grok_two_model_turn(
                grok_model_usage(50, 0, 5, Some(ticks)),
                grok_model_usage(0, 0, 0, None),
                None,
            );
            row["modelUsage"]
                .as_object_mut()
                .expect("models")
                .remove("grok-code-fast-1");
            at(&mut row, ms, id);
            row
        };
        let first = "78eef469-7f05-41ae-a0c8-8289db557342";
        let other = "9c0d6e1f-2a3b-4c5d-8e9f-0a1b2c3d4e5f";
        grok_session(dir.path(), first, vec![stamped(100_000_000)]);
        let locked = grok_session(
            dir.path(),
            other,
            vec![single("t-x", now - 4 * 3_600_000, 50_000_000)],
        )
        .join("usage.json");
        let read = |activity: &Value| {
            assert!(
                !activity
                    .to_string()
                    .contains(aac_usage::read::grok::UNALLOCATED_MODEL),
                "unallocated spend has no name anywhere in the answer: {activity}"
            );
            let grok = activity["providers"]
                .as_array()
                .expect("providers")
                .iter()
                .find(|row| row["provider"] == "grok")
                .cloned()
                .unwrap_or_else(|| panic!("grok provider: {activity}"));
            let mut models: Vec<String> = activity["models"]
                .as_array()
                .expect("models")
                .iter()
                .map(|row| row["model"].as_str().expect("model").to_owned())
                .collect();
            models.sort();
            (
                grok["totals"]["estimatedCostUsd"].as_f64().expect("cost"),
                grok["usageEvents"].as_u64().expect("events"),
                models,
            )
        };
        let models = vec!["grok-4.6".to_owned(), "grok-code-fast-1".to_owned()];
        let near = |cost: f64, want: f64| (cost - want).abs() < 1e-9;

        let (cost, events, names) = read(&grok_scan_pass(&engine, dir.path(), now));
        assert!(near(cost, 0.015), "clean read: {cost}");
        assert_eq!((events, &names), (3, &models));

        let denied = Denied::read(&locked);
        grok_session(dir.path(), first, vec![stamped(200_000_000)]);
        let (cost, events, names) = read(&grok_scan_pass(&engine, dir.path(), now + 60_000));
        assert!(
            near(cost, 0.015) || near(cost, 0.025),
            "a cost-only change in a partial read is neither lost nor doubled: {cost}"
        );
        assert_eq!((events, &names), (3, &models));

        grok_session(
            dir.path(),
            first,
            vec![
                stamped(200_000_000),
                single("t-3", hour + 60_000, 30_000_000),
            ],
        );
        let (cost, events, names) = read(&grok_scan_pass(&engine, dir.path(), now + 120_000));
        assert!(
            near(cost, 0.028),
            "a partial hour that grows keeps the stamp once: {cost}"
        );
        assert_eq!((events, &names), (4, &models));

        drop(denied);
        let (cost, events, names) = read(&grok_scan_pass(&engine, dir.path(), now + 180_000));
        assert!(near(cost, 0.028), "a clean read again: {cost}");
        assert_eq!((events, &names), (4, &models));
    }

    #[cfg(unix)]
    #[test]
    fn a_grok_build_fork_never_doubles_a_shared_turn_while_its_parent_cannot_be_read() {
        let dir = tempfile::tempdir().expect("fixture home");
        let engine = Arc::new(
            aac_store::ops::open_engine(
                dir.path().join("store").to_str().expect("fixture path"),
                None,
                None,
            )
            .expect("open activity store"),
        );
        let now = aac_store::engine::now_ms() as i64 - 60_000;
        let parent = "78eef469-7f05-41ae-a0c8-8289db557342";
        let fork = "5b79a1ec-6c7a-4f6a-bd1c-325403eef94a";
        let turn = |id: &str, at: i64, input: u64, read: u64, output: u64| {
            let usage = json!({"inputTokens": input, "outputTokens": output, "cachedReadTokens": read,
                "cacheCreationTokens": 0, "reasoningTokens": 0, "totalTokens": input + output, "modelCalls": 1});
            let mut row = usage.clone();
            row["turnId"] = json!(id);
            row["turnNumber"] = json!(1);
            row["endedAt"] = json!(aac_num::ecma::to_iso_string(at).expect("turn date"));
            row["primaryModelId"] = json!("grok-4.6");
            row["modelUsage"] = json!({ "grok-4.6": usage });
            row
        };
        let session = |id: &str, turns: Vec<Value>| grok_session(dir.path(), id, turns);
        let shared = turn("t-1", now - 2 * 3_600_000, 1_200, 1_000, 30);
        let parent_folder = session(parent, vec![shared.clone()]);
        let fork_folder = session(
            fork,
            vec![shared, turn("t-fork", now - 3_600_000, 400, 0, 40)],
        );
        std::fs::write(fork_folder.join("grok-fork"), parent).expect("fork mark");
        let pass = |at: i64| grok_scan_pass(&engine, dir.path(), at);
        let totals = |activity: &Value| {
            let grok = activity["providers"]
                .as_array()
                .expect("providers")
                .iter()
                .find(|row| row["provider"] == "grok")
                .unwrap_or_else(|| panic!("grok provider: {activity}"));
            (
                grok["totals"]["inputTokens"].as_u64(),
                grok["totals"]["outputTokens"].as_u64(),
                grok["totals"]["cacheReadTokens"].as_u64(),
            )
        };
        let once = (Some(600), Some(70), Some(1_000));
        let clean = pass(now);
        assert_eq!(totals(&clean), once, "a clean read counts each turn once");

        let usage = parent_folder.join("usage.json");
        let denied = Denied::read(&usage);
        let locked = pass(now + 60_000);
        drop(denied);
        assert_eq!(
            totals(&locked),
            once,
            "an unreadable parent's turn is not counted again through its fork"
        );
        let source = locked["sources"]
            .as_array()
            .expect("sources")
            .iter()
            .find(|source| source["tool"] == "grok")
            .cloned()
            .expect("the Grok Build source");
        assert_ne!(
            source["state"], "ok",
            "the locked read is partial: {source}"
        );

        let again = pass(now + 120_000);
        assert_eq!(
            totals(&again),
            once,
            "a clean read again counts each turn once"
        );
    }

    fn grok_store(dir: &Path) -> Arc<aac_store::engine::Engine> {
        Arc::new(
            aac_store::ops::open_engine(
                dir.join("store").to_str().expect("fixture path"),
                None,
                None,
            )
            .expect("open activity store"),
        )
    }

    fn grok_turn(id: &str, at: i64, input: u64, read: u64, output: u64) -> Value {
        let usage = json!({"inputTokens": input, "outputTokens": output, "cachedReadTokens": read,
            "cacheCreationTokens": 0, "reasoningTokens": 0, "totalTokens": input + output, "modelCalls": 1});
        let mut row = usage.clone();
        row["turnId"] = json!(id);
        row["turnNumber"] = json!(1);
        row["endedAt"] = json!(aac_num::ecma::to_iso_string(at).expect("turn date"));
        row["primaryModelId"] = json!("grok-4.6");
        row["modelUsage"] = json!({ "grok-4.6": usage });
        row
    }

    fn grok_source(activity: &Value) -> Value {
        activity["sources"]
            .as_array()
            .expect("sources")
            .iter()
            .find(|source| source["tool"] == "grok")
            .cloned()
            .unwrap_or_else(|| panic!("the Grok Build source: {activity}"))
    }

    fn grok_input(activity: &Value) -> u64 {
        activity["providers"]
            .as_array()
            .expect("providers")
            .iter()
            .find(|row| row["provider"] == "grok")
            .map_or(0, |row| {
                row["totals"]["inputTokens"].as_u64().expect("input tokens")
            })
    }

    fn grok_messages(engine: &aac_store::engine::Engine) -> usize {
        aac_store::activity::dump_messages(engine)
            .expect("messages")
            .len()
    }

    #[cfg(unix)]
    #[test]
    fn a_grok_build_session_folder_that_cannot_be_searched_keeps_its_saved_usage() {
        let dir = tempfile::tempdir().expect("fixture home");
        let engine = grok_store(dir.path());
        let now = aac_store::engine::now_ms() as i64 - 60_000;
        let folder = grok_session(
            dir.path(),
            "78eef469-7f05-41ae-a0c8-8289db557342",
            vec![grok_turn("t-1", now - 2 * 3_600_000, 100, 0, 0)],
        );
        let clean = grok_scan_pass(&engine, dir.path(), now);
        assert_eq!(grok_input(&clean), 100);
        assert_eq!(grok_messages(&engine), 1);
        let read_at = grok_source(&clean)["lastFullReadAt"].clone();
        assert_eq!(
            grok_source(&clean)["state"],
            "ok",
            "{}",
            grok_source(&clean)
        );

        let denied = Denied::search(&folder, &folder.join("usage.json"));
        let locked = grok_scan_pass(&engine, dir.path(), now + 60_000);
        drop(denied);
        assert_eq!(
            grok_input(&locked),
            100,
            "a folder that cannot be searched is not empty"
        );
        assert_eq!(grok_messages(&engine), 1);
        let source = grok_source(&locked);
        assert_ne!(
            source["state"], "ok",
            "the locked read is partial: {source}"
        );
        assert_eq!(
            source["lastFullReadAt"], read_at,
            "no full read is claimed: {source}"
        );

        let again = grok_scan_pass(&engine, dir.path(), now + 120_000);
        assert_eq!(grok_input(&again), 100);
        assert_eq!(grok_source(&again)["state"], "ok");
    }

    #[cfg(unix)]
    #[test]
    fn a_grok_build_fork_mark_that_cannot_be_read_never_counts_a_copied_turn_twice() {
        let dir = tempfile::tempdir().expect("fixture home");
        let engine = grok_store(dir.path());
        let now = aac_store::engine::now_ms() as i64 - 60_000;
        let parent = "78eef469-7f05-41ae-a0c8-8289db557342";
        let shared = grok_turn("t-1", now - 2 * 3_600_000, 100, 0, 0);
        grok_session(dir.path(), parent, vec![shared.clone()]);
        let fork = grok_session(
            dir.path(),
            "5b79a1ec-6c7a-4f6a-bd1c-325403eef94a",
            vec![shared, grok_turn("t-2", now - 3_600_000, 40, 0, 0)],
        );
        let mark = fork.join("grok-fork");
        std::fs::write(&mark, parent).expect("fork mark");
        assert_eq!(grok_input(&grok_scan_pass(&engine, dir.path(), now)), 140);

        let denied = Denied::read(&mark);
        let locked = grok_scan_pass(&engine, dir.path(), now + 60_000);
        let cold_dir = tempfile::tempdir().expect("cold store");
        let cold = grok_scan_pass(&grok_store(cold_dir.path()), dir.path(), now + 60_000);
        drop(denied);
        assert_eq!(grok_input(&locked), 140, "the copied turn keeps one owner");
        assert_ne!(grok_source(&locked)["state"], "ok");
        assert!(
            grok_input(&cold) <= 140,
            "a cold read never counts the copy: {}",
            grok_input(&cold)
        );
        assert_ne!(grok_source(&cold)["state"], "ok");

        let again = grok_scan_pass(&engine, dir.path(), now + 120_000);
        assert_eq!(grok_input(&again), 140);
        assert_eq!(grok_source(&again)["state"], "ok");
    }

    #[test]
    fn another_tools_file_budget_never_clears_grok_build_history() {
        let dir = tempfile::tempdir().expect("fixture home");
        let engine = grok_store(dir.path());
        let now = aac_store::engine::now_ms() as i64 - 60_000;
        grok_session(
            dir.path(),
            "78eef469-7f05-41ae-a0c8-8289db557342",
            vec![grok_turn("t-1", now - 2 * 3_600_000, 100, 0, 0)],
        );
        let vibe = dir.path().join(".vibe/logs/session/unified/vibe-many");
        std::fs::create_dir_all(vibe.join("journal")).expect("vibe journal");
        std::fs::write(
            vibe.join("meta.json"),
            json!({"session_id": "vibe-many", "config": {"active_model": "devstral", "model_name": "devstral"}})
                .to_string(),
        )
        .expect("vibe meta");
        for index in 0..=aac_usage::collector::MAX_FILES {
            std::fs::write(vibe.join(format!("journal/{index:05}.jsonl")), b"").expect("journal");
        }
        let mut baseline = false;
        for pass in 0..5 {
            let activity = grok_pass(&engine, dir.path(), now, &["grok"], None);
            let input = grok_input(&activity);
            let messages = grok_messages(&engine);
            if input == 100 {
                assert_eq!(messages, 1, "the Grok baseline history at pass {pass}");
                assert_eq!(
                    grok_source(&activity)["state"],
                    "ok",
                    "the Grok baseline at pass {pass}"
                );
                baseline = true;
                break;
            }
            assert_eq!(
                input, 0,
                "the Grok baseline returned a wrong total at pass {pass}"
            );
            assert_eq!(
                messages, 0,
                "the empty Grok baseline stored a message at pass {pass}"
            );
            assert!(pass < 4, "no Grok baseline input after 5 passes");
        }
        assert!(baseline);
        for step in 0..2 {
            let activity = grok_pass(
                &engine,
                dir.path(),
                now + step * 60_000,
                &["vibe", "grok"],
                None,
            );
            assert_eq!(
                grok_input(&activity),
                100,
                "the Vibe pass {step} lost the Grok total"
            );
            assert_eq!(
                grok_messages(&engine),
                1,
                "the Vibe pass {step} lost the Grok history"
            );
            assert_eq!(grok_source(&activity)["state"], "ok", "pass {step}");
        }
    }

    #[test]
    fn a_grok_build_parent_change_only_its_head_shows_moves_the_shared_turn_to_one_owner() {
        let dir = tempfile::tempdir().expect("fixture home");
        let engine = grok_store(dir.path());
        let now = aac_store::engine::now_ms() as i64 - 60_000;
        let at = now - 2 * 3_600_000;
        let parent = "78eef469-7f05-41ae-a0c8-8289db557342";
        let pad = |id: &str| grok_turn(id, at, 0, 0, 0);
        let parent_turns = |first: &str| {
            vec![
                grok_turn(first, at, 100, 0, 0),
                grok_turn("t-p2", at, 30, 0, 0),
                pad("t-z1"),
                pad("t-z2"),
            ]
        };
        let usage = grok_session(dir.path(), parent, parent_turns("t-p1")).join("usage.json");
        let fork = grok_session(
            dir.path(),
            "5b79a1ec-6c7a-4f6a-bd1c-325403eef94a",
            vec![
                grok_turn("t-c1", at, 100, 0, 0),
                grok_turn("t-c2", at, 40, 0, 0),
            ],
        );
        std::fs::write(fork.join("grok-fork"), parent).expect("fork mark");
        assert_eq!(grok_input(&grok_scan_pass(&engine, dir.path(), now)), 270);

        let before = std::fs::metadata(&usage).expect("parent");
        grok_session(dir.path(), parent, parent_turns("t-c1"));
        std::fs::File::options()
            .write(true)
            .open(&usage)
            .and_then(|file| file.set_modified(before.modified()?))
            .expect("keep the time");
        assert_eq!(
            std::fs::metadata(&usage).expect("parent").len(),
            before.len()
        );
        for step in 1..3 {
            let activity = grok_scan_pass(&engine, dir.path(), now + step * 60_000);
            assert_eq!(
                grok_input(&activity),
                170,
                "the shared turn has one owner, pass {step}"
            );
        }
        let fresh_dir = tempfile::tempdir().expect("fresh store");
        let fresh = grok_scan_pass(&grok_store(fresh_dir.path()), dir.path(), now + 180_000);
        assert_eq!(grok_input(&fresh), 170, "a fresh Store agrees");
    }

    #[test]
    fn a_capped_grok_build_message_page_converges_to_every_message() {
        let dir = tempfile::tempdir().expect("fixture home");
        let engine = grok_store(dir.path());
        let now = aac_store::engine::now_ms() as i64 - 60_000;
        let at = (now - 2 * 3_600_000) / 3_600_000 * 3_600_000 + 60_000;
        grok_session(
            dir.path(),
            "78eef469-7f05-41ae-a0c8-8289db557342",
            (0..100)
                .map(|index| grok_turn(&format!("t-{index:03}"), at + index, 1, 0, 0))
                .collect(),
        );
        let mut passes = 0;
        loop {
            passes += 1;
            assert!(
                passes <= 40,
                "messages converge within a bounded number of passes"
            );
            let activity = grok_pass(
                &engine,
                dir.path(),
                now + passes * 60_000,
                &["grok"],
                Some(6_000),
            );
            assert_eq!(
                grok_input(&activity),
                100,
                "hourly usage stays whole, pass {passes}"
            );
            let stored = grok_messages(&engine);
            let source = grok_source(&activity);
            if stored < 100 {
                assert_ne!(
                    source["state"], "ok",
                    "pass {passes}: {stored} of 100 messages: {source}"
                );
                continue;
            }
            assert_eq!(stored, 100);
            if source["state"] == "ok" {
                break;
            }
        }
    }

    #[test]
    fn grok_build_turn_and_model_totals_that_disagree_keep_the_measured_part_and_read_partial() {
        let dir = tempfile::tempdir().expect("fixture home");
        let engine = grok_store(dir.path());
        let now = aac_store::engine::now_ms() as i64 - 60_000;
        let mut short = grok_turn("t-1", now - 2 * 3_600_000, 40, 0, 0);
        short["inputTokens"] = json!(100);
        short["totalTokens"] = json!(100);
        grok_session(
            dir.path(),
            "78eef469-7f05-41ae-a0c8-8289db557342",
            vec![short],
        );
        for step in 0..2 {
            let activity = grok_scan_pass(&engine, dir.path(), now + step * 60_000);
            assert_eq!(grok_input(&activity), 40, "pass {step}");
            assert_ne!(grok_source(&activity)["state"], "ok", "pass {step}");
        }
    }

    const GROK_PARENT: &str = "78eef469-7f05-41ae-a0c8-8289db557342";
    const GROK_FORK: &str = "5b79a1ec-6c7a-4f6a-bd1c-325403eef94a";

    fn grok_reopened_pass(dir: &Path, at: i64, cap: Option<usize>) -> (Value, usize) {
        let engine = grok_store(dir);
        let activity = grok_pass(&engine, dir, at, &["grok"], cap);
        let stored = grok_messages(&engine);
        (activity, stored)
    }

    fn grok_message_inputs(dir: &Path) -> Vec<u64> {
        let engine = grok_store(dir);
        aac_store::activity::dump_messages(&engine)
            .expect("messages")
            .into_iter()
            .map(|(_, _, message)| message.i)
            .collect()
    }

    #[test]
    fn a_grok_build_fork_mark_with_a_zero_byte_never_counts_a_copied_turn_twice() {
        for (case, mark) in [
            ("trailing", format!("{GROK_PARENT}\0")),
            ("leading", format!("\0{GROK_PARENT}")),
            (
                "inside",
                format!("{}\0{}", &GROK_PARENT[..8], &GROK_PARENT[8..]),
            ),
            ("before the newline", format!("{GROK_PARENT}\0\n")),
        ] {
            let dir = tempfile::tempdir().expect("fixture home");
            let now = aac_store::engine::now_ms() as i64 - 60_000;
            let at = now - 2 * 3_600_000;
            let shared = grok_turn("t-1", at, 100, 0, 0);
            grok_session(dir.path(), GROK_PARENT, vec![shared.clone()]);
            let fork = grok_session(
                dir.path(),
                GROK_FORK,
                vec![shared, grok_turn("t-2", now - 3_600_000, 40, 0, 0)],
            );
            let path = fork.join("grok-fork");
            std::fs::write(&path, GROK_PARENT).expect("fork mark");
            let (clean, _) = grok_reopened_pass(dir.path(), now, None);
            assert_eq!(grok_input(&clean), 140, "{case}");
            std::fs::write(&path, &mark).expect("a mark with a zero byte");
            for step in 1..3 {
                let (next, _) = grok_reopened_pass(dir.path(), now + step * 60_000, None);
                assert_eq!(
                    grok_input(&next),
                    140,
                    "{case}: the copied turn keeps one owner, pass {step}"
                );
                assert_ne!(grok_source(&next)["state"], "ok", "{case}, pass {step}");
            }
            std::fs::write(&path, GROK_PARENT).expect("the mark again");
            let (mended, _) = grok_reopened_pass(dir.path(), now + 180_000, None);
            assert_eq!(grok_input(&mended), 140, "{case}");
            assert_eq!(grok_source(&mended)["state"], "ok", "{case}");
        }
    }

    fn grok_model_hours(prefix: &str, first: i64, models: std::ops::Range<usize>) -> Vec<Value> {
        (0..160)
            .map(|hour| {
                let mut row = grok_turn(
                    &format!("{prefix}-{hour:03}"),
                    first - hour * 3_600_000,
                    0,
                    0,
                    0,
                );
                let mut usage = serde_json::Map::new();
                for model in models.clone() {
                    usage.insert(
                        format!("grok-m{model:03}"),
                        json!({"inputTokens": 1, "outputTokens": 0, "cachedReadTokens": 0,
                            "cacheCreationTokens": 0, "reasoningTokens": 0, "totalTokens": 1}),
                    );
                }
                row["modelUsage"] = Value::Object(usage);
                row["inputTokens"] = json!(models.len());
                row["totalTokens"] = json!(models.len());
                row
            })
            .collect()
    }

    #[test]
    fn a_grok_build_fork_group_over_the_hourly_row_limit_lands_whole_across_passes() {
        let dir = tempfile::tempdir().expect("fixture home");
        let now = aac_store::engine::now_ms() as i64 - 60_000;
        let first = (now - 2 * 3_600_000) / 3_600_000 * 3_600_000 + 60_000;
        grok_session(
            dir.path(),
            GROK_PARENT,
            grok_model_hours("p", first, 0..157),
        );
        let fork = grok_session(
            dir.path(),
            GROK_FORK,
            grok_model_hours("f", first, 157..314),
        );
        std::fs::write(fork.join("grok-fork"), GROK_PARENT).expect("fork mark");
        let whole = 2 * 160 * 157;
        let mut passes = 0;
        loop {
            passes += 1;
            assert!(passes <= 8, "the group lands within 8 passes");
            let (activity, stored) = grok_reopened_pass(dir.path(), now + passes * 60_000, None);
            let input = grok_input(&activity);
            assert!(
                input <= whole,
                "nothing is counted twice, pass {passes}: {input}"
            );
            if grok_source(&activity)["state"] == "ok" {
                assert_eq!(input, whole, "pass {passes}");
                assert_eq!(stored, whole as usize, "pass {passes}");
                break;
            }
        }
        assert!(passes > 1, "the group needs more than one reply");
        let (again, _) = grok_reopened_pass(dir.path(), now + 600_000, None);
        assert_eq!(grok_input(&again), whole);
        assert_eq!(grok_source(&again)["state"], "ok");
    }

    #[test]
    fn a_grok_build_session_over_the_hourly_row_limit_lands_whole_across_passes() {
        let dir = tempfile::tempdir().expect("fixture home");
        let now = aac_store::engine::now_ms() as i64 - 60_000;
        let first = (now - 2 * 3_600_000) / 3_600_000 * 3_600_000 + 60_000;
        grok_session(
            dir.path(),
            GROK_PARENT,
            grok_model_hours("t", first, 0..313),
        );
        let whole = 160 * 313;
        let mut passes = 0;
        loop {
            passes += 1;
            assert!(passes <= 8, "the session lands within 8 passes");
            let (activity, _) = grok_reopened_pass(dir.path(), now + passes * 60_000, None);
            let input = grok_input(&activity);
            assert!(input <= whole, "pass {passes}: {input}");
            if grok_source(&activity)["state"] == "ok" {
                assert_eq!(input, whole, "pass {passes}");
                break;
            }
        }
        assert!(passes > 1, "the session needs more than one reply");
    }

    #[test]
    fn a_grok_build_fork_of_a_gone_parent_read_in_message_pages_lands_its_usage_once() {
        let now = aac_store::engine::now_ms() as i64 - 60_000;
        let at = (now - 2 * 3_600_000) / 3_600_000 * 3_600_000 + 60_000;
        let recorded_mark = r#","recorded":true"#.len();
        for cap in (1_150 + recorded_mark..=2_500 + recorded_mark).step_by(150) {
            let dir = tempfile::tempdir().expect("fixture home");
            let fork = grok_session(
                dir.path(),
                GROK_FORK,
                (0..12)
                    .map(|index| grok_turn(&format!("t-{index:02}"), at + index, 2, 0, 0))
                    .collect(),
            );
            std::fs::write(fork.join("grok-fork"), GROK_PARENT).expect("fork mark");
            let mut passes = 0;
            loop {
                passes += 1;
                assert!(
                    passes <= 40,
                    "cap {cap}: the pages converge within 40 passes"
                );
                let (activity, stored) =
                    grok_reopened_pass(dir.path(), now + passes * 60_000, Some(cap));
                let input = grok_input(&activity);
                assert!(
                    input == 0 || input == 24,
                    "cap {cap}, pass {passes}: the usage lands once: {input}"
                );
                assert_ne!(
                    grok_source(&activity)["state"],
                    "no_usage",
                    "cap {cap}, pass {passes}: the fork's usage is never read as none"
                );
                if stored == 12 && grok_source(&activity)["state"] == "ok" {
                    assert_eq!(
                        input, 24,
                        "cap {cap}, pass {passes}: every message is in and the read is complete"
                    );
                    break;
                }
            }
            let (reopened, stored) = grok_reopened_pass(dir.path(), now + 3_000_000, None);
            assert_eq!(grok_input(&reopened), 24, "cap {cap}: the reopened Store");
            assert_eq!(stored, 12, "cap {cap}");
            assert_eq!(grok_source(&reopened)["state"], "ok", "cap {cap}");
        }
    }

    #[test]
    fn a_grok_build_fork_taking_over_a_gone_parents_turn_counts_it_once_through_capped_replies() {
        let dir = tempfile::tempdir().expect("fixture home");
        let now = aac_store::engine::now_ms() as i64 - 60_000;
        let at = (now - 2 * 3_600_000) / 3_600_000 * 3_600_000 + 60_000;
        let copied = grok_turn("t-copied", at, 100, 0, 0);
        let parent = grok_session(dir.path(), GROK_PARENT, vec![copied.clone()]);
        let (clean, _) = grok_reopened_pass(dir.path(), now, Some(6_000));
        assert_eq!(grok_input(&clean), 100);
        std::fs::remove_dir_all(&parent).expect("the parent is deleted");
        let mut turns = vec![copied];
        turns.extend(
            (0..100).map(|index| grok_turn(&format!("t-{index:03}"), at + index + 1, 1, 0, 0)),
        );
        let fork = grok_session(dir.path(), GROK_FORK, turns);
        std::fs::write(fork.join("grok-fork"), GROK_PARENT).expect("fork mark");
        let mut passes = 0;
        loop {
            passes += 1;
            assert!(
                passes <= 40,
                "the fork's messages converge within 40 passes"
            );
            let (activity, stored) =
                grok_reopened_pass(dir.path(), now + passes * 60_000, Some(6_000));
            assert_eq!(
                grok_input(&activity),
                200,
                "the copied turn is counted once, pass {passes} with {stored} messages"
            );
            if stored == 101 && grok_source(&activity)["state"] == "ok" {
                break;
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_restored_grok_build_parent_never_doubles_a_turn_its_unreadable_fork_owns() {
        let dir = tempfile::tempdir().expect("fixture home");
        let now = aac_store::engine::now_ms() as i64 - 60_000;
        let at = now - 2 * 3_600_000;
        let copied = grok_turn("t-copied", at, 100, 0, 0);
        let fork = grok_session(
            dir.path(),
            GROK_FORK,
            vec![copied.clone(), grok_turn("t-fork", at, 40, 0, 0)],
        );
        std::fs::write(fork.join("grok-fork"), GROK_PARENT).expect("fork mark");
        let (owned, _) = grok_reopened_pass(dir.path(), now, Some(6_000));
        assert_eq!(grok_input(&owned), 140, "the fork owns the copied turn");

        grok_session(dir.path(), GROK_PARENT, vec![copied]);
        let denied = Denied::read(&fork.join("usage.json"));
        for step in 1..3 {
            let (locked, _) = grok_reopened_pass(dir.path(), now + step * 60_000, Some(6_000));
            assert_eq!(
                grok_input(&locked),
                140,
                "the restored parent waits while its fork is unreadable, pass {step}"
            );
            assert_ne!(grok_source(&locked)["state"], "ok", "pass {step}");
        }
        drop(denied);
        let (readable, _) = grok_reopened_pass(dir.path(), now + 180_000, Some(6_000));
        assert_eq!(grok_input(&readable), 140);
        assert_eq!(grok_source(&readable)["state"], "ok");
    }

    #[test]
    fn a_grok_build_fork_of_a_gone_parent_with_more_turns_than_a_reply_lands_across_reopens() {
        let dir = tempfile::tempdir().expect("fixture home");
        let now = aac_store::engine::now_ms() as i64 - 60_000;
        let at = (now - 2 * 3_600_000) / 3_600_000 * 3_600_000 + 60_000;
        let fork = grok_session(
            dir.path(),
            GROK_FORK,
            (0..20_001)
                .map(|index| grok_turn(&format!("t-{index:05}"), at, 1, 0, 0))
                .collect(),
        );
        std::fs::write(fork.join("grok-fork"), GROK_PARENT).expect("fork mark");
        let (first, stored) = grok_reopened_pass(dir.path(), now, None);
        assert_eq!(
            grok_input(&first),
            20_001,
            "the hourly usage lands on the first pass"
        );
        assert_eq!(stored, 20_000);
        assert_ne!(grok_source(&first)["state"], "ok");
        let (second, stored) = grok_reopened_pass(dir.path(), now + 60_000, None);
        assert_eq!(grok_input(&second), 20_001);
        assert_eq!(stored, 20_001, "the next pass sends the last message");
        assert_eq!(
            grok_source(&second)["state"],
            "ok",
            "{}",
            grok_source(&second)
        );
    }

    #[test]
    fn a_grok_build_turn_whose_models_measured_nothing_keeps_the_saved_usage() {
        let dir = tempfile::tempdir().expect("fixture home");
        let now = aac_store::engine::now_ms() as i64 - 60_000;
        let at = now - 2 * 3_600_000;
        grok_session(
            dir.path(),
            GROK_PARENT,
            vec![grok_turn("t-1", at, 100, 0, 0)],
        );
        let (clean, _) = grok_reopened_pass(dir.path(), now, None);
        assert_eq!(grok_input(&clean), 100);
        let mut hollow = grok_turn("t-1", at, 0, 0, 0);
        hollow["inputTokens"] = json!(100);
        hollow["totalTokens"] = json!(100);
        grok_session(dir.path(), GROK_PARENT, vec![hollow]);
        for step in 1..3 {
            let (next, _) = grok_reopened_pass(dir.path(), now + step * 60_000, None);
            assert_eq!(
                grok_input(&next),
                100,
                "the saved usage is kept, pass {step}"
            );
            let source = grok_source(&next);
            assert_ne!(source["state"], "ok", "pass {step}: {source}");
            assert_ne!(source["state"], "no_usage", "pass {step}: {source}");
        }
    }

    fn grok_parts(engine: &aac_store::engine::Engine) -> Vec<(String, Value)> {
        let header = aac_store::analytics_cache::get(engine, "live/scanner2/ubuntu")
            .expect("header")
            .expect("a saved checkpoint");
        let header: Value = serde_json::from_slice(&header).expect("header json");
        header["parts"]
            .as_array()
            .expect("parts")
            .iter()
            .filter(|part| part[0] == "grok")
            .map(|part| {
                let key = format!(
                    "live/scanner2/ubuntu/grok/{:02x}",
                    part[1].as_u64().expect("bucket")
                );
                let bytes = aac_store::analytics_cache::get(engine, &key)
                    .expect("part")
                    .expect("part bytes");
                (key, serde_json::from_slice(&bytes).expect("part json"))
            })
            .collect()
    }

    fn fold_without_cost_basis(rows: &Value) -> Value {
        let mut folded: Vec<(Value, Value)> = Vec::new();
        for row in rows.as_array().expect("rows") {
            let mut key = row.clone();
            for field in ["i", "o", "cr", "cw", "c", "n", "a", "z", "costBasis"] {
                key.as_object_mut().expect("row").remove(field);
            }
            let mut plain = row.clone();
            plain.as_object_mut().expect("row").remove("costBasis");
            match folded.iter_mut().find(|(held, _)| *held == key) {
                Some((_, into)) => {
                    for field in ["i", "o", "cr", "cw", "n"] {
                        if let Some(add) = row[field].as_u64() {
                            into[field] = json!(into[field].as_u64().unwrap_or(0) + add);
                        }
                    }
                    into["c"] =
                        json!(into["c"].as_f64().unwrap_or(0.0) + row["c"].as_f64().unwrap_or(0.0));
                }
                None => folded.push((key, plain)),
            }
        }
        Value::Array(folded.into_iter().map(|(_, row)| row).collect())
    }

    fn release_78_rewrites_the_grok_parts(engine: &aac_store::engine::Engine) {
        for (key, mut part) in grok_parts(engine) {
            part.as_object_mut().expect("part").remove("costBasisKept");
            part["rows"] = fold_without_cost_basis(&part["rows"]);
            if part.get("srows").is_some() {
                part["srows"] = fold_without_cost_basis(&part["srows"]);
            }
            aac_store::analytics_cache::put(
                engine,
                &key,
                &serde_json::to_vec(&part).expect("part bytes"),
            )
            .expect("rewrite part");
        }
    }

    #[test]
    fn a_grok_build_checkpoint_release_78_folded_is_read_again_with_its_cost_basis() {
        let dir = tempfile::tempdir().expect("fixture home");
        let now = aac_store::engine::now_ms() as i64 - 60_000;
        let at = now - 2 * 3_600_000;
        let mut zero = grok_turn("t-zero", at, 7, 0, 0);
        zero["costUsdTicks"] = json!(0);
        zero["modelUsage"]["grok-4.6"]["costUsdTicks"] = json!(0);
        grok_session(
            dir.path(),
            GROK_PARENT,
            vec![grok_turn("t-own", at + 60_000, 5, 0, 0), zero],
        );
        let (clean, messages) = grok_reopened_pass(dir.path(), now, None);
        assert_eq!(grok_input(&clean), 12);
        let cost = grok_cost(&clean);
        assert!(cost > 0.0, "the unstamped tokens are priced: {clean}");
        {
            let engine = grok_store(dir.path());
            let parts = grok_parts(&engine);
            assert!(!parts.is_empty());
            release_78_rewrites_the_grok_parts(&engine);
            let folded: Vec<Value> = grok_parts(&engine)
                .into_iter()
                .flat_map(|(_, part)| part["rows"].as_array().cloned().unwrap_or_default())
                .collect();
            assert!(
                folded.iter().all(|row| row.get("costBasis").is_none()),
                "the fixture folds the stamped zero into the unstamped row: {folded:?}"
            );
        }
        for step in 1..3 {
            let (next, stored) = grok_reopened_pass(dir.path(), now + step * 60_000, None);
            assert_eq!(grok_input(&next), 12, "pass {step}");
            assert!(
                (grok_cost(&next) - cost).abs() < 1e-12,
                "pass {step}: the stamped zero is not priced again: {} vs {cost}",
                grok_cost(&next)
            );
            assert_eq!(stored, messages, "pass {step}: no message is stored twice");
            assert_eq!(grok_source(&next)["state"], "ok", "pass {step}");
            let engine = grok_store(dir.path());
            assert!(
                grok_parts(&engine)
                    .iter()
                    .all(|(_, part)| part["costBasisKept"] == true
                        && part["fingerprints"]
                            .as_object()
                            .is_some_and(|prints| !prints.is_empty())),
                "pass {step}"
            );
        }
    }

    #[test]
    fn a_grok_build_turn_total_without_model_usage_or_counters_keeps_the_saved_usage() {
        for shape in ["omitted", "empty"] {
            let dir = tempfile::tempdir().expect("fixture home");
            let now = aac_store::engine::now_ms() as i64 - 60_000;
            let at = now - 2 * 3_600_000;
            grok_session(
                dir.path(),
                GROK_PARENT,
                vec![grok_turn("t-1", at, 100, 0, 0)],
            );
            let (clean, _) = grok_reopened_pass(dir.path(), now, None);
            assert_eq!(grok_input(&clean), 100, "{shape}");
            let mut hollow = grok_turn("t-1", at, 0, 0, 0);
            hollow["totalTokens"] = json!(100);
            match shape {
                "omitted" => {
                    hollow.as_object_mut().expect("turn").remove("modelUsage");
                }
                _ => hollow["modelUsage"] = json!({}),
            }
            grok_session(dir.path(), GROK_PARENT, vec![hollow]);
            for step in 1..3 {
                let (next, _) = grok_reopened_pass(dir.path(), now + step * 60_000, None);
                assert_eq!(
                    grok_input(&next),
                    100,
                    "{shape}: the saved usage is kept, pass {step}"
                );
                let source = grok_source(&next);
                assert_ne!(source["state"], "ok", "{shape}, pass {step}: {source}");
                assert_ne!(
                    source["state"], "no_usage",
                    "{shape}, pass {step}: {source}"
                );
            }
        }
    }

    const AGENT_REPLY_CAP: usize = 8_389_504;
    const GROK_GRANDCHILD: &str = "c3d1f0a2-9b8e-4c7d-a6f5-e4d3c2b1a090";
    const GROK_OTHER: &str = "e1f2a3b4-c5d6-4e7f-8a9b-0c1d2e3f4a5b";

    fn grok_hours_pass(dir: &Path, at: i64, cap: usize) -> Value {
        let engine = grok_store(dir);
        grok_pass_with(&engine, dir, at, &["grok"], Some(cap), false)
    }

    fn grok_checkpoint_input(dir: &Path) -> u64 {
        let engine = grok_store(dir);
        grok_parts(&engine)
            .iter()
            .flat_map(|(_, part)| part["rows"].as_array().cloned().unwrap_or_default())
            .map(|row| row["i"].as_u64().unwrap_or(0))
            .sum()
    }

    #[test]
    fn a_grok_build_session_over_the_row_limit_and_the_reply_cap_lands_whole_and_stays() {
        let dir = tempfile::tempdir().expect("fixture home");
        let now = aac_store::engine::now_ms() as i64 - 60_000;
        let first = (now - 2 * 3_600_000) / 3_600_000 * 3_600_000 + 60_000;
        grok_session(
            dir.path(),
            GROK_PARENT,
            grok_stamped_hours("t", first, 0..313),
        );
        let whole = 160 * 313;
        let mut passes = 0;
        loop {
            passes += 1;
            assert!(passes <= 8, "the session lands within 8 passes");
            let activity = grok_hours_pass(dir.path(), now + passes * 60_000, AGENT_REPLY_CAP);
            let input = grok_input(&activity);
            assert!(input <= whole, "pass {passes}: {input}");
            if grok_source(&activity)["state"] == "ok" {
                assert_eq!(input, whole, "Analytics, pass {passes}");
                assert_eq!(
                    grok_checkpoint_input(dir.path()),
                    whole,
                    "the checkpoint, pass {passes}"
                );
                break;
            }
        }
        assert!(passes > 1, "the reply cap clips the first reader page");
        for step in 1..3 {
            let again = grok_hours_pass(dir.path(), now + (20 + step) * 60_000, AGENT_REPLY_CAP);
            assert_eq!(grok_input(&again), whole, "warm reopen {step}");
            assert_eq!(
                grok_checkpoint_input(dir.path()),
                whole,
                "warm reopen {step}"
            );
            assert_eq!(grok_source(&again)["state"], "ok", "warm reopen {step}");
        }
    }

    fn grok_stamped_hours(prefix: &str, first: i64, models: std::ops::Range<usize>) -> Vec<Value> {
        let count = models.len() as u64;
        grok_model_hours(prefix, first, models)
            .into_iter()
            .map(|mut row| {
                for usage in row["modelUsage"]
                    .as_object_mut()
                    .expect("model usage")
                    .values_mut()
                {
                    usage["costUsdTicks"] = json!(1_000u64);
                }
                row["costUsdTicks"] = json!(1_000 * count);
                row
            })
            .collect()
    }

    #[test]
    fn a_grok_build_stamped_fork_group_over_the_row_limit_lands_whole_under_the_reply_cap() {
        for messages in [false, true] {
            let dir = tempfile::tempdir().expect("fixture home");
            let now = aac_store::engine::now_ms() as i64 - 60_000;
            let first = (now - 2 * 3_600_000) / 3_600_000 * 3_600_000 + 60_000;
            grok_session(
                dir.path(),
                GROK_PARENT,
                grok_stamped_hours("p", first, 0..157),
            );
            let fork = grok_session(
                dir.path(),
                GROK_FORK,
                grok_stamped_hours("f", first, 157..314),
            );
            std::fs::write(fork.join("grok-fork"), GROK_PARENT).expect("fork mark");
            let whole = 2 * 160 * 157;
            let mut landed = false;
            let mut passes = 0;
            loop {
                passes += 1;
                assert!(
                    passes <= 12,
                    "messages {messages}: the group and its messages land within 12 passes"
                );
                let engine = grok_store(dir.path());
                let (activity, sent) = grok_pass_counted(
                    &engine,
                    dir.path(),
                    now + passes * 60_000,
                    &["grok"],
                    Some(AGENT_REPLY_CAP),
                    messages,
                );
                let stored = grok_messages(&engine);
                drop(engine);
                let input = grok_input(&activity);
                assert!(
                    input <= whole,
                    "messages {messages}, pass {passes}: {input}"
                );
                if landed {
                    assert_eq!(
                        sent, 0,
                        "messages {messages}, pass {passes}: landed rows are not sent again"
                    );
                }
                landed |= input == whole;
                if grok_source(&activity)["state"] == "ok" {
                    assert_eq!(input, whole, "messages {messages}, pass {passes}");
                    assert_eq!(
                        grok_checkpoint_input(dir.path()),
                        whole,
                        "messages {messages}, pass {passes}"
                    );
                    if messages {
                        assert_eq!(stored, whole as usize, "pass {passes}");
                    }
                    break;
                }
            }
            assert!(
                passes > 1,
                "messages {messages}: the reply cap needs more than one pass"
            );
            let again = grok_hours_pass(dir.path(), now + 900_000, AGENT_REPLY_CAP);
            assert_eq!(
                grok_input(&again),
                whole,
                "messages {messages}: warm reopen"
            );
            assert_eq!(
                grok_source(&again)["state"],
                "ok",
                "messages {messages}: warm reopen"
            );
        }
    }

    #[test]
    fn a_grok_build_turn_whose_only_total_is_in_its_model_usage_keeps_the_saved_usage() {
        let dir = tempfile::tempdir().expect("fixture home");
        let now = aac_store::engine::now_ms() as i64 - 60_000;
        let at = now - 2 * 3_600_000;
        grok_session(
            dir.path(),
            GROK_PARENT,
            vec![grok_turn("t-1", at, 100, 0, 0)],
        );
        let (clean, _) = grok_reopened_pass(dir.path(), now, None);
        assert_eq!(grok_input(&clean), 100);
        let hollow = json!({"turnId": "t-1", "endedAt": aac_num::ecma::to_iso_string(at).expect("turn date"),
            "modelUsage": {"grok-4.6": {"inputTokens": 0, "outputTokens": 0, "cachedReadTokens": 0,
                "cacheCreationTokens": 0, "reasoningTokens": 0, "totalTokens": 100}}});
        grok_session(dir.path(), GROK_PARENT, vec![hollow]);
        for step in 1..3 {
            let (next, _) = grok_reopened_pass(dir.path(), now + step * 60_000, None);
            assert_eq!(
                grok_input(&next),
                100,
                "the saved usage is kept, pass {step}"
            );
            let source = grok_source(&next);
            assert_ne!(source["state"], "ok", "pass {step}: {source}");
            assert_ne!(source["state"], "no_usage", "pass {step}: {source}");
        }
    }

    fn grok_chain(dir: &Path, now: i64) -> (PathBuf, PathBuf) {
        let at = now - 3 * 3_600_000;
        let root = grok_turn("t-1", at, 100, 0, 0);
        let middle = grok_turn("t-2", at + 60_000, 40, 0, 0);
        let parent = grok_session(dir, GROK_PARENT, vec![root.clone()]);
        let fork = grok_session(dir, GROK_FORK, vec![root.clone(), middle.clone()]);
        std::fs::write(fork.join("grok-fork"), GROK_PARENT).expect("fork mark");
        let grandchild = grok_session(
            dir,
            GROK_GRANDCHILD,
            vec![root, middle, grok_turn("t-3", now - 3_600_000, 60, 0, 0)],
        );
        std::fs::write(grandchild.join("grok-fork"), GROK_FORK).expect("fork mark");
        (parent, fork)
    }

    fn grok_other(dir: &Path, now: i64, more: bool) {
        let mut turns = vec![grok_turn("u-1", now - 2 * 3_600_000, 10, 0, 0)];
        if more {
            turns.push(grok_turn("u-2", now - 3_600_000 + 60_000, 5, 0, 0));
        }
        grok_session(dir, GROK_OTHER, turns);
    }

    #[test]
    fn a_grok_build_fork_chain_missing_its_middle_counts_each_copied_turn_once() {
        let dir = tempfile::tempdir().expect("fixture home");
        let now = aac_store::engine::now_ms() as i64 - 60_000;
        let (parent, fork) = grok_chain(dir.path(), now);
        grok_other(dir.path(), now, false);
        let (whole, stored) = grok_reopened_pass(dir.path(), now, None);
        assert_eq!(grok_input(&whole), 210);
        assert_eq!(stored, 4);
        assert_eq!(grok_source(&whole)["state"], "ok");
        std::fs::remove_dir_all(&fork).expect("the middle session is deleted");
        grok_other(dir.path(), now, true);
        for step in 1..3 {
            let (next, stored) = grok_reopened_pass(dir.path(), now + step * 60_000, None);
            assert_eq!(
                grok_input(&next),
                215,
                "each copied turn keeps one owner and the other session progresses, pass {step}"
            );
            assert_eq!(stored, 5, "pass {step}");
            assert_eq!(grok_source(&next)["state"], "ok", "pass {step}");
        }
        let usage = parent.join("usage.json");
        let kept = std::fs::read(&usage).expect("parent usage");
        std::fs::write(&usage, "{").expect("an unreadable parent");
        for step in 3..5 {
            let (next, _) = grok_reopened_pass(dir.path(), now + step * 60_000, None);
            assert_eq!(
                grok_input(&next),
                215,
                "ownership is unknown, so the saved usage is kept, pass {step}"
            );
            assert_ne!(grok_source(&next)["state"], "ok", "pass {step}");
        }
        std::fs::write(&usage, kept).expect("the parent again");
        let (mended, stored) = grok_reopened_pass(dir.path(), now + 300_000, None);
        assert_eq!(grok_input(&mended), 215);
        assert_eq!(stored, 5);
        assert_eq!(grok_source(&mended)["state"], "ok");

        let fresh = tempfile::tempdir().expect("fixture home");
        let (_, fork) = grok_chain(fresh.path(), now);
        std::fs::remove_dir_all(&fork).expect("the middle session is gone");
        grok_other(fresh.path(), now, true);
        for step in 0..2 {
            let (cold, stored) = grok_reopened_pass(fresh.path(), now + step * 60_000, None);
            assert_eq!(grok_input(&cold), 215, "a fresh Store, pass {step}");
            assert_eq!(stored, 5, "a fresh Store, pass {step}");
            assert_eq!(
                grok_source(&cold)["state"],
                "ok",
                "a fresh Store, pass {step}"
            );
        }
    }

    const GROK_EARLY_ROOT: &str = "1a2b3c4d-5e6f-4a7b-8c9d-0e1f2a3b4c5d";
    const GROK_LATE_ROOT: &str = "2b3c4d5e-6f7a-4b8c-9d0e-1f2a3b4c5d6e";

    fn grok_two_orphans(dir: &Path, now: i64) -> PathBuf {
        let at = now - 3 * 3_600_000;
        let root = grok_turn("t-1", at, 100, 0, 0);
        let middle = grok_turn("t-2", at + 60_000, 40, 0, 0);
        let early = grok_session(dir, GROK_FORK, vec![root.clone(), middle.clone()]);
        std::fs::write(early.join("grok-fork"), GROK_EARLY_ROOT).expect("fork mark");
        let late = grok_session(
            dir,
            GROK_GRANDCHILD,
            vec![root, middle, grok_turn("t-3", now - 3_600_000, 60, 0, 0)],
        );
        std::fs::write(late.join("grok-fork"), GROK_LATE_ROOT).expect("fork mark");
        early
    }

    fn grok_waits_at_200(dir: &Path, now: i64, case: &str) {
        for step in 1..3 {
            let (next, _) = grok_reopened_pass(dir, now + step * 60_000, None);
            assert_eq!(
                grok_input(&next),
                200,
                "{case}: the saved usage is kept and nothing is counted twice, pass {step}"
            );
            assert_ne!(grok_source(&next)["state"], "ok", "{case}, pass {step}");
        }
    }

    fn grok_mended_at_200(dir: &Path, now: i64, case: &str) {
        let (mended, _) = grok_reopened_pass(dir, now + 300_000, None);
        assert_eq!(grok_input(&mended), 200, "{case}");
        assert_eq!(grok_source(&mended)["state"], "ok", "{case}");
    }

    #[test]
    fn a_later_grok_build_orphan_waits_while_an_earlier_one_is_malformed() {
        let dir = tempfile::tempdir().expect("fixture home");
        let now = aac_store::engine::now_ms() as i64 - 60_000;
        let early = grok_two_orphans(dir.path(), now);
        let (clean, _) = grok_reopened_pass(dir.path(), now, None);
        assert_eq!(grok_input(&clean), 200);
        assert_eq!(grok_source(&clean)["state"], "ok");
        let usage = early.join("usage.json");
        let kept = std::fs::read(&usage).expect("earlier orphan");
        std::fs::write(&usage, "{").expect("a malformed earlier orphan");
        grok_waits_at_200(dir.path(), now, "malformed");
        std::fs::write(&usage, kept).expect("the earlier orphan again");
        grok_mended_at_200(dir.path(), now, "malformed");
    }

    #[cfg(unix)]
    #[test]
    fn a_later_grok_build_orphan_waits_while_an_earlier_one_is_denied() {
        let dir = tempfile::tempdir().expect("fixture home");
        let now = aac_store::engine::now_ms() as i64 - 60_000;
        let early = grok_two_orphans(dir.path(), now);
        let (clean, _) = grok_reopened_pass(dir.path(), now, None);
        assert_eq!(grok_input(&clean), 200);
        let denied = Denied::read(&early.join("usage.json"));
        grok_waits_at_200(dir.path(), now, "denied");
        drop(denied);
        grok_mended_at_200(dir.path(), now, "denied");
    }

    #[test]
    fn a_grok_build_orphan_waits_while_a_loose_session_in_its_folder_cannot_be_read() {
        let dir = tempfile::tempdir().expect("fixture home");
        let now = aac_store::engine::now_ms() as i64 - 60_000;
        let (parent, fork) = grok_chain(dir.path(), now);
        std::fs::remove_dir_all(&fork).expect("the middle session is gone");
        let (clean, _) = grok_reopened_pass(dir.path(), now, None);
        assert_eq!(grok_input(&clean), 200);
        assert_eq!(grok_source(&clean)["state"], "ok");
        let usage = parent.join("usage.json");
        let kept = std::fs::read(&usage).expect("parent usage");
        std::fs::write(parent.join("grok-fork"), b"\0").expect("an unreadable fork mark");
        std::fs::write(&usage, "{").expect("an unreadable parent");
        grok_waits_at_200(dir.path(), now, "loose");
        std::fs::remove_file(parent.join("grok-fork")).expect("the mark is mended");
        std::fs::write(&usage, kept).expect("the parent again");
        grok_mended_at_200(dir.path(), now, "loose");
    }

    fn grok_incomplete_zero(dir: &Path, at: i64, on_model: bool) {
        let mut zero = json!({"turnId": "t-1", "turnNumber": 1,
            "endedAt": aac_num::ecma::to_iso_string(at).expect("turn date"),
            "primaryModelId": "grok-4.6", "inputTokens": 0, "outputTokens": 0, "cachedReadTokens": 0,
            "cacheCreationTokens": 0, "reasoningTokens": 0,
            "modelUsage": {"grok-4.6": {"inputTokens": 0, "outputTokens": 0, "cachedReadTokens": 0,
                "cacheCreationTokens": 0, "reasoningTokens": 0}}});
        if on_model {
            zero["modelUsage"]["grok-4.6"]["usageIsIncomplete"] = json!(true);
        } else {
            zero["usageIsIncomplete"] = json!(true);
        }
        grok_session(dir, GROK_PARENT, vec![zero]);
    }

    #[test]
    fn a_grok_build_turn_flagged_incomplete_with_zero_counters_keeps_the_saved_usage() {
        for on_model in [false, true] {
            let dir = tempfile::tempdir().expect("fixture home");
            let now = aac_store::engine::now_ms() as i64 - 60_000;
            let at = now - 2 * 3_600_000;
            grok_session(
                dir.path(),
                GROK_PARENT,
                vec![grok_turn("t-1", at, 100, 0, 0)],
            );
            let (clean, _) = grok_reopened_pass(dir.path(), now, None);
            assert_eq!(grok_input(&clean), 100);
            grok_incomplete_zero(dir.path(), at, on_model);
            for step in 1..3 {
                let (next, _) = grok_reopened_pass(dir.path(), now + step * 60_000, None);
                assert_eq!(
                    grok_input(&next),
                    100,
                    "flag on the model {on_model}: the saved usage is kept, pass {step}"
                );
                assert_eq!(
                    grok_checkpoint_input(dir.path()),
                    100,
                    "flag on the model {on_model}, pass {step}"
                );
                let source = grok_source(&next);
                assert_ne!(
                    source["state"], "ok",
                    "flag on the model {on_model}, pass {step}: {source}"
                );
                assert_ne!(
                    source["state"], "no_usage",
                    "flag on the model {on_model}, pass {step}: {source}"
                );
            }
            grok_session(
                dir.path(),
                GROK_PARENT,
                vec![grok_turn("t-1", at, 100, 0, 0)],
            );
            let (mended, _) = grok_reopened_pass(dir.path(), now + 300_000, None);
            assert_eq!(grok_input(&mended), 100, "flag on the model {on_model}");
            assert_eq!(
                grok_source(&mended)["state"],
                "ok",
                "flag on the model {on_model}"
            );
        }
    }

    const GROK_TAIL_ROOT: &str = "fa1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d";

    fn grok_settle(
        dir: &Path,
        from: i64,
        cap: usize,
        expected: u64,
        most: u64,
        label: &str,
    ) -> i64 {
        let mut passes = 0;
        loop {
            passes += 1;
            assert!(passes <= 40, "{label}: settles within 40 passes");
            let at = from + passes * 60_000;
            let activity = grok_hours_pass(dir, at, cap);
            let input = grok_input(&activity);
            let saved = grok_checkpoint_input(dir);
            assert!(
                input <= most && saved <= most,
                "{label}: a turn is never counted by two owners, pass {passes}: Analytics {input}, checkpoint {saved}"
            );
            if saved == expected && grok_source(&activity)["state"] == "ok" {
                return at;
            }
        }
    }

    #[test]
    fn a_grok_build_turn_moving_between_an_orphan_and_a_readable_group_never_counts_twice_under_a_capped_reply()
     {
        for cap in [2_300usize, 3_600, 6_000] {
            let dir = tempfile::tempdir().expect("fixture home");
            let now = aac_store::engine::now_ms() as i64 - 60_000;
            let at = (now - 6 * 3_600_000) / 3_600_000 * 3_600_000 + 60_000;
            let first = grok_turn("t-1", at, 100, 0, 0);
            let second = grok_turn("t-2", at + 60_000, 5, 0, 0);
            let orphan = grok_session(
                dir.path(),
                GROK_FORK,
                vec![
                    first.clone(),
                    second.clone(),
                    grok_turn("o-1", at + 3_600_000, 10, 0, 0),
                    grok_turn("o-2", at + 2 * 3_600_000, 20, 0, 0),
                ],
            );
            std::fs::write(orphan.join("grok-fork"), GROK_TAIL_ROOT).expect("fork mark");
            let label = format!("cap {cap}");
            let alone = grok_settle(dir.path(), now, cap, 135, 135, &label);
            let own = vec![
                grok_turn("g-1", at + 3 * 3_600_000, 25, 0, 0),
                grok_turn("g-2", at + 4 * 3_600_000, 35, 0, 0),
            ];
            let mut both = vec![first, second.clone()];
            both.extend(own.clone());
            grok_session(dir.path(), GROK_PARENT, both);
            let taken = grok_settle(
                dir.path(),
                alone,
                cap,
                195,
                195,
                &format!("{label}, the readable group takes both turns"),
            );
            let mut kept = vec![second];
            kept.extend(own);
            grok_session(dir.path(), GROK_PARENT, kept);
            let given = grok_settle(
                dir.path(),
                taken,
                cap,
                195,
                195,
                &format!("{label}, the readable group gives one turn back"),
            );
            for step in 1..3 {
                let again = grok_hours_pass(dir.path(), given + step * 60_000, cap);
                assert_eq!(grok_input(&again), 195, "{label}, warm {step}");
                assert_eq!(grok_source(&again)["state"], "ok", "{label}, warm {step}");
            }
        }
    }

    #[test]
    fn a_grok_build_turn_taken_over_from_an_orphan_never_counts_twice_at_the_agent_reply_cap() {
        let dir = tempfile::tempdir().expect("fixture home");
        let now = aac_store::engine::now_ms() as i64 - 60_000;
        let first = (now - 2 * 3_600_000) / 3_600_000 * 3_600_000 + 60_000;
        let shared = grok_stamped_hours("s", first, 0..313);
        let mut held = shared.clone();
        held.push(grok_turn("o-1", first - 40 * 60_000, 30, 0, 0));
        let orphan = grok_session(dir.path(), GROK_FORK, held);
        std::fs::write(orphan.join("grok-fork"), GROK_TAIL_ROOT).expect("fork mark");
        let part = 160 * 313;
        let settled = grok_settle(
            dir.path(),
            now,
            AGENT_REPLY_CAP,
            part + 30,
            part + 30,
            "agent cap, the orphan alone",
        );
        let mut turns = shared;
        turns.extend(grok_stamped_hours("g", first, 0..313));
        grok_session(dir.path(), GROK_PARENT, turns);
        let whole = 2 * part + 30;
        let done = grok_settle(
            dir.path(),
            settled,
            AGENT_REPLY_CAP,
            whole,
            whole,
            "agent cap, the readable group takes the shared turns",
        );
        for step in 1..3 {
            let again = grok_hours_pass(dir.path(), done + step * 60_000, AGENT_REPLY_CAP);
            assert!(grok_input(&again) <= whole, "warm {step}");
            assert_eq!(grok_checkpoint_input(dir.path()), whole, "warm {step}");
            assert_eq!(grok_source(&again)["state"], "ok", "warm {step}");
        }
    }

    fn grok_orphan_lands_first(dir: &Path) -> bool {
        let sessions = std::fs::canonicalize(dir.join(".grok").join("agent-host").join("sessions"))
            .expect("canonical sessions dir");
        let key =
            |id: &str| aac_usage::util::filekey("grok", &sessions.join(id).join("usage.json"));
        key(GROK_TAIL_ROOT) < key(GROK_PARENT)
    }

    fn grok_donor_home(build: impl Fn(&Path) -> PathBuf) -> (tempfile::TempDir, PathBuf) {
        for _ in 0..64 {
            let dir = tempfile::tempdir().expect("fixture home");
            let donor = build(dir.path());
            if grok_orphan_lands_first(dir.path()) {
                return (dir, donor);
            }
        }
        panic!("no fixture home in 64 tries orders the orphan's file before its donor's");
    }

    fn grok_small_donor(dir: &Path, at: i64) -> PathBuf {
        let first = grok_turn("t-1", at, 100, 0, 0);
        let second = grok_turn("t-2", at + 60_000, 5, 0, 0);
        let orphan = grok_session(
            dir,
            GROK_FORK,
            vec![
                first.clone(),
                second.clone(),
                grok_turn("o-1", at + 3_600_000, 10, 0, 0),
                grok_turn("o-2", at + 2 * 3_600_000, 20, 0, 0),
            ],
        );
        std::fs::write(orphan.join("grok-fork"), GROK_TAIL_ROOT).expect("fork mark");
        grok_session(
            dir,
            GROK_PARENT,
            vec![
                first,
                second,
                grok_turn("g-1", at + 3 * 3_600_000, 25, 0, 0),
                grok_turn("g-2", at + 4 * 3_600_000, 35, 0, 0),
            ],
        )
    }

    fn grok_give_back_small(deleted: bool) {
        for cap in [2_300usize, 3_600, 6_000] {
            let now = aac_store::engine::now_ms() as i64 - 60_000;
            let at = (now - 6 * 3_600_000) / 3_600_000 * 3_600_000 + 60_000;
            let (dir, donor) = grok_donor_home(|dir| grok_small_donor(dir, at));
            let label = format!("cap {cap}, donor deleted {deleted}");
            let held = grok_settle(dir.path(), now, cap, 195, 195, &label);
            let expected = if deleted {
                std::fs::remove_dir_all(&donor).expect("the donor is deleted");
                195
            } else {
                grok_session(
                    dir.path(),
                    GROK_PARENT,
                    vec![
                        grok_turn("g-1", at + 3 * 3_600_000, 25, 0, 0),
                        grok_turn("g-2", at + 4 * 3_600_000, 35, 0, 0),
                    ],
                );
                195
            };
            let given = grok_settle(dir.path(), held, cap, expected, 195, &label);
            for step in 1..3 {
                let again = grok_hours_pass(dir.path(), given + step * 60_000, cap);
                assert_eq!(grok_input(&again), expected, "{label}, warm {step}");
                assert_eq!(grok_source(&again)["state"], "ok", "{label}, warm {step}");
            }
        }
    }

    #[test]
    fn a_grok_build_group_dropping_every_turn_it_shared_with_an_orphan_never_counts_one_twice_under_a_capped_reply()
     {
        grok_give_back_small(false);
    }

    #[test]
    fn a_deleted_grok_build_group_that_shared_turns_with_an_orphan_never_counts_one_twice_under_a_capped_reply()
     {
        grok_give_back_small(true);
    }

    fn grok_give_back_at_the_agent_cap(deleted: bool, shared: usize, tail: usize) {
        let now = aac_store::engine::now_ms() as i64 - 60_000;
        let first = (now - 2 * 3_600_000) / 3_600_000 * 3_600_000 + 60_000;
        let part = 160 * shared as u64;
        let (dir, donor) = grok_donor_home(|dir| {
            let both = grok_stamped_hours("s", first, 0..shared);
            let mut held = both.clone();
            held.push(grok_turn("o-1", first - 40 * 60_000, 30, 0, 0));
            let orphan = grok_session(dir, GROK_FORK, held);
            std::fs::write(orphan.join("grok-fork"), GROK_TAIL_ROOT).expect("fork mark");
            let mut turns = both;
            turns.extend(grok_stamped_hours("g", first, 0..tail));
            grok_session(dir, GROK_PARENT, turns)
        });
        let label = format!("agent cap, donor deleted {deleted}");
        let whole = part + 160 * tail as u64 + 30;
        let held = grok_settle(dir.path(), now, AGENT_REPLY_CAP, whole, whole, &label);
        let expected = if deleted {
            std::fs::remove_dir_all(&donor).expect("the donor is deleted");
            part + 30
        } else {
            grok_session(
                dir.path(),
                GROK_PARENT,
                grok_stamped_hours("g", first, 0..tail),
            );
            whole
        };
        let given = grok_settle(dir.path(), held, AGENT_REPLY_CAP, expected, whole, &label);
        for step in 1..3 {
            let again = grok_hours_pass(dir.path(), given + step * 60_000, AGENT_REPLY_CAP);
            let input = grok_input(&again);
            assert!(input <= whole, "{label}, warm {step}: Analytics {input}");
            assert_eq!(
                grok_checkpoint_input(dir.path()),
                expected,
                "{label}, warm {step}"
            );
            assert_eq!(grok_source(&again)["state"], "ok", "{label}, warm {step}");
        }
    }

    #[test]
    fn a_grok_build_group_dropping_every_turn_it_shared_with_an_orphan_never_counts_one_twice_at_the_agent_reply_cap()
     {
        grok_give_back_at_the_agent_cap(false, 300, 1);
    }

    #[test]
    fn a_deleted_grok_build_group_that_shared_turns_with_an_orphan_never_counts_one_twice_at_the_agent_reply_cap()
     {
        grok_give_back_at_the_agent_cap(true, 300, 300);
    }

    #[test]
    fn a_grok_build_reply_cut_between_rows_sharing_a_cursor_key_never_loses_one() {
        let now = aac_store::engine::now_ms() as i64 - 60_000;
        let at = (now - 12 * 3_600_000) / 3_600_000 * 3_600_000 + 60_000;
        let mut zero = grok_turn("t-zero", at + 60_000, 7, 0, 0);
        zero["costUsdTicks"] = json!(0);
        zero["modelUsage"]["grok-4.6"]["costUsdTicks"] = json!(0);
        let mut turns = vec![grok_turn("t-own", at, 5, 0, 0), zero];
        turns.extend(
            (1..=10).map(|hour| grok_turn(&format!("t-{hour:02}"), at + hour * 3_600_000, 1, 0, 0)),
        );
        for messages in [false, true] {
            for cap in (1_150..=2_000).step_by(25) {
                let dir = tempfile::tempdir().expect("fixture home");
                grok_session(dir.path(), GROK_PARENT, turns.clone());
                let first = {
                    let engine = grok_store(dir.path());
                    grok_pass_with(&engine, dir.path(), now, &["grok"], Some(cap), messages)
                };
                assert!(grok_input(&first) <= 22, "cap {cap}, messages {messages}");
                let mut passes = 0;
                loop {
                    passes += 1;
                    assert!(
                        passes <= 8,
                        "cap {cap}, messages {messages}: lands within 8 passes"
                    );
                    let activity = {
                        let engine = grok_store(dir.path());
                        grok_pass_with(
                            &engine,
                            dir.path(),
                            now + passes * 60_000,
                            &["grok"],
                            Some(AGENT_REPLY_CAP),
                            messages,
                        )
                    };
                    let input = grok_input(&activity);
                    assert!(input <= 22, "cap {cap}, messages {messages}: {input}");
                    if grok_source(&activity)["state"] == "ok" {
                        assert_eq!(
                            input, 22,
                            "cap {cap}, messages {messages}: the stamped zero and the unstamped row both land"
                        );
                        break;
                    }
                }
            }
        }
    }

    #[test]
    fn a_grok_build_cost_only_turn_with_a_partial_charge_keeps_its_saved_cost() {
        for level in ["turn", "model"] {
            let dir = tempfile::tempdir().expect("fixture home");
            let now = aac_store::engine::now_ms() as i64 - 60_000;
            let at = now - 2 * 3_600_000;
            let mut charged = grok_turn("t-1", at, 0, 0, 0);
            charged["costUsdTicks"] = json!(50_000_000u64);
            charged["modelUsage"]["grok-4.6"]["costUsdTicks"] = json!(50_000_000u64);
            grok_session(dir.path(), GROK_PARENT, vec![charged.clone()]);
            let (clean, _) = grok_reopened_pass(dir.path(), now, None);
            assert!(
                (grok_cost(&clean) - 0.005).abs() < 1e-12,
                "{level}: the complete charge is saved: {}",
                grok_cost(&clean)
            );
            let mut flagged = charged;
            match level {
                "turn" => flagged["costIsPartial"] = json!(true),
                _ => flagged["modelUsage"]["grok-4.6"]["costIsPartial"] = json!(true),
            }
            grok_session(dir.path(), GROK_PARENT, vec![flagged]);
            for step in 1..3 {
                let (next, _) = grok_reopened_pass(dir.path(), now + step * 60_000, None);
                assert!(
                    (grok_cost(&next) - 0.005).abs() < 1e-12,
                    "{level}, pass {step}: the saved charge is kept: {}",
                    grok_cost(&next)
                );
                let source = grok_source(&next);
                assert_ne!(source["state"], "ok", "{level}, pass {step}: {source}");
                assert_ne!(
                    source["state"], "no_usage",
                    "{level}, pass {step}: {source}"
                );
            }
        }
    }

    #[test]
    fn a_grok_build_fork_mark_that_names_no_parent_never_counts_a_copied_turn_twice() {
        let dir = tempfile::tempdir().expect("fixture home");
        let now = aac_store::engine::now_ms() as i64 - 60_000;
        let at = now - 2 * 3_600_000;
        let shared = grok_turn("t-1", at, 100, 0, 0);
        grok_session(dir.path(), GROK_PARENT, vec![shared.clone()]);
        let fork = grok_session(
            dir.path(),
            GROK_FORK,
            vec![shared, grok_turn("t-2", now - 3_600_000, 40, 0, 0)],
        );
        let mark = fork.join("grok-fork");
        std::fs::write(&mark, GROK_PARENT).expect("fork mark");
        assert_eq!(
            grok_input(&grok_reopened_pass(dir.path(), now, None).0),
            140
        );
        std::fs::write(&mark, "").expect("an empty mark");
        let (empty, _) = grok_reopened_pass(dir.path(), now + 60_000, None);
        assert_eq!(grok_input(&empty), 140, "the copied turn keeps one owner");
        assert_ne!(grok_source(&empty)["state"], "ok");
        std::fs::write(&mark, GROK_PARENT).expect("the mark again");
        let (again, _) = grok_reopened_pass(dir.path(), now + 120_000, None);
        assert_eq!(grok_input(&again), 140);
        assert_eq!(grok_source(&again)["state"], "ok");
    }

    #[test]
    fn a_grok_build_turn_completed_after_a_partial_read_corrects_its_saved_message() {
        let dir = tempfile::tempdir().expect("fixture home");
        let now = aac_store::engine::now_ms() as i64 - 60_000;
        let at = (now - 2 * 3_600_000) / 3_600_000 * 3_600_000 + 60_000;
        let mut early = grok_turn("t-1", at, 40, 0, 0);
        early["usageIsIncomplete"] = json!(true);
        grok_session(dir.path(), GROK_PARENT, vec![early]);
        let (first, _) = grok_reopened_pass(dir.path(), now, None);
        assert_eq!(grok_input(&first), 40);
        assert_eq!(grok_message_inputs(dir.path()), [40]);
        grok_session(
            dir.path(),
            GROK_PARENT,
            vec![grok_turn("t-1", at, 100, 0, 0)],
        );
        for step in 1..3 {
            let (next, _) = grok_reopened_pass(dir.path(), now + step * 60_000, None);
            assert_eq!(grok_input(&next), 100, "pass {step}");
            assert_eq!(
                grok_message_inputs(dir.path()),
                [100],
                "the saved message is the completed turn, pass {step}"
            );
        }

        let paged = tempfile::tempdir().expect("paged home");
        let turns = |late: u64| -> Vec<Value> {
            (0..100)
                .map(|index| {
                    let input = if index == 80 { late } else { 1 };
                    grok_turn(&format!("t-{index:03}"), at + index, input, 0, 0)
                })
                .collect()
        };
        grok_session(paged.path(), GROK_PARENT, turns(1));
        let converge = |from: i64, expected: u64| {
            let mut passes = 0;
            loop {
                passes += 1;
                assert!(passes <= 40, "messages converge within 40 passes");
                let (activity, stored) =
                    grok_reopened_pass(paged.path(), from + passes * 60_000, Some(6_000));
                assert_eq!(grok_input(&activity), 99 + expected, "pass {passes}");
                if stored == 100 && grok_source(&activity)["state"] == "ok" {
                    break;
                }
            }
        };
        converge(now, 1);
        grok_session(paged.path(), GROK_PARENT, turns(7));
        converge(now + 41 * 60_000, 7);
        let inputs = grok_message_inputs(paged.path());
        assert_eq!(inputs.len(), 100);
        assert_eq!(
            inputs.iter().sum::<u64>(),
            106,
            "the revised message past the first page is saved: {inputs:?}"
        );
    }

    #[test]
    fn the_dashboards_scan_request_asks_the_scanner_for_grok_build() {
        let kinds = aac_providers::scanner_kinds()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let request = scan_request(&kinds, 0, json!({}), false, None, true);
        let kinds_of = |request: &Value| -> Vec<String> {
            request["kinds"]
                .as_array()
                .expect("kinds")
                .iter()
                .filter_map(|kind| kind.as_str().map(str::to_owned))
                .collect()
        };
        let asked = kinds_of(&request);
        assert!(
            asked.iter().any(|kind| kind == "grok"),
            "the dashboard asks its scanner for Grok Build usage: {asked:?}"
        );
        let args = crate::agent_transport::ArgsText::new(
            serde_json::value::to_raw_value(&request).expect("raw args"),
        );
        let (Some(again), refused) = without_later_kinds(&args)
            .expect("an agent from before Grok Build is asked again without it")
        else {
            panic!("the shared kinds are asked again");
        };
        assert_eq!(refused, vec!["grok".to_owned()]);
        let again: Value = serde_json::from_str(again.get()).expect("the second request");
        let kept = kinds_of(&again);
        assert!(
            !kept.iter().any(|kind| kind == "grok"),
            "the second request leaves Grok Build out: {kept:?}"
        );
        assert_eq!(kept.len() + 1, asked.len(), "{kept:?}");
    }

    #[test]
    fn the_dashboard_reads_grok_build_usage_and_analytics_shows_it_as_its_own_group() {
        let dir = tempfile::tempdir().expect("fixture home");
        let engine = Arc::new(
            aac_store::ops::open_engine(
                dir.path().join("store").to_str().expect("fixture path"),
                None,
                None,
            )
            .expect("open activity store"),
        );
        let now = chrono::DateTime::parse_from_rfc3339("2026-11-25T12:50:00Z")
            .expect("clock")
            .timestamp_millis();
        let session = dir
            .path()
            .join(".grok/agent-host/sessions/78eef469-7f05-41ae-a0c8-8289db557342");
        std::fs::create_dir_all(&session).expect("fixture folder");
        let turn = |id: &str, at: i64, model: &str, input: u64, read: u64, output: u64| {
            let usage = json!({"inputTokens": input, "outputTokens": output, "cachedReadTokens": read,
                "cacheCreationTokens": 0, "reasoningTokens": 0, "totalTokens": input + output, "modelCalls": 1});
            let mut row = usage.clone();
            row["turnId"] = json!(id);
            row["turnNumber"] = json!(1);
            row["endedAt"] = json!(aac_num::ecma::to_iso_string(at).expect("turn date"));
            row["primaryModelId"] = json!(model);
            row["modelUsage"] = json!({ model: usage });
            row
        };
        std::fs::write(
            session.join("usage.json"),
            json!({"sessionId": "78eef469-7f05-41ae-a0c8-8289db557342", "turns": [
                turn("t-1", now - 3 * 3_600_000, "grok-4.6", 1_200, 1_000, 30),
                turn("t-2", now - 2 * 3_600_000, "grok-code-fast-1", 500, 0, 70),
            ]})
            .to_string(),
        )
        .expect("fixture usage");
        let env = aac_usage::discover::Env::from([
            (
                "HOME".to_string(),
                dir.path().to_string_lossy().into_owned(),
            ),
            ("PATH".to_string(), String::new()),
        ]);
        let kinds = aac_providers::scanner_kinds()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let request = scan_request(&kinds, now - DAY, json!({}), false, None, true);
        let asked: Vec<&str> = request["kinds"]
            .as_array()
            .expect("kinds")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(
            asked.contains(&"grok"),
            "the dashboard asks its scanner for Grok Build usage: {asked:?}"
        );
        let answer = aac_usage::protocol::scan(
            &aac_usage::protocol::parse_request(request.to_string().as_bytes())
                .expect("scanner request"),
            dir.path(),
            &env,
        );
        assert!(
            valid_scan_answer(&Answer::from_value(&answer), &kinds),
            "the backend answer is valid: {answer}"
        );
        let mut cache = scan_state::Cache::default();
        let (source, kind_rows, _) = scanned_kind(
            &answer,
            "grok",
            "ubuntu",
            (now, now - 31 * DAY),
            (false, false, false),
            &mut cache,
        );
        assert_eq!(kind_rows.len(), 2, "{kind_rows:?}");
        let worker = collect::worker_from_scan(
            &kind_rows,
            &[],
            "grok",
            "ubuntu",
            now,
            &ResolverPricing::new(dir.path()),
        );
        let reports = report::build_activity_reports(&ReportArgs {
            local: &HashMap::new(),
            remote: &[json!({"tool":"grok", "host":"ubuntu", "data":worker})],
            states: &[source],
            window_from_ms: now - DAY,
            now,
            local_complete: &HashSet::new(),
            scanner_owned: &["grok".into()].into_iter().collect(),
        });
        let receipt = ingest_reports(&engine, &reports).expect("ingest scanner report");
        assert_eq!(receipt["refused"], json!([]), "{receipt}");
        let activity = crate::analytics_route::compose(
            engine.clone(),
            dir.path(),
            None,
            &crate::analytics_live::Live::default(),
            Some("range=7d&tz=UTC"),
            now,
        )
        .expect("native Analytics answer")["activity"]
            .clone();
        let providers = activity["providers"].as_array().expect("providers");
        let grok = providers
            .iter()
            .find(|row| row["provider"] == "grok")
            .unwrap_or_else(|| panic!("a Grok Build provider: {activity}"));
        assert_eq!(grok["label"], "Grok Build");
        assert_eq!(grok["tools"], json!(["grok"]));
        assert_eq!(grok["totals"]["inputTokens"], json!(700));
        assert_eq!(grok["totals"]["cacheReadTokens"], json!(1_000));
        assert_eq!(grok["totals"]["outputTokens"], json!(100));
        let models: HashSet<&str> = activity["models"]
            .as_array()
            .expect("models")
            .iter()
            .filter_map(|row| row["model"].as_str())
            .collect();
        assert_eq!(models, HashSet::from(["grok-4.6", "grok-code-fast-1"]));
        let source = activity["sources"]
            .as_array()
            .expect("sources")
            .iter()
            .find(|source| source["tool"] == "grok")
            .expect("the Grok Build source row");
        assert_eq!(source["state"], "ok", "{source}");
    }

    #[test]
    fn a_mixed_read_with_no_ingested_cells_is_a_read_failure() {
        let dir = tempfile::tempdir().expect("fixture home");
        let engine = Arc::new(
            aac_store::ops::open_engine(
                dir.path().join("store").to_str().expect("fixture path"),
                None,
                None,
            )
            .expect("open activity store"),
        );
        let now = chrono::DateTime::parse_from_rfc3339("2026-11-25T12:50:00Z")
            .expect("clock")
            .timestamp_millis();
        let old = now - 4 * DAY - 600_000;
        let db = dir.path().join(".local/share/devin/cli/sessions.db");
        std::fs::create_dir_all(db.parent().expect("fixture parent")).expect("fixture folder");
        let conn = rusqlite::Connection::open(&db).expect("open fixture db");
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS sessions (id TEXT, working_directory TEXT, model TEXT);
             CREATE TABLE IF NOT EXISTS message_nodes (session_id TEXT, chat_message TEXT, created_at INTEGER);",
        )
        .expect("fixture schema");
        conn.execute(
            "INSERT INTO sessions VALUES ('s1', '/tmp', 'devin-model')",
            [],
        )
        .expect("fixture session");
        conn.close().expect("close fixture db");
        let env = aac_usage::discover::Env::from([
            (
                "HOME".to_string(),
                dir.path().to_string_lossy().into_owned(),
            ),
            ("PATH".to_string(), String::new()),
        ]);
        let scan = |cache: &scan_state::Cache| {
            let mut prints = cache.fingerprints.to_value();
            prints["_store"] = json!({"settledBefore":{}, "settledSlot": 1});
            aac_usage::protocol::scan(
                &aac_usage::protocol::parse_request(
                    json!({"kinds":["devin"],"minDateMs":now - 31 * DAY,"fingerprints":prints})
                        .to_string()
                        .as_bytes(),
                )
                .expect("scanner request"),
                dir.path(),
                &env,
            )
        };
        let mut cache = scan_state::Cache::default();
        let (source1, _, _) = scanned_kind(
            &scan(&cache),
            "devin",
            "ubuntu",
            (now, now - 31 * DAY),
            (false, false, false),
            &mut cache,
        );
        let worker1 = collect::worker_from_scan(
            &[],
            &[],
            "devin",
            "ubuntu",
            now,
            &ResolverPricing::new(dir.path()),
        );
        let reports1 = report::build_activity_reports(&ReportArgs {
            local: &HashMap::new(),
            remote: &[json!({"tool":"devin", "host":"ubuntu", "data":worker1})],
            states: &[source1],
            window_from_ms: now - DAY,
            now,
            local_complete: &HashSet::new(),
            scanner_owned: &["devin".into()].into_iter().collect(),
        });
        assert_eq!(reports1[0]["state"], "no_usage");
        assert_eq!(reports1[0]["complete"], json!(true));
        let receipt1 = ingest_reports(&engine, &reports1).expect("ingest empty read");
        assert_eq!(receipt1["refused"], json!([]));
        let conn = rusqlite::Connection::open(&db).expect("open fixture db");
        for (id, at, metrics) in [
            (
                "m1",
                old,
                json!({"input_tokens": 100, "output_tokens": 10, "cache_read_tokens": 0, "cache_creation_tokens": 0}),
            ),
            ("m2", now - 60_000, json!({"output_tokens": 5})),
        ] {
            let message = json!({
                "message_id": id,
                "metadata": {
                    "request_id": id,
                    "created_at": aac_num::ecma::to_iso_string(at).expect("reply date"),
                    "generation_model": "devin-model",
                    "metrics": metrics,
                },
            })
            .to_string();
            conn.execute(
                "INSERT INTO message_nodes VALUES ('s1', ?, ?)",
                rusqlite::params![message, at / 1000],
            )
            .expect("fixture reply");
        }
        conn.close().expect("close fixture db");
        let answer2 = scan(&cache);
        assert_eq!(
            answer2["kinds"]["devin"]["unreadableRecords"],
            json!(1),
            "the backend answer is mixed: {answer2}"
        );
        let (source2, kind_rows, _) = scanned_kind(
            &answer2,
            "devin",
            "ubuntu",
            (now, now - 31 * DAY),
            (false, false, false),
            &mut cache,
        );
        assert_eq!(source2["state"], "scanning", "the mixed scan is partial");
        let worker2 = collect::worker_from_scan(
            &kind_rows,
            &[],
            "devin",
            "ubuntu",
            now,
            &ResolverPricing::new(dir.path()),
        );
        let reports2 = report::build_activity_reports(&ReportArgs {
            local: &HashMap::new(),
            remote: &[json!({"tool":"devin", "host":"ubuntu", "data":worker2})],
            states: &[source2],
            window_from_ms: now - DAY,
            now,
            local_complete: &HashSet::new(),
            scanner_owned: &["devin".into()].into_iter().collect(),
        });
        assert_eq!(
            reports2[0]["cells"].as_array().expect("cells").len(),
            1,
            "the mixed report reaches ingest with its one cell: {}",
            reports2[0]
        );
        assert_eq!(reports2[0]["state"], "partial");
        assert_eq!(reports2[0]["counts"]["unreadableRecords"], json!(1));
        let receipt = ingest_reports(&engine, &reports2).expect("ingest mixed report");
        assert_eq!(receipt["refused"], json!([]));
        assert_eq!(receipt["put"], json!(0), "the old hour adds no cells");
        assert_eq!(receipt["deleted"], json!(0));
        let activity = crate::analytics_route::compose(
            engine.clone(),
            dir.path(),
            None,
            &crate::analytics_live::Live::default(),
            Some("range=7d&tz=UTC"),
            now,
        )
        .expect("native Analytics answer")["activity"]
            .clone();
        assert_eq!(activity["sources"][0]["state"], "unreadable");
        assert_eq!(activity["sources"][0]["cause"], json!("read_failed"));
        let detail = activity["sources"][0]["detail"]
            .as_str()
            .expect("failure disclosure");
        assert!(
            detail.contains("could not be read"),
            "the failure detail stands: {detail}"
        );
        assert!(
            !detail.contains("readable usage included"),
            "no readable-usage claim without usable cells: {detail}"
        );
        assert_eq!(activity["sources"][0]["unreadableRecords"], json!(1));
    }

    #[test]
    fn unreadable_records_without_readable_rows_is_unreadable() {
        let answer = json!({
            "rows": [],
            "srows": [],
            "kinds": {"devin": {"state": "ok", "partial": true, "unreadableRecords": 5}},
        });
        assert_eq!(
            scan_state(&Answer::from_value(&answer), "devin", false),
            ("unreadable", Some("read_failed"))
        );
    }

    #[test]
    fn a_read_failure_stays_unreadable() {
        let answer = json!({
            "rows": [{"k": "cursor", "f": "store.db"}],
            "srows": [],
            "kinds": {"cursor": {"state": "ok", "partial": true, "unreadableRecords": 2, "readFailures": 1}},
        });
        assert_eq!(
            scan_state(&Answer::from_value(&answer), "cursor", true),
            ("unreadable", Some("read_failed"))
        );
    }

    #[test]
    fn a_replaced_last_readable_row_is_a_read_failure_not_scanning() {
        let dir = tempfile::tempdir().expect("fixture home");
        let engine = Arc::new(
            aac_store::ops::open_engine(
                dir.path().join("store").to_str().expect("fixture path"),
                None,
                None,
            )
            .expect("open activity store"),
        );
        let now = aac_store::engine::now_ms() as i64 - 60_000;
        let data_at = now - 3_600_000;
        let stamp = aac_num::ecma::to_iso_string(data_at).expect("reply date");
        let db = dir.path().join(".local/share/devin/cli/sessions.db");
        std::fs::create_dir_all(db.parent().expect("fixture parent")).expect("fixture folder");
        let write = |metrics: &serde_json::Map<String, Value>| {
            let conn = rusqlite::Connection::open(&db).expect("open fixture db");
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS sessions (id TEXT, working_directory TEXT, model TEXT);
                 CREATE TABLE IF NOT EXISTS message_nodes (session_id TEXT, chat_message TEXT, created_at INTEGER);
                 DELETE FROM message_nodes;",
            )
            .expect("fixture schema");
            conn.execute(
                "INSERT INTO sessions VALUES ('s1', '/tmp', 'devin-model')",
                [],
            )
            .expect("fixture session");
            let message = json!({
                "message_id": "m1",
                "metadata": {
                    "request_id": "r1",
                    "created_at": stamp,
                    "generation_model": "devin-model",
                    "metrics": metrics,
                },
            })
            .to_string();
            conn.execute(
                "INSERT INTO message_nodes VALUES ('s1', ?, ?)",
                rusqlite::params![message, data_at / 1000],
            )
            .expect("fixture reply");
            conn.close().expect("close fixture db");
        };
        let readable = serde_json::from_value::<serde_json::Map<String, Value>>(json!({
            "input_tokens": 100, "output_tokens": 10,
            "cache_read_tokens": 0, "cache_creation_tokens": 0,
        }))
        .expect("readable metrics");
        write(&readable);
        let env = aac_usage::discover::Env::from([
            (
                "HOME".to_string(),
                dir.path().to_string_lossy().into_owned(),
            ),
            ("PATH".to_string(), String::new()),
        ]);
        let scan = |cache: &scan_state::Cache| {
            let mut prints = cache.fingerprints.to_value();
            prints["_store"] = json!({"settledBefore":{}, "settledSlot": 1});
            aac_usage::protocol::scan(
                &aac_usage::protocol::parse_request(
                    json!({"kinds":["devin"],"minDateMs":now - DAY,"fingerprints":prints})
                        .to_string()
                        .as_bytes(),
                )
                .expect("scanner request"),
                dir.path(),
                &env,
            )
        };
        let mut cache = scan_state::Cache::default();
        let (first, first_rows, _) = scanned_kind(
            &scan(&cache),
            "devin",
            "ubuntu",
            (now, now - 31 * DAY),
            (false, false, false),
            &mut cache,
        );
        assert_eq!(first["state"], "ok", "the first scan reads the reply");
        assert_eq!(first_rows.len(), 1, "the first scan caches one hourly row");
        let unreadable = serde_json::from_value::<serde_json::Map<String, Value>>(json!({
            "output_tokens": 10,
        }))
        .expect("unreadable metrics");
        write(&unreadable);
        let (second, second_rows, _) = scanned_kind(
            &scan(&cache),
            "devin",
            "ubuntu",
            (now, now - 31 * DAY),
            (false, false, false),
            &mut cache,
        );
        assert_eq!(
            second["state"], "unreadable",
            "no readable usage survives the rescan"
        );
        assert_eq!(second["cause"], json!("read_failed"));
        assert!(
            second_rows.is_empty(),
            "the replaced reply leaves no hourly rows"
        );
        let worker = collect::worker_from_scan(
            &second_rows,
            &[],
            "devin",
            "ubuntu",
            now,
            &ResolverPricing::new(dir.path()),
        );
        let reports = report::build_activity_reports(&ReportArgs {
            local: &HashMap::new(),
            remote: &[json!({"tool":"devin", "host":"ubuntu", "data":worker})],
            states: &[second],
            window_from_ms: now - DAY,
            now,
            local_complete: &HashSet::new(),
            scanner_owned: &["devin".into()].into_iter().collect(),
        });
        assert_eq!(reports[0]["state"], "unreadable");
        let receipt = ingest_reports(&engine, &reports).expect("ingest scanner report");
        assert_eq!(receipt["refused"], json!([]));
        let activity = crate::analytics_route::compose(
            engine.clone(),
            dir.path(),
            None,
            &crate::analytics_live::Live::default(),
            Some("range=7d&tz=UTC"),
            now,
        )
        .expect("native Analytics answer")["activity"]
            .clone();
        assert_eq!(activity["sources"][0]["state"], "unreadable");
        assert_eq!(activity["sources"][0]["cause"], json!("read_failed"));
        let detail = activity["sources"][0]["detail"]
            .as_str()
            .expect("failure disclosure");
        assert!(
            detail.contains("could not be read"),
            "the failure detail stands: {detail}"
        );
        assert!(
            !detail.contains("readable usage included"),
            "no readable-usage claim without usage: {detail}"
        );
    }

    #[test]
    fn live_regression_reconciles_a_complete_read_after_partial() {
        complete_after_partial("2026-11-15T00:20:00.000Z", false);
    }

    #[test]
    fn live_regression_reconciles_a_complete_read_across_the_settle_boundary() {
        complete_after_partial("2026-11-18T01:00:00.000Z", true);
    }

    fn complete_after_partial(complete_at: &str, crosses_settle_line: bool) {
        let dir = tempfile::tempdir().expect("fixture home");
        let open = || {
            aac_store::ops::open_engine(dir.path().to_str().expect("fixture path"), None, None)
                .expect("open activity store")
        };
        let engine = open();
        let mut ingestor = Ingestor::new();
        let cells = [
            report_cell("2026-11-14T22:00:00.000Z", 600),
            report_cell("2026-11-14T23:00:00.000Z", 400),
        ];
        let write = |ingestor: &mut Ingestor, engine: &aac_store::engine::Engine, report| {
            let mut shaped = Shaped::default();
            shaped.keep(ingestor, vec![(0, report)]);
            let (typed, remember) = shaped.finish().expect("shaped live report");
            let result = ingest_live_reports(engine, typed).expect("ingest live report");
            assert!(result.refused.is_empty());
            ingestor.accept(remember, &result);
        };
        let cover = Some("2026-11-14T22:00:00.000Z");
        write(
            &mut ingestor,
            &engine,
            live_report("2026-11-15T00:05:00.000Z", cover, &cells),
        );
        write(
            &mut ingestor,
            &engine,
            live_report("2026-11-15T00:10:00.000Z", None, &cells[1..]),
        );
        assert_eq!(activity_input_tokens(&engine), vec![600, 400]);
        drop(engine);
        let engine = open();
        write(
            &mut ingestor,
            &engine,
            live_report(complete_at, cover, &cells[1..]),
        );
        assert_eq!(activity_input_tokens(&engine), vec![400], "{complete_at}");
        let settle = activity::settled_before(&engine, "ubuntu").expect("settle line");
        let old_hour =
            aac_store::contract::parse_iso("2026-11-14T23:00:00.000Z").expect("old hour");
        assert_eq!(settle["codex"] > old_hour, crosses_settle_line);
        drop(engine);
        let engine = open();
        write(
            &mut ingestor,
            &engine,
            live_report(complete_at, cover, &cells[1..]),
        );
        assert_eq!(activity_input_tokens(&engine), vec![400]);
    }

    #[test]
    fn live_regression_preserves_newer_live_coverage_when_a_complete_read_arrives_late() {
        let dir = tempfile::tempdir().expect("fixture home");
        let open = || {
            aac_store::ops::open_engine(dir.path().to_str().expect("fixture path"), None, None)
                .expect("open activity store")
        };
        let engine = open();
        let send = |engine: &aac_store::engine::Engine, value| {
            let result = ingest_reports(engine, &[value]).expect("ingest live report");
            assert_eq!(result["refused"], json!([]));
            result
        };
        let newest = live_report(
            "2026-11-14T23:20:00.000Z",
            Some("2026-11-14T23:00:00.000Z"),
            &[report_cell("2026-11-14T23:00:00.000Z", 1200)],
        );
        send(
            &engine,
            live_report(
                "2026-11-14T23:15:00.000Z",
                Some("2026-11-14T22:00:00.000Z"),
                &[report_cell("2026-11-14T22:00:00.000Z", 600)],
            ),
        );
        send(&engine, newest.clone());
        drop(engine);
        let engine = open();
        send(
            &engine,
            live_report(
                "2026-11-14T23:10:00.000Z",
                Some("2026-11-14T21:00:00.000Z"),
                &[
                    report_cell("2026-11-14T21:00:00.000Z", 300),
                    report_cell("2026-11-14T23:00:00.000Z", 200),
                ],
            ),
        );
        assert_eq!(activity_input_tokens(&engine), vec![300, 600, 1200]);
        let at = |text| aac_store::contract::parse_iso(text).expect("source timestamp");
        let source = &activity::sources(
            &engine,
            &activity::SourcesQuery {
                from_ms: at("2026-11-14T21:00:00.000Z"),
                to_ms: at("2026-11-15T00:00:00.000Z"),
            },
        )
        .expect("stored source")["sources"][0];
        assert_eq!(source["lastReadMs"], at("2026-11-14T23:20:00.000Z"));
        assert_eq!(
            source["covered"],
            json!([[
                at("2026-11-14T21:00:00.000Z"),
                at("2026-11-15T00:00:00.000Z")
            ]])
        );
        let retry = send(&engine, newest);
        assert_eq!(retry["put"], 0);
        assert_eq!(retry["deleted"], 0);
        assert_eq!(activity_input_tokens(&engine), vec![300, 600, 1200]);
    }

    #[test]
    fn live_regression_retries_cells_skipped_by_observation_order() {
        let dir = tempfile::tempdir().expect("fixture home");
        let engine =
            aac_store::ops::open_engine(dir.path().to_str().expect("fixture path"), None, None)
                .expect("open activity store");
        let mut ingestor = Ingestor::new();
        let hour = "2026-11-14T23:00:00.000Z";
        for (at, reported, stored) in [
            ("2026-11-14T23:20:00.000Z", 1200, 1200),
            ("2026-11-14T23:10:00.000Z", 200, 1200),
            ("2026-11-14T23:30:00.000Z", 200, 200),
        ] {
            let mut shaped = Shaped::default();
            shaped.keep(
                &ingestor,
                vec![(
                    0,
                    live_report(at, Some(hour), &[report_cell(hour, reported)]),
                )],
            );
            let (typed, remember) = shaped.finish().expect("shaped live report");
            let result = ingest_live_reports(&engine, typed).expect("ingest live report");
            assert!(result.refused.is_empty());
            ingestor.accept(remember, &result);
            assert_eq!(activity_input_tokens(&engine), vec![stored], "{at}");
        }
    }

    #[test]
    fn live_regression_backward_clock_resends_once_until_it_catches_up() {
        let dir = tempfile::tempdir().expect("fixture home");
        let engine =
            aac_store::ops::open_engine(dir.path().to_str().expect("fixture path"), None, None)
                .expect("open activity store");
        let mut ingestor = Ingestor::new();
        let hour = "2026-11-14T23:00:00.000Z";
        for (at, reported, stored, sent) in [
            ("2026-11-14T23:50:00.000Z", 1000, 1000, 1),
            ("2026-11-14T23:10:00.000Z", 200, 1000, 1),
            ("2026-11-14T23:20:00.000Z", 200, 1000, 0),
            ("2026-11-14T23:30:00.000Z", 200, 1000, 0),
            ("2026-11-14T23:40:00.000Z", 300, 1000, 1),
            ("2026-11-14T23:45:00.000Z", 300, 1000, 0),
            ("2026-11-14T23:59:00.000Z", 300, 300, 1),
            ("2026-11-15T00:05:00.000Z", 300, 300, 0),
        ] {
            let mut shaped = Shaped::default();
            shaped.keep(
                &ingestor,
                vec![(
                    0,
                    live_report(at, Some(hour), &[report_cell(hour, reported)]),
                )],
            );
            let (typed, remember) = shaped.finish().expect("shaped live report");
            assert_eq!(typed[0].cells.len(), sent, "{at}");
            let result = ingest_live_reports(&engine, typed).expect("ingest live report");
            assert!(result.refused.is_empty());
            ingestor.accept(remember, &result);
            assert_eq!(activity_input_tokens(&engine), vec![stored], "{at}");
        }
        let at = |text| aac_store::contract::parse_iso(text).expect("source timestamp");
        let source = &activity::sources(
            &engine,
            &activity::SourcesQuery {
                from_ms: at("2026-11-14T23:00:00.000Z"),
                to_ms: at("2026-11-15T01:00:00.000Z"),
            },
        )
        .expect("stored source")["sources"][0];
        assert_eq!(source["skippedReads"], 2);
        assert_eq!(source["skippedBeforeMs"], at("2026-11-14T23:50:00.000Z"));
        assert_eq!(source["lastSkippedReadMs"], at("2026-11-14T23:40:00.000Z"));
    }

    #[test]
    fn live_regression_keeps_a_message_whose_hour_a_newer_empty_read_skipped() {
        let dir = tempfile::tempdir().expect("fixture home");
        let engine =
            aac_store::ops::open_engine(dir.path().to_str().expect("fixture path"), None, None)
                .expect("open activity store");
        let at = |text| aac_store::contract::parse_iso(text).expect("fixture time") as i64;
        let hour = at("2026-11-14T23:00:00.000Z");
        let first_scan = at("2026-11-14T23:20:00.000Z");
        let key = "0123456789abcdef";
        let newer_empty: aac_store::contract::Report = serde_json::from_value(json!({
            "schema": aac_store::contract::REPORT_SCHEMA,
            "computer": "ubuntu", "tool": "codex",
            "readAt": "2026-11-14T23:50:00.000Z",
            "state": "no_usage", "complete": true,
            "coverFrom": aac_store::usage::iso(hour - 31 * DAY),
        }))
        .expect("newer empty read");
        assert!(
            ingest_live_reports(&engine, vec![newer_empty])
                .expect("ingest newer empty read")
                .refused
                .is_empty()
        );
        let pricing = ResolverPricing::new(dir.path());
        let scan_at = |now: i64, messages: Value| {
            let answer = json!({
                "version": 2, "reader": {"name": "aac-usage-scan"},
                "kinds": {"codex": {"state": "ok", "fingerprints": {
                    "file": {"size": 640, "mtimeMs": first_scan, "msgThrough": 640, "msgHead": "head"}
                }}},
                "rows": [{"k": "codex", "f": "file", "m": "gpt-6", "h": "2026-11-14 23:00",
                    "i": 7, "o": 0, "cr": 0, "cw": 0, "c": 0.0, "n": 1}],
                "srows": [],
                "messages": messages,
            });
            let mut states = Vec::new();
            let mut checkpoint = scan_state::Checkpoint::load(&engine, "ubuntu").expect("load cp");
            let (applied, saved) = apply_calls(
                &mut checkpoint,
                &engine,
                "ubuntu",
                (now, now - 31 * DAY),
                vec![(
                    vec!["codex".to_owned()],
                    Call::Answered {
                        packed: HashSet::new(),
                        ledger: HashSet::new(),
                        answer: Ok(scan_answer::Held::plain(
                            serde_json::to_vec(&answer).expect("encode answer"),
                        )),
                    },
                )],
                &|_| (false, false),
                &pricing,
                &mut states,
            )
            .expect("apply calls");
            saved.expect("saved option").expect("saved checkpoint");
            (states, applied.remote)
        };
        let turn = json!([{"k": "codex", "f": "file", "key": key, "at": hour + 600_000, "m": "gpt-6", "i": 7}]);
        let scanner_owned: HashSet<String> = HashSet::from(["codex".to_owned()]);
        let no_local: HashSet<String> = HashSet::new();
        let mut ingestor = Ingestor::new();
        for (read_at, messages, sent, stored_tokens, pending, stored_messages) in [
            ("2026-11-14T23:20:00.000Z", turn, 1, Vec::<u64>::new(), 1, 0),
            ("2026-11-14T23:25:00.000Z", json!([]), 0, Vec::new(), 1, 0),
            ("2026-11-14T23:55:00.000Z", json!([]), 1, vec![7], 0, 1),
        ] {
            let now = at(read_at);
            let (states, remote) = scan_at(now, messages);
            let frame = ReportFrame {
                window_from_ms: now - 31 * DAY,
                now,
                local_complete: &no_local,
                scanner_owned: &scanner_owned,
            };
            let mut shaped = Shaped::default();
            shaped.keep(
                &ingestor,
                Shaped::build(&frame, &states, vec![0], HashMap::new(), remote),
            );
            let (typed, remember) = shaped.finish().expect("shaped live report");
            assert!(typed[0].complete, "{read_at}");
            assert_eq!(typed[0].cells.len(), sent, "{read_at}");
            let result = ingest_live_reports(&engine, typed).expect("ingest live report");
            assert!(result.refused.is_empty());
            ingestor.accept(remember, &result);
            assert_eq!(activity_input_tokens(&engine), stored_tokens, "{read_at}");
            assert_eq!(
                scan_state::pending_messages(&engine, "ubuntu", "codex")
                    .expect("pending")
                    .len(),
                pending,
                "{read_at}"
            );
            let messages: Vec<String> = activity::dump_messages(&engine)
                .expect("dump messages")
                .into_iter()
                .map(|(_, _, message)| message.k)
                .collect();
            assert_eq!(messages.len(), stored_messages, "{read_at}");
        }
        assert_eq!(
            activity::dump_messages(&engine).expect("dump messages")[0]
                .2
                .k,
            key
        );
    }

    #[test]
    fn live_regression_cold_grid_uses_the_latest_complete_observation_without_a_ledger_event() {
        let dir = tempfile::tempdir().expect("fixture home");
        let open = || {
            aac_store::ops::open_engine(dir.path().to_str().expect("fixture path"), None, None)
                .expect("open activity store")
        };
        let engine = open();
        let full_at = "2026-11-14T23:45:00.000Z";
        let cover = Some("2026-11-14T23:00:00.000Z");
        for (at, tokens, logged) in [("2026-11-14T23:05:00.000Z", 200, 1), (full_at, 1200, 0)] {
            let value = live_report(
                at,
                cover,
                &[report_cell("2026-11-14T23:00:00.000Z", tokens)],
            );
            let result = ingest_reports(&engine, &[value]).expect("ingest live report");
            assert_eq!(result["refused"], json!([]));
            assert_eq!(result["readsLogged"], logged);
        }
        drop(engine);
        let engine = Arc::new(open());
        let cold = || {
            crate::analytics_route::compose(
                engine.clone(),
                dir.path(),
                None,
                &crate::analytics_live::Live::default(),
                Some("range=7d&tz=UTC"),
                aac_store::contract::parse_iso("2026-11-15T00:00:00.000Z").expect("view clock")
                    as i64,
            )
            .expect("native Analytics answer")["activity"]
                .clone()
        };
        let activity = cold();
        assert_eq!(activity["history"]["sources"][0]["lastReadAt"], full_at);
        assert_eq!(activity["history"]["sources"][0]["lastFullReadAt"], full_at);
        assert_eq!(activity["sources"][0]["lastScanAt"], full_at);

        let partial_at = "2026-11-14T23:50:00.000Z";
        ingest_reports(&engine, &[live_report(partial_at, None, &[])]).expect("partial report");
        let mut failed = live_report("2026-11-14T23:55:00.000Z", None, &[]);
        failed["state"] = json!("unreadable");
        let result = ingest_reports(&engine, &[failed]).expect("failed read report");
        assert_eq!(result["refused"], json!([]));
        let activity = cold();
        assert_eq!(
            activity["history"]["sources"][0]["lastReadAt"],
            "2026-11-14T23:55:00.000Z"
        );
        assert_eq!(activity["history"]["sources"][0]["lastFullReadAt"], full_at);
        assert_eq!(activity["sources"][0]["lastScanAt"], full_at);
    }

    fn report_cell(hour: &str, tokens: u64) -> Value {
        json!({"hour": hour, "route": "openai", "modelRaw": "gpt-6", "inputTokens": tokens,
            "outputTokens": 0, "cacheCreationTokens": 0, "cacheReadTokens": 0})
    }

    fn live_report(at: &str, cover: Option<&str>, cells: &[Value]) -> Value {
        json!({"schema": report::USAGE_REPORT_SCHEMA, "computer": "ubuntu", "tool": "codex",
            "readAt": at, "state": if cover.is_some() { "ok" } else { "partial" },
            "complete": cover.is_some(), "coverFrom": cover, "cells": cells, "sessions": []})
    }

    fn activity_input_tokens(engine: &aac_store::engine::Engine) -> Vec<u64> {
        let from = aac_store::contract::parse_iso("2026-11-14T00:00:00.000Z").expect("range start");
        let to = aac_store::contract::parse_iso("2026-11-15T00:00:00.000Z").expect("range end");
        aac_store::ops::call(
            engine,
            "activityRange",
            &json!({"fromMs": from, "toMs": to}).to_string(),
        )
        .expect("stored activity range")["rows"]
            .as_array()
            .expect("range rows")
            .iter()
            .map(|row| row[5].as_u64().expect("input tokens"))
            .collect()
    }

    #[test]
    fn ingest_reports_writes_and_source_states_reads() {
        let dir = tempfile::tempdir().expect("temp dir");
        let engine = aac_store::ops::open_engine(dir.path().to_str().expect("path"), None, None)
            .expect("open engine");
        let report = json!({
            "schema": report::USAGE_REPORT_SCHEMA,
            "computer": "ubuntu",
            "tool": "claude",
            "readAt": "2026-11-15T12:00:00.000Z",
            "state": "ok",
            "complete": true,
            "coverFrom": "2026-11-14T00:00:00.000Z",
            "cells": [{
                "hour": "2026-11-14T10:00:00.000Z",
                "route": "anthropic",
                "modelRaw": "claude-sonnet-4-5",
                "inputTokens": 1000,
                "outputTokens": 200,
                "cacheCreationTokens": 50,
                "cacheReadTokens": 300,
                "costUsd": 0.01,
                "events": 4
            }],
            "sessions": []
        });
        let result = ingest_reports(&engine, &[report]).expect("ingest");
        assert!(result["refused"].as_array().is_some_and(|a| a.is_empty()));
        let state = Mutex::new(WriterState {
            states: vec![json!({ "tool": "claude", "host": "ubuntu", "state": "ok" })],
            ..Default::default()
        });
        assert_eq!(source_states(&state).len(), 1);
    }

    #[tokio::test]
    async fn activity_pass_reclaims_allocator_only_when_due() {
        let dir = tempfile::tempdir().expect("temp dir");
        let engine = aac_store::ops::open_engine(
            dir.path().join("store").to_str().expect("store path"),
            None,
            None,
        )
        .expect("open engine");
        let agents = Arc::new(crate::agent_transport::Agents::new(dir.path().to_owned()));
        let models_dev = Arc::new(crate::models_dev::ModelsDevRefresh::new(dir.path()));
        let live = Arc::new(crate::analytics_live::Live::default());
        let now = 1_800_000_000_000;
        let state = Mutex::new(WriterState {
            fetched_at: now,
            ..Default::default()
        });

        let before = crate::allocator::thread_reclaim_passes();
        activity_pass(
            &engine,
            &agents,
            &state,
            dir.path(),
            &models_dev,
            &live,
            now,
        )
        .await;
        assert_eq!(
            crate::allocator::thread_reclaim_passes(),
            before,
            "skipped (not-due) activity_pass must not trigger post-pass reclaim"
        );

        state.lock().unwrap_or_else(|p| p.into_inner()).fetched_at = 0;
        activity_pass(
            &engine,
            &agents,
            &state,
            dir.path(),
            &models_dev,
            &live,
            now,
        )
        .await;
        assert_eq!(
            crate::allocator::thread_reclaim_passes(),
            before + 1,
            "due activity_pass must reclaim allocator pages when the pass ends"
        );
    }

    #[cfg(unix)]
    #[test]
    #[cfg_attr(
        not(target_os = "linux"),
        ignore = "Linux-hosted dashboard fixture so the aliased Mac host stays remote"
    )]
    fn legacy_agent_oversized_messages_reply_retries_hours_only() {
        use std::fs;
        use std::os::unix::fs::PermissionsExt;
        use std::process::Command;

        let dir = tempfile::tempdir().expect("fixture root");
        let root = dir.path().canonicalize().expect("canonical fixture root");
        let run = root.join("run");
        fs::create_dir(&run).expect("private run dir");
        fs::set_permissions(&run, fs::Permissions::from_mode(0o700)).expect("private run mode");
        let package = root.join("package");
        fs::create_dir_all(package.join("web-dashboard/public")).expect("package tables");
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        fs::copy(
            repo.join("web-dashboard/public/computers.json"),
            package.join("web-dashboard/public/computers.json"),
        )
        .expect("copy computers.json");
        let mac_alias = aac_status::computers::registry()["mac"]["sshAlias"]
            .as_str()
            .expect("mac ssh alias")
            .to_owned();
        let script = format!(
            r#"#!/bin/sh
""":"
case " $* " in *" -G "*) exit 0 ;; esac
if command -v python3 >/dev/null 2>&1; then exec python3 "$0" "$@"; fi
exec /usr/bin/python3 "$0" "$@"
":"""
import json, re, shlex, sys
from pathlib import Path
MAC = {mac_alias:?}
if Path(sys.argv[0]).name == "ssh":
    if "-G" in sys.argv[1:]:
        sys.exit(0)
    host, cmd = sys.argv[-2:]
    stage = re.search(r"case '(probe|run)'", shlex.split(cmd)[-1]).group(1)
    target = "aarch64-apple-darwin" if host == MAC else "x86_64-unknown-linux-gnu"
else:
    stage = "probe" if sys.argv[1:] == ["--version"] else "run"
    target = "x86_64-unknown-linux-gnu"
if stage == "probe":
    print(json.dumps({{"name": "aac-agent", "version": "0.1.0", "protocol": 1, "target": target}}))
    sys.exit(0)
req = json.loads(sys.stdin.buffer.readline())
args = req["args"]
if args.get("messages"):
    sys.exit(1)
answer = {{
    "version": 2, "truncated": False, "discoveryTruncated": False,
    "kinds": {{"codex": {{"state": "ok", "fingerprints": {{}}}}}},
    "rows": [{{"k": "codex", "f": "f1", "m": "gpt-6", "h": "2026-11-14 10:00", "i": 12, "o": 3, "cr": 0, "cw": 0, "c": 0.0, "n": 1}}],
    "srows": [], "discovery": {{"kinds": {{}}}},
    "reader": {{"name": "aac-usage-scan"}}, "sessions": {{}},
}}
print(json.dumps({{"type": "result", "protocol": 1, "id": req["id"], "value": answer}}, separators=(",", ":")), flush=True)
"#
        );
        let worker = root.join("worker");
        let ssh = root.join("ssh");
        for path in [&worker, &ssh] {
            aac_test_support::write_executable(path, &script, 0o700).expect("write fixture script");
        }
        let sha = aac_core::sha256_hex(script.as_bytes());
        let catalog = json!({"artifacts": [
            {"file": worker, "target": "x86_64-unknown-linux-gnu", "version": "0.1.0", "sha256": sha},
            {"file": worker, "target": "aarch64-apple-darwin", "version": "0.1.0", "sha256": sha},
            {"file": worker, "target": "x86_64-pc-windows-msvc", "version": "0.1.0", "sha256": sha},
        ]});
        fs::write(root.join("catalog.json"), catalog.to_string()).expect("write catalog");
        fs::write(root.join("id_key"), "fixture").expect("write key");
        fs::write(root.join("known_hosts"), "fixture").expect("write known_hosts");
        fs::write(
            root.join("config.yaml"),
            json!({
                "agentTransport": "on",
                "agentTransportSsh": {
                    "identityFile": root.join("id_key"),
                    "knownHostsFile": root.join("known_hosts"),
                }
            })
            .to_string(),
        )
        .expect("write config.yaml");
        let path_env = std::env::join_paths([
            root.clone(),
            PathBuf::from("/usr/bin"),
            PathBuf::from("/bin"),
        ])
        .expect("PATH");
        let child = Command::new(std::env::current_exe().expect("test binary"))
            .args([
                "--exact",
                "analytics_writers::tests::legacy_agent_oversized_messages_reply_child",
                "--nocapture",
                "--ignored",
            ])
            .env_clear()
            .env("PATH", path_env)
            .env("HOME", &root)
            .env("CCS_HOME", &root)
            .env("AAC_AGENT_PACKAGE_ROOT", &package)
            .env("AAC_AGENT_IDENTITY_FILE", root.join("id_key"))
            .env("AAC_AGENT_KNOWN_HOSTS_FILE", root.join("known_hosts"))
            .env("AAC_AGENT_CATALOG", root.join("catalog.json"))
            .env("AAC_TEST_LEGACY_SCAN_ROOT", &root)
            .output()
            .expect("run legacy agent child");
        let stdout = String::from_utf8_lossy(&child.stdout);
        let stderr = String::from_utf8_lossy(&child.stderr);
        assert!(
            child.status.success()
                && stdout.contains(
                    "test analytics_writers::tests::legacy_agent_oversized_messages_reply_child ... ok"
                ),
            "legacy agent retry child failed:\nstdout:\n{stdout}\nstderr:\n{stderr}"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    #[ignore = "driven by legacy_agent_oversized_messages_reply_retries_hours_only"]
    async fn legacy_agent_oversized_messages_reply_child() {
        let root = PathBuf::from(
            std::env::var_os("AAC_TEST_LEGACY_SCAN_ROOT").expect("AAC_TEST_LEGACY_SCAN_ROOT"),
        );
        let agents = Arc::new(crate::agent_transport::Agents::new(root));
        let mac_alias = aac_status::computers::registry()["mac"]["sshAlias"]
            .as_str()
            .expect("mac ssh alias")
            .to_owned();
        let remote_mac = crate::agent_transport::UsageHost {
            id: "mac".into(),
            platform: "mac",
            alias: Some(mac_alias),
            agent_available: true,
            fixed_ssh_available: false,
        };
        assert!(
            !fixed_scanner::eligible(&remote_mac),
            "remote mac must not be eligible for fixed_scanner"
        );
        let local_ubuntu = crate::agent_transport::UsageHost {
            id: "ubuntu".into(),
            platform: "ubuntu",
            alias: None,
            agent_available: true,
            fixed_ssh_available: false,
        };
        let raw_args = serde_json::value::to_raw_value(&json!({
            "kinds": ["codex"],
            "minDateMs": 0,
            "immutableSqlite": false,
            "messages": true,
            "fingerprints": {"codex": {}},
        }))
        .expect("raw args");
        let args = Arc::new(crate::agent_transport::ArgsText::new(raw_args));

        for (label, host) in [("remote_mac", &remote_mac), ("local_ubuntu", &local_ubuntu)] {
            let bytes = scan_live_host(&agents, host, Arc::clone(&args), label)
                .await
                .unwrap_or_else(|cause| {
                    panic!("{label}: scan_live_host must retry hours-only, got {cause:?}")
                });
            let answer: Value = serde_json::from_slice(&bytes.bytes().expect("retry bytes"))
                .expect("valid v2 answer JSON");
            assert_eq!(answer["version"], 2, "{label}: {answer}");
            assert_eq!(answer["rows"][0]["i"], 12, "{label}: {answer}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_older_agent_that_refuses_a_newer_kind_still_scans_the_shared_kinds() {
        use std::process::Command;
        use std::time::Duration;

        let dir = tempfile::tempdir().expect("fixture root");
        let root = dir.path().canonicalize().expect("canonical fixture root");
        let real = std::env::var_os("AAC_TEST_SCAN_AGENT").map(PathBuf::from);
        let handshake: Value = match &real {
            Some(agent) => {
                let mut probe = Command::new(agent);
                probe.arg("--version").env_clear().env("HOME", &root);
                let (status, stdout, stderr) = run_bounded(
                    &mut probe,
                    &root,
                    "real-agent-version",
                    Duration::from_secs(30),
                );
                assert!(
                    status.success(),
                    "the real agent's --version failed:\nstdout:\n{stdout}\nstderr:\n{stderr}"
                );
                serde_json::from_str(&stdout).expect("real agent handshake")
            }
            None => json!({"name": "aac-agent", "version": "0.1.0", "protocol": 1}),
        };
        let version = handshake["version"]
            .as_str()
            .expect("handshake version")
            .to_owned();
        let script = format!(
            r#"#!/bin/sh
""":"
case " $* " in *" -G "*) exit 0 ;; esac
if command -v python3 >/dev/null 2>&1; then exec python3 "$0" "$@"; fi
exec /usr/bin/python3 "$0" "$@"
":"""
import json, os, re, shlex, sys
from pathlib import Path
REAL = {real:?}
HANDSHAKE = json.loads({handshake:?})
LOG = {log:?}
VIA = "ssh" if Path(sys.argv[0]).name == "ssh" else "local"
KNOWN = ["claude", "codex", "omp", "muse", "zcode", "antigravity", "vibe", "devin", "cursor"]
with open({groups:?}, "a") as groups:
    groups.write(str(os.getpgrp()) + "\n")
if Path(sys.argv[0]).name == "ssh":
    if "-G" in sys.argv[1:]:
        sys.exit(0)
    stage = re.search(r"case '(probe|run)'", shlex.split(sys.argv[-1])[-1]).group(1)
    target = {remote_target:?}
else:
    stage = "probe" if sys.argv[1:] == ["--version"] else "run"
    target = {local_target:?}
if stage == "probe":
    handshake = dict(HANDSHAKE)
    handshake["target"] = target
    print(json.dumps(handshake))
    sys.exit(0)
def write_all(fd, data):
    while data:
        data = data[os.write(fd, data):]
data = b""
while b"\n" not in data:
    chunk = os.read(0, 65536)
    if not chunk:
        break
    data += chunk
req = json.loads(data.split(b"\n", 1)[0])
kinds = req["args"]["kinds"]
with open(LOG, "a") as log:
    log.write(json.dumps({{"kinds": kinds, "via": VIA}}) + "\n")
if REAL:
    read_end, write_end = os.pipe()
    if os.fork() == 0:
        os.close(read_end)
        quiet = os.open(os.devnull, os.O_WRONLY)
        os.dup2(quiet, 1)
        os.dup2(quiet, 2)
        try:
            write_all(write_end, data)
            while chunk := os.read(0, 65536):
                write_all(write_end, chunk)
        except OSError:
            pass
        os._exit(0)
    os.close(write_end)
    os.dup2(read_end, 0)
    os.close(read_end)
    os.execv(REAL, [REAL])
if any(kind not in KNOWN for kind in kinds):
    failure = {{"cause": "refused", "reason": None, "detail": "invalid scan request", "retry": {{"kind": "never"}}, "at": None}}
    print(json.dumps({{"type": "failure", "protocol": 1, "id": req["id"], "failure": failure}}, separators=(",", ":")), flush=True)
    sys.exit(1)
answer = {{
    "version": 2, "truncated": False, "discoveryTruncated": False,
    "kinds": {{kind: {{"state": "ok", "fingerprints": {{}}}} for kind in kinds}},
    "rows": [], "srows": [], "discovery": {{"kinds": {{}}}},
    "reader": {{"name": "aac-usage-scan"}}, "sessions": {{}},
}}
print(json.dumps({{"type": "result", "protocol": 1, "id": req["id"], "value": answer}}, separators=(",", ":")), flush=True)
"#,
            real = real
                .as_ref()
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_default(),
            handshake = handshake.to_string(),
            log = root.join("requests.jsonl").to_string_lossy(),
            groups = fixture_groups_file(&root).to_string_lossy(),
            remote_target = fixture_remote_target(),
            local_target = fixture_local_target(),
        );
        run_agent_fixture_child(
            &root,
            &script,
            &version,
            "analytics_writers::tests::an_older_agent_refusing_a_newer_kind_child",
            &[(
                "AAC_TEST_SCAN_AGENT_KNOWS",
                std::env::var("AAC_TEST_SCAN_AGENT_KNOWS").unwrap_or_default(),
            )],
        );
    }

    #[cfg(unix)]
    const FIXTURE_MAC_TARGET: &str = "aarch64-apple-darwin";

    #[cfg(unix)]
    fn fixture_remote_platform() -> &'static str {
        "mac"
    }

    #[cfg(unix)]
    fn fixture_remote_target() -> &'static str {
        FIXTURE_MAC_TARGET
    }

    #[cfg(unix)]
    fn fixture_local_target() -> &'static str {
        if cfg!(target_os = "macos") {
            FIXTURE_MAC_TARGET
        } else {
            "x86_64-unknown-linux-gnu"
        }
    }

    #[cfg(unix)]
    fn fixture_local_platform() -> &'static str {
        if cfg!(target_os = "macos") {
            "mac"
        } else {
            "ubuntu"
        }
    }

    #[cfg(unix)]
    fn fixture_hosts() -> [(&'static str, crate::agent_transport::UsageHost); 2] {
        let remote = fixture_remote_platform();
        let remote_alias = aac_status::computers::registry()[remote]["sshAlias"]
            .as_str()
            .expect("remote ssh alias")
            .to_owned();
        assert!(
            !crate::agent_transport::Selector::usage(remote, Some(remote_alias.as_str()))
                .is_local(),
            "the fixture dashboard must reach the {remote} host through SSH"
        );
        [
            (
                "remote",
                crate::agent_transport::UsageHost {
                    id: remote.into(),
                    platform: remote,
                    alias: Some(remote_alias),
                    agent_available: true,
                    fixed_ssh_available: false,
                },
            ),
            (
                "local",
                crate::agent_transport::UsageHost {
                    id: fixture_local_platform().into(),
                    platform: fixture_local_platform(),
                    alias: None,
                    agent_available: true,
                    fixed_ssh_available: false,
                },
            ),
        ]
    }

    #[cfg(unix)]
    fn fixture_route(host: &crate::agent_transport::UsageHost) -> &'static str {
        if host.alias.is_some() { "ssh" } else { "local" }
    }

    #[cfg(unix)]
    fn take_fixture_requests(log: &Path) -> Vec<Value> {
        let lines = std::fs::read_to_string(log).unwrap_or_default();
        std::fs::remove_file(log).ok();
        lines
            .lines()
            .map(|line| serde_json::from_str(line).expect("logged request"))
            .collect()
    }

    #[cfg(unix)]
    fn assert_fixture_route(
        requests: &[Value],
        host: &crate::agent_transport::UsageHost,
        case: &str,
    ) {
        let route = fixture_route(host);
        assert!(
            !requests.is_empty() && requests.iter().all(|request| request["via"] == route),
            "{case}: every request goes through {route}: {requests:?}"
        );
    }

    #[cfg(unix)]
    const FIXTURE_CLEANUP: std::time::Duration = std::time::Duration::from_secs(10);

    #[cfg(unix)]
    fn signal_group(
        group: &str,
        signal: &str,
        deadline: std::time::Instant,
    ) -> Result<bool, String> {
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};

        let mut kill = Command::new("/bin/kill")
            .args([signal, "--", group])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("start /bin/kill {signal} {group}: {error}"))?;
        loop {
            match kill.try_wait() {
                Ok(Some(status)) => return Ok(status.success()),
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Ok(None) => {
                    let _ = kill.kill();
                    let _ = kill.wait();
                    return Err(format!(
                        "/bin/kill {signal} {group} ran past the cleanup deadline"
                    ));
                }
                Err(error) => return Err(format!("poll /bin/kill {signal} {group}: {error}")),
            }
        }
    }

    #[cfg(unix)]
    fn stop_groups(
        groups: &[String],
        mut leader: Option<&mut std::process::Child>,
        deadline: std::time::Instant,
    ) -> Result<(), String> {
        use std::time::{Duration, Instant};

        for group in groups {
            signal_group(group, "-9", deadline)?;
        }
        if let Some(leader) = leader.as_deref_mut() {
            let _ = leader.kill();
        }
        loop {
            let leader_reaped = leader
                .as_deref_mut()
                .is_none_or(|leader| !matches!(leader.try_wait(), Ok(None)));
            let mut alive = Vec::new();
            for group in groups {
                if signal_group(group, "-0", deadline)? {
                    alive.push(group.as_str());
                }
            }
            if leader_reaped && alive.is_empty() {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "the fixture process groups {alive:?} outlived {} seconds after SIGKILL",
                    FIXTURE_CLEANUP.as_secs()
                ));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[cfg(unix)]
    fn finish_cleanup(result: Result<(), String>) {
        if let Err(message) = result {
            if std::thread::panicking() {
                eprintln!("{message}");
            } else {
                panic!("{message}");
            }
        }
    }

    #[cfg(unix)]
    struct FixtureChild(std::process::Child);

    #[cfg(unix)]
    impl FixtureChild {
        fn spawn_in_own_group(command: &mut std::process::Command) -> Self {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
            Self(command.spawn().expect("start the fixture child"))
        }

        fn stop_group(&mut self) -> Result<(), String> {
            let deadline = std::time::Instant::now() + FIXTURE_CLEANUP;
            let group = format!("-{}", self.0.id());
            stop_groups(&[group], Some(&mut self.0), deadline)
        }
    }

    #[cfg(unix)]
    impl Drop for FixtureChild {
        fn drop(&mut self) {
            finish_cleanup(self.stop_group());
        }
    }

    #[cfg(unix)]
    fn fixture_groups_file(root: &Path) -> PathBuf {
        root.join("scan-groups.txt")
    }

    #[cfg(unix)]
    struct ScanGroups(PathBuf);

    #[cfg(unix)]
    impl ScanGroups {
        fn stop(&self) -> Result<(), String> {
            let deadline = std::time::Instant::now() + FIXTURE_CLEANUP;
            let listed = std::fs::read_to_string(&self.0).unwrap_or_default();
            let mut groups = Vec::new();
            for line in listed.lines() {
                let id: u32 = line
                    .trim()
                    .parse()
                    .map_err(|_| format!("unreadable scan group {line:?}"))?;
                let group = format!("-{id}");
                if id > 1 && !groups.contains(&group) {
                    groups.push(group);
                }
            }
            stop_groups(&groups, None, deadline)
        }
    }

    #[cfg(unix)]
    impl Drop for ScanGroups {
        fn drop(&mut self) {
            finish_cleanup(self.stop());
        }
    }

    #[cfg(unix)]
    fn run_bounded(
        command: &mut std::process::Command,
        dir: &Path,
        name: &str,
        cap: std::time::Duration,
    ) -> (std::process::ExitStatus, String, String) {
        use std::fs;
        use std::process::Stdio;
        use std::time::{Duration, Instant};

        let stdout_path = dir.join(format!("{name}-stdout"));
        let stderr_path = dir.join(format!("{name}-stderr"));
        command
            .stdin(Stdio::null())
            .stdout(fs::File::create(&stdout_path).expect("child stdout file"))
            .stderr(fs::File::create(&stderr_path).expect("child stderr file"));
        let mut child = FixtureChild::spawn_in_own_group(command);
        let deadline = Instant::now() + cap;
        let status = loop {
            if let Some(status) = child.0.try_wait().expect("poll the fixture child") {
                break status;
            }
            assert!(
                Instant::now() < deadline,
                "the fixture child {name} ran past {} seconds",
                cap.as_secs()
            );
            std::thread::sleep(Duration::from_millis(50));
        };
        (
            status,
            fs::read_to_string(&stdout_path).unwrap_or_default(),
            fs::read_to_string(&stderr_path).unwrap_or_default(),
        )
    }

    #[cfg(unix)]
    fn run_agent_fixture_child(
        root: &Path,
        script: &str,
        version: &str,
        test: &str,
        extra_env: &[(&str, String)],
    ) {
        use std::fs;
        use std::os::unix::fs::PermissionsExt;
        use std::process::Command;
        use std::time::Duration;

        let run = root.join("run");
        fs::create_dir(&run).expect("private run dir");
        fs::set_permissions(&run, fs::Permissions::from_mode(0o700)).expect("private run mode");
        let package = root.join("package");
        fs::create_dir_all(package.join("web-dashboard/public")).expect("package tables");
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        fs::copy(
            repo.join("web-dashboard/public/computers.json"),
            package.join("web-dashboard/public/computers.json"),
        )
        .expect("copy computers.json");
        let worker = root.join("worker");
        let ssh = root.join("ssh");
        for path in [&worker, &ssh] {
            aac_test_support::write_executable(path, script, 0o700).expect("write fixture script");
        }
        let sha = aac_core::sha256_hex(script.as_bytes());
        let catalog = json!({"artifacts": [
            {"file": worker, "target": "x86_64-unknown-linux-gnu", "version": version, "sha256": sha},
            {"file": worker, "target": "aarch64-apple-darwin", "version": version, "sha256": sha},
        ]});
        fs::write(root.join("catalog.json"), catalog.to_string()).expect("write catalog");
        fs::write(root.join("id_key"), "fixture").expect("write key");
        fs::write(root.join("known_hosts"), "fixture").expect("write known_hosts");
        fs::write(
            root.join("config.yaml"),
            json!({
                "agentTransport": "on",
                "agentTransportSsh": {
                    "identityFile": root.join("id_key"),
                    "knownHostsFile": root.join("known_hosts"),
                }
            })
            .to_string(),
        )
        .expect("write config.yaml");
        let path_env = std::env::join_paths([
            root.to_path_buf(),
            PathBuf::from("/usr/bin"),
            PathBuf::from("/bin"),
        ])
        .expect("PATH");
        let mut command = Command::new(std::env::current_exe().expect("test binary"));
        command
            .args(["--exact", test, "--nocapture", "--ignored"])
            .env_clear()
            .env("PATH", path_env)
            .env("HOME", root)
            .env("CCS_HOME", root)
            .env("AAC_AGENT_PACKAGE_ROOT", &package)
            .env("AAC_AGENT_IDENTITY_FILE", root.join("id_key"))
            .env("AAC_AGENT_KNOWN_HOSTS_FILE", root.join("known_hosts"))
            .env("AAC_AGENT_CATALOG", root.join("catalog.json"))
            .env("AAC_TEST_LEGACY_SCAN_ROOT", root)
            .env(crate::dashboard_host::ENV, "none");
        for (key, value) in extra_env {
            command.env(key, value);
        }
        let _scan_groups = ScanGroups(fixture_groups_file(root));
        let (status, stdout, stderr) =
            run_bounded(&mut command, root, "child", Duration::from_secs(180));
        assert!(
            status.success() && stdout.contains(&format!("test {test} ... ok")),
            "fixture child {test} failed:\nstdout:\n{stdout}\nstderr:\n{stderr}"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    #[ignore = "driven by an_older_agent_that_refuses_a_newer_kind_still_scans_the_shared_kinds"]
    async fn an_older_agent_refusing_a_newer_kind_child() {
        let root = PathBuf::from(
            std::env::var_os("AAC_TEST_LEGACY_SCAN_ROOT").expect("AAC_TEST_LEGACY_SCAN_ROOT"),
        );
        let knows_grok = std::env::var("AAC_TEST_SCAN_AGENT_KNOWS").as_deref() == Ok("grok");
        let log = root.join("requests.jsonl");
        let agents = Arc::new(crate::agent_transport::Agents::new(root));
        let hosts = fixture_hosts();
        let newer: Vec<String> = aac_providers::scanner_kinds().map(str::to_owned).collect();
        let older: Vec<String> = newer
            .iter()
            .filter(|kind| !aac_providers::LATER_SCANNER_KINDS.contains(&kind.as_str()))
            .cloned()
            .collect();
        for (label, host) in &hosts {
            for (request, kinds) in [("older request", &older), ("newer request", &newer)] {
                let args = serde_json::value::to_raw_value(&scan_request(
                    kinds,
                    0,
                    json!({}),
                    false,
                    None,
                    false,
                ))
                .expect("raw args");
                let held = scan_live_host(
                    &agents,
                    host,
                    Arc::new(crate::agent_transport::ArgsText::new(args)),
                    label,
                )
                .await
                .unwrap_or_else(|cause| {
                    panic!(
                        "{label} {request}: the shared kinds must still be scanned, got {cause:?}"
                    )
                });
                let requests = take_fixture_requests(&log);
                let case = format!("{label} {request}");
                assert_fixture_route(&requests, host, &case);
                let later = requests
                    .iter()
                    .filter(|logged| {
                        logged["kinds"]
                            .as_array()
                            .expect("logged kinds")
                            .iter()
                            .any(|kind| {
                                kind.as_str().is_some_and(|kind| {
                                    aac_providers::LATER_SCANNER_KINDS.contains(&kind)
                                })
                            })
                    })
                    .count();
                let once = usize::from(request == "newer request");
                assert_eq!(
                    later, once,
                    "{case}: {once} request carries Grok Build: {requests:?}"
                );
                let answer: Value =
                    serde_json::from_slice(&held.bytes().expect("answer bytes")).expect("answer");
                let mut answered: Vec<&str> = answer["kinds"]
                    .as_object()
                    .expect("answer kinds")
                    .keys()
                    .map(String::as_str)
                    .collect();
                answered.sort_unstable();
                let mut expected: Vec<&str> = if knows_grok || request == "older request" {
                    kinds.iter().map(String::as_str).collect()
                } else {
                    older.iter().map(String::as_str).collect()
                };
                expected.sort_unstable();
                assert_eq!(answered, expected, "{label} {request}");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_release_76_agent_is_asked_for_grok_build_once_and_still_lands_the_shared_usage() {
        let dir = tempfile::tempdir().expect("fixture root");
        let root = dir.path().canonicalize().expect("canonical fixture root");
        let older: Vec<&str> = aac_providers::scanner_kinds()
            .filter(|kind| !aac_providers::LATER_SCANNER_KINDS.contains(kind))
            .collect();
        let now = aac_store::engine::now_ms() as i64;
        let hour = chrono::DateTime::from_timestamp_millis(now - 2 * 3_600_000)
            .expect("fixture hour")
            .format("%Y-%m-%d %H:00")
            .to_string();
        let script = format!(
            r#"#!/bin/sh
""":"
case " $* " in *" -G "*) exit 0 ;; esac
if command -v python3 >/dev/null 2>&1; then exec python3 "$0" "$@"; fi
exec /usr/bin/python3 "$0" "$@"
":"""
import json, os, re, shlex, sys
from pathlib import Path
KNOWN = {known}
LOG = {log:?}
VIA = "ssh" if Path(sys.argv[0]).name == "ssh" else "local"
with open({groups:?}, "a") as groups:
    groups.write(str(os.getpgrp()) + "\n")
if Path(sys.argv[0]).name == "ssh":
    if "-G" in sys.argv[1:]:
        sys.exit(0)
    stage = re.search(r"case '(probe|run)'", shlex.split(sys.argv[-1])[-1]).group(1)
    target = {remote_target:?}
else:
    stage = "probe" if sys.argv[1:] == ["--version"] else "run"
    target = {local_target:?}
if stage == "probe":
    print(json.dumps({{"name": "aac-agent", "version": "0.1.0", "protocol": 1, "target": target}}))
    sys.exit(0)
req = json.loads(sys.stdin.buffer.readline())
args = req["args"]
kinds = args["kinds"]
with open(LOG, "a") as log:
    log.write(json.dumps({{"kinds": kinds, "messages": bool(args.get("messages")), "via": VIA}}) + "\n")
if any(kind not in KNOWN for kind in kinds):
    failure = {{"cause": "refused", "reason": None, "detail": "invalid scan request", "retry": {{"kind": "never"}}, "at": None}}
    print(json.dumps({{"type": "failure", "protocol": 1, "id": req["id"], "failure": failure}}, separators=(",", ":")), flush=True)
    sys.exit(1)
codex = "codex" in kinds
answer = {{
    "version": 2, "truncated": False, "discoveryTruncated": False,
    "kinds": {{kind: {{"state": "ok", "fingerprints": {{"f1": {{"size": 64, "mtimeMs": {now}}}}} if kind == "codex" else {{}}}} for kind in kinds}},
    "rows": [{{"k": "codex", "f": "f1", "m": "gpt-6", "h": {hour:?}, "i": 17, "o": 0, "cr": 0, "cw": 0, "c": 0.03125, "n": 1}}] if codex else [],
    "srows": [], "discovery": {{"kinds": {{}}}},
    "reader": {{"name": "aac-usage-scan"}}, "sessions": {{}},
}}
print(json.dumps({{"type": "result", "protocol": 1, "id": req["id"], "value": answer}}, separators=(",", ":")), flush=True)
"#,
            known = json!(older),
            log = root.join("requests.jsonl").to_string_lossy(),
            groups = fixture_groups_file(&root).to_string_lossy(),
            remote_target = fixture_remote_target(),
            local_target = fixture_local_target(),
        );
        run_agent_fixture_child(
            &root,
            &script,
            "0.1.0",
            "analytics_writers::tests::a_release_76_agent_refusing_grok_build_child",
            &[("AAC_TEST_FIXTURE_NOW", now.to_string())],
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    #[ignore = "driven by a_release_76_agent_is_asked_for_grok_build_once_and_still_lands_the_shared_usage"]
    async fn a_release_76_agent_refusing_grok_build_child() {
        let root = PathBuf::from(
            std::env::var_os("AAC_TEST_LEGACY_SCAN_ROOT").expect("AAC_TEST_LEGACY_SCAN_ROOT"),
        );
        let now: i64 = std::env::var("AAC_TEST_FIXTURE_NOW")
            .expect("AAC_TEST_FIXTURE_NOW")
            .parse()
            .expect("fixture clock");
        let agents = Arc::new(crate::agent_transport::Agents::new(root.clone()));
        let hosts = fixture_hosts();
        let log = root.join("requests.jsonl");
        let carries = |request: &Value, kind: &str| {
            request["kinds"]
                .as_array()
                .expect("logged kinds")
                .iter()
                .any(|asked| asked == kind)
        };
        let cutoff = now - 31 * DAY;
        for (label, host) in &hosts {
            for batch in [vec!["codex", "grok"], vec!["grok"]] {
                let batch: Vec<String> = batch.into_iter().map(str::to_owned).collect();
                let args = serde_json::value::to_raw_value(&scan_request(
                    &batch,
                    cutoff,
                    json!({}),
                    false,
                    None,
                    true,
                ))
                .expect("raw args");
                let answer = scan_live_host(
                    &agents,
                    host,
                    Arc::new(crate::agent_transport::ArgsText::new(args)),
                    label,
                )
                .await;
                let requests = take_fixture_requests(&log);
                let case = format!("{label} {batch:?}");
                assert_fixture_route(&requests, host, &case);
                assert_eq!(
                    requests
                        .iter()
                        .filter(|request| carries(request, "grok"))
                        .count(),
                    1,
                    "{case}: exactly one request carries Grok Build: {requests:?}"
                );
                assert!(
                    requests.iter().all(|request| request["kinds"]
                        .as_array()
                        .is_some_and(|kinds| !kinds.is_empty())),
                    "{case}: no empty request: {requests:?}"
                );
                let store = tempfile::tempdir_in(&root).expect("store root");
                let engine = Arc::new(
                    aac_store::ops::open_engine(
                        store.path().join("store").to_str().expect("store path"),
                        None,
                        None,
                    )
                    .expect("open store"),
                );
                let checkpoint =
                    scan_state::Checkpoint::load(&engine, &host.id).expect("load checkpoint");
                let owned: HashSet<String> = batch.iter().cloned().collect();
                let (states, activity) = land_calls(
                    &engine,
                    &root,
                    &host.id,
                    (now, cutoff),
                    checkpoint,
                    vec![(
                        batch.clone(),
                        Call::Answered {
                            packed: HashSet::new(),
                            ledger: HashSet::new(),
                            answer,
                        },
                    )],
                    &owned,
                );
                let grok = states
                    .iter()
                    .find(|source| source["tool"] == "grok")
                    .unwrap_or_else(|| panic!("{case}: grok state in {states:?}"));
                assert_eq!(grok["state"], "unreadable", "{case}: {grok}");
                assert_eq!(grok["cause"], "scanner_refused", "{case}: {grok}");
                if batch.len() == 1 {
                    assert_eq!(requests.len(), 1, "{case}: {requests:?}");
                    assert_eq!(states.len(), 1, "{case}: {states:?}");
                    continue;
                }
                assert_eq!(requests.len(), 2, "{case}: {requests:?}");
                assert_eq!(requests[1]["kinds"], json!(["codex"]), "{case}");
                assert_eq!(requests[1]["messages"], true, "{case}");
                let codex = activity["providers"]
                    .as_array()
                    .expect("providers")
                    .iter()
                    .find(|row| row["provider"] == "codex")
                    .unwrap_or_else(|| panic!("{case}: codex usage landed: {activity}"));
                assert_eq!(codex["totals"]["inputTokens"], 17, "{case}: {codex}");
            }
        }
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    #[test]
    fn standalone_oversized_reply_retries_hours_and_recovers_settled_log_messages() {
        use std::{fs, process::Command};

        let home = tempfile::tempdir().expect("fixture root");
        let root = home.path().canonicalize().expect("canonical fixture root");
        let computers = root.join("web-dashboard/public/computers.json");
        fs::create_dir_all(computers.parent().expect("computer table parent"))
            .expect("create computer table directory");
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web-dashboard/public/computers.json"),
            computers,
        )
        .expect("copy computer table");
        let directory = root.join("dist/native/aac-usage");
        let target = "x86_64-unknown-linux-gnu";
        let name = format!("{target}/aac-usage-scan");
        let scanner = directory.join(&name);
        fs::create_dir_all(scanner.parent().expect("scanner parent"))
            .expect("create scanner directory");
        let script = br#"#!/usr/bin/python3
import json, os, sys
from pathlib import Path
request = json.load(sys.stdin)
if request.get("messages"):
    sys.stdout.buffer.write(b" " * (16777216 + 1))
else:
    sys.stdout.buffer.write(Path(os.environ["CCS_HOME"], "hours.json").read_bytes())
"#;
        aac_test_support::write_executable(&scanner, script, 0o700).expect("write scanner stub");
        fs::write(
            directory.join("manifest.json"),
            json!({
                "name": "aac-usage-scan", "protocol": 3,
                "targets": {target: {"file": name, "size": script.len(), "sha256": sha256_hex(script)}}
            })
            .to_string(),
        )
        .expect("write scanner manifest");

        let test = "analytics_writers::tests::standalone_oversized_reply_recovers_messages_child";
        let output = Command::new(std::env::current_exe().expect("test binary"))
            .args(["--exact", test, "--nocapture", "--ignored"])
            .env_clear()
            .env("HOME", &root)
            .env("CCS_HOME", &root)
            .env("TMPDIR", &root)
            .env("AAC_AGENT_PACKAGE_ROOT", &root)
            .output()
            .expect("run standalone scanner child");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains(&format!("test {test} ... ok")),
            "{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    #[tokio::test]
    #[ignore = "driven by standalone_oversized_reply_retries_hours_and_recovers_settled_log_messages"]
    async fn standalone_oversized_reply_recovers_messages_child() {
        use std::{
            fs,
            time::{Duration, UNIX_EPOCH},
        };

        let home = PathBuf::from(std::env::var_os("CCS_HOME").expect("isolated scanner home"));
        let now = aac_store::engine::now_ms() as i64;
        let cutoff = now - 31 * DAY;
        let kinds = vec!["omp".to_owned()];
        let directory = home.join(".omp/agent/sessions");
        fs::create_dir_all(&directory).expect("create OMP sessions directory");
        let acknowledged = directory.join("2026-09-18T22-48-24_acknowledged.jsonl");
        let old = directory.join("2026-09-18T22-48-24_old.jsonl");
        let turn = |age, tokens| {
            let timestamp = aac_num::ecma::to_iso_string(now - age).expect("turn timestamp");
            json!({"type": "message", "id": format!("turn-{tokens}"), "timestamp": timestamp,
                "message": {"role": "assistant", "model": "fixture-model",
                    "usage": {"input": tokens, "output": 1, "cacheRead": 0, "cacheWrite": 0}}})
            .to_string()
                + "\n"
        };
        let first_turn = turn(DAY, 3);
        fs::write(&acknowledged, &first_turn).expect("write acknowledged log");

        let env = aac_usage::discover::env_from([
            ("HOME".into(), home.to_string_lossy().into_owned()),
            ("CCS_HOME".into(), home.to_string_lossy().into_owned()),
        ]);
        let scan = |request: &Value| {
            let request = aac_usage::protocol::parse_request(request.to_string().as_bytes())
                .expect("parse scan request");
            aac_usage::protocol::scan(&request, &home, &env)
        };
        let initial = scan(&json!({"kinds": kinds, "minDateMs": cutoff, "messages": true}));
        assert_eq!(
            initial["messages"]
                .as_array()
                .expect("initial messages")
                .len(),
            1
        );
        let initial_prints = &initial["kinds"]["omp"]["fingerprints"];
        let acknowledged_key = initial_prints
            .as_object()
            .expect("initial print map")
            .keys()
            .next()
            .expect("acknowledged fingerprint key");
        fs::write(&acknowledged, first_turn + &turn(DAY - 1000, 7)).expect("append the new turn");
        fs::write(&old, turn(8 * DAY, 17)).expect("write eight-day-old log");
        let mtime = UNIX_EPOCH + Duration::from_millis((now - 8 * DAY) as u64);
        fs::File::options()
            .write(true)
            .open(&old)
            .expect("open old log")
            .set_times(fs::FileTimes::new().set_modified(mtime))
            .expect("age old log");

        let engine = aac_store::ops::open_engine(
            home.join("store").to_str().expect("fixture store path"),
            None,
            None,
        )
        .expect("open scanner checkpoint store");
        let pricing = ResolverPricing::new(&home);
        let apply = |checkpoint: &mut scan_state::Checkpoint, answer| {
            let (_, saved) = apply_calls(
                checkpoint,
                &engine,
                "ubuntu",
                (now, cutoff),
                vec![(
                    kinds.clone(),
                    Call::Answered {
                        packed: HashSet::new(),
                        ledger: HashSet::new(),
                        answer: Ok(answer),
                    },
                )],
                &|_| (false, false),
                &pricing,
                &mut Vec::new(),
            )
            .expect("apply scanner reply");
            saved
                .expect("checkpoint save")
                .expect("save scanner checkpoint");
        };

        let mut checkpoint =
            scan_state::Checkpoint::load(&engine, "ubuntu").expect("load initial checkpoint");
        let mut acknowledged_scan = initial.clone();
        acknowledged_scan
            .as_object_mut()
            .expect("initial scan reply object")
            .remove("messages");
        apply(
            &mut checkpoint,
            scan_answer::Held::plain(
                serde_json::to_vec(&acknowledged_scan).expect("encode acknowledged reply"),
            ),
        );

        let request = json!({"kinds": kinds, "minDateMs": cutoff, "messages": true});
        let settled = HashMap::from([("omp".to_owned(), (now - 3 * DAY) as u64)]);
        let mut checkpoint =
            scan_state::Checkpoint::load(&engine, "ubuntu").expect("load pre-retry checkpoint");
        let requests = checkpoint
            .requests(&engine, "ubuntu", request.clone(), &kinds, &settled, now)
            .expect("build pre-retry request");
        let args = checkpoint
            .args(&engine, "ubuntu", &requests, &kinds)
            .expect("build pre-retry arguments")
            .expect("pre-retry arguments");
        let mut hours_request = args.value();
        hours_request
            .as_object_mut()
            .expect("hours request object")
            .remove("messages");
        fs::write(
            home.join("hours.json"),
            serde_json::to_vec(&scan(&hours_request)).expect("encode hours-only response"),
        )
        .expect("write hours-only response");

        let agents = Arc::new(crate::agent_transport::Agents::new(home.clone()));
        let host = crate::agent_transport::UsageHost {
            id: "ubuntu".into(),
            platform: "ubuntu",
            alias: None,
            agent_available: false,
            fixed_ssh_available: false,
        };
        assert_eq!(
            scan_host(
                &agents,
                &host,
                Arc::clone(&args.text),
                SCAN_DEADLINE_MS,
                "oversized"
            )
            .await,
            Err(aac_core::Cause::OutputTooLarge)
        );
        let retry = scan_live_host(&agents, &host, args.text, "hours-only")
            .await
            .expect("retry without messages");
        apply(&mut checkpoint, retry);

        let mut checkpoint =
            scan_state::Checkpoint::load(&engine, "ubuntu").expect("reload saved retry");
        let requests = checkpoint
            .requests(&engine, "ubuntu", request, &kinds, &settled, now)
            .expect("build recovery request");
        let args = checkpoint
            .args(&engine, "ubuntu", &requests, &kinds)
            .expect("build recovery arguments")
            .expect("recovery arguments");
        let next = scan(&args.value());
        let mut tokens: Vec<_> = next["messages"]
            .as_array()
            .expect("recovered messages")
            .iter()
            .map(|message| message["i"].as_u64().expect("message input tokens"))
            .collect();
        tokens.sort_unstable();
        assert_eq!(
            tokens,
            [7, 17],
            "the retry must leave both unsent messages due"
        );
        assert_eq!(
            args.value()["fingerprints"]["omp"][acknowledged_key]["msgThrough"],
            initial_prints[acknowledged_key]["msgThrough"]
        );
    }

    #[test]
    fn mirrored_claude_messages_are_pruned_and_orphaned_mirrors_are_kept() {
        let dir = tempfile::tempdir().expect("temp dir");
        let engine =
            aac_store::ops::open_engine(dir.path().to_str().expect("store path"), None, None)
                .expect("open engine");
        let now = 1_795_000_000_000i64;
        let cutoff = now - 31 * DAY;
        let hour = (now - 3_600_000).div_euclid(3_600_000) * 3_600_000;
        let hour_m2 = hour - 2 * 3_600_000;
        let hour_m3 = hour - 3 * 3_600_000;
        let h_label = |ms: i64| {
            let s = aac_num::ecma::to_iso_string(ms).expect("iso");
            s[..13].replace('T', " ") + ":00"
        };
        let kinds = vec!["claude".to_owned()];
        let pricing = ResolverPricing::new(dir.path());

        let ubuntu_answer = json!({
            "version": 2, "reader": {"name": "aac-usage-scan"},
            "kinds": {"claude": {"state": "ok", "fingerprints": {
                "orig-shared": {"size": 640, "mtimeMs": now, "claudeName": "shared-sess-1", "claudeMirror": false, "msgThrough": 640, "msgHead": "h1"}
            }}},
            "rows": [{"k": "claude", "f": "orig-shared", "m": "claude-opus-4-5", "h": h_label(hour), "i": 100, "o": 10, "cr": 0, "cw": 0, "c": 0.0, "n": 1}],
            "srows": [],
            "messages": [{"k": "claude", "f": "orig-shared", "key": "1111111111111111", "at": hour + 1000, "m": "claude-opus-4-5", "i": 100, "o": 10}]
        });
        let mac_answer = json!({
            "version": 2, "reader": {"name": "aac-usage-scan"},
            "kinds": {"claude": {"state": "ok", "fingerprints": {
                "mir-shared": {"size": 640, "mtimeMs": now, "claudeName": "shared-sess-1", "claudeMirror": true, "msgThrough": 640, "msgHead": "h2"},
                "loc-same-h": {"size": 320, "mtimeMs": now, "claudeName": "mac-same-h", "claudeMirror": false, "msgThrough": 320, "msgHead": "h3"},
                "loc-other-h": {"size": 320, "mtimeMs": now, "claudeName": "mac-other-h", "claudeMirror": false, "msgThrough": 320, "msgHead": "h4"},
                "mir-orphan": {"size": 320, "mtimeMs": now, "claudeName": "orphan-sess", "claudeMirror": true, "msgThrough": 320, "msgHead": "h5"}
            }}},
            "rows": [
                {"k": "claude", "f": "mir-shared", "m": "claude-opus-4-5", "h": h_label(hour), "i": 100, "o": 10, "cr": 0, "cw": 0, "c": 0.0, "n": 1},
                {"k": "claude", "f": "loc-same-h", "m": "claude-opus-4-5", "h": h_label(hour), "i": 50, "o": 5, "cr": 0, "cw": 0, "c": 0.0, "n": 1},
                {"k": "claude", "f": "loc-other-h", "m": "claude-opus-4-5", "h": h_label(hour_m3), "i": 40, "o": 4, "cr": 0, "cw": 0, "c": 0.0, "n": 1},
                {"k": "claude", "f": "mir-orphan", "m": "claude-opus-4-5", "h": h_label(hour_m2), "i": 30, "o": 3, "cr": 0, "cw": 0, "c": 0.0, "n": 1}
            ],
            "srows": [],
            "messages": [
                {"k": "claude", "f": "mir-shared", "key": "2222222222222222", "at": hour + 1000, "m": "claude-opus-4-5", "i": 100, "o": 10},
                {"k": "claude", "f": "loc-same-h", "key": "3333333333333333", "at": hour + 2000, "m": "claude-opus-4-5", "i": 50, "o": 5},
                {"k": "claude", "f": "loc-other-h", "key": "4444444444444444", "at": hour_m3 + 1000, "m": "claude-opus-4-5", "i": 40, "o": 4},
                {"k": "claude", "f": "mir-orphan", "key": "5555555555555555", "at": hour_m2 + 1000, "m": "claude-opus-4-5", "i": 30, "o": 3}
            ]
        });
        let win_answer = json!({
            "version": 2, "reader": {"name": "aac-usage-scan"},
            "kinds": {"claude": {"state": "ok", "fingerprints": {
                "win-mir": {"size": 640, "mtimeMs": now, "claudeName": "shared-sess-1", "claudeMirror": true, "msgThrough": 640, "msgHead": "h6"}
            }}},
            "rows": [{"k": "claude", "f": "win-mir", "m": "claude-opus-4-5", "h": h_label(hour), "i": 100, "o": 10, "cr": 0, "cw": 0, "c": 0.0, "n": 1}],
            "srows": [],
            "messages": [{"k": "claude", "f": "win-mir", "key": "6666666666666666", "at": hour + 1000, "m": "claude-opus-4-5", "i": 100, "o": 10}]
        });

        let mut states = Vec::new();
        let mut claude_parts = Vec::new();
        for (host, ans) in [
            ("mac", mac_answer),
            ("windows", win_answer),
            ("ubuntu", ubuntu_answer),
        ] {
            let mut cp = scan_state::Checkpoint::load(&engine, host).expect("load checkpoint");
            let (applied, saved) = apply_calls(
                &mut cp,
                &engine,
                host,
                (now, cutoff),
                vec![(
                    kinds.clone(),
                    Call::Answered {
                        packed: HashSet::new(),
                        ledger: HashSet::new(),
                        answer: Ok(scan_answer::Held::plain(
                            serde_json::to_vec(&ans).expect("encode answer"),
                        )),
                    },
                )],
                &|_| (false, false),
                &pricing,
                &mut states,
            )
            .expect("apply_calls");
            saved.expect("saved option").expect("saved ok");
            claude_parts.extend(applied.claude);
        }

        let scanner_owned: HashSet<String> = HashSet::from(["claude".to_owned()]);
        let no_local: HashSet<String> = HashSet::new();
        let frame = ReportFrame {
            window_from_ms: cutoff,
            now,
            local_complete: &no_local,
            scanner_owned: &scanner_owned,
        };
        let mut shaped = Shaped::default();
        let ingestor = Ingestor::default();
        shape_claude(
            &engine,
            claude_parts,
            &mut states,
            &pricing,
            &frame,
            &mut shaped,
            &ingestor,
        );
        let (typed, _) = shaped.finish().expect("shaped reports");
        assert!(
            ingest_live_reports(&engine, typed)
                .expect("ingest live reports")
                .refused
                .is_empty()
        );

        let kept: Vec<(String, String)> = activity::dump_messages(&engine)
            .expect("dump messages")
            .into_iter()
            .map(|(c, _, m)| (c, m.k))
            .collect();
        assert_eq!(
            kept.len(),
            4,
            "expected ubuntu original + mac local same-hour + mac local other-hour + mac orphan mirror: {kept:?}"
        );
        assert!(kept.contains(&("ubuntu".into(), "1111111111111111".into())));
        assert!(kept.contains(&("mac".into(), "3333333333333333".into())));
        assert!(kept.contains(&("mac".into(), "4444444444444444".into())));
        assert!(kept.contains(&("mac".into(), "5555555555555555".into())));
        assert!(
            !kept
                .iter()
                .any(|(_, k)| k == "2222222222222222" || k == "6666666666666666"),
            "mirrored messages owned by ubuntu must never be stored on observing hosts: {kept:?}"
        );

        for host in ["ubuntu", "mac", "windows"] {
            let pending =
                scan_state::pending_messages(&engine, host, "claude").expect("pending messages");
            assert!(
                pending.is_empty(),
                "{host} outbox must be empty after pass, got {} entries",
                pending.len()
            );
        }
    }

    #[test]
    fn settled_and_aged_out_live_messages_retire_without_dropping_durable_hours() {
        let dir = tempfile::tempdir().expect("temp dir");
        let engine =
            aac_store::ops::open_engine(dir.path().to_str().expect("store path"), None, None)
                .expect("open engine");
        let hour_ms = 3_600_000i64;
        let now = (1_795_000_000_000i64 / hour_ms) * hour_ms;
        let cutoff = now - 31 * DAY;
        let settled_with_cell = now - 80 * hour_ms;
        let settled_empty = now - 79 * hour_ms;
        let near_window_edge = now - 30 * DAY - 20 * hour_ms;
        let pricing = ResolverPricing::new(dir.path());
        let kinds = vec!["codex".to_owned()];

        let settle_report: aac_store::contract::Report = serde_json::from_value(json!({
            "schema": aac_store::contract::REPORT_SCHEMA,
            "computer": "ubuntu", "tool": "codex",
            "readAt": aac_store::usage::iso(now),
            "state": "ok", "complete": true,
            "coverFrom": aac_store::usage::iso(cutoff),
            "cells": [
                {
                    "hour": aac_store::usage::iso(settled_with_cell), "modelRaw": "gpt-6",
                    "inputTokens": 20, "outputTokens": 0, "cacheCreationTokens": 0, "cacheReadTokens": 0,
                    "costUsd": 0.0
                },
                {
                    "hour": aac_store::usage::iso(now - hour_ms), "modelRaw": "gpt-6",
                    "inputTokens": 10, "outputTokens": 0, "cacheCreationTokens": 0, "cacheReadTokens": 0,
                    "costUsd": 0.0
                }
            ]
        }))
        .expect("settle report");
        activity::ingest(&engine, &[settle_report]).expect("ingest settle report");

        let answer = json!({
            "version": 2, "reader": {"name": "aac-usage-scan"},
            "kinds": {"codex": {"state": "ok", "fingerprints": {
                "f1": {"size": 640, "mtimeMs": now, "msgThrough": 640, "msgHead": "h1"}
            }}},
            "rows": [], "srows": [],
            "messages": [
                {"k": "codex", "f": "f1", "key": "aaaaaaaaaaaaaaaa", "at": settled_with_cell + 1000, "m": "gpt-6", "i": 20},
                {"k": "codex", "f": "f1", "key": "bbbbbbbbbbbbbbbb", "at": settled_empty + 1000, "m": "gpt-6", "i": 15},
                {"k": "codex", "f": "f1", "key": "cccccccccccccccc", "at": near_window_edge + 1000, "m": "gpt-6", "i": 5}
            ]
        });
        let mut cp = scan_state::Checkpoint::load(&engine, "ubuntu").expect("load cp");
        let (_, saved) = apply_calls(
            &mut cp,
            &engine,
            "ubuntu",
            (now, cutoff),
            vec![(
                kinds,
                Call::Answered {
                    packed: HashSet::new(),
                    ledger: HashSet::new(),
                    answer: Ok(scan_answer::Held::plain(
                        serde_json::to_vec(&answer).expect("encode"),
                    )),
                },
            )],
            &|_| (false, false),
            &pricing,
            &mut Vec::new(),
        )
        .expect("apply_calls");
        saved.expect("saved").expect("saved ok");

        let partial_now: aac_store::contract::Report = serde_json::from_value(json!({
            "schema": aac_store::contract::REPORT_SCHEMA,
            "computer": "ubuntu", "tool": "codex",
            "readAt": aac_store::usage::iso(now),
            "state": "partial",
        }))
        .expect("partial codex");
        assert!(
            ingest_live_reports(&engine, vec![partial_now])
                .expect("ingest partial codex")
                .refused
                .is_empty()
        );
        let stored_codex: Vec<String> = activity::dump_messages(&engine)
            .expect("dump messages")
            .into_iter()
            .map(|(_, _, m)| m.k)
            .collect();
        assert_eq!(
            stored_codex,
            vec!["aaaaaaaaaaaaaaaa".to_owned()],
            "settled durable hour must publish while settled missing-cell hours must not"
        );
        assert!(
            scan_state::pending_messages(&engine, "ubuntu", "codex")
                .expect("pending codex")
                .is_empty(),
            "settled missing-cell messages must retire from outbox"
        );

        let omp_answer = json!({
            "version": 2, "reader": {"name": "aac-usage-scan"},
            "kinds": {"omp": {"state": "ok", "fingerprints": {
                "f2": {"size": 100, "mtimeMs": now, "msgThrough": 100, "msgHead": "h2"}
            }}},
            "rows": [], "srows": [],
            "messages": [
                {"k": "omp", "f": "f2", "key": "dddddddddddddddd", "at": near_window_edge + 1000, "m": "gpt-6", "i": 9}
            ]
        });
        let mut cp = scan_state::Checkpoint::load(&engine, "ubuntu").expect("load omp cp");
        let (_, saved) = apply_calls(
            &mut cp,
            &engine,
            "ubuntu",
            (now, cutoff),
            vec![(
                vec!["omp".to_owned()],
                Call::Answered {
                    packed: HashSet::new(),
                    ledger: HashSet::new(),
                    answer: Ok(scan_answer::Held::plain(
                        serde_json::to_vec(&omp_answer).expect("encode omp"),
                    )),
                },
            )],
            &|_| (false, false),
            &pricing,
            &mut Vec::new(),
        )
        .expect("apply omp");
        saved.expect("omp saved").expect("omp saved ok");

        let partial_omp_now: aac_store::contract::Report = serde_json::from_value(json!({
            "schema": aac_store::contract::REPORT_SCHEMA,
            "computer": "ubuntu", "tool": "omp",
            "readAt": aac_store::usage::iso(now),
            "state": "partial",
        }))
        .expect("partial omp now");
        ingest_live_reports(&engine, vec![partial_omp_now]).expect("ingest omp now");
        assert_eq!(
            scan_state::pending_messages(&engine, "ubuntu", "omp")
                .expect("pending omp now")
                .len(),
            1,
            "in-window unsettled message must wait for its hour cell"
        );

        let partial_omp_later: aac_store::contract::Report = serde_json::from_value(json!({
            "schema": aac_store::contract::REPORT_SCHEMA,
            "computer": "ubuntu", "tool": "omp",
            "readAt": aac_store::usage::iso(now + 2 * DAY),
            "state": "partial",
        }))
        .expect("partial omp later");
        ingest_live_reports(&engine, vec![partial_omp_later]).expect("ingest omp later");
        assert!(
            scan_state::pending_messages(&engine, "ubuntu", "omp")
                .expect("pending omp later")
                .is_empty(),
            "message aged out of the 31-day live window must retire from outbox"
        );

        let muse_answer = json!({
            "version": 2, "reader": {"name": "aac-usage-scan"},
            "kinds": {"muse": {"state": "ok", "fingerprints": {
                "f3": {"size": 100, "mtimeMs": now, "msgThrough": 100, "msgHead": "h3"}
            }}},
            "rows": [], "srows": [],
            "messages": [
                {"k": "muse", "f": "f3", "key": "eeeeeeeeeeeeeeee", "at": now - hour_ms + 1000, "m": "gpt-6", "i": 4}
            ]
        });
        let mut cp = scan_state::Checkpoint::load(&engine, "ubuntu").expect("load muse cp");
        let (_, saved) = apply_calls(
            &mut cp,
            &engine,
            "ubuntu",
            (now, cutoff),
            vec![(
                vec!["muse".to_owned()],
                Call::Answered {
                    packed: HashSet::new(),
                    ledger: HashSet::new(),
                    answer: Ok(scan_answer::Held::plain(
                        serde_json::to_vec(&muse_answer).expect("encode muse"),
                    )),
                },
            )],
            &|_| (false, false),
            &pricing,
            &mut Vec::new(),
        )
        .expect("apply muse");
        saved.expect("muse saved").expect("muse saved ok");
        let complete_empty_muse: aac_store::contract::Report = serde_json::from_value(json!({
            "schema": aac_store::contract::REPORT_SCHEMA,
            "computer": "ubuntu", "tool": "muse",
            "readAt": aac_store::usage::iso(now),
            "state": "no_usage", "complete": true,
            "coverFrom": aac_store::usage::iso(cutoff),
        }))
        .expect("complete no_usage muse");
        ingest_live_reports(&engine, vec![complete_empty_muse]).expect("ingest no_usage muse");
        assert!(
            scan_state::pending_messages(&engine, "ubuntu", "muse")
                .expect("pending muse")
                .is_empty(),
            "complete no_usage report covering an empty hour must retire its pending message"
        );
    }

    #[test]
    fn invalid_message_labels_never_abort_apply_calls_or_drop_hour_cells() {
        let dir = tempfile::tempdir().expect("temp dir");
        let engine =
            aac_store::ops::open_engine(dir.path().to_str().expect("store path"), None, None)
                .expect("open engine");
        let now = 1_795_000_000_000i64;
        let cutoff = now - 31 * DAY;
        let hour = (now - 3_600_000).div_euclid(3_600_000) * 3_600_000;
        let hour_label = {
            let s = aac_num::ecma::to_iso_string(hour).expect("iso");
            s[..13].replace('T', " ") + ":00"
        };
        let over_200_bytes = "é".repeat(150);
        let kinds = vec!["codex".to_owned(), "claude".to_owned()];
        let answer = json!({
            "version": 2, "reader": {"name": "aac-usage-scan"},
            "kinds": {
                "codex": {"state": "ok", "fingerprints": {"f-codex": {"size": 100, "mtimeMs": now, "msgThrough": 100, "msgHead": "hc"}}},
                "claude": {"state": "ok", "fingerprints": {"f-claude": {"size": 200, "mtimeMs": now, "claudeName": "c1", "claudeMirror": false, "msgThrough": 200, "msgHead": "hl"}}}
            },
            "rows": [
                {"k": "codex", "f": "f-codex", "m": "gpt-6", "h": hour_label, "i": 50, "o": 5, "cr": 0, "cw": 0, "c": 0.0, "n": 1},
                {"k": "claude", "f": "f-claude", "m": "claude-opus-4-5", "h": hour_label, "i": 80, "o": 8, "cr": 0, "cw": 0, "c": 0.0, "n": 1}
            ],
            "srows": [],
            "messages": [
                {"k": "codex", "f": "f-codex", "key": "1111111111111111", "at": hour + 1000, "m": "gpt-6", "i": 50, "o": 5},
                {"k": "claude", "f": "f-claude", "key": "2222222222222222", "at": hour + 1000, "m": "user@example.com", "i": 10, "o": 1},
                {"k": "claude", "f": "f-claude", "key": "3333333333333333", "at": hour + 2000, "m": over_200_bytes, "i": 20, "o": 2},
                {"k": "claude", "f": "f-claude", "key": "4444444444444444", "at": hour + 3000, "m": "ghp_123456789012345678901234567890123456", "i": 15, "o": 1},
                {"k": "claude", "f": "f-claude", "key": "5555555555555555", "at": hour + 4000, "m": "claude-opus\u{0085}4", "i": 15, "o": 2},
                {"k": "claude", "f": "f-claude", "key": "6666666666666666", "at": hour + 5000, "m": "claude-opus-4-5", "i": 20, "o": 2},
                {"k": "claude", "f": "f-claude", "key": "not-a-hex-key!!", "at": hour + 6000, "m": "claude-opus-4-5", "i": 10, "o": 1}
            ]
        });
        let pricing = ResolverPricing::new(dir.path());
        let mut states = Vec::new();
        let mut cp = scan_state::Checkpoint::load(&engine, "ubuntu").expect("load cp");
        let (applied, saved) = apply_calls(
            &mut cp,
            &engine,
            "ubuntu",
            (now, cutoff),
            vec![(
                kinds,
                Call::Answered {
                    packed: HashSet::new(),
                    ledger: HashSet::new(),
                    answer: Ok(scan_answer::Held::plain(
                        serde_json::to_vec(&answer).expect("encode"),
                    )),
                },
            )],
            &|_| (false, false),
            &pricing,
            &mut states,
        )
        .expect("apply_calls must not abort on invalid message labels");
        saved.expect("saved option").expect("checkpoint saved");

        let scanner_owned: HashSet<String> =
            HashSet::from(["codex".to_owned(), "claude".to_owned()]);
        let no_local: HashSet<String> = HashSet::new();
        let frame = ReportFrame {
            window_from_ms: cutoff,
            now,
            local_complete: &no_local,
            scanner_owned: &scanner_owned,
        };
        let mut shaped = Shaped::default();
        let ingestor = Ingestor::default();
        let early = Shaped::computer_sources(&states, 0, &scanner_owned);
        let built = Shaped::build(&frame, &states, early, HashMap::new(), applied.remote);
        shaped.keep(&ingestor, built);
        shape_claude(
            &engine,
            applied.claude.into_iter().collect(),
            &mut states,
            &pricing,
            &frame,
            &mut shaped,
            &ingestor,
        );
        let (typed, _) = shaped
            .finish()
            .expect("both codex and claude reports valid");
        assert!(
            ingest_live_reports(&engine, typed)
                .expect("ingest live reports")
                .refused
                .is_empty()
        );
        let cells = activity::dump_cells(&engine).expect("dump cells");
        assert_eq!(
            cells.len(),
            2,
            "both codex and claude hour cells must arrive"
        );
        let msgs = activity::dump_messages(&engine).expect("dump messages");
        assert_eq!(
            msgs.len(),
            6,
            "codex + 5 valid/sanitized claude messages must persist while bad-key message is skipped: {msgs:?}"
        );
        assert!(
            msgs.iter()
                .any(|(_, t, m)| t == "codex" && m.k == "1111111111111111"),
            "codex message must be stored"
        );
        assert!(
            msgs.iter()
                .any(|(_, t, m)| t == "claude" && m.k == "6666666666666666"),
            "valid claude message must be stored"
        );
        for (_, _, m) in &msgs {
            assert!(
                aac_store::contract::label_ok(&m.m, 200),
                "every persisted message model must satisfy label_ok: {:?}",
                m.m
            );
        }
    }
}

#[cfg(test)]
mod shaped_tests {
    use super::*;

    const NOW: i64 = 1_795_212_000_000;
    const HOUR_MS: i64 = 3_600_000;

    fn session_id(seed: usize) -> String {
        format!("{:016x}", 0x5eed_0000_u64 + seed as u64)
    }

    fn worker(tool: &str, host: &str, files: usize, bump: u64, dir: &Path) -> Value {
        let mut rows = Vec::new();
        let mut srows = Vec::new();
        for file in 0..files {
            let key = format!("{tool}:/fixture/{host}/{file}.jsonl");
            for hour in 0..3 {
                let at = NOW - (file as i64 % 3) * DAY - hour * HOUR_MS - HOUR_MS;
                let iso = aac_num::ecma::to_iso_string(at).expect("hour");
                let extra = if file == 0 { bump } else { 0 };
                rows.push(
                    json!({"k": tool, "f": key, "m": format!("model-{}", file % 3),
                    "h": format!("{} {}:00", &iso[..10], &iso[11..13]),
                    "i": 100 + file as u64 + extra, "o": 20, "cr": 500, "cw": 30, "n": 2}),
                );
            }
            srows.push(json!({"k": tool, "f": key, "s": session_id(file),
                "m": format!("model-{}", file % 3), "a": NOW - 3 * DAY, "z": NOW - HOUR_MS,
                "i": 300 + file as u64 + bump, "o": 60, "cr": 1500, "cw": 90, "n": 6}));
        }
        collect::worker_from_scan(&rows, &srows, tool, host, NOW, &ResolverPricing::new(dir))
    }

    fn answer_with_cuts(cuts: Value) -> Answer {
        serde_json::from_value(json!({
            "version": 2,
            "reader": {"name": "aac-usage-scan"},
            "truncated": cuts != Value::Null,
            "cuts": cuts,
            "kinds": {"omp": {"state": "ok", "fingerprints": {}}},
            "discovery": {"kinds": {}}
        }))
        .expect("parse the scan answer")
    }

    #[test]
    fn a_cut_search_says_which_limit_ended_it_on_the_source_row() {
        let answer =
            answer_with_cuts(json!({"omp": {"limit": "files", "of": 20000, "reached": 20001}}));
        let row = scan_source_state(&answer, "omp", "ubuntu", NOW, "cached", None);
        assert_eq!(
            row["detail"],
            "The search ended at its 20,000-file limit; it had 20,001 files to read."
        );

        let whole = answer_with_cuts(Value::Null);
        let row = scan_source_state(&whole, "omp", "ubuntu", NOW, "ok", None);
        assert!(
            row.get("detail").is_none(),
            "a whole read named a limit: {row}"
        );

        let unknown = answer_with_cuts(json!({"omp": {"limit": "phases", "of": 3, "reached": 3}}));
        let row = scan_source_state(&unknown, "omp", "ubuntu", NOW, "cached", None);
        assert!(
            row.get("detail").is_none(),
            "an unknown limit invented words: {row}"
        );
    }

    #[test]
    fn every_limit_the_agent_can_name_is_said_by_the_dashboard() {
        use aac_usage::collector::{Collector, ScanLimit};

        let mut walked = Vec::new();
        for limit in ScanLimit::ALL {
            let mut collector = Collector::new(0, 60.0, Map::new());
            match limit {
                ScanLimit::Time => collector.note_cut_out_of_time("omp"),
                ScanLimit::Bytes => collector.note_cut("omp", limit, 50_000_000, 50_000_000),
                ScanLimit::Entries => collector.note_cut("omp", limit, 100_000, 100_000),
                _ => collector.note_cut("omp", limit, 10_000, 10_000),
            }
            let cuts = serde_json::to_value(&collector.cuts).expect("the agent's own cuts");
            let row = scan_source_state(
                &answer_with_cuts(cuts.clone()),
                "omp",
                "ubuntu",
                NOW,
                "scanning",
                None,
            );
            let words = row["detail"].as_str().unwrap_or_default().to_owned();
            let wanted = match limit {
                ScanLimit::Entries => "100,000-entry limit; it had walked 100,000 entries.",
                ScanLimit::Folders => "10,000-folder limit; it had visited 10,000 folders.",
                ScanLimit::Files => "10,000-file limit; it had 10,000 files to read.",
                ScanLimit::Time => "1-minute time limit; it had used 0 seconds.",
                ScanLimit::Bytes => "50,000,000-byte limit; it had read 50,000,000 bytes.",
            };
            assert!(words.contains(wanted), "{limit:?}: {words}");
            walked.push(limit);
        }
        assert_eq!(walked, ScanLimit::ALL.to_vec());
    }

    #[test]
    fn a_source_without_a_whole_read_has_one_line_with_the_computer_the_source_and_the_reason() {
        let since = aac_store::contract::parse_iso("2026-12-31T22:51:00.000Z").expect("an instant");
        let late = activity::WholeReadNote {
            computer: "ubuntu".into(),
            source: "omp".into(),
            at: since + 23 * 3_600_000,
            since,
            state: "cached".into(),
            cause: Some("source_limit".into()),
            whole: false,
        };
        assert_eq!(
            whole_read_words(&late),
            "Analytics source omp on ubuntu has had no whole read for more than 6 hours while its computer answers; nothing has been whole since 2026-12-31T22:51:00.000Z; the source says cached (source_limit)."
        );
        let silent = activity::WholeReadNote {
            cause: None,
            ..late.clone()
        };
        assert_eq!(
            whole_read_words(&silent),
            "Analytics source omp on ubuntu has had no whole read for more than 6 hours while its computer answers; nothing has been whole since 2026-12-31T22:51:00.000Z; the source says cached."
        );
        let back = activity::WholeReadNote {
            state: "ok".into(),
            cause: None,
            at: since + 24 * 3_600_000,
            whole: true,
            ..late
        };
        assert_eq!(
            whole_read_words(&back),
            "Analytics source omp on ubuntu is read whole again; it had gone more than 6 hours without a whole read since 2026-12-31T22:51:00.000Z."
        );
    }

    fn source(tool: &str, host: &str, state: &str) -> Value {
        json!({"tool": tool, "host": host, "state": state, "lastScanAt": iso(NOW - 60_000),
            "counts": {"freshness": {"state": "current", "newestDataMs": NOW - 60_000,
                "newestActivityMs": NOW - 60_000, "activityComplete": true}}})
    }

    fn iso(at: i64) -> String {
        aac_num::ecma::to_iso_string(at).expect("iso")
    }

    struct Pass {
        states: Vec<Value>,
        computers: Vec<(usize, Vec<Value>)>,
        claude: Vec<(&'static str, Value)>,
        local: HashMap<String, Vec<Value>>,
        local_complete: HashSet<String>,
    }

    fn pass(bump: u64, dir: &Path) -> Pass {
        let entry = |tool: &str, host: &str, files| json!({"tool": tool, "host": host, "data": worker(tool, host, files, bump, dir)});
        let mut states = Vec::new();
        let mut computers = Vec::new();
        states.extend([
            source("claude", "ubuntu", "ok"),
            source("codex", "ubuntu", "ok"),
            source("codex", "ubuntu", "ok"),
            source("omp", "ubuntu", "ok"),
            json!({"tool": "muse", "host": "ubuntu", "state": "scan_failed",
                "detail": "scan-usage unavailable"}),
            source("jsonl", "ubuntu", "ok"),
        ]);
        computers.push((
            0,
            vec![entry("codex", "ubuntu", 12), entry("omp", "ubuntu", 5)],
        ));
        let start = states.len();
        states.extend([
            json!({"tool": "claude", "host": "nas1", "state": "unreadable",
                "cause": "agent_missing"}),
            source("codex", "nas1", "ok"),
        ]);
        computers.push((start, vec![entry("codex", "nas1", 7)]));
        let start = states.len();
        states.extend([
            source("claude", "mac", "ok"),
            source("cursor", "mac", "ok"),
            json!({"tool": "omp", "host": "mac", "state": "unreadable",
                "cause": "store_unavailable"}),
        ]);
        computers.push((start, vec![entry("cursor", "mac", 4)]));
        let claude = vec![
            ("ubuntu", worker("claude", "ubuntu", 20, bump, dir)),
            ("mac", worker("claude", "mac", 9, bump, dir)),
        ];
        let local = HashMap::from([(
            "jsonl".to_string(),
            vec![worker("jsonl", "ubuntu", 3, bump, dir)],
        )]);
        Pass {
            states,
            computers,
            claude,
            local,
            local_complete: HashSet::from(["jsonl".to_string()]),
        }
    }

    fn scanner_owned() -> HashSet<String> {
        aac_providers::scanner_kinds().map(str::to_owned).collect()
    }

    fn all_at_once(pass: Pass, ingestor: &Ingestor) -> (Vec<u8>, Vec<report::Remember>) {
        let mut remote: Vec<Value> = pass.computers.into_iter().flat_map(|(_, r)| r).collect();
        for (host, worker) in pass.claude {
            remote.push(json!({"tool": "claude", "host": host, "data": worker}));
        }
        let reports = report::build_activity_reports_owned(OwnedReportArgs {
            local: pass.local,
            remote,
            states: &pass.states,
            window_from_ms: NOW - 31 * DAY,
            now: NOW,
            local_complete: &pass.local_complete,
            scanner_owned: &scanner_owned(),
        });
        let (trimmed, remember) = ingestor.trim(&reports);
        let typed = report::contract_reports(&trimmed).expect("contract");
        (serde_json::to_vec(&typed).expect("typed"), remember)
    }

    fn shaped(pass: Pass, ingestor: &Ingestor) -> (Vec<u8>, Vec<report::Remember>) {
        let owned = scanner_owned();
        let none = HashSet::new();
        let frame = ReportFrame {
            window_from_ms: NOW - 31 * DAY,
            now: NOW,
            local_complete: &none,
            scanner_owned: &owned,
        };
        let mut shaped = Shaped::default();
        for (start, remote) in pass.computers {
            let group = Shaped::computer_sources(&pass.states, start, &owned);
            let built = Shaped::build(&frame, &pass.states, group, HashMap::new(), remote);
            shaped.keep(ingestor, built);
        }
        for (host, worker) in pass.claude {
            let group = shaped.claude_sources(&pass.states, host);
            let remote = vec![json!({"tool": "claude", "host": host, "data": worker})];
            let built = Shaped::build(&frame, &pass.states, group, HashMap::new(), remote);
            shaped.keep(ingestor, built);
        }
        let frame = ReportFrame {
            local_complete: &pass.local_complete,
            ..frame
        };
        let rest = shaped.rest_sources(&pass.states);
        let built = Shaped::build(&frame, &pass.states, rest, pass.local, Vec::new());
        shaped.keep(ingestor, built);
        let (typed, remember) = shaped.finish().expect("contract");
        (serde_json::to_vec(&typed).expect("typed"), remember)
    }

    #[test]
    fn reports_shaped_per_computer_match_one_call_over_the_pass() {
        let dir = tempfile::tempdir().expect("dir");
        let (mut before, mut after) = (Ingestor::new(), Ingestor::new());
        for bump in [0, 0, 7] {
            let (old, old_remember) = all_at_once(pass(bump, dir.path()), &before);
            let (new, new_remember) = shaped(pass(bump, dir.path()), &after);
            assert!(old.len() > 2, "the pass sends reports");
            assert_eq!(
                String::from_utf8(new).expect("utf-8"),
                String::from_utf8(old).expect("utf-8"),
                "pass with bump {bump}"
            );
            assert_eq!(new_remember.len(), old_remember.len());
            before.accept(old_remember, &activity::IngestResult::default());
            after.accept(new_remember, &activity::IngestResult::default());
        }
    }

    fn claude_part(
        host: &'static str,
        state_index: usize,
        files: usize,
    ) -> claude_mirrors::Part<'static> {
        let mut rows = Vec::new();
        let mut srows = Vec::new();
        let mut prints = Map::new();
        for file in 0..files {
            let key = format!("claude:/fixture/{host}/{file}.jsonl");
            let at = NOW - (file as i64 % 3) * DAY - HOUR_MS;
            let iso = iso(at);
            rows.push(json!({"k": "claude", "f": key, "m": "claude-opus-4-5",
                "h": format!("{} {}:00", &iso[..10], &iso[11..13]),
                "i": 100 + file as u64, "o": 20, "cr": 500, "cw": 30, "n": 2}));
            srows.push(json!({"k": "claude", "f": key, "s": session_id(file),
                "m": "claude-opus-4-5", "a": at - HOUR_MS, "z": at,
                "i": 100 + file as u64, "o": 20, "cr": 500, "cw": 30, "n": 2}));
            prints.insert(
                key,
                json!({"claudeName": format!("name-{}", file % 5),
                    "claudeMirror": file % 3 == 0}),
            );
        }
        let typed = |rows: &[Value]| -> Vec<aac_store::scan_row::ScanRow> {
            rows.iter()
                .map(|row| serde_json::from_value(row.clone()).expect("scanner row"))
                .collect()
        };
        claude_mirrors::Part {
            host,
            state_index,
            rows: typed(&rows),
            sessions: typed(&srows),
            identities: scan_print::Identities::from_value(&Value::Object(prints)),
        }
    }

    fn claude_states() -> Vec<Value> {
        vec![
            source("claude", "ubuntu", "ok"),
            source("codex", "ubuntu", "ok"),
            source("claude", "mac", "ok"),
            json!({"tool": "claude", "host": "nas1", "state": "unreadable",
                "cause": "agent_missing"}),
            source("claude", "odroid", "ok"),
        ]
    }

    fn claude_parts() -> Vec<claude_mirrors::Part<'static>> {
        vec![
            claude_part("ubuntu", 0, 30),
            claude_part("mac", 2, 12),
            claude_part("odroid", 4, 3),
        ]
    }

    #[test]
    fn claude_parts_set_aside_and_shaped_one_at_a_time_match_one_call() {
        let dir = tempfile::tempdir().expect("dir");
        let pricing = ResolverPricing::new(dir.path());
        let owned = scanner_owned();
        let none = HashSet::new();
        let open = |name: &str| {
            aac_store::ops::open_engine(&dir.path().join(name).to_string_lossy(), None, None)
                .expect("store")
        };
        let (old_store, new_store) = (open("old"), open("new"));
        let (old_ingestor, new_ingestor) = (Ingestor::new(), Ingestor::new());
        for round in 0..2 {
            let mut states = claude_states();
            let mut parts = claude_parts();
            claude_contributions::prepare_live(&old_store, &mut parts, &mut states, NOW, &pricing)
                .expect("owners");
            let remote: Vec<Value> = parts
                .iter()
                .map(|part| {
                    json!({"tool": "claude", "host": part.host,
                        "data": part.worker(NOW, &pricing)})
                })
                .collect();
            let reports = report::build_activity_reports_owned(OwnedReportArgs {
                local: HashMap::new(),
                remote,
                states: &states,
                window_from_ms: NOW - 31 * DAY,
                now: NOW,
                local_complete: &none,
                scanner_owned: &owned,
            });
            let (trimmed, _) = old_ingestor.trim(&reports);
            let old = serde_json::to_vec(&report::contract_reports(&trimmed).expect("typed"))
                .expect("bytes");
            let old_states = states;
            let mut states = claude_states();
            let parked: Vec<_> = claude_parts()
                .into_iter()
                .map(|part| ClaudePart::Parked(part.park()))
                .collect();
            let frame = ReportFrame {
                window_from_ms: NOW - 31 * DAY,
                now: NOW,
                local_complete: &none,
                scanner_owned: &owned,
            };
            let mut shaped = Shaped::default();
            shape_claude(
                &new_store,
                parked,
                &mut states,
                &pricing,
                &frame,
                &mut shaped,
                &new_ingestor,
            );
            let rest = shaped.rest_sources(&states);
            let built = Shaped::build(&frame, &states, rest, HashMap::new(), Vec::new());
            shaped.keep(&new_ingestor, built);
            let (typed, _) = shaped.finish().expect("typed");
            let new = serde_json::to_vec(&typed).expect("bytes");
            assert_eq!(states, old_states, "round {round}: states");
            assert_eq!(
                String::from_utf8(new).expect("utf-8"),
                String::from_utf8(old).expect("utf-8"),
                "round {round}: reports"
            );
            for key in [
                claude_mirrors::LIVE,
                claude_mirrors::HISTORY,
                claude_mirrors::HISTORY_MIRRORS,
            ] {
                assert_eq!(
                    aac_store::analytics_cache::get(&new_store, key).expect("new"),
                    aac_store::analytics_cache::get(&old_store, key).expect("old"),
                    "round {round}: {key}"
                );
            }
        }
    }

    #[test]
    fn a_refused_report_stops_the_whole_pass_ingest() {
        let owned = scanner_owned();
        let none = HashSet::new();
        let frame = ReportFrame {
            window_from_ms: NOW - 31 * DAY,
            now: NOW,
            local_complete: &none,
            scanner_owned: &owned,
        };
        let mut shaped = Shaped::default();
        let ingestor = Ingestor::new();
        let states = vec![source("codex", "ubuntu", "ok")];
        let built = Shaped::build(&frame, &states, vec![0], HashMap::new(), Vec::new());
        shaped.keep(&ingestor, built);
        shaped.keep(&ingestor, vec![(1, json!({"schema": 1}))]);
        assert!(shaped.is_built(1));
        assert!(shaped.finish().is_none());
    }

    #[test]
    fn outbox_backpressure_never_drops_unacked_messages_or_advances_cursors() {
        let dir = tempfile::tempdir().expect("temp dir");
        let engine =
            aac_store::ops::open_engine(dir.path().to_str().expect("store path"), None, None)
                .expect("open engine");
        let hour_ms = 3_600_000i64;
        let now = (1_795_000_000_000i64 / hour_ms) * hour_ms;
        let cutoff = now - 31 * DAY;
        let pricing = ResolverPricing::new(dir.path());
        let kinds = vec!["codex".to_owned()];
        let h_label = |ms: i64| {
            let s = aac_num::ecma::to_iso_string(ms).expect("iso");
            s[..13].replace('T', " ") + ":00"
        };

        let build_pass_answer = |pass_idx: usize, read_failures: Option<usize>| {
            let file = format!("file-{pass_idx:02}");
            let hour = now - (pass_idx as i64 + 1) * hour_ms;
            let mut msgs = Vec::with_capacity(20_000);
            for i in 0..20_000usize {
                let key = format!("{pass_idx:04x}{i:012x}");
                msgs.push(json!({
                    "k": "codex",
                    "f": file,
                    "key": key,
                    "at": hour + (i as i64) * 100,
                    "m": "gpt-6",
                    "i": 1,
                    "o": 1
                }));
            }
            let mut kind_obj = json!({
                "state": "ok",
                "fingerprints": {
                    file.clone(): {
                        "size": 1_000_000,
                        "mtimeMs": now,
                        "head": format!("head-raw-{pass_idx:02}"),
                        "tail": format!("tail-raw-{pass_idx:02}"),
                        "msgThrough": 1_000_000,
                        "msgHead": format!("head-{pass_idx:02}")
                    }
                }
            });
            if let Some(rf) = read_failures {
                kind_obj["readFailures"] = json!(rf);
            }
            json!({
                "version": 2,
                "reader": {"name": "aac-usage-scan"},
                "kinds": {"codex": kind_obj},
                "rows": [{
                    "k": "codex",
                    "f": file,
                    "m": "gpt-6",
                    "h": h_label(hour),
                    "i": 20_000,
                    "o": 20_000,
                    "cr": 0,
                    "cw": 0,
                    "c": 0.0,
                    "n": 20_000
                }],
                "srows": [],
                "messages": msgs
            })
        };

        let apply_one = |pass_idx: usize, read_failures: Option<usize>| {
            let answer = build_pass_answer(pass_idx, read_failures);
            let mut cp = scan_state::Checkpoint::load(&engine, "ubuntu").expect("load cp");
            let mut states = Vec::new();
            let (_, saved) = apply_calls(
                &mut cp,
                &engine,
                "ubuntu",
                (now, cutoff),
                vec![(
                    kinds.clone(),
                    Call::Answered {
                        packed: HashSet::new(),
                        ledger: HashSet::new(),
                        answer: Ok(scan_answer::Held::plain(
                            serde_json::to_vec(&answer).expect("encode answer"),
                        )),
                    },
                )],
                &|_| (false, false),
                &pricing,
                &mut states,
            )
            .expect("apply_calls");
            saved.expect("saved option").expect("saved ok");
        };

        let ingest_hours = |pass_indices: &[usize], complete: bool| {
            let cells: Vec<Value> = pass_indices
                .iter()
                .map(|&pass_idx| {
                    let hour = now - (pass_idx as i64 + 1) * hour_ms;
                    json!({
                        "hour": aac_store::usage::iso(hour),
                        "modelRaw": "gpt-6",
                        "inputTokens": 20_000,
                        "outputTokens": 20_000,
                        "cacheCreationTokens": 0,
                        "cacheReadTokens": 0,
                        "costUsd": 0.0
                    })
                })
                .collect();
            let mut report_val = json!({
                "schema": aac_store::contract::REPORT_SCHEMA,
                "computer": "ubuntu",
                "tool": "codex",
                "readAt": aac_store::usage::iso(now),
                "state": if complete { "ok" } else { "partial" },
                "complete": complete,
                "cells": cells
            });
            if complete {
                report_val["coverFrom"] = json!(aac_store::usage::iso(cutoff));
            }
            let report: aac_store::contract::Report =
                serde_json::from_value(report_val).expect("parse report");
            assert!(
                ingest_live_reports(&engine, vec![report])
                    .expect("ingest_live_reports")
                    .refused
                    .is_empty()
            );
        };

        for pass_idx in 1..=10usize {
            apply_one(pass_idx, Some(1));
        }
        let pending_after_10 =
            scan_state::pending_messages(&engine, "ubuntu", "codex").expect("pending 10");
        assert_eq!(pending_after_10.len(), aac_store::contract::MAX_MESSAGES);

        {
            let mut cp = scan_state::Checkpoint::load(&engine, "ubuntu").expect("load cp for reqs");
            let both = vec!["codex".to_owned(), "claude".to_owned()];
            let req_args = scan_request(&both, cutoff, json!({}), false, None, true);
            let reqs = cp
                .requests(&engine, "ubuntu", req_args, &both, &HashMap::new(), now)
                .expect("build requests");
            let mut saw_codex = false;
            let mut saw_claude = false;
            for batch in &reqs.batches {
                let built = cp
                    .args(&engine, "ubuntu", &reqs, batch)
                    .expect("args")
                    .expect("fits");
                let parsed: Value = serde_json::from_str(built.text.get()).expect("parse req");
                if batch.iter().any(|k| k == "codex") {
                    saw_codex = true;
                    assert!(
                        parsed.get("messages").is_none(),
                        "back-pressured codex request must omit messages: {parsed}"
                    );
                }
                if batch.iter().any(|k| k == "claude") {
                    saw_claude = true;
                    assert_eq!(
                        parsed.get("messages"),
                        Some(&json!(true)),
                        "unpaused claude request must still ask for messages: {parsed}"
                    );
                }
            }
            assert!(saw_codex && saw_claude);
        }

        apply_one(11, Some(1));
        let pending_after_11 =
            scan_state::pending_messages(&engine, "ubuntu", "codex").expect("pending 11");
        assert_eq!(
            pending_after_11.len(),
            200_000,
            "outbox must stay at cap without dropping unacked messages"
        );
        assert!(
            pending_after_11.iter().any(|m| m.key == "0001000000000000"),
            "oldest unacked message from pass 1 must NEVER be dropped"
        );
        assert!(
            !pending_after_11.iter().any(|m| m.key == "000b000000000000"),
            "pass 11 messages must not be staged while outbox is full"
        );
        let cache_11 = scan_state::Cache::load(&engine, "ubuntu").expect("load cache 11");
        let f11_print = cache_11.fingerprints["codex"]
            .get("file-11")
            .expect("file-11 saved for hours")
            .to_value();
        assert!(
            f11_print["msgThrough"] == json!(0) && f11_print.get("msgHead").is_none(),
            "brand-new file-11 must keep a headless msgThrough=0 cursor while back-pressured: {f11_print}"
        );
        assert!(
            cache_11.rows.iter().any(|r| &*r.file == "file-11"),
            "hours for file-11 must still be saved while messages are back-pressured"
        );
        for pass_idx in 1..=10usize {
            let file = format!("file-{pass_idx:02}");
            let p = cache_11.fingerprints["codex"][file.as_str()].to_value();
            assert_eq!(p["msgThrough"], json!(1_000_000), "{file}: {p}");
            assert_eq!(
                p["msgHead"],
                json!(format!("head-{pass_idx:02}")),
                "{file}: {p}"
            );
        }

        ingest_hours(&[1, 11], false);
        assert_eq!(
            activity::dump_cells(&engine).expect("cells").len(),
            2,
            "hours 1 and 11 must publish while messages are back-pressured"
        );
        let pending_180k =
            scan_state::pending_messages(&engine, "ubuntu", "codex").expect("pending 180k");
        assert_eq!(pending_180k.len(), 180_000);

        apply_one(11, Some(1));
        assert_eq!(
            scan_state::pending_messages(&engine, "ubuntu", "codex")
                .expect("still paused")
                .len(),
            180_000,
            "must stay paused until outbox drains below low-water mark"
        );
        let cache_11b = scan_state::Cache::load(&engine, "ubuntu").expect("load cache 11b");
        let f11b_print = cache_11b.fingerprints["codex"]["file-11"].to_value();
        assert!(
            f11b_print["msgThrough"] == json!(0) && f11b_print.get("msgHead").is_none(),
            "file-11 cursor must stay headless at 0 while above low-water: {f11b_print}"
        );

        ingest_hours(&[2, 3, 4, 5, 6], false);
        assert_eq!(
            scan_state::pending_messages(&engine, "ubuntu", "codex")
                .expect("pending 80k")
                .len(),
            80_000
        );

        {
            let mut cp = scan_state::Checkpoint::load(&engine, "ubuntu").expect("load cp resumed");
            let req_args = scan_request(&kinds, cutoff, json!({}), false, None, true);
            let reqs = cp
                .requests(&engine, "ubuntu", req_args, &kinds, &HashMap::new(), now)
                .expect("reqs resumed");
            let built = cp
                .args(&engine, "ubuntu", &reqs, &reqs.batches[0])
                .expect("args resumed")
                .expect("fits");
            let parsed: Value = serde_json::from_str(built.text.get()).expect("parse resumed");
            assert_eq!(
                parsed.get("messages"),
                Some(&json!(true)),
                "resumed request below low-water must ask for messages again: {parsed}"
            );
        }

        apply_one(11, None);
        assert_eq!(
            scan_state::pending_messages(&engine, "ubuntu", "codex")
                .expect("pending 100k")
                .len(),
            100_000,
            "pass 11's 20,000 messages must now stage cleanly"
        );
        let cache_resumed = scan_state::Cache::load(&engine, "ubuntu").expect("load resumed");
        let f11_sealed = cache_resumed.fingerprints["codex"]["file-11"].to_value();
        assert_eq!(f11_sealed["msgThrough"], json!(1_000_000));
        assert_eq!(f11_sealed["msgHead"], json!("head-11"));

        ingest_hours(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11], true);
        assert!(
            scan_state::pending_messages(&engine, "ubuntu", "codex")
                .expect("drained")
                .is_empty(),
            "outbox must drain completely once all hours publish"
        );
        let stored = activity::dump_messages(&engine).expect("dump all messages");
        assert_eq!(
            stored.len(),
            220_000,
            "all 11 passes (220,000 messages) must be stored with 0 loss"
        );
    }

    #[test]
    fn a_cursor_answer_saying_the_listing_was_whole_and_empty_is_no_usage() {
        let state_of = |files: u64, fields: Value| {
            let mut tool = json!({
                "installed": true, "signals": ["binary"],
                "cause": "no_local_usage_records", "counts": {"filesFound": files}
            });
            if let Some(extra) = fields.as_object() {
                for (key, value) in extra {
                    tool[key] = value.clone();
                }
            }
            let answer = json!({
                "version": 2,
                "kinds": {"cursor": {"state": "not_installed"}},
                "discovery": {"tools": {"cursor": tool}}
            });
            source_state(&Answer::from_value(&answer), "cursor", false, 1_000)
        };
        assert_eq!(
            state_of(0, json!({"listingWhole": true})),
            ("no_usage", None),
            "nobody used it, so nothing is missing"
        );
        assert_eq!(
            state_of(0, json!({})),
            ("no_reader", Some("no_local_usage_records")),
            "an older agent does not say whether the listing was whole"
        );
        assert_eq!(
            state_of(1, json!({"listingWhole": true})),
            ("no_reader", Some("no_local_usage_records")),
            "a chat file of unknown age stays a gap"
        );
        let aged = |newest: i64| json!({"listingWhole": true, "counts": {"filesFound": 3, "newestMtime": newest}});
        assert_eq!(
            state_of(3, aged(999)),
            ("no_usage", None),
            "every chat is older than the scanned period"
        );
        assert_eq!(
            state_of(3, aged(1_000)),
            ("no_reader", Some("no_local_usage_records")),
            "a chat from the scanned period stays a gap"
        );
        assert_eq!(
            state_of(0, json!({"listingWhole": true, "partial": true})),
            ("no_reader", Some("no_local_usage_records")),
            "a listing cut short stays a gap"
        );
        assert_eq!(
            state_of(0, json!({"installed": false, "listingWhole": true})),
            ("not_installed", None)
        );
    }

    fn cursor_toolgaps(
        engine: &aac_store::engine::Engine,
        source: Value,
        at: i64,
        from: i64,
    ) -> Vec<Value> {
        let reports = report::build_activity_reports(&report::ReportArgs {
            local: &HashMap::new(),
            remote: &[],
            states: &[source],
            window_from_ms: at - 31 * DAY,
            now: at,
            local_complete: &HashSet::new(),
            scanner_owned: &HashSet::new(),
        });
        let typed = report::contract_reports(&reports).expect("typed reports");
        let result = ingest_live_reports_at(engine, typed, at as u64, &UsageFindings::default())
            .expect("reports reach the store");
        assert!(result.refused.is_empty());
        let body = aac_store::ops::call(
            engine,
            "activitySources",
            &json!({ "fromMs": from, "toMs": at }).to_string(),
        )
        .expect("activitySources");
        body["computers"][0]["toolGaps"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|tool| tool["gaps"].as_array().cloned().unwrap_or_default())
            .collect()
    }

    #[test]
    fn only_a_cursor_chat_from_the_scanned_period_keeps_a_gap() {
        let hour = 3_600_000;
        let now = (aac_store::engine::now_ms() as i64).div_euclid(hour) * hour - 60_000;
        let from = now - 14 * DAY;
        let home = tempfile::tempdir().expect("fixture home");
        let chat = home
            .path()
            .join(".cursor/projects/p/agent-transcripts/one.jsonl");
        std::fs::create_dir_all(chat.parent().expect("folder")).expect("chat folder");
        std::fs::write(&chat, "{\"role\":\"user\"}\n").expect("chat");
        let env = aac_usage::discover::Env::from([
            (
                "HOME".to_string(),
                home.path().to_string_lossy().into_owned(),
            ),
            ("PATH".to_string(), String::new()),
        ]);
        let dir = tempfile::tempdir().expect("store");
        let engine = aac_store::ops::open_engine(dir.path().to_str().expect("path"), None, None)
            .expect("engine");
        let scanned = |chat_at: i64, at: i64| {
            std::fs::File::options()
                .write(true)
                .open(&chat)
                .expect("chat opens")
                .set_modified(
                    std::time::UNIX_EPOCH + std::time::Duration::from_millis(chat_at as u64),
                )
                .expect("chat time");
            let request = scan_request(
                &["cursor".to_owned()],
                at - 31 * DAY,
                json!({}),
                false,
                None,
                false,
            );
            let answer = aac_usage::protocol::scan(
                &aac_usage::protocol::parse_request(request.to_string().as_bytes())
                    .expect("native scanner request"),
                home.path(),
                &env,
            );
            assert_eq!(answer["kinds"]["cursor"]["state"], "not_installed");
            scanned_kind(
                &mut Answer::from_value(&answer),
                "cursor",
                "odroid",
                (at, at - 31 * DAY),
                (false, false, false),
                &mut scan_state::Cache::default(),
            )
        };

        let before = scanned(now - 40 * DAY, now - 7 * DAY);
        assert_eq!(before["state"], "no_usage");
        assert!(cursor_toolgaps(&engine, before, now - 7 * DAY, from).is_empty());

        let used = scanned(now - 4 * DAY, now - 2 * DAY);
        assert_eq!(
            (&used["state"], &used["cause"]),
            (&json!("no_reader"), &json!("no_local_usage_records"))
        );
        assert_eq!(cursor_toolgaps(&engine, used, now - 2 * DAY, from).len(), 1);

        let unused = scanned(now - 32 * DAY, now);
        assert_eq!(unused["state"], "no_usage");
        assert_eq!(
            cursor_toolgaps(&engine, unused, now, from),
            Vec::<Value>::new()
        );
    }

    fn late_notes(engine: &aac_store::engine::Engine, states: &[Value], now: i64) -> Vec<String> {
        let reports = report::build_activity_reports(&report::ReportArgs {
            local: &HashMap::new(),
            remote: &[],
            states,
            window_from_ms: now - DAY,
            now,
            local_complete: &HashSet::new(),
            scanner_owned: &HashSet::new(),
        });
        let typed = report::contract_reports(&reports).expect("typed reports");
        let late = ingest_live_reports(engine, typed).expect("ingest").late;
        late.iter().map(whole_read_words).collect()
    }

    fn whole_read(engine: &aac_store::engine::Engine, at: i64) {
        let report = json!({
            "schema": report::USAGE_REPORT_SCHEMA, "computer": "mac", "tool": "omp", "state": "ok",
            "readAt": aac_store::usage::iso(at), "complete": true,
            "coverFrom": aac_store::usage::iso(at - DAY), "sessions": [],
            "cells": [{"hour": aac_store::usage::iso(at - HOUR_MS), "route": "openai",
                "modelRaw": "gpt-6.1-sol", "inputTokens": 1, "outputTokens": 1,
                "cacheCreationTokens": 0, "cacheReadTokens": 0, "costUsd": 0.01, "events": 1}],
            "computerAnswered": true,
        });
        let typed = report::contract_reports(&[report]).expect("typed reports");
        assert!(
            ingest_live_reports(engine, typed)
                .expect("ingest")
                .late
                .is_empty(),
            "a whole read says nothing"
        );
    }

    fn cut_answer() -> Answer {
        answer_with_cuts(json!({"omp": {"limit": "folders", "of": 10_000, "reached": 10_000}}))
    }

    fn cut_state(at: i64) -> Value {
        scan_source_state(&cut_answer(), "omp", "mac", at, "scanning", None)
    }

    #[test]
    fn a_source_whose_computer_does_not_answer_writes_no_line_and_its_cut_is_timed_from_there() {
        let dir = tempfile::tempdir().expect("temp dir");
        let engine = aac_store::ops::open_engine(dir.path().to_str().expect("path"), None, None)
            .expect("open engine");
        whole_read(&engine, NOW);
        let off = NOW + 7 * HOUR_MS;
        let quiet = failed_scan_states("mac", &["omp".to_owned()], false, false);
        assert!(
            late_notes(&engine, &quiet, off).is_empty(),
            "the line said its computer answers"
        );
        let first_cut = off;
        let back = late_notes(&engine, &[cut_state(first_cut)], first_cut);
        assert!(
            back.is_empty(),
            "the first answered cut only starts the clock: {back:?}"
        );
        let said = late_notes(
            &engine,
            &[cut_state(first_cut + 6 * HOUR_MS)],
            first_cut + 6 * HOUR_MS,
        );
        assert_eq!(said.len(), 1, "{said:?}");
    }

    #[test]
    fn a_computer_that_answers_with_a_cut_for_seven_hours_writes_one_line() {
        let dir = tempfile::tempdir().expect("temp dir");
        let engine = aac_store::ops::open_engine(dir.path().to_str().expect("path"), None, None)
            .expect("open engine");
        whole_read(&engine, NOW);
        let mut said = Vec::new();
        for hour in 1..=7 {
            let at = NOW + hour * HOUR_MS;
            said.extend(late_notes(&engine, &[cut_state(at)], at));
        }
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(
            said[0].contains("since 2026-11-20T22:00:00.000Z"),
            "{said:?}"
        );
    }

    fn answer_through_the_transport(
        engine: &aac_store::engine::Engine,
        dir: &Path,
        now: i64,
        cause: aac_core::Cause,
    ) -> Vec<Value> {
        let mut states = Vec::new();
        let mut checkpoint =
            scan_state::Checkpoint::load(engine, "mac").unwrap_or_else(|e| panic!("{}", e.code));
        let call = Call::Answered {
            packed: HashSet::new(),
            ledger: HashSet::new(),
            answer: Err(cause),
        };
        apply_calls(
            &mut checkpoint,
            engine,
            "mac",
            (now, now - 31 * DAY),
            vec![(vec!["omp".to_owned()], call)],
            &|_| (false, false),
            &ResolverPricing::new(dir),
            &mut states,
        )
        .unwrap_or_else(|e| panic!("{}", e.code));
        states
    }

    #[test]
    fn each_transport_failure_writes_no_line_and_does_not_hide_the_gap_that_follows() {
        for cause in [
            aac_core::Cause::SshUnreachable,
            aac_core::Cause::Timeout,
            aac_core::Cause::HostKeyMismatch,
            aac_core::Cause::AgentMismatch,
            aac_core::Cause::OutputTooLarge,
        ] {
            let dir = tempfile::tempdir().expect("temp dir");
            let engine =
                aac_store::ops::open_engine(dir.path().to_str().expect("path"), None, None)
                    .expect("open engine");
            whole_read(&engine, NOW);
            let off = NOW + 7 * HOUR_MS;
            let states = answer_through_the_transport(&engine, dir.path(), off, cause);
            let said = late_notes(&engine, &states, off);
            assert!(
                said.is_empty(),
                "{cause:?} said its computer answers: {said:?}"
            );
            let back_at = off + HOUR_MS;
            let waiting = late_notes(&engine, &[cut_state(back_at)], back_at);
            assert!(
                waiting.is_empty(),
                "{cause:?} hid the cut that followed: {waiting:?}"
            );
            let later_at = back_at + 6 * HOUR_MS;
            let late = late_notes(&engine, &[cut_state(later_at)], later_at);
            assert_eq!(late.len(), 1, "{cause:?}: {late:?}");
        }
    }
}
