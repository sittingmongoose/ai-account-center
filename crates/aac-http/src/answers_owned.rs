//! G16b: the owner's answer store in the service. With the owned Status group on, this process
//! holds `<ccs>/status/answers.lock` and is the store's only writer (crates/aac-status
//! `answers_engine`, the TS `StatusAnswers` ported whole): it runs the 60 s retry pass the TS
//! timer ran (`status-service.ts` `start()`), and records each send the front door forwards as
//! `PUT /internal/status/answers`. The front door keeps request admission and reads the history
//! back from the journal as any other
//! process does. Rings go out with the engine unlocked, as the TS ring ran outside its queue.
//!
//! The front door hands answers to its own TS store, for the rest of its process, the first time a
//! forward cannot reach this service; it then takes the lock over once this process is gone.

use aac_status::answer_delivery::RingResult;
use aac_status::answers_engine::{
    AnswerHost, AnswersEngine, Budget, CardRead, Prepared, RingClaim, Timing, closing_card_versions,
};
use aac_status::produce::answers_feed::{AnswersFeed, merge_shared};
use aac_status::share::NodeFs;
use aac_status::share::reports::{AgentReportsReader, Limits};
use serde_json::{Value as Json, json};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The retry cadence (`COLLECT_EVERY_MS`).
pub(crate) const RETRY_EVERY_MS: u64 = 60_000;
/// The largest send body the front door forwards (its own JSON body limit is smaller).
pub(crate) const SEND_CAP: usize = 2 * 1024 * 1024;

/// The service's host: a fresh card read on the share within its limit, pm-mail rings, the
/// system clock and random ids.
struct ServiceHost {
    reports_root: PathBuf,
}

impl AnswerHost for ServiceHost {
    fn read_card(&mut self, card_id: &str, limit: Duration) -> CardRead {
        let root = self.reports_root.clone();
        let id = card_id.to_owned();
        let (tx, rx) = std::sync::mpsc::channel();
        // A hung share keeps its thread; the send goes on without it, as the TS deadline did.
        std::thread::spawn(move || {
            let reader = AgentReportsReader::new(root, Limits::default());
            let _ = tx.send(reader.read_card_now(&NodeFs, &id));
        });
        match rx.recv_timeout(limit) {
            Ok(Ok(Some((doc, sha256)))) => CardRead::Card { doc, sha256 },
            Ok(Ok(None)) => CardRead::Absent,
            Ok(Err(_)) => CardRead::Failed,
            Err(_) => CardRead::TimedOut,
        }
    }

    fn ring(&mut self, to: &str, subject: &str, body: &str, timeout: Duration) -> RingResult {
        ring_with(
            crate::dashboard_host::this_computer(),
            to,
            subject,
            body,
            timeout.min(Duration::from_secs(30)),
            local_pm_mail_ring,
            pm_mail_ring_over_ssh,
        )
    }
}

fn local_pm_mail_ring(to: &str, subject: &str, body: &str, timeout: Duration) -> RingResult {
    let bin = aac_status::answer_delivery::find_pm_mail(std::env::var_os("PATH").as_deref());
    aac_status::answer_delivery::pm_mail_ring(&bin, to, subject, body, timeout)
}

fn doorbell_ssh_alias(here: Option<&str>) -> Option<&'static str> {
    if here.is_some() {
        return None;
    }
    aac_status::computers::computer("vm")?["sshAlias"].as_str()
}

fn ring_with<LF, SF>(
    here: Option<&str>,
    to: &str,
    subject: &str,
    body: &str,
    timeout: Duration,
    local_ring: LF,
    ssh_ring: SF,
) -> RingResult
where
    LF: FnOnce(&str, &str, &str, Duration) -> RingResult,
    SF: FnOnce(&str, &str, &str, &str, Duration) -> RingResult,
{
    if let Some(alias) = doorbell_ssh_alias(here) {
        ssh_ring(alias, to, subject, body, timeout)
    } else {
        local_ring(to, subject, body, timeout)
    }
}

fn posix_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn pm_mail_ring_over_ssh(
    alias: &str,
    to: &str,
    subject: &str,
    body: &str,
    timeout: Duration,
) -> RingResult {
    pm_mail_ring_over_ssh_with(
        std::path::Path::new("ssh"),
        alias,
        to,
        subject,
        body,
        timeout,
    )
}

