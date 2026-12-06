use crate::collector::{self, Collector, MAX_MESSAGES, MAX_ROWS, MAX_SROWS, Tokens};
use crate::discover::{self, Env};
use crate::fsx;
use crate::protocol::{AggregateCursor, AggregateKey};
use crate::util::{self, ReadProgress};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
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

#[derive(PartialEq)]
struct Part {
    model: String,
    tokens: Tokens,
    cost: f64,
    stamped: bool,
}

#[derive(PartialEq)]
struct Turn {
    id: String,
    at: i64,
    parts: Vec<Part>,
}

struct Usage {
    parts: Vec<Part>,
    partial: bool,
    unmeasured: bool,
}

enum Parsed {
    Turns(Vec<Turn>, bool),
    NotUsage,
}

enum Loaded {
    Turns(Vec<Turn>, bool),
    Ids(Vec<String>, bool),
    Failed,
    Unread,
}

impl Loaded {
    fn ids(&self) -> Option<(Vec<&str>, bool)> {
        match self {
            Loaded::Turns(turns, unread) => Some((turns.iter().map(|turn| turn.id.as_str()).collect(), *unread)),
            Loaded::Ids(ids, unread) => Some((ids.iter().map(String::as_str).collect(), *unread)),
            Loaded::Failed | Loaded::Unread => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Want {
    Nothing,
    Ids,
    Turns,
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
        Ok(None) => return Err(()),
        Err(error) if missing(&error) => return Ok(None),
        Err(_) => return Err(()),
    };
    let text = std::str::from_utf8(&bytes).map_err(|_| ())?;
    let parent = text.trim();
    let usable = !parent.is_empty()
        && parent.len() <= 256
        && parent != id
        && !parent.contains(['/', '\\'])
        && !parent.contains(char::is_control)
        && !parent.starts_with('.');
    usable.then(|| Some(parent.to_owned())).ok_or(())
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
        if reasoning_in_output && reasoning > output {
            continue;
        }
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

fn unallocated(ticks: f64) -> Part {
    Part {
        model: UNALLOCATED_MODEL.to_owned(),
        tokens: [0; 4],
        cost: ticks / TICKS_PER_USD,
        stamped: true,
    }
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
        _ => (rest > 0.0).then(|| unallocated(rest)),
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

fn reports_tokens(turn: &Map<String, Value>) -> bool {
    TOTAL_FIELDS
        .iter()
        .chain(&["totalTokens"])
        .any(|field| !matches!(count(turn, field), Some(None | Some(0))))
}

fn charge_withheld(map: &Map<String, Value>, flagged: bool, tokens: &Tokens) -> bool {
    flagged && ticks(map).is_some_and(|ticks| ticks > 0.0) && tokens.iter().all(|count| *count == 0)
}

fn charged(turn: &Map<String, Value>) -> bool {
    let positive = |map: &Map<String, Value>| ticks(map).is_some_and(|ticks| ticks > 0.0);
    positive(turn)
        || turn
            .get("modelUsage")
            .and_then(Value::as_object)
            .is_some_and(|models| models.values().filter_map(Value::as_object).any(positive))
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
        let known = ticks(turn).filter(|_| !turn_flagged);
        if tokens.iter().all(|count| *count == 0) {
            return Some(Usage {
                parts: known
                    .filter(|ticks| *ticks > 0.0)
                    .map(unallocated)
                    .into_iter()
                    .collect(),
                partial: partial || !reconciled,
                unmeasured: partial || reports_tokens(turn) || charge_withheld(turn, turn_flagged, &tokens),
            });
        }
        let model = util::clean_model(turn.get("primaryModelId"))?;
        return Some(Usage {
            parts: vec![Part {
                model,
                tokens,
                cost: known.unwrap_or(0.0) / TICKS_PER_USD,
                stamped: known.is_some(),
            }],
            partial: partial || !reconciled,
            unmeasured: false,
        });
    };
    let mut any_flagged = turn_flagged;
    let mut incomplete = partial;
    let mut withheld = false;
    let mut stamped_total = 0.0;
    let mut parts = Vec::with_capacity(models.len());
    let mut open = Vec::new();
    for (name, usage) in models {
        let usage = usage.as_object()?;
        let model = util::clean_model(Some(&Value::String(name.clone())))?;
        let (tokens, reconciled) = tokens_of(usage)?;
        incomplete |= is_true(usage, "usageIsIncomplete");
        partial |= !reconciled || is_true(usage, "usageIsIncomplete");
        let model_flagged = flagged(usage);
        any_flagged |= model_flagged;
        withheld |= charge_withheld(usage, model_flagged || turn_flagged, &tokens);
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
    let measured = parts
        .iter()
        .chain(&open)
        .any(|part| part.tokens.iter().any(|count| *count > 0));
    withheld |= !measured && charge_withheld(turn, any_flagged, &[0; 4]);
    let rest = ticks(turn)
        .filter(|_| !any_flagged)
        .map(|total| total - stamped_total)
        .filter(|rest| *rest >= 0.0);
    let unallocated = rest.and_then(|rest| allotted(&mut open, rest));
    parts.extend(open);
    parts.extend(unallocated);
    Some(Usage {
        parts,
        partial,
        unmeasured: withheld
            || (!measured
                && (incomplete
                    || reports_tokens(turn)
                    || models.values().filter_map(Value::as_object).any(reports_tokens))),
    })
}

fn parse(bytes: &[u8]) -> Parsed {
    let Ok(Value::Object(file)) = serde_json::from_slice::<Value>(bytes) else {
        return Parsed::NotUsage;
    };
    let Some(rows) = file.get("turns").and_then(Value::as_array) else {
        return Parsed::NotUsage;
    };
    let mut unread = false;
    let mut turns: Vec<Turn> = Vec::with_capacity(rows.len());
    let mut placed: HashMap<String, usize> = HashMap::new();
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
        if usage.as_ref().is_some_and(|usage| usage.unmeasured) {
            return Parsed::NotUsage;
        }
        let empty = !charged(row)
            && usage.as_ref().is_some_and(|usage| {
                usage
                    .parts
                    .iter()
                    .all(|part| part.tokens.iter().all(|count| *count == 0))
            });
        match (id, at, usage) {
            (Some(id), Some(at), Some(usage)) => {
                unread |= usage.partial && !empty;
                let turn = Turn {
                    id: id.to_owned(),
                    at,
                    parts: usage.parts,
                };
                match placed.get(id).copied() {
                    Some(index) if turns[index] == turn => {}
                    Some(index) => {
                        turns[index] = turn;
                        unread = true;
                    }
                    None => {
                        placed.insert(id.to_owned(), turns.len());
                        turns.push(turn);
                    }
                }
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
    let allowance = pass.max_bytes.saturating_sub(pass.bytes);
    match read_capped(&session.usage, MAX_USAGE_BYTES.min(allowance)) {
        Ok(Some(bytes)) => {
            pass.bytes = pass.bytes.saturating_add(bytes.len() as u64);
            match parse(&bytes) {
                Parsed::Turns(turns, unread) => Loaded::Turns(turns, unread),
                Parsed::NotUsage => Loaded::Unread,
            }
        }
        Ok(None) if allowance < MAX_USAGE_BYTES => {
            pass.cut = true;
            pass.whole = false;
            Loaded::Unread
        }
        Ok(None) => {
            pass.bytes = pass.bytes.saturating_add(MAX_USAGE_BYTES);
            Loaded::Unread
        }
        Err(_) => Loaded::Failed,
    }
}

struct Root {
    hops: usize,
    folder: PathBuf,
    id: String,
    gone: bool,
}

fn by_name(sessions: &[Session]) -> HashMap<(Option<&Path>, &str), usize> {
    sessions
        .iter()
        .enumerate()
        .map(|(index, session)| ((session.dir.parent(), session.id.as_str()), index))
        .collect()
}

fn root_of(sessions: &[Session], by_name: &HashMap<(Option<&Path>, &str), usize>, start: usize) -> Option<Root> {
    let mut index = start;
    let mut hops = 0usize;
    let mut visited = HashSet::new();
    loop {
        if !visited.insert(index) {
            return None;
        }
        let session = &sessions[index];
        let folder = session.dir.parent().map(Path::to_path_buf).unwrap_or_default();
        let Some(parent) = session.fork_of.as_deref() else {
            return Some(Root {
                hops,
                folder,
                id: session.id.clone(),
                gone: false,
            });
        };
        hops += 1;
        match by_name.get(&(session.dir.parent(), parent)) {
            Some(next) => index = *next,
            None => {
                return Some(Root {
                    hops,
                    folder,
                    id: parent.to_owned(),
                    gone: true,
                });
            }
        }
    }
}

fn unmark_fork_cycles(sessions: &mut [Session]) {
    let cyclic: Vec<usize> = {
        let by_name = by_name(sessions);
        (0..sessions.len())
            .filter(|index| sessions[*index].mark_known && root_of(sessions, &by_name, *index).is_none())
            .collect()
    };
    for index in cyclic {
        sessions[index].mark_known = false;
    }
}

struct Group {
    usage: PathBuf,
    folder: PathBuf,
    orphan: bool,
    members: Vec<usize>,
}

struct Rooted {
    folder: PathBuf,
    orphan: bool,
    members: Vec<(usize, String, PathBuf, usize)>,
}

fn groups(sessions: &[Session]) -> Vec<Group> {
    let by_name = by_name(sessions);
    let mut found: BTreeMap<PathBuf, Rooted> = BTreeMap::new();
    for (index, session) in sessions.iter().enumerate() {
        if !session.mark_known {
            continue;
        }
        let Some(root) = root_of(sessions, &by_name, index) else {
            continue;
        };
        found
            .entry(root.folder.join(&root.id).join("usage.json"))
            .or_insert_with(|| Rooted {
                folder: root.folder.clone(),
                orphan: root.gone,
                members: Vec::new(),
            })
            .members
            .push((root.hops, session.id.clone(), session.usage.clone(), index));
    }
    found
        .into_iter()
        .map(|(usage, mut rooted)| {
            rooted.members.sort();
            Group {
                usage,
                folder: rooted.folder,
                orphan: rooted.orphan,
                members: rooted.members.into_iter().map(|member| member.3).collect(),
            }
        })
        .collect()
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

struct Member<'a> {
    session: &'a Session,
    turns: &'a [Turn],
    key: Option<String>,
    unread: bool,
}

struct Out<'a> {
    turn: &'a str,
    at: i64,
    hour: String,
    part: &'a Part,
    member: usize,
}

fn outputs<'a>(members: &[Member<'a>], owned: &HashSet<&str>, min_ms: i64, now_ms: i64) -> (Vec<Out<'a>>, bool) {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut out = Vec::new();
    let mut ahead = false;
    for (member, owner) in members.iter().enumerate() {
        for turn in owner.turns {
            if owned.contains(turn.id.as_str()) || !seen.insert(turn.id.as_str()) || turn.at < min_ms {
                continue;
            }
            let Some(hour) = util::hour_label(turn.at, now_ms) else {
                ahead |= turn.at > now_ms;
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
                        member,
                    });
                }
            }
        }
    }
    (out, ahead)
}

