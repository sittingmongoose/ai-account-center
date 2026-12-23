use super::scan_answer::Answer;
use super::scan_state::ScanArgs;
use super::{ResolverPricing, claude_mirrors, experiment_roots, fixed_scanner, scan_state};
use crate::agent_transport::Agents;
use aac_store::scan_row::ScanRow;
use aac_store::{
    activity, analytics_cache, collect, contract, engine::Engine, error::Result, report,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

const LOOKBACK: i64 = contract::EARLIEST_MS as i64;
const INTERVAL_MS: i64 = 120_000;
const TRANSPORT_MS: u64 = 60_000;
pub(super) const MAX_ATTEMPTS: u8 = 60;

#[derive(Default)]
pub(super) struct Job {
    next_due: i64,
    next_source: usize,
    attempts: HashMap<(String, String), Attempts>,
}

#[derive(Default)]
struct Attempts {
    scans: u8,
    partial_published: bool,
    parked_at: Option<Live>,
}

impl Attempts {
    fn due(&mut self, live: Live) -> bool {
        match self.parked_at {
            Some(parked) if !live.moved_since(parked) => false,
            _ => {
                self.parked_at = None;
                true
            }
        }
    }

    fn settle(
        &mut self,
        partial_by_content: bool,
        sent: Option<[u8; 32]>,
        saved: Option<[u8; 32]>,
        live: Live,
    ) {
        if partial_by_content && saved.is_some() && saved == sent {
            self.parked_at = Some(live);
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Live {
    newest_activity_ms: Option<u64>,
    revision: u64,
}

impl Live {
    fn moved_since(self, parked: Live) -> bool {
        self.newest_activity_ms > parked.newest_activity_ms || self.revision != parked.revision
    }
}

pub(super) type LiveRevisions = HashMap<(String, String), u64>;

pub(super) type LiveSources = HashMap<(String, String), Live>;

pub(super) fn note_live_revisions(revisions: &mut LiveRevisions, host: &str, revised: &[String]) {
    for tool in revised {
        let revision = revisions
            .entry((host.to_owned(), tool.clone()))
            .or_default();
        *revision = revision.wrapping_add(1);
    }
}

pub(super) fn live_sources(states: &[Value], revisions: &LiveRevisions) -> LiveSources {
    let mut live: LiveSources = revisions
        .iter()
        .map(|(key, revision)| {
            (
                key.clone(),
                Live {
                    newest_activity_ms: None,
                    revision: *revision,
                },
            )
        })
        .collect();
    for source in states {
        let (Some(host), Some(tool), Some(activity)) = (
            source["host"].as_str(),
            source["tool"].as_str(),
            source["counts"]["freshness"]["newestActivityMs"].as_u64(),
        ) else {
            continue;
        };
        live.entry((host.to_owned(), tool.to_owned()))
            .or_default()
            .newest_activity_ms = Some(activity);
    }
    live
}

fn partial_by_content(answer: &Answer, tool: &str) -> bool {
    let read = answer.read(tool);
    let counted = |key: &str| read[key].as_u64().is_some_and(|count| count > 0);
    answer.truncated != true
        && !answer.messages_cut
        && counted("unreadableRecords")
        && ![
            "readFailures",
            "unreadableFolders",
            "compressedUnread",
            "unfinishedCount",
        ]
        .iter()
        .any(|key| counted(key))
        && ["unreadable", "walUnread", "messageRecoveryDeferred"]
            .iter()
            .all(|key| read[*key] != true)
        && !matches!(
            read["state"].as_str(),
            Some("pending" | "error" | "unreadable")
        )
}

#[derive(Clone, Copy)]
struct Source<'a> {
    computer: &'a str,
    tool: &'a str,
    epoch: u64,
}

pub(super) fn unreadable_records_of(answer: &Answer, tool: &str) -> Option<u64> {
    answer.read(tool)["unreadableRecords"]
        .as_u64()
        .filter(|count| (1..=contract::MAX_FILE_COUNT).contains(count))
}

pub(super) fn rescan_legacy_source(
    store: &Engine,
    host: &str,
    tool: &str,
    epoch: u64,
) -> Result<()> {
    let source = Source {
        computer: host,
        tool,
        epoch,
    };
    analytics_cache::remove(store, &source.checkpoint())?;
    store.set_meta(&source.ready_marker(), "")?;
    store.set_meta(&source.marker(), "")
}

impl<'a> Source<'a> {
    fn marker(&self) -> String {
        format!("analytics_history_v1:{}:{}", self.computer, self.tool)
    }

    fn checkpoint(&self) -> String {
        format!("history/{}/{}/{}", self.epoch, self.computer, self.tool)
    }

    fn done(&self, store: &Engine) -> Result<bool> {
        Ok(store.get_meta(&self.marker())?.as_deref() == Some(&self.epoch.to_string()))
    }

    fn load(&self, store: &Engine) -> Result<scan_state::Cache> {
        Ok(self.load_sent(store)?.0)
    }

    fn load_sent(&self, store: &Engine) -> Result<(scan_state::Cache, Option<[u8; 32]>)> {
        match analytics_cache::get(store, &self.checkpoint())? {
            Some(bytes) => {
                let cache = scan_state::Cache::decode(&bytes)?;
                let digest = cache.content_digest()?;
                Ok((cache, Some(digest)))
            }
            None => Ok((scan_state::Cache::default(), None)),
        }
    }

    fn request(
        &self,
        store: &Engine,
        cache: &scan_state::Cache,
        args: Value,
        now: i64,
    ) -> Option<ScanArgs> {
        let settled = super::settle_lines(store, self.computer, &[self.tool.to_owned()], now);
        let ledger_owner = format!("{}:history", store.instance_id);
        cache.request(args, self.tool, &ledger_owner, &settled, now)
    }

    fn ready_marker(&self) -> String {
        format!("{}:scanned", self.marker())
    }

    fn ready(&self, store: &Engine) -> Result<bool> {
        Ok(store.get_meta(&self.ready_marker())?.as_deref() == Some(&self.epoch.to_string()))
    }

    fn key(&self) -> (String, String) {
        (self.computer.to_owned(), self.tool.to_owned())
    }

    fn accept(
        &self,
        store: &Engine,
        mut cache: scan_state::Cache,
        response: &mut Answer,
        complete: bool,
        now: i64,
        pricing: &dyn collect::Pricing,
    ) -> Result<(bool, Option<[u8; 32]>)> {
        cache.expand_unlisted(self.tool, response);
        let complete = cache.apply(self.tool, response, complete, LOOKBACK);
        let unreadable_records = unreadable_records_of(response, self.tool);
        let readable = super::has_readable_records(response, &cache, self.tool);
        let (_, cause) = super::scan_state(response, self.tool, readable);
        if self.tool == "claude" {
            let saved = cache.content_digest()?;
            analytics_cache::put(store, &self.checkpoint(), &cache.encode()?)?;
            let mut part = self.claude_part(cache, 0);
            super::claude_contributions::reconcile(
                store,
                std::slice::from_ref(&part),
                now,
                pricing,
            )?;
            claude_mirrors::keep_historical_originals(store, &mut part)?;
            if !part.rows.is_empty() || !part.sessions.is_empty() {
                self.publish(
                    store,
                    &part.rows,
                    &part.sessions,
                    false,
                    None,
                    None,
                    now,
                    pricing,
                )?;
            }
            if complete {
                store.set_meta(&self.ready_marker(), &self.epoch.to_string())?;
            }
            return Ok((complete, Some(saved)));
        }
        let checkpoint = (!complete)
            .then(|| Ok::<_, aac_store::error::Error>((cache.content_digest()?, cache.encode()?)))
            .transpose()?;
        drop(std::mem::take(&mut cache.fingerprints));
        self.publish(
            store,
            &cache.rows,
            &cache.srows,
            complete,
            unreadable_records,
            cause,
            now,
            pricing,
        )?;
        let Some((saved, bytes)) = checkpoint else {
            return Ok((complete, None));
        };
        analytics_cache::put(store, &self.checkpoint(), &bytes)?;
        Ok((complete, Some(saved)))
    }

    fn claude_part(
        &self,
        cache: scan_state::Cache,
        state_index: usize,
    ) -> claude_mirrors::Part<'a> {
        claude_mirrors::Part {
            host: self.computer,
            state_index,
            identities: cache
                .fingerprints
                .get("claude")
                .map(claude_mirrors::Identities::of)
                .unwrap_or_default(),
            rows: cache.rows,
            sessions: cache.srows,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn publish(
        &self,
        store: &Engine,
        rows: &[ScanRow],
        sessions: &[ScanRow],
        complete: bool,
        unreadable_records: Option<u64>,
        cause: Option<&str>,
        now: i64,
        pricing: &dyn collect::Pricing,
    ) -> Result<()> {
        let rows = collect::scanner_rows_for_report(
            &rows.iter().collect::<Vec<_>>(),
            &sessions.iter().collect::<Vec<_>>(),
            now,
            pricing,
        );
        let mut imported = report::scanner_rows_report(
            &report::RowsReportArgs {
                computer: self.computer,
                tool: self.tool,
                data: &[],
                kind: "backfill",
                read_at: now,
                complete,
                unreadable_records,
                cause,
                now,
            },
            rows,
        )?;
        if imported.state == "scanning"
            && (cause == Some("read_failed") || unreadable_records.is_some())
        {
            imported.state = "unreadable".into();
            imported.cause = Some("read_failed".into());
        }
        commit(store, imported)?;
        if complete {
            self.mark(store, "done", None, now)?;
            store.set_meta(&self.marker(), &self.epoch.to_string())?;
            analytics_cache::remove(store, &self.checkpoint())?;
        }
        Ok(())
    }

    fn mark(&self, store: &Engine, state: &str, cause: Option<&str>, now: i64) -> Result<()> {
        activity::backfill_mark(
            store,
            self.computer,
            self.tool,
            activity::BackfillRow {
                state: state.to_owned(),
                cause: cause.map(str::to_owned),
                at: now as u64,
                ..Default::default()
            },
        )
    }
}

fn carried(request: Option<&ScanArgs>, tool: &str) -> (bool, bool) {
    request.map_or((false, false), |request| {
        (request.packed.contains(tool), request.ledger.contains(tool))
    })
}

struct Scanned {
    cache: scan_state::Cache,
    sent: Option<[u8; 32]>,
    packed: bool,
    ledger: bool,
    answer: std::result::Result<Vec<u8>, aac_core::Cause>,
    limited: bool,
}

impl Source<'_> {
    fn conclude(
        &self,
        store: &Engine,
        scanned: Scanned,
        attempts: &mut Attempts,
        live: Live,
        now: i64,
        pricing: &dyn collect::Pricing,
    ) -> bool {
        let Scanned {
            mut cache,
            sent,
            packed,
            ledger,
            answer,
            limited,
        } = scanned;
        let kinds = [self.tool.to_owned()];
        let answer = answer.and_then(|bytes| {
            Answer::parse(&bytes, &mut cache.strings).map_err(|_| aac_core::Cause::Damaged)
        });
        let Ok(mut answer) = answer else {
            return false;
        };
        if !super::valid_scan_answer(&answer, &kinds) {
            return false;
        }
        let readable = super::has_readable_records(&answer, &cache, self.tool);
        let state = super::scan_state(&answer, self.tool, readable).0;
        let complete = matches!(state, "ok" | "no_usage" | "not_installed")
            && !limited
            && super::read_carried_prints(&answer, self.tool, packed, ledger);
        let by_content = partial_by_content(&answer, self.tool);
        match self.accept(store, cache, &mut answer, complete, now, pricing) {
            Ok((complete, saved)) => {
                if !complete {
                    attempts.settle(by_content, sent, saved, live);
                }
                complete
            }
            Err(error) => {
                tracing::warn!(
                    code = error.code,
                    "Analytics historical scan could not be committed"
                );
                false
            }
        }
    }
}

impl Job {
    fn publish_claude(
        &mut self,
        store: &Engine,
        sources: &[Source<'_>],
        now: i64,
        pricing: &dyn collect::Pricing,
    ) -> Result<()> {
        let mut pending = Vec::new();
        for source in sources {
            if source.done(store)? {
                continue;
            }
            let ready = source.ready(store)?;
            if !ready {
                let Some(attempts) = self.attempts.get(&source.key()) else {
                    return Ok(());
                };
                if attempts.scans < MAX_ATTEMPTS {
                    return Ok(());
                }
                if attempts.partial_published {
                    continue;
                }
            }
            pending.push((*source, ready));
        }
        if pending.is_empty() {
            return Ok(());
        }
        let mut parts = Vec::with_capacity(pending.len());
        let mut states = Vec::with_capacity(pending.len());
        for (source, ready) in &pending {
            parts.push(source.claude_part(source.load(store)?, states.len()));
            let state = if *ready { "ok" } else { "unreadable" };
            states.push(json!({ "tool": "claude", "host": source.computer, "state": state }));
        }
        super::claude_contributions::reconcile(store, &parts, now, pricing)?;
        let previous = claude_mirrors::load(store, claude_mirrors::HISTORY)?;
        let owners = claude_mirrors::choose(
            &mut parts,
            &mut states,
            &claude_mirrors::Owners::new(),
            &previous,
        );
        if owners != *previous {
            claude_mirrors::save(store, claude_mirrors::HISTORY, &owners)?;
        }
        for ((source, ready), part) in pending.into_iter().zip(parts) {
            super::claude_contributions::remember(store, &part, "backfill", now, pricing)?;
            source.publish(
                store,
                &part.rows,
                &part.sessions,
                ready,
                None,
                None,
                now,
                pricing,
            )?;
            if !ready {
                self.attempts
                    .entry(source.key())
                    .or_default()
                    .partial_published = true;
            }
        }
        Ok(())
    }

    pub(super) async fn run(
        &mut self,
        store: &Engine,
        agents: &Arc<Agents>,
        root: &Path,
        experiments: Option<&experiment_roots::Snapshot>,
        live: &LiveSources,
        now: i64,
    ) {
        if now < self.next_due {
            return;
        }
        self.next_due = now.saturating_add(INTERVAL_MS);
        let Ok(epoch) = activity::recovery_epoch(store) else {
            return;
        };
        let hosts = agents.usage_hosts().await;
        let candidates: Vec<_> = hosts
            .iter()
            .filter(|host| host.agent_available || fixed_scanner::eligible(host))
            .flat_map(|host| aac_providers::scanner_kinds().map(move |kind| (host, kind)))
            .collect();
        let pricing = ResolverPricing::new(root);
        let claude_sources: Vec<_> = candidates
            .iter()
            .filter(|(_, tool)| *tool == "claude")
            .map(|(host, tool)| Source {
                computer: &host.id,
                tool,
                epoch,
            })
            .collect();
        if let Err(error) = self.publish_claude(store, &claude_sources, now, &pricing) {
            tracing::warn!(
                code = error.code,
                "Claude historical scans could not be committed"
            );
        }
        for _ in 0..candidates.len() {
            let (host, tool) = candidates[self.next_source % candidates.len()];
            self.next_source = self.next_source.wrapping_add(1);
            let source = Source {
                computer: &host.id,
                tool,
                epoch,
            };
            let local = host.alias.is_none();
            if local
                && experiments.map_or_else(
                    || experiment_roots::tracks(tool),
                    |snapshot| snapshot.discovering(tool),
                )
            {
                continue;
            }
            let live = live.get(&source.key()).copied().unwrap_or_default();
            let attempts = self.attempts.entry(source.key()).or_default();
            if attempts.scans >= MAX_ATTEMPTS
                || !matches!(source.done(store), Ok(false))
                || tool == "claude" && !matches!(source.ready(store), Ok(false))
                || !attempts.due(live)
            {
                continue;
            }
            attempts.scans += 1;
            let Ok((cache, sent)) = source.load_sent(store) else {
                continue;
            };
            let preferences = crate::account_reads::preferences(root);
            let (mut extra, mut overflow, _) = super::extra_roots(preferences.as_ref(), &host.id);
            let experiments = experiments.filter(|_| local);
            if let Some(experiments) = experiments {
                experiments.add_zcode_paths(&mut extra, &mut overflow);
            }
            let kinds = [tool.to_owned()];
            let mut request = super::scan_request(
                &kinds,
                LOOKBACK,
                extra,
                false,
                experiments
                    .map(experiment_roots::Snapshot::scanner_roots)
                    .as_ref(),
                false,
            );
            request["deadlineMs"] = Value::from(TRANSPORT_MS - 5_000);
            let request = source.request(store, &cache, request, now);
            let (packed, ledger) = carried(request.as_ref(), tool);
            let call_id = format!("history-{}-{tool}-{now}", host.id);
            let answer = match &request {
                Some(request) => {
                    super::scan_host(
                        agents,
                        host,
                        Arc::clone(&request.text),
                        TRANSPORT_MS,
                        &call_id,
                    )
                    .await
                }
                None => Err(aac_core::Cause::Refused),
            };
            drop(request);
            let limited = overflow.contains(tool)
                || experiments.is_some_and(|snapshot| snapshot.limited(tool));
            let done = source.conclude(
                store,
                Scanned {
                    cache,
                    sent,
                    packed,
                    ledger,
                    answer,
                    limited,
                },
                attempts,
                live,
                now,
                &pricing,
            );
            if !done && attempts.scans == MAX_ATTEMPTS {
                let _ = source.mark(store, "failed", Some("pass_limit"), now);
            }
            break;
        }
    }
}

pub(super) fn commit_report(store: &Engine, value: Value) -> Result<()> {
    for validated in report::contract_reports(&[value])? {
        commit(store, validated)?;
    }
    Ok(())
}

fn commit(store: &Engine, mut report: contract::Report) -> Result<()> {
    let mut sessions = std::mem::take(&mut report.sessions).into_iter();
    let mut cells = std::mem::take(&mut report.cells);
    loop {
        let mut part = report.clone();
        part.cells = std::mem::take(&mut cells);
        part.sessions = sessions.by_ref().take(contract::MAX_SESSIONS).collect();
        let last = sessions.len() == 0;
        if !last {
            part.state = "partial".into();
            part.complete = false;
            part.cover_from = None;
            if let Some(counts) = part.counts.as_mut() {
                counts.unreadable_records = None;
            }
        }
        let imported = activity::ingest(store, &[part])?;
        if imported.accepted != 1 || !imported.refused.is_empty() {
            return Err(aac_store::error::Error::new(
                "invalid",
                "Historical usage report refused",
            ));
        }
        if last {
            return Ok(());
        }
    }
}

#[cfg(test)]
pub(super) mod import_ceiling;

#[cfg(test)]
mod matrix;

#[cfg(test)]
impl Source<'_> {
    fn accept_value(
        &self,
        store: &Engine,
        cache: scan_state::Cache,
        response: &Value,
        complete: bool,
        now: i64,
        pricing: &dyn collect::Pricing,
    ) -> Result<bool> {
        Ok(self
            .accept(
                store,
                cache,
                &mut Answer::from_value(response),
                complete,
                now,
                pricing,
            )?
            .0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settled_muse_copy_keeps_one_store_session_in_both_path_orders() {
        muse_copy_keeps_one_store_session(true);
    }

    #[test]
    fn unsettled_muse_copy_keeps_one_store_session_in_both_path_orders() {
        muse_copy_keeps_one_store_session(false);
    }

    fn muse_copy_keeps_one_store_session(settle: bool) {
        for (first, second) in [("a", "b"), ("b", "a")] {
            for hard_link in [false, true] {
                let fixture = tempfile::tempdir().expect("fixture home");
                let home = fixture.path();
                let db = home.join("store");
                let open = || {
                    aac_store::ops::open_engine(&db.to_string_lossy(), None, None)
                        .expect("open Store")
                };
                let now = aac_store::engine::now_ms() as i64;
                let at = (now - 8 * super::super::DAY).div_euclid(3_600_000) * 3_600_000;
                let sessions = home.join(".local/share/muse/sessions");
                let paths = [first, second].map(|name| sessions.join(name).join("session.jsonl"));
                for path in &paths {
                    std::fs::create_dir_all(path.parent().expect("session directory"))
                        .expect("create session directory");
                }
                let log = json!({"recorded_at":at / 1000,
                    "payload":{"event":{"kind":"model_completed","model":"glm-5",
                    "usage":{"input_tokens":100,"output_tokens":10,"cache_read_tokens":0,"cache_write_tokens":0}}}});
                std::fs::write(&paths[0], format!("{log}\n")).expect("original Muse log");
                let age = |path: &Path| {
                    std::fs::File::options()
                        .write(true)
                        .open(path)
                        .expect("open fixture log")
                        .set_modified(
                            std::time::UNIX_EPOCH + std::time::Duration::from_millis(at as u64),
                        )
                        .expect("set fixture mtime");
                };
                age(&paths[0]);
                let scan = |cache: &scan_state::Cache| {
                    let mut prints = cache.fingerprints.to_value();
                    prints["_store"] = json!({"settledBefore":{"muse":if settle { at + super::super::DAY } else { 0 }},
                            "settledSlot":1}
                    );
                    aac_usage::protocol::scan(
                        &aac_usage::protocol::parse_request(
                            json!({"kinds":["muse"],"minDateMs":0,"fingerprints":prints})
                                .to_string()
                                .as_bytes(),
                        )
                        .expect("request"),
                        home,
                        &aac_usage::discover::Env::default(),
                    )
                };
                let publish = |store: &Engine, cache: &mut scan_state::Cache| {
                    assert!(cache.apply_value("muse", &scan(cache), true, 0));
                    let source = Source {
                        computer: "nas1",
                        tool: "muse",
                        epoch: 0,
                    };
                    source
                        .publish(
                            store,
                            &cache.rows,
                            &cache.srows,
                            false,
                            None,
                            None,
                            now,
                            &ResolverPricing::new(home),
                        )
                        .expect("publish Muse");
                };
                let read = |store: &Engine| {
                    let body = json!({"fromMs":at,"toMs":at+3_600_000}).to_string();
                    let result = aac_store::ops::call(store, "activityRange", &body)
                        .expect("activity report");
                    assert_eq!(
                        result["sessions"]["total"], 1,
                        "{first}/{second}/{hard_link}/settled {settle}: {result}"
                    );
                    assert_eq!(result["rows"][0][5], 100, "{result}");
                    assert_eq!(result["rows"][0][6], 10, "{result}");
                    assert_eq!(result["rows"][0][12], 1, "{result}");
                };
                let store = open();
                let mut cache = scan_state::Cache::default();
                publish(&store, &mut cache);
                publish(&store, &mut cache);
                if settle {
                    activity::close_days(&store, now as u64).expect("settle Muse hour");
                }
                read(&store);
                let snapshot = cache.encode().expect("scanner checkpoint");
                store.close().expect("close Store");
                drop(store);
                if hard_link {
                    std::fs::hard_link(&paths[0], &paths[1]).expect("create identical hard link");
                } else {
                    std::fs::copy(&paths[0], &paths[1]).expect("copy original");
                    age(&paths[1]);
                }
                let store = open();
                let mut cache =
                    scan_state::Cache::decode(&snapshot).expect("decode scanner checkpoint");
                publish(&store, &mut cache);
                read(&store);
            }
        }
    }

    #[test]
    fn analytics_historical_scan_recovers_old_log_and_resumes_after_restart() {
        let home = tempfile::tempdir().expect("temporary scan home");
        let root = home.path();
        let store_path = root.join("store");
        let open = || {
            aac_store::ops::open_engine(&store_path.to_string_lossy(), None, None)
                .expect("open fixture store")
        };
        let now = aac_store::engine::now_ms() as i64;
        let at = (now - 60 * super::super::DAY).div_euclid(3_600_000) * 3_600_000;
        let stamp = aac_num::ecma::to_iso_string(at).expect("old usage time");
        let log = root.join(".codex/sessions/fixture/rollout-2026-09-20T12-00-00-3e43c7f5-744b-4790-9d0b-06042ecf0a20.jsonl");
        std::fs::create_dir_all(log.parent().expect("rollout directory"))
            .expect("create fixture directory");
        let rows = [
            json!({"type":"session_meta","payload":{"id":"recovered-session","originator":"codex_cli_rs","cli_version":"1"}}),
            json!({"type":"turn_context","payload":{"model":"gpt-6.1-sol"}}),
            json!({"timestamp":stamp,"type":"event_msg","payload":{
                "type":"token_count","info":{"total_token_usage":{"input_tokens":20,"output_tokens":2}}
            }}),
            json!({"timestamp":stamp,"type":"event_msg","payload":{
                "type":"token_count","info":{"total_token_usage":{"input_tokens":70,"output_tokens":7}}
            }}),
        ];
        let mut text = rows
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        text.push('\n');
        std::fs::write(log, text).expect("write surviving historical rollout");
        let kinds = ["codex".to_owned()];
        let scan = |cutoff, cache: &scan_state::Cache, budget| {
            let request = super::super::scan_request(&kinds, cutoff, json!({}), false, None, false);
            let (_, request) =
                scan_state::requests(request, &kinds, &cache.fingerprints, &HashMap::new(), now)
                    .into_iter()
                    .next()
                    .expect("historical scanner request");
            let mut request = aac_usage::protocol::parse_request(
                request.expect("scan arguments").to_string().as_bytes(),
            )
            .expect("parse scan request");
            request.line_budget = budget;
            aac_usage::protocol::scan(&request, root, &aac_usage::discover::Env::default())
        };
        assert_eq!(
            scan(now - 31 * super::super::DAY, &Default::default(), None)["rows"],
            json!([])
        );
        let source = Source {
            computer: "ubuntu",
            tool: "codex",
            epoch: 0,
        };
        let pricing = ResolverPricing::new(root);
        let store = open();
        let cache = source.load(&store).expect("fresh checkpoint");
        let partial = scan(LOOKBACK, &cache, Some(3));
        assert!(
            !source
                .accept_value(&store, cache, &partial, false, now, &pricing)
                .expect("save first slice")
        );
        assert!(!source.done(&store).expect("read completion marker"));
        store.close().expect("close after sliced scan");
        drop(store);
        let store = open();
        let cache = source.load(&store).expect("resumed checkpoint");
        let answer = scan(LOOKBACK, &cache, None);
        assert_eq!(answer["rows"][0]["i"], 50);
        assert!(
            source
                .accept_value(&store, cache, &answer, true, now, &pricing)
                .expect("commit historical scan")
        );
        assert!(source.done(&store).expect("committed completion marker"));
        let range = aac_store::ops::call(
            &store,
            "activityRange",
            &json!({
                "fromMs":at, "toMs":at + 3_600_000
            })
            .to_string(),
        )
        .expect("read recovered hour");
        assert_eq!(range["rows"][0][5], 70);
        assert_eq!(range["rows"][0][6], 7);
        assert!(
            activity::settled_before(&store, "ubuntu")
                .expect("live settle line")
                .is_empty()
        );
        store.close().expect("close after completed scan");
        drop(store);
        let store = open();
        assert!(source.done(&store).expect("receipt survives restart"));
        let rebuilt = Source { epoch: 1, ..source };
        assert!(
            !rebuilt
                .done(&store)
                .expect("old receipt expires on rebuild")
        );
    }

    fn backfill_pass(
        home: &Path,
        store: &Engine,
        source: &Source<'_>,
        attempts: &mut Attempts,
        live: Live,
        line_budget: Option<u64>,
    ) -> Option<bool> {
        if !attempts.due(live) {
            return None;
        }
        let now = aac_store::engine::now_ms() as i64;
        let kinds = [source.tool.to_owned()];
        let (cache, sent) = source.load_sent(store).expect("checkpoint");
        let request = super::super::scan_request(&kinds, LOOKBACK, json!({}), false, None, false);
        let request = source.request(store, &cache, request, now);
        let (packed, ledger) = carried(request.as_ref(), source.tool);
        let mut request = aac_usage::protocol::parse_request(
            request.expect("scan arguments").to_string().as_bytes(),
        )
        .expect("parse scan request");
        request.line_budget = line_budget;
        let env = aac_usage::discover::Env::from([
            ("HOME".to_string(), home.to_string_lossy().into_owned()),
            ("PATH".to_string(), String::new()),
        ]);
        let answer = aac_usage::protocol::scan(&request, home, &env);
        let scanned = Scanned {
            cache,
            sent,
            packed,
            ledger,
            answer: Ok(serde_json::to_vec(&answer).expect("answer bytes")),
            limited: false,
        };
        Some(source.conclude(
            store,
            scanned,
            attempts,
            live,
            now,
            &ResolverPricing::new(home),
        ))
    }

    fn at_activity(newest_activity_ms: u64) -> Live {
        Live {
            newest_activity_ms: Some(newest_activity_ms),
            revision: 0,
        }
    }

    fn devin_history_db(home: &Path, metrics: &[(&str, Value)]) {
        let old = aac_store::engine::now_ms() as i64 - 40 * super::super::DAY;
        let stamp = aac_num::ecma::to_iso_string(old).expect("reply date");
        let db = home.join(".local/share/devin/cli/sessions.db");
        std::fs::create_dir_all(db.parent().expect("fixture parent")).expect("fixture folder");
        let conn = rusqlite::Connection::open(&db).expect("open fixture db");
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS sessions (id TEXT PRIMARY KEY, working_directory TEXT, model TEXT);
             CREATE TABLE IF NOT EXISTS message_nodes (session_id TEXT, chat_message TEXT, created_at INTEGER);
             INSERT OR IGNORE INTO sessions VALUES ('s1', '/tmp', 'devin-model');
             DELETE FROM message_nodes;",
        )
        .expect("fixture schema");
        for (id, metrics) in metrics {
            let message = json!({"message_id": id, "role": "assistant", "metadata": {"request_id": id,
                "created_at": stamp, "generation_model": "devin-model", "metrics": metrics}});
            conn.execute(
                "INSERT INTO message_nodes VALUES ('s1', ?, ?)",
                rusqlite::params![message.to_string(), old / 1000],
            )
            .expect("fixture reply");
        }
    }

    #[test]
    fn a_whole_backfill_that_changes_nothing_waits_for_newer_activity() {
        let dir = tempfile::tempdir().expect("fixture home");
        let home = dir.path();
        let whole = json!({"input_tokens": 100, "output_tokens": 10, "cache_read_tokens": 0, "cache_creation_tokens": 0});
        devin_history_db(
            home,
            &[("m1", whole.clone()), ("m2", json!({"output_tokens": 5}))],
        );
        let store =
            aac_store::ops::open_engine(home.join("store").to_str().expect("path"), None, None)
                .expect("open activity store");
        let source = Source {
            computer: "ubuntu",
            tool: "devin",
            epoch: 0,
        };
        let mut attempts = Attempts::default();
        let activity = at_activity(1_797_000_000_000);
        let scans = (0..10)
            .filter_map(|_| backfill_pass(home, &store, &source, &mut attempts, activity, None))
            .collect::<Vec<_>>();
        assert_eq!(
            scans,
            [false, false],
            "the second whole answer equals the first, so the source waits"
        );
        assert!(!source.done(&store).expect("marker"));
        devin_history_db(home, &[("m1", whole.clone()), ("m2", whole)]);
        assert_eq!(
            backfill_pass(home, &store, &source, &mut attempts, activity, None),
            None,
            "a change on disk is noticed through the live read"
        );
        assert_eq!(
            backfill_pass(
                home,
                &store,
                &source,
                &mut attempts,
                at_activity(1_797_000_060_000),
                None
            ),
            Some(true),
            "newer activity lets the backfill finish"
        );
        assert!(source.done(&store).expect("marker"));
    }

    #[test]
    fn a_parked_backfill_without_live_activity_retries_once_per_start() {
        let dir = tempfile::tempdir().expect("fixture home");
        let home = dir.path();
        devin_history_db(home, &[("m2", json!({"output_tokens": 5}))]);
        let store =
            aac_store::ops::open_engine(home.join("store").to_str().expect("path"), None, None)
                .expect("open activity store");
        let source = Source {
            computer: "ubuntu",
            tool: "devin",
            epoch: 0,
        };
        let mut attempts = Attempts::default();
        let scans = (0..5)
            .filter_map(|_| {
                backfill_pass(home, &store, &source, &mut attempts, Live::default(), None)
            })
            .count();
        assert_eq!(scans, 2);
        let mut restarted = Attempts::default();
        let scans = (0..5)
            .filter_map(|_| {
                backfill_pass(home, &store, &source, &mut restarted, Live::default(), None)
            })
            .count();
        assert_eq!(
            scans, 1,
            "the checkpoint survives the restart, so one pass shows nothing changed"
        );
    }

    #[test]
    fn a_paged_backfill_keeps_its_cadence_while_it_progresses() {
        let dir = tempfile::tempdir().expect("fixture home");
        let home = dir.path();
        let now = aac_store::engine::now_ms() as i64;
        let stamp =
            aac_num::ecma::to_iso_string(now - 60 * super::super::DAY).expect("old usage time");
        let log = home.join(".codex/sessions/fixture/rollout-2026-09-20T12-00-00-3e43c7f5-744b-4790-9d0b-06042ecf0a20.jsonl");
        std::fs::create_dir_all(log.parent().expect("rollout directory"))
            .expect("fixture directory");
        let mut lines = vec![
            json!({"type":"session_meta","payload":{"id":"paged-session","originator":"codex_cli_rs","cli_version":"1"}}),
            json!({"type":"turn_context","payload":{"model":"gpt-6.1-sol"}}),
        ];
        for step in 1..=12u64 {
            lines.push(
                json!({"timestamp":stamp,"type":"event_msg","payload":{"type":"token_count",
                "info":{"total_token_usage":{"input_tokens":10 * step,"output_tokens":step}}}}),
            );
        }
        let text = lines
            .iter()
            .map(|line| format!("{line}\n"))
            .collect::<String>();
        std::fs::write(log, text).expect("write rollout");
        let store =
            aac_store::ops::open_engine(home.join("store").to_str().expect("path"), None, None)
                .expect("open activity store");
        let source = Source {
            computer: "ubuntu",
            tool: "codex",
            epoch: 0,
        };
        let mut attempts = Attempts::default();
        let mut passes = Vec::new();
        for _ in 0..12 {
            match backfill_pass(
                home,
                &store,
                &source,
                &mut attempts,
                at_activity(1),
                Some(3),
            ) {
                Some(true) => {
                    passes.push(true);
                    break;
                }
                Some(false) => passes.push(false),
                None => panic!(
                    "a progressing backfill was parked after {} passes",
                    passes.len()
                ),
            }
        }
        assert_eq!(passes.last(), Some(&true), "{passes:?}");
        assert!(passes.len() > 2, "the fixture pages: {passes:?}");
    }

    #[test]
    fn unchanged_unreadable_data_parks_but_a_time_budget_partial_does_not() {
        for truncated in [false, true] {
            let dir = tempfile::tempdir().expect("fixture home");
            let home = dir.path();
            let store =
                aac_store::ops::open_engine(home.join("store").to_str().expect("path"), None, None)
                    .expect("open activity store");
            let source = Source {
                computer: "ubuntu",
                tool: "devin",
                epoch: 0,
            };
            let answer = json!({
                "version": 2, "reader": {"name": "aac-usage-scan"}, "truncated": truncated,
                "rows": [], "srows": [], "discovery": {"kinds": {}},
                "kinds": {"devin": {"state": "ok", "partial": true, "unreadableRecords": 1, "fingerprints": {}}},
            });
            let mut attempts = Attempts::default();
            let mut scans = 0;
            for _ in 0..4 {
                if !attempts.due(at_activity(9)) {
                    continue;
                }
                scans += 1;
                let (cache, sent) = source.load_sent(&store).expect("checkpoint");
                let scanned = Scanned {
                    cache,
                    sent,
                    packed: false,
                    ledger: false,
                    answer: Ok(serde_json::to_vec(&answer).expect("answer bytes")),
                    limited: false,
                };
                let now = aac_store::engine::now_ms() as i64;
                assert!(!source.conclude(
                    &store,
                    scanned,
                    &mut attempts,
                    at_activity(9),
                    now,
                    &ResolverPricing::new(home)
                ));
            }
            assert_eq!(
                scans,
                if truncated { 4 } else { 2 },
                "truncated {truncated}"
            );
        }
    }

    #[test]
    fn only_a_whole_answer_with_an_unchanged_checkpoint_parks() {
        let digest = Some([7u8; 32]);
        let other = Some([8u8; 32]);
        for (by_content, sent, saved, parked) in [
            (true, digest, digest, true),
            (false, digest, digest, false),
            (true, digest, other, false),
            (true, None, digest, false),
            (true, None, None, false),
        ] {
            let parked_at = Live {
                newest_activity_ms: Some(5),
                revision: 3,
            };
            let mut attempts = Attempts::default();
            attempts.settle(by_content, sent, saved, parked_at);
            assert_eq!(
                attempts.parked_at.is_some(),
                parked,
                "{by_content} {sent:?} {saved:?}"
            );
            assert_eq!(attempts.due(parked_at), !parked);
            assert!(attempts.due(Live {
                newest_activity_ms: Some(6),
                ..parked_at
            }));
            attempts.settle(by_content, sent, saved, parked_at);
            assert!(attempts.due(Live {
                revision: 5,
                ..parked_at
            }));
            attempts.settle(
                by_content,
                sent,
                saved,
                Live {
                    revision: 5,
                    ..parked_at
                },
            );
            assert_eq!(
                attempts.due(Live {
                    revision: 5,
                    ..parked_at
                }),
                !parked,
                "a revision that moved twice wakes the source once"
            );
        }
    }

    #[test]
    fn live_sources_join_the_live_activity_and_the_live_revisions() {
        let states = [
            json!({"host":"ubuntu","tool":"devin","counts":{"freshness":{"newestActivityMs":42}}}),
            json!({"host":"ubuntu","tool":"codex","counts":{}}),
            json!({"host":"nas1","tool":"devin","counts":{"freshness":{"newestActivityMs":null}}}),
        ];
        let mut revisions = LiveRevisions::new();
        note_live_revisions(&mut revisions, "ubuntu", &["devin".to_owned()]);
        note_live_revisions(&mut revisions, "nas1", &["devin".to_owned()]);
        note_live_revisions(&mut revisions, "nas1", &["devin".to_owned()]);
        let live = live_sources(&states, &revisions);
        assert_eq!(live.len(), 2);
        assert_eq!(
            live[&("ubuntu".to_owned(), "devin".to_owned())],
            Live {
                newest_activity_ms: Some(42),
                revision: 1
            }
        );
        assert_eq!(
            live[&("nas1".to_owned(), "devin".to_owned())],
            Live {
                newest_activity_ms: None,
                revision: 2
            }
        );
    }

    fn add_devin_reply(conn: &rusqlite::Connection, id: &str, at: i64, metrics: Value) {
        let message = json!({"message_id": id, "role": "assistant", "metadata": {"request_id": id,
            "created_at": aac_num::ecma::to_iso_string(at).expect("reply date"),
            "generation_model": "devin-model", "metrics": metrics}});
        conn.execute(
            "INSERT INTO message_nodes VALUES ('s1', ?, ?)",
            rusqlite::params![message.to_string(), at / 1000],
        )
        .expect("fixture reply");
    }

    fn live_pass(home: &Path, store: &Engine, revisions: &mut LiveRevisions, now: i64) -> Live {
        let kinds = ["devin".to_owned()];
        let cutoff = now - 31 * super::super::DAY;
        let mut checkpoint =
            scan_state::Checkpoint::load(store, "ubuntu").expect("live checkpoint");
        let args = super::super::scan_request(&kinds, cutoff, json!({}), false, None, true);
        let requests = checkpoint
            .requests(store, "ubuntu", args, &kinds, &HashMap::new(), now)
            .expect("live requests");
        let request = checkpoint
            .args(store, "ubuntu", &requests, &kinds)
            .expect("live arguments")
            .expect("a live request");
        let parsed = aac_usage::protocol::parse_request(request.text.get().as_bytes())
            .expect("parse live request");
        let env = aac_usage::discover::Env::from([
            ("HOME".to_string(), home.to_string_lossy().into_owned()),
            ("PATH".to_string(), String::new()),
        ]);
        let bytes = aac_usage::protocol::scan_owned_bytes(parsed, home, &env);
        let mut states = Vec::new();
        let (applied, saved) = super::super::apply_calls(
            &mut checkpoint,
            store,
            "ubuntu",
            (now, cutoff),
            vec![(
                kinds.to_vec(),
                super::super::Call::Answered {
                    packed: request.packed,
                    ledger: request.ledger,
                    answer: Ok(super::super::scan_answer::Held::plain(bytes)),
                },
            )],
            &|_| (false, false),
            &ResolverPricing::new(home),
            &mut states,
        )
        .expect("live apply");
        saved.expect("live save").expect("live checkpoint saved");
        note_live_revisions(revisions, "ubuntu", &applied.revised);
        live_sources(&states, revisions)[&("ubuntu".to_owned(), "devin".to_owned())]
    }

    #[test]
    fn a_parked_backfill_wakes_when_the_live_read_sees_its_source_change() {
        for (case, change, expected) in [
            ("a repair of history only", "repair", vec![Some(true)]),
            ("unchanged damage", "none", vec![None]),
            (
                "newer live activity",
                "newer",
                vec![Some(false), Some(false), None],
            ),
            (
                "one unrelated write",
                "once",
                vec![Some(false), Some(false), None],
            ),
            (
                "two unrelated writes",
                "twice",
                vec![Some(false), Some(false), None],
            ),
        ] {
            let dir = tempfile::tempdir().expect("fixture home");
            let home = dir.path();
            let db = home.join(".local/share/devin/cli/sessions.db");
            std::fs::create_dir_all(db.parent().expect("fixture parent")).expect("fixture folder");
            let conn = rusqlite::Connection::open(&db).expect("open fixture db");
            conn.execute_batch(
                "CREATE TABLE sessions (id TEXT PRIMARY KEY, working_directory TEXT, model TEXT);
                 CREATE TABLE message_nodes (session_id TEXT, chat_message TEXT, created_at INTEGER);
                 INSERT INTO sessions VALUES ('s1', '/work', 'devin-model');",
            )
            .expect("fixture schema");
            let now = aac_store::engine::now_ms() as i64;
            let recent = now - super::super::DAY;
            let historical = now - 45 * super::super::DAY;
            let whole = |input: u64, output: u64| json!({"input_tokens": input, "output_tokens": output, "cache_read_tokens": 0, "cache_creation_tokens": 0});
            add_devin_reply(&conn, "recent", recent, whole(71, 13));
            add_devin_reply(
                &conn,
                "historical-neighbor",
                historical - 3_600_000,
                whole(91, 17),
            );
            add_devin_reply(
                &conn,
                "historical-target",
                historical,
                json!({"input_tokens": null, "output_tokens": 9}),
            );
            let store =
                aac_store::ops::open_engine(home.join("store").to_str().expect("path"), None, None)
                    .expect("open activity store");
            let source = Source {
                computer: "ubuntu",
                tool: "devin",
                epoch: 0,
            };
            let mut revisions = LiveRevisions::new();
            let mut attempts = Attempts::default();
            let before = live_pass(home, &store, &mut revisions, now);
            let parked = (0..3)
                .map(|_| backfill_pass(home, &store, &source, &mut attempts, before, None))
                .collect::<Vec<_>>();
            assert_eq!(parked, [Some(false), Some(false), None], "{case}");
            let write = |sql: &str| conn.execute_batch(sql).expect("fixture write");
            match change {
                "repair" => {
                    write(&format!(
                        "DELETE FROM message_nodes WHERE created_at = {}",
                        historical / 1000
                    ));
                    add_devin_reply(&conn, "historical-target", historical, whole(61, 9));
                }
                "newer" => add_devin_reply(&conn, "recent-new", recent + 3_600_000, whole(89, 19)),
                "once" => write("UPDATE sessions SET working_directory = '/moved'"),
                "twice" => {
                    write("UPDATE sessions SET working_directory = '/moved'");
                    live_pass(home, &store, &mut revisions, now + 1);
                    write("UPDATE sessions SET working_directory = '/moved-again'");
                }
                _ => {}
            }
            let after = live_pass(home, &store, &mut revisions, now + 2);
            assert_eq!(
                after.newest_activity_ms > before.newest_activity_ms,
                change == "newer",
                "{case}: {before:?} {after:?}"
            );
            assert_eq!(
                after.revision != before.revision,
                change != "none",
                "{case}: {before:?} {after:?}"
            );
            let woken = (0..expected.len())
                .map(|_| backfill_pass(home, &store, &source, &mut attempts, after, None))
                .collect::<Vec<_>>();
            assert_eq!(woken, expected, "{case}");
            assert_eq!(
                source.done(&store).expect("marker"),
                change == "repair",
                "{case}"
            );
        }
    }

    #[test]
    fn recheck_offline_original_then_returns() {
        offline_original_then_returns(false);
    }

    #[test]
    fn recheck_migrated_mirror_then_original_returns() {
        offline_original_then_returns(true);
    }

    fn offline_original_then_returns(migrate: bool) {
        let home = tempfile::tempdir().expect("temporary scan home");
        let root = home.path();
        let store_path = root.join("store");
        let open = || {
            aac_store::ops::open_engine(&store_path.to_string_lossy(), None, None)
                .expect("open fixture store")
        };
        let now = aac_store::engine::now_ms() as i64;
        let at = (now - 60 * super::super::DAY).div_euclid(3_600_000) * 3_600_000;
        let event = json!({
            "type":"assistant",
            "timestamp":aac_num::ecma::to_iso_string(at).expect("old usage time"),
            "sessionId":"shared-claude-session",
            "message":{
                "id":"same-assistant-message","model":"claude-opus-4-5",
                "usage":{"input_tokens":70,"output_tokens":30}
            }
        });
        let scan = |computer: &str, directory: &str, mirrored: bool| {
            let home = root.join(computer);
            let project = home.join(".claude/projects").join(directory);
            std::fs::create_dir_all(&project).expect("project directory");
            std::fs::write(project.join("same-log.jsonl"), format!("{event}\n"))
                .expect("assistant log");
            let request = json!({"kinds":["claude"], "minDateMs":LOOKBACK, "cwd":false});
            let request = aac_usage::protocol::parse_request(request.to_string().as_bytes())
                .expect("scanner request");
            let answer =
                aac_usage::protocol::scan(&request, &home, &aac_usage::discover::Env::default());
            let row = &answer["rows"][0];
            assert_eq!(row["i"], 70, "{computer}: {answer}");
            let fingerprint =
                &answer["kinds"]["claude"]["fingerprints"][row["f"].as_str().expect("file key")];
            assert_eq!(fingerprint["claudeMirror"], mirrored);
            assert!(fingerprint["claudeName"].is_string());
            answer
        };
        let original = Source {
            computer: "nas1",
            tool: "claude",
            epoch: 0,
        };
        let mirror = Source {
            computer: "odroid",
            ..original
        };
        let pricing = ResolverPricing::new(root);
        let submit = |store: &Engine, source: &Source<'_>, answer: &Value| {
            let cache = source.load(store).expect("load source checkpoint");
            source
                .accept_value(store, cache, answer, true, now, &pricing)
                .expect("accept Claude scan");
        };
        let store = open();
        let read = |store: &Engine| {
            aac_store::ops::call(
                store,
                "activityRange",
                &json!({"fromMs":at, "toMs":at + 3_600_000}).to_string(),
            )
            .expect("read historical Claude hour")
        };
        let mirror_answer = scan("odroid", "ssh-12345678-1234-1234-1234-123456789abc", true);
        let sources = [mirror, original];
        if migrate {
            let dir = root.join("cache/analytics-remote-v1");
            std::fs::create_dir_all(&dir).expect("legacy cache directory");
            std::fs::write(
                dir.join("odroid.json"),
                json!({
                    "version": 8, "lastScanAt": aac_num::ecma::to_iso_string(now),
                    "fingerprints": {"claude": mirror_answer["kinds"]["claude"]["fingerprints"]},
                    "rows": mirror_answer["rows"], "srows": mirror_answer["srows"],
                })
                .to_string(),
            )
            .expect("legacy mirror cache");
            let migration = super::super::migration::Migration {
                store: &store,
                root,
                local: Some("nas1"),
                local_originals: Default::default(),
                now,
                pricing: ResolverPricing::new(root),
            };
            assert!(migration.run().expect("migrate available mirror"));
        } else {
            submit(&store, &mirror, &mirror_answer);
            Job::default()
                .publish_claude(&store, &[mirror], now, &pricing)
                .expect("publish the available mirror");
        }
        let first = read(&store);
        assert_eq!(first["rows"][0][5], 70);
        assert_eq!(first["rows"][0][6], 30);
        activity::close_days(&store, now as u64).expect("settle the published mirror hour");
        store.close().expect("close between scanners");
        drop(store);

        let store = open();
        submit(&store, &original, &scan("nas1", "original-project", false));
        Job::default()
            .publish_claude(
                &store,
                if migrate { &sources[1..] } else { &sources },
                now,
                &pricing,
            )
            .expect("publish after the original returns");
        let once = read(&store);
        let rows = once["rows"].as_array().expect("historical rows");
        let totals: [u64; 3] = [5, 6, 12].map(|index| {
            rows.iter()
                .map(|row| row[index].as_u64().expect("historical count"))
                .sum()
        });
        assert_eq!(totals, [70, 30, 1], "one log counted once: {once}");
    }

    #[test]
    fn analytics_historical_claude_mirror_is_counted_once_across_computers() {
        let home = tempfile::tempdir().expect("temporary scan home");
        let root = home.path();
        let store_path = root.join("store");
        let open = || {
            aac_store::ops::open_engine(&store_path.to_string_lossy(), None, None)
                .expect("open fixture store")
        };
        let now = aac_store::engine::now_ms() as i64;
        let at = (now - 60 * super::super::DAY).div_euclid(3_600_000) * 3_600_000;
        let event = json!({
            "type":"assistant",
            "timestamp":aac_num::ecma::to_iso_string(at).expect("old usage time"),
            "sessionId":"shared-claude-session",
            "message":{
                "id":"same-assistant-message","model":"claude-opus-4-5",
                "usage":{"input_tokens":70,"output_tokens":30}
            }
        });
        let scan = |computer: &str, directory: &str, mirrored: bool| {
            let home = root.join(computer);
            let project = home.join(".claude/projects").join(directory);
            std::fs::create_dir_all(&project).expect("project directory");
            std::fs::write(project.join("same-log.jsonl"), format!("{event}\n"))
                .expect("assistant log");
            let request = json!({"kinds":["claude"], "minDateMs":LOOKBACK, "cwd":false});
            let request = aac_usage::protocol::parse_request(request.to_string().as_bytes())
                .expect("scanner request");
            let answer =
                aac_usage::protocol::scan(&request, &home, &aac_usage::discover::Env::default());
            let row = &answer["rows"][0];
            assert_eq!(row["i"], 70, "{computer}: {answer}");
            let fingerprint =
                &answer["kinds"]["claude"]["fingerprints"][row["f"].as_str().expect("file key")];
            assert_eq!(fingerprint["claudeMirror"], mirrored);
            assert!(fingerprint["claudeName"].is_string());
            answer
        };
        let original = Source {
            computer: "nas1",
            tool: "claude",
            epoch: 0,
        };
        let mirror = Source {
            computer: "odroid",
            ..original
        };
        let pricing = ResolverPricing::new(root);
        let submit = |store: &Engine, source: &Source<'_>, answer: &Value| {
            let cache = source.load(store).expect("load source checkpoint");
            source
                .accept_value(store, cache, answer, true, now, &pricing)
                .expect("accept Claude scan");
        };
        let store = open();
        submit(
            &store,
            &mirror,
            &scan("odroid", "ssh-12345678-1234-1234-1234-123456789abc", true),
        );
        let read = |store: &Engine| {
            aac_store::ops::call(
                store,
                "activityRange",
                &json!({"fromMs":at, "toMs":at + 3_600_000}).to_string(),
            )
            .expect("read historical Claude hour")
        };
        let sources = [mirror, original];
        Job::default()
            .publish_claude(&store, &sources, now, &pricing)
            .expect("wait for the other scanner");
        assert_eq!(
            read(&store)["rows"],
            json!([]),
            "the mirror is still pending"
        );
        store.close().expect("close between scanners");
        drop(store);

        let store = open();
        submit(&store, &original, &scan("nas1", "original-project", false));
        let early = read(&store);
        assert_eq!(
            early["rows"][0][5], 70,
            "the original is visible before the batch closes"
        );
        Job::default()
            .publish_claude(&store, &sources, now, &pricing)
            .expect("publish both results after restart");
        let once = read(&store);
        let rows = once["rows"].as_array().expect("historical cells");
        assert_eq!(rows.len(), 1, "the original and mirror are one log: {once}");
        assert_eq!(rows[0][5], 70);
        assert_eq!(rows[0][6], 30);
        assert_eq!(once["sessions"]["total"], 1);
        assert_eq!(once["sessions"]["sample"][0]["computer"], "nas1");
        let owners = claude_mirrors::load(&store, claude_mirrors::HISTORY).expect("redb owners");
        assert_eq!(owners.values().collect::<Vec<_>>(), vec!["nas1"]);
        assert!(mirror.done(&store).expect("mirror scan receipt"));
        assert!(original.done(&store).expect("original scan receipt"));
        store.close().expect("close after recording");
        drop(store);

        let store = open();
        Job::default()
            .publish_claude(&store, &sources, now, &pricing)
            .expect("repeat completed historical pass");
        assert_eq!(read(&store)["rows"], once["rows"]);
    }

    #[test]
    fn analytics_historical_omp_attributes_kimi_through_the_shared_cursor() {
        let home = tempfile::tempdir().expect("temporary OMP home");
        let root = home.path();
        let engine = aac_store::ops::open_engine(&root.join("store").to_string_lossy(), None, None)
            .expect("open fixture Store");
        let now = aac_store::engine::now_ms() as i64;
        let at = now - 60 * super::super::DAY;
        let stamp = aac_num::ecma::to_iso_string(at).expect("historical time");
        let directory = root.join(".omp/agent/sessions");
        std::fs::create_dir_all(&directory).expect("session directory");
        let assistant = |model, provider, input, output| {
            json!({
                "type":"message", "timestamp":stamp,
                "message":{"role":"assistant","model":model,"provider":provider,
                    "usage":{"input":input,"output":output,"cacheRead":0,"cacheWrite":0}}
            })
        };
        let rows = [
            assistant("kimi-k3", "moonshotai", 40, 10),
            assistant("qwen3-max", "alibaba", 80, 20),
        ];
        let body = rows
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        std::fs::write(
            directory.join("2026-09-21T13-00-00_kimi-composed.jsonl"),
            body,
        )
        .expect("write OMP usage");
        let request = json!({"kinds":["omp"],"minDateMs":LOOKBACK,"cwd":false});
        let request = aac_usage::protocol::parse_request(request.to_string().as_bytes())
            .expect("historical scan request");
        let answer =
            aac_usage::protocol::scan(&request, root, &aac_usage::discover::Env::default());
        assert_eq!(
            answer["rows"].as_array().expect("OMP rows").len(),
            2,
            "{answer}"
        );
        let source = Source {
            computer: "ubuntu",
            tool: "omp",
            epoch: 0,
        };
        let pricing = ResolverPricing::new(root);
        for _ in 0..2 {
            assert!(
                source
                    .accept_value(
                        &engine,
                        source.load(&engine).expect("checkpoint"),
                        &answer,
                        true,
                        now,
                        &pricing
                    )
                    .expect("commit historical OMP")
            );
        }
        assert!(source.done(&engine).expect("historical scanner receipt"));
        let cells = activity::dump_cells(&engine).expect("stored OMP activity");
        assert_eq!(cells.len(), 2);
        let find = |model: &str| {
            &cells
                .iter()
                .find(|(computer, tool, row)| {
                    computer == "ubuntu" && tool == "omp" && row.m == model
                })
                .expect("OMP model")
                .2
        };
        let kimi = find("kimi-k3");
        assert_eq!((kimi.r.as_str(), kimi.i, kimi.o), ("kimi-code", 40, 10));
        let qwen = find("qwen3-max");
        assert_ne!(qwen.r, "kimi-code");
        assert_eq!((qwen.i, qwen.o), (80, 20));
    }

    #[test]
    fn analytics_deep_all_unreadable_backfill_records_read_failure() {
        let home = tempfile::tempdir().expect("fixture home");
        let now = aac_store::engine::now_ms() as i64;
        let engine = aac_store::ops::open_engine(
            home.path().join("store").to_str().expect("fixture path"),
            None,
            None,
        )
        .expect("open activity store");
        let source = Source {
            computer: "ubuntu",
            tool: "devin",
            epoch: 0,
        };
        let response = json!({
            "rows": [], "srows": [],
            "kinds": {"devin":{"state":"ok","partial":true,"unreadableRecords":1,"fingerprints":{}}},
        });
        assert!(
            !source
                .accept_value(
                    &engine,
                    scan_state::Cache::default(),
                    &response,
                    false,
                    now,
                    &ResolverPricing::new(home.path())
                )
                .expect("commit unreadable backfill")
        );
        let sources = aac_store::ops::call(
            &engine,
            "activitySources",
            &json!({"fromMs": now - 50 * super::super::DAY, "toMs": now}).to_string(),
        )
        .expect("activity sources");
        let mut scan = Value::Null;
        engine
            .lock_logs()
            .expect("the open Store hands out its logs")
            .ledger
            .read_after(None, |event| {
                if event.event_type == "activity.read" {
                    scan = aac_store::msgpack::to_json(&event.payload)["reads"][0].clone();
                }
                Ok(())
            })
            .expect("scan history");
        assert_eq!(scan["state"], "unreadable");
        assert_eq!(scan["cause"], "read_failed");
        assert_eq!(scan["counts"]["unreadable_records"], 1);
        let history = &sources["sources"][0]["backfillRead"];
        assert_eq!(history["state"], "unreadable");
        assert_eq!(history["cause"], "read_failed");
        assert_eq!(history["unreadableRecords"], 1);
        assert_eq!(sources["sources"][0]["covered"], json!([]));
        assert!(sources["sources"][0]["state"].is_null());
    }

    #[test]
    fn analytics_deep_mixed_backfill_beyond_live_window() {
        let dir = tempfile::tempdir().expect("fixture home");
        let home = dir.path();
        let now = aac_store::engine::now_ms() as i64;
        let old = now - 40 * super::super::DAY;
        let stamp = aac_num::ecma::to_iso_string(old).expect("reply date");
        let db = home.join(".local/share/devin/cli/sessions.db");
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
        for (id, metrics) in [
            (
                "m1",
                json!({"input_tokens": 100, "output_tokens": 10, "cache_read_tokens": 0, "cache_creation_tokens": 0}),
            ),
            ("m2", json!({"output_tokens": 5})),
            ("m3", json!({"output_tokens": 7})),
        ] {
            let message = json!({
                "message_id": id,
                "metadata": {
                    "request_id": id,
                    "created_at": stamp,
                    "generation_model": "devin-model",
                    "metrics": metrics,
                },
            })
            .to_string();
            conn.execute(
                "INSERT INTO message_nodes VALUES ('s1', ?, ?)",
                rusqlite::params![message, old / 1000],
            )
            .expect("fixture reply");
        }
        conn.close().expect("close fixture db");
        let env = aac_usage::discover::Env::from([
            ("HOME".to_string(), home.to_string_lossy().into_owned()),
            ("PATH".to_string(), String::new()),
        ]);
        let answer = aac_usage::protocol::scan(
            &aac_usage::protocol::parse_request(
                json!({"kinds":["devin"],"minDateMs":0,"fingerprints":{}})
                    .to_string()
                    .as_bytes(),
            )
            .expect("scanner request"),
            home,
            &env,
        );
        assert!(
            super::super::valid_scan_answer(&Answer::from_value(&answer), &["devin".to_owned()]),
            "the backend answer is valid: {answer}"
        );
        assert_eq!(
            super::super::scan_state(
                &Answer::from_value(&answer),
                "devin",
                super::super::has_readable_records(
                    &Answer::from_value(&answer),
                    &scan_state::Cache::default(),
                    "devin"
                )
            ),
            ("scanning", None),
            "a mixed scan is partial"
        );
        assert_eq!(
            unreadable_records_of(&Answer::from_value(&answer), "devin"),
            Some(2)
        );
        let report = report::rows_report(&report::RowsReportArgs {
            computer: "ubuntu",
            tool: "devin",
            data: &[json!({"hourly": []})],
            kind: "backfill",
            read_at: now,
            complete: false,
            unreadable_records: unreadable_records_of(&Answer::from_value(&answer), "devin"),
            cause: None,
            now,
        });
        assert_eq!(report["counts"]["unreadableRecords"], json!(2));
        assert!(
            report::contract_reports(&[report])
                .expect("contract report")
                .len()
                == 1
        );
        let engine = aac_store::ops::open_engine(
            home.join("store").to_str().expect("fixture path"),
            None,
            None,
        )
        .expect("open activity store");
        let source = Source {
            computer: "ubuntu",
            tool: "devin",
            epoch: 0,
        };
        let pricing = ResolverPricing::new(home);
        assert!(
            !source
                .accept_value(
                    &engine,
                    source.load(&engine).expect("checkpoint"),
                    &answer,
                    false,
                    now,
                    &pricing
                )
                .expect("commit historical Devin"),
            "a mixed backfill is incomplete"
        );
        let range = aac_store::ops::call(
            &engine,
            "activityRange",
            &json!({"fromMs": old - 86_400_000, "toMs": old + 86_400_000}).to_string(),
        )
        .expect("stored activity range");
        let tokens: u64 = range["rows"]
            .as_array()
            .expect("range rows")
            .iter()
            .map(|row| row[5].as_u64().expect("input tokens"))
            .sum();
        assert_eq!(tokens, 100, "the readable old hour is stored: {range}");
        let sources = aac_store::ops::call(
            &engine,
            "activitySources",
            &json!({"fromMs": now - 31 * super::super::DAY, "toMs": now}).to_string(),
        )
        .expect("activity sources");
        assert_eq!(
            sources["sources"][0]["backfillRead"]["unreadableRecords"],
            2
        );
        let live = sources["sources"]
            .as_array()
            .expect("source rows")
            .iter()
            .find(|source| source["tool"] == "devin");
        assert!(
            live.is_none_or(|source| source["state"].is_null()),
            "the backfill never becomes live state: {sources}"
        );

        let hour = |at: i64| {
            aac_num::ecma::to_iso_string(at.div_euclid(3_600_000) * 3_600_000).expect("hour")
        };
        let read = |tool: &str, kind: Value, at: i64| {
            json!({
                "schema": "aac.usage-report.v1", "computer": "ubuntu", "tool": tool,
                "kind": kind, "readAt": aac_num::ecma::to_iso_string(now).expect("live time"),
                "state": "ok", "complete": true, "coverFrom": hour(at),
                "cells": [{"hour": hour(at), "route": "", "modelRaw": "fixture-model",
                    "inputTokens": 50, "outputTokens": 0, "cacheCreationTokens": 0,
                    "cacheReadTokens": 0, "costUsd": 0, "fallbackCostUsd": 0, "events": 1}],
            })
        };
        commit_report(&engine, read("devin", Value::Null, now - super::super::DAY))
            .expect("complete live report");
        commit_report(
            &engine,
            read("codex", json!("backfill"), old - super::super::DAY),
        )
        .expect("overlapping completed backfill");
        source
            .mark(&engine, "failed", Some("pass_limit"), now)
            .expect("failed historical scan");
        let composed = crate::analytics_route::compose(
            Arc::new(engine),
            home,
            None,
            &crate::analytics_live::Live::default(),
            Some("range=all&tz=UTC"),
            now,
        )
        .expect("All Analytics response");
        let activity = &composed["activity"];
        let live = activity["sources"]
            .as_array()
            .expect("live sources")
            .iter()
            .find(|row| row["tool"] == "devin")
            .expect("Devin live source");
        assert_eq!(live["state"], "ok");
        assert!(live["unreadableRecords"].is_null());
        let history = activity["history"]["backfill"]["sources"]
            .as_array()
            .expect("backfill sources")
            .iter()
            .find(|row| row["tool"] == "devin")
            .expect("Devin historical source");
        assert_eq!(history["state"], "failed");
        assert_eq!(history["unreadableRecords"], 2);
    }

    #[test]
    fn split_backfill_logs_unreadable_evidence_once() {
        let home = tempfile::tempdir().expect("fixture home");
        let now = aac_store::engine::now_ms() as i64;
        let old = now - 40 * super::super::DAY;
        let hour = |at: i64| {
            aac_num::ecma::to_iso_string(at.div_euclid(3_600_000) * 3_600_000).expect("hour")
        };
        let stamp = aac_num::ecma::to_iso_string(old).expect("session time");
        let sessions: Vec<Value> = (0..20_001u32)
            .map(|i| {
                json!({
                    "sessionKey": format!("{i:016x}"),
                    "first": stamp,
                    "last": stamp,
                    "parts": [{
                        "route": "",
                        "modelRaw": "devin-model",
                        "inputTokens": 1,
                        "outputTokens": 1,
                        "cacheCreationTokens": 0,
                        "cacheReadTokens": 0,
                    }],
                })
            })
            .collect();
        let report = json!({
            "schema": "aac.usage-report.v1",
            "computer": "ubuntu",
            "tool": "devin",
            "kind": "backfill",
            "readAt": aac_num::ecma::to_iso_string(now).expect("read time"),
            "state": "partial",
            "complete": false,
            "coverFrom": Value::Null,
            "cause": Value::Null,
            "counts": {"unreadableRecords": 2},
            "cells": [{"hour": hour(old), "route": "", "modelRaw": "devin-model",
                "inputTokens": 100, "outputTokens": 10, "cacheCreationTokens": 0,
                "cacheReadTokens": 0, "costUsd": 0.0, "fallbackCostUsd": 0.0, "events": 1}],
            "sessions": sessions,
        });
        let engine = aac_store::ops::open_engine(
            home.path().join("store").to_str().expect("fixture path"),
            None,
            None,
        )
        .expect("open activity store");
        commit_report(&engine, report).expect("split backfill commit");
        let mut evidence = 0;
        engine
            .lock_logs()
            .expect("the open Store hands out its logs")
            .ledger
            .read_after(None, |event| {
                if event.event_type == "activity.read" {
                    let reads = aac_store::msgpack::to_json(&event.payload)["reads"].clone();
                    for read in reads.as_array().expect("scan reads").iter() {
                        if read["counts"]["unreadable_records"].as_u64() == Some(2) {
                            evidence += 1;
                        }
                    }
                }
                Ok(())
            })
            .expect("scan history");
        assert_eq!(
            evidence, 1,
            "the scan's unreadable count is logged once, not once per batch"
        );
        let sources = aac_store::ops::call(
            &engine,
            "activitySources",
            &json!({"fromMs": now - 50 * super::super::DAY, "toMs": now}).to_string(),
        )
        .expect("activity sources");
        assert_eq!(
            sources["sources"][0]["backfillRead"]["unreadableRecords"],
            2
        );
        let range = aac_store::ops::call(
            &engine,
            "activityRange",
            &json!({"fromMs": old - 86_400_000, "toMs": old + 86_400_000}).to_string(),
        )
        .expect("stored activity range");
        let tokens: u64 = range["rows"]
            .as_array()
            .expect("range rows")
            .iter()
            .map(|row| row[5].as_u64().expect("input tokens"))
            .sum();
        assert_eq!(tokens, 100, "the split backfill's usage is intact: {range}");
        assert_eq!(range["sessions"]["total"], 20_001);
    }
}