fn pm_mail_ring_over_ssh_with(
    ssh_program: &std::path::Path,
    alias: &str,
    to: &str,
    subject: &str,
    body: &str,
    timeout: Duration,
) -> RingResult {
    use std::io::{Read as _, Write as _};
    use std::process::{Command, Stdio};
    use std::time::Instant;

    let failure = |detail: &str| RingResult {
        ok: false,
        detail: detail.to_owned(),
    };
    if !aac_status::validate::is_pm_mail_name(Some(&Json::String(to.to_owned())))
        || subject.contains('\0')
    {
        return failure("pm-mail failed.");
    }
    let remote_cmd = format!(
        "env -u CLAUDE_CODE_SESSION_ID -u T3CODE_THREAD_ID /mnt/Cursor/Inbox/pm-mail --as {} send {} {}",
        posix_single_quote(aac_status::answer_delivery::DOORBELL_SENDER),
        posix_single_quote(to),
        posix_single_quote(subject),
    );
    let argv = crate::status_run::ssh_argv(alias, &remote_cmd, Some((5, 2)));
    let mut command = Command::new(ssh_program);
    command
        .args(&argv)
        .env_clear()
        .envs(crate::status_run::child_env())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return failure("ssh is not installed here.");
        }
        Err(_) => return failure("pm-mail failed."),
    };
    if let Some(mut stdin) = child.stdin.take() {
        let body = body.as_bytes().to_vec();
        std::thread::spawn(move || {
            let _ = stdin.write_all(&body);
        });
    }
    let drain = |pipe: Option<Box<dyn std::io::Read + std::marker::Send>>| {
        pipe.map(|mut p| {
            std::thread::spawn(move || {
                let mut sink = Vec::new();
                let _ = (&mut p).take(64 * 1024 + 1).read_to_end(&mut sink);
            })
        })
    };
    let _out = drain(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn std::io::Read + std::marker::Send>),
    );
    let _err = drain(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn std::io::Read + std::marker::Send>),
    );
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return if status.success() {
                    RingResult {
                        ok: true,
                        detail: format!("Rang {to} through pm-mail."),
                    }
                } else {
                    failure("pm-mail failed.")
                };
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return failure("pm-mail did not answer in time.");
            }
            Err(_) => return failure("pm-mail failed."),
        }
    }
}

pub(crate) struct AnswersOwned {
    engine: Mutex<AnswersEngine>,
    /// Rings run on a fresh host so the engine stays unlocked meanwhile.
    ring_host: Mutex<ServiceHost>,
}

fn lock(engine: &Mutex<AnswersEngine>) -> std::sync::MutexGuard<'_, AnswersEngine> {
    engine.lock().unwrap_or_else(|p| p.into_inner())
}

impl AnswersOwned {
    pub(crate) fn new(ccs_dir: PathBuf, reports_root: PathBuf) -> Arc<Self> {
        let store = ccs_dir.join("status");
        Arc::new(Self {
            engine: Mutex::new(AnswersEngine::new(
                store,
                reports_root.clone(),
                Timing::default(),
                Box::new(ServiceHost {
                    reports_root: reports_root.clone(),
                }),
            )),
            ring_host: Mutex::new(ServiceHost { reports_root }),
        })
    }

    /// One ring pass over a claim, the engine unlocked across each ring.
    fn ring(&self, claim: RingClaim, budget: Option<&Budget>) {
        for group in &claim.groups {
            if budget.is_some_and(|b| b.left() == 0) {
                break;
            }
            let ring = match lock(&self.engine).prepare_ring(group) {
                Prepared::Ring(ring) => ring,
                Prepared::Nothing => continue,
                Prepared::NotOwner => break,
            };
            let result: RingResult = {
                let mut host = self.ring_host.lock().unwrap_or_else(|p| p.into_inner());
                host.ring(&ring.to, &ring.subject, &ring.body, ring.timeout)
            };
            lock(&self.engine).finish_ring(&ring, &result);
        }
        lock(&self.engine).release_rings(claim);
    }