fn used(out: &Out) -> bool {
    out.part.tokens.iter().any(|count| *count > 0)
}

fn unit(out: &Out) -> String {
    let unit = format!("aac-msg-v1:{KIND}:{}:{}", out.turn, out.part.model);
    util::sha256_hex(unit.as_bytes())[..16].to_string()
}

fn delivered(out: &Out, key: &str, members: &[Member]) -> String {
    format!(
        "{key}\t{}\t{}\t{:?}\t{}",
        out.at,
        members[out.member].key.as_deref().unwrap_or(""),
        out.part.tokens,
        out.part.cost.to_bits()
    )
}

fn prefix_digest(units: &[String]) -> String {
    util::sha256_hex(units.join("\n").as_bytes())
}

fn group_deps(collector: &Collector, sessions: &[Session], members: &[usize]) -> Option<String> {
    let mut text = String::from("grok-group-v2\n");
    for (place, index) in members.iter().enumerate() {
        let session = &sessions[*index];
        text.push_str(&format!("{}\t{}", session.id, session.fork_of.as_deref().unwrap_or("")));
        if place > 0 {
            if !session.listed {
                return None;
            }
            let print = util::fingerprint(&session.usage)?;
            text.push_str(&format!(
                "\t{}\t{}\t{}\t{}",
                print.size, print.mtime_ms, print.head, print.tail
            ));
        }
        if collector.capture_cwd {
            match fsx::metadata(&session.dir.join("meta.json")) {
                Ok(meta) => text.push_str(&format!("\t{}\t{}", meta.len(), util::mtime_ms(&meta))),
                Err(error) if missing(&error) => text.push_str("\t-"),
                Err(_) => return None,
            }
        }
        text.push('\n');
    }
    Some(format!("grok-group:{}", &util::sha256_hex(text.as_bytes())[..32]))
}

