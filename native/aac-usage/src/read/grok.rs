use crate::collector::{Collector, Tokens};
use crate::discover::{self, Env};
use crate::fsx;
use crate::util;
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub const KIND: &str = "grok";
const MAX_USAGE_BYTES: u64 = 32 << 20;
const MAX_SIDE_BYTES: u64 = 64 << 10;
const TICKS_PER_USD: f64 = 1e10;
const FORK_MARK: &str = "grok-fork";

struct Session {
    usage: PathBuf,
    dir: PathBuf,
    id: String,
}

struct Part {
    model: String,
    tokens: Tokens,
    cost: f64,
}

struct Turn {
    id: String,
    at: i64,
    parts: Vec<Part>,
}

enum Parsed {
    Turns(Vec<Turn>, bool),
    NotUsage,
}

pub fn grok_home(home: &Path, env: &Env) -> (PathBuf, &'static str) {
    match discover::env_dir(env, "GROK_HOME", home) {
        Some(path) => (path, "env"),
        None => (home.join(".grok"), "default"),
    }
}

fn session_folders(collector: &mut Collector, parent: &Path) -> Vec<PathBuf> {
    match fsx::list_dir(parent) {
        Ok(names) => names
            .into_iter()
            .map(|name| parent.join(name))
            .filter(|path| fsx::is_dir(path) && !fsx::is_link(path))
            .collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(_) => {
            collector.unreadable_folder(KIND, parent);
            Vec::new()
        }
    }
}

fn session_at(dir: PathBuf) -> Option<Session> {
    let usage = dir.join("usage.json");
    if !fsx::regular(&usage) {
        return None;
    }
    let id = dir.file_name()?.to_string_lossy().into_owned();
    Some(Session { usage, dir, id })
}

fn host_sessions(collector: &mut Collector, root: &Path) -> Vec<Session> {
    session_folders(collector, root)
        .into_iter()
        .filter_map(session_at)
        .collect()
}

fn shell_sessions(collector: &mut Collector, root: &Path) -> Vec<Session> {
    let mut found = Vec::new();
    for group in session_folders(collector, root) {
        found.extend(session_folders(collector, &group).into_iter().filter_map(session_at));
    }
    found
}

fn tokens_of(usage: &Map<String, Value>) -> Option<Tokens> {
    let field = |name: &str| match usage.get(name) {
        None | Some(Value::Null) => Some(0.0),
        value => util::non_negative(value),
    };
    let input = util::int_of(field("inputTokens")?);
    let output = util::int_of(field("outputTokens")?);
    let read = util::int_of(field("cachedReadTokens")?);
    let write = util::int_of(field("cacheCreationTokens")?);
    Some([input.saturating_sub(read).saturating_sub(write), output, read, write])
}

fn complete_cost(usage: &Map<String, Value>, outer: &Map<String, Value>) -> f64 {
    let flagged = |map: &Map<String, Value>| {
        map.get("costIsPartial") == Some(&Value::Bool(true)) || map.get("usageIsIncomplete") == Some(&Value::Bool(true))
    };
    if flagged(usage) || flagged(outer) {
        return 0.0;
    }
    match util::non_negative(usage.get("costUsdTicks")) {
        Some(ticks) => ticks / TICKS_PER_USD,
        None => 0.0,
    }
}

fn parts_of(turn: &Map<String, Value>) -> Option<Vec<Part>> {
    if let Some(models) = turn
        .get("modelUsage")
        .and_then(Value::as_object)
        .filter(|m| !m.is_empty())
    {
        let single = models.len() == 1;
        let mut parts = Vec::with_capacity(models.len());
        for (name, usage) in models {
            let usage = usage.as_object()?;
            let model = util::clean_model(Some(&Value::String(name.clone())))?;
            let mut cost = complete_cost(usage, turn);
            if cost == 0.0 && single && !usage.contains_key("costUsdTicks") {
                cost = complete_cost(turn, turn);
            }
            parts.push(Part {
                model,
                tokens: tokens_of(usage)?,
                cost,
            });
        }
        return Some(parts);
    }
    let tokens = tokens_of(turn)?;
    if tokens.iter().all(|count| *count == 0) {
        return Some(Vec::new());
    }
    let model = util::clean_model(turn.get("primaryModelId"))?;
    Some(vec![Part {
        model,
        tokens,
        cost: complete_cost(turn, turn),
    }])
}