    /// `retryPending` on the blocking pool.
    fn retry_blocking(&self) {
        let Some((budget, rings)) = lock(&self.engine).begin_retry() else {
            return;
        };
        let claim = lock(&self.engine).claim_rings(&rings);
        self.ring(claim, Some(&budget));
        lock(&self.engine).end_retry();
    }

    /// `submitSet` for one forwarded send: the per-entry results, then (after the reply) one
    /// ring per asker. The body is `{entries, device, clientSendId}`.
    pub(crate) async fn submit(self: &Arc<Self>, body: &[u8]) -> Result<Json, &'static str> {
        let request: Json = serde_json::from_slice(body).map_err(|_| "shape")?;
        let entries = request
            .get("entries")
            .and_then(Json::as_array)
            .cloned()
            .ok_or("shape")?;
        let device = request
            .get("device")
            .and_then(Json::as_str)
            .ok_or("shape")?
            .to_owned();
        let client = match request.get("clientSendId") {
            None | Some(Json::Null) => None,
            Some(Json::String(id)) => Some(id.clone()),
            Some(_) => return Err("shape"),
        };
        let owner = Arc::clone(self);
        // Never cancelled once started: a record is a write.
        let (results, claim) = tokio::task::spawn_blocking(move || {
            let mut engine = lock(&owner.engine);
            let submitted = engine.submit_set(&entries, &device, client.as_deref());
            match submitted {
                Ok(submitted) => {
                    // The claim passes to the ring in one step, as `submitSet`'s `finally` does.
                    let claim = engine.claim_rings(&submitted.recorded);
                    Ok((submitted.results, claim))
                }
                Err(_) => Err("failed"),
            }
        })
        .await
        .map_err(|_| "failed")??;
        let owner = Arc::clone(self);
        tokio::task::spawn_blocking(move || owner.ring(claim, None));
        Ok(json!({ "results": results }))
    }

    /// G16c: the feed's answer history. The cards' shared copies are scanned into the store first
    /// (`scanSharedAnswers`), then the journal's records and the verified share copies are merged
    /// (`mergeSharedAnswers`), the sends with them and the share map pruned to the open cards.
    /// Non-open cards pass lightweight 3-field stubs (`id`, `seq`, `state`) so closed card docs
    /// are never deserialized.
    pub(crate) fn feed(
        &self,
        cards: &[Arc<crate::compact_share::reports::CompactSeenReport>],
    ) -> AnswersFeed {
        use crate::compact_share::reports::CardState;
        let mut engine = lock(&self.engine);
        let history = engine.list().map(|entries| entries.to_vec());
        let sends = engine.send_list();
        let closed = history
            .as_ref()
            .map(|entries| closing_card_versions(entries))
            .unwrap_or_default();
        let owned_versions: Vec<(Json, String)> = cards
            .iter()
            .filter_map(|row| {
                let card = row.card()?;
                let doc = if card.state == CardState::Open {
                    card.to_json()
                } else {
                    json!({
                        "id": card.id.as_ref(),
                        "seq": card.seq,
                        "state": card.state.as_str(),
                    })
                };
                Some((doc, row.sha256.to_hex_string()))
            })
            .collect();
        let versions: Vec<(&Json, &str)> = owned_versions
            .iter()
            .map(|(doc, sha)| (doc, sha.as_str()))
            .collect();
        engine.scan_shared_answers(&versions, &closed);
        let shared = engine.shared_answers_for(&versions);
        engine.prune_shared_answers(&versions);
        match (history, sends) {
            (Ok(history), Ok(sends)) => AnswersFeed {
                answers: merge_shared(&history, &shared),
                sends,
                problem: None,
            },
            _ => AnswersFeed::unavailable(shared),
        }
    }

    /// The exit hook: pending completions and void lines, then the lock.
    pub(crate) fn close(&self) {
        lock(&self.engine).flush_completions();
        aac_status::writer_lock::release_writer_locks();
    }

    #[cfg(test)]
    pub(crate) fn lock_engine_for_test(&self) -> std::sync::MutexGuard<'_, AnswersEngine> {
        lock(&self.engine)
    }
}