fn folder_print(sessions: &[Session], members: &[usize]) -> Option<String> {
    let mut text = String::from("grok-folder-v1\n");
    for index in members {
        let session = &sessions[*index];
        text.push_str(&format!(
            "{}\t{}\t{}",
            session.id,
            session.fork_of.as_deref().unwrap_or(""),
            session.mark_known
        ));
        if session.listed {
            let print = util::fingerprint(&session.usage)?;
            text.push_str(&format!(
                "\t{}\t{}\t{}\t{}",
                print.size, print.mtime_ms, print.head, print.tail
            ));
        } else {
            text.push_str("\t-");
        }
        text.push('\n');
    }
    Some(util::sha256_hex(text.as_bytes()))
}

fn load_ids(pass: &mut Pass, session: &Session) -> Loaded {
    match load(pass, session) {
        Loaded::Turns(turns, unread) => Loaded::Ids(turns.into_iter().map(|turn| turn.id).collect(), unread),
        other => other,
    }
}

fn rows_needed(out: &[Out], members: &[Member]) -> (usize, usize) {
    let class = |item: &Out| collector::cost_class(item.part.cost, item.part.stamped);
    let hourly: HashSet<(&str, &str, u8)> = out
        .iter()
        .map(|item| (item.part.model.as_str(), item.hour.as_str(), class(item)))
        .collect();
    let session: HashSet<(&str, &str, u8)> = out
        .iter()
        .filter_map(|item| {
            let key = members[item.member].key.as_deref()?;
            Some((key, item.part.model.as_str(), class(item)))
        })
        .collect();
    (hourly.len(), session.len())
}

struct Paged {
    key: AggregateKey,
    hour: Option<String>,
    session: Option<String>,
    model: String,
    span: (i64, i64),
    tokens: Tokens,
    cost: f64,
    events: u64,
    stamped: bool,
}

impl Paged {
    fn add(&mut self, item: &Out) {
        self.span = (self.span.0.min(item.at), self.span.1.max(item.at));
        for (slot, count) in self.tokens.iter_mut().zip(item.part.tokens) {
            *slot += count;
        }
        self.cost += item.part.cost;
        self.events += u64::from(used(item));
    }

    fn keyed(mut self) -> Self {
        let c = self.cost > 0.0;
        let m = self.model.clone();
        self.key = match (&self.hour, &self.session) {
            (Some(h), _) => AggregateKey::Row {
                h: h.clone(),
                p: String::new(),
                m,
                s: String::new(),
                c,
            },
            (None, s) => AggregateKey::Session {
                z: self.span.1,
                s: s.clone().unwrap_or_default(),
                m,
                p: String::new(),
                c,
            },
        };
        self
    }
}

