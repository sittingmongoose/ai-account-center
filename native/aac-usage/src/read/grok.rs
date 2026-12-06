use crate::collector::{Collector, MAX_MESSAGES, MAX_ROWS, Tokens};
use crate::discover::{self, Env};
use crate::fsx;
use crate::util;
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

pub const KIND: &str = "grok";
const MAX_USAGE_BYTES: u64 = 32 << 20;
const MAX_SIDE_BYTES: u64 = 64 << 10;
const TICKS_PER_USD: f64 = 1e10;
const FORK_MARK: &str = "grok-fork";
pub const UNALLOCATED_MODEL: &str = "aac-unallocated-cost";
pub const MAX_PASS_FILES: usize = 20_000;
pub const MAX_PASS_BYTES: u64 = 1 << 30;
const TOTAL_FIELDS: [&str; 5] = [
    "inputTokens",
    "outputTokens",
    "cachedReadTokens",
    "cacheCreationTokens",
    "reasoningTokens",
];

struct Session {
    usage: PathBuf,
    dir: PathBuf,
    id: String,
    fork_of: Option<String>,
    mark_known: bool,
    listed: bool,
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

enum Loaded {
    Turns(Vec<Turn>, bool),
    Failed,
    Unread,
}

struct Pass {
    files: usize,
    bytes: u64,
    max_files: usize,
    max_bytes: u64,
    cut: bool,
    whole: bool,
}

impl Pass {
    fn new(max_files: usize, max_bytes: u64) -> Self {
        Self {
            files: 0,
            bytes: 0,
            max_files,
            max_bytes,
            cut: false,
            whole: true,
        }
    }

    fn doubt(&mut self) {
        self.whole = false;
    }

    fn halt(&mut self, collector: &Collector) -> bool {
        if collector.expired() || self.files >= self.max_files || self.bytes >= self.max_bytes {
            self.cut = true;
            self.whole = false;
        }
        self.cut
    }
}

fn missing(error: &io::Error) -> bool {
    matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory)
}

fn read_capped(path: &Path, limit: u64) -> io::Result<Option<Vec<u8>>> {
    let file = fsx::open_regular(path)?;
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= limit).then_some(bytes))
}

pub fn grok_home(home: &Path, env: &Env) -> (PathBuf, &'static str) {
    match discover::env_dir(env, "GROK_HOME", home) {
        Some(path) => (path, "env"),
        None => (home.join(".grok"), "default"),
    }
}

fn session_folders(collector: &mut Collector, pass: &mut Pass, parent: &Path) -> Vec<PathBuf> {
    let names = match fsx::list_dir(parent) {
        Ok(names) => names,
        Err(error) if missing(&error) => return Vec::new(),
        Err(_) => {
            collector.unreadable_folder(KIND, parent);
            pass.doubt();
            return Vec::new();
        }
    };
    let mut folders = Vec::new();
    for name in names {
        let path = parent.join(name);
        if fsx::is_link(&path) {
            continue;
        }
        match fsx::metadata(&path) {
            Ok(meta) if meta.is_dir() => folders.push(path),
            Ok(_) => {}
            Err(error) if missing(&error) => {}
            Err(_) => {
                collector.unreadable_folder(KIND, &path);
                pass.doubt();
            }
        }
    }
    folders
}

fn fork_mark(dir: &Path, id: &str) -> Result<Option<String>, ()> {
    let bytes = match read_capped(&dir.join(FORK_MARK), MAX_SIDE_BYTES) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Ok(None),
        Err(error) if missing(&error) => return Ok(None),
        Err(_) => return Err(()),
    };
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return Ok(None);
    };
    let parent = text.trim();
    Ok(
        (!parent.is_empty() && parent != id && !parent.contains(['/', '\\']) && !parent.starts_with('.'))
            .then(|| parent.to_owned()),
    )
}

fn session_at(collector: &mut Collector, pass: &mut Pass, dir: PathBuf) -> Option<Session> {
    let usage = dir.join("usage.json");
    let listed = match fsx::metadata(&usage) {
        Ok(meta) if meta.is_file() => !fsx::placeholder(&meta),
        Ok(_) => return None,
        Err(error) if missing(&error) => return None,
        Err(_) => false,
    };
    if !listed {
        collector.read_failure(KIND, util::filekey(KIND, &usage));
        pass.doubt();
    }
    let id = dir.file_name()?.to_string_lossy().into_owned();
    let (fork_of, mark_known) = match fork_mark(&dir, &id) {
        Ok(parent) => (parent, true),
        Err(()) => {
            pass.doubt();
            (None, false)
        }
    };
    Some(Session {
        usage,
        dir,
        id,
        fork_of,
        mark_known,
        listed,
    })
}