/// The retry timer: at once, then every minute, single-flight.
pub(crate) async fn jobs(owner: Arc<AnswersOwned>, stop: Arc<AtomicBool>) {
    loop {
        if stop.load(Ordering::Acquire) {
            return;
        }
        let pass = Arc::clone(&owner);
        let _ = tokio::task::spawn_blocking(move || pass.retry_blocking()).await;
        tokio::time::sleep(Duration::from_millis(RETRY_EVERY_MS)).await;
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn card(root: &std::path::Path) -> (String, String) {
        let doc = json!({
            "schema": "agent-reports/card@1", "id": "vm.lead--Q1", "writer": "vm.lead", "seq": 1,
            "writtenAt": "2026-11-19T06:00:00.000Z", "project": "proj", "stream": "S", "askedBy": "lead",
            "replyTo": {"pmMail": null, "t3Thread": null}, "state": "open", "label": "S-Q1",
            "title": "Question Q1", "now": "Plain words.", "nowAsOf": null, "oldAnswer": null,
            "whatChanged": null,
            "options": [
                {"key": "A", "label": "First", "gets": "Simple", "costs": null, "media": [], "sections": []},
                {"key": "B", "label": "Second", "gets": null, "costs": "More work", "media": [], "sections": []}
            ],
            "recommendation": {"key": "A", "why": "Simpler."}, "multiple": false, "urgency": "today",
            "blocks": null
        });
        let text = format!("{}\n", serde_json::to_string_pretty(&doc).unwrap());
        let dir = root.join("v1/writers/vm.lead/cards");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("vm.lead--Q1.json"), &text).unwrap();
        let sha: String = {
            use sha2::Digest;
            sha2::Sha256::digest(text.as_bytes())
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect()
        };
        ("vm.lead--Q1".into(), sha)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_forwarded_send_is_recorded_shared_and_the_lock_released_at_close() {
        let scratch = tempfile::tempdir().unwrap();
        let ccs = scratch.path().join("ccs");
        let root = scratch.path().join("reports");
        let (id, sha) = card(&root);
        let owner = AnswersOwned::new(ccs.clone(), root.clone());
        let entry =
            json!({"cardId": id, "cardSeq": 1, "cardSha256": sha, "choice": ["B"], "via": "deck"});
        let body =
            json!({"entries": [entry, {"cardId": "x"}], "device": "Mac", "clientSendId": null});
        let reply = owner.submit(body.to_string().as_bytes()).await.unwrap();
        let results = reply["results"].as_array().unwrap();
        assert_eq!(results[0]["outcome"], "recorded");
        assert_eq!(results[1]["code"], "invalid_entry");
        assert_eq!(
            owner.submit(b"{\"entries\":[]}").await.unwrap_err(),
            "shape"
        );
        // The ring pass (no pm-mail name: a skip, never a ring) runs after the reply.
        tokio::time::sleep(Duration::from_millis(200)).await;
        let journal = std::fs::read_to_string(ccs.join("status/answers.jsonl")).unwrap();
        for line in [
            r#""type":"answer""#,
            r#""type":"send""#,
            r#""step":"share","state":"done""#,
            r#""step":"summary","state":"done""#,
            r#""step":"doorbell","state":"skipped""#,
        ] {
            assert!(journal.contains(line), "{line} in {journal}");
        }
        assert!(root.join("v1/answers/vm.lead--Q1.json").is_file());
        let lock = std::fs::read_to_string(ccs.join("status/answers.lock")).unwrap();
        assert!(lock.contains(&format!("\"pid\":{}", std::process::id())));
        let pass = Arc::clone(&owner);
        tokio::task::spawn_blocking(move || pass.retry_blocking())
            .await
            .unwrap();
        owner.close();
        assert!(!ccs.join("status/answers.lock").exists());
    }

    #[test]
    fn container_doorbell_routes_over_ubuntu_vm_ssh_while_local_host_stays_local() {
        let mut local_calls = 0usize;
        let mut ssh_calls: Vec<(String, String, String, String)> = Vec::new();
        let none_result = ring_with(
            crate::dashboard_host::resolve(Some("none"), "linux"),
            "thinspec-fix",
            "Answer on TS-Q1",
            "Choice: A\n",
            Duration::from_secs(10),
            |_, _, _, _| {
                local_calls += 1;
                RingResult {
                    ok: false,
                    detail: "pm-mail failed.".to_owned(),
                }
            },
            |alias, to, subject, body, _| {
                ssh_calls.push((
                    alias.to_owned(),
                    to.to_owned(),
                    subject.to_owned(),
                    body.to_owned(),
                ));
                RingResult {
                    ok: true,
                    detail: format!("Rang {to} through pm-mail."),
                }
            },
        );
        assert!(none_result.ok, "{none_result:?}");
        assert_eq!(local_calls, 0);
        assert_eq!(
            ssh_calls,
            vec![(
                "ubuntu-vm".to_owned(),
                "thinspec-fix".to_owned(),
                "Answer on TS-Q1".to_owned(),
                "Choice: A\n".to_owned(),
            )]
        );

        let mut local_calls2 = 0usize;
        let mut ssh_calls2 = 0usize;
        let vm_result = ring_with(
            crate::dashboard_host::resolve(None, "linux"),
            "thinspec-fix",
            "Answer on TS-Q1",
            "Choice: A\n",
            Duration::from_secs(10),
            |to, _, _, _| {
                local_calls2 += 1;
                RingResult {
                    ok: true,
                    detail: format!("Rang {to} through pm-mail."),
                }
            },
            |_, _, _, _, _| {
                ssh_calls2 += 1;
                RingResult {
                    ok: false,
                    detail: "should not ring via ssh locally".to_owned(),
                }
            },
        );
        assert!(vm_result.ok);
        assert_eq!(local_calls2, 1);
        assert_eq!(ssh_calls2, 0);
    }

    #[cfg(unix)]
    #[test]
    fn pm_mail_ring_over_ssh_quotes_arguments_passes_body_on_stdin_and_rejects_bad_names() {
        use std::os::unix::fs::PermissionsExt;

        let temp = tempfile::tempdir().unwrap();
        let fake_ssh = temp.path().join("fake-ssh");
        let args_out = temp.path().join("args.txt");
        let stdin_out = temp.path().join("stdin.txt");
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\ncat > '{}'\nexit 0\n",
            args_out.display(),
            stdin_out.display()
        );
        std::fs::write(&fake_ssh, script).unwrap();
        let mut perms = std::fs::metadata(&fake_ssh).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&fake_ssh, perms).unwrap();

        let res = pm_mail_ring_over_ssh_with(
            &fake_ssh,
            "ubuntu-vm",
            "thinspec-fix",
            "Answer on 'TS-Q1' $(id)",
            "Choice: A\nNote: ship it\n",
            Duration::from_secs(5),
        );
        assert!(res.ok, "{res:?}");
        assert_eq!(res.detail, "Rang thinspec-fix through pm-mail.");

        let args = std::fs::read_to_string(&args_out).unwrap();
        assert!(args.contains("BatchMode=yes"), "{args}");
        assert!(args.contains("ubuntu-vm"), "{args}");
        assert!(
            args.contains("/mnt/Cursor/Inbox/pm-mail --as 'aac-answers' send 'thinspec-fix' 'Answer on '\\''TS-Q1'\\'' $(id)'"),
            "{args}"
        );
        let stdin = std::fs::read_to_string(&stdin_out).unwrap();
        assert_eq!(stdin, "Choice: A\nNote: ship it\n");

        // Unsafe recipient names are refused before spawning ssh.
        let bad_name = pm_mail_ring_over_ssh_with(
            &fake_ssh,
            "ubuntu-vm",
            "bad;id",
            "Answer",
            "body",
            Duration::from_secs(5),
        );
        assert!(!bad_name.ok);
        assert_eq!(bad_name.detail, "pm-mail failed.");

        // Non-zero exit from ssh/pm-mail reports failure honestly.
        let fail_ssh = temp.path().join("fail-ssh");
        std::fs::write(&fail_ssh, "#!/bin/sh\nexit 1\n").unwrap();
        let mut fp = std::fs::metadata(&fail_ssh).unwrap().permissions();
        fp.set_mode(0o755);
        std::fs::set_permissions(&fail_ssh, fp).unwrap();
        let failed = pm_mail_ring_over_ssh_with(
            &fail_ssh,
            "ubuntu-vm",
            "thinspec-fix",
            "Answer",
            "body",
            Duration::from_secs(5),
        );
        assert!(!failed.ok);
        assert_eq!(failed.detail, "pm-mail failed.");
    }
}
