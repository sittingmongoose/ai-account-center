//! The sign-in job journal: the agent-owned record that survives a TypeScript restart.
//!
//! Every state change is written atomically (0600, the one-file registry's `signin-jobs` row).
//! A later verb call reads it: `get` answers the journaled job, a running entry whose owner
//! died is recovered as `failed/server_restarted` and its stray CLI group is killed, and
//! finished entries are pruned after the runner's ten-minute retention. A second call's
//! `cancel` sets the journal flag the owning session polls, then kills and verifies the CLI.

use crate::signin_session::jobs::{ErrorCode, State, restarted_placeholder, valid_job_id};
use aac_core::{Cause, Failure};
use aac_files::profile_writes::ProcessMark;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Finished jobs stay readable this long (`finishedRetentionMs`).
pub const RETENTION_MS: i64 = 10 * 60_000;
const MAX_ISSUED_IDS: usize = 512;
const LIST_CAP: usize = 2048;
const BUSY_WITHIN: std::time::Duration = std::time::Duration::from_millis(500);
const CANCEL_WITHIN: std::time::Duration = std::time::Duration::from_secs(5);

/// One journaled job and the process facts recovery needs.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Entry {
    /// The job DTO in memory, projected to recovery fields before persistence.
    pub job: Value,
    /// The relay (or plain-pipe child) process; the group leader the kill signals target.
    #[serde(alias = "relayPid", deserialize_with = "recorded_if_any")]
    pub relay: Option<ProcessMark>,
    /// The CLI itself once known (Linux reads the relay's children; the harness's fake
    /// CLI may also record it). Its session group is the CLI's pid.
    #[serde(alias = "cliPid", deserialize_with = "recorded_if_any")]
    pub cli: Option<ProcessMark>,
    /// The agent process that owns the running session.
    #[serde(alias = "ownerPid", deserialize_with = "recorded")]
    pub owner: ProcessMark,
    /// The front-door process installing the login, when the CLI exited 0. The agent
    /// exits at the install boundary by design; only the front door's death ends it.
    #[serde(default, alias = "frontDoorPid", deserialize_with = "recorded_if_any")]
    pub front_door: Option<ProcessMark>,
    /// The CLI exited 0 and the front door is installing the login.
    pub install_pending: bool,
    /// A second call asked this job to cancel; the owner polls the flag.
    pub cancel_requested: bool,
    /// When the job finished, in UTC milliseconds; null while it runs.
    pub finished_at: Option<i64>,
}

impl Entry {
    /// Whether the job has finished.
    pub fn finished(&self) -> bool {
        self.finished_at.is_some()
    }