fn host_sessions(collector: &mut Collector, pass: &mut Pass, root: &Path) -> Vec<Session> {
    let mut found = Vec::new();
    for dir in session_folders(collector, pass, root) {
        found.extend(session_at(collector, pass, dir));
    }
    found
}

fn shell_sessions(collector: &mut Collector, pass: &mut Pass, root: &Path) -> Vec<Session> {
    let mut found = Vec::new();
    for group in session_folders(collector, pass, root) {
        for dir in session_folders(collector, pass, &group) {
            found.extend(session_at(collector, pass, dir));
        }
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

fn count(map: &Map<String, Value>, field: &str) -> Option<Option<u64>> {
    match map.get(field) {
        None | Some(Value::Null) => Some(None),
        value => util::non_negative(value).map(|value| Some(util::int_of(value))),
    }
}

fn totals_disagree(turn: &Map<String, Value>, models: &Map<String, Value>) -> bool {
    let models: Vec<&Map<String, Value>> = models.values().filter_map(Value::as_object).collect();
    let sum = |field: &str, missing_is_zero: bool| -> Option<u64> {
        let mut sum = 0u64;
        for model in &models {
            match count(model, field)? {
                Some(value) => sum = sum.saturating_add(value),
                None if missing_is_zero => {}
                None => return None,
            }
        }
        Some(sum)
    };
    let differs = |field: &str, missing_is_zero: bool| match count(turn, field) {
        None => true,
        Some(None) => false,
        Some(Some(total)) => sum(field, missing_is_zero).is_some_and(|sum| sum != total),
    };
    TOTAL_FIELDS.iter().any(|field| differs(field, true)) || differs("totalTokens", false)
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
    partial |= totals_disagree(turn, models);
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

fn load(pass: &mut Pass, session: &Session) -> Loaded {
    if !session.listed {
        return Loaded::Failed;
    }
    pass.files += 1;
    match read_capped(&session.usage, MAX_USAGE_BYTES) {
        Ok(Some(bytes)) => {
            pass.bytes = pass.bytes.saturating_add(bytes.len() as u64);
            match parse(&bytes) {
                Parsed::Turns(turns, unread) => Loaded::Turns(turns, unread),
                Parsed::NotUsage => Loaded::Unread,
            }
        }
        Ok(None) => {
            pass.bytes = pass.bytes.saturating_add(MAX_USAGE_BYTES);
            Loaded::Unread
        }
        Err(_) => Loaded::Failed,
    }
}

struct Owners {
    order: Vec<usize>,
    rank: HashMap<usize, usize>,
    group: HashMap<usize, String>,
    dangling: HashSet<usize>,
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
        let walk = |mut index: usize| {
            let mut hops = 0usize;
            loop {
                let session = &sessions[index];
                let Some(parent) = session.fork_of.as_deref() else {
                    return (
                        hops,
                        session.dir.parent().map(Path::to_path_buf),
                        session.id.clone(),
                        false,
                    );
                };
                hops += 1;
                match by_name.get(&(session.dir.parent(), parent)) {
                    Some(next) if hops <= sessions.len() => index = *next,
                    Some(_) => {
                        return (
                            hops,
                            session.dir.parent().map(Path::to_path_buf),
                            parent.to_owned(),
                            false,
                        );
                    }
                    None => {
                        return (
                            hops,
                            session.dir.parent().map(Path::to_path_buf),
                            parent.to_owned(),
                            true,
                        );
                    }
                }
            }
        };
        let mut order: Vec<usize> = (0..sessions.len())
            .filter(|index| sessions[*index].fork_of.is_some() || named.contains(index))
            .collect();
        order.sort_by_cached_key(|index| {
            (
                walk(*index).0,
                sessions[*index].id.clone(),
                sessions[*index].usage.clone(),
            )
        });
        let rank = order.iter().enumerate().map(|(rank, index)| (*index, rank)).collect();
        let mut group = HashMap::new();
        let mut dangling = HashSet::new();
        for index in &order {
            let (_, folder, id, absent) = walk(*index);
            let folder = folder
                .map(|folder| folder.to_string_lossy().into_owned())
                .unwrap_or_default();
            group.insert(*index, format!("{folder}\0{id}"));
            if absent {
                dangling.insert(*index);
            }
        }
        Self {
            order,
            rank,
            group,
            dangling,
        }
    }

    fn above(&self, index: usize, sessions: &[Session]) -> &[usize] {
        match (sessions[index].fork_of.as_ref(), self.rank.get(&index)) {
            (Some(_), Some(rank)) => &self.order[..*rank],
            _ => &[],
        }
    }

    fn unresolved(&self, index: usize, sessions: &[Session], loaded: &[Loaded]) -> bool {
        let doubtful = |member: usize| !sessions[member].mark_known || !matches!(loaded[member], Loaded::Turns(..));
        if !sessions[index].mark_known {
            return true;
        }
        let group = self.group.get(&index);
        self.above(index, sessions)
            .iter()
            .any(|owner| self.group.get(owner) == group && doubtful(*owner))
    }

    fn skip(&self, index: usize, sessions: &[Session], loaded: &[Loaded]) -> HashSet<String> {
        let group = self.group.get(&index);
        let mut skip = HashSet::new();
        for owner in self.above(index, sessions) {
            if self.group.get(owner) != group {
                continue;
            }
            if let Loaded::Turns(turns, _) = &loaded[*owner] {
                skip.extend(turns.iter().map(|turn| turn.id.clone()));
            }
        }
        skip
    }
}

fn workspace(pass: &mut Pass, session: &Session) -> Option<String> {
    let bytes = match read_capped(&session.dir.join("meta.json"), MAX_SIDE_BYTES) {
        Ok(bytes) => bytes?,
        Err(error) if missing(&error) || error.kind() == io::ErrorKind::InvalidInput => return None,
        Err(_) => {
            pass.doubt();
            return None;
        }
    };
    pass.bytes = pass.bytes.saturating_add(bytes.len() as u64);
    let meta: Value = serde_json::from_slice(&bytes).ok()?;
    util::clean_text(meta.get("workspacePaths")?.as_array()?.first(), 4096)
}

struct Out<'a> {
    turn: &'a str,
    at: i64,
    hour: String,
    part: &'a Part,
}

fn outputs<'a>(turns: &'a [Turn], skip: &HashSet<String>, min_ms: i64, now_ms: i64) -> Vec<Out<'a>> {
    let mut out = Vec::new();
    for turn in turns {
        if skip.contains(&turn.id) || turn.at < min_ms {
            continue;
        }
        let Some(hour) = util::hour_label(turn.at, now_ms) else {
            continue;
        };
        for part in &turn.parts {
            let used = part.tokens.iter().any(|count| *count > 0);
            if used || part.stamped && part.cost > 0.0 {
                out.push(Out {
                    turn: &turn.id,
                    at: turn.at,
                    hour: hour.clone(),
                    part,
                });
            }
        }
    }
    out
}

