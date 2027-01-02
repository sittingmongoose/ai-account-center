use super::{LineBox, Outcome, read_file_with};
use crate::collector::Collector;
use crate::discover::{self, Env};
use crate::evidence::{Clock, Record};
use crate::fsx;
use crate::util;
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub const PROVIDER: &str = "mistral";

fn model_of(meta: &Path) -> Option<String> {
    let bytes = fsx::read_regular(meta, 1 << 20)?;
    let record: Value = serde_json::from_slice(&bytes).ok()?;
    let config = record.get("config")?;
    ["active_model", "model_name"]
        .iter()
        .find_map(|key| util::clean_model(config.get(*key)))
}

fn epoch_ms_of(value: Option<&Value>) -> Option<i64> {
    let raw = match value? {
        Value::Number(number) => number.as_f64()?,
        _ => return None,
    };
    if !raw.is_finite() || raw <= 0.0 {
        return None;
    }
    let mut ms = raw as i64;
    if ms < 100_000_000_000 {
        ms = ms.saturating_mul(1000);
    }
    while ms > 4_102_444_800_000 {
        ms /= 1000;
    }
    (ms > 0).then_some(ms)
}

pub fn parse_line(line: &str, collector: &mut Collector, kind: &str, filekey: &str, line_box: &mut LineBox) {
    if !line.contains("\"usage\"") {
        return;
    }
    let Ok(record) = serde_json::from_str::<Value>(line) else {
        return;
    };
    if record.get("type").and_then(Value::as_str) != Some("core_input") {
        return;
    }
    let Some(input) = record
        .get("payload")
        .and_then(|payload| payload.get("input"))
        .filter(|input| input.is_object())
    else {
        return;
    };
    let Some(command) = input.get("command").filter(|command| command.is_object()) else {
        return;
    };
    let Some(usage) = command
        .get("result")
        .and_then(|result| result.get("usage"))
        .filter(|usage| usage.is_object())
    else {
        return;
    };
    let Some(epoch_ms) = input
        .get("determinism")
        .and_then(|determinism| determinism.get("time_unix_ms"))
        .and_then(|value| epoch_ms_of(Some(value)))
    else {
        return;
    };
    if epoch_ms < collector.min_date_ms {
        return;
    }
    let values = [
        util::non_negative(usage.get("input_tokens")),
        util::non_negative(usage.get("output_tokens")),
        util::non_negative(usage.get("cached_input_tokens")),
        util::non_negative(usage.get("cache_write_tokens")),
    ];
    if values.iter().any(Option::is_none) {
        collector.note_unread_usage(kind, filekey);
        return;
    }
    let Some(model) = line_box.model.clone() else {
        return;
    };
    let v = values.map(|value| util::int_of(value.unwrap_or(0.0)));
    let tokens = [v[0].saturating_sub(v[2]), v[1], v[2], v[3]];
    if tokens.iter().all(|count| *count == 0) {
        return;
    }
    let Some(hour) = util::hour_label(epoch_ms, collector.now_ms) else {
        return;
    };
    let session = line_box.session.clone();
    let session_key = util::session_key(kind, session.as_deref());
    let id = match command.get("action_id").and_then(Value::as_str) {
        Some(action) => format!("{action}@{epoch_ms}"),
        None => util::record_tuple(None, epoch_ms, &model, &tokens),
    };
    collector.usage(&Record {
        kind,
        filekey,
        ids: &[id.as_str()],
        at: epoch_ms,
        hour: &hour,
        model: &model,
        provider: Some(PROVIDER),
        session: session_key.as_deref(),
        tokens,
        cost: 0.0,
        clock: Clock::Verified,
        stamped: false,
        events: 1,
    });
    if let Some(raw) = session.as_deref() {
        collector.note_session(kind, Some(filekey), raw, line_box.cwd.clone());
    }
    if line_box.offset >= line_box.message_from {
        let unit = match command.get("action_id").and_then(Value::as_str) {
            Some(action) => format!("{}:{action}", session.as_deref().unwrap_or("")),
            None => format!("@{filekey}:{}", line_box.offset),
        };
        let key = util::sha256_hex(format!("aac-msg-v1:{kind}:{unit}").as_bytes())[..16].to_string();
        collector.message(
            kind,
            filekey,
            key,
            epoch_ms,
            session_key.as_deref(),
            &model,
            Some(PROVIDER),
            tokens,
            0.0,
            Some(line_box.offset),
        );
    }
}

fn journal_files(collector: &mut Collector, journal: &Path) -> Vec<String> {
    let names = match fsx::list_dir(journal) {
        Ok(names) => names,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(_) => {
            collector.unreadable_folder("vibe", journal);
            return Vec::new();
        }
    };
    names.into_iter().filter(|name| name.ends_with(".jsonl")).collect()
}