fn paged_rows(out: &[Out], members: &[Member]) -> Vec<Paged> {
    let blank = |item: &Out, hour: Option<String>, session: Option<String>| Paged {
        key: AggregateKey::Row {
            h: String::new(),
            p: String::new(),
            m: String::new(),
            s: String::new(),
            c: false,
        },
        hour,
        session,
        model: item.part.model.clone(),
        span: (item.at, item.at),
        tokens: [0; 4],
        cost: 0.0,
        events: 0,
        stamped: item.part.stamped,
    };
    let mut hourly: BTreeMap<(&str, &str, u8), Paged> = BTreeMap::new();
    let mut sessions: BTreeMap<(&str, &str, u8), Paged> = BTreeMap::new();
    for item in out {
        let class = collector::cost_class(item.part.cost, item.part.stamped);
        hourly
            .entry((item.part.model.as_str(), item.hour.as_str(), class))
            .or_insert_with(|| blank(item, Some(item.hour.clone()), None))
            .add(item);
        if let Some(key) = members[item.member].key.as_deref() {
            sessions
                .entry((key, item.part.model.as_str(), class))
                .or_insert_with(|| blank(item, None, Some(key.to_owned())))
                .add(item);
        }
    }
    let mut rows: Vec<Paged> = hourly
        .into_values()
        .chain(sessions.into_values())
        .map(Paged::keyed)
        .collect();
    rows.sort_by(|a, b| a.key.cmp(&b.key));
    rows
}

fn page_of<'a>(rows: &'a [Paged], after: Option<&AggregateKey>, room: (usize, usize)) -> (&'a [Paged], bool) {
    let start = rows.partition_point(|row| after.is_some_and(|after| row.key <= *after));
    let (mut hourly, mut session) = room;
    let mut end = start;
    while end < rows.len() {
        let run = rows[end..].iter().take_while(|row| row.key == rows[end].key).count();
        let needed = rows[end..end + run].iter().filter(|row| row.hour.is_some()).count();
        if needed > hourly || run - needed > session {
            break;
        }
        hourly -= needed;
        session -= run - needed;
        end += run;
    }
    (&rows[start..end], end == rows.len())
}

fn send_page(collector: &mut Collector, filekey: &str, page: &[Paged]) -> bool {
    let mut kept = true;
    for row in page {
        kept &= match (&row.hour, &row.session) {
            (Some(hour), _) => collector.add_classed(
                KIND,
                filekey,
                &row.model,
                None,
                hour,
                row.tokens,
                row.cost,
                row.events,
                row.stamped,
            ),
            (None, session) if row.stamped => {
                let session = session.as_deref();
                collector.sadd_stamped(
                    KIND, filekey, session, &row.model, row.span.0, row.tokens, row.cost, row.events,
                ) && collector.sadd_stamped(KIND, filekey, session, &row.model, row.span.1, [0; 4], 0.0, 0)
            }
            (None, session) => collector.sadd_range(
                KIND,
                filekey,
                session.as_deref(),
                &row.model,
                None,
                row.span,
                row.tokens,
                row.cost,
                row.events,
            ),
        };
    }
    kept
}

fn send_messages(collector: &mut Collector, filekey: &str, members: &[Member], out: &[Out], same: bool) -> bool {
    let rechecked = collector
        .prior_print(KIND, filekey)
        .is_some_and(|prior| prior.grok_recheck() || prior.grok_messages_left());
    let prior = collector
        .prior_print(KIND, filekey)
        .and_then(|prior| Some((prior.msg_through()?, prior.msg_head().map(|head| head.to_hex_string()))));
    if !collector.messages_wanted {
        let Some((through, head)) = prior else {
            return true;
        };
        collector.set_pending(KIND, filekey, |print| {
            print.msg_through = Some(through);
            print.msg_head = head;
        });
        return same && !rechecked;
    }
    let units: Vec<(&Out, String, String)> = out
        .iter()
        .filter(|item| used(item))
        .map(|item| {
            let key = unit(item);
            let print = delivered(item, &key, members);
            (item, key, print)
        })
        .collect();
    let prints: Vec<String> = units.iter().map(|(_, _, print)| print.clone()).collect();
    let start = prior
        .and_then(|(through, head)| {
            let through = usize::try_from(through)
                .ok()
                .filter(|through| *through <= prints.len())?;
            match head {
                Some(head) => (prefix_digest(&prints[..through]) == head).then_some(through),
                None => same.then_some(through),
            }
        })
        .unwrap_or(0);
    let mut through = start;
    for (index, (item, key, _)) in units.iter().enumerate().skip(start) {
        if collector.messages.len() >= MAX_MESSAGES {
            collector.messages_cut = true;
            break;
        }
        collector.message(
            KIND,
            filekey,
            key.clone(),
            item.at,
            members[item.member].key.as_deref(),
            &item.part.model,
            None,
            item.part.tokens,
            item.part.cost,
            Some(index as u64),
        );
        through += 1;
    }
    let head = prefix_digest(&prints[..through]);
    collector.set_pending(KIND, filekey, |print| {
        print.msg_through = Some(through as u64);
        print.msg_head = Some(head);
    });
    through == prints.len()
}

