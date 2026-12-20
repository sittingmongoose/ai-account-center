use crate::collector::{Collector, MAX_MESSAGES};
use crate::discover::{AGY_DIRS, Env};
use crate::evidence::{Clock, Record};
use crate::fsx::{self, is_link, link_inside, same_or_inside};
use crate::util::{self, abspath, path_text, realpath};
use rusqlite::{Connection, OpenFlags, types::ValueRef as SqlRef};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

const AGY_MAX_DBS: usize = 2_000;
const AGY_MAX_LISTED: usize = 20_000;
const AGY_MAX_CANDIDATES: usize = 600_000;
const AGY_MAX_DEPTH: usize = 32;
const AGY_MAX_DB_BYTES: u64 = 1024 * 1024 * 1024;
const AGY_SAFE_INTEGER: u64 = (1 << 53) - 1;
const AGY_UNKNOWN: &str = "antigravity-unknown";
const AGY_TRIM: &[char] = &[
    '\t', '\n', '\u{0b}', '\u{0c}', '\r', ' ', '\u{a0}', '\u{1680}', '\u{2000}', '\u{2001}', '\u{2002}', '\u{2003}',
    '\u{2004}', '\u{2005}', '\u{2006}', '\u{2007}', '\u{2008}', '\u{2009}', '\u{200a}', '\u{2028}', '\u{2029}',
    '\u{202f}', '\u{205f}', '\u{3000}', '\u{feff}',
];

fn model_by_id(id: u64) -> Option<&'static str> {
    Some(match id {
        246 => "gemini-2.5-pro",
        312 => "gemini-2.5-flash",
        313 | 329 => "gemini-2.5-flash-thinking",
        330 => "gemini-2.5-flash-lite",
        281 | 282 => "claude-sonnet-4",
        290 | 291 => "claude-opus-4",
        333 | 334 => "claude-sonnet-4-5",
        340 | 341 => "claude-haiku-4-5",
        1026 => "claude-opus-4-6",
        1035 => "claude-sonnet-4-6",
        1016 | 1036 | 1037 => "gemini-3.1-pro",
        1018 | 1084 | 1047 => "gemini-3-flash-preview",
        _ => return None,
    })
}

#[derive(Debug, PartialEq)]
enum AgyError {
    Invalid,
    NotConversation,
    Retry,
    Deadline,
    Sql,
}

impl From<rusqlite::Error> for AgyError {
    fn from(_: rusqlite::Error) -> AgyError {
        AgyError::Sql
    }
}

#[derive(Clone, Copy)]
enum Field<'a> {
    Int(u64),
    Big,
    Bytes(&'a [u8]),
}

fn varint(data: &[u8], mut offset: usize) -> Result<(Field<'static>, usize), AgyError> {
    let mut value: u64 = 0;
    let mut shift = 0u32;
    while shift < 70 {
        let Some(&byte) = data.get(offset) else {
            return Err(AgyError::Invalid);
        };
        offset += 1;
        if shift == 63 && byte > 1 {
            return Err(AgyError::Invalid);
        }
        value |= ((byte & 127) as u64) << shift;
        if byte < 128 {
            return Ok((
                if value > AGY_SAFE_INTEGER {
                    Field::Big
                } else {
                    Field::Int(value)
                },
                offset,
            ));
        }
        shift += 7;
    }
    Err(AgyError::Invalid)
}

type Fields<'a> = BTreeMap<u64, Vec<Field<'a>>>;

fn fields(data: &[u8]) -> Result<Fields<'_>, AgyError> {
    let mut result: Fields = BTreeMap::new();
    let mut offset = 0;
    while offset < data.len() {
        let (tag, next) = varint(data, offset)?;
        offset = next;
        let Field::Int(tag) = tag else {
            return Err(AgyError::Invalid);
        };
        if tag / 8 == 0 {
            return Err(AgyError::Invalid);
        }
        let (number, wire) = (tag / 8, tag % 8);
        let value = match wire {
            0 => {
                let (value, next) = varint(data, offset)?;
                offset = next;
                value
            }
            1 | 2 | 5 => {
                let length = if wire == 2 {
                    let (length, next) = varint(data, offset)?;
                    offset = next;
                    match length {
                        Field::Int(length) => length as usize,
                        _ => return Err(AgyError::Invalid),
                    }
                } else if wire == 1 {
                    8
                } else {
                    4
                };
                if length > data.len() - offset {
                    return Err(AgyError::Invalid);
                }
                let slice = &data[offset..offset + length];
                offset += length;
                if wire != 2 {
                    continue;
                }
                Field::Bytes(slice)
            }
            _ => return Err(AgyError::Invalid),
        };
        result.entry(number).or_default().push(value);
    }
    Ok(result)
}

fn first<'a>(f: &Fields<'a>, key: u64) -> Option<Field<'a>> {
    f.get(&key).and_then(|v| v.first().copied())
}

fn number(f: &Fields, key: u64) -> u64 {
    match first(f, key) {
        Some(Field::Int(v)) => v,
        _ => 0,
    }
}

fn bytes<'a>(f: &Fields<'a>, key: u64) -> Option<&'a [u8]> {
    match first(f, key) {
        Some(Field::Bytes(b)) => Some(b),
        _ => None,
    }
}

fn nested<'a>(f: &Fields<'a>, key: u64) -> Result<Fields<'a>, AgyError> {
    match bytes(f, key) {
        None => Ok(BTreeMap::new()),
        Some(data) => fields(data),
    }
}

fn text(f: &Fields, key: u64) -> Result<String, AgyError> {
    text_of(bytes(f, key))
}

fn text_of(data: Option<&[u8]>) -> Result<String, AgyError> {
    match data {
        None => Ok(String::new()),
        Some(data) => {
            let text = std::str::from_utf8(data).map_err(|_| AgyError::Invalid)?;
            Ok(text.trim_matches(AGY_TRIM).to_string())
        }
    }
}

fn timestamp(f: &Fields) -> Option<f64> {
    let seconds = number(f, 1);
    if seconds > 0 {
        Some((seconds * 1000 + number(f, 2) / 1_000_000) as f64)
    } else {
        None
    }
}

fn strip_suffix(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut end = chars.len();
    while end > 0 && AGY_TRIM.contains(&chars[end - 1]) {
        end -= 1;
    }
    if end == 0 || chars[end - 1] != ')' {
        return text.to_string();
    }
    let Some(open) = chars[..end - 1].iter().rposition(|c| *c == '(') else {
        return text.to_string();
    };
    if chars[open + 1..end - 1].contains(&')') {
        return text.to_string();
    }
    let mut start = open;
    while start > 0 && AGY_TRIM.contains(&chars[start - 1]) {
        start -= 1;
    }
    chars[..start].iter().collect()
}