fn session_files(collector: &mut Collector, sessions: &[PathBuf]) -> Vec<(PathBuf, String, String)> {
    let mut files: Vec<(PathBuf, String, String)> = Vec::new();
    for session in sessions {
        let Some(name) = session.file_name().map(|name| name.to_string_lossy().into_owned()) else {
            continue;
        };
        let Some(model) = model_of(&session.join("meta.json")) else {
            continue;
        };
        for journal in journal_files(collector, &session.join("journal")) {
            files.push((session.join("journal").join(journal), name.clone(), model.clone()));
        }
    }
    files
}

fn whoami_account(root: &Path) -> Option<String> {
    let bytes = fsx::read_regular(&root.join("whoami_cache.json"), 1 << 20)?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    let account = value
        .as_object()?
        .values()
        .find_map(|entry| entry.get("payload")?.get("customer_id")?.as_str())?;
    (!account.is_empty()).then(|| account.to_string())
}

fn add_root(
    roots: &mut Vec<(PathBuf, &'static str)>,
    seen: &mut HashSet<PathBuf>,
    path: PathBuf,
    origin: &'static str,
) {
    if seen.insert(util::realpath(&path)) {
        roots.push((path, origin));
    }
}

pub fn collect(collector: &mut Collector, home: &Path, env: &Env) -> &'static str {
    let configured = discover::env_dir(env, "VIBE_HOME", home);
    let origin = if configured.is_some() { "env" } else { "default" };
    let mut roots: Vec<(PathBuf, &'static str)> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    add_root(
        &mut roots,
        &mut seen,
        configured.unwrap_or_else(|| home.join(".vibe")),
        origin,
    );
    let found = collector.signature_homes(home);
    if let Some((read, total)) = found.limit {
        collector.search_limit("vibe", read, total);
    }
    if found.optional_limited {
        collector.optional_search_cut("vibe");
    }
    for (path, cause) in &found.failures {
        collector.note_root("vibe", path, "signature");
        collector.root_failure("vibe", path, "unreadable", cause);
    }
    for path in found.vibe {
        add_root(&mut roots, &mut seen, path, "signature");
    }
    let mut read_any = false;
    for (root, origin) in roots {
        collector.note_root("vibe", &root, origin);
        if let Some(account) = whoami_account(&root) {
            collector.root_account("vibe", &root, account);
        }
        let session_root = root.join("logs").join("session");
        let Some(session_root) = collector
            .reachable_dirs("vibe", std::slice::from_ref(&session_root))
            .into_iter()
            .next()
        else {
            continue;
        };
        read_any = true;
        read_root(collector, &root, &session_root);
    }
    if read_any { "ok" } else { "not_installed" }
}

fn read_root(collector: &mut Collector, root: &Path, session_root: &Path) -> &'static str {
    let mut sessions: Vec<PathBuf> = Vec::new();
    for bucket in fsx::child_dirs(session_root) {
        for name in fsx::list_dir(&bucket).unwrap_or_else(|error| {
            if error.kind() != std::io::ErrorKind::NotFound {
                collector.unreadable_folder("vibe", &bucket);
            }
            Vec::new()
        }) {
            let session = bucket.join(name);
            if fsx::is_dir(&session) && fsx::is_dir(&session.join("journal")) {
                sessions.push(session);
            }
        }
    }
    sessions.sort();
    let files = session_files(collector, &sessions);
    let listed: Vec<PathBuf> = files.iter().map(|(path, _, _)| path.clone()).collect();
    collector.count_root("vibe", &util::realpath(root), &listed);
    for (path, session, model) in files {
        if collector.expired() || collector.output_full("vibe") {
            collector.truncated = true;
            return "ok";
        }
        let Some(filekey) = collector.note_file("vibe", &path, None) else {
            let staged = util::filekey("vibe", &path);
            if collector.is_pending("vibe", &staged) {
                collector.confirm_file("vibe", &staged);
            }
            continue;
        };
        let mut line_box = LineBox {
            session: Some(session),
            model: Some(model),
            ..LineBox::default()
        };
        match read_file_with(collector, "vibe", &path, &filekey, parse_line, None, &mut line_box) {
            Outcome::Cut => return "ok",
            Outcome::Unreadable => {
                collector.read_failure("vibe", filekey.clone());
                collector.drop_file_rows(&HashSet::from([filekey]));
            }
            Outcome::Ok => {
                collector.sent_through("vibe", &filekey, &path, Some(line_box.through));
                collector.confirm_file("vibe", &filekey);
            }
        }
    }
    "ok"
}
