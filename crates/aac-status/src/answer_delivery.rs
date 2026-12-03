use crate::answer_signing::{AnswerKey, canonical_json, sign_document, verify_signed_document};
use serde_json::{Map, Value as Json, json};
use std::{
    collections::{BTreeSet, HashSet},
    ffi::{OsStr, OsString},
    fs,
    io::{Read as _, Write as _},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub const DOORBELL_SENDER: &str = "aac-answers";
pub const SEND_SCHEMA: &str = "agent-reports/send@1";
pub const ANSWER_SCHEMA: &str = "agent-reports/answer@1";
pub const NO_MAIL_DETAIL: &str = "No mail name; the agent reads its answers file.";
pub const DOORBELL_OFF_DETAIL: &str = "The pm-mail doorbell is turned off on this server.";
pub const SUPERSEDED_DETAIL: &str =
    "Not delivered: a newer answer to this card replaced this one before it reached the share.";
pub const SHARE_UNAVAILABLE_DETAIL: &str = "The reports share is not available.";
pub const MAX_DELIVERY_ATTEMPTS: u64 = 20;

const SHARE_DONE: &str = "Signed copy written to the share.";
const SHARE_FAILED: &str = "The signed copy could not be written to the share.";
const SUMMARY_DONE: &str = "Signed send summary written to the share.";
const SUMMARY_FAILED: &str = "The signed send summary could not be written to the share.";
const CLOSING_KINDS: [&str; 3] = ["answer", "note", "done"];

fn js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}' | '\u{2028}' | '\u{2029}' | '\u{202F}' | '\u{205F}' | '\u{3000}' | '\u{FEFF}'
    )
}

pub fn one_line(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut run = false;
    for c in value.chars() {
        let u = c as u32;
        if js_space(c) || u <= 0x1f || (0x7f..=0x9f).contains(&u) {
            if !run {
                out.push(' ');
                run = true;
            }
        } else {
            out.push(c);
            run = false;
        }
    }
    out.trim_matches(js_space).to_owned()
}

#[derive(Clone, Copy, Debug)]
pub struct SentRecord<'a> {
    pub answer: &'a Json,
    pub card: &'a Json,
    pub file: &'a str,
}

fn text<'a>(value: &'a Json, key: &str) -> &'a str {
    value.get(key).and_then(Json::as_str).unwrap_or("")
}

fn js_number(value: Option<&Json>) -> String {
    match value {
        Some(Json::Number(n)) => match (n.as_i64(), n.as_f64()) {
            (Some(i), _) => i.to_string(),
            (None, Some(f)) if f.fract() == 0.0 && f.abs() < 9_007_199_254_740_992.0 => (f as i64).to_string(),
            (None, Some(f)) => f.to_string(),
            _ => "NaN".to_owned(),
        },
        Some(Json::String(s)) => s.clone(),
        Some(Json::Bool(b)) => b.to_string(),
        Some(Json::Null) => "null".to_owned(),
        _ => "undefined".to_owned(),
    }
}