fn send_rows(collector: &mut Collector, filekey: &str, members: &[Member], out: &[Out]) -> bool {
    let mut kept = true;
    for item in out {
        let part = item.part;
        let session_key = members[item.member].key.as_deref();
        let events = u64::from(used(item));
        kept &= collector.add_classed(
            KIND,
            filekey,
            &part.model,
            None,
            &item.hour,
            part.tokens,
            part.cost,
            events,
            part.stamped,
        );
        kept &= if part.stamped {
            collector.sadd_stamped(
                KIND,
                filekey,
                session_key,
                &part.model,
                item.at,
                part.tokens,
                part.cost,
                events,
            )
        } else {
            collector.sadd_range(
                KIND,
                filekey,
                session_key,
                &part.model,
                None,
                (item.at, item.at),
                part.tokens,
                part.cost,
                events,
            )
        };
    }
    kept
}

fn deliver(
    collector: &mut Collector,
    pass: &mut Pass,
    filekey: String,
    members: &[Member],
    (owned, stash): (&HashSet<&str>, Option<Value>),
) {
    let (out, ahead) = outputs(members, owned, collector.min_date_ms, collector.now_ms);
    let Some(print) = collector.pending.get(KIND).and_then(|prints| prints.get(&filekey)) else {
        pass.doubt();
        return;
    };
    let prior = collector.prior_print(KIND, &filekey);
    let same = util::same_prior_print(prior, print);
    let resume = prior
        .filter(|prior| crate::protocol::same_aggregate_file(prior, print))
        .and_then(|prior| {
            let from = prior.read_through()?;
            let cursor: AggregateCursor = serde_json::from_value(prior.read_state_json()).ok()?;
            cursor.aggregate_page.then_some((from, cursor.after))
        });
    let unchanged = same
        && prior.is_some_and(|prior| {
            prior.read_through().is_none() && prior.has_newest_usage_key() && !prior.grok_recheck()
        });
    let room = (
        MAX_ROWS.saturating_sub(collector.row_list.len()),
        MAX_SROWS.saturating_sub(collector.srow_list.len()),
    );
    let (hourly, session) = rows_needed(&out, members);
    let paged = !unchanged && (resume.is_some() || hourly > MAX_ROWS || session > MAX_SROWS);
    let rows = if paged { paged_rows(&out, members) } else { Vec::new() };
    let (page, finished) = page_of(&rows, resume.as_ref().map(|(_, after)| after), room);
    let fits = if paged {
        finished || !page.is_empty()
    } else {
        hourly <= room.0 && session <= room.1
    };
    if !unchanged && !fits {
        collector.reopen_file(KIND, &filekey);
        pass.doubt();
        return;
    }
    let unread = members.iter().any(|member| member.unread);
    if unread {
        collector.set_pending(KIND, &filekey, |print| print.unread_usage = Some(true));
        pass.doubt();
    }
    let settled = send_messages(collector, &filekey, members, &out, same);
    if collector.messages_wanted && !settled {
        pass.doubt();
    }
    collector.set_pending(KIND, &filekey, |print| {
        print.grok_recheck = unread || ahead;
        print.grok_messages_left = !settled;
    });
    if !unchanged {
        let kept = if paged {
            send_page(collector, &filekey, page)
        } else {
            send_rows(collector, &filekey, members, &out)
        };
        if !kept {
            collector.drop_file_rows(&HashSet::from([filekey.clone()]));
            collector.reopen_file(KIND, &filekey);
            pass.doubt();
            return;
        }
        for (index, member) in members.iter().enumerate() {
            if out.iter().any(|item| item.member == index && used(item)) {
                let cwd = if collector.capture_cwd {
                    workspace(pass, member.session)
                } else {
                    None
                };
                collector.note_session(KIND, &member.session.id, cwd);
            }
        }
    }
    if paged {
        let from = resume.as_ref().map(|(from, _)| *from);
        let progress = match page.last() {
            Some(last) if !finished => {
                pass.doubt();
                Some(ReadProgress {
                    from,
                    through: Some(from.unwrap_or(0).saturating_add(page.len() as u64)),
                    state: serde_json::to_value(AggregateCursor {
                        aggregate_page: true,
                        after: last.key.clone(),
                        by_reader: true,
                    })
                    .ok(),
                    ..ReadProgress::default()
                })
            }
            _ => from.map(|from| ReadProgress {
                from: Some(from),
                ..ReadProgress::default()
            }),
        };
        collector.set_pending(KIND, &filekey, |print| print.progress = progress);
    }
    if let Some(stash) = stash {
        collector.set_pending(KIND, &filekey, |print| {
            let progress = print.progress.get_or_insert_with(ReadProgress::default);
            if progress.through.is_none() {
                progress.state = Some(stash);
            }
        });
    }
    collector.confirm_file(KIND, &filekey);
}

pub fn collect(collector: &mut Collector, home: &Path, env: &Env) -> &'static str {
    collect_within(collector, home, env, Pass::new(MAX_PASS_FILES, MAX_PASS_BYTES))
}

fn collect_within(collector: &mut Collector, home: &Path, env: &Env, mut pass: Pass) -> &'static str {
    let shared = std::mem::take(&mut collector.files_seen);
    let cut_before = collector.truncated;
    let state = read_all(collector, &mut pass, home, env);
    collector.files_seen = shared;
    if !pass.whole || collector.row_cap || collector.expired() || collector.truncated && !cut_before {
        collector.usage_partial.insert(KIND.to_owned());
    }
    state
}