fn model_name(name: &str, model_id: u64) -> String {
    if !name.is_empty() {
        let normalized = strip_suffix(&name.to_lowercase()).replace(' ', "-");
        if let Some(rest) = normalized.strip_prefix("claude-") {
            let mut version_end = 0;
            if rest.starts_with('4') {
                version_end = 1;
                let bytes = rest.as_bytes();
                if bytes.get(1) == Some(&b'.') && bytes.get(2).is_some_and(u8::is_ascii_digit) {
                    version_end = 2;
                    while bytes.get(version_end).is_some_and(u8::is_ascii_digit) {
                        version_end += 1;
                    }
                }
            }
            let mut out = normalized.clone();
            if version_end > 0 && rest.as_bytes().get(version_end) == Some(&b'-') {
                let after = &rest[version_end + 1..];
                for family in ["sonnet", "opus", "haiku"] {
                    if let Some(tail) = after.strip_prefix(family) {
                        out = format!("claude-{family}-{}{tail}", &rest[..version_end]);
                        break;
                    }
                }
            }
            return out.replace('.', "-");
        }
        return normalized;
    }
    if let Some(name) = model_by_id(model_id) {
        return name.to_string();
    }
    if model_id > 0 {
        format!("antigravity-model-{model_id}")
    } else {
        String::new()
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Usage {
    numbers: [u64; 7],
    ids: [Option<Box<[u8]>>; 3],
}

const USAGE_NUMBERS: [u64; 7] = [1, 2, 3, 4, 5, 9, 10];
const USAGE_IDS: [u64; 3] = [11, 12, 7];

impl Usage {
    fn of(f: &Fields) -> Usage {
        Usage {
            numbers: USAGE_NUMBERS.map(|key| number(f, key)),
            ids: USAGE_IDS.map(|key| bytes(f, key).map(Box::from)),
        }
    }

    fn number(&self, key: u64) -> u64 {
        USAGE_NUMBERS
            .iter()
            .position(|k| *k == key)
            .map_or(0, |i| self.numbers[i])
    }

    fn text(&self, key: u64) -> Result<String, AgyError> {
        let id = USAGE_IDS
            .iter()
            .position(|k| *k == key)
            .and_then(|i| self.ids[i].as_deref());
        text_of(id)
    }
}

struct Meta {
    model: String,
    model_id: u64,
    named: bool,
    stamp: Option<f64>,
    usages: Vec<Usage>,
}

fn metadata(blob: &[u8], step: bool) -> Result<Meta, AgyError> {
    let root = fields(blob)?;
    if !step && bytes(&root, 1).is_none() {
        return Err(AgyError::Invalid);
    }
    let data = if step { root } else { nested(&root, 1)? };
    let model = if step { nested(&data, 24)? } else { data.clone() };
    let mut usages = Vec::new();
    if let Some(usage) = bytes(&data, if step { 9 } else { 4 }) {
        usages.push(Usage::of(&fields(usage)?));
    }
    for retry in data
        .get(&(if step { 28 } else { 17 }))
        .map(Vec::as_slice)
        .unwrap_or(&[])
    {
        let Field::Bytes(retry) = retry else {
            return Err(AgyError::Invalid);
        };
        let retry = fields(retry)?;
        if let Some(retry_usage) = bytes(&retry, 2) {
            usages.push(Usage::of(&fields(retry_usage)?));
        }
    }
    let primary = text(&model, if step { 12 } else { 19 })?;
    let name = if primary.is_empty() {
        text(&model, if step { 8 } else { 21 })?
    } else {
        primary
    };
    let model_id = number(&model, if step { 1 } else { 3 });
    let stamp = if step {
        timestamp(&nested(&data, 8)?).or(timestamp(&nested(&data, 1)?))
    } else {
        timestamp(&nested(&nested(&data, 9)?, 4)?)
    };
    Ok(Meta {
        model: model_name(&name, model_id),
        model_id,
        named: !name.is_empty(),
        stamp,
        usages,
    })
}

fn uri(path: &Path, immutable: bool) -> String {
    super::sqlite::uri(path, immutable)
}

type DbIdentity = (u64, i128, Option<(u64, u64)>);

fn identity(path: &Path) -> Option<DbIdentity> {
    let meta = fs::metadata(path).ok()?;
    Some((meta.len(), util::mtime_ns(&meta), fsx::identity(path)))
}

fn wal_exists(path: &Path) -> bool {
    !matches!(fsx::metadata(Path::new(&format!("{}-wal", path_text(path)))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound)
}

fn closed_wal(path: &Path) -> bool {
    if wal_exists(path) {
        return false;
    }
    let mut data = [0u8; 20];
    let Ok(mut file) = fsx::open_regular(path) else {
        return false;
    };
    if std::io::Read::read_exact(&mut file, &mut data).is_err() {
        return false;
    }
    &data[..16] == b"SQLite format 3\x00" && data[18..20] == [2, 2]
}

#[cfg_attr(test, derive(Debug, PartialEq))]
struct Candidate {
    keys: Vec<String>,
    stamp: f64,
    quality: u8,
    tokens: [u64; 4],
    t3_model: String,
    static_model: String,
    ids: (u64, u64),
}

type DbRead = (Vec<Candidate>, Vec<(u64, String)>);

type Parsed = Option<AgyError>;

fn read_entries(
    connection: &Connection,
    sql: &str,
    step: bool,
    deadline: Instant,
    failed: &mut Parsed,
) -> Result<Vec<(f64, Meta)>, AgyError> {
    let mut found = Vec::new();
    let mut statement = connection.prepare(sql)?;
    let mut rows = statement.query([])?;
    let mut index = 0usize;
    while let Some(row) = rows.next()? {
        let (idx, data) = (row.get_ref(0)?, row.get_ref(1)?);
        if failed.is_some() {
            continue;
        }
        let entry = if index % 256 == 255 && Instant::now() >= deadline {
            Err(AgyError::Deadline)
        } else {
            entry(idx, data, step)
        };
        index += 1;
        match entry {
            Ok(entry) => found.push(entry),
            Err(error) => *failed = Some(error),
        }
    }
    Ok(found)
}

fn entry(idx: SqlRef<'_>, data: SqlRef<'_>, step: bool) -> Result<(f64, Meta), AgyError> {
    let idx = match idx {
        SqlRef::Integer(v) => v as f64,
        SqlRef::Real(v) => v,
        _ => return Err(AgyError::Invalid),
    };
    let SqlRef::Blob(data) = data else {
        return Err(AgyError::Invalid);
    };
    Ok((idx, metadata(data, step)?))
}

fn read_db(path: &Path, fallback_ms: f64, deadline: Instant) -> Result<DbRead, AgyError> {
    let closed = closed_wal(path);
    let before = if closed { identity(path) } else { None };
    let mut failed: Parsed = None;
    let (generations, trajectory, steps) = {
        let connection = Connection::open_with_flags(
            uri(path, closed),
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        connection.busy_timeout(Duration::from_millis(100))?;
        connection.progress_handler(20_000, Some(move || Instant::now() >= deadline));
        connection.execute_batch("BEGIN")?;
        let tables: HashSet<String> = {
            let mut statement = connection.prepare("SELECT name FROM sqlite_master WHERE type = 'table'")?;
            statement
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<Result<_, _>>()?
        };
        if !tables.contains("gen_metadata") && !tables.contains("steps") {
            return Err(AgyError::NotConversation);
        }
        let generations = if tables.contains("gen_metadata") {
            read_entries(
                &connection,
                "SELECT idx, data FROM gen_metadata ORDER BY idx",
                false,
                deadline,
                &mut failed,
            )?
        } else {
            Vec::new()
        };
        let mut trajectory = None;
        if tables.contains("trajectory_metadata_blob") {
            let mut statement = connection.prepare("SELECT data FROM trajectory_metadata_blob")?;
            let mut rows = statement.query([])?;
            while let Some(row) = rows.next()? {
                let data = row.get_ref(0)?;
                if failed.is_some() || trajectory.is_some() {
                    continue;
                }
                let SqlRef::Blob(data) = data else {
                    failed = Some(AgyError::Invalid);
                    continue;
                };
                match fields(data).and_then(|f| nested(&f, 2).map(|n| timestamp(&n))) {
                    Ok(stamp) => trajectory = stamp,
                    Err(error) => failed = Some(error),
                }
            }
        }
        let steps = if tables.contains("steps") {
            read_entries(
                &connection,
                "SELECT idx, metadata FROM steps WHERE metadata IS NOT NULL ORDER BY idx",
                true,
                deadline,
                &mut failed,
            )?
        } else {
            Vec::new()
        };
        (generations, trajectory, steps)
    };
    if closed && (wal_exists(path) || identity(path) != before) {
        return Err(AgyError::Retry);
    }
    if let Some(error) = failed {
        return Err(error);
    }
    let mut names = Vec::new();
    for (_, meta) in steps.iter().chain(generations.iter()) {
        if meta.named && meta.model_id > 0 {
            names.push((meta.model_id, meta.model.clone()));
        }
    }
    let positional: HashMap<u64, String> = generations
        .iter()
        .map(|(idx, m)| (idx.to_bits(), m.model.clone()))
        .collect();
    let mut candidates = Vec::new();
    for (step, listed) in [(true, &steps), (false, &generations)] {
        for (idx, meta) in listed {
            for usage in &meta.usages {
                let output = usage.number(3).max(usage.number(9) + usage.number(10));
                let tokens = [usage.number(2), usage.number(5), usage.number(4), output];
                if tokens.iter().sum::<u64>() == 0 {
                    continue;
                }
                let mut keys = Vec::new();
                for key in [11u64, 12, 7] {
                    let value = usage.text(key)?;
                    if !value.is_empty() {
                        keys.push(format!("antigravity:{key}:{value}"));
                    }
                }
                let usage_id = usage.number(1);
                let positional_model = if step {
                    positional.get(&idx.to_bits()).cloned().unwrap_or_default()
                } else {
                    String::new()
                };
                let mut t3_model = model_by_id(usage_id).map(str::to_string).unwrap_or_default();
                for fallback in [
                    meta.model.clone(),
                    positional_model,
                    model_name("", usage_id),
                    AGY_UNKNOWN.to_string(),
                ] {
                    if !t3_model.is_empty() {
                        break;
                    }
                    t3_model = fallback;
                }
                let static_model = model_by_id(usage_id)
                    .map(str::to_string)
                    .unwrap_or_else(|| if meta.named { meta.model.clone() } else { String::new() });
                candidates.push(Candidate {
                    keys,
                    stamp: meta.stamp.or(trajectory).unwrap_or(fallback_ms),
                    quality: if meta.stamp.is_some() {
                        2
                    } else if trajectory.is_some() {
                        1
                    } else {
                        0
                    },
                    tokens,
                    t3_model,
                    static_model,
                    ids: (usage_id, meta.model_id),
                });
            }
        }
    }
    Ok((candidates, names))
}

fn pick_model(static_model: &str, ids: (u64, u64), t3_model: &str, learned: &HashMap<u64, String>) -> String {
    if !static_model.is_empty() {
        return static_model.to_string();
    }
    let (usage_id, entry_id) = ids;
    if usage_id > 0
        && let Some(model) = learned.get(&usage_id)
    {
        return model.clone();
    }
    if let Some(model) = model_by_id(entry_id) {
        return model.to_string();
    }
    if entry_id > 0
        && let Some(model) = learned.get(&entry_id)
    {
        return model.clone();
    }
    t3_model.to_string()
}

fn excluded(path: &Path, home: &Path) -> bool {
    let text = path_text(&abspath(path));
    if text.starts_with("\\\\") || text.starts_with("//") {
        return true;
    }
    let roots: Vec<PathBuf> = ["/mnt", "/media", "/Volumes", "/net"]
        .iter()
        .map(PathBuf::from)
        .chain([home.join("PM-Experiments")])
        .collect();
    same_or_inside(&abspath(path), &roots)
}

fn real_dir(path: &Path, home: &Path) -> Option<PathBuf> {
    let absolute = abspath(path);
    let mut components: Vec<String> = Vec::new();
    let mut current = PathBuf::new();
    for component in absolute.components() {
        match component {
            std::path::Component::Prefix(_) | std::path::Component::RootDir => current.push(component.as_os_str()),
            other => components.push(other.as_os_str().to_string_lossy().into_owned()),
        }
    }
    let mut pieces: std::collections::VecDeque<String> = components.into();
    let mut hops = 0;
    while let Some(piece) = pieces.pop_front() {
        if piece == "." {
            continue;
        }
        if piece == ".." {
            current.pop();
            continue;
        }
        let candidate = current.join(&piece);
        if excluded(&candidate, home) {
            return None;
        }
        if !is_link(&candidate) {
            current = candidate;
            continue;
        }
        hops += 1;
        let written = path_text(&fs::read_link(&candidate).ok()?);
        if hops > 40 || written.starts_with("\\\\?\\UNC\\") {
            return None;
        }
        let written = written.strip_prefix("\\\\?\\").unwrap_or(&written).to_string();
        let target = util::normpath(&current.join(written));
        if excluded(&target, home) {
            return None;
        }
        let mut rebuilt = PathBuf::new();
        let mut rest: Vec<String> = Vec::new();
        for component in target.components() {
            match component {
                std::path::Component::Prefix(_) | std::path::Component::RootDir => rebuilt.push(component.as_os_str()),
                other => rest.push(other.as_os_str().to_string_lossy().into_owned()),
            }
        }
        for piece in rest.into_iter().rev() {
            pieces.push_front(piece);
        }
        current = rebuilt;
    }
    if excluded(&current, home) { None } else { Some(current) }
}

pub fn roots(home: &Path, env: &Env, collector: &mut Collector) -> (Vec<PathBuf>, bool) {
    let mut listed: Vec<(PathBuf, &str)> = env
        .get("ANTIGRAVITY_DATA_DIR")
        .map(|v| {
            v.split(',')
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
        .into_iter()
        .map(|p| {
            if let Some(rest) = p.strip_prefix("~/").or_else(|| p.strip_prefix("~\\")) {
                home.join(rest)
            } else {
                PathBuf::from(p)
            }
        })
        .filter(|p| fsx::absolute_text(&path_text(p)))
        .map(|p| (p, "env"))
        .collect();
    if listed.is_empty() {
        listed = AGY_DIRS
            .iter()
            .map(|name| (home.join(".gemini").join(name), "default"))
            .collect();
        listed.push((home.join(".config").join("antigravity"), "default"));
    }
    let instances = home.join(".t3").join("userdata").join("providers").join("antigravity");
    let (instance_dirs, unreadable) = fsx::child_dirs_checked(&instances);
    if unreadable {
        collector.unreadable_folder("antigravity", &instances);
    }
    listed.extend(
        instance_dirs
            .into_iter()
            .map(|p| (p.join("antigravity-acp"), "t3_instance")),
    );
    for (path, origin) in &listed {
        collector.note_root("antigravity", path, origin);
    }
    let paths: Vec<PathBuf> = listed.iter().map(|(p, _)| p.clone()).collect();
    let answered: HashSet<PathBuf> = collector.gate_dirs("antigravity", &paths).into_iter().collect();
    let mut dirs = Vec::new();
    let mut present = false;
    for (root, _) in listed {
        if !answered.contains(&root) {
            continue;
        }
        let Some(real) = real_dir(&root, home) else {
            continue;
        };
        if !fsx::discovery_metadata(collector, "antigravity", &real).is_some_and(|meta| meta.is_dir()) {
            continue;
        }
        present = true;
        let nested = real_dir(&real.join("conversations"), home)
            .filter(|n| fsx::discovery_metadata(collector, "antigravity", n).is_some_and(|meta| meta.is_dir()));
        let chosen = nested.unwrap_or(real);
        if !dirs.contains(&chosen) {
            dirs.push(chosen);
        }
    }
    (dirs, present)
}

struct WalkState {
    dirs: HashSet<(u64, u64)>,
    seen: HashSet<PathBuf>,
    files: Vec<(PathBuf, String)>,
    unreadable: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Walked {
    Done,
    Limited,
    Expired,
}

fn walk(collector: &mut Collector, directory: &Path, start: &Path, depth: usize, state: &mut WalkState) -> Walked {
    let Some(id) = fsx::identity(directory) else {
        if !matches!(fsx::metadata(directory), Err(error) if error.kind() == std::io::ErrorKind::NotFound) {
            state.unreadable += 1;
            collector.unreadable_folder("antigravity", directory);
        }
        return Walked::Done;
    };
    if !state.dirs.insert(id) {
        return Walked::Done;
    }
    let names = match fsx::list_dir(directory) {
        Ok(names) => names,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Walked::Done,
        Err(_) => {
            state.unreadable += 1;
            collector.unreadable_folder("antigravity", directory);
            return Walked::Done;
        }
    };
    for name in names {
        if collector.expired() {
            collector.truncated = true;
            return Walked::Expired;
        }
        if state.dirs.len() > crate::fsx::WALK_MAX_DIRS {
            collector.search_limit("antigravity", state.files.len(), None);
            collector.truncated = true;
            return Walked::Limited;
        }
        let path = directory.join(&name);
        let real = if is_link(&path) {
            link_inside(&path, start)
        } else {
            Some(path.clone())
        };
        let Some(real) = real else {
            continue;
        };
        let Some(meta) = fsx::discovery_metadata(collector, "antigravity", &real) else {
            if !matches!(fsx::metadata(&real), Err(error) if error.kind() == std::io::ErrorKind::NotFound) {
                state.unreadable += 1;
            }
            continue;
        };
        if meta.is_dir() {
            if name == "secrets" {
                continue;
            }
            if depth >= AGY_MAX_DEPTH {
                collector.search_limit("antigravity", state.files.len(), None);
                collector.truncated = true;
                return Walked::Limited;
            }
            let walked = walk(collector, &real, start, depth + 1, state);
            if walked != Walked::Done {
                return walked;
            }
        } else if name.ends_with(".db") && meta.is_file() {
            let canonical = realpath(&real);
            if !state.seen.insert(canonical) {
                continue;
            }
            if state.files.len() >= AGY_MAX_LISTED {
                collector.search_limit("antigravity", AGY_MAX_LISTED, None);
                collector.truncated = true;
                return Walked::Limited;
            }
            let session = if name.len() > 3 {
                name.get(..name.len() - 3).unwrap_or(&name).to_string()
            } else {
                name.clone()
            };
            state.files.push((real, session));
        }
    }
    Walked::Done
}

struct LineState {
    line: cache::Line,
    unverified: bool,
    future: bool,
}

fn db_line(path: &Path, observed: SystemTime) -> LineState {
    let key = util::filekey("antigravity", path);
    let Some(snapshot) = super::sqlite::revision_at(path, observed) else {
        let text = format!("{key}\0unverified\0{}\n", super::sqlite::unverified_revision(observed));
        return LineState {
            line: cache::Line {
                key,
                text,
                size: 0,
                newest: 0,
            },
            unverified: true,
            future: false,
        };
    };
    let future = snapshot.future_fingerprint.is_some();
    let unverified = snapshot.future_fingerprint.is_none() && snapshot.revision < 0;
    let revision = snapshot
        .future_fingerprint
        .unwrap_or_else(|| snapshot.revision.to_string());
    let wal_size = snapshot.wal.as_ref().map_or(0, fs::Metadata::len);
    let wal_ns = snapshot.wal.as_ref().map_or(0, util::mtime_ns);
    let text = format!(
        "{key}\0{}\0{}\0{wal_size}\0{wal_ns}\0{}\0{:?}\n",
        snapshot.db.len(),
        util::mtime_ns(&snapshot.db),
        revision,
        snapshot.identity,
    );
    LineState {
        line: cache::Line {
            key,
            text,
            size: snapshot.db.len(),
            newest: util::mtime_ms(&snapshot.db).max((wal_ns / 1_000_000) as i64),
        },
        unverified,
        future,
    }
}

fn compose_print(
    lines: &[(&cache::Line, bool, bool)],
    observed: SystemTime,
    prior: Option<&crate::prior::PriorPrint>,
) -> util::Print {
    let mut digest_input = String::new();
    let (mut unverified, mut future) = (false, false);
    let (mut size, mut newest) = (0u64, 0i64);
    for (line, line_unverified, line_future) in lines {
        digest_input.push_str(&line.text);
        unverified |= *line_unverified;
        future |= *line_future;
        size += line.size;
        newest = newest.max(line.newest);
    }
    let clock_proof = (future && !unverified).then(|| {
        util::WriteTimeProof::observe(
            util::sha256_hex(digest_input.as_bytes()),
            observed,
            util::WriteTimeProof::from_prior(prior),
        )
    });
    unverified |= clock_proof.as_ref().is_some_and(|proof| !proof.settled(observed));
    let change_stamp = unverified.then(|| super::sqlite::unverified_revision(observed));
    if let Some(revision) = change_stamp {
        digest_input.push_str(&revision.to_string());
    }
    let head = util::sha256_hex(digest_input.as_bytes());
    let mut print = util::Print::plain(size, newest, head.clone(), head);
    print.write_time_proof = clock_proof;
    print.change_stamp = change_stamp;
    print
}

#[derive(Default)]
struct Interned {
    ids: HashMap<Rc<str>, u32>,
    texts: Vec<Rc<str>>,
}

impl Interned {
    fn id(&mut self, text: &str) -> u32 {
        if let Some(&id) = self.ids.get(text) {
            return id;
        }
        let id = u32::try_from(self.texts.len()).expect("interned strings fit u32 ids");
        let shared: Rc<str> = Rc::from(text);
        self.texts.push(Rc::clone(&shared));
        self.ids.insert(shared, id);
        id
    }

    fn text(&self, id: u32) -> &str {
        &self.texts[id as usize]
    }
}

struct ModelInput {
    static_model: u32,
    t3_model: u32,
    ids: (u64, u64),
}

struct Group {
    parent: u32,
    size: u32,
    owner: u32,
    session: u32,
    model: u32,
    stamp: f64,
    quality: u8,
    tokens: [u64; 4],
    ids: Vec<u32>,
}

const NO_GROUP: u32 = u32::MAX;

#[derive(Default)]
struct Grouping {
    keys: Interned,
    names: Interned,
    latest: Vec<u32>,
    groups: Vec<Group>,
    models: Vec<ModelInput>,
    merges: Vec<(u32, u32)>,
}

impl Grouping {
    fn len(&self) -> usize {
        self.groups.len()
    }

    fn add(&mut self, session: &str, candidates: Vec<Candidate>) {
        let session = self.names.id(session);
        for candidate in candidates {
            let index = u32::try_from(self.groups.len()).expect("candidate count fits u32 ids");
            let mut ids = Vec::with_capacity(candidate.keys.len());
            for key in &candidate.keys {
                let id = self.keys.id(key);
                if id as usize == self.latest.len() {
                    self.latest.push(NO_GROUP);
                }
                let existing = std::mem::replace(&mut self.latest[id as usize], index);
                if existing != NO_GROUP {
                    self.merges.push((index, existing));
                }
                if !key.is_empty() {
                    ids.push(id);
                }
            }
            ids.sort_unstable();
            ids.dedup();
            self.models.push(ModelInput {
                static_model: self.names.id(&candidate.static_model),
                t3_model: self.names.id(&candidate.t3_model),
                ids: candidate.ids,
            });
            self.groups.push(Group {
                parent: index,
                size: 1,
                owner: index,
                session,
                model: NO_GROUP,
                stamp: candidate.stamp,
                quality: candidate.quality,
                tokens: candidate.tokens,
                ids,
            });
        }
    }

    fn merge_all(&mut self, learned: &HashMap<u64, String>) {
        self.keys.ids = HashMap::new();
        let unknown = self.names.id(AGY_UNKNOWN);
        for (group, input) in self.groups.iter_mut().zip(std::mem::take(&mut self.models)) {
            let model = pick_model(
                self.names.text(input.static_model),
                input.ids,
                self.names.text(input.t3_model),
                learned,
            );
            group.model = self.names.id(&model);
        }
        self.latest = Vec::new();
        for (left, right) in std::mem::take(&mut self.merges) {
            merge(&mut self.groups, left, right, unknown);
        }
    }

    fn roots(&self) -> impl Iterator<Item = &Group> {
        self.groups
            .iter()
            .enumerate()
            .filter(|(index, group)| group.parent as usize == *index)
            .map(|(_, group)| group)
    }

    fn sorted_ids(&self, group: &Group) -> Vec<&str> {
        let mut ids: Vec<&str> = group.ids.iter().map(|&id| self.keys.text(id)).collect();
        ids.sort_unstable();
        ids
    }
}

fn find(groups: &mut [Group], mut index: u32) -> u32 {
    let mut root = index;
    while groups[root as usize].parent != root {
        root = groups[root as usize].parent;
    }
    while index != root {
        let parent = groups[index as usize].parent;
        groups[index as usize].parent = root;
        index = parent;
    }
    root
}

fn merge(groups: &mut [Group], left: u32, right: u32, unknown: u32) {
    let (mut a, mut b) = (find(groups, left) as usize, find(groups, right) as usize);
    if a == b {
        return;
    }
    if groups[a].size < groups[b].size {
        std::mem::swap(&mut a, &mut b);
    }
    let (first, second) = if groups[a].owner < groups[b].owner {
        (a, b)
    } else {
        (b, a)
    };
    let model = if groups[first].model == unknown {
        groups[second].model
    } else {
        groups[first].model
    };
    let (session, owner) = (groups[first].session, groups[first].owner);
    let source_better = groups[b].quality > groups[a].quality
        || (groups[b].quality == groups[a].quality && groups[b].stamp < groups[a].stamp);
    let (stamp, quality) = if source_better {
        (groups[b].stamp, groups[b].quality)
    } else {
        (groups[a].stamp, groups[a].quality)
    };
    let tokens: [u64; 4] = std::array::from_fn(|i| groups[a].tokens[i].max(groups[b].tokens[i]));
    let mut ids = std::mem::take(&mut groups[b].ids);
    ids.append(&mut groups[a].ids);
    ids.sort_unstable();
    ids.dedup();
    let source_size = groups[b].size;
    let target = &mut groups[a];
    target.tokens = tokens;
    target.ids = ids;
    target.model = model;
    target.session = session;
    target.stamp = stamp;
    target.quality = quality;
    target.owner = owner;
    target.size += source_size;
    groups[b].parent = a as u32;
}

fn message_key(unit: &str) -> String {
    util::sha256_hex(format!("aac-msg-v1:antigravity:{unit}").as_bytes())[..16].to_string()
}

#[derive(Clone, Default)]
struct KeyLedger {
    sent: BTreeMap<String, i64>,
    pinned: BTreeMap<String, (String, i64)>,
}

#[derive(Clone)]
pub struct AgySent {
    pub key: String,
    pub smallest: Option<String>,
    pub aliases: Vec<String>,
    pub at: i64,
    pub quality: u8,
}

#[derive(Clone)]
pub struct AgyLedgerPlan {
    pub storekey: String,
    pub prior_raw: Option<serde_json::Value>,
    prior: KeyLedger,
    prior_mark: i64,
    min_date_ms: i64,
    open_untimed: BTreeSet<String>,
    observed_pins: Vec<(Vec<String>, String, i64)>,
    seed_recent: Vec<(String, i64)>,
    pub sent: Vec<AgySent>,
}

fn pin_aliases(pinned: &mut BTreeMap<String, (String, i64)>, aliases: &[String], target: &str, at: i64) {
    for alias in aliases {
        let keep_at = pinned
            .get(alias)
            .filter(|(existing, _)| existing == target)
            .map_or(at, |(_, existing_at)| (*existing_at).max(at));
        pinned.insert(alias.clone(), (target.to_string(), keep_at));
    }
}

impl AgyLedgerPlan {
    pub fn build(&self, kept: usize, next_mark: i64) -> Option<serde_json::Value> {
        let delivered = &self.sent[..kept.min(self.sent.len())];
        if delivered.is_empty() && self.observed_pins.is_empty() && self.seed_recent.is_empty() {
            return self.prior_raw.clone();
        }
        let fresh_ledger = self.prior_mark <= 0;
        let anchor = if fresh_ledger {
            next_mark
        } else {
            self.prior_mark.min(next_mark)
        };
        let keep_from = anchor.saturating_sub(KeyLedger::SENT_RETAIN_MS);
        let mut next = KeyLedger {
            sent: self
                .prior
                .sent
                .iter()
                .filter(|(k, at)| delivered.is_empty() || **at >= keep_from || self.open_untimed.contains(*k))
                .map(|(k, at)| (k.clone(), *at))
                .collect(),
            pinned: self
                .prior
                .pinned
                .iter()
                .filter(|(_, (_, at))| *at >= self.min_date_ms)
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        };
        for (aliases, target, at) in &self.observed_pins {
            pin_aliases(&mut next.pinned, aliases, target, *at);
        }
        for (key, at) in &self.seed_recent {
            if *at >= keep_from {
                next.sent
                    .entry(key.clone())
                    .and_modify(|existing| *existing = (*existing).max(*at))
                    .or_insert(*at);
            }
        }
        for entry in delivered {
            if let Some(smallest) = entry
                .smallest
                .as_ref()
                .filter(|smallest| smallest.as_str() != entry.key.as_str())
            {
                if entry.aliases.is_empty() {
                    pin_aliases(&mut next.pinned, std::slice::from_ref(smallest), &entry.key, entry.at);
                } else {
                    pin_aliases(&mut next.pinned, &entry.aliases, &entry.key, entry.at);
                }
            }
            let watermark = if fresh_ledger && entry.quality >= 2 {
                entry.at
            } else {
                entry.at.max(next_mark)
            };
            if watermark >= keep_from || entry.quality < 2 {
                next.sent.insert(entry.key.clone(), watermark);
            }
        }
        Some(next.to_value())
    }
}

impl KeyLedger {
    const SENT_RETAIN_MS: i64 = 3_600_000;

    fn from_prior(raw: Option<&serde_json::value::RawValue>) -> KeyLedger {
        let Some(value) = raw.and_then(|raw| serde_json::from_str::<serde_json::Value>(raw.get()).ok()) else {
            return KeyLedger::default();
        };
        let sent = value["sent"]
            .as_object()
            .map(|sent| {
                sent.iter()
                    .filter_map(|(key, at)| Some((key.clone(), at.as_i64()?)))
                    .collect()
            })
            .unwrap_or_default();
        let pinned = value["pinned"]
            .as_object()
            .map(|pinned| {
                pinned
                    .iter()
                    .filter_map(|(from, entry)| {
                        Some((from.clone(), (entry[0].as_str()?.to_string(), entry[1].as_i64()?)))
                    })
                    .collect()
            })
            .unwrap_or_default();
        KeyLedger { sent, pinned }
    }

    fn to_value(&self) -> serde_json::Value {
        serde_json::json!({
            "sent": self.sent,
            "pinned": self
                .pinned
                .iter()
                .map(|(from, (to, at))| (from.clone(), serde_json::json!([to, at])))
                .collect::<serde_json::Map<String, serde_json::Value>>(),
        })
    }

    fn key_for_keys(&self, keys: &[String]) -> String {
        if let Some((to, _)) = keys.iter().find_map(|key| self.pinned.get(key)) {
            return to.clone();
        }
        let smallest = keys[0].clone();
        if self.sent.contains_key(&smallest) {
            return smallest;
        }
        keys.iter()
            .find(|key| self.sent.contains_key(*key))
            .cloned()
            .unwrap_or(smallest)
    }
}

struct Listed {
    path: PathBuf,
    session: String,
    state: LineState,
    header: Option<cache::Header>,
}

enum Member {
    Listed(usize),
    Kept(cache::Header),
}

struct Snapshot {
    members: Vec<Member>,
    suspect: bool,
}

struct Unlisted {
    kept: Vec<cache::Header>,
    unknown: BTreeSet<String>,
}

pub(crate) enum DeliveredMember<E> {
    Kept(E),
    Gone,
    Unknown,
}

pub(crate) fn delivered_unlisted_member<E>(
    trusted_entry: Option<E>,
    limited: bool,
    in_window: impl FnOnce(&E) -> bool,
) -> DeliveredMember<E> {
    match trusted_entry {
        None => DeliveredMember::Unknown,
        Some(entry) if limited || in_window(&entry) => DeliveredMember::Kept(entry),
        Some(_) => DeliveredMember::Gone,
    }
}

impl Snapshot {
    fn settled(&self, listed: &[Listed], fresh: &HashSet<usize>, limited: bool) -> bool {
        let mut listed_members = 0usize;
        for member in &self.members {
            if let Member::Listed(i) = member {
                listed_members += 1;
                let current = fresh.contains(i)
                    || listed[*i]
                        .header
                        .as_ref()
                        .is_some_and(|header| header.line.text == listed[*i].state.line.text);
                if !current {
                    return false;
                }
            }
        }
        !limited && listed_members == listed.len()
    }

    fn key<'a>(&'a self, listed: &'a [Listed], member: &'a Member) -> &'a str {
        match member {
            Member::Listed(i) => &listed[*i].state.line.key,
            Member::Kept(header) => &header.line.key,
        }
    }

    fn print(
        &self,
        listed: &[Listed],
        fresh: &HashSet<usize>,
        observed: SystemTime,
        prior: Option<&crate::prior::PriorPrint>,
    ) -> util::Print {
        let lines: Vec<(&cache::Line, bool, bool)> = self
            .members
            .iter()
            .map(|member| match member {
                Member::Listed(i) => {
                    let entry = &listed[*i];
                    match &entry.header {
                        Some(header) if !fresh.contains(i) && header.line.text != entry.state.line.text => {
                            (&header.line, false, false)
                        }
                        _ => (&entry.state.line, entry.state.unverified, entry.state.future),
                    }
                }
                Member::Kept(header) => (&header.line, false, false),
            })
            .collect();
        compose_print(&lines, observed, prior)
    }
}

fn unlisted_members(
    cache: Option<&cache::Cache>,
    stored: Option<&BTreeSet<String>>,
    listed: &HashSet<String>,
    limited: bool,
    min_date_ms: i64,
    evidence_held: bool,
) -> Unlisted {
    let mut unlisted = Unlisted {
        kept: Vec::new(),
        unknown: BTreeSet::new(),
    };
    for key in stored.into_iter().flatten().filter(|key| !listed.contains(*key)) {
        let trusted = if !limited && evidence_held {
            Some(None)
        } else {
            cache.and_then(|c| c.header(key)).map(Some)
        };
        let in_window = |entry: &Option<cache::Header>| {
            entry
                .as_ref()
                .is_some_and(|header| header.max_stamp.is_some_and(|stamp| stamp >= min_date_ms as f64))
        };
        match delivered_unlisted_member(trusted, limited, in_window) {
            DeliveredMember::Kept(Some(header)) if limited => unlisted.kept.push(header),
            DeliveredMember::Gone => {}
            DeliveredMember::Kept(_) | DeliveredMember::Unknown => {
                unlisted.unknown.insert(key.clone());
            }
        }
    }
    unlisted
}

fn next_doubt(
    current: Option<&cache::Doubt>,
    unknown: BTreeSet<String>,
    listed: &HashSet<String>,
    prior: Option<&crate::prior::PriorPrint>,
    observed_ms: i64,
    min_date_ms: i64,
) -> Option<cache::Doubt> {
    let mut doubt = current.cloned().unwrap_or(cache::Doubt {
        bound_ms: i64::MIN,
        keys: BTreeSet::new(),
    });
    doubt.keys.retain(|key| !listed.contains(key));
    if !unknown.is_empty() {
        let bound = match prior {
            Some(prior) if prior.has_newest_usage_key() => prior.newest_usage_ms(),
            _ => Some(observed_ms),
        };
        if let Some(bound) = bound {
            doubt.bound_ms = doubt.bound_ms.max(bound);
            doubt.keys.extend(unknown);
        }
    }
    (!doubt.keys.is_empty() && doubt.bound_ms >= min_date_ms).then_some(doubt)
}

fn read_page_entry(
    collector: &mut Collector,
    entry: &Listed,
    deadline: Instant,
    unreadable: &mut usize,
) -> Result<Option<DbRead>, ()> {
    let meta = match fsx::metadata(&entry.path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => {
            *unreadable += 1;
            collector.unreadable_folder("antigravity", &entry.path);
            return Ok(None);
        }
    };
    if meta.len() > AGY_MAX_DB_BYTES {
        *unreadable += 1;
        return Ok(None);
    }
    match read_db(&entry.path, util::mtime_seconds(&meta) * 1000.0, deadline) {
        Ok(read) => Ok(Some(read)),
        Err(AgyError::NotConversation) => Err(()),
        Err(_) => {
            if !collector.expired()
                && !matches!(fsx::metadata(&entry.path), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
            {
                *unreadable += 1;
            }
            Ok(None)
        }
    }
}

pub fn collect(collector: &mut Collector, home: &Path, env: &Env) -> &'static str {
    let (dirs, present) = roots(home, env, collector);
    if !present {
        return "not_installed";
    }
    let mut state = WalkState {
        dirs: HashSet::new(),
        seen: HashSet::new(),
        files: Vec::new(),
        unreadable: 0,
    };
    let mut limited = false;
    for directory in &dirs {
        let start = state.files.len();
        let walked = walk(collector, directory, directory, 0, &mut state);
        let found: Vec<PathBuf> = state.files[start..].iter().map(|(p, _)| p.clone()).collect();
        let owner = if directory.file_name().is_some_and(|n| n == "conversations") {
            directory
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| directory.clone())
        } else {
            directory.clone()
        };
        collector.count_root("antigravity", &realpath(&owner), &found);
        match walked {
            Walked::Done => {}
            Walked::Limited => {
                limited = true;
                break;
            }
            Walked::Expired => return "ok",
        }
    }
    let storekey = util::filekey("antigravity", home);
    let mut cache = cache::Cache::open(collector.agy_cache_dir.as_deref(), &storekey);
    let stored = match collector.prior_print("antigravity", &storekey) {
        None => Some(BTreeSet::new()),
        Some(prior) => cache
            .as_ref()
            .and_then(|c| c.members(|head| prior.head_eq(head)))
            .cloned(),
    };
    let observed = SystemTime::now();
    let deadline = collector.deadline();
    let mut listed: Vec<Listed> = Vec::with_capacity(state.files.len());
    for (path, session) in std::mem::take(&mut state.files) {
        if Instant::now() >= deadline {
            collector.truncated = true;
            return "ok";
        }
        let line = db_line(&path, observed);
        listed.push(Listed {
            path,
            session: util::prefix_chars(&session, util::SESSION_MAX_LEN),
            state: line,
            header: None,
        });
    }
    let listed_keys: HashSet<String> = listed.iter().map(|entry| entry.state.line.key.clone()).collect();
    if let Some(cache) = cache.as_mut() {
        cache.prune_when_done(listed_keys.clone());
    }
    let evidence_held = collector.record_evidence_held("antigravity", &storekey);
    let Unlisted { kept, unknown } = unlisted_members(
        cache.as_ref(),
        stored.as_ref(),
        &listed_keys,
        limited,
        collector.min_date_ms,
        evidence_held,
    );
    let manifest_lost = cache.is_some() && stored.is_none() && !evidence_held;
    let unknown_walk = stored.is_none() && limited;
    let doubt = cache.as_mut().and_then(|cache| {
        let next = next_doubt(
            cache.doubt(),
            unknown,
            &listed_keys,
            collector.prior_print("antigravity", &storekey),
            collector.now_ms,
            collector.min_date_ms,
        );
        cache.set_doubt(next.clone());
        next
    });
    if doubt.is_some() {
        collector.usage_partial.insert("antigravity".to_string());
    }
    let fast = Snapshot {
        members: (0..listed.len())
            .map(Member::Listed)
            .chain(kept.iter().cloned().map(Member::Kept))
            .collect(),
        suspect: unknown_walk,
    };
    if !fast.suspect && !fast.members.is_empty() {
        let prior = collector.prior_print("antigravity", &storekey);
        let current = fast.print(&listed, &HashSet::new(), observed, prior);
        let same_contents = current.change_stamp.is_none() && util::same_prior_print(prior, &current);
        let unchanged = same_contents
            && prior.is_some_and(crate::prior::PriorPrint::has_newest_usage_key)
            && !prior.is_some_and(crate::prior::PriorPrint::has_read_through_key)
            && !collector.store_messages_unsent("antigravity", &storekey);
        if unchanged {
            let mut current = current;
            current.msg_ids = prior
                .and_then(|prior| prior.extra("msgIds"))
                .and_then(|raw| serde_json::from_str(raw.get()).ok());
            let head = current.head.clone();
            collector
                .pending
                .entry("antigravity".into())
                .or_default()
                .insert(storekey.clone(), current);
            collector.carry_store_messages_sent("antigravity", &storekey);
            collector.confirm_file("antigravity", &storekey);
            if let Some(cache) = cache.as_mut() {
                let members = fast.members.iter().map(|m| fast.key(&listed, m).to_string()).collect();
                cache.record(&head, Some(&head), members);
            }
            return "ok";
        }
    }
    if manifest_lost {
        collector.usage_partial.insert("antigravity".to_string());
    }
    if let Some(cache) = cache.as_ref() {
        for entry in &mut listed {
            entry.header = cache.header(&entry.state.line.key);
        }
    }
    let mut needs: Vec<usize> = (0..listed.len())
        .filter(|i| {
            listed[*i]
                .header
                .as_ref()
                .is_none_or(|header| header.line.text != listed[*i].state.line.text)
        })
        .collect();
    needs.sort_by_key(|i| (std::cmp::Reverse(listed[*i].state.line.newest), *i));
    let page_len = needs.len().min(AGY_MAX_DBS);
    let page: HashSet<usize> = needs[..page_len].iter().copied().collect();
    let mut snapshot = Snapshot {
        members: Vec::with_capacity(listed.len() + kept.len()),
        suspect: unknown_walk,
    };
    for (i, entry) in listed.iter().enumerate() {
        if page.contains(&i) || entry.header.is_some() {
            snapshot.members.push(Member::Listed(i));
        } else if stored
            .as_ref()
            .is_none_or(|stored| stored.contains(&entry.state.line.key))
        {
            snapshot.suspect = true;
        }
    }
    snapshot.members.extend(kept.into_iter().map(Member::Kept));
    let left_behind = needs.len() - page_len;
    let found = listed.len();
    let page_limit = move |collector: &mut Collector| {
        if left_behind > 0 {
            collector.search_limit("antigravity", found - left_behind, Some(found));
        }
    };
    let mut direct: HashSet<usize> = HashSet::new();
    let mut fresh: HashSet<usize> = HashSet::new();
    if let Some(cache) = cache.as_ref() {
        for &i in &needs[..page_len] {
            if collector.expired() {
                collector.truncated = true;
                return "ok";
            }
            let read = match read_page_entry(collector, &listed[i], deadline, &mut state.unreadable) {
                Ok(Some(read)) => Some(read),
                Ok(None) => {
                    if collector.expired() {
                        collector.truncated = true;
                        return "ok";
                    }
                    continue;
                }
                Err(()) => None,
            };
            let (header, written) = cache.store(&cache::Fresh {
                line: &listed[i].state.line,
                session: &listed[i].session,
                read: read.as_ref(),
            });
            listed[i].header = header;
            fresh.insert(i);
            if !written && read.is_some() {
                direct.insert(i);
            }
        }
    } else {
        direct.extend(page.iter().copied());
        fresh.extend(page.iter().copied());
    }
    let settled = snapshot.settled(&listed, &fresh, limited);
    if snapshot.suspect || snapshot.members.is_empty() {
        page_limit(collector);
        if snapshot.members.is_empty() && !snapshot.suspect {
            return if state.unreadable > 0 { "error" } else { "ok" };
        }
        return "ok";
    }
    let prior = collector.prior_print("antigravity", &storekey);
    let mut current = snapshot.print(&listed, &fresh, observed, prior);
    current.msg_ids = prior
        .and_then(|prior| prior.extra("msgIds"))
        .and_then(|raw| serde_json::from_str(raw.get()).ok());
    let same_contents = current.change_stamp.is_none() && util::same_prior_print(prior, &current);
    let unchanged = same_contents
        && prior.is_some_and(crate::prior::PriorPrint::has_newest_usage_key)
        && !prior.is_some_and(crate::prior::PriorPrint::has_read_through_key)
        && !collector.store_messages_unsent("antigravity", &storekey);
    let head = current.head.clone();
    let members: BTreeSet<String> = snapshot
        .members
        .iter()
        .map(|m| snapshot.key(&listed, m).to_string())
        .collect();
    let prior_head = cache
        .as_ref()
        .and_then(|c| c.head_matching(|h| prior.is_some_and(|prior| prior.head_eq(h))));
    let delivered = move |cache: Option<&mut cache::Cache>| {
        if let Some(cache) = cache {
            cache.record(&head, prior_head.as_deref(), members);
        }
    };
    collector
        .pending
        .entry("antigravity".into())
        .or_default()
        .insert(storekey.clone(), current);
    page_limit(collector);
    if unchanged {
        collector.carry_store_messages_sent("antigravity", &storekey);
        collector.confirm_file("antigravity", &storekey);
        delivered(cache.as_mut());
        return "ok";
    }
    let min_date = collector.min_date_ms as f64;
    let mut include: Vec<bool> = vec![true; snapshot.members.len()];
    let mut named: HashMap<(u64, String), usize> = HashMap::new();
    let mut databases = 0usize;
    {
        fn header_of<'a>(listed: &'a [Listed], member: &'a Member) -> Option<&'a cache::Header> {
            match member {
                Member::Listed(i) => listed[*i].header.as_ref(),
                Member::Kept(header) => Some(header),
            }
        }
        let mut hot: HashSet<u64> = HashSet::new();
        let mut cold: Vec<usize> = Vec::new();
        for (index, member) in snapshot.members.iter().enumerate() {
            let Some(header) = header_of(&listed, member) else {
                continue;
            };
            if header.conversation {
                databases += 1;
                for (name, count) in &header.names {
                    *named.entry(name.clone()).or_default() += count;
                }
            }
            if header.conversation && header.max_stamp.is_some_and(|stamp| stamp >= min_date) {
                hot.extend(header.hashes.iter().copied());
            } else {
                include[index] = false;
                if header.conversation {
                    cold.push(index);
                }
            }
        }
        let mut grew = true;
        while grew {
            grew = false;
            cold.retain(|index| {
                let header = header_of(&listed, &snapshot.members[*index]).expect("cold members hold a cache entry");
                if header.hashes.iter().any(|hash| hot.contains(hash)) {
                    include[*index] = true;
                    hot.extend(header.hashes.iter().copied());
                    grew = true;
                    false
                } else {
                    true
                }
            });
        }
    }
    for header in
        listed
            .iter_mut()
            .filter_map(|entry| entry.header.as_mut())
            .chain(snapshot.members.iter_mut().filter_map(|member| match member {
                Member::Kept(header) => Some(header),
                Member::Listed(_) => None,
            }))
    {
        header.hashes = Vec::new();
    }
    let mut grouping = Grouping::default();
    for (opened, member) in snapshot.members.iter().enumerate() {
        if !include[opened] {
            continue;
        }
        if collector.expired() {
            collector.truncated = true;
            return "ok";
        }
        let read: Option<DbRead> = match member {
            Member::Listed(i) if direct.contains(i) => {
                match read_page_entry(collector, &listed[*i], deadline, &mut state.unreadable) {
                    Ok(read) => read,
                    Err(()) => continue,
                }
            }
            Member::Listed(i) if listed[*i].header.is_none() => continue,
            member => {
                let key = snapshot.key(&listed, member);
                let loaded = cache
                    .as_ref()
                    .and_then(|c| c.entry(key))
                    .and_then(|entry| entry.candidates());
                match loaded {
                    Some(candidates) => Some((candidates, Vec::new())),
                    None => {
                        state.unreadable += 1;
                        continue;
                    }
                }
            }
        };
        let Some((candidates, names)) = read else {
            if collector.expired() {
                collector.truncated = true;
                return "ok";
            }
            continue;
        };
        if grouping.len() + candidates.len() > AGY_MAX_CANDIDATES {
            collector.search_limit("antigravity", opened, Some(snapshot.members.len()));
            collector.truncated = true;
            return "ok";
        }
        let header_known = match member {
            Member::Listed(i) => listed[*i].header.is_some(),
            Member::Kept(_) => true,
        };
        if !header_known {
            databases += 1;
            for name in names {
                *named.entry(name).or_default() += 1;
            }
        }
        let session = match member {
            Member::Listed(i) => listed[*i].session.as_str(),
            Member::Kept(header) => header.session.as_str(),
        };
        grouping.add(session, candidates);
    }
    let mut ordered: Vec<((u64, String), usize)> = named.into_iter().collect();
    ordered.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut learned: HashMap<u64, String> = HashMap::new();
    for ((id, model), _) in ordered {
        learned.entry(id).or_insert(model);
    }
    grouping.merge_all(&learned);
    let mut unnamed: HashMap<String, u64> = HashMap::new();
    let prior_msg_ids = collector
        .prior_print("antigravity", &storekey)
        .and_then(|prior| prior.extra("msgIds"));
    let prior_has_ledger = prior_msg_ids.is_some();
    let ledger = KeyLedger::from_prior(prior_msg_ids);
    let (prior_mark, lookback) = collector
        .store_message_mark("antigravity", &storekey)
        .map(|(mark, complete)| (mark as i64, complete))
        .unwrap_or((i64::MIN, false));
    struct PendingMessage {
        epoch_ms: i64,
        order: usize,
        quality: u8,
        key: String,
        smallest: Option<String>,
        aliases: Vec<String>,
        session: Option<String>,
        model: String,
        tokens: [u64; 4],
    }
    impl PendingMessage {
        fn rank(&self) -> (i64, &str, usize) {
            (self.epoch_ms, &self.key, self.order)
        }
    }
    impl PartialEq for PendingMessage {
        fn eq(&self, other: &Self) -> bool {
            self.rank() == other.rank()
        }
    }
    impl Eq for PendingMessage {}
    impl PartialOrd for PendingMessage {
        fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
            Some(self.cmp(other))
        }
    }
    impl Ord for PendingMessage {
        fn cmp(&self, other: &Self) -> Ordering {
            self.rank().cmp(&other.rank())
        }
    }
    let skip_messages = same_contents && !collector.store_messages_unsent("antigravity", &storekey);
    let floor = if lookback {
        prior_mark.saturating_sub(Collector::STORE_RESUME_LOOKBACK_MS)
    } else {
        prior_mark
    };
    let send_messages =
        collector.messages_wanted && collector.capture.is_none() && state.unreadable == 0 && !skip_messages;
    let sendable = MAX_MESSAGES.saturating_sub(collector.messages.len()).saturating_add(1);
    let mut pending: BinaryHeap<PendingMessage> = BinaryHeap::new();
    let mut pending_order = 0usize;
    let mut open_untimed: BTreeSet<String> = BTreeSet::new();
    let mut observed_pins: Vec<(Vec<String>, String, i64)> = Vec::new();
    let mut seed_recent: Vec<(String, i64)> = Vec::new();
    for group in grouping.roots() {
        let epoch_ms = group.stamp as i64;
        let hour = (group.stamp >= collector.min_date_ms as f64)
            .then(|| util::hour_label(epoch_ms, collector.now_ms))
            .flatten();
        let Some(hour) = hour else {
            collector.saw_records("antigravity", &storekey, &grouping.sorted_ids(group));
            continue;
        };
        let model = util::clean_model(Some(&serde_json::Value::String(
            grouping.names.text(group.model).to_string(),
        )))
        .unwrap_or_else(|| AGY_UNKNOWN.to_string());
        let [uncached, cached, written, output] = group.tokens;
        let tokens = [uncached, output, cached, written];
        let session = grouping.names.text(group.session);
        let session_key = util::session_key("antigravity", Some(session));
        collector.usage(&Record {
            kind: "antigravity",
            filekey: &storekey,
            ids: &grouping.sorted_ids(group),
            at: epoch_ms,
            hour: &hour,
            model: &model,
            provider: None,
            session: session_key.as_deref(),
            tokens,
            cost: 0.0,
            clock: if group.quality == 0 {
                Clock::Estimated
            } else {
                Clock::Verified
            },
            stamped: false,
            events: 1,
        });
        collector.note_session("antigravity", session, None);
        if collector.messages_wanted {
            let (key, smallest, aliases) = if group.ids.is_empty() {
                let base = format!(
                    "a:{}|{epoch_ms}|{model}|[{}, {}, {}, {}]",
                    session, tokens[0], tokens[1], tokens[2], tokens[3]
                );
                let ordinal = unnamed.entry(base.clone()).or_default();
                let unit = format!("{base}|{ordinal}");
                *ordinal += 1;
                (message_key(&unit), None, Vec::new())
            } else {
                let aliases: Vec<String> = grouping.sorted_ids(group).into_iter().map(message_key).collect();
                let smallest = aliases[0].clone();
                let key = ledger.key_for_keys(&aliases);
                if group.quality < 2 {
                    open_untimed.insert(key.clone());
                }
                if key != smallest {
                    observed_pins.push((aliases.clone(), key.clone(), epoch_ms));
                }
                if !prior_has_ledger && prior_mark > 0 {
                    seed_recent.push((key.clone(), epoch_ms));
                }
                (key, Some(smallest), aliases)
            };
            if send_messages && epoch_ms >= floor {
                pending.push(PendingMessage {
                    epoch_ms,
                    order: pending_order,
                    quality: group.quality,
                    key,
                    smallest,
                    aliases,
                    session: session_key,
                    model,
                    tokens,
                });
                pending_order += 1;
                if pending.len() > sendable {
                    pending.pop();
                }
            }
        }
    }
    drop(grouping);
    let mut mark = floor;
    let mut complete = true;
    let mut sent: Vec<AgySent> = Vec::new();
    if send_messages {
        for message in pending.into_sorted_vec() {
            let before = collector.messages.len();
            collector.message(
                "antigravity",
                &storekey,
                message.key.clone(),
                message.epoch_ms,
                message.session.as_deref(),
                &message.model,
                None,
                message.tokens,
                0.0,
                u64::try_from(message.epoch_ms).ok(),
            );
            if collector.messages.len() == before {
                complete = false;
                break;
            }
            mark = mark.max(message.epoch_ms);
            sent.push(AgySent {
                key: message.key,
                smallest: message.smallest,
                aliases: message.aliases,
                at: message.epoch_ms,
                quality: message.quality,
            });
        }
    }
    collector.agy_unreadable = state.unreadable;
    if databases == 0 {
        return "error";
    }
    if state.unreadable == 0 {
        if skip_messages && collector.messages_wanted && collector.capture.is_none() {
            collector.carry_store_messages_sent("antigravity", &storekey);
        } else {
            let (next_mark, complete) = if !settled {
                (floor, false)
            } else if complete {
                (mark.max(prior_mark), true)
            } else {
                (mark, false)
            };
            if !sent.is_empty() || !observed_pins.is_empty() || !seed_recent.is_empty() {
                let prior_raw = collector
                    .pending
                    .get("antigravity")
                    .and_then(|prints| prints.get(&storekey))
                    .and_then(|print| print.msg_ids.clone());
                let plan = AgyLedgerPlan {
                    storekey: storekey.clone(),
                    prior_raw,
                    prior: ledger,
                    prior_mark,
                    min_date_ms: collector.min_date_ms,
                    open_untimed,
                    observed_pins,
                    seed_recent,
                    sent,
                };
                let ids = plan.build(plan.sent.len(), next_mark);
                if let Some(print) = collector
                    .pending
                    .get_mut("antigravity")
                    .and_then(|prints| prints.get_mut(&storekey))
                {
                    print.msg_ids = ids;
                }
                collector.agy_ledger = Some(plan);
            }
            collector.note_store_message_mark("antigravity", &storekey, next_mark.max(0) as u64, complete);
        }
        if doubt.is_none() {
            collector.read_whole("antigravity", &storekey);
        }
        collector.confirm_file("antigravity", &storekey);
        delivered(cache.as_mut());
    }
    "ok"
}

#[path = "antigravity_cache.rs"]
mod cache;

#[cfg(test)]
#[path = "antigravity_oracle.rs"]
mod oracle;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_names_read_as_t3_reads_them() {
        assert_eq!(model_name("Claude Sonnet 4.5 (Thinking)", 0), "claude-sonnet-4-5");
        assert_eq!(model_name("Gemini 3.8 Flash", 0), "gemini-3.8-flash");
        assert_eq!(model_name("", 246), "gemini-2.5-pro");
        assert_eq!(model_name("", 9999), "antigravity-model-9999");
        assert_eq!(model_name("", 0), "");
        assert_eq!(strip_suffix("a (b) (c)"), "a (b)");
    }

    #[test]
    fn varints_past_two_to_the_53_are_no_number() {
        let big = [0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f];
        assert!(matches!(varint(&big, 0).unwrap().0, Field::Big));
        assert!(matches!(varint(&[0x96, 0x01], 0).unwrap().0, Field::Int(150)));
        assert!(varint(&[0x80], 0).is_err());
    }

    fn varint_bytes(mut value: u64) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            let byte = (value & 0x7f) as u8;
            value >>= 7;
            if value == 0 {
                out.push(byte);
                return out;
            }
            out.push(byte | 0x80);
        }
    }

    fn int(field: u64, value: u64) -> Vec<u8> {
        [varint_bytes(field * 8), varint_bytes(value)].concat()
    }

    fn blob(field: u64, value: &[u8]) -> Vec<u8> {
        [
            varint_bytes(field * 8 + 2),
            varint_bytes(value.len() as u64),
            value.to_vec(),
        ]
        .concat()
    }

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            self.0 >> 33
        }
        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
    }

    fn usage(rng: &mut Rng, damaged: bool) -> Vec<u8> {
        let mut out = Vec::new();
        for key in [1u64, 2, 3, 4, 5, 9, 10] {
            if rng.below(4) != 0 {
                let value = match rng.below(10) {
                    0 => 0,
                    1 => (1 << 53) + 5,
                    _ => rng.below(5000),
                };
                out.extend(int(key, value));
            }
        }
        for key in [11u64, 12, 7] {
            match rng.below(6) {
                0 if damaged => out.extend(blob(key, &[0xff, 0xfe])),
                1 => out.extend(blob(key, " \u{a0}padded id\t".as_bytes())),
                2 | 3 => out.extend(blob(key, format!("id-{}", rng.below(40)).as_bytes())),
                _ => {}
            }
        }
        out
    }

    fn stamp(rng: &mut Rng) -> Vec<u8> {
        [
            int(1, 1_790_000_000 + rng.below(1_000_000)),
            int(2, rng.below(999_999_999)),
        ]
        .concat()
    }

    fn record(rng: &mut Rng, step: bool, damaged: bool) -> Vec<u8> {
        if damaged && rng.below(40) == 0 {
            return vec![0x80];
        }
        let mut data = Vec::new();
        if rng.below(5) != 0 {
            data.extend(blob(if step { 9 } else { 4 }, &usage(rng, damaged)));
        }
        for _ in 0..rng.below(3) {
            data.extend(blob(if step { 28 } else { 17 }, &blob(2, &usage(rng, damaged))));
        }
        let names = ["Claude Sonnet 4.5 (Thinking)", "Gemini 3.1 Pro", "", "GPT 6 (High)"];
        let name = names[rng.below(4) as usize];
        let mut model = Vec::new();
        if step {
            if !name.is_empty() {
                model.extend(blob(if rng.below(2) == 0 { 12 } else { 8 }, name.as_bytes()));
            }
            model.extend(int(1, [0, 246, 1035, 9999][rng.below(4) as usize]));
            data.extend(blob(24, &model));
            match rng.below(3) {
                0 => data.extend(blob(8, &stamp(rng))),
                1 => data.extend(blob(1, &stamp(rng))),
                _ => {}
            }
            data
        } else {
            if !name.is_empty() {
                data.extend(blob(if rng.below(2) == 0 { 19 } else { 21 }, name.as_bytes()));
            }
            data.extend(int(3, [0, 246, 1016, 777][rng.below(4) as usize]));
            if rng.below(2) == 0 {
                data.extend(blob(9, &blob(4, &stamp(rng))));
            }
            if damaged && rng.below(30) == 0 {
                return data;
            }
            blob(1, &data)
        }
    }

    fn database(path: &Path, rng: &mut Rng) {
        let connection = Connection::open(path).unwrap();
        connection.execute_batch("BEGIN").unwrap();
        let shape = rng.below(4);
        let damaged = rng.below(3) == 0;
        if shape != 1 {
            connection
                .execute_batch("CREATE TABLE gen_metadata (idx, data)")
                .unwrap();
            for i in 0..rng.below(300) {
                let idx: rusqlite::types::Value = match if damaged { rng.below(60) } else { 99 } {
                    0 => rusqlite::types::Value::Text("x".into()),
                    1 => rusqlite::types::Value::Real(i as f64 + 0.5),
                    _ => rusqlite::types::Value::Integer(i as i64),
                };
                let data: rusqlite::types::Value = match if damaged { rng.below(80) } else { 99 } {
                    0 => rusqlite::types::Value::Null,
                    1 => rusqlite::types::Value::Text("text".into()),
                    _ => rusqlite::types::Value::Blob(record(rng, false, damaged)),
                };
                connection
                    .execute("INSERT INTO gen_metadata VALUES (?1, ?2)", (idx, data))
                    .unwrap();
            }
        }
        if shape != 2 {
            connection
                .execute_batch("CREATE TABLE steps (idx, metadata, content)")
                .unwrap();
            for i in 0..rng.below(600) {
                let metadata: rusqlite::types::Value = match if damaged { rng.below(70) } else { 99 } {
                    0 => rusqlite::types::Value::Null,
                    1 => rusqlite::types::Value::Text("text".into()),
                    _ => rusqlite::types::Value::Blob(record(rng, true, damaged)),
                };
                connection
                    .execute(
                        "INSERT INTO steps VALUES (?1, ?2, ?3)",
                        (i as i64, metadata, "conversation text"),
                    )
                    .unwrap();
            }
        }
        if shape == 3 || rng.below(2) == 0 {
            connection
                .execute_batch("CREATE TABLE trajectory_metadata_blob (data)")
                .unwrap();
            for _ in 0..rng.below(4) {
                let data: rusqlite::types::Value = match if damaged { rng.below(5) } else { 2 + rng.below(3) } {
                    0 => rusqlite::types::Value::Null,
                    1 => rusqlite::types::Value::Blob(vec![0x80]),
                    2 => rusqlite::types::Value::Blob(Vec::new()),
                    _ => rusqlite::types::Value::Blob(blob(2, &stamp(rng))),
                };
                connection
                    .execute("INSERT INTO trajectory_metadata_blob VALUES (?1)", [data])
                    .unwrap();
            }
        }
        if shape == 0 && rng.below(8) == 0 {
            connection
                .execute_batch("DROP TABLE gen_metadata; DROP TABLE IF EXISTS steps")
                .unwrap();
        }
        connection.execute_batch("COMMIT").unwrap();
    }

    fn random_candidate(rng: &mut Rng) -> Candidate {
        const MODELS: [&str; 4] = ["", AGY_UNKNOWN, "gemini-3-pro", "claude-sonnet-4-5"];
        let keys = (0..rng.below(4))
            .map(|_| format!("antigravity:{}:{}", [11, 12, 7][rng.below(3) as usize], rng.below(24)))
            .collect();
        Candidate {
            keys,
            stamp: 1_790_000_000_000.0 + rng.below(5) as f64 * 1000.0,
            quality: rng.below(3) as u8,
            tokens: std::array::from_fn(|_| rng.below(50)),
            t3_model: MODELS[1 + rng.below(3) as usize].to_string(),
            static_model: MODELS[rng.below(4) as usize].to_string(),
            ids: (rng.below(6), rng.below(6)),
        }
    }

    fn clone_candidate(candidate: &Candidate) -> Candidate {
        Candidate {
            keys: candidate.keys.clone(),
            stamp: candidate.stamp,
            quality: candidate.quality,
            tokens: candidate.tokens,
            t3_model: candidate.t3_model.clone(),
            static_model: candidate.static_model.clone(),
            ids: candidate.ids,
        }
    }

    #[test]
    fn interned_grouping_answers_as_the_grouping_that_held_every_string() {
        let (mut merged, mut unknown_first) = (0, 0);
        for case in 0..2000u64 {
            let mut rng = Rng(case.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
            let read: Vec<(String, Vec<Candidate>)> = (0..1 + rng.below(5))
                .map(|db| {
                    let candidates = (0..rng.below(12)).map(|_| random_candidate(&mut rng)).collect();
                    (format!("session-{db}"), candidates)
                })
                .collect();
            let learned: HashMap<u64, String> = (0..rng.below(4))
                .map(|id| {
                    (
                        id,
                        ["learned-a", "learned-b", AGY_UNKNOWN][rng.below(3) as usize].to_string(),
                    )
                })
                .collect();
            let held = oracle::held_groups(&read, &learned);
            let mut grouping = Grouping::default();
            for (session, candidates) in &read {
                grouping.add(session, candidates.iter().map(clone_candidate).collect());
            }
            grouping.merge_all(&learned);
            let interned: Vec<oracle::GroupOutcome> = grouping
                .roots()
                .map(|group| {
                    (
                        grouping.names.text(group.session).to_string(),
                        grouping.names.text(group.model).to_string(),
                        group.stamp.to_bits(),
                        group.quality,
                        group.tokens,
                        grouping.sorted_ids(group).into_iter().map(str::to_string).collect(),
                    )
                })
                .collect();
            assert_eq!(interned, held, "case {case}");
            let candidates: usize = read.iter().map(|(_, c)| c.len()).sum();
            merged += usize::from(held.len() < candidates);
            unknown_first += usize::from(read.iter().flat_map(|(_, c)| c).any(|c| c.t3_model == AGY_UNKNOWN));
        }
        assert!(
            merged > 500 && unknown_first > 500,
            "merged {merged}, unknown {unknown_first}"
        );
    }

    #[test]
    fn the_streaming_reader_answers_as_the_reader_that_held_every_blob() {
        let dir = tempfile::tempdir().unwrap();
        let deadline = Instant::now() + Duration::from_secs(600);
        let (mut ok, mut refused) = (0, 0);
        for case in 0..400u64 {
            let mut rng = Rng(case.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
            let path = dir.path().join(format!("case-{case}.db"));
            database(&path, &mut rng);
            let streamed = read_db(&path, 1_790_000_000_000.0, deadline);
            let held = oracle::read_db(&path, 1_790_000_000_000.0, deadline);
            match (&streamed, &held) {
                (Ok(a), Ok(b)) => {
                    assert_eq!(a.0, b.0, "case {case}: candidates");
                    assert_eq!(a.1, b.1, "case {case}: names");
                    ok += 1;
                }
                (Err(a), Err(b)) => {
                    assert_eq!(a, b, "case {case}: refusal");
                    refused += 1;
                }
                _ => panic!(
                    "case {case}: streamed {streamed:?} but held {held:?}",
                    streamed = streamed.as_ref().map(|r| r.0.len()),
                    held = held.as_ref().map(|r| r.0.len())
                ),
            }
        }
        assert!(ok > 100 && refused > 50, "ok {ok}, refused {refused}");
    }
}
