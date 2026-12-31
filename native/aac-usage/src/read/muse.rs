use super::{LineBox, Outcome, read_file_with};
use crate::collector::Collector;
use crate::discover::Env;
use crate::evidence::{Clock, Record};
use crate::fsx;
use crate::util::{self, path_text};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};

fn holds_no_logs(folder: &Path) -> bool {
    folder
        .file_name()
        .map(|name| name.to_string_lossy())
        .is_some_and(|name| name == "tool-outputs" || name.starts_with('.'))
}

fn normalize_recorded_at(value: Option<&Value>) -> Option<i64> {
    let number = match value? {
        Value::Number(n) => n.as_f64()?,
        _ => return None,
    };
    let epoch = number as i64;
    if epoch <= 0 {
        return None;
    }
    let mut seconds = epoch;
    while seconds > 4_102_444_800 {
        seconds /= 1000;
    }
    if seconds <= 0 { None } else { Some(seconds * 1000) }
}

fn event_of(record: &Value) -> Option<(Option<&Value>, &Value)> {
    let event = record.get("payload")?.as_object()?.get("event")?;
    if event.get("kind").and_then(Value::as_str) == Some("model_completed") {
        Some((record.get("recorded_at"), event))
    } else {
        None
    }
}

pub fn parse_line(line: &str, collector: &mut Collector, kind: &str, filekey: &str, line_box: &mut LineBox) {
    if !line.contains("model_completed") {
        return;
    }
    let Ok(record) = serde_json::from_str::<Value>(line) else {
        return;
    };
    if !record.is_object() {
        return;
    }
    let mut found: Option<(Option<Value>, Value)> = event_of(&record).map(|(a, e)| (a.cloned(), e.clone()));
    if found.is_none()
        && let Some(children) = record.get("children").and_then(Value::as_array)
    {
        for child in children {
            let Some(child) = child.as_object() else {
                continue;
            };
            let embedded = match child.get("record_json") {
                Some(Value::String(text)) => match serde_json::from_str::<Value>(text) {
                    Ok(value) => value,
                    Err(_) => continue,
                },
                Some(other) => other.clone(),
                None => continue,
            };
            if let Some((_, event)) = event_of(&embedded) {
                found = Some((record.get("recorded_at").cloned(), event.clone()));
                break;
            }
        }
    }
    let Some((recorded_at, event)) = found else {
        return;
    };
    let Some(epoch_ms) = normalize_recorded_at(recorded_at.as_ref()) else {
        return;
    };
    if epoch_ms < collector.min_date_ms {
        return;
    }
    let Some(model) = util::clean_model(event.get("model")) else {
        return;
    };
    let Some(usage) = event.get("usage").filter(|u| u.is_object()) else {
        return;
    };
    let values = [
        util::non_negative(usage.get("input_tokens")),
        util::non_negative(usage.get("output_tokens")),
        util::non_negative(usage.get("cache_read_tokens")),
        util::non_negative(usage.get("cache_write_tokens")),
    ];
    if values.iter().any(Option::is_none) {
        return;
    }
    let v = values.map(|v| util::int_of(v.unwrap_or(0.0)));
    let tokens = [v[0].saturating_sub(v[2]), v[1], v[2], v[3]];
    let Some(hour) = util::hour_label(epoch_ms, collector.now_ms) else {
        return;
    };
    let session = line_box.session.clone();
    let session_key = util::session_key(kind, session.as_deref());
    let id = util::record_tuple(None, epoch_ms, &model, &tokens);
    collector.usage(&Record {
        kind,
        filekey,
        ids: &[id.as_str()],
        at: epoch_ms,
        hour: &hour,
        model: &model,
        provider: None,
        session: session_key.as_deref(),
        tokens,
        cost: 0.0,
        clock: Clock::Verified,
        stamped: false,
        events: 1,
    });
    if let Some(raw) = session.as_deref() {
        collector.note_session(kind, Some(filekey), raw, None);
    }
    if line_box.offset >= line_box.message_from {
        let unit = format!("@{filekey}:{}", line_box.offset);
        let key = util::sha256_hex(format!("aac-msg-v1:{kind}:{unit}").as_bytes())[..16].to_string();
        collector.message(
            kind,
            filekey,
            key,
            epoch_ms,
            session_key.as_deref(),
            &model,
            None,
            tokens,
            0.0,
            Some(line_box.offset),
        );
    }
}