#[derive(Clone, Copy, PartialEq)]
enum Moving {
    Settled,
    Giving,
    Gaining,
}

struct Claim<'a> {
    blind: bool,
    own: HashSet<&'a str>,
    taken: HashSet<&'a str>,
    donors: Vec<&'a str>,
    moving: Moving,
    givers: Vec<String>,
}

fn stash(taken: &HashSet<&str>, donors: &[&str]) -> Value {
    let mut ids: Vec<&str> = taken.iter().copied().collect();
    ids.sort_unstable();
    serde_json::json!({
        "grokTaken": util::sha256_hex(ids.join("\n").as_bytes()),
        "grokTakenCount": ids.len(),
        "grokDonors": donors,
    })
}

fn moving(prior: Option<&crate::prior::PriorPrint>, taken: &HashSet<&str>) -> (Moving, Vec<String>) {
    let Some(prior) = prior else {
        return (Moving::Settled, Vec::new());
    };
    let saved = prior.read_state_json();
    let givers = saved
        .get("grokDonors")
        .and_then(Value::as_array)
        .map(|keys| keys.iter().filter_map(Value::as_str).map(str::to_owned).collect())
        .unwrap_or_default();
    let now = stash(taken, &[]);
    if prior.read_through().is_none()
        && saved.get("grokTaken").is_some()
        && saved.get("grokTaken") == now.get("grokTaken")
    {
        return (Moving::Settled, givers);
    }
    let moving = match saved.get("grokTakenCount").and_then(Value::as_u64) {
        Some(count) if prior.read_through().is_none() && (taken.len() as u64) < count => Moving::Gaining,
        _ => Moving::Giving,
    };
    (moving, givers)
}

fn keep_stash(collector: &mut Collector, filekey: &str) {
    let Some(saved) = collector
        .prior_print(KIND, filekey)
        .map(|prior| prior.read_state_json())
        .filter(|saved| saved.get("grokTaken").is_some())
    else {
        return;
    };
    collector.set_pending(KIND, filekey, |print| {
        let progress = print.progress.get_or_insert_with(ReadProgress::default);
        if progress.through.is_none() {
            progress.state = Some(saved);
        }
    });
}

struct Shelf<'a> {
    sessions: &'a [Session],
    loaded: &'a [Option<Loaded>],
    loose: &'a HashSet<&'a Path>,
    contested: &'a HashSet<&'a str>,
}

fn take(
    collector: &mut Collector,
    pass: &mut Pass,
    shelf: &Shelf,
    group: &Group,
    filekey: String,
    (owned, stash): (&HashSet<&str>, Option<Value>),
) {
    let mut members = Vec::with_capacity(group.members.len());
    let mut whole = !shelf.loose.contains(group.usage.as_path());
    for index in &group.members {
        match &shelf.loaded[*index] {
            Some(Loaded::Turns(turns, unread)) => {
                whole &= turns.iter().all(|turn| !shelf.contested.contains(turn.id.as_str()));
                members.push(Member {
                    session: &shelf.sessions[*index],
                    turns,
                    key: util::session_key(KIND, Some(&shelf.sessions[*index].id)),
                    unread: *unread,
                });
            }
            _ => whole = false,
        }
    }
    if !whole {
        collector.reopen_file(KIND, &filekey);
        pass.doubt();
        return;
    }
    deliver(collector, pass, filekey, &members, (owned, stash));
}

