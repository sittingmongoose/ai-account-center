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
const MAX_RUNNING: usize = 3;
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

    pub(super) fn surely_runs(&self) -> bool {
        !self.finished() && self.holder() == Whereabouts::TheProgram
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

/// What a new job meets in the journal.
#[derive(Debug)]
pub enum Begun {
    /// The job is journaled and may start.
    Started,
    /// This job of the same provider still runs.
    SameProvider(Value),
    /// Three jobs run already.
    TooMany,
}

enum Next {
    Keep,
    Write(Entry),
    TryWrite(Entry),
    TryTrash,
}

struct Sweep {
    entries: Vec<Entry>,
    busy: Vec<String>,
}

fn busy() -> Failure {
    Failure::new(Cause::Busy, "sign-in job busy")
}

impl Journal {
    /// The journal under a CCS root. It reads nothing, so it never meets another writer.
    pub fn open(root: &Path) -> Result<Self, Failure> {
        aac_files::registry::row("signin-jobs")?;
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

    fn on_job<T>(
        &self,
        job_id: &str,
        decision: impl FnOnce(Option<Entry>) -> Result<(T, Next), Failure>,
    ) -> Result<T, Failure> {
        if !valid_job_id(job_id) {
            return decision(None).map(|(answer, _)| answer);
        }
        let store = self.store(job_id)?;
        let (answer, next) = decision(held_entry(&store))?;
        match next {
            Next::Keep => {}
            Next::Write(entry) => write_entry(&store, &entry)?,
            Next::TryWrite(entry) => {
                let _ = write_entry(&store, &entry);
            }
            Next::TryTrash => {
                let _ = store.trash();
            }
        }
        Ok(answer)
    }

    fn sweep(&self, now_ms: i64) -> Result<Sweep, Failure> {
        let mut swept = Sweep {
            entries: Vec::new(),
            busy: Vec::new(),
        };
        let listing = match aac_files::read::entries(&self.root.join("signin-jobs"), LIST_CAP) {
            Ok(listing) => listing,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(swept),
            Err(error) => return Err(error.into()),
        };
        for item in listing.flatten() {
            let name = item.file_name();
            let Some(id) = name
                .to_str()
                .and_then(|name| name.strip_suffix(".json"))
                .filter(|id| valid_job_id(id))
            else {
                continue;
            };
            match self.on_job(id, |held| Ok(kept(&self.root, held, now_ms))) {
                Ok(entry) => swept.entries.extend(entry),
                Err(failure) if failure.cause == Cause::Busy => swept.busy.push(id.to_owned()),
                Err(_) => {}
            }
        }
        Ok(swept)
    }

    /// Journal a new job: its id, its first entry, and whether other running jobs allow it.
    pub fn begin(&self, entry: &Entry, now_ms: i64) -> Result<Begun, Failure> {
        let id = job_id_of(entry)?;
        aac_files::wait_while_busy(BUSY_WITHIN, || {
            let ledger = self.store("issued")?;
            let swept = self.sweep(now_ms)?;
            if !swept.busy.is_empty() {
                return Err(busy());
            }
            let running: Vec<&Entry> = swept
                .entries
                .iter()
                .filter(|job| job.surely_runs())
                .collect();
            if let Some(same) = running
                .iter()
                .find(|job| job.job["provider"] == entry.job["provider"])
            {
                return Ok(Begun::SameProvider(same.job["id"].clone()));
            }
            if running.len() >= MAX_RUNNING {
                return Ok(Begun::TooMany);
            }
            let mut ids = issued(&ledger);
            ids.retain(|issued| issued != id);
            ids.push(id.to_owned());
            let dropped = ids.len().saturating_sub(MAX_ISSUED_IDS);
            ids.drain(..dropped);
            let _ = ledger.write(json!({ "ids": ids }).to_string().as_bytes());
            let mut first = entry.clone();
            first.job = recovery_job(&entry.job);
            self.on_job(id, |_| Ok(((), Next::TryWrite(first))))?;
            Ok(Begun::Started)
        })
    }

    /// Write the owner's entry. The cancel flag and the discovered programs are monotonic: a
    /// write never clobbers a newer flag or mark another call recorded.
    pub fn record(&self, entry: &Entry) -> Result<(), Failure> {
        let id = job_id_of(entry)?;
        aac_files::wait_while_busy(BUSY_WITHIN, || {
            self.on_job(id, |held| {
                let mut merged = entry.clone();
                merged.job = recovery_job(&entry.job);
                if let Some(existing) = held {
                    merged.cancel_requested |= existing.cancel_requested;
                    merged.relay = merged.relay.or(existing.relay);
                    merged.cli = merged.cli.or(existing.cli);
                }
                Ok(((), Next::Write(merged)))
            })
        })
    }

    /// Name the CLI of a job for recovery, and leave everything else as the job wrote it.
    pub fn name_cli(&self, job_id: &str, cli: &ProcessMark) -> Result<(), Failure> {
        aac_files::wait_while_busy(BUSY_WITHIN, || {
            self.on_job(job_id, |held| {
                Ok(match held {
                    Some(mut entry) if entry.cli.is_none() => {
                        entry.cli = Some(cli.clone());
                        ((), Next::Write(entry))
                    }
                    _ => ((), Next::Keep),
                })
            })
        })
    }

    /// Ask for one entry once; a job another call holds is busy, never absent.
    pub fn glance(&self, job_id: &str) -> Result<Option<Entry>, Failure> {
        self.on_job(job_id, |held| Ok((held, Next::Keep)))
    }

    /// Read one entry. A damaged or absent file reads as absent.
    pub fn read(&self, job_id: &str) -> Result<Option<Entry>, Failure> {
        aac_files::wait_while_busy(BUSY_WITHIN, || self.glance(job_id))
    }

    /// `get`: the journaled job, null for an issued id past retention, or the restarted
    /// placeholder for an id this journal never issued.
    pub fn get(&self, job_id: &str, now_ms: i64) -> Result<Value, Failure> {
        aac_files::wait_while_busy(BUSY_WITHIN, || {
            let ledger = self.store("issued")?;
            let job = match self.on_job(job_id, |held| Ok(kept(&self.root, held, now_ms)))? {
                Some(entry) => entry.job,
                None if issued(&ledger).iter().any(|id| id == job_id) => Value::Null,
                None => restarted_placeholder(job_id, now_ms),
            };
            Ok(json!({ "job": job }))
        })
    }

    /// `list`: the running jobs, the ended ones the journal still holds, and the ids of the
    /// jobs another call held for the whole wait.
    pub fn list(&self, now_ms: i64) -> Result<Value, Failure> {
        let mut last = Err(busy());
        let waited = aac_files::wait_while_busy(BUSY_WITHIN, || {
            let swept = self.sweep(now_ms)?;
            let held = !swept.busy.is_empty();
            last = Ok(swept);
            if held { Err(busy()) } else { Ok(()) }
        });
        if let Err(failure) = waited
            && failure.cause != Cause::Busy
        {
            return Err(failure);
        }
        let Sweep { entries, busy } = last?;
        let (ended, running): (Vec<Entry>, Vec<Entry>) =
            entries.into_iter().partition(Entry::finished);
        let jobs = |entries: Vec<Entry>| -> Vec<Value> {
            entries.into_iter().map(|entry| entry.job).collect()
        };
        Ok(json!({ "jobs": jobs(running), "ended": jobs(ended), "busy": busy }))
    }

    /// Set the cancel flag the owning session polls, waiting up to five seconds for the job.
    pub fn request_cancel(&self, job_id: &str) -> Result<Option<Entry>, Failure> {
        aac_files::wait_while_busy(CANCEL_WITHIN, || {
            self.on_job(job_id, |held| {
                Ok(match held {
                    Some(mut entry) if !entry.finished() => {
                        entry.cancel_requested = true;
                        (Some(entry.clone()), Next::Write(entry))
                    }
                    other => (other, Next::Keep),
                })
            })
        })
    }

    /// Close a record this computer cannot tell apart from another program, so the page stops
    /// saying it waits. No program is signalled and the job says so. A job that ended meanwhile
    /// keeps its end.
    pub fn close_unended(&self, job_id: &str, now_ms: i64) -> Result<Value, Failure> {
        aac_files::wait_while_busy(BUSY_WITHIN, || {
            self.on_job(job_id, |held| {
                Ok(match held {
                    Some(mut entry) if !entry.finished() => {
                        end(
                            &mut entry,
                            State::Cancelled,
                            Some(ErrorCode::EndUnconfirmed),
                            now_ms,
                        );
                        entry.cancel_requested = true;
                        (
                            json!({ "cancelled": true, "job": entry.job.clone() }),
                            Next::Write(entry),
                        )
                    }
                    other => (
                        json!({ "cancelled": false, "job": other.map(|entry| entry.job) }),
                        Next::Keep,
                    ),
                })
            })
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
        aac_files::wait_while_busy(BUSY_WITHIN, || {
            self.on_job(job_id, |held| {
                let refused = |why| Err(Failure::new(Cause::Refused, why));
                let Some(mut entry) = held else {
                    return refused("unknown sign-in job");
                };
                if !entry.install_pending || entry.finished() {
                    return refused("sign-in job is not installing");
                }
                if !state.finished() {
                    return refused("invalid settle state");
                }
                end(&mut entry, state, error, now_ms);
                entry.job["result"] = result.clone().unwrap_or(Value::Null);
                let answer = json!({ "job": entry.job.clone() });
                entry.job = recovery_job(&entry.job);
                Ok((answer, Next::Write(entry)))
            })
        })
    }
}

fn job_id_of(entry: &Entry) -> Result<&str, Failure> {
    entry.job["id"]
        .as_str()
        .filter(|id| valid_job_id(id))
        .ok_or_else(|| Failure::new(Cause::Refused, "invalid journal job id"))
}

fn issued(ledger: &aac_files::OwnedStore) -> Vec<String> {
    ledger
        .read()
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|mut value| serde_json::from_value(value["ids"].take()).ok())
        .unwrap_or_default()
}

fn write_entry(store: &aac_files::OwnedStore, entry: &Entry) -> Result<(), Failure> {
    let bytes = serde_json::to_vec(entry)
        .map_err(|_| Failure::new(Cause::Bug, "journal encoding failed"))?;
    store.write(&bytes)
}

fn end(entry: &mut Entry, state: State, error: Option<ErrorCode>, now_ms: i64) {
    entry.job["state"] = json!(state.word());
    entry.job["verification"] = Value::Null;
    entry.job["error"] = error
        .map(|code| json!({"code": code.word(), "message": code.message()}))
        .unwrap_or(Value::Null);
    entry.job["updatedAt"] = json!(crate::signin_session::jobs::iso(now_ms));
    entry.finished_at = Some(now_ms);
    entry.install_pending = false;
}

fn kept(root: &Path, held: Option<Entry>, now_ms: i64) -> (Option<Entry>, Next) {
    let Some(mut entry) = held else {
        return (None, Next::Keep);
    };
    if let Some(finished_at) = entry.finished_at {
        return if now_ms - finished_at >= RETENTION_MS {
            (None, Next::TryTrash)
        } else {
            (Some(entry), Next::Keep)
        };
    }
    if entry.holder() != Whereabouts::NotTheProgram {
        return (Some(entry), Next::Keep);
    }
    kill_stray(root, &entry);
    if entry.cancel_requested {
        end(&mut entry, State::Cancelled, None, now_ms);
    } else {
        end(
            &mut entry,
            State::Failed,
            Some(ErrorCode::ServerRestarted),
            now_ms,
        );
    }
    (Some(entry.clone()), Next::TryWrite(entry))
}

fn held_entry(store: &aac_files::OwnedStore) -> Option<Entry> {
    let bytes = store.read().ok()?;
    let mut entry: Entry = serde_json::from_slice(&bytes).ok()?;
    let unprojected =
        entry.job["verification"] != Value::Null || entry.job["result"]["email"].as_str().is_some();
    entry.job = recovery_job(&entry.job);
    if unprojected {
        let _ = write_entry(store, &entry);
    }
    Some(entry)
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
        journal
            .begin(&entry(id, "starting", std::process::id(), None), now)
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
        assert!(journal.read(id).unwrap().is_none());
        write_private(&file, &legacy_entry(id, now - RETENTION_MS));

        let entry = journal.read(id).unwrap().unwrap();
        assert_eq!(entry.job["verification"], Value::Null);
        assert_eq!(entry.job["result"]["email"], Value::Null);
        assert_eq!(entry.job["result"]["accountId"], "codex:work");
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains("ABCD-EFGH") && !text.contains("person@example.test"));

        write_private(&file, &legacy_entry(id, now - RETENTION_MS));
        journal.list(now).unwrap();
        assert!(!file.exists());
        let mut remaining = Vec::new();
        files_under(&dir.path().join("signin-jobs"), &mut remaining);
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
        let flag = journal.read(id).unwrap().unwrap().cancel_requested;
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
        assert!(journal.read(id).unwrap().unwrap().cancel_requested);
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
        (answer, journal.read(id).unwrap().unwrap())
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
        let after = journal.read(id).unwrap().unwrap();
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
        assert_eq!(
            answer
                .expect_err("a job still held is busy, never gone")
                .cause,
            Cause::Busy
        );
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
        assert_eq!(journal.read(id).unwrap().unwrap().job["state"], "verifying");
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
        let entry = entry
            .unwrap()
            .expect("a read waits for a brief hold and then reads");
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
        assert!(journal.read(id).unwrap().unwrap().cancel_requested);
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
            assert!(journal.read(&id).unwrap().is_none());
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

    const R3_NOW: i64 = 1_763_424_000_000;
    const R3_ID: &str = "job_0123456789abcdef";
    const R3_OTHER: &str = "job_1123456789abcdef";
    const HALF_A_SECOND: std::time::Duration = std::time::Duration::from_millis(900);

    fn r3_running(id: &str) -> Entry {
        entry(id, "waiting", std::process::id(), None)
    }

    fn r3_held_for(root: &Path, name: &str, millis: u64) -> std::thread::JoinHandle<()> {
        let held = rev2_held(root, name);
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(millis));
            drop(held);
        })
    }

    fn r3_beside_a_long_hold<T>(ask: impl FnOnce(&Journal) -> T) -> (T, std::time::Duration) {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        journal.record(&r3_running(R3_ID)).unwrap();
        journal.record(&r3_running(R3_OTHER)).unwrap();
        let release = r3_held_for(dir.path(), R3_ID, 2000);
        let started = std::time::Instant::now();
        let answer = ask(&journal);
        let waited = started.elapsed();
        release.join().unwrap();
        (answer, waited)
    }

    fn r3_cancel_with(name: &str) {
        let dir = private_dir();
        Journal::open(dir.path())
            .unwrap()
            .record(&r3_running(R3_ID))
            .unwrap();
        let release = r3_held_for(dir.path(), name, 200);
        let answer =
            crate::signin_session::verb::one_shot(crate::signin_session::verb::Action::Cancel {
                job_id: R3_ID.into(),
                ccs: dir.path().to_path_buf(),
            });
        release.join().unwrap();
        assert!(
            answer
                .as_ref()
                .is_ok_and(|value| value["cancelled"] == true),
            "{answer:?}"
        );
    }

    #[test]
    fn r3_a_cancel_waits_for_a_held_ledger() {
        r3_cancel_with("issued");
    }

    #[test]
    fn r3_neighbour_a_cancel_waits_for_a_held_job() {
        r3_cancel_with(R3_ID);
    }

    fn r3_get_of_a_pruned_job(hold: Option<u64>) -> Result<Value, Failure> {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        journal.begin(&r3_running(R3_ID), R3_NOW).unwrap();
        journal
            .record(&entry(R3_ID, "succeeded", 1, Some(R3_NOW - RETENTION_MS)))
            .unwrap();
        journal.list(R3_NOW).unwrap();
        let release = hold.map(|millis| r3_held_for(dir.path(), "issued", millis));
        let answer = journal.get(R3_ID, R3_NOW);
        if let Some(release) = release {
            release.join().unwrap();
        }
        answer
    }

    #[test]
    fn r3_a_pruned_job_beside_a_held_ledger_is_not_restarted() {
        assert_eq!(
            r3_get_of_a_pruned_job(Some(200)).unwrap()["job"],
            Value::Null
        );
        assert_eq!(
            r3_get_of_a_pruned_job(Some(1500)).unwrap_err().cause,
            Cause::Busy
        );
    }

    #[test]
    fn r3_neighbour_a_pruned_job_beside_a_free_ledger_is_null() {
        assert_eq!(r3_get_of_a_pruned_job(None).unwrap()["job"], Value::Null);
    }

    #[test]
    fn r3_a_get_waits_its_half_second_once() {
        let (answer, waited) = r3_beside_a_long_hold(|journal| journal.get(R3_ID, R3_NOW));
        assert_eq!(answer.unwrap_err().cause, Cause::Busy);
        assert!(waited < HALF_A_SECOND, "{waited:?}");
    }

    #[test]
    fn r3_neighbour_a_get_of_another_job_does_not_wait() {
        let (answer, waited) = r3_beside_a_long_hold(|journal| journal.get(R3_OTHER, R3_NOW));
        assert_eq!(answer.unwrap()["job"]["state"], "waiting");
        assert!(waited < std::time::Duration::from_millis(400), "{waited:?}");
    }

    #[test]
    fn r3_a_list_names_the_job_it_could_not_read() {
        let (answer, waited) = r3_beside_a_long_hold(|journal| journal.list(R3_NOW));
        let listed = answer.unwrap();
        assert_eq!(listed["busy"], json!([R3_ID]), "{listed}");
        assert_eq!(listed["jobs"][0]["id"], R3_OTHER, "{listed}");
        assert!(waited < HALF_A_SECOND, "{waited:?}");
    }

    #[test]
    fn r3_neighbour_a_list_of_free_jobs_names_none_busy() {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        assert_eq!(
            journal.list(R3_NOW).unwrap(),
            json!({"jobs":[],"ended":[],"busy":[]})
        );
        journal.record(&r3_running(R3_ID)).unwrap();
        let listed = journal.list(R3_NOW).unwrap();
        assert_eq!(listed["busy"], json!([]), "{listed}");
        assert_eq!(listed["jobs"].as_array().unwrap().len(), 1, "{listed}");
    }

    #[test]
    fn r3_a_glance_does_not_wait() {
        let (answer, waited) = r3_beside_a_long_hold(|journal| journal.glance(R3_ID));
        assert_eq!(answer.unwrap_err().cause, Cause::Busy);
        assert!(waited < std::time::Duration::from_millis(400), "{waited:?}");
    }

    fn r3_new_muse_job() -> Entry {
        let mut new = r3_running("job_2123456789abcdef");
        new.job["provider"] = json!("muse");
        new
    }

    #[test]
    fn r3_a_start_beside_a_held_job_is_busy() {
        let (answer, waited) =
            r3_beside_a_long_hold(|journal| journal.begin(&r3_new_muse_job(), R3_NOW));
        assert_eq!(answer.unwrap_err().cause, Cause::Busy);
        assert!(waited < HALF_A_SECOND, "{waited:?}");
    }

    #[test]
    #[cfg(unix)]
    fn r3_neighbour_a_start_beside_free_jobs_counts_them() {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        journal.record(&r3_running(R3_ID)).unwrap();
        let mut same = r3_running(R3_OTHER);
        assert!(matches!(
            journal.begin(&same, R3_NOW),
            Ok(Begun::SameProvider(id)) if id == R3_ID
        ));
        assert!(matches!(
            journal.begin(&r3_new_muse_job(), R3_NOW),
            Ok(Begun::Started)
        ));
        same.job["provider"] = json!("antigravity");
        journal.record(&same).unwrap();
        let mut fourth = r3_running("job_3123456789abcdef");
        fourth.job["provider"] = json!("another");
        assert!(matches!(journal.begin(&fourth, R3_NOW), Ok(Begun::TooMany)));
        assert!(journal.read("job_3123456789abcdef").unwrap().is_none());
    }

    #[test]
    fn r3_naming_the_tool_keeps_the_end_the_job_wrote() {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        journal
            .record(&entry(R3_ID, "cancelled", 1, Some(R3_NOW)))
            .unwrap();
        journal
            .name_cli(R3_ID, &ProcessMark::of(std::process::id()))
            .unwrap();
        let after = journal.read(R3_ID).unwrap().unwrap();
        assert!(after.finished() && after.cli.is_some(), "{after:?}");
        assert_eq!(after.job["state"], "cancelled");
    }

    #[cfg(unix)]
    fn r3_recover_while(finishing: &str, other: &str, before: bool) -> Value {
        let dir = private_dir();
        let journal = Journal::open(dir.path()).unwrap();
        let mut owner = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        journal
            .record(&entry(finishing, "waiting", owner.id(), None))
            .unwrap();
        journal.record(&r3_running(other)).unwrap();
        let mut finish = || {
            journal
                .record(&entry(finishing, "succeeded", owner.id(), Some(R3_NOW)))
                .unwrap();
            owner.kill().unwrap();
            owner.wait().unwrap();
        };
        if before {
            finish();
            journal.list(R3_NOW).unwrap();
        } else {
            let release = r3_held_for(dir.path(), other, 300);
            std::thread::scope(|scope| {
                scope.spawn(|| journal.list(R3_NOW).unwrap());
                std::thread::sleep(std::time::Duration::from_millis(120));
                finish();
            });
            release.join().unwrap();
        }
        journal.read(finishing).unwrap().unwrap().job["state"].clone()
    }

    #[test]
    #[cfg(unix)]
    fn r3_a_recover_keeps_the_end_a_job_wrote_meanwhile() {
        assert_eq!(r3_recover_while(R3_ID, R3_OTHER, false), "succeeded");
        assert_eq!(r3_recover_while(R3_OTHER, R3_ID, false), "succeeded");
    }

    #[test]
    #[cfg(unix)]
    fn r3_neighbour_a_recover_keeps_the_end_a_job_wrote_before() {
        assert_eq!(r3_recover_while(R3_ID, R3_OTHER, true), "succeeded");
        assert_eq!(r3_recover_while(R3_OTHER, R3_ID, true), "succeeded");
    }

    const R3_ROOT: &str = "AAC_JOURNAL_ROUND_ROOT";
    const R3_ROUND: &str = "AAC_JOURNAL_ROUND_ID";

    fn r3_the_job_of_one_round(root: &Path, id: &str) {
        let journal = Journal::open(root).unwrap();
        let now = crate::signin_session::verb::now_ms();
        let mut job = r3_running(id);
        assert!(matches!(journal.begin(&job, now), Ok(Begun::Started)));
        let asked = std::thread::spawn(|| std::io::stdin().read_line(&mut String::new()));
        while !asked.is_finished() {
            journal.record(&job).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        job.job["state"] = json!("succeeded");
        job.finished_at = Some(now);
        journal.record(&job).unwrap();
    }

    #[test]
    fn r3_two_processes_at_one_journal_lose_no_end() {
        if let (Some(root), Ok(id)) = (std::env::var_os(R3_ROOT), std::env::var(R3_ROUND)) {
            r3_the_job_of_one_round(Path::new(&root), &id);
            return;
        }
        let (mut asked, mut busy) = (0, 0);
        let mut dir = private_dir();
        for round in 0..200 {
            let jobs_before = round % 10;
            if jobs_before == 0 {
                dir = private_dir();
            }
            let journal = Journal::open(dir.path()).unwrap();
            let id = format!("job_{round:016x}");
            let mut job = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "signin_session::journal::tests::r3_two_processes_at_one_journal_lose_no_end",
                    "--nocapture",
                ])
                .env(R3_ROOT, dir.path())
                .env(R3_ROUND, &id)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap();
            let mut go_on = job.stdin.take();
            let mut asked_of_this_one = 0;
            let mut seen = false;
            let mut over = false;
            while !over {
                over = job.try_wait().unwrap().is_some();
                let now = crate::signin_session::verb::now_ms();
                if !seen {
                    seen = matches!(journal.glance(&id), Ok(Some(_)));
                    std::thread::sleep(std::time::Duration::from_millis(1));
                    continue;
                }
                if round % 2 == 0 && asked_of_this_one == 0 {
                    journal.request_cancel(&id).unwrap();
                }
                asked += 1;
                asked_of_this_one += 1;
                if asked_of_this_one == 3 {
                    drop(go_on.take());
                }
                match journal.get(&id, now) {
                    Ok(value) => assert!(
                        matches!(
                            value["job"]["state"].as_str(),
                            Some("waiting" | "succeeded")
                        ),
                        "round {round}: {value}"
                    ),
                    Err(failure) => {
                        assert_eq!(failure.cause, Cause::Busy, "round {round}: {failure:?}");
                        busy += 1;
                    }
                }
                let listed = journal.list(now).unwrap();
                assert!(
                    listed["jobs"].as_array().unwrap().len()
                        + listed["ended"].as_array().unwrap().len()
                        + listed["busy"].as_array().unwrap().len()
                        > jobs_before,
                    "round {round}: a job is missing: {listed}"
                );
            }
            let ended = job.wait().unwrap();
            assert!(ended.success(), "round {round}: {ended}");
            assert_eq!(
                journal
                    .get(&id, crate::signin_session::verb::now_ms())
                    .unwrap()["job"]["state"],
                "succeeded",
                "round {round}"
            );
        }
        println!("R3DATA 200 rounds: asked {asked} times, busy {busy}");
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
                assert_eq!(journal.get(id, now).unwrap()["job"]["state"], "failed");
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
    fn a_bystander_with_a_child_of_its_own(_root: &Path) -> (u32, u32, std::process::Child) {
        use std::os::unix::process::CommandExt;
        let mut program = std::process::Command::new("/bin/bash")
            .arg("-c")
            .arg("set -m; sleep 60 & echo $!; wait")
            .process_group(0)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("a program of another tool");
        let relay = program.id();
        let mut spoken = String::new();
        std::io::BufRead::read_line(
            &mut std::io::BufReader::new(program.stdout.take().expect("the bystander's child")),
            &mut spoken,
        )
        .expect("the bystander's child");
        let child = spoken.trim().parse::<u32>().expect("the bystander's child");
        (relay, child, program)
    }

    #[cfg(target_os = "linux")]
    fn end_the_test_programs(child: u32, relay: u32, program: &mut std::process::Child) {
        crate::signin_session::process::signal_group(child, nix::sys::signal::Signal::SIGKILL);
        crate::signin_session::process::signal_group(relay, nix::sys::signal::Signal::SIGKILL);
        let _ = program.wait();
    }
}