fn parse(bytes: &[u8]) -> Parsed {
    let Ok(Value::Object(file)) = serde_json::from_slice::<Value>(bytes) else {
        return Parsed::NotUsage;
    };
    let Some(rows) = file.get("turns").and_then(Value::as_array) else {
        return Parsed::NotUsage;
    };
    let mut unread = false;
    let mut turns = Vec::with_capacity(rows.len());
    for row in rows {
        let Some(row) = row.as_object() else {
            unread = true;
            continue;
        };
        let id = row
            .get("turnId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty() && id.len() <= 256);
        let at = row.get("endedAt").and_then(Value::as_str).and_then(util::iso_ms);
        let parts = parts_of(row);
        match (id, at, parts) {
            (Some(id), Some(at), Some(parts)) => turns.push(Turn {
                id: id.to_owned(),
                at,
                parts,
            }),
            (_, _, Some(parts)) if parts.iter().all(|part| part.tokens.iter().all(|count| *count == 0)) => {}
            _ => unread = true,
        }
    }
    Parsed::Turns(turns, unread)
}

fn fork_parent(session: &Session) -> Option<PathBuf> {
    let bytes = fsx::read_regular(&session.dir.join(FORK_MARK), MAX_SIDE_BYTES)?;
    let parent = std::str::from_utf8(&bytes).ok()?.trim();
    if parent.is_empty() || parent == session.id || parent.contains(['/', '\\']) || parent.starts_with('.') {
        return None;
    }
    let usage = session.dir.parent()?.join(parent).join("usage.json");
    fsx::regular(&usage).then_some(usage)
}

fn inherited(parent: Option<&Path>) -> HashSet<String> {
    let Some(bytes) = parent.and_then(|path| fsx::read_regular(path, MAX_USAGE_BYTES)) else {
        return HashSet::new();
    };
    match parse(&bytes) {
        Parsed::Turns(turns, _) => turns.into_iter().map(|turn| turn.id).collect(),
        Parsed::NotUsage => HashSet::new(),
    }
}

fn parent_stamp(parent: Option<&Path>) -> Option<String> {
    let parent = parent?;
    let print = util::fingerprint(parent)?;
    Some(format!("grok-fork:{}:{}:{}", print.size, print.mtime_ms, print.tail))
}

fn workspace(session: &Session) -> Option<String> {
    let bytes = fsx::read_regular(&session.dir.join("meta.json"), MAX_SIDE_BYTES)?;
    let meta: Value = serde_json::from_slice(&bytes).ok()?;
    util::clean_text(meta.get("workspacePaths")?.as_array()?.first(), 4096)
}

fn read_session(collector: &mut Collector, session: &Session, filekey: &str, skip: &HashSet<String>) -> bool {
    let Some(bytes) = fsx::read_regular(&session.usage, MAX_USAGE_BYTES) else {
        return false;
    };
    let (turns, unread) = match parse(&bytes) {
        Parsed::Turns(turns, unread) => (turns, unread),
        Parsed::NotUsage => return false,
    };
    if unread {
        collector.set_pending(KIND, filekey, |print| print.unread_usage = Some(true));
    }
    let session_key = util::session_key(KIND, Some(&session.id));
    let mut counted = false;
    for turn in turns {
        if skip.contains(&turn.id) || turn.at < collector.min_date_ms {
            continue;
        }
        let Some(hour) = util::hour_label(turn.at, collector.now_ms) else {
            continue;
        };
        for part in turn.parts {
            if part.tokens.iter().all(|count| *count == 0) {
                continue;
            }
            counted = true;
            collector.add(KIND, filekey, &part.model, None, &hour, part.tokens, part.cost);
            collector.sadd(
                KIND,
                filekey,
                session_key.as_deref(),
                &part.model,
                None,
                turn.at,
                part.tokens,
                part.cost,
            );
            let unit = format!("aac-msg-v1:{KIND}:{}:{}", turn.id, part.model);
            let key = util::sha256_hex(unit.as_bytes())[..16].to_string();
            collector.message(
                KIND,
                filekey,
                key,
                turn.at,
                session_key.as_deref(),
                &part.model,
                None,
                part.tokens,
                part.cost,
                None,
            );
        }
    }
    if counted {
        collector.note_session(KIND, &session.id, workspace(session));
    }
    true
}

pub fn collect(collector: &mut Collector, home: &Path, env: &Env) -> &'static str {
    let (root, origin) = grok_home(home, env);
    collector.note_root(KIND, &root, origin);
    let Some(root) = collector
        .reachable_dirs(KIND, std::slice::from_ref(&root))
        .into_iter()
        .next()
    else {
        return "not_installed";
    };
    let host_root = root.join("agent-host").join("sessions");
    let shell_root = root.join("sessions");
    let mut sessions = host_sessions(collector, &host_root);
    sessions.extend(shell_sessions(collector, &shell_root));
    sessions.sort_by(|a, b| a.usage.cmp(&b.usage));
    let listed: Vec<PathBuf> = sessions.iter().map(|session| session.usage.clone()).collect();
    collector.count_root(KIND, &util::realpath(&root), &listed);
    for session in &sessions {
        if collector.expired() {
            collector.truncated = true;
            return "ok";
        }
        let parent = fork_parent(session);
        let stamp = parent_stamp(parent.as_deref());
        let Some(filekey) = collector.note_file(KIND, &session.usage, stamp.as_deref()) else {
            let staged = util::filekey(KIND, &session.usage);
            if collector.is_pending(KIND, &staged) {
                collector.confirm_file(KIND, &staged);
            }
            continue;
        };
        let skip = inherited(parent.as_deref());
        if read_session(collector, session, &filekey, &skip) {
            collector.sent_through(KIND, &filekey, &session.usage, None);
            collector.confirm_file(KIND, &filekey);
        } else {
            collector.read_failure(KIND, filekey.clone());
            collector.drop_file_rows(&HashSet::from([filekey]));
        }
    }
    "ok"
}