fn read_all(collector: &mut Collector, pass: &mut Pass, home: &Path, env: &Env) -> &'static str {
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
    unmark_fork_cycles(&mut sessions);
    let listed: Vec<PathBuf> = sessions
        .iter()
        .filter(|session| session.listed)
        .map(|session| session.usage.clone())
        .collect();
    collector.count_root(KIND, &util::realpath(&root), &listed);
    let loose_present = sessions.iter().any(|session| !session.mark_known);
    let found = groups(&sessions);
    let orphaned: HashSet<&Path> = found
        .iter()
        .filter(|group| group.orphan)
        .map(|group| group.folder.as_path())
        .collect();
    let mut in_folder: HashMap<&Path, Vec<usize>> = HashMap::new();
    if !orphaned.is_empty() {
        for (index, session) in sessions.iter().enumerate() {
            if let Some(folder) = session.dir.parent().filter(|folder| orphaned.contains(folder)) {
                in_folder.entry(folder).or_default().push(index);
            }
        }
    }
    let folder_prints: HashMap<&Path, Option<String>> = in_folder
        .iter()
        .map(|(folder, members)| (*folder, folder_print(&sessions, members)))
        .collect();
    let mut want = vec![Want::Nothing; sessions.len()];
    let mut settled: Vec<String> = Vec::new();
    let mut plan: Vec<Option<String>> = Vec::with_capacity(found.len());
    let mut keys: Vec<String> = Vec::with_capacity(found.len());
    let mut open: HashSet<&Path> = HashSet::new();
    for group in &found {
        let filekey = util::filekey(KIND, &group.usage);
        keys.push(filekey.clone());
        let first = &sessions[group.members[0]];
        let deps = group_deps(collector, &sessions, &group.members).and_then(|deps| {
            if !group.orphan {
                return Some(deps);
            }
            let folder = folder_prints.get(group.folder.as_path())?.as_deref()?;
            Some(format!("{deps}\nfolder\t{folder}"))
        });
        let skip = match deps {
            Some(deps) if first.listed => {
                let skipped = collector
                    .note_file_as(KIND, &first.usage, filekey.clone(), Some(&deps))
                    .is_none();
                skipped && !loose_present && collector.is_pending(KIND, &filekey)
            }
            _ => false,
        };
        if skip {
            if group.orphan {
                keep_stash(collector, &filekey);
            }
            settled.push(filekey);
            plan.push(None);
            continue;
        }
        for index in &group.members {
            want[*index] = Want::Turns;
        }
        if group.orphan {
            open.insert(group.folder.as_path());
        }
        plan.push(Some(filekey));
    }
    for folder in &open {
        for index in in_folder.get(folder).into_iter().flatten() {
            if want[*index] == Want::Nothing {
                want[*index] = Want::Ids;
            }
        }
    }
    let mut loaded: Vec<Option<Loaded>> = Vec::with_capacity(sessions.len());
    for (index, session) in sessions.iter().enumerate() {
        let wanted = if session.mark_known { want[index] } else { Want::Turns };
        if wanted == Want::Nothing {
            loaded.push(None);
            continue;
        }
        if pass.halt(collector) {
            break;
        }
        let file = if wanted == Want::Ids {
            load_ids(pass, session)
        } else {
            load(pass, session)
        };
        if pass.cut {
            break;
        }
        match file {
            Loaded::Turns(..) | Loaded::Ids(..) => {}
            Loaded::Failed | Loaded::Unread if !session.listed => {}
            Loaded::Failed | Loaded::Unread => {
                collector.read_failure(KIND, util::filekey(KIND, &session.usage));
                pass.doubt();
            }
        }
        loaded.push(Some(file));
    }
    if pass.cut {
        return "ok";
    }
    let clean = |index: usize| {
        matches!(
            loaded.get(index),
            Some(Some(Loaded::Turns(_, false) | Loaded::Ids(_, false)))
        )
    };
    let mut claimed: HashMap<&Path, (HashMap<&str, usize>, bool)> = HashMap::new();
    let mut contested: HashSet<&str> = HashSet::new();
    let mut loose: HashSet<&Path> = HashSet::new();
    for (index, (session, file)) in sessions.iter().zip(&loaded).enumerate() {
        if session.mark_known {
            continue;
        }
        collector.read_failure(KIND, util::filekey(KIND, &session.usage));
        pass.doubt();
        loose.insert(session.usage.as_path());
        if let Some(Loaded::Turns(turns, _)) = file {
            contested.extend(turns.iter().map(|turn| turn.id.as_str()));
        }
        if let Some(folder) = session.dir.parent().filter(|folder| open.contains(folder))
            && !clean(index)
        {
            claimed.entry(folder).or_default().1 = true;
        }
    }
    for filekey in &settled {
        collector.confirm_file(KIND, filekey);
    }
    for (place, group) in found.iter().enumerate() {
        if group.orphan || !open.contains(group.folder.as_path()) {
            continue;
        }
        let (owned, blind) = claimed.entry(group.folder.as_path()).or_default();
        for index in &group.members {
            match loaded.get(*index).and_then(Option::as_ref).and_then(Loaded::ids) {
                Some((ids, unread)) => {
                    for id in ids {
                        owned.entry(id).or_insert(place);
                    }
                    *blind |= unread;
                }
                None => *blind = true,
            }
        }
    }
    let mut claims: Vec<Option<Claim>> = (0..found.len()).map(|_| None).collect();
    for (place, group) in found.iter().enumerate() {
        if !group.orphan || !open.contains(group.folder.as_path()) {
            continue;
        }
        let (owned, blind) = claimed.entry(group.folder.as_path()).or_default();
        let mut own: Vec<&str> = Vec::new();
        let mut unread = false;
        for index in &group.members {
            match loaded.get(*index).and_then(Option::as_ref).and_then(Loaded::ids) {
                Some((ids, partly)) => {
                    own.extend(ids);
                    unread |= partly;
                }
                None => unread = true,
            }
        }
        let taken: HashSet<&str> = own.iter().copied().filter(|id| owned.contains_key(id)).collect();
        let mut donors: Vec<&str> = taken.iter().map(|id| keys[owned[id]].as_str()).collect();
        donors.sort_unstable();
        donors.dedup();
        claims[place] = Some(Claim {
            blind: *blind,
            own: own.iter().copied().collect(),
            taken,
            donors,
            moving: Moving::Settled,
            givers: Vec::new(),
        });
        for id in own {
            owned.entry(id).or_insert(place);
        }
        *blind |= unread;
    }
    for (filekey, claim) in plan.iter().zip(claims.iter_mut()) {
        if let (Some(filekey), Some(claim)) = (filekey, claim.as_mut())
            && !claim.blind
        {
            (claim.moving, claim.givers) = moving(collector.prior_print(KIND, filekey), &claim.taken);
        }
    }
    let changed: Vec<(&Path, HashSet<&str>)> = found
        .iter()
        .zip(&plan)
        .filter(|(group, filekey)| !group.orphan && filekey.is_some() && open.contains(group.folder.as_path()))
        .map(|(group, _)| {
            let ids = group
                .members
                .iter()
                .filter_map(|index| loaded.get(*index).and_then(Option::as_ref).and_then(Loaded::ids))
                .flat_map(|(ids, _)| ids)
                .collect();
            (group.folder.as_path(), ids)
        })
        .collect();
    let giving: Vec<(&Path, &HashSet<&str>)> = found
        .iter()
        .zip(&claims)
        .filter_map(|(group, claim)| {
            let claim = claim.as_ref()?;
            (claim.moving == Moving::Giving).then_some((group.folder.as_path(), &claim.taken))
        })
        .collect();
    let present: HashMap<&str, bool> = keys
        .iter()
        .zip(&plan)
        .map(|(key, filekey)| (key.as_str(), filekey.is_some()))
        .collect();
    let unlanded = |key: &String| match present.get(key.as_str()) {
        Some(true) => Some(true),
        Some(false) => None,
        None => collector.prior_print(KIND, key).map(|_| false),
    };
    let held: Vec<Option<bool>> = claims
        .iter()
        .map(|claim| {
            let claim = claim.as_ref().filter(|claim| claim.moving == Moving::Gaining)?;
            claim.givers.iter().filter_map(&unlanded).reduce(|a, b| a || b)
        })
        .collect();
    let none: HashSet<&str> = HashSet::new();
    let shelf = Shelf {
        sessions: &sessions,
        loaded: &loaded,
        loose: &loose,
        contested: &contested,
    };
    for (place, (group, filekey)) in found.iter().zip(plan).enumerate() {
        let Some(filekey) = filekey else {
            continue;
        };
        if collector.expired() {
            pass.cut = true;
            pass.doubt();
            break;
        }
        let folder = group.folder.as_path();
        let (wait, busy) = match &claims[place] {
            Some(claim) => {
                let busy = claim.blind
                    || held[place] == Some(true)
                    || claim.moving == Moving::Gaining
                        && changed
                            .iter()
                            .any(|(at, ids)| *at == folder && !ids.is_disjoint(&claim.own));
                (busy || held[place].is_some(), busy)
            }
            None if !group.orphan && open.contains(folder) => {
                let ids = group
                    .members
                    .iter()
                    .filter_map(|index| loaded.get(*index).and_then(Option::as_ref).and_then(Loaded::ids))
                    .flat_map(|(ids, _)| ids);
                let ids: HashSet<&str> = ids.collect();
                let busy = giving
                    .iter()
                    .any(|(at, taken)| *at == folder && !taken.is_disjoint(&ids));
                (busy, busy)
            }
            None => (false, false),
        };
        if wait {
            collector.reopen_file(KIND, &filekey);
            if busy {
                pass.doubt();
            }
            continue;
        }
        match &claims[place] {
            Some(claim) => take(
                collector,
                pass,
                &shelf,
                group,
                filekey,
                (&claim.taken, Some(stash(&claim.taken, &claim.donors))),
            ),
            None => take(collector, pass, &shelf, group, filekey, (&none, None)),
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
    fn a_fork_member_that_is_not_listed_is_never_opened_for_its_group_print() {
        let home = tempfile::tempdir().unwrap();
        let at = now();
        let parent = session(home.path(), "p-1", &[("t-1", at, 5)]);
        let child = session(home.path(), "c-1", &[("t-1", at, 5), ("t-2", at, 7)]);
        let place = |usage: PathBuf, id: &str, fork_of: Option<&str>, listed: bool| Session {
            dir: usage.parent().unwrap().to_path_buf(),
            usage,
            id: id.to_owned(),
            fork_of: fork_of.map(str::to_owned),
            mark_known: true,
            listed,
        };
        let collector = Collector::new(0, 60.0, Map::new());
        let listed = [
            place(parent.clone(), "p-1", None, true),
            place(child.clone(), "c-1", Some("p-1"), true),
        ];
        assert!(group_deps(&collector, &listed, &[0, 1]).is_some());
        let unlisted = [
            place(parent, "p-1", None, true),
            place(child, "c-1", Some("p-1"), false),
        ];
        assert!(group_deps(&collector, &unlisted, &[0, 1]).is_none());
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

    #[test]
    fn a_page_never_splits_rows_that_share_a_cursor_key() {
        let row = |hour: &str, cost: f64, stamped: bool| Paged {
            key: AggregateKey::Row {
                h: hour.to_owned(),
                p: String::new(),
                m: "grok-4.6".to_owned(),
                s: String::new(),
                c: cost > 0.0,
            },
            hour: Some(hour.to_owned()),
            session: None,
            model: "grok-4.6".to_owned(),
            span: (0, 0),
            tokens: [1, 0, 0, 0],
            cost,
            events: 1,
            stamped,
        };
        let rows = [
            row("h1", 0.0, false),
            row("h2", 0.5, false),
            row("h2", 0.5, true),
            row("h3", 0.0, false),
        ];
        let (page, finished) = page_of(&rows, None, (2, 0));
        assert_eq!((page.len(), finished), (1, false));
        let (page, finished) = page_of(&rows, Some(&rows[0].key), (2, 0));
        assert_eq!((page.len(), finished), (2, false));
        let (page, finished) = page_of(&rows, Some(&rows[2].key), (2, 0));
        assert_eq!((page.len(), finished), (1, true));
        let (page, finished) = page_of(&rows, Some(&rows[3].key), (0, 0));
        assert_eq!((page.len(), finished), (0, true));
    }
}