fn session_of(path: &Path) -> String {
    path.parent()
        .and_then(|p| p.file_name())
        .map(|n| util::prefix_chars(&n.to_string_lossy(), util::SESSION_MAX_LEN))
        .unwrap_or_default()
}

fn file_key(path: &Path) -> String {
    util::filekey_text("muse", &format!("aac-session-file-v1:{}", session_of(path)))
}

enum Attempt {
    Done,
    Cut,
    Failed,
}

fn read_owner(collector: &mut Collector, path: &Path, key: &str) -> Attempt {
    if util::fingerprint(path).is_none() {
        if !super::gone(path) {
            collector.read_failure("muse", key.to_string());
        }
        return Attempt::Failed;
    }
    let Some(filekey) = collector.note_file_as("muse", path, key.to_string(), None) else {
        if collector.is_pending("muse", key) {
            collector.confirm_file("muse", key);
            return Attempt::Done;
        }
        collector.truncated = true;
        return Attempt::Cut;
    };
    let mut line_box = LineBox {
        session: Some(session_of(path)).filter(|s| !s.is_empty()),
        ..LineBox::default()
    };
    match read_file_with(collector, "muse", path, &filekey, parse_line, None, &mut line_box) {
        Outcome::Cut => Attempt::Cut,
        Outcome::Unreadable => {
            collector.read_failure("muse", filekey.clone());
            collector.drop_file_rows(&HashSet::from([filekey]));
            Attempt::Failed
        }
        Outcome::Ok => {
            collector.sent_through("muse", &filekey, path, Some(line_box.through));
            collector.confirm_file("muse", &filekey);
            Attempt::Done
        }
    }
}

fn content_digest(path: &Path) -> Option<String> {
    let mut file = fsx::open_regular(path).ok()?;
    let mut digest = Sha256::new();
    let mut buffer = [0u8; 1 << 16];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => digest.update(&buffer[..read]),
            Err(_) => return None,
        }
    }
    let mut text = String::with_capacity(64);
    for byte in digest.finalize().iter() {
        text.push_str(&format!("{byte:02x}"));
    }
    Some(text)
}

fn settle_sessions(collector: &mut Collector, found: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut by_session: HashMap<String, Vec<PathBuf>> = HashMap::new();
    for path in &found {
        by_session.entry(session_of(path)).or_default().push(path.clone());
    }
    let mut settled_sessions: HashSet<String> = HashSet::new();
    for (session, members) in by_session {
        let Some(settled) = members
            .iter()
            .find(|p| collector.settled_key("muse", p).is_some())
            .cloned()
        else {
            continue;
        };
        let leads = members.len() == 1
            || super::rank_candidates(members, &|p| std::fs::metadata(p).ok().map(|m| m.len())).first()
                == Some(&settled);
        if leads {
            settled_sessions.insert(session);
        } else {
            collector.unsettle("muse", &settled);
        }
    }
    found
        .into_iter()
        .filter(|path| !settled_sessions.contains(&session_of(path)))
        .collect()
}

fn dedupe_copies(collector: &mut Collector, mut found: Vec<PathBuf>) -> Vec<PathBuf> {
    let settled: HashSet<PathBuf> = found
        .iter()
        .filter(|p| collector.settled_key("muse", p).is_some())
        .cloned()
        .collect();
    found.sort_by_cached_key(|path| {
        let path_key = util::filekey("muse", path);
        let published = collector
            .prior_print("muse", &file_key(path))
            .is_some_and(|prior| prior.read_through().is_none() && prior.path_key_eq(&path_key));
        (!settled.contains(path), !published, path_text(path))
    });
    let mut identities: HashSet<(u64, u64)> = HashSet::new();
    let mut unique: Vec<PathBuf> = Vec::new();
    for path in found {
        match collector.known_identity("muse", &path) {
            Some(id) if !identities.insert(id) => {
                collector.unsettle("muse", &path);
                continue;
            }
            _ => unique.push(path),
        }
    }
    let mut by_size: HashMap<u64, Vec<PathBuf>> = HashMap::new();
    let mut order: Vec<Option<u64>> = Vec::new();
    let mut no_size: Vec<PathBuf> = Vec::new();
    for path in unique {
        let size = match collector
            .settled_print_of("muse", &path)
            .and_then(crate::prior::PriorPrint::size)
        {
            Some(size) => Ok(size),
            None => std::fs::metadata(&path).map(|meta| meta.len()),
        };
        match size {
            Ok(size) => {
                if !by_size.contains_key(&size) {
                    order.push(Some(size));
                }
                by_size.entry(size).or_default().push(path);
            }
            Err(_) => {
                order.push(None);
                no_size.push(path);
            }
        }
    }
    let mut kept: Vec<PathBuf> = Vec::new();
    let mut no_size = no_size.into_iter();
    for slot in order {
        match slot {
            None => kept.extend(no_size.next()),
            Some(size) => {
                let group = by_size.remove(&size).unwrap_or_default();
                if group.len() == 1 || group.iter().all(|p| settled.contains(p)) {
                    kept.extend(group);
                    continue;
                }
                let mut digests: HashSet<String> = HashSet::new();
                for path in group {
                    if collector.expired() {
                        collector.truncated = true;
                        kept.push(path);
                        continue;
                    }
                    match content_digest(&path) {
                        Some(digest) if !digests.insert(digest.clone()) => {
                            collector.unsettle("muse", &path);
                            continue;
                        }
                        _ => kept.push(path),
                    }
                }
            }
        }
    }
    kept
}