fn used(out: &Out) -> bool {
    out.part.tokens.iter().any(|count| *count > 0)
}

fn unit(out: &Out) -> String {
    let unit = format!("aac-msg-v1:{KIND}:{}:{}", out.turn, out.part.model);
    util::sha256_hex(unit.as_bytes())[..16].to_string()
}

fn prefix_digest(units: &[String]) -> String {
    util::sha256_hex(units.join("\n").as_bytes())
}

fn output_digest(out: &[Out], cwd: Option<&str>) -> String {
    let mut text = String::new();
    for item in out {
        let part = item.part;
        text.push_str(&format!(
            "{}\t{}\t{}\t{}\t{:?}\t{}\t{}\n",
            item.turn,
            item.at,
            item.hour,
            part.model,
            part.tokens,
            part.cost.to_bits(),
            part.stamped
        ));
    }
    text.push_str(cwd.unwrap_or(""));
    format!("grok-out:{}", &util::sha256_hex(text.as_bytes())[..32])
}

fn rows_needed(out: &[Out]) -> usize {
    out.iter()
        .map(|item| (&item.part.model, &item.hour, item.part.stamped, item.part.cost > 0.0))
        .collect::<HashSet<_>>()
        .len()
}

fn send_messages(collector: &mut Collector, filekey: &str, session_key: Option<&str>, out: &[Out], same: bool) -> bool {
    let units: Vec<(&Out, String)> = out
        .iter()
        .filter(|item| used(item))
        .map(|item| (item, unit(item)))
        .collect();
    let keys: Vec<String> = units.iter().map(|(_, key)| key.clone()).collect();
    let prior = collector
        .prior_print(KIND, filekey)
        .and_then(|prior| Some((prior.msg_through()?, prior.msg_head().map(|head| head.to_hex_string()))));
    if !collector.messages_wanted {
        if let Some((through, head)) = prior {
            collector.set_pending(KIND, filekey, |print| {
                print.msg_through = Some(through);
                print.msg_head = head;
            });
        }
        return true;
    }
    let start = prior
        .and_then(|(through, head)| {
            let through = usize::try_from(through).ok().filter(|through| *through <= keys.len())?;
            match head {
                Some(head) => (prefix_digest(&keys[..through]) == head).then_some(through),
                None => same.then_some(through),
            }
        })
        .unwrap_or(0);
    let mut through = start;
    for (index, (item, key)) in units.iter().enumerate().skip(start) {
        if collector.messages.len() >= MAX_MESSAGES {
            collector.messages_cut = true;
            break;
        }
        collector.message(
            KIND,
            filekey,
            key.clone(),
            item.at,
            session_key,
            &item.part.model,
            None,
            item.part.tokens,
            item.part.cost,
            Some(index as u64),
        );
        through += 1;
    }
    let head = prefix_digest(&keys[..through]);
    collector.set_pending(KIND, filekey, |print| {
        print.msg_through = Some(through as u64);
        print.msg_head = Some(head);
    });
    through == keys.len()
}