fn batches_of(records: &[SentRecord<'_>]) -> Vec<String> {
    let set: BTreeSet<String> = records
        .iter()
        .filter_map(|r| r.card.get("batch").and_then(Json::as_str))
        .filter(|batch| !batch.is_empty())
        .map(one_line)
        .collect();
    let mut out: Vec<String> = set.into_iter().collect();
    out.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    out
}

fn count(n: usize) -> String {
    format!("{n} {}", if n == 1 { "answer" } else { "answers" })
}

pub fn ring_subject(records: &[SentRecord<'_>]) -> String {
    let batches = batches_of(records);
    if batches.is_empty() {
        format!("{} from the owner", count(records.len()))
    } else {
        format!("{} from the owner ({})", count(records.len()), batches.join(", "))
    }
}

fn kind_words(kind: &str) -> String {
    match kind {
        "answer" => "answer".to_owned(),
        "note" => {
            "written response (closes this card; the owner may be asking a question or proposing another solution)"
                .to_owned()
        }
        "object" => "objection (the card stays open; reply on the card or withdraw it)".to_owned(),
        "done" => "done".to_owned(),
        other => other.to_owned(),
    }
}

fn choice_text(record: &SentRecord<'_>) -> String {
    let choice: Vec<&str> = record
        .answer
        .get("choice")
        .and_then(Json::as_array)
        .map(|c| c.iter().filter_map(Json::as_str).collect())
        .unwrap_or_default();
    if choice.is_empty() {
        return "none".to_owned();
    }
    let options = record.card.get("options").and_then(Json::as_array);
    choice
        .iter()
        .map(|key| {
            let label = options
                .and_then(|o| o.iter().find(|opt| opt.get("key").and_then(Json::as_str) == Some(*key)))
                .and_then(|opt| opt.get("label").and_then(Json::as_str))
                .unwrap_or("unknown option");
            format!("{} ({})", one_line(key), one_line(label))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn ring_body(send_id: Option<&str>, records: &[SentRecord<'_>], key_id: &str) -> String {
    let batches = batches_of(records);
    let mut lines = vec![format!(
        "The owner sent {} on the AI Account Center Status tab.",
        count(records.len())
    )];
    if !batches.is_empty() {
        lines.push(format!("Batch: {}", batches.join(", ")));
    }
    if let Some(id) = send_id {
        lines.push(format!("Send: {id}"));
    }
    lines.push(format!(
        "Cards: {}",
        records
            .iter()
            .map(|r| one_line(text(r.answer, "cardId")))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    lines.push(String::new());
    for record in records {
        let answer = record.answer;
        let note = text(answer, "note");
        let words = if note.is_empty() {
            "(none)".to_owned()
        } else {
            note.replace("\r\n", "\n").replace('\r', "\n").replace('\n', "\n    ")
        };
        lines.push(format!(
            "Card {} (seq {})",
            one_line(text(answer, "cardId")),
            js_number(answer.get("cardSeq"))
        ));
        lines.push(format!("  Kind: {}", kind_words(text(answer, "kind"))));
        lines.push(format!("  Choice: {}", choice_text(record)));
        lines.push(format!("  Words: {words}"));
        lines.push(format!("  Time (UTC): {}", text(answer, "answeredAt")));
        lines.push(format!("  Card sha256: {}", text(answer, "cardSha256")));
        lines.push(format!(
            "  Signed file: agent-reports/v1/answers/{}",
            one_line(record.file)
        ));
        lines.push(String::new());
    }
    let summary = send_id
        .map(|id| format!(", with the whole send in agent-reports/v1/answers/batches/{id}.json"))
        .unwrap_or_default();
    lines.push(format!(
        "The signed files are the authority{summary} (key agent-reports/v1/keys/{key_id}.pub). This mail is only a doorbell."
    ));
    lines.join("\n")
}

pub fn send_summary(send_id: &str, at: &str, device: &str, answers: &[&Json]) -> Json {
    let entries: Vec<Json> = answers
        .iter()
        .map(|a| {
            json!({
                "cardId": a.get("cardId").cloned().unwrap_or(Json::Null),
                "seq": a.get("cardSeq").cloned().unwrap_or(Json::Null),
                "cardSha256": a.get("cardSha256").cloned().unwrap_or(Json::Null),
                "kind": a.get("kind").cloned().unwrap_or(Json::Null),
                "choice": a.get("choice").cloned().unwrap_or(Json::Null),
                "note": a.get("note").cloned().unwrap_or(Json::Null),
            })
        })
        .collect();
    json!({
        "schema": SEND_SCHEMA,
        "sendId": send_id,
        "at": at,
        "answeredBy": "owner",
        "device": device,
        "entries": entries,
    })
}

pub fn share_file_name(answer: &Json, record_id: &str) -> String {
    let hex: String = record_id.chars().filter(|c| *c != '-').take(12).collect();
    let card = text(answer, "cardId");
    match text(answer, "kind") {
        "note" => format!("{card}.note-{hex}.json"),
        "object" => format!("{card}.object-{hex}.json"),
        _ => format!("{card}.json"),
    }
}

pub fn file_body(value: &Json) -> String {
    let mut text = serde_json::to_string_pretty(value).unwrap_or_default();
    text.push('\n');
    text
}

pub fn is_pm_mail_name(value: &str) -> bool {
    let b = value.as_bytes();
    value != "all"
        && !b.is_empty()
        && b.len() <= 64
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_' || *c == b'-')
}

#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub state: String,
    pub attempts: u64,
}

impl Step {
    pub fn from_json(value: &Json) -> Self {
        Self {
            state: text(value, "state").to_owned(),
            attempts: value.get("attempts").and_then(Json::as_u64).unwrap_or(0),
        }
    }
    fn retryable(&self) -> bool {
        (self.state == "pending" || self.state == "failed") && self.attempts < MAX_DELIVERY_ATTEMPTS
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub id: String,
    pub send_id: Option<String>,
    pub answer: Json,
    pub card: Json,
    pub share: Step,
    pub doorbell: Step,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RingGroup {
    pub to: String,
    pub send_id: Option<String>,
    pub ids: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RingPlan {
    pub skipped: Vec<(String, String)>,
    pub groups: Vec<RingGroup>,
}

pub fn ring_plan(entries: &[Entry], ringing: &HashSet<String>, doorbell_off: bool) -> RingPlan {
    let mut plan = RingPlan::default();
    for entry in entries {
        if entry.share.state != "done" || ringing.contains(&entry.id) {
            continue;
        }
        if entry.doorbell.state == "done" || entry.doorbell.state == "skipped" {
            continue;
        }
        let to = entry
            .card
            .get("replyTo")
            .and_then(|r| r.get("pmMail"))
            .and_then(Json::as_str)
            .filter(|name| is_pm_mail_name(name));
        let Some(to) = to else {
            plan.skipped.push((entry.id.clone(), NO_MAIL_DETAIL.to_owned()));
            continue;
        };
        if doorbell_off {
            plan.skipped.push((entry.id.clone(), DOORBELL_OFF_DETAIL.to_owned()));
            continue;
        }
        let key_send = entry.send_id.clone().unwrap_or_else(|| entry.id.clone());
        match plan
            .groups
            .iter_mut()
            .find(|g| g.to == to && g.send_id.clone().unwrap_or_else(|| g.ids[0].clone()) == key_send)
        {
            Some(group) => group.ids.push(entry.id.clone()),
            None => plan.groups.push(RingGroup {
                to: to.to_owned(),
                send_id: entry.send_id.clone(),
                ids: vec![entry.id.clone()],
            }),
        }
    }
    plan
}

pub fn ring_text(group: &RingGroup, entries: &[Entry], key_id: &str) -> (String, String) {
    let files: Vec<(String, &Entry)> = group
        .ids
        .iter()
        .filter_map(|id| entries.iter().find(|e| &e.id == id))
        .map(|e| (share_file_name(&e.answer, &e.id), e))
        .collect();
    let records: Vec<SentRecord<'_>> = files
        .iter()
        .map(|(file, e)| SentRecord {
            answer: &e.answer,
            card: &e.card,
            file,
        })
        .collect();
    (
        ring_subject(&records),
        ring_body(group.send_id.as_deref(), &records, key_id),
    )
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RetryPlan {
    pub shares: Vec<String>,
    pub summaries: Vec<String>,
    pub rings: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Send {
    pub send_id: String,
    pub at: String,
    pub device: String,
    pub entry_ids: Vec<String>,
    pub summary: Step,
}

pub fn retry_plan(entries: &[Entry], sends: &[Send]) -> RetryPlan {
    RetryPlan {
        shares: entries
            .iter()
            .filter(|e| e.share.retryable())
            .map(|e| e.id.clone())
            .collect(),
        summaries: sends
            .iter()
            .filter(|s| s.summary.state != "done" && s.summary.attempts < MAX_DELIVERY_ATTEMPTS)
            .map(|s| s.send_id.clone())
            .collect(),
        rings: entries
            .iter()
            .filter(|e| e.doorbell.retryable())
            .map(|e| e.id.clone())
            .collect(),
    }
}

pub fn superseded(entries: &[Entry], id: &str) -> bool {
    let Some(at) = entries.iter().position(|e| e.id == id) else {
        return false;
    };
    let entry = &entries[at];
    let kind = text(&entry.answer, "kind");
    if kind == "note" || !CLOSING_KINDS.contains(&kind) {
        return false;
    }
    let card = text(&entry.answer, "cardId");
    entries[at + 1..].iter().any(|later| {
        later.id != entry.id
            && CLOSING_KINDS.contains(&text(&later.answer, "kind"))
            && text(&later.answer, "cardId") == card
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RingResult {
    pub ok: bool,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PmMailLaunch {
    pub program: PathBuf,
    pub args: Vec<OsString>,
}

pub fn find_pm_mail(path: Option<&OsStr>) -> PathBuf {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(path) = path {
        for dir in std::env::split_paths(path) {
            candidates.push(dir.join("pm-mail.cmd"));
            candidates.push(dir.join("pm-mail"));
        }
    }
    candidates.push(PathBuf::from("/mnt/Cursor/Inbox/pm-mail.cmd"));
    candidates.push(PathBuf::from("/mnt/Cursor/Inbox/pm-mail"));
    candidates
        .into_iter()
        .find(|candidate| helper_present(candidate))
        .unwrap_or_else(|| PathBuf::from("pm-mail"))
}

fn helper_present(path: &Path) -> bool {
    windows_wrapper_script(path).is_some() || executable(path)
}

fn executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

pub fn windows_wrapper_script(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?;
    let (script, cmd) = if name.eq_ignore_ascii_case("pm-mail.cmd") {
        (path.with_extension(""), path.to_path_buf())
    } else if name.eq_ignore_ascii_case("pm-mail") {
        (path.to_path_buf(), path.with_extension("cmd"))
    } else {
        return None;
    };
    if !script.is_file() || !cmd.is_file() {
        return None;
    }
    #[cfg(unix)]
    {
        if executable(&script) {
            return None;
        }
    }
    Some(script)
}

fn trusted_python() -> Option<PathBuf> {
    #[cfg(windows)]
    const NAMES: &[&str] = &["python.exe", "python3.exe", "py.exe"];
    #[cfg(not(windows))]
    const NAMES: &[&str] = &["python3", "python"];
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        for name in NAMES {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

pub fn pm_mail_launch(bin: &Path, to: &str, subject: &str) -> Option<PmMailLaunch> {
    let mut args = vec![
        OsString::from("--as"),
        OsString::from(DOORBELL_SENDER),
        OsString::from("send"),
        OsString::from(to),
        OsString::from(subject),
    ];
    if let Some(script) = windows_wrapper_script(bin) {
        let python = trusted_python()?;
        let mut windows = vec![OsString::from(script)];
        windows.append(&mut args);
        return Some(PmMailLaunch {
            program: python,
            args: windows,
        });
    }
    Some(PmMailLaunch {
        program: bin.to_path_buf(),
        args,
    })
}

pub fn pm_mail_ring(bin: &Path, to: &str, subject: &str, body: &str, timeout: Duration) -> RingResult {
    let failure = |detail: &str| RingResult {
        ok: false,
        detail: detail.to_owned(),
    };
    let Some(launch) = pm_mail_launch(bin, to, subject) else {
        return failure("pm-mail is not installed here.");
    };
    let mut command = Command::new(&launch.program);
    command
        .args(&launch.args)
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env_remove("T3CODE_THREAD_ID")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return failure("pm-mail is not installed here.");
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShareOutcome {
    Written,
    Newer,
    Published,
    Dropped,
    Unavailable,
    Failed,
}

pub enum Guard<'a> {
    None,
    RefuseOverNewer { card_id: &'a str, card_seq: f64 },
    KeepPublished { unsigned: &'a Json },
}

enum ShareRead {
    Bytes(Vec<u8>),
    Absent,
    NotPlain,
    Denied,
    Other,
}

fn read_regular(path: &Path, cap: u64) -> ShareRead {
    use aac_files::read::{Read, ReadPolicy, read};
    match read(path, &ReadPolicy::capped(cap)) {
        Read::Bytes(bytes, _) => ShareRead::Bytes(bytes),
        Read::Absent => ShareRead::Absent,
        Read::Link | Read::Directory | Read::NotRegular => ShareRead::NotPlain,
        Read::TooLarge => ShareRead::Bytes(Vec::new()),
        Read::Unreadable(std::io::ErrorKind::PermissionDenied) => ShareRead::Denied,
        _ => ShareRead::Other,
    }
}

fn mkdir_below(v1: &Path, dir: &Path, proceed: &dyn Fn() -> bool) -> Result<(), ShareOutcome> {
    let relative = dir.strip_prefix(v1).map_err(|_| ShareOutcome::Failed)?;
    let mut current = v1.to_path_buf();
    for part in relative.components() {
        current.push(part);
        match fs::create_dir(&current) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return Err(ShareOutcome::Failed),
        }
        if !proceed() {
            return Err(ShareOutcome::Dropped);
        }
    }
    Ok(())
}

fn temp_suffix() -> String {
    use rand_core::RngCore;
    let mut bytes = [0u8; 6];
    rand_core::OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn write_atomic(
    v1: &Path,
    file: &Path,
    body: &[u8],
    proceed: &dyn Fn() -> bool,
    before_rename: &dyn Fn(&Path) -> Result<(), ShareOutcome>,
) -> Result<(), ShareOutcome> {
    let check = || if proceed() { Ok(()) } else { Err(ShareOutcome::Dropped) };
    let parent = file.parent().ok_or(ShareOutcome::Failed)?;
    mkdir_below(v1, parent, proceed)?;
    check()?;
    let name = file.file_name().ok_or(ShareOutcome::Failed)?.to_string_lossy();
    let temp = parent.join(format!(".{name}.tmp-{}", temp_suffix()));
    let result = (|| {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o644);
        }
        let mut handle = options.open(&temp).map_err(|_| ShareOutcome::Failed)?;
        check()?;
        handle.write_all(body).map_err(|_| ShareOutcome::Failed)?;
        check()?;
        handle.sync_all().map_err(|_| ShareOutcome::Failed)?;
        check()?;
        drop(handle);
        check()?;
        before_rename(file)?;
        check()?;
        fs::rename(&temp, file).map_err(|_| ShareOutcome::Failed)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

fn refuse_over_newer(file: &Path, card_id: &str, card_seq: f64, key: &AnswerKey) -> Result<(), ShareOutcome> {
    let bytes = match read_regular(file, 64 * 1024) {
        ShareRead::Bytes(bytes) => bytes,
        ShareRead::Absent | ShareRead::NotPlain | ShareRead::Denied => return Ok(()),
        ShareRead::Other => return Err(ShareOutcome::Failed),
    };
    let Ok(held) = verify_signed_document(&bytes, &key.public_key_pem, ANSWER_SCHEMA) else {
        return Ok(());
    };
    let kind = held.get("kind").and_then(Json::as_str).unwrap_or("answer");
    let seq = held.get("cardSeq").and_then(Json::as_f64);
    if held.get("cardId").and_then(Json::as_str) == Some(card_id)
        && CLOSING_KINDS.contains(&kind)
        && seq.is_some_and(|s| s > card_seq)
    {
        return Err(ShareOutcome::Newer);
    }
    Ok(())
}

fn keep_published_summary(file: &Path, body: &str, unsigned: &Json, key: &AnswerKey) -> Result<(), ShareOutcome> {
    let bytes = match read_regular(file, body.len() as u64 + 64 * 1024) {
        ShareRead::Bytes(bytes) => bytes,
        ShareRead::NotPlain => return Ok(()),
        ShareRead::Absent => {
            let name = file.file_name().map(|n| n.to_os_string());
            let listed = file
                .parent()
                .and_then(|dir| fs::read_dir(dir).ok())
                .map(|entries| entries.flatten().any(|e| Some(e.file_name()) == name));
            return match listed {
                Some(false) => Ok(()),
                _ => Err(ShareOutcome::Failed),
            };
        }
        ShareRead::Denied | ShareRead::Other => return Err(ShareOutcome::Failed),
    };
    if bytes == body.as_bytes() {
        return Err(ShareOutcome::Published);
    }
    let Ok(held) = verify_signed_document(&bytes, &key.public_key_pem, SEND_SCHEMA) else {
        return Ok(());
    };
    if !held.get("at").is_some_and(Json::is_string) {
        return Ok(());
    }
    let strip = |value: &Json, keys: &[&str]| -> Json {
        let mut map: Map<String, Json> = value.as_object().cloned().unwrap_or_default();
        for key in keys {
            map.remove(*key);
        }
        Json::Object(map)
    };
    if canonical_json(&strip(&held, &["signature", "at"])) == canonical_json(&strip(unsigned, &["at"])) {
        return Err(ShareOutcome::Published);
    }
    Ok(())
}

pub fn write_share_file(
    v1: &Path,
    name: &str,
    body: &str,
    key: &AnswerKey,
    guard: Guard<'_>,
    proceed: &dyn Fn() -> bool,
) -> ShareOutcome {
    if !proceed() {
        return ShareOutcome::Dropped;
    }
    if !fs::metadata(v1).is_ok_and(|m| m.is_dir()) {
        return ShareOutcome::Unavailable;
    }
    if !proceed() {
        return ShareOutcome::Dropped;
    }
    let run = || -> Result<(), ShareOutcome> {
        for file in [
            v1.join("keys").join("aac-answers.pub"),
            v1.join("keys").join(format!("{}.pub", key.key_id)),
        ] {
            let current = match read_regular(&file, 64 * 1024) {
                ShareRead::Bytes(bytes) => String::from_utf8(bytes).unwrap_or_default(),
                _ => String::new(),
            };
            if !proceed() {
                return Err(ShareOutcome::Dropped);
            }
            if current != key.public_key_pem {
                write_atomic(v1, &file, key.public_key_pem.as_bytes(), proceed, &|_| Ok(()))?;
            }
            if !proceed() {
                return Err(ShareOutcome::Dropped);
            }
        }
        let target = v1.join("answers").join(name);
        write_atomic(v1, &target, body.as_bytes(), proceed, &|file| match &guard {
            Guard::None => Ok(()),
            Guard::RefuseOverNewer { card_id, card_seq } => refuse_over_newer(file, card_id, *card_seq, key),
            Guard::KeepPublished { unsigned } => keep_published_summary(file, body, unsigned, key),
        })
    };
    match run() {
        Ok(()) => ShareOutcome::Written,
        Err(outcome) => outcome,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepRecord {
    pub step: &'static str,
    pub state: &'static str,
    pub detail: String,
}

pub fn share_steps(outcome: &ShareOutcome, superseded_now: bool, doorbell_done: bool) -> Vec<StepRecord> {
    let skipped = || {
        let mut steps = vec![StepRecord {
            step: "share",
            state: "skipped",
            detail: SUPERSEDED_DETAIL.to_owned(),
        }];
        if !doorbell_done {
            steps.push(StepRecord {
                step: "doorbell",
                state: "skipped",
                detail: SUPERSEDED_DETAIL.to_owned(),
            });
        }
        steps
    };
    match outcome {
        ShareOutcome::Written => vec![StepRecord {
            step: "share",
            state: "done",
            detail: SHARE_DONE.to_owned(),
        }],
        ShareOutcome::Newer => skipped(),
        ShareOutcome::Dropped if superseded_now => skipped(),
        ShareOutcome::Unavailable => vec![StepRecord {
            step: "share",
            state: "failed",
            detail: SHARE_UNAVAILABLE_DETAIL.to_owned(),
        }],
        _ => vec![StepRecord {
            step: "share",
            state: "failed",
            detail: SHARE_FAILED.to_owned(),
        }],
    }
}

pub fn summary_step(outcome: &ShareOutcome) -> StepRecord {
    match outcome {
        ShareOutcome::Written | ShareOutcome::Published => StepRecord {
            step: "summary",
            state: "done",
            detail: SUMMARY_DONE.to_owned(),
        },
        _ => StepRecord {
            step: "summary",
            state: "failed",
            detail: SUMMARY_FAILED.to_owned(),
        },
    }
}

pub fn deliver_share(
    v1: &Path,
    entries: &[Entry],
    id: &str,
    key: &AnswerKey,
    proceed: &dyn Fn() -> bool,
) -> Vec<StepRecord> {
    let Some(entry) = entries.iter().find(|e| e.id == id) else {
        return Vec::new();
    };
    let doorbell_done = entry.doorbell.state == "done";
    if superseded(entries, id) {
        return share_steps(&ShareOutcome::Newer, true, doorbell_done);
    }
    let kind = text(&entry.answer, "kind");
    let guard = if CLOSING_KINDS.contains(&kind) {
        Guard::RefuseOverNewer {
            card_id: text(&entry.answer, "cardId"),
            card_seq: entry.answer.get("cardSeq").and_then(Json::as_f64).unwrap_or(0.0),
        }
    } else {
        Guard::None
    };
    let outcome = write_share_file(
        v1,
        &share_file_name(&entry.answer, &entry.id),
        &file_body(&entry.answer),
        key,
        guard,
        &|| proceed() && !superseded(entries, id),
    );
    share_steps(&outcome, superseded(entries, id), doorbell_done)
}

pub fn deliver_summary(
    v1: &Path,
    entries: &[Entry],
    send: &Send,
    key: &AnswerKey,
    proceed: &dyn Fn() -> bool,
) -> StepRecord {
    let answers: Vec<&Json> = send
        .entry_ids
        .iter()
        .filter_map(|id| entries.iter().find(|e| &e.id == id).map(|e| &e.answer))
        .collect();
    let unsigned = send_summary(&send.send_id, &send.at, &send.device, &answers);
    let body = file_body(&sign_document(&unsigned, key));
    let outcome = write_share_file(
        v1,
        &format!("batches/{}.json", send.send_id),
        &body,
        key,
        Guard::KeepPublished { unsigned: &unsigned },
        proceed,
    );
    summary_step(&outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_line_collapses_whitespace_and_controls() {
        assert_eq!(one_line("  tabs\tand\nnew\r\nlines  "), "tabs and new lines");
        assert_eq!(one_line("ctl\u{0}\u{1f}\u{7f}\u{85}x"), "ctl x");
        assert_eq!(one_line("nbsp\u{a0}and\u{2028}ls"), "nbsp and ls");
    }

    #[test]
    fn pm_mail_names_follow_the_schema_rule() {
        for ok in ["lead", "w-2", "a_b", "0x"] {
            assert!(is_pm_mail_name(ok), "{ok}");
        }
        for bad in ["", "all", "Lead", "-x", "a b", &"a".repeat(65)] {
            assert!(!is_pm_mail_name(bad), "{bad}");
        }
    }
}
