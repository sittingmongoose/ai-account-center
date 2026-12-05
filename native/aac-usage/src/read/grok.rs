use crate::collector::{Collector, Tokens};
use crate::discover::{self, Env};
use crate::fsx;
use crate::util;
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub const KIND: &str = "grok";
const MAX_USAGE_BYTES: u64 = 32 << 20;
const MAX_SIDE_BYTES: u64 = 64 << 10;
const TICKS_PER_USD: f64 = 1e10;
const FORK_MARK: &str = "grok-fork";
pub const UNALLOCATED_MODEL: &str = "aac-unallocated-cost";

struct Session {
    usage: PathBuf,
    dir: PathBuf,
    id: String,
    fork_of: Option<String>,
}

struct Part {
    model: String,
    tokens: Tokens,
    cost: f64,
    stamped: bool,
}

struct Turn {
    id: String,
    at: i64,
    parts: Vec<Part>,
}

struct Usage {
    parts: Vec<Part>,
    partial: bool,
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

fn fork_mark(dir: &Path, id: &str) -> Option<String> {
    let bytes = fsx::read_regular(&dir.join(FORK_MARK), MAX_SIDE_BYTES)?;
    let parent = std::str::from_utf8(&bytes).ok()?.trim();
    (!parent.is_empty() && parent != id && !parent.contains(['/', '\\']) && !parent.starts_with('.'))
        .then(|| parent.to_owned())
}

fn session_at(dir: PathBuf) -> Option<Session> {
    let usage = dir.join("usage.json");
    if !fsx::regular(&usage) {
        return None;
    }
    let id = dir.file_name()?.to_string_lossy().into_owned();
    let fork_of = fork_mark(&dir, &id);
    Some(Session {
        usage,
        dir,
        id,
        fork_of,
    })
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

fn tokens_of(usage: &Map<String, Value>) -> Option<(Tokens, bool)> {
    let field = |name: &str| match usage.get(name) {
        None | Some(Value::Null) => Some(0),
        value => util::non_negative(value).map(util::int_of),
    };
    let input = field("inputTokens")?;
    let output = field("outputTokens")?;
    let read = field("cachedReadTokens")?;
    let write = field("cacheCreationTokens")?;
    let reasoning = field("reasoningTokens")?;
    let total = match usage.get("totalTokens") {
        None | Some(Value::Null) => None,
        value => Some(util::int_of(util::non_negative(value)?)),
    };
    for (write_in_input, reasoning_in_output) in [(true, true), (false, true), (true, false), (false, false)] {
        let Some(uncached) = input
            .checked_sub(read)
            .and_then(|rest| rest.checked_sub(if write_in_input { write } else { 0 }))
        else {
            continue;
        };
        let counted = output.saturating_add(if reasoning_in_output { 0 } else { reasoning });
        let tokens = [uncached, counted, read, write];
        let sum = tokens.iter().fold(0u64, |sum, count| sum.saturating_add(*count));
        if total.is_none_or(|total| total == sum) {
            return Some((tokens, true));
        }
    }
    Some((
        [input.saturating_sub(read).saturating_sub(write), output, read, write],
        false,
    ))
}

fn is_true(map: &Map<String, Value>, key: &str) -> bool {
    map.get(key) == Some(&Value::Bool(true))
}

fn flagged(map: &Map<String, Value>) -> bool {
    is_true(map, "costIsPartial") || is_true(map, "usageIsIncomplete")
}

fn ticks(map: &Map<String, Value>) -> Option<f64> {
    map.get("costUsdTicks")?;
    util::non_negative(map.get("costUsdTicks"))
}

fn allotted(open: &mut [Part], rest: f64) -> Option<Part> {
    for part in open.iter_mut() {
        part.stamped = true;
    }
    match open {
        [only] => {
            only.cost = rest / TICKS_PER_USD;
            None
        }
        _ => (rest > 0.0).then(|| Part {
            model: UNALLOCATED_MODEL.to_owned(),
            tokens: [0; 4],
            cost: rest / TICKS_PER_USD,
            stamped: true,
        }),
    }
}

fn usage_of(turn: &Map<String, Value>) -> Option<Usage> {
    let turn_flagged = flagged(turn);
    let mut partial = is_true(turn, "usageIsIncomplete");
    let Some(models) = turn
        .get("modelUsage")
        .and_then(Value::as_object)
        .filter(|models| !models.is_empty())
    else {
        let (tokens, reconciled) = tokens_of(turn)?;
        if tokens.iter().all(|count| *count == 0) {
            return Some(Usage {
                parts: Vec::new(),
                partial,
            });
        }
        let model = util::clean_model(turn.get("primaryModelId"))?;
        let known = ticks(turn).filter(|_| !turn_flagged);
        return Some(Usage {
            parts: vec![Part {
                model,
                tokens,
                cost: known.unwrap_or(0.0) / TICKS_PER_USD,
                stamped: known.is_some(),
            }],
            partial: partial || !reconciled,
        });
    };
    let mut any_flagged = turn_flagged;
    let mut stamped_total = 0.0;
    let mut parts = Vec::with_capacity(models.len());
    let mut open = Vec::new();
    for (name, usage) in models {
        let usage = usage.as_object()?;
        let model = util::clean_model(Some(&Value::String(name.clone())))?;
        let (tokens, reconciled) = tokens_of(usage)?;
        partial |= !reconciled || is_true(usage, "usageIsIncomplete");
        let model_flagged = flagged(usage);
        any_flagged |= model_flagged;
        match ticks(usage) {
            Some(cost) if !model_flagged && !turn_flagged => {
                stamped_total += cost;
                parts.push(Part {
                    model,
                    tokens,
                    cost: cost / TICKS_PER_USD,
                    stamped: true,
                });
            }
            _ => open.push(Part {
                model,
                tokens,
                cost: 0.0,
                stamped: false,
            }),
        }
    }
    let rest = ticks(turn)
        .filter(|_| !any_flagged && !open.is_empty())
        .map(|total| total - stamped_total)
        .filter(|rest| *rest >= 0.0);
    let unallocated = rest.and_then(|rest| allotted(&mut open, rest));
    parts.extend(open);
    parts.extend(unallocated);
    Some(Usage { parts, partial })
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
        let usage = usage_of(row);
        let empty = usage.as_ref().is_some_and(|usage| {
            usage
                .parts
                .iter()
                .all(|part| part.tokens.iter().all(|count| *count == 0))
        });
        match (id, at, usage) {
            (Some(id), Some(at), Some(usage)) => {
                unread |= usage.partial && !empty;
                turns.push(Turn {
                    id: id.to_owned(),
                    at,
                    parts: usage.parts,
                });
            }
            (_, _, Some(_)) if empty => {}
            _ => unread = true,
        }
    }
    Parsed::Turns(turns, unread)
}

fn turn_ids(path: &Path) -> Option<HashSet<String>> {
    match parse(&fsx::read_regular(path, MAX_USAGE_BYTES)?) {
        Parsed::Turns(turns, _) => Some(turns.into_iter().map(|turn| turn.id).collect()),
        Parsed::NotUsage => None,
    }
}

struct Owners {
    order: Vec<usize>,
    rank: HashMap<usize, usize>,
    group: HashMap<usize, String>,
    ids: HashMap<usize, Option<HashSet<String>>>,
    prints: HashMap<usize, String>,
}

impl Owners {
    fn new(sessions: &[Session]) -> Self {
        let by_name: HashMap<(Option<&Path>, &str), usize> = sessions
            .iter()
            .enumerate()
            .map(|(index, session)| ((session.dir.parent(), session.id.as_str()), index))
            .collect();
        let named: HashSet<usize> = sessions
            .iter()
            .filter_map(|session| {
                let parent = session.fork_of.as_deref()?;
                by_name.get(&(session.dir.parent(), parent)).copied()
            })
            .collect();
        let depth = |mut index: usize| {
            let mut hops = 0usize;
            while let Some(parent) = sessions[index].fork_of.as_deref() {
                hops += 1;
                match by_name.get(&(sessions[index].dir.parent(), parent)) {
                    Some(next) if hops <= sessions.len() => index = *next,
                    _ => break,
                }
            }
            hops
        };
        let mut order: Vec<usize> = (0..sessions.len())
            .filter(|index| sessions[*index].fork_of.is_some() || named.contains(index))
            .collect();
        order.sort_by_cached_key(|index| {
            (
                depth(*index),
                sessions[*index].id.clone(),
                sessions[*index].usage.clone(),
            )
        });
        let rank = order.iter().enumerate().map(|(rank, index)| (*index, rank)).collect();
        let root = |mut index: usize| {
            let mut hops = 0usize;
            loop {
                let session = &sessions[index];
                let Some(parent) = session.fork_of.as_deref() else {
                    return (session.dir.parent().map(Path::to_path_buf), session.id.clone());
                };
                hops += 1;
                match by_name.get(&(session.dir.parent(), parent)) {
                    Some(next) if hops <= sessions.len() => index = *next,
                    _ => return (session.dir.parent().map(Path::to_path_buf), parent.to_owned()),
                }
            }
        };
        let group = order
            .iter()
            .map(|index| {
                let (folder, id) = root(*index);
                let folder = folder
                    .map(|folder| folder.to_string_lossy().into_owned())
                    .unwrap_or_default();
                (*index, format!("{folder}\0{id}"))
            })
            .collect();
        Self {
            order,
            rank,
            group,
            ids: HashMap::new(),
            prints: HashMap::new(),
        }
    }

