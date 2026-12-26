//! The sign-in job journal: the agent-owned record that survives a TypeScript restart.
//!
//! Every state change is written atomically (0600, the one-file registry's `signin-jobs` row).
//! A later verb call reads it: `get` answers the journaled job, a running entry whose owner
//! died is recovered as `failed/server_restarted` and its stray CLI group is killed, and
//! finished entries are pruned after the runner's ten-minute retention. A second call's
//! `cancel` sets the journal flag the owning session polls, then kills and verifies the CLI.

use crate::signin_session::jobs::{ErrorCode, State, restarted_placeholder, valid_job_id};
use aac_core::{Cause, Failure};
use aac_files::profile_writes::{ProcessMark, Whereabouts};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Finished jobs stay readable this long (`finishedRetentionMs`).
pub const RETENTION_MS: i64 = 10 * 60_000;
const MAX_ISSUED_IDS: usize = 512;
const LIST_CAP: usize = 2048;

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

    /// Which program holds this job's place, as far as this computer can say: the front door's
    /// while the login is being installed, the owner's otherwise, and nothing when a record
    /// that says it installs names no front door. One answer for the reader that leaves a
    /// record alone, the reader that counts the jobs that surely run and the cancel that ends
    /// one.
    pub fn holder(&self) -> Whereabouts {
        let owner = if self.install_pending {
            self.front_door.as_ref()
        } else {
            Some(&self.owner)
        };
        owner.map_or(Whereabouts::NotTheProgram, ProcessMark::whereabouts)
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

    pub(super) fn root(&self) -> &Path {
        &self.root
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
        let id = entry.job["id"].as_str().unwrap_or_default();
        if !valid_job_id(id) {
            return Err(Failure::new(Cause::Refused, "invalid journal job id"));
        }
        let mut merged = entry.clone();
        merged.job = recovery_job(&entry.job);
        if let Some(existing) = self.read(id) {
            merged.cancel_requested |= existing.cancel_requested;
            merged.relay = merged.relay.or(existing.relay);
            merged.cli = merged.cli.or(existing.cli);
        }
        let bytes = serde_json::to_vec(&merged)
            .map_err(|_| Failure::new(Cause::Bug, "journal encoding failed"))?;
        for attempt in 0..10 {
            match self.store(id).and_then(|store| store.write(&bytes)) {
                Ok(()) => return Ok(()),
                Err(failure) if failure.cause == Cause::Busy && attempt < 9 => {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                Err(failure) => return Err(failure),
            }
        }
        Err(Failure::new(Cause::Busy, "journal writer busy"))
    }

    /// Read one entry; a damaged or absent file reads as absent.
    pub fn read(&self, job_id: &str) -> Option<Entry> {
        if !valid_job_id(job_id) {
            return None;
        }
        let store = self.store(job_id).ok()?;
        let bytes = store.read().ok()?;
        let mut entry: Entry = serde_json::from_slice(&bytes).ok()?;
        let unprojected = entry.job["verification"] != Value::Null
            || entry.job["result"]["email"].as_str().is_some();
        entry.job = recovery_job(&entry.job);
        if unprojected && let Ok(bytes) = serde_json::to_vec(&entry) {
            let _ = store.write(&bytes);
        }
        Some(entry)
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
            .filter(|entry| !entry.finished() && entry.holder() == Whereabouts::TheProgram)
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
            if entry.holder() != Whereabouts::NotTheProgram {
                continue;
            }
            kill_stray(&self.root, &entry);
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

    /// Close a record this computer cannot tell apart from another program, so the page stops
    /// saying it waits. No program is signalled and the job says so.
    pub fn close_unended(&self, entry: &Entry, now_ms: i64) -> Result<Value, Failure> {
        let mut entry = entry.clone();
        entry.job["state"] = json!(State::Cancelled.word());
        entry.job["verification"] = Value::Null;
        entry.job["error"] = json!({
            "code": ErrorCode::EndUnconfirmed.word(),
            "message": ErrorCode::EndUnconfirmed.message(),
        });
        entry.job["updatedAt"] = json!(crate::signin_session::jobs::iso(now_ms));
        entry.finished_at = Some(now_ms);
        entry.install_pending = false;
        entry.cancel_requested = true;
        self.record(&entry)?;
        Ok(json!({ "job": entry.job }))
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
    pub fn get(&self, job_id: &str, now_ms: i64) -> Value {
        self.recover(now_ms);
        self.prune(now_ms);
        if let Some(entry) = self.read(job_id) {
            return json!({ "job": entry.job });
        }
        if self.was_issued(job_id) {
            return json!({ "job": Value::Null });
        }
        json!({ "job": restarted_placeholder(job_id, now_ms) })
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
    /// same lease, so a busy claim retries briefly instead of failing the cancel.
    pub fn request_cancel(&self, job_id: &str) -> Result<Option<Entry>, Failure> {
        let Some(mut entry) = self.read(job_id) else {
            return Ok(None);
        };
        if entry.finished() {
            return Ok(Some(entry));
        }
        entry.cancel_requested = true;
        for attempt in 0..10 {
            match self.record(&entry) {
                Ok(()) => return Ok(Some(entry)),
                Err(failure) if failure.cause == Cause::Busy && attempt < 9 => {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                Err(failure) => return Err(failure),
            }
        }
        Err(Failure::new(Cause::Busy, "journal writer busy"))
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
        let Some(mut entry) = self.read(job_id) else {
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
        entry.job["state"] = json!(state.word());
        entry.job["verification"] = Value::Null;
        entry.job["result"] = result.unwrap_or(Value::Null);
        entry.job["error"] = error
            .map(|code| json!({"code": code.word(), "message": code.message()}))
            .unwrap_or(Value::Null);
        entry.job["updatedAt"] = json!(crate::signin_session::jobs::iso(now_ms));
        entry.finished_at = Some(now_ms);
        entry.install_pending = false;
        self.record(&entry)?;
        Ok(json!({ "job": entry.job }))
    }
}

fn kill_stray(root: &Path, entry: &Entry) {
    #[cfg(unix)]
    {
        use crate::signin_session::process::{group_names_the_job, signal_group};
        let job = job_of(entry);
        let ours = |pid: u32| {
            job.as_deref()
                .is_some_and(|job| group_names_the_job(pid, root, job))
        };
        if let Some(relay) = entry.relay.as_ref()
            && (relay.whereabouts() == Whereabouts::TheProgram || ours(relay.pid))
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
        if let Some(cli) = entry.cli.as_ref()
            && (cli.whereabouts() == Whereabouts::TheProgram || ours(cli.pid))
        {
            signal_group(cli.pid, nix::sys::signal::Signal::SIGKILL);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (root, entry);
    }
}

#[cfg(unix)]
pub(super) fn job_of(entry: &Entry) -> Option<String> {
    let job = entry.job["id"].as_str()?;
    (!job.is_empty()
        && job
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_'))
    .then(|| job.to_owned())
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
        let got = journal.get(id, now);
        assert_eq!(got["job"]["state"], "starting");
        let unknown = journal.get("job_ffffffffffffffff", now);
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
        assert_eq!(journal.get(id, now)["job"], Value::Null);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn the_rest_of_a_group_is_ended_when_it_names_this_jobs_home() {
        isolated(
            "signin_session::journal::tests::the_rest_of_a_group_is_ended_when_it_names_this_jobs_home",
            the_rest_of_a_group_is_ended_when_it_names_this_jobs_home_cases,
        );
    }

    #[cfg(target_os = "linux")]
    fn the_rest_of_a_group_is_ended_when_it_names_this_jobs_home_cases() {
        let dir = private_dir();
        let job = "job_0123456789abcdef";
        let home = aac_files::profile_staging::staging_folder(
            dir.path(),
            aac_files::profile_staging::SignInTool::Antigravity,
        )
        .join(format!("alpha-{job}"));
        let member = a_group_whose_first_program_ended(dir.path(), Some(&home));
        let mut stray = entry(job, "waiting", std::process::id(), None);
        stray.job["provider"] = json!("antigravity");
        stray.relay = Some(member.mark);
        kill_stray(dir.path(), &stray);

        let left_running = alive_after(member.pid, std::time::Duration::from_secs(5));
        if left_running {
            crate::signin_session::process::signal_group(
                member.group,
                nix::sys::signal::Signal::SIGKILL,
            );
        }
        assert!(
            !left_running,
            "the rest of the recorded program's group is ended too: {} still runs",
            member.pid
        );
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn the_rest_of_a_group_that_names_another_jobs_home_is_left_alone() {
        isolated(
            "signin_session::journal::tests::the_rest_of_a_group_that_names_another_jobs_home_is_left_alone",
            the_rest_of_a_group_that_names_another_jobs_home_is_left_alone_cases,
        );
    }

    #[cfg(target_os = "linux")]
    fn the_rest_of_a_group_that_names_another_jobs_home_is_left_alone_cases() {
        let dir = private_dir();
        let home = aac_files::profile_staging::staging_folder(
            dir.path(),
            aac_files::profile_staging::SignInTool::Antigravity,
        )
        .join("alpha-job_fedcba9876543210");
        let member = a_group_whose_first_program_ended(dir.path(), Some(&home));
        let mut stray = entry("job_0123456789abcdef", "waiting", std::process::id(), None);
        stray.job["provider"] = json!("antigravity");
        stray.relay = Some(member.mark);
        kill_stray(dir.path(), &stray);

        let left_running = alive_after(member.pid, std::time::Duration::from_millis(500));
        crate::signin_session::process::signal_group(
            member.group,
            nix::sys::signal::Signal::SIGKILL,
        );
        assert!(
            left_running,
            "a group that names another job's home is never signalled"
        );
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn the_rest_of_a_group_that_names_nothing_is_left_alone() {
        isolated(
            "signin_session::journal::tests::the_rest_of_a_group_that_names_nothing_is_left_alone",
            the_rest_of_a_group_that_names_nothing_is_left_alone_cases,
        );
    }

    #[cfg(target_os = "linux")]
    fn the_rest_of_a_group_that_names_nothing_is_left_alone_cases() {
        let dir = private_dir();
        let member = a_group_whose_first_program_ended(dir.path(), None);
        let mut stray = entry("job_0123456789abcdef", "waiting", std::process::id(), None);
        stray.relay = Some(member.mark);
        kill_stray(dir.path(), &stray);

        let left_running = alive_after(member.pid, std::time::Duration::from_millis(500));
        crate::signin_session::process::signal_group(
            member.group,
            nix::sys::signal::Signal::SIGKILL,
        );
        assert!(
            left_running,
            "a group that names no home is never signalled on its number alone"
        );
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_crashed_agents_muse_sign_in_is_ended_while_its_recorded_program_runs() {
        isolated(
            "signin_session::journal::tests::a_crashed_agents_muse_sign_in_is_ended_while_its_recorded_program_runs",
            a_crashed_agents_muse_sign_in_is_ended_while_its_recorded_program_runs_cases,
        );
    }

    #[cfg(target_os = "linux")]
    fn a_crashed_agents_muse_sign_in_is_ended_while_its_recorded_program_runs_cases() {
        let dir = private_dir();
        let (mark, pid, mut child) = a_program_that_runs();
        let mut stray = entry("job_0123456789abcdef", "waiting", std::process::id(), None);
        stray.job["provider"] = json!("muse");
        stray.relay = Some(mark);
        kill_stray(dir.path(), &stray);

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut ended = false;
        while std::time::Instant::now() < deadline {
            if matches!(child.try_wait(), Ok(Some(_))) {
                ended = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        if !ended {
            let _ = child.kill();
            let _ = child.wait();
        }
        assert!(
            ended,
            "a muse sign-in stages nothing and is still ended by its mark: {pid} still runs"
        );
    }

    #[cfg(target_os = "linux")]
    fn a_program_that_runs() -> (ProcessMark, u32, std::process::Child) {
        use std::os::unix::process::CommandExt;
        let child = std::process::Command::new("/bin/sleep")
            .arg("120")
            .process_group(0)
            .spawn()
            .expect("the recorded program");
        let pid = child.id();
        let mark = ProcessMark::of(pid);
        (mark, pid, child)
    }

    #[cfg(target_os = "linux")]
    struct GroupMember {
        pid: u32,
        group: u32,
        mark: ProcessMark,
    }

    #[cfg(target_os = "linux")]
    fn a_group_whose_first_program_ended(root: &Path, staged: Option<&Path>) -> GroupMember {
        use std::fs;
        use std::os::unix::process::CommandExt;
        let pid_file = root.join(format!(
            "member-{}",
            aac_core::sha256_hex(format!("{staged:?}").as_bytes())
        ));
        let mut leader = std::process::Command::new("/bin/sh");
        if let Some(staged) = staged {
            fs::create_dir_all(staged).expect("the staged folder");
            leader.env("HOME", staged);
        }
        leader
            .arg("-c")
            .arg("sleep 120 & echo $! > \"$1\"; exit 0")
            .arg("sh")
            .arg(&pid_file)
            .process_group(0);
        let mut recorded = leader.spawn().expect("the recorded program");
        let group = recorded.id();
        let mark = ProcessMark::of(group);
        recorded.wait().expect("the recorded program ends");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut member = None;
        while member.is_none() && std::time::Instant::now() < deadline {
            member = fs::read_to_string(&pid_file)
                .ok()
                .and_then(|text| text.trim().parse::<u32>().ok());
            if member.is_none() {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
        let pid = member.expect("the recorded program's group still holds a program");
        assert!(
            alive_after(pid, std::time::Duration::ZERO),
            "the rest of the group runs after its first program ended: {pid}"
        );
        GroupMember { pid, group, mark }
    }

    #[cfg(target_os = "linux")]
    fn alive_after(pid: u32, within: std::time::Duration) -> bool {
        let deadline = std::time::Instant::now() + within;
        while ProcessMark::of(pid).whereabouts() == Whereabouts::TheProgram
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        ProcessMark::of(pid).whereabouts() == Whereabouts::TheProgram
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
        let got = journal.get(id, now);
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
            let got = journal.get(&id, now);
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
            assert_eq!(journal.get(id, now)["job"]["state"], state, "{id}");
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
                assert_eq!(journal.get(id, now)["job"]["state"], "failed");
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
        assert_eq!(journal.get(id, 1_763_424_000_000)["job"]["state"], "failed");
        assert!(ended_by_a_signal(relay), "the relay");
        assert!(ended_by_a_signal(tool), "the tool");
    }

    #[test]
    #[cfg(unix)]
    fn a_stranger_whose_number_an_old_mark_records_is_left_alone() {
        isolated(
            "signin_session::journal::tests::a_stranger_whose_number_an_old_mark_records_is_left_alone",
            a_stranger_whose_number_an_old_mark_records_is_left_alone_cases,
        );
    }

    #[cfg(unix)]
    fn a_stranger_whose_number_an_old_mark_records_is_left_alone_cases() {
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
            left.relay = Some(a_mark_with_no_start_time(relay.id()));
            left.cli = Some(a_mark_with_no_start_time(tool.id()));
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
                assert_eq!(journal.get(id, now)["job"]["state"], "failed");
            }
            assert!(
                !ended_by_a_signal(relay),
                "{id}: an old record that cannot be told apart ends the program holding its number"
            );
            assert!(!ended_by_a_signal(tool), "{id}: the tool's number");
        }
    }

    #[cfg(unix)]
    fn a_mark_with_no_start_time(pid: u32) -> ProcessMark {
        ProcessMark {
            process_start: None,
            ..ProcessMark::of(pid)
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn the_rest_of_a_group_is_ended_when_a_mark_with_no_start_time_names_this_jobs_home() {
        isolated(
            "signin_session::journal::tests::the_rest_of_a_group_is_ended_when_a_mark_with_no_start_time_names_this_jobs_home",
            the_rest_of_a_group_is_ended_when_a_mark_with_no_start_time_names_this_jobs_home_cases,
        );
    }

    #[cfg(target_os = "linux")]
    fn the_rest_of_a_group_is_ended_when_a_mark_with_no_start_time_names_this_jobs_home_cases() {
        let dir = private_dir();
        let job = "job_0123456789abcdef";
        let home = aac_files::profile_staging::staging_folder(
            dir.path(),
            aac_files::profile_staging::SignInTool::Antigravity,
        )
        .join(format!("alpha-{job}"));
        let (group, member, mut leader) = a_group_whose_first_program_runs(dir.path(), &home);
        let mut stray = entry(job, "waiting", std::process::id(), None);
        stray.job["provider"] = json!("antigravity");
        stray.relay = Some(a_mark_with_no_start_time(group));
        kill_stray(dir.path(), &stray);

        let left_running = alive_after(member, std::time::Duration::from_secs(5));
        if left_running {
            crate::signin_session::process::signal_group(group, nix::sys::signal::Signal::SIGKILL);
        }
        let _ = leader.wait();
        assert!(
            !left_running,
            "a mark that names no start time is ended when its group names this job's home: {member} still runs"
        );
    }

    #[cfg(target_os = "linux")]
    fn a_group_whose_first_program_runs(
        root: &Path,
        staged: &Path,
    ) -> (u32, u32, std::process::Child) {
        use std::fs;
        use std::os::unix::process::CommandExt;
        let pid_file = root.join("running-member");
        fs::create_dir_all(staged).expect("the staged folder");
        let mut leader = std::process::Command::new("/bin/sh");
        leader
            .env("HOME", staged)
            .arg("-c")
            .arg("sleep 120 & echo $! > \"$1\"; sleep 120")
            .arg("sh")
            .arg(&pid_file)
            .process_group(0);
        let running = leader.spawn().expect("the recorded program");
        let group = running.id();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut member = None;
        while member.is_none() && std::time::Instant::now() < deadline {
            member = fs::read_to_string(&pid_file)
                .ok()
                .and_then(|text| text.trim().parse::<u32>().ok());
            if member.is_none() {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
        let member = member.expect("the recorded program's group still holds a program");
        (group, member, running)
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_strangers_child_lives_when_the_relays_record_cannot_be_told_apart() {
        isolated(
            "signin_session::journal::tests::a_strangers_child_lives_when_the_relays_record_cannot_be_told_apart",
            a_strangers_child_lives_when_the_relays_record_cannot_be_told_apart_cases,
        );
    }

    #[cfg(target_os = "linux")]
    fn a_strangers_child_lives_when_the_relays_record_cannot_be_told_apart_cases() {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        let (stranger, child, mut program) = a_bystander_with_a_child_of_its_own(dir.path());
        let mut left = entry("job_0000000000000001", "waiting", std::process::id(), None);
        left.relay = Some(a_mark_with_no_start_time(stranger));
        journal.record(&left).unwrap();
        crate::signin_session::verb::one_shot(crate::signin_session::verb::Action::Cancel {
            job_id: "job_0000000000000001".into(),
            ccs: dir.path().to_path_buf(),
        })
        .unwrap();

        let lives = alive_after(child, std::time::Duration::from_secs(1));
        end_the_test_programs(child, stranger, &mut program);
        assert!(
            lives,
            "the child of a stranger whose number an old record names lives: {child} was ended"
        );
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn the_child_of_a_relay_that_is_surely_ours_is_ended() {
        isolated(
            "signin_session::journal::tests::the_child_of_a_relay_that_is_surely_ours_is_ended",
            the_child_of_a_relay_that_is_surely_ours_is_ended_cases,
        );
    }

    #[cfg(target_os = "linux")]
    fn the_child_of_a_relay_that_is_surely_ours_is_ended_cases() {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        let (relay, child, mut program) = a_bystander_with_a_child_of_its_own(dir.path());
        let mut left = entry("job_0000000000000001", "waiting", std::process::id(), None);
        left.relay = Some(ProcessMark::of(relay));
        journal.record(&left).unwrap();
        crate::signin_session::verb::one_shot(crate::signin_session::verb::Action::Cancel {
            job_id: "job_0000000000000001".into(),
            ccs: dir.path().to_path_buf(),
        })
        .unwrap();

        let lives = alive_after(child, std::time::Duration::from_secs(1));
        end_the_test_programs(child, relay, &mut program);
        assert!(
            !lives,
            "the child of the relay this record names is ended: {child} still runs"
        );
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn the_child_of_a_relay_with_another_start_time_lives() {
        isolated(
            "signin_session::journal::tests::the_child_of_a_relay_with_another_start_time_lives",
            the_child_of_a_relay_with_another_start_time_lives_cases,
        );
    }

    #[cfg(target_os = "linux")]
    fn the_child_of_a_relay_with_another_start_time_lives_cases() {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        let (stranger, child, mut program) = a_bystander_with_a_child_of_its_own(dir.path());
        let mut left = entry("job_0000000000000001", "waiting", std::process::id(), None);
        left.relay = Some(an_earlier_program_with_the_number_of(stranger));
        journal.record(&left).unwrap();
        crate::signin_session::verb::one_shot(crate::signin_session::verb::Action::Cancel {
            job_id: "job_0000000000000001".into(),
            ccs: dir.path().to_path_buf(),
        })
        .unwrap();

        let lives = alive_after(child, std::time::Duration::from_secs(1));
        end_the_test_programs(child, stranger, &mut program);
        assert!(
            lives,
            "the child of a program that took another record's number lives: {child} was ended"
        );
    }

    #[cfg(target_os = "linux")]
    fn a_bystander_with_a_child_of_its_own(root: &Path) -> (u32, u32, std::process::Child) {
        use std::os::unix::process::CommandExt;
        let file = root.join("child");
        let program = std::process::Command::new("/bin/bash")
            .arg("-c")
            .arg("set -m; sleep 60 & echo $! > \"$1.part\"; mv \"$1.part\" \"$1\"; wait")
            .arg("bash")
            .arg(&file)
            .process_group(0)
            .spawn()
            .expect("a program of another tool");
        let relay = program.id();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut child = None;
        while child.is_none() && std::time::Instant::now() < deadline {
            child = std::fs::read_to_string(&file)
                .ok()
                .and_then(|text| text.trim().parse::<u32>().ok());
            if child.is_none() {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
        let child = child.expect("the bystander's child");
        (relay, child, program)
    }

    #[cfg(target_os = "linux")]
    fn end_the_test_programs(child: u32, relay: u32, program: &mut std::process::Child) {
        crate::signin_session::process::signal_group(child, nix::sys::signal::Signal::SIGKILL);
        crate::signin_session::process::signal_group(relay, nix::sys::signal::Signal::SIGKILL);
        let _ = program.wait();
    }
}