    #[cfg(unix)]
    pub(crate) fn has_relay(&self) -> bool {
        self.relay != self.cli
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Recorded {
    Marked(ProcessMark),
    NumberOnly(u32),
}

impl From<Recorded> for ProcessMark {
    fn from(recorded: Recorded) -> Self {
        match recorded {
            Recorded::Marked(mark) => mark,
            Recorded::NumberOnly(pid) => Self {
                pid,
                process_start: None,
                boot_id: None,
            },
        }
    }
}

fn recorded<'de, D: Deserializer<'de>>(entry: D) -> Result<ProcessMark, D::Error> {
    Recorded::deserialize(entry).map(ProcessMark::from)
}

fn recorded_if_any<'de, D: Deserializer<'de>>(entry: D) -> Result<Option<ProcessMark>, D::Error> {
    Option::<Recorded>::deserialize(entry).map(|recorded| recorded.map(ProcessMark::from))
}

fn recovery_job(job: &Value) -> Value {
    let result = job["result"]["accountId"].as_str().map(
        |account_id| json!({"accountId": account_id, "email": Value::Null, "plan": Value::Null}),
    );
    json!({
        "id": job["id"],
        "provider": job["provider"],
        "kind": job["kind"],
        "mode": job["mode"],
        "accountId": job["accountId"],
        "profileName": job["profileName"],
        "platform": job["platform"],
        "state": job["state"],
        "startedAt": job["startedAt"],
        "updatedAt": job["updatedAt"],
        "expiresAt": job["expiresAt"],
        "error": job["error"],
        "verification": Value::Null,
        "result": result,
    })
}

/// The journal under one CCS root.
pub struct Journal {
    root: PathBuf,
}

impl Journal {
    /// Open the journal under a CCS root; the ledger's claim proves the row and folders.
    pub fn open(root: &Path) -> Result<Self, Failure> {
        aac_files::registry::claim_as_agent("signin-jobs", root, Some("issued.json"))?;
        Ok(Self {
            root: root.to_path_buf(),
        })
    }

    fn store(&self, name: &str) -> Result<aac_files::OwnedStore, Failure> {
        aac_files::registry::claim_as_agent(
            "signin-jobs",
            &self.root,
            Some(&format!("{name}.json")),
        )
    }

    fn dir(&self) -> PathBuf {
        self.root.join("signin-jobs")
    }

    /// Write one entry atomically. The owner's writes and a second call's cancel share the
    /// row's lease, so a busy claim retries briefly. The cancel flag and the discovered
    /// programs are monotonic: a write never clobbers a newer flag or mark another call recorded.
    /// Journal failures never fail the session itself.
    pub fn record(&self, entry: &Entry) -> Result<(), Failure> {
        self.record_within(entry, BUSY_WITHIN)
    }

    fn record_within(&self, entry: &Entry, within: std::time::Duration) -> Result<(), Failure> {
        let id = entry.job["id"].as_str().unwrap_or_default();
        if !valid_job_id(id) {
            return Err(Failure::new(Cause::Refused, "invalid journal job id"));
        }
        let mut wanted = entry.clone();
        wanted.job = recovery_job(&entry.job);
        self.decide(id, within, move |held| {
            let mut merged = wanted.clone();
            if let Some(existing) = held {
                merged.cancel_requested |= existing.cancel_requested;
                merged.relay = merged.relay.or(existing.relay);
                merged.cli = merged.cli.or(existing.cli);
            }
            Ok(((), Some(merged)))
        })
    }

    /// Read, decide and write under one claim: the caller's decision sees the entry the
    /// claim holds, and everything it writes goes out before the claim is let go. A claim
    /// another writer holds is waited for up to `within`; a decision that answers `None`
    /// writes nothing.
    fn decide<T>(
        &self,
        job_id: &str,
        within: std::time::Duration,
        mut decision: impl FnMut(Option<Entry>) -> Result<(T, Option<Entry>), Failure>,
    ) -> Result<T, Failure> {
        if !valid_job_id(job_id) {
            return decision(None).map(|(answer, _)| answer);
        }
        aac_files::wait_while_busy(within, || {
            let store = self.store(job_id)?;
            let (answer, written) = decision(held_entry(&store))?;
            if let Some(entry) = written {
                let bytes = serde_json::to_vec(&entry)
                    .map_err(|_| Failure::new(Cause::Bug, "journal encoding failed"))?;
                store.write(&bytes)?;
            }
            Ok(answer)
        })
    }

    /// Read one entry, waiting out another writer's brief hold as an ordinary write does.
    /// A damaged or absent file reads as absent; a claim still held is not absent, and
    /// [`Journal::read_within`] is what tells the two apart.
    pub fn read(&self, job_id: &str) -> Option<Entry> {
        self.read_within(job_id, BUSY_WITHIN).ok().flatten()
    }

    fn read_within(
        &self,
        job_id: &str,
        within: std::time::Duration,
    ) -> Result<Option<Entry>, Failure> {
        if !valid_job_id(job_id) {
            return Ok(None);
        }
        aac_files::wait_while_busy(within, || {
            let store = self.store(job_id)?;
            Ok(held_entry(&store))
        })
    }

    /// Every readable entry, bounded; damaged files are skipped.
    pub fn entries(&self) -> Vec<Entry> {
        let mut out = Vec::new();
        let Ok(listing) = aac_files::read::entries(&self.dir(), LIST_CAP) else {
            return out;
        };
        for item in listing {
            let Ok(item) = item else { continue };
            let name = item.file_name();
            let Some(name) = name.to_str() else { continue };
            let Some(id) = name.strip_suffix(".json") else {
                continue;
            };
            if !valid_job_id(id) {
                continue;
            }
            if let Some(entry) = self.read(id) {
                out.push(entry);
            }
        }
        out
    }

    fn issued(&self) -> Vec<String> {
        let Ok(store) = self.store("issued") else {
            return Vec::new();
        };
        let Ok(bytes) = store.read() else {
            return Vec::new();
        };
        serde_json::from_slice::<Value>(&bytes)
            .ok()
            .and_then(|value| value["ids"].as_array().cloned())
            .map(|ids| {
                ids.into_iter()
                    .filter_map(|id| id.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Record a newly issued id.
    pub fn issue(&self, job_id: &str) {
        let mut ids = self.issued();
        ids.retain(|id| id != job_id);
        ids.push(job_id.to_string());
        while ids.len() > MAX_ISSUED_IDS {
            ids.remove(0);
        }
        if let Ok(store) = self.store("issued") {
            let _ = store.write(&serde_json::to_vec(&json!({ "ids": ids })).unwrap_or_default());
        }
    }

    /// Whether this journal ever issued the id.
    pub fn was_issued(&self, job_id: &str) -> bool {
        self.issued().iter().any(|id| id == job_id)
    }

    /// Running entries (not finished), after recovery.
    pub fn running(&self, now_ms: i64) -> Vec<Entry> {
        self.recover(now_ms);
        self.entries()
            .into_iter()
            .filter(|entry| !entry.finished())
            .collect()
    }

    /// Recover entries whose owner died: the job ends `failed/server_restarted` (or
    /// `cancelled` when a cancel was already requested) and any stray CLI group is killed.
    /// An installing entry is owned by the front door, not the exited agent.
    pub fn recover(&self, now_ms: i64) {
        for mut entry in self.entries() {
            if entry.finished() {
                continue;
            }
            let owner = if entry.install_pending {
                entry.front_door.as_ref()
            } else {
                Some(&entry.owner)
            };
            if owner.is_some_and(ProcessMark::still_runs) {
                continue;
            }
            kill_stray(&entry);
            let (state, code) = if entry.cancel_requested {
                (State::Cancelled, None)
            } else {
                (State::Failed, Some(ErrorCode::ServerRestarted))
            };
            entry.job["state"] = json!(state.word());
            entry.job["verification"] = Value::Null;
            entry.job["error"] = code
                .map(|code| json!({"code": code.word(), "message": code.message()}))
                .unwrap_or(Value::Null);
            entry.job["updatedAt"] = json!(crate::signin_session::jobs::iso(now_ms));
            entry.finished_at = Some(now_ms);
            entry.install_pending = false;
            let _ = self.record(&entry);
        }
    }

    /// Prune finished entries past the retention (the runner's ten minutes).
    pub fn prune(&self, now_ms: i64) {
        for entry in self.entries() {
            if let Some(finished_at) = entry.finished_at
                && now_ms - finished_at >= RETENTION_MS
            {
                let id = entry.job["id"].as_str().unwrap_or_default();
                if valid_job_id(id)
                    && let Ok(store) = self.store(id)
                {
                    let _ = store.trash();
                }
            }
        }
    }

    /// `get`: the journaled job, null for an issued id past retention, or the restarted
    /// placeholder for an id this journal never issued.
    pub fn get(&self, job_id: &str, now_ms: i64) -> Result<Value, Failure> {
        self.recover(now_ms);
        self.prune(now_ms);
        match self.read_within(job_id, BUSY_WITHIN)? {
            Some(entry) => Ok(json!({ "job": entry.job })),
            None if self.was_issued(job_id) => Ok(json!({ "job": Value::Null })),
            None => Ok(json!({ "job": restarted_placeholder(job_id, now_ms) })),
        }
    }

    /// `list`: the running jobs, and the ended ones the journal still holds.
    pub fn list(&self, now_ms: i64) -> Value {
        self.recover(now_ms);
        self.prune(now_ms);
        let (ended, running): (Vec<Entry>, Vec<Entry>) =
            self.entries().into_iter().partition(Entry::finished);
        let jobs = |entries: Vec<Entry>| -> Vec<Value> {
            entries.into_iter().map(|entry| entry.job).collect()
        };
        json!({ "jobs": jobs(running), "ended": jobs(ended) })
    }

    /// Set the cancel flag the owning session polls. The owner's journal writes hold the
    /// same lease, so a busy claim is waited out for five seconds instead of failing the cancel.
    pub fn request_cancel(&self, job_id: &str) -> Result<Option<Entry>, Failure> {
        self.decide(job_id, CANCEL_WITHIN, |held| {
            let Some(mut entry) = held else {
                return Ok((None, None));
            };
            if entry.finished() {
                return Ok((Some(entry), None));
            }
            entry.cancel_requested = true;
            Ok((Some(entry.clone()), Some(entry)))
        })
    }

    /// `settle`: the front door's install outcome for an install-pending job.
    pub fn settle(
        &self,
        job_id: &str,
        state: State,
        result: Option<Value>,
        error: Option<ErrorCode>,
        now_ms: i64,
    ) -> Result<Value, Failure> {
        let state_word = state.word();
        let result_value = result.unwrap_or(Value::Null);
        let error_value = error
            .map(|code| json!({"code": code.word(), "message": code.message()}))
            .unwrap_or(Value::Null);
        self.decide(job_id, BUSY_WITHIN, |held| {
            let Some(mut entry) = held else {
                return Err(Failure::new(Cause::Refused, "unknown sign-in job"));
            };
            if !entry.install_pending || entry.finished() {
                return Err(Failure::new(
                    Cause::Refused,
                    "sign-in job is not installing",
                ));
            }
            if !state.finished() {
                return Err(Failure::new(Cause::Refused, "invalid settle state"));
            }
            entry.job["state"] = json!(state_word);
            entry.job["verification"] = Value::Null;
            entry.job["result"] = result_value.clone();
            entry.job["error"] = error_value.clone();
            entry.job["updatedAt"] = json!(crate::signin_session::jobs::iso(now_ms));
            entry.finished_at = Some(now_ms);
            entry.install_pending = false;
            let answer = json!({ "job": entry.job.clone() });
            entry.job = recovery_job(&entry.job);
            Ok((answer, Some(entry)))
        })
    }
}

fn held_entry(store: &aac_files::OwnedStore) -> Option<Entry> {
    let bytes = store.read().ok()?;
    let mut entry: Entry = serde_json::from_slice(&bytes).ok()?;
    let unprojected =
        entry.job["verification"] != Value::Null || entry.job["result"]["email"].as_str().is_some();
    entry.job = recovery_job(&entry.job);
    if unprojected && let Ok(bytes) = serde_json::to_vec(&entry) {
        let _ = store.write(&bytes);
    }
    Some(entry)
}

fn kill_stray(entry: &Entry) {
    #[cfg(unix)]
    {
        use crate::signin_session::process::{group_alive, signal_group};
        if let Some(relay) = entry.relay.as_ref().filter(|relay| relay.still_runs())
            && group_alive(relay.pid)
        {
            signal_group(
                relay.pid,
                if entry.has_relay() {
                    nix::sys::signal::Signal::SIGTERM
                } else {
                    nix::sys::signal::Signal::SIGKILL
                },
            );
        }
        if let Some(cli) = entry.cli.as_ref().filter(|cli| cli.still_runs()) {
            signal_group(cli.pid, nix::sys::signal::Signal::SIGKILL);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = entry;
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn private_dir() -> tempfile::TempDir {
        tempfile::tempdir_in(aac_test_support::temp_root_without_links()).unwrap()
    }

    fn isolated(name: &str, cases: fn()) {
        const CHILD: &str = "AAC_TOOL_BATCH_JOURNAL_CHILD";
        if std::env::var_os(CHILD).is_some() {
            cases();
            return;
        }
        let exe = std::env::current_exe().unwrap();
        let out = std::process::Command::new(exe)
            .arg("--exact")
            .arg(name)
            .arg("--test-threads=1")
            .env(CHILD, "1")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && text.contains("test result: ok. 1 passed"),
            "the isolated journal case did not run and pass:\n{text}\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn entry(id: &str, state: &str, owner_pid: u32, finished_at: Option<i64>) -> Entry {
        Entry {
            job: json!({
                "id": id,
                "provider": "codex",
                "kind": "device-code",
                "mode": "add",
                "accountId": Value::Null,
                "profileName": "work",
                "platform": "ubuntu",
                "state": state,
                "verification": Value::Null,
                "result": Value::Null,
                "error": Value::Null,
                "startedAt": "2026-11-18T00:00:00.000Z",
                "updatedAt": "2026-11-18T00:00:00.000Z",
                "expiresAt": "2026-11-18T00:15:00.000Z",
            }),
            relay: None,
            cli: None,
            owner: ProcessMark::of(owner_pid),
            front_door: None,
            install_pending: false,
            cancel_requested: false,
            finished_at,
        }
    }

    #[test]
    fn journal_round_trip_and_get_semantics() {
        isolated(
            "signin_session::journal::tests::journal_round_trip_and_get_semantics",
            journal_round_trip_and_get_semantics_cases,
        );
    }

    fn journal_round_trip_and_get_semantics_cases() {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        let now = 1_763_424_000_000i64;
        let id = "job_0123456789abcdef";
        journal.issue(id);
        journal
            .record(&entry(id, "starting", std::process::id(), None))
            .unwrap();
        let got = journal.get(id, now).unwrap();
        assert_eq!(got["job"]["state"], "starting");
        let unknown = journal.get("job_ffffffffffffffff", now).unwrap();
        assert_eq!(unknown["job"]["error"]["code"], "server_restarted");
        assert_eq!(unknown["job"]["startedAt"], Value::Null);
        let mut finished = entry(
            id,
            "succeeded",
            std::process::id(),
            Some(now - RETENTION_MS),
        );
        finished.install_pending = false;
        journal.record(&finished).unwrap();
        assert_eq!(journal.get(id, now).unwrap()["job"], Value::Null);
    }

    #[test]
    #[cfg(unix)]
    fn dead_owner_recovers_server_restarted() {
        isolated(
            "signin_session::journal::tests::dead_owner_recovers_server_restarted",
            dead_owner_recovers_server_restarted_cases,
        );
    }

    #[cfg(unix)]
    fn dead_owner_recovers_server_restarted_cases() {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        let now = 1_763_424_000_000i64;
        let id = "job_0123456789abcdef";
        journal
            .record(&entry(id, "waiting", u32::MAX, None))
            .unwrap();
        let got = journal.get(id, now).unwrap();
        assert_eq!(got["job"]["state"], "failed");
        assert_eq!(got["job"]["error"]["code"], "server_restarted");
        assert_eq!(got["job"]["verification"], Value::Null);
    }

    #[test]
    fn settle_finalizes_install_pending() {
        isolated(
            "signin_session::journal::tests::settle_finalizes_install_pending",
            settle_finalizes_install_pending_cases,
        );
    }

    fn settle_finalizes_install_pending_cases() {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        let now = 1_763_424_000_000i64;
        let id = "job_0123456789abcdef";
        let mut installing = entry(id, "verifying", std::process::id(), None);
        installing.install_pending = true;
        journal.record(&installing).unwrap();
        let settled = journal
            .settle(
                id,
                State::Succeeded,
                Some(json!({"accountId": "codex:work", "email": Value::Null, "plan": Value::Null})),
                None,
                now,
            )
            .unwrap();
        assert_eq!(settled["job"]["state"], "succeeded");
        assert_eq!(settled["job"]["result"]["accountId"], "codex:work");
        assert!(
            journal
                .settle(id, State::Succeeded, None, None, now)
                .is_err()
        );
    }

    #[test]
    fn device_code_and_settled_email_stay_in_the_live_job_only() {
        isolated(
            "signin_session::journal::tests::device_code_and_settled_email_stay_in_the_live_job_only",
            device_code_and_settled_email_stay_in_the_live_job_only_cases,
        );
    }

    fn device_code_and_settled_email_stay_in_the_live_job_only_cases() {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        let id = "job_0123456789abcdef";
        let mut waiting = entry(id, "waiting", std::process::id(), None);
        waiting.job["verification"] = json!({
            "url": "https://auth.openai.com/codex/device",
            "userCode": "ABCD-EFGH",
            "expiresAt": waiting.job["expiresAt"],
        });
        journal.record(&waiting).unwrap();
        let file = dir.path().join(format!("signin-jobs/{id}.json"));
        let persisted: Entry = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(persisted.job["state"], "waiting");
        assert_eq!(persisted.job["verification"], Value::Null);
        assert_eq!(waiting.job["verification"]["userCode"], "ABCD-EFGH");

        waiting.install_pending = true;
        journal.record(&waiting).unwrap();
        let settled = journal
            .settle(
                id,
                State::Succeeded,
                Some(json!({"accountId": "codex:work", "email": "person@example.test", "plan": "plus"})),
                None,
                1_763_424_000_000,
            )
            .unwrap();
        assert_eq!(settled["job"]["result"]["email"], "person@example.test");
        let persisted: Entry = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        assert_eq!(persisted.job["state"], "succeeded");
        assert_eq!(persisted.job["result"]["accountId"], "codex:work");
        assert_eq!(persisted.job["result"]["email"], Value::Null);
    }

    fn write_private(path: &std::path::Path, bytes: &[u8]) {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        std::io::Write::write_all(&mut options.open(path).unwrap(), bytes).unwrap();
    }

    fn files_under(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                files_under(&path, out);
            } else {
                out.push(path);
            }
        }
    }

    fn legacy_entry(id: &str, finished_at: i64) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "job": {
                "id": id,
                "provider": "codex",
                "kind": "device-code",
                "mode": "add",
                "accountId": Value::Null,
                "profileName": "work",
                "platform": "ubuntu",
                "state": "succeeded",
                "verification": {
                    "url": "https://auth.openai.com/codex/device",
                    "userCode": "ABCD-EFGH",
                    "expiresAt": "2026-11-18T00:15:00.000Z"
                },
                "result": {
                    "accountId": "codex:work",
                    "email": "person@example.test",
                    "plan": "plus"
                },
                "error": Value::Null,
                "startedAt": "2026-11-18T00:00:00.000Z",
                "updatedAt": "2026-11-18T00:01:00.000Z",
                "expiresAt": "2026-11-18T00:15:00.000Z"
            },
            "relayPid": null,
            "cliPid": null,
            "ownerPid": std::process::id(),
            "frontDoorPid": null,
            "installPending": false,
            "cancelRequested": false,
            "finishedAt": finished_at
        }))
        .unwrap()
    }

    #[test]
    fn a_pre_fix_entry_is_scrubbed_before_pruning_can_keep_its_bytes() {
        isolated(
            "signin_session::journal::tests::a_pre_fix_entry_is_scrubbed_before_pruning_can_keep_its_bytes",
            a_pre_fix_entry_is_scrubbed_before_pruning_can_keep_its_bytes_cases,
        );
    }

    fn a_pre_fix_entry_is_scrubbed_before_pruning_can_keep_its_bytes_cases() {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        let now = 1_763_424_000_000i64;
        let id = "job_0123456789abcdef";
        let file = dir.path().join(format!("signin-jobs/{id}.json"));
        write_private(&file, &legacy_entry(id, now - RETENTION_MS));

        let entry = journal.read(id).unwrap();
        assert_eq!(entry.job["verification"], Value::Null);
        assert_eq!(entry.job["result"]["email"], Value::Null);
        assert_eq!(entry.job["result"]["accountId"], "codex:work");
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains("ABCD-EFGH") && !text.contains("person@example.test"));

        write_private(&file, &legacy_entry(id, now - RETENTION_MS));
        journal.prune(now);
        assert!(!file.exists());
        let mut remaining = Vec::new();
        files_under(&journal.dir(), &mut remaining);
        assert!(
            !remaining.is_empty(),
            "the sweep must have files to read; an empty list proves nothing"
        );
        for path in remaining {
            let text = std::fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            assert!(
                !text.contains("ABCD-EFGH") && !text.contains("person@example.test"),
                "{} kept the pre-fix fields",
                path.display()
            );
        }
    }

    fn rev2_held(root: &std::path::Path, id: &str) -> aac_files::OwnedStore {
        aac_files::registry::claim_as_agent("signin-jobs", root, Some(&format!("{id}.json")))
            .unwrap()
    }

    fn cancel_while_the_job_is_held(
        held_for: std::time::Duration,
    ) -> (Result<bool, Failure>, std::time::Duration) {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        let id = "job_0123456789abcdef";
        journal
            .record(&entry(id, "waiting", std::process::id(), None))
            .unwrap();
        let held = rev2_held(dir.path(), id);
        std::thread::spawn(move || {
            std::thread::sleep(held_for);
            drop(held);
        });
        let started = std::time::Instant::now();
        let answer = journal.request_cancel(id).map(|entry| entry.is_some());
        let waited = started.elapsed();
        println!("R1 held {held_for:?} waited {waited:?} answer {answer:?}");
        (answer, waited)
    }
    #[test]
    fn r1_a_cancel_outlasts_a_job_held_for_one_and_a_half_seconds() {
        let held = std::time::Duration::from_millis(1500);
        let (answer, waited) = cancel_while_the_job_is_held(held);
        assert!(
            matches!(answer, Ok(true)),
            "the cancel was not recorded after {waited:?}, the job held for {held:?}: {answer:?}"
        );
    }

    #[test]
    fn r1_a_cancel_outlasts_a_job_held_for_a_moment() {
        let held = std::time::Duration::from_millis(150);
        let (answer, waited) = cancel_while_the_job_is_held(held);
        assert!(
            matches!(answer, Ok(true)),
            "the cancel was not recorded after {waited:?}, the job held for {held:?}: {answer:?}"
        );
    }

    #[test]
    fn r1_how_long_a_cancel_waits_before_it_gives_up() {
        let held = std::time::Duration::from_secs(20);
        let (answer, waited) = cancel_while_the_job_is_held(held);
        assert!(
            !matches!(answer, Ok(true)),
            "a job held for {held:?} still recorded the cancel: {answer:?}"
        );
        assert!(
            waited >= std::time::Duration::from_millis(5000),
            "the cancel gave up after {waited:?}, before its own limit of five seconds"
        );
    }

    #[test]
    fn rev2_a_cancel_that_meets_a_held_job_waits_for_it() {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        let id = "job_0123456789abcdef";
        journal
            .record(&entry(id, "waiting", std::process::id(), None))
            .unwrap();
        let held = rev2_held(dir.path(), id);
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(1500));
            drop(held);
        });
        let started = std::time::Instant::now();
        let answer = journal.request_cancel(id).map(|entry| entry.is_some());
        let waited = started.elapsed();
        releaser.join().unwrap();
        let flag = journal.read(id).unwrap().cancel_requested;
        println!("REV2 held first: waited {waited:?} answer {answer:?} flag {flag}");
        assert!(
            matches!(answer, Ok(true)) && flag,
            "a cancel that meets a held job waits up to five seconds for it: waited {waited:?}, answer {answer:?}, flag recorded {flag}"
        );
    }

    #[test]
    fn rev2_a_cancel_of_a_free_job_is_recorded_and_an_unknown_job_is_none() {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        let id = "job_0123456789abcdef";
        journal
            .record(&entry(id, "waiting", std::process::id(), None))
            .unwrap();
        assert!(matches!(journal.request_cancel(id), Ok(Some(_))));
        assert!(journal.read(id).unwrap().cancel_requested);
        assert!(matches!(
            journal.request_cancel("job_ffffffffffffffff"),
            Ok(None)
        ));
    }

    fn rev2_job_writes_then_lets_go(write: impl FnOnce(&mut Entry)) -> (Option<Entry>, Entry) {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        let id = "job_0123456789abcdef";
        journal
            .record(&entry(id, "waiting", std::process::id(), None))
            .unwrap();
        let held = rev2_held(dir.path(), id);
        let mut written = entry(id, "waiting", std::process::id(), None);
        write(&mut written);
        held.write(&serde_json::to_vec(&written).unwrap()).unwrap();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            drop(held);
        });
        let answer = journal.request_cancel(id).unwrap();
        (answer, journal.read(id).unwrap())
    }

    #[test]
    fn rev2_a_cancel_keeps_the_end_the_job_wrote_while_it_waited() {
        let (answer, after) = rev2_job_writes_then_lets_go(|entry| {
            entry.job["state"] = json!("succeeded");
            entry.finished_at = Some(1_763_424_000_000);
        });
        assert!(answer.unwrap().finished());
        assert_eq!(after.job["state"], "succeeded");
        assert!(after.finished() && !after.cancel_requested);
    }

    #[test]
    fn rev2_a_cancel_keeps_the_install_the_job_announced_while_it_waited() {
        let (_, after) = rev2_job_writes_then_lets_go(|entry| entry.install_pending = true);
        assert!(after.install_pending && after.cancel_requested);
    }

    #[test]
    fn rev2_a_settle_that_meets_a_held_job_waits_for_it() {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        let now = 1_763_424_000_000i64;
        let id = "job_0123456789abcdef";
        let mut installing = entry(id, "verifying", std::process::id(), None);
        installing.install_pending = true;
        journal.record(&installing).unwrap();
        let held = rev2_held(dir.path(), id);
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            drop(held);
        });
        let started = std::time::Instant::now();
        let answer = journal.settle(id, State::Succeeded, None, None, now);
        let waited = started.elapsed();
        releaser.join().unwrap();
        println!("REV2 settle beside a held job: waited {waited:?} answer {answer:?}");
        assert!(
            answer.is_ok(),
            "a settle that meets a held job waits for it: waited {waited:?}, answer {answer:?}"
        );
        let after = journal.read(id).unwrap();
        assert!(
            after.finished() && !after.install_pending,
            "the settle was written: {after:?}"
        );
    }

    #[test]
    fn rev2_a_settle_of_a_free_job_is_recorded() {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        let now = 1_763_424_000_000i64;
        let id = "job_0123456789abcdef";
        let mut installing = entry(id, "verifying", std::process::id(), None);
        installing.install_pending = true;
        journal.record(&installing).unwrap();
        let settled = journal
            .settle(id, State::Succeeded, None, None, now)
            .unwrap();
        assert_eq!(settled["job"]["state"], "succeeded");
        assert!(matches!(
            journal.settle(id, State::Succeeded, None, None, now),
            Err(failure) if failure.cause == Cause::Refused
        ));
    }

    #[test]
    fn rev2_a_get_of_a_briefly_held_job_answers_it() {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        let now = 1_763_424_000_000i64;
        let id = "job_0123456789abcdef";
        journal
            .record(&entry(id, "waiting", std::process::id(), None))
            .unwrap();
        let held = rev2_held(dir.path(), id);
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            drop(held);
        });
        let answer = journal.get(id, now);
        releaser.join().unwrap();
        println!("REV2 get beside a held job: {answer:?}");
        let value = answer.expect("a briefly held job is read, not called gone");
        assert_eq!(value["job"]["state"], "waiting", "{value}");
    }

    #[test]
    fn rev2_a_get_of_a_job_held_past_the_wait_is_busy_not_gone() {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        let now = 1_763_424_000_000i64;
        let id = "job_0123456789abcdef";
        journal
            .record(&entry(id, "waiting", std::process::id(), None))
            .unwrap();
        let held = rev2_held(dir.path(), id);
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(1500));
            drop(held);
        });
        let answer = journal.get(id, now);
        releaser.join().unwrap();
        println!("REV2 get of a held job: {answer:?}");
        match answer {
            Ok(value) => assert_eq!(
                value["job"]["state"], "waiting",
                "a held job is never answered as gone or restarted: {value}"
            ),
            Err(failure) => assert_eq!(
                failure.cause,
                Cause::Busy,
                "a job still held is busy, never gone: {failure:?}"
            ),
        }
    }
    #[test]
    fn rev2_an_ordinary_write_waits_out_a_brief_hold() {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        let id = "job_0123456789abcdef";
        journal
            .record(&entry(id, "waiting", std::process::id(), None))
            .unwrap();
        let held = rev2_held(dir.path(), id);
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            drop(held);
        });
        let started = std::time::Instant::now();
        let answer = journal.record(&entry(id, "verifying", std::process::id(), None));
        let waited = started.elapsed();
        releaser.join().unwrap();
        println!("REV2 ordinary write beside a brief hold: waited {waited:?} {answer:?}");
        assert!(
            answer.is_ok(),
            "an ordinary write waits out a brief hold, {waited:?}: {answer:?}"
        );
        assert_eq!(journal.read(id).unwrap().job["state"], "verifying");
    }

    #[test]
    fn rev2_an_ordinary_write_gives_up_after_half_a_second() {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        let id = "job_0123456789abcdef";
        journal
            .record(&entry(id, "waiting", std::process::id(), None))
            .unwrap();
        let held = rev2_held(dir.path(), id);
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(1500));
            drop(held);
        });
        let started = std::time::Instant::now();
        let answer = journal.record(&entry(id, "verifying", std::process::id(), None));
        let waited = started.elapsed();
        releaser.join().unwrap();
        println!("REV2 ordinary write beside a long hold: waited {waited:?} {answer:?}");
        assert!(
            matches!(&answer, Err(failure) if failure.cause == Cause::Busy),
            "an ordinary write gives up busy after its own limit, {waited:?}: {answer:?}"
        );
        assert!(
            waited >= std::time::Duration::from_millis(500)
                && waited < std::time::Duration::from_millis(1400),
            "it waits half a second and not the job's own five, it waited {waited:?}"
        );
    }

    #[test]
    fn rev2_a_read_after_the_wait_sees_what_the_holder_wrote() {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        let id = "job_0123456789abcdef";
        journal
            .record(&entry(id, "waiting", std::process::id(), None))
            .unwrap();
        let held = rev2_held(dir.path(), id);
        let mut written = entry(id, "verifying", std::process::id(), None);
        written.job["state"] = json!("verifying");
        held.write(&serde_json::to_vec(&written).unwrap()).unwrap();
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            drop(held);
        });
        let entry = journal.read(id);
        releaser.join().unwrap();
        println!("REV2 read after the hold: {entry:?}");
        let entry = entry.expect("a read waits for a brief hold and then reads");
        assert_eq!(entry.job["state"], "verifying");
    }

    #[test]
    fn rev2_a_refused_id_is_not_waited_for() {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        let started = std::time::Instant::now();
        let cancel = journal.request_cancel("not-a-job-id");
        let wrote = journal.record(&entry("not-a-job-id", "waiting", std::process::id(), None));
        let waited = started.elapsed();
        println!("REV2 a refused id: waited {waited:?} cancel {cancel:?} write {wrote:?}");
        assert!(matches!(cancel, Ok(None)), "{cancel:?}");
        assert!(
            matches!(&wrote, Err(failure) if failure.cause == Cause::Refused),
            "an id that is not a job id is refused, never waited for: {wrote:?}"
        );
        assert!(
            waited < std::time::Duration::from_millis(200),
            "nothing is waited for here, it took {waited:?}"
        );
    }
    #[test]
    fn cancel_flag_is_recorded() {
        isolated(
            "signin_session::journal::tests::cancel_flag_is_recorded",
            cancel_flag_is_recorded_cases,
        );
    }

    fn cancel_flag_is_recorded_cases() {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        let id = "job_0123456789abcdef";
        journal
            .record(&entry(id, "waiting", std::process::id(), None))
            .unwrap();
        let entry = journal.request_cancel(id).unwrap().unwrap();
        assert!(entry.cancel_requested);
        assert!(journal.read(id).unwrap().cancel_requested);
    }

    #[test]
    #[cfg(unix)]
    fn an_install_left_under_the_same_number_by_an_earlier_version_is_ended() {
        isolated(
            "signin_session::journal::tests::an_install_left_under_the_same_number_by_an_earlier_version_is_ended",
            an_install_left_under_the_same_number_by_an_earlier_version_is_ended_cases,
        );
    }

    #[cfg(unix)]
    fn an_install_left_under_the_same_number_by_an_earlier_version_is_ended_cases() {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        let now = 1_763_424_000_000i64;
        for (index, provider) in ["antigravity", "codex", "muse"].into_iter().enumerate() {
            let id = format!("job_{index:016x}");
            let relay = bystander();
            let tool = bystander();
            write_private(
                &dir.path().join(format!("signin-jobs/{id}.json")),
                &numbers_only(&id, provider, relay.id(), tool.id()),
            );
            let got = journal.get(&id, now).unwrap();
            assert_eq!(got["job"]["state"], "failed", "{provider}");
            assert_eq!(
                got["job"]["error"]["code"], "server_restarted",
                "{provider}"
            );
            assert!(!ended_by_a_signal(relay), "{provider}: the relay's number");
            assert!(!ended_by_a_signal(tool), "{provider}: the tool's number");
        }
    }

    #[cfg(unix)]
    fn numbers_only(id: &str, provider: &str, relay: u32, tool: u32) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "job": {
                "id": id, "provider": provider, "kind": "supervised-cli",
                "mode": "signin-again", "accountId": Value::Null, "profileName": "work",
                "platform": "ubuntu", "state": "verifying", "verification": Value::Null,
                "result": Value::Null, "error": Value::Null,
                "startedAt": "2026-11-18T00:00:00.000Z",
                "updatedAt": "2026-11-18T00:00:00.000Z",
                "expiresAt": "2026-11-18T00:15:00.000Z"
            },
            "relayPid": relay, "cliPid": tool, "ownerPid": std::process::id(),
            "frontDoorPid": std::process::id(), "installPending": true,
            "cancelRequested": false, "finishedAt": Value::Null
        }))
        .unwrap()
    }

    #[cfg(unix)]
    fn bystander() -> std::process::Child {
        use std::os::unix::process::CommandExt;
        std::process::Command::new("cat")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .process_group(0)
            .spawn()
            .unwrap()
    }

    #[cfg(unix)]
    fn ended_by_a_signal(mut program: std::process::Child) -> bool {
        use std::os::unix::process::ExitStatusExt;
        drop(program.stdin.take());
        program.wait().unwrap().signal().is_some()
    }

    #[cfg(unix)]
    fn an_earlier_program_with_the_number_of(pid: u32) -> ProcessMark {
        ProcessMark {
            process_start: Some("1".into()),
            ..ProcessMark::of(pid)
        }
    }

    #[test]
    #[cfg(unix)]
    fn an_install_is_ended_only_when_its_front_door_is_another_program() {
        isolated(
            "signin_session::journal::tests::an_install_is_ended_only_when_its_front_door_is_another_program",
            an_install_is_ended_only_when_its_front_door_is_another_program_cases,
        );
    }

    #[cfg(unix)]
    fn an_install_is_ended_only_when_its_front_door_is_another_program_cases() {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        let now = 1_763_424_000_000i64;
        let own = std::process::id();
        for (id, front_door, state) in [
            ("job_0000000000000001", ProcessMark::of(own), "verifying"),
            (
                "job_0000000000000002",
                an_earlier_program_with_the_number_of(own),
                "failed",
            ),
        ] {
            let mut installing = entry(id, "verifying", own, None);
            installing.install_pending = true;
            installing.front_door = Some(front_door);
            journal.record(&installing).unwrap();
            assert_eq!(journal.get(id, now).unwrap()["job"]["state"], state, "{id}");
        }
    }

    #[test]
    #[cfg(unix)]
    fn a_program_that_took_a_recorded_number_is_left_alone() {
        isolated(
            "signin_session::journal::tests::a_program_that_took_a_recorded_number_is_left_alone",
            a_program_that_took_a_recorded_number_is_left_alone_cases,
        );
    }

    #[cfg(unix)]
    fn a_program_that_took_a_recorded_number_is_left_alone_cases() {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        let now = 1_763_424_000_000i64;
        for (id, cancelled_by_a_second_call) in [
            ("job_0000000000000001", false),
            ("job_0000000000000002", true),
        ] {
            let relay = bystander();
            let tool = bystander();
            let mut left = entry(id, "waiting", std::process::id(), None);
            left.owner = an_earlier_program_with_the_number_of(std::process::id());
            left.relay = Some(an_earlier_program_with_the_number_of(relay.id()));
            left.cli = Some(an_earlier_program_with_the_number_of(tool.id()));
            journal.record(&left).unwrap();
            if cancelled_by_a_second_call {
                crate::signin_session::verb::one_shot(
                    crate::signin_session::verb::Action::Cancel {
                        job_id: id.into(),
                        ccs: dir.path().to_path_buf(),
                    },
                )
                .unwrap();
            } else {
                assert_eq!(journal.get(id, now).unwrap()["job"]["state"], "failed");
            }
            assert!(!ended_by_a_signal(relay), "{id}: the relay's number");
            assert!(!ended_by_a_signal(tool), "{id}: the tool's number");
        }
    }

    #[test]
    #[cfg(unix)]
    fn the_programs_left_by_a_crashed_agent_are_ended() {
        isolated(
            "signin_session::journal::tests::the_programs_left_by_a_crashed_agent_are_ended",
            the_programs_left_by_a_crashed_agent_are_ended_cases,
        );
    }

    #[cfg(unix)]
    fn the_programs_left_by_a_crashed_agent_are_ended_cases() {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        let id = "job_0123456789abcdef";
        let relay = bystander();
        let tool = bystander();
        let mut left = entry(id, "waiting", std::process::id(), None);
        left.owner = an_earlier_program_with_the_number_of(std::process::id());
        left.relay = Some(ProcessMark::of(relay.id()));
        left.cli = Some(ProcessMark::of(tool.id()));
        journal.record(&left).unwrap();
        assert_eq!(
            journal.get(id, 1_763_424_000_000).unwrap()["job"]["state"],
            "failed"
        );
        assert!(ended_by_a_signal(relay), "the relay");
        assert!(ended_by_a_signal(tool), "the tool");
    }
}