    fn above(&self, index: usize, sessions: &[Session]) -> &[usize] {
        match (sessions[index].fork_of.as_ref(), self.rank.get(&index)) {
            (Some(_), Some(rank)) => &self.order[..*rank],
            _ => &[],
        }
    }

    fn stamp(&mut self, index: usize, sessions: &[Session]) -> Option<String> {
        let above = self.above(index, sessions).to_vec();
        if above.is_empty() {
            return None;
        }
        let mut text = String::new();
        for owner in above {
            let print = self.prints.entry(owner).or_insert_with(|| {
                let session = &sessions[owner];
                match util::fingerprint(&session.usage) {
                    Some(print) => format!("{}:{}:{}:{}\n", session.id, print.size, print.mtime_ms, print.tail),
                    None => format!("{}:-\n", session.id),
                }
            });
            text.push_str(print);
        }
        Some(format!("grok-owners:{}", &util::sha256_hex(text.as_bytes())[..32]))
    }

    fn unresolved(&mut self, index: usize, sessions: &[Session]) -> bool {
        let group = self.group.get(&index).cloned();
        for owner in self.above(index, sessions).to_vec() {
            if self.group.get(&owner) != group.as_ref() {
                continue;
            }
            let ids = self
                .ids
                .entry(owner)
                .or_insert_with(|| turn_ids(&sessions[owner].usage));
            if ids.is_none() {
                return true;
            }
        }
        false
    }