fn send_rows(collector: &mut Collector, filekey: &str, session_key: Option<&str>, out: &[Out]) {
    for item in out {
        let part = item.part;
        let events = u64::from(used(item));
        if part.stamped {
            collector.add_stamped(KIND, filekey, &part.model, &item.hour, part.tokens, part.cost, events);
            collector.sadd_stamped(
                KIND,
                filekey,
                session_key,
                &part.model,
                item.at,
                part.tokens,
                part.cost,
                events,
            );
        } else {
            collector.add(KIND, filekey, &part.model, None, &item.hour, part.tokens, part.cost);
            collector.sadd(
                KIND,
                filekey,
                session_key,
                &part.model,
                None,
                item.at,
                part.tokens,
                part.cost,
            );
        }
    }
}

fn deliver(
    collector: &mut Collector,
    pass: &mut Pass,
    session: &Session,
    turns: &[Turn],
    unread: bool,
    skip: &HashSet<String>,
    promoted: bool,
) -> bool {
    let cwd = workspace(pass, session);
    let out = outputs(turns, skip, collector.min_date_ms, collector.now_ms);
    let stamp = output_digest(&out, cwd.as_deref());
    let filekey = util::filekey(KIND, &session.usage);
    collector.note_file(KIND, &session.usage, Some(&stamp));
    let Some(print) = collector.pending.get(KIND).and_then(|prints| prints.get(&filekey)) else {
        pass.doubt();
        return false;
    };
    let prior = collector.prior_print(KIND, &filekey);
    let same = util::same_prior_print(prior, print);
    let unchanged = same && prior.is_some_and(|prior| prior.read_through().is_none());
    if unread {
        collector.set_pending(KIND, &filekey, |print| print.unread_usage = Some(true));
        pass.doubt();
    }
    let session_key = util::session_key(KIND, Some(&session.id));
    let messages_done = send_messages(collector, &filekey, session_key.as_deref(), &out, same);
    if !messages_done {
        pass.doubt();
    }
    if !unchanged {
        let room = MAX_ROWS.saturating_sub(collector.row_list.len());
        if rows_needed(&out) > room || promoted && !(messages_done && pass.whole) {
            collector.reopen_file(KIND, &filekey);
            pass.doubt();
            return false;
        }
        send_rows(collector, &filekey, session_key.as_deref(), &out);
        if out.iter().any(used) {
            collector.note_session(KIND, &session.id, cwd);
        }
    }
    collector.confirm_file(KIND, &filekey);
    !unchanged
}

pub fn collect(collector: &mut Collector, home: &Path, env: &Env) -> &'static str {
    collect_within(collector, home, env, Pass::new(MAX_PASS_FILES, MAX_PASS_BYTES))
}