pub fn collect(
    collector: &mut Collector,
    home: &Path,
    env: &Env,
    extra: &[PathBuf],
    experiments: &[PathBuf],
) -> &'static str {
    let default = home.join(".local").join("share").join("muse").join("sessions");
    let sessions = crate::discover::env_dir(env, "MUSE_SESSIONS_DIR", home);
    let origin = if sessions.is_some() { "env" } else { "default" };
    let sessions = sessions.unwrap_or(default);
    collector.note_root("muse", &sessions, origin);
    let windows: Vec<PathBuf> = crate::discover::windows_data_dirs(env, "muse")
        .into_iter()
        .map(|dir| dir.join("sessions"))
        .collect();
    for path in &windows {
        collector.note_root("muse", path, "default");
    }
    for path in extra {
        collector.note_root("muse", path, "extra");
    }
    for path in experiments {
        collector.note_root("muse", path, "experiment");
    }
    let mut candidates = vec![sessions];
    candidates.extend(windows);
    candidates.extend(extra.iter().cloned());
    candidates.extend(experiments.iter().cloned());
    let directories = fsx::dedup_dirs(&collector.reachable_dirs("muse", &candidates));
    if directories.is_empty() {
        return "not_installed";
    }
    let mut found = Vec::new();
    for directory in &directories {
        let listed = fsx::walk_files(
            "muse",
            directory,
            &|name: &str| name == "session.jsonl",
            collector,
            Some(&holds_no_logs),
        );
        collector.count_root("muse", &util::realpath(directory), &listed);
        found.extend(listed);
        if collector.expired() {
            collector.truncated = true;
            return "ok";
        }
    }
    let candidates = dedupe_copies(collector, found);
    if collector.expired() {
        collector.truncated = true;
        return "ok";
    }
    let candidates = settle_sessions(collector, candidates);
    for group in super::ranked_groups(&candidates, &|p| session_of(p), &|p| {
        std::fs::metadata(p).ok().map(|m| m.len())
    }) {
        if collector.expired() || collector.output_full("muse") {
            collector.truncated = true;
            return "ok";
        }
        let Some(first) = group.first() else {
            continue;
        };
        let key = file_key(first);
        for path in &group {
            if collector.expired() {
                collector.truncated = true;
                return "ok";
            }
            match read_owner(collector, path, &key) {
                Attempt::Done => break,
                Attempt::Cut => return "ok",
                Attempt::Failed => continue,
            }
        }
    }
    "ok"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_outputs_a_session_stores_never_end_the_search_for_logs() {
        let home = tempfile::tempdir().expect("an invented home");
        let session = home.path().join("session-one");
        for folder in ["tool-outputs", ".trash"] {
            std::fs::create_dir_all(session.join(folder)).expect("the folder");
            for index in 0..40 {
                std::fs::write(session.join(folder).join(index.to_string()), "x").expect("the file");
            }
        }
        std::fs::write(session.join("session.jsonl"), "{}\n").expect("the log");
        let mut collector = Collector::new(0, 60.0, serde_json::Map::new());
        collector.walk_entries = 20;
        let accept = |name: &str| name == "session.jsonl";
        let found = fsx::walk_files("muse", home.path(), &accept, &mut collector, Some(&holds_no_logs));
        assert_eq!(
            (found, collector.truncated),
            (vec![session.join("session.jsonl")], false)
        );
    }
}