    fn skip(&mut self, index: usize, sessions: &[Session]) -> HashSet<String> {
        let mut skip = HashSet::new();
        for owner in self.above(index, sessions).to_vec() {
            let ids = self
                .ids
                .entry(owner)
                .or_insert_with(|| turn_ids(&sessions[owner].usage));
            if let Some(ids) = ids {
                skip.extend(ids.iter().cloned());
            }
        }
        skip
    }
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
            let used = part.tokens.iter().any(|count| *count > 0);
            if !used {
                if part.stamped && part.cost > 0.0 {
                    collector.add_stamped(KIND, filekey, &part.model, &hour, part.tokens, part.cost, 0);
                    collector.sadd_stamped(
                        KIND,
                        filekey,
                        session_key.as_deref(),
                        &part.model,
                        turn.at,
                        part.tokens,
                        part.cost,
                        0,
                    );
                }
                continue;
            }
            counted = true;
            if part.stamped {
                collector.add_stamped(KIND, filekey, &part.model, &hour, part.tokens, part.cost, 1);
                collector.sadd_stamped(
                    KIND,
                    filekey,
                    session_key.as_deref(),
                    &part.model,
                    turn.at,
                    part.tokens,
                    part.cost,
                    1,
                );
            } else {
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
            }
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
    let mut owners = Owners::new(&sessions);
    for (index, session) in sessions.iter().enumerate() {
        if collector.expired() {
            collector.truncated = true;
            return "ok";
        }
        let stamp = owners.stamp(index, &sessions);
        let Some(filekey) = collector.note_file(KIND, &session.usage, stamp.as_deref()) else {
            let staged = util::filekey(KIND, &session.usage);
            if collector.is_pending(KIND, &staged) {
                collector.confirm_file(KIND, &staged);
            }
            continue;
        };
        if owners.unresolved(index, &sessions) {
            collector.read_failure(KIND, filekey.clone());
            collector.drop_file_rows(&HashSet::from([filekey]));
            continue;
        }
        let skip = owners.skip(index, &sessions);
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