fn collect_within(collector: &mut Collector, home: &Path, env: &Env, mut pass: Pass) -> &'static str {
    let shared = std::mem::take(&mut collector.files_seen);
    let cut_before = collector.truncated;
    let mut promoted = Vec::new();
    let state = read_all(collector, &mut pass, &mut promoted, home, env);
    collector.files_seen = shared;
    let partial = !pass.whole || collector.row_cap || collector.expired() || collector.truncated && !cut_before;
    if partial {
        collector.usage_partial.insert(KIND.to_owned());
        for filekey in promoted {
            collector.drop_file_rows(&HashSet::from([filekey.clone()]));
            collector.reopen_file(KIND, &filekey);
        }
    }
    state
}

fn read_all(
    collector: &mut Collector,
    pass: &mut Pass,
    promoted: &mut Vec<String>,
    home: &Path,
    env: &Env,
) -> &'static str {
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
    let mut sessions = host_sessions(collector, pass, &host_root);
    sessions.extend(shell_sessions(collector, pass, &shell_root));
    sessions.sort_by(|a, b| a.usage.cmp(&b.usage));
    let listed: Vec<PathBuf> = sessions
        .iter()
        .filter(|session| session.listed)
        .map(|session| session.usage.clone())
        .collect();
    collector.count_root(KIND, &util::realpath(&root), &listed);
    let mut loaded = Vec::with_capacity(sessions.len());
    for session in &sessions {
        if pass.halt(collector) {
            break;
        }
        let file = load(pass, session);
        match file {
            Loaded::Turns(..) => {}
            Loaded::Failed | Loaded::Unread if !session.listed => {}
            Loaded::Failed | Loaded::Unread => {
                collector.read_failure(KIND, util::filekey(KIND, &session.usage));
                pass.doubt();
            }
        }
        loaded.push(file);
    }
    if pass.cut {
        return "ok";
    }
    let owners = Owners::new(&sessions);
    let (later, first): (Vec<usize>, Vec<usize>) =
        (0..sessions.len()).partition(|index| owners.dangling.contains(index));
    for index in first.into_iter().chain(later) {
        if collector.expired() {
            pass.cut = true;
            pass.doubt();
            break;
        }
        let session = &sessions[index];
        let Loaded::Turns(turns, unread) = &loaded[index] else {
            continue;
        };
        if owners.unresolved(index, &sessions, &loaded) {
            collector.read_failure(KIND, util::filekey(KIND, &session.usage));
            pass.doubt();
            continue;
        }
        let skip = owners.skip(index, &sessions, &loaded);
        let dangling = owners.dangling.contains(&index);
        if deliver(collector, pass, session, turns, *unread, &skip, dangling) && dangling {
            promoted.push(util::filekey(KIND, &session.usage));
        }
    }
    "ok"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collector::MAX_FILES;
    use std::collections::BTreeMap;

    fn now() -> i64 {
        let since = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        i64::try_from(since.as_millis()).unwrap()
    }

    fn session(home: &Path, id: &str, turns: &[(&str, i64, u64)]) -> PathBuf {
        let folder = home.join(".grok/agent-host/sessions").join(id);
        std::fs::create_dir_all(&folder).unwrap();
        let turns: Vec<Value> = turns
            .iter()
            .map(|(turn, at, input)| {
                serde_json::json!({"turnId": turn, "endedAt": util::iso_from_ms(*at), "primaryModelId": "grok-4.6",
                    "inputTokens": input, "outputTokens": 0, "totalTokens": input})
            })
            .collect();
        let usage = folder.join("usage.json");
        std::fs::write(&usage, serde_json::json!({"sessionId": id, "turns": turns}).to_string()).unwrap();
        usage
    }

    fn env(home: &Path) -> Env {
        Env::from([
            ("HOME".to_owned(), home.to_string_lossy().into_owned()),
            ("PATH".to_owned(), String::new()),
        ])
    }

    fn input(collector: &Collector) -> u64 {
        collector.row_list.iter().map(|row| row.tokens[0]).sum()
    }

    #[test]
    fn a_turn_ahead_of_a_skewed_clock_is_counted_by_a_later_pass_over_the_unchanged_file() {
        let home = tempfile::tempdir().unwrap();
        let now = now();
        session(home.path(), "s-skew", &[("t-1", now - 30 * 60_000, 75)]);
        let mut skewed = Collector::new(0, 60.0, Map::new());
        skewed.now_ms -= 2 * 3_600_000;
        collect(&mut skewed, home.path(), &env(home.path()));
        assert_eq!(input(&skewed), 0, "the turn is ahead of this clock");
        let (key, print) = skewed.fresh[KIND].iter().next().expect("the session is confirmed");
        let (key, print) = (key.clone(), print.to_json());
        let prior = serde_json::json!({ KIND: { key.clone(): print } });
        let mut later = Collector::new(0, 60.0, prior.as_object().unwrap().clone());
        collect(&mut later, home.path(), &env(home.path()));
        assert_eq!(input(&later), 75, "nothing was confirmed, so the next pass counts it");
        assert!(!later.usage_partial.contains(KIND));
    }

    #[test]
    fn another_tools_cut_neither_stops_nor_completes_grok_build() {
        let home = tempfile::tempdir().unwrap();
        session(home.path(), "s-1", &[("t-1", now() - 3_600_000, 100)]);
        let mut collector = Collector::new(0, 60.0, Map::new());
        collector.files_seen = MAX_FILES;
        collector.truncated = true;
        collect(&mut collector, home.path(), &env(home.path()));
        assert_eq!(input(&collector), 100, "Grok Build has its own budget");
        assert_eq!(collector.fresh[KIND].len(), 1, "the session is confirmed");
        assert!(
            !collector.usage_partial.contains(KIND),
            "a whole Grok Build read is complete"
        );
        assert_eq!(collector.files_seen, MAX_FILES, "the shared count is left as it was");
    }

    #[test]
    fn a_grok_build_cut_never_reads_complete_and_confirms_nothing() {
        let home = tempfile::tempdir().unwrap();
        let at = now() - 3_600_000;
        session(home.path(), "s-1", &[("t-1", at, 100)]);
        session(home.path(), "s-2", &[("t-2", at, 50)]);
        for (files, bytes) in [(1, MAX_PASS_BYTES), (MAX_PASS_FILES, 10)] {
            let mut collector = Collector::new(0, 60.0, Map::new());
            collect_within(&mut collector, home.path(), &env(home.path()), Pass::new(files, bytes));
            assert!(
                collector.usage_partial.contains(KIND),
                "a cut Grok Build read is partial"
            );
            assert!(
                collector.row_list.is_empty(),
                "a cut pass sends nothing that could replace saved rows"
            );
            assert!(collector.fresh.get(KIND).is_none_or(BTreeMap::is_empty));
        }
    }

    fn raw_session(home: &Path, id: &str, turns: Vec<Value>) -> PathBuf {
        let folder = home.join(".grok/agent-host/sessions").join(id);
        std::fs::create_dir_all(&folder).unwrap();
        let usage = folder.join("usage.json");
        std::fs::write(&usage, serde_json::json!({"sessionId": id, "turns": turns}).to_string()).unwrap();
        usage
    }

    fn priced(turn: &str, at: i64, model: &str, input: u64, ticks: u64) -> Value {
        serde_json::json!({"turnId": turn, "endedAt": util::iso_from_ms(at), "primaryModelId": model,
            "inputTokens": input, "outputTokens": 0, "totalTokens": input, "costUsdTicks": ticks})
    }

    fn grok_rows(collector: &Collector) -> Vec<&crate::collector::Row> {
        collector.row_list.iter().filter(|row| row.kind == KIND).collect()
    }

    #[test]
    fn the_last_file_of_a_pass_is_held_to_what_is_left_of_the_byte_budget() {
        let home = tempfile::tempdir().unwrap();
        let usage = session(home.path(), "s-1", &[("t-1", now() - 3_600_000, 100)]);
        let size = std::fs::metadata(&usage).unwrap().len();
        let mut over = Collector::new(0, 60.0, Map::new());
        collect_within(
            &mut over,
            home.path(),
            &env(home.path()),
            Pass::new(MAX_PASS_FILES, size - 1),
        );
        assert!(
            over.usage_partial.contains(KIND),
            "a file past the budget is a cut pass"
        );
        assert_eq!(input(&over), 0, "nothing over the budget is committed");
        assert!(over.fresh.get(KIND).is_none_or(BTreeMap::is_empty));
        let mut exact = Collector::new(0, 60.0, Map::new());
        collect_within(
            &mut exact,
            home.path(),
            &env(home.path()),
            Pass::new(MAX_PASS_FILES, size),
        );
        assert_eq!(input(&exact), 100, "a file that fits exactly is read");
        assert!(!exact.usage_partial.contains(KIND), "an exact fit is complete");
        assert_eq!(exact.fresh[KIND].len(), 1);
    }

    #[test]
    fn a_full_session_row_table_leaves_the_session_for_a_pass_with_room() {
        let home = tempfile::tempdir().unwrap();
        session(home.path(), "s-1", &[("t-1", now() - 3_600_000, 100)]);
        let mut full = Collector::new(0, 60.0, Map::new());
        full.truncated = true;
        for index in 0..crate::collector::MAX_SROWS {
            full.srow_list.push(crate::collector::SessionRow {
                kind: "devin".to_owned(),
                filekey: format!("devin-{index}"),
                session: format!("session-{index}"),
                model: "m".to_owned(),
                provider: None,
                first: 0,
                last: 0,
                tokens: [1, 0, 0, 0],
                cost: 0.0,
                events: 1,
                stamped: false,
            });
        }
        collect(&mut full, home.path(), &env(home.path()));
        assert!(
            full.usage_partial.contains(KIND),
            "a breakdown that has no room is a partial read"
        );
        assert!(
            grok_rows(&full).is_empty(),
            "nothing is sent without its session breakdown"
        );
        let confirmed = full.fresh.get(KIND).cloned().unwrap_or_default();
        assert!(confirmed.is_empty(), "the file stays open for the next pass");
        let prior: Map<String, Value> = confirmed
            .into_iter()
            .map(|(key, print)| (key, print.to_json()))
            .collect();
        let prior = serde_json::json!({ KIND: prior });
        let mut room = Collector::new(0, 60.0, prior.as_object().unwrap().clone());
        collect(&mut room, home.path(), &env(home.path()));
        let session_input: u64 = room
            .srow_list
            .iter()
            .filter(|row| row.kind == KIND)
            .map(|row| row.tokens[0])
            .sum();
        assert_eq!(session_input, 100, "the next pass with room sends the breakdown");
        assert_eq!(input(&room), 100);
        assert!(!room.usage_partial.contains(KIND));
    }

    #[test]
    fn a_stamped_zero_and_a_stamped_charge_of_one_hour_take_the_one_row_the_collector_groups_them_in() {
        let home = tempfile::tempdir().unwrap();
        let at = now() - 3_600_000;
        raw_session(
            home.path(),
            "s-1",
            vec![
                priced("t-1", at, "grok-4.6", 1, 0),
                priced("t-2", at, "grok-4.6", 2, 100_000_000),
            ],
        );
        let mut collector = Collector::new(0, 60.0, Map::new());
        for index in 0..MAX_ROWS - 1 {
            collector.row_list.push(crate::collector::Row {
                kind: "devin".to_owned(),
                filekey: format!("devin-{index}"),
                model: "m".to_owned(),
                provider: None,
                hour: "2026-12-01 00:00".to_owned(),
                session: None,
                tokens: [1, 0, 0, 0],
                cost: 0.0,
                events: 1,
                stamped: false,
            });
        }
        collect(&mut collector, home.path(), &env(home.path()));
        let rows = grok_rows(&collector);
        assert_eq!(rows.len(), 1, "one stamped class, one row");
        assert_eq!(rows[0].tokens[0], 3);
        assert!(!collector.usage_partial.contains(KIND), "an exact fit is complete");
    }

    #[test]
    fn a_file_whose_real_rows_fit_the_limit_is_read_whole() {
        let home = tempfile::tempdir().unwrap();
        let start = now() - 3_600_000;
        let mut turns = Vec::new();
        for hour in 0..736i64 {
            for model in 0..34 {
                let at = start - hour * 3_600_000;
                let name = format!("grok-m{model:02}");
                turns.push(priced(&format!("t-{hour}-{model}-a"), at, &name, 1, 0));
                turns.push(priced(&format!("t-{hour}-{model}-b"), at, &name, 1, 100));
            }
        }
        let usage = raw_session(home.path(), "s-1", turns);
        assert!(std::fs::metadata(&usage).unwrap().len() < MAX_USAGE_BYTES);
        let mut collector = Collector::new(0, 60.0, Map::new());
        collect(&mut collector, home.path(), &env(home.path()));
        assert_eq!(grok_rows(&collector).len(), 25_024);
        assert_eq!(input(&collector), 50_048);
        assert!(!collector.usage_partial.contains(KIND));
    }
}
