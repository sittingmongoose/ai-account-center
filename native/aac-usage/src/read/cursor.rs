use super::sqlite;
use crate::collector::{Collector, MAX_MESSAGES};
use crate::evidence::{Clock, Record};
use crate::prior::CompactHash;
use crate::util::{self, Print, ReadProgress};
use rusqlite::types::{Value as Sql, ValueRef};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::ops::Bound;
use std::path::{Path, PathBuf};
use std::time::Instant;

mod store;
use store::Store;

pub const MAX_PROJECTS: usize = 4096;
pub const MAX_STORES_PER_PROJECT: usize = 256;
pub const MAX_STORES: usize = 2048;

fn folders(base: &Path, limit: usize) -> (Vec<PathBuf>, bool, Vec<PathBuf>) {
    let entries = match std::fs::read_dir(base) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return (Vec::new(), false, Vec::new()),
        Err(_) => return (Vec::new(), false, vec![base.to_path_buf()]),
    };
    let mut names: Vec<String> = Vec::new();
    let mut failures = Vec::new();
    for entry in entries {
        match entry {
            Ok(entry) => {
                if names.len() > limit {
                    break;
                }
                names.push(entry.file_name().to_string_lossy().into_owned());
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => failures.push(base.to_path_buf()),
        }
    }
    let cut = names.len() > limit;
    names.sort();
    names.truncate(limit);
    let found = names
        .into_iter()
        .map(|name| base.join(name))
        .filter(|path| match crate::fsx::metadata(path) {
            Ok(meta) => meta.is_dir() && (!crate::fsx::is_link(path) || crate::fsx::link_inside(path, base).is_some()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(_) => {
                failures.push(path.clone());
                false
            }
        })
        .collect();
    (found, cut, failures)
}

pub fn stores(home: &Path) -> (Vec<PathBuf>, bool, Vec<PathBuf>) {
    let projects_dir = home.join(".cursor").join("projects");
    let (projects, mut cut, mut failures) = folders(&projects_dir, MAX_PROJECTS);
    let mut found = Vec::new();
    for project in projects {
        let store_base = project.join("sdk-agent-store");
        let (agents, cut_here, failed) = folders(&store_base, MAX_STORES_PER_PROJECT);
        cut |= cut_here;
        failures.extend(failed);
        for store in agents {
            let db = store.join("index.db");
            match crate::fsx::metadata(&db) {
                Ok(meta) if meta.is_file() => {
                    found.push(db);
                    if found.len() >= MAX_STORES {
                        return (found, true, failures);
                    }
                }
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => failures.push(store),
            }
        }
    }
    (found, cut, failures)
}

pub fn tokens(input: u64, output: u64, read: u64, write: u64, total: Option<u64>) -> Option<[u64; 4]> {
    let inside = input.checked_add(output)?;
    let outside = inside.checked_add(read)?.checked_add(write)?;
    match total {
        Some(total) if total == inside => Some([input.checked_sub(read)?.checked_sub(write)?, output, read, write]),
        Some(total) if total == outside => Some([input, output, read, write]),
        None if read == 0 && write == 0 => Some([input, output, 0, 0]),
        _ => None,
    }
}

const MAX_DELTA_BYTES: usize = 16 * 1024 * 1024;
type RunId = [u8; 32];

fn run_time(started: &Sql, finished: &Sql) -> Option<i64> {
    [finished, started]
        .into_iter()
        .find_map(|column| sqlite::text(column).and_then(|stamp| util::iso_ms(&stamp)))
}

fn hash_column(hash: &mut Sha256, value: ValueRef<'_>) {
    let mut bytes = |tag: u8, value: &[u8]| {
        hash.update([tag]);
        hash.update((value.len() as u64).to_le_bytes());
        hash.update(value);
    };
    match value {
        ValueRef::Null => bytes(0, &[]),
        ValueRef::Integer(n) => bytes(1, &n.to_le_bytes()),
        ValueRef::Real(n) => bytes(2, &n.to_bits().to_le_bytes()),
        ValueRef::Text(s) => bytes(3, s),
        ValueRef::Blob(s) => bytes(4, s),
    }
}

fn same_revision(prior: &crate::prior::PriorPrint, print: &Print) -> bool {
    prior.head_eq(&print.head)
        && prior.tail_eq(&print.tail)
        && prior.read_through() == print.progress.as_ref().and_then(|progress| progress.through)
        && print
            .file_identity
            .as_deref()
            .is_some_and(|identity| prior.file_identity_eq_str(identity))
        && sqlite::same(Some(prior), print)
}

#[derive(Default)]
struct Prefix {
    hash: Sha256,
    last: Option<i64>,
}

impl Prefix {
    fn note(&mut self, rowid: i64, row: &rusqlite::Row<'_>) -> rusqlite::Result<()> {
        self.last = Some(rowid);
        for column in 0..13 {
            hash_column(&mut self.hash, row.get_ref(column)?);
        }
        Ok(())
    }

    fn digest(&self) -> String {
        CompactHash::Sha256(self.hash.clone().finalize().into()).to_hex_string()
    }
}

struct ReadBudget {
    row_limit: Option<usize>,
    rows: usize,
    bytes: usize,
    deadline: Instant,
}

impl ReadBudget {
    fn exceeded_rows(&self) -> bool {
        self.row_limit.is_some_and(|limit| self.rows > limit)
    }

    fn note(&mut self) -> rusqlite::Result<()> {
        self.rows += 1;
        if self.exceeded_rows() || Instant::now() >= self.deadline {
            return Err(rusqlite::Error::InvalidQuery);
        }
        Ok(())
    }

    fn buffer(&mut self, row: &rusqlite::Row<'_>) -> rusqlite::Result<()> {
        self.bytes += size_of::<[Sql; 12]>();
        for i in 1..13 {
            self.bytes += match row.get_ref(i)? {
                ValueRef::Text(value) | ValueRef::Blob(value) => value.len(),
                _ => 0,
            };
        }
        if self.bytes > MAX_DELTA_BYTES {
            return Err(rusqlite::Error::InvalidQuery);
        }
        Ok(())
    }
}

type Run = Vec<Sql>;

fn run_of(row: &rusqlite::Row<'_>) -> rusqlite::Result<Run> {
    let mut run = Vec::with_capacity(12);
    for i in 1..13 {
        run.push(row.get(i)?);
    }
    Ok(run)
}

fn run_id(run: &[Sql], cutoff: i64) -> Option<RunId> {
    if run[10] != Sql::Integer(1) || run_time(&run[3], &run[4]).is_some_and(|at| at < cutoff) {
        return None;
    }
    let (Sql::Text(id), Sql::Text(_)) = (&run[0], &run[1]) else {
        return None;
    };
    Some(Sha256::digest(id.as_bytes()).into())
}

#[derive(Default)]
struct SeenRuns {
    committed: HashSet<RunId>,
    store: Vec<RunId>,
    lost_proof: bool,
}

impl SeenRuns {
    fn insert(&mut self, id: RunId) -> bool {
        if !self.committed.insert(id) {
            return false;
        }
        self.store.push(id);
        true
    }

    fn finish_store(&mut self, accepted: bool) {
        if accepted {
            self.store.clear();
        } else {
            for id in self.store.drain(..) {
                self.committed.remove(&id);
            }
        }
    }
}

enum MessageTo<'a> {
    Skip,
    Send,
    Hold(&'a mut Vec<HeldMessage>),
}

struct HeldMessage {
    key: String,
    at: i64,
    session: Option<String>,
    model: String,
    tokens: [u64; 4],
    offset: Option<u64>,
}

impl HeldMessage {
    fn send(self, collector: &mut Collector, filekey: &str) {
        collector.message(
            "cursor",
            filekey,
            self.key,
            self.at,
            self.session.as_deref(),
            &self.model,
            None,
            self.tokens,
            0.0,
            self.offset,
        );
    }
}

struct Withheld {
    from: u64,
    limit: usize,
    before_mark: Vec<HeldMessage>,
    from_mark: Vec<HeldMessage>,
}

impl Withheld {
    fn target(&mut self, offset: Option<u64>) -> MessageTo<'_> {
        let list = if offset.is_some_and(|offset| offset < self.from) {
            &mut self.before_mark
        } else {
            &mut self.from_mark
        };
        if list.len() < self.limit {
            MessageTo::Hold(list)
        } else {
            MessageTo::Skip
        }
    }

    fn release(self, collector: &mut Collector, filekey: &str, prefix_held: bool) {
        if !prefix_held {
            for message in self.before_mark {
                message.send(collector, filekey);
            }
        }
        for message in self.from_mark {
            message.send(collector, filekey);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_run(
    collector: &mut Collector,
    filekey: &str,
    agents: &mut HashMap<String, Option<String>>,
    runs_seen: &mut SeenRuns,
    unreadable: &mut sqlite::Unreadable,
    run: &[Sql],
    message: MessageTo<'_>,
    offset: Option<u64>,
) -> bool {
    let at = run_time(&run[3], &run[4]);
    let key = match &run[0] {
        Sql::Text(run_id) => Some(util::sha256_hex(format!("aac-msg-v1:cursor:{run_id}").as_bytes())[..16].to_string()),
        _ => None,
    };
    if let Some(key) = &key {
        collector.saw_records("cursor", filekey, &[key.as_str()]);
    }
    if run[10] == Sql::Integer(2) && at.is_none_or(|at| at >= collector.min_date_ms) {
        unreadable.record(at);
    }
    let Some(id) = run_id(run, collector.min_date_ms) else {
        return false;
    };
    if !runs_seen.insert(id) {
        return true;
    }
    let (Some(key), Sql::Text(agent_id)) = (key, &run[1]) else {
        return false;
    };
    let numbers: Vec<Option<u64>> = run[5..9].iter().map(sqlite::count).collect();
    let total = match &run[9] {
        Sql::Null => None,
        other => sqlite::count(other),
    };
    let (Some(input), Some(output), Some(read), Some(write)) = (numbers[0], numbers[1], numbers[2], numbers[3]) else {
        unreadable.record(at);
        return false;
    };
    let Some(split) = tokens(input, output, read, write, total) else {
        unreadable.record(at);
        return false;
    };
    let Some(epoch_ms) = at else {
        unreadable.record(at);
        return false;
    };
    let Some(hour) = util::hour_label(epoch_ms, collector.now_ms) else {
        return false;
    };
    let model = util::clean_model(Some(&Value::String(
        sqlite::text(&run[2]).unwrap_or_else(|| "unknown-cursor-model".into()),
    )))
    .unwrap_or_else(|| "unknown-cursor-model".into());
    let session_key = util::session_key("cursor", Some(agent_id));
    if !collector.usage(&Record {
        kind: "cursor",
        filekey,
        ids: &[key.as_str()],
        at: epoch_ms,
        hour: &hour,
        model: &model,
        provider: None,
        session: session_key.as_deref(),
        tokens: split,
        cost: 0.0,
        clock: Clock::Verified,
        stamped: false,
        events: 1,
    }) {
        collector.row_cap = true;
        return false;
    }
    let cwd = agents.entry(agent_id.clone()).or_default();
    if collector.capture_cwd && cwd.is_none() {
        *cwd = sqlite::text(&run[11]);
    }
    if matches!(message, MessageTo::Skip) {
        return false;
    }
    let held = HeldMessage {
        key,
        at: epoch_ms,
        session: session_key,
        model,
        tokens: split,
        offset,
    };
    match message {
        MessageTo::Send => held.send(collector, filekey),
        MessageTo::Hold(list) => list.push(held),
        MessageTo::Skip => {}
    }
    false
}

struct Resume {
    through: u64,
    prefix: String,
    cutoff: i64,
}

fn finish_print(print: &mut Print, prefix: Prefix, cutoff: i64, resume: Option<Resume>) {
    print.tail = prefix.digest();
    print.sqlite_min_date_ms = Some(cutoff);
    print.progress = Some(ReadProgress {
        through: u64::try_from(prefix.last.unwrap_or(0)).ok(),
        from: resume.as_ref().map(|resume| resume.through),
        state: resume.map(|resume| {
            json!({
                "cursorPrefix": resume.prefix,
                "cursorMinDateMs": resume.cutoff,
            })
        }),
        ..ReadProgress::default()
    });
}

struct Delta {
    key: String,
    print: Print,
    runs: Vec<Run>,
}

fn read_delta(
    collector: &Collector,
    db: &Path,
    key: String,
    order: usize,
    owners: &mut HashMap<RunId, usize>,
    budget: &mut ReadBudget,
) -> Option<Delta> {
    let prior = collector.prior_print("cursor", &key)?;
    let previous_cutoff = prior.sqlite_min_date_ms()?;
    let cutoff = collector.min_date_ms;
    let through = prior.read_through()?;
    if cutoff < previous_cutoff || prior.wal_unread() || !prior.has_newest_usage_key() {
        return None;
    }
    let mut store = Store::open(db, collector.deadline(), Some(prior))?;
    let identity = store.print.file_identity.as_deref()?;
    if !prior.file_identity_eq_str(identity) || store.print.wal_unread == Some(true) {
        return None;
    }
    let (join, creation) = store.schema(collector.capture_cwd, collector.messages_wanted).ok()??;
    let creation = creation?;
    if !prior.head_eq(&creation) {
        return None;
    }
    if !store.has_rowid()
        || prior.msg_future_after().is_some()
        || (collector.messages_wanted
            && !(prior.msg_through() == Some(through.saturating_add(1))
                && prior
                    .msg_head()
                    .is_some_and(|head| prior.tail_eq(&head.to_hex_string()))))
    {
        return None;
    }
    let end = i64::try_from(through).ok()?;
    let mut prefix = Prefix::default();
    store
        .rows(join, true, Bound::Included(end), |rowid, row| {
            budget.note()?;
            prefix.note(rowid, row)?;
            let usage: i64 = row.get(11)?;
            let at = run_time(&row.get(4)?, &row.get(5)?);
            if usage != 0
                && at.is_some_and(|at| {
                    (previous_cutoff <= at && at < cutoff) || at > collector.now_ms.saturating_add(3_600_000)
                })
            {
                return Err(rusqlite::Error::InvalidQuery);
            }
            if usage == 1
                && at.is_none_or(|at| at >= cutoff)
                && let (ValueRef::Text(id), ValueRef::Text(_)) = (row.get_ref(1)?, row.get_ref(2)?)
            {
                owners.entry(Sha256::digest(id).into()).or_insert(order);
            }
            Ok(())
        })
        .ok()?;
    let before = prefix.digest();
    if prefix.last.unwrap_or(0) != end || !prior.tail_eq(&before) {
        return None;
    }
    if collector.messages_wanted
        && !(prior.msg_through() == Some(through.saturating_add(1))
            && prior.msg_head().is_some_and(|head| head.eq_str(&before)))
    {
        return None;
    }
    let mut runs = Vec::new();
    store
        .rows(join, true, Bound::Excluded(end), |rowid, row| {
            budget.note()?;
            budget.buffer(row)?;
            prefix.note(rowid, row)?;
            let run = run_of(row)?;
            if run_time(&run[3], &run[4]).is_some_and(|at| at > collector.now_ms.saturating_add(3_600_000)) {
                return Err(rusqlite::Error::InvalidQuery);
            }
            runs.push(run);
            Ok(())
        })
        .ok()?;
    if !store.verified() {
        return None;
    }
    store.print.head = creation;
    let delta = collector.cursor_incremental && !collector.messages_wanted;
    let resume = delta.then(|| Resume {
        through,
        prefix: before.clone(),
        cutoff: previous_cutoff,
    });
    finish_print(&mut store.print, prefix, cutoff, resume);
    if !delta && (!runs.is_empty() || !same_revision(prior, &store.print)) {
        return None;
    }
    if collector.messages_wanted {
        store.print.msg_through = Some(through.saturating_add(1));
        store.print.msg_head = Some(before);
    } else if let Some(sent) = prior.msg_through() {
        store.print.msg_through = Some(sent);
        store.print.msg_head = prior.msg_head().map(|head| head.to_hex_string());
    }
    Some(Delta {
        key,
        print: store.print,
        runs,
    })
}

fn read_full(
    collector: &mut Collector,
    db: &Path,
    key: &str,
    agents: &mut HashMap<String, Option<String>>,
    seen: &mut SeenRuns,
    budget: &mut ReadBudget,
    same_store_set: bool,
) -> bool {
    let copies_exposed = seen.lost_proof
        && collector
            .prior_print("cursor", key)
            .is_some_and(|prior| prior.msg_copies());
    let allow_msg_resume = same_store_set && !copies_exposed;
    match read_full_attempt(collector, db, key, agents, seen, budget, allow_msg_resume) {
        ReadFull::Ok => true,
        ReadFull::Failed => {
            seen.lost_proof = true;
            false
        }
        ReadFull::RetryFromZero => {
            seen.lost_proof = true;
            matches!(
                read_full_attempt(collector, db, key, agents, seen, budget, false),
                ReadFull::Ok
            )
        }
    }
}

enum ReadFull {
    Ok,
    Failed,
    RetryFromZero,
}

#[derive(Clone, Copy)]
enum CursorPrefixCheck {
    Tail { end: i64, same: bool },
    PriorHead { end: i64 },
}

fn read_full_attempt(
    collector: &mut Collector,
    db: &Path,
    key: &str,
    agents: &mut HashMap<String, Option<String>>,
    seen: &mut SeenRuns,
    budget: &mut ReadBudget,
    allow_msg_resume: bool,
) -> ReadFull {
    let Some(mut store) = Store::open(db, collector.deadline(), collector.prior_print("cursor", key)) else {
        return ReadFull::Failed;
    };
    let mut unreadable = sqlite::Unreadable::default();
    let mut store_agents = HashMap::new();
    let messages_cut = collector.messages_cut;
    let mut resume_mismatch = false;
    let read: rusqlite::Result<_> = (|| {
        if let Some((join, creation)) = store.schema(collector.capture_cwd, collector.messages_wanted)? {
            let other_flag_creation = match creation {
                Some(_) => store
                    .schema(collector.capture_cwd, !collector.messages_wanted)?
                    .and_then(|(_, other)| other),
                None => None,
            };
            let marked = creation.as_deref().and_then(|creation| {
                let prior = collector.prior_print("cursor", key).filter(|prior| {
                    prior
                        .sqlite_min_date_ms()
                        .is_some_and(|prev| prev <= collector.min_date_ms)
                        && !prior.wal_unread()
                        && store.print.wal_unread != Some(true)
                        && store
                            .print
                            .file_identity
                            .as_deref()
                            .is_some_and(|id| prior.file_identity_eq_str(id))
                        && (prior.head_eq(creation)
                            || other_flag_creation.as_deref().is_some_and(|other| prior.head_eq(other)))
                })?;
                let sent = prior.msg_through()?;
                let aggregate_page = prior.read_state_json().get("aggregatePage") == Some(&Value::Bool(true));
                if aggregate_page {
                    let end = prior
                        .msg_head()
                        .and_then(|_| i64::try_from(sent.checked_sub(1)?).ok())?;
                    Some((sent, CursorPrefixCheck::PriorHead { end }))
                } else if prior.msg_head().is_none_or(|head| prior.tail_eq(&head.to_hex_string())) {
                    let end = i64::try_from(prior.read_through()?).ok()?;
                    Some((
                        sent,
                        CursorPrefixCheck::Tail {
                            end,
                            same: sqlite::same_contents(Some(prior), &store.print),
                        },
                    ))
                } else {
                    let end = i64::try_from(sent.checked_sub(1)?).ok()?;
                    Some((sent, CursorPrefixCheck::PriorHead { end }))
                }
            });
            let same_msgs = allow_msg_resume
                && collector.messages_wanted
                && matches!(marked, Some((_, CursorPrefixCheck::Tail { same: true, .. })));
            let mut pending_check = marked
                .filter(|_| !same_msgs && allow_msg_resume)
                .map(|(_, check)| match check {
                    CursorPrefixCheck::Tail { end, .. } => (end, false),
                    CursorPrefixCheck::PriorHead { end } => (end, true),
                });
            let mut tail_check = pending_check
                .filter(|(_, prior_head_only)| *prior_head_only)
                .and_then(|_| collector.prior_print("cursor", key))
                .filter(|prior| prior.read_state_json().get("aggregatePage") != Some(&Value::Bool(true)))
                .and_then(|prior| prior.read_through())
                .and_then(|through| i64::try_from(through).ok());
            let mut tail_held = None;
            let mut msg_from = match marked {
                Some((sent, _)) if same_msgs || (collector.messages_wanted && pending_check.is_some()) => sent,
                _ => 0,
            };
            let mut withheld = pending_check
                .filter(|_| collector.messages_wanted && !same_msgs && msg_from > 0)
                .map(|_| Withheld {
                    from: msg_from,
                    limit: MAX_MESSAGES.saturating_sub(collector.messages.len()).saturating_add(1),
                    before_mark: Vec::new(),
                    from_mark: Vec::new(),
                });
            let mut prefix_held = None;
            let mut prefix = Prefix::default();
            let seal = creation.is_some();
            let has_rowid = store.has_rowid();
            let future_limit = collector.now_ms.saturating_add(3_600_000);
            let matured_after = marked
                .and_then(|_| collector.prior_print("cursor", key))
                .and_then(|prior| prior.msg_future_after());
            let mut future_seen = false;
            let mut copies = false;
            let cutoff = collector.min_date_ms;
            let previous_cutoff = collector
                .prior_print("cursor", key)
                .and_then(|prior| prior.sqlite_min_date_ms());
            let mut aged_out = false;
            store.rows(join, has_rowid, Bound::Unbounded, |rowid, row| {
                budget.note()?;
                if pending_check.is_some_and(|(end, _)| rowid > end || !seal) {
                    let prior_head_only = pending_check.is_some_and(|(_, prior_head_only)| prior_head_only);
                    pending_check = None;
                    prefix_held = Some(false);
                    if !prior_head_only {
                        tail_held = Some(false);
                    }
                    msg_from = 0;
                    if let Some(withheld) = withheld.take() {
                        withheld.release(collector, key, false);
                    }
                }
                if tail_check.is_some_and(|end| rowid > end || !seal) {
                    tail_check = None;
                    tail_held = Some(false);
                }
                if seal {
                    prefix.note(rowid, row)?;
                }
                let run = run_of(row)?;
                let at = run_time(&run[3], &run[4]);
                future_seen |= at.is_some_and(|at| at > future_limit);
                aged_out |= run[10] != Sql::Integer(0)
                    && previous_cutoff.is_some_and(|previous| at.is_some_and(|at| previous <= at && at < cutoff));
                let matured = matured_after.is_some_and(|after| at.is_some_and(|at| at > after && at <= future_limit));
                let msg_offset = (seal && rowid >= 0).then_some(rowid as u64);
                let forced = matured && msg_from > 0 && msg_offset.is_some_and(|offset| offset < msg_from);
                let message = match withheld.as_mut() {
                    _ if forced => MessageTo::Send,
                    Some(withheld) => withheld.target(msg_offset),
                    None if msg_from == 0 || msg_offset.is_none_or(|off| off >= msg_from) => MessageTo::Send,
                    None => MessageTo::Skip,
                };
                copies |= emit_run(
                    collector,
                    key,
                    &mut store_agents,
                    seen,
                    &mut unreadable,
                    &run,
                    message,
                    msg_offset.filter(|_| !forced),
                );
                if collector.row_cap {
                    return Err(rusqlite::Error::InvalidQuery);
                }
                if let Some((check_end, prior_head_only)) = pending_check
                    && check_end == rowid
                {
                    pending_check = None;
                    let digest = prefix.digest();
                    let held = seal
                        && collector.prior_print("cursor", key).is_some_and(|prior| {
                            if prior_head_only {
                                prior.msg_head().is_some_and(|head| head.eq_str(&digest))
                            } else {
                                prior.tail_eq(&digest) && prior.msg_head().is_none_or(|head| head.eq_str(&digest))
                            }
                        });
                    prefix_held = Some(held);
                    if !prior_head_only {
                        tail_held = Some(held);
                    }
                    if !held {
                        msg_from = 0;
                    }
                    if let Some(withheld) = withheld.take() {
                        withheld.release(collector, key, held);
                    }
                }
                if let Some(check_end) = tail_check
                    && check_end == rowid
                {
                    tail_check = None;
                    let digest = prefix.digest();
                    tail_held = Some(
                        seal && collector
                            .prior_print("cursor", key)
                            .is_some_and(|prior| prior.tail_eq(&digest)),
                    );
                }
                Ok(())
            })?;
            if let Some((_, prior_head_only)) = pending_check.take() {
                prefix_held = Some(false);
                if !prior_head_only {
                    tail_held = Some(false);
                }
                if let Some(withheld) = withheld.take() {
                    withheld.release(collector, key, false);
                }
            }
            if tail_check.take().is_some() {
                tail_held = Some(false);
            }
            if aged_out || !((same_msgs && msg_from > 0) || tail_held == Some(true)) {
                seen.lost_proof = true;
            }
            let fresh_future = future_seen.then_some(future_limit);
            if collector.messages_wanted && !collector.messages_cut {
                store.print.msg_copies = copies.then_some(true);
                store.print.msg_future_after = fresh_future;
            } else {
                let prior = collector.prior_print("cursor", key);
                store.print.msg_copies = (copies || prior.is_some_and(|prior| prior.msg_copies())).then_some(true);
                store.print.msg_future_after = prior.and_then(|prior| prior.msg_future_after()).or(fresh_future);
            }
            if let Some(creation) = creation.filter(|_| seal) {
                store.print.head = creation;
                finish_print(&mut store.print, prefix, collector.min_date_ms, None);
                if same_msgs {
                    let verified = collector.prior_print("cursor", key).is_some_and(|prior| {
                        prior.tail_eq(&store.print.tail)
                            && prior.read_through()
                                == store.print.progress.as_ref().and_then(|progress| progress.through)
                            && prior.msg_head().is_none_or(|head| head.eq_str(&store.print.tail))
                    });
                    if !verified {
                        resume_mismatch = true;
                        return Ok(());
                    }
                }
                let resumed = same_msgs || prefix_held == Some(true);
                if collector.messages_wanted {
                    let done_through = store
                        .print
                        .progress
                        .as_ref()
                        .and_then(|progress| progress.through)
                        .map(|through| through.saturating_add(1));
                    if !collector.messages_cut {
                        collector.msg_cursor.remove(&("cursor".to_owned(), key.to_owned()));
                        store.print.msg_through = done_through;
                        store.print.msg_head = Some(store.print.tail.clone());
                    } else if let Some(last) = collector.msg_cursor.remove(&("cursor".to_owned(), key.to_owned())) {
                        store.print.msg_through = Some(last.saturating_add(1));
                        store.print.msg_head = None;
                    } else if resumed && let Some(prior) = collector.prior_print("cursor", key) {
                        store.print.msg_through = prior.msg_through();
                        store.print.msg_head = prior
                            .msg_head()
                            .filter(|head| head.eq_str(&store.print.tail) || prefix_held == Some(true))
                            .map(|head| head.to_hex_string());
                    }
                } else if resumed && let Some(prior) = collector.prior_print("cursor", key) {
                    store.print.msg_through = prior.msg_through();
                    store.print.msg_head = prior
                        .msg_head()
                        .filter(|head| head.eq_str(&store.print.tail) || prefix_held == Some(true))
                        .map(|head| head.to_hex_string());
                }
            } else if same_msgs {
                resume_mismatch = true;
            }
        }
        Ok(())
    })();
    let accepted = !resume_mismatch && read.is_ok() && store.verified();
    if !accepted {
        collector.msg_cursor.remove(&("cursor".to_owned(), key.to_owned()));
        if !seen.store.is_empty() {
            collector.drop_file_rows(&HashSet::from([key.to_owned()]));
            collector.messages_cut = messages_cut;
        }
    }
    seen.finish_store(accepted);
    if resume_mismatch {
        return ReadFull::RetryFromZero;
    }
    if !accepted {
        return ReadFull::Failed;
    }
    for (agent, cwd) in store_agents {
        let held = agents.entry(agent).or_default();
        if held.is_none() {
            *held = cwd;
        }
    }
    if store.print.wal_unread == Some(true) {
        collector.kind_wal_unread.insert("cursor".into());
    }
    publish_print(collector, key, store.print, &unreadable);
    ReadFull::Ok
}

fn publish_print(collector: &mut Collector, key: &str, print: Print, unreadable: &sqlite::Unreadable) {
    collector
        .pending
        .entry("cursor".into())
        .or_default()
        .insert(key.to_owned(), print);
    unreadable.publish(collector, "cursor", key);
    collector.confirm_file("cursor", key);
}

fn discard_set(collector: &mut Collector) {
    collector.withhold_kind("cursor");
}

pub fn t3_threads(home: &Path, collector: &mut Collector) -> HashMap<String, (String, String)> {
    let db = home.join(".t3").join("userdata").join("statev2.sqlite");
    let mut found = HashMap::new();
    if !crate::fsx::discovery_metadata(collector, "cursor", &db).is_some_and(|meta| meta.is_file()) {
        return found;
    }
    let Some((connection, _)) = sqlite::open(&db, collector.deadline()) else {
        return found;
    };
    let read: rusqlite::Result<Vec<(Sql, Sql, Sql)>> = (|| {
        let mut statement = connection.prepare(
            "SELECT thread_id, provider_instance_id, \
             json_extract(payload_json, '$.nativeThreadRef.nativeId') \
             FROM orchestration_v2_projection_provider_threads \
             WHERE driver = 'cursor' AND json_valid(payload_json) LIMIT 100000",
        )?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        rows.collect()
    })();
    for (thread, instance, native) in read.unwrap_or_default() {
        let (Some(thread), Some(instance), Some(native)) =
            (sqlite::text(&thread), sqlite::text(&instance), sqlite::text(&native))
        else {
            continue;
        };
        let bounded = |t: &str| !t.is_empty() && t.len() <= 200 && !t.chars().any(char::is_control);
        if bounded(&thread) && bounded(&instance) {
            found.insert(native, (thread, instance));
        }
    }
    found
}

fn held_stores(prior: &crate::prior::PriorKindMap) -> usize {
    prior
        .iter()
        .filter(|(_, print)| !crate::evidence::is_tombstone(print))
        .count()
}

fn deltas_fit(prior: &crate::prior::PriorKindMap, stores: usize, central_takes_tombstones: bool) -> bool {
    held_stores(prior) == stores
        && (central_takes_tombstones || !prior.iter().any(|(_, print)| crate::evidence::is_tombstone(print)))
}

pub fn collect(collector: &mut Collector, home: &Path, extra: &[PathBuf]) -> &'static str {
    let mut homes = vec![(home.to_path_buf(), "default")];
    homes.extend(extra.iter().map(|base| (base.clone(), "extra")));
    let mut dbs: Vec<PathBuf> = Vec::new();
    let mut failures: Vec<PathBuf> = Vec::new();
    let mut cut = false;
    let mut any_root = false;
    for (base, origin) in &homes {
        let projects = base.join(".cursor").join("projects");
        collector.note_root("cursor", &projects, origin);
        if collector
            .gate_dirs("cursor", std::slice::from_ref(&projects))
            .is_empty()
        {
            continue;
        }
        any_root = true;
        let (found, cut_here, failed) = stores(base);
        collector.count_root("cursor", &util::realpath(&projects), &found);
        dbs.extend(found);
        failures.extend(failed);
        cut |= cut_here;
    }
    for folder in &failures {
        collector.unreadable_folder("cursor", folder);
    }
    if cut {
        collector.search_limit("cursor", dbs.len(), None);
        return "ok";
    }
    let inventory_complete = !collector.usage_partial.contains("cursor");
    collector.cursor_snapshot = inventory_complete.then_some("whole");
    if !any_root || dbs.is_empty() {
        return if inventory_complete { "not_installed" } else { "ok" };
    }
    dbs.sort();
    dbs.dedup();
    collector.run_stores += dbs.len();
    let mut agents = HashMap::new();
    let mut seen = SeenRuns::default();
    let deadline = collector.deadline();
    let row_limit = collector.lines_left.and_then(|limit| usize::try_from(limit).ok());
    let new_budget = || ReadBudget {
        row_limit,
        rows: 0,
        bytes: 0,
        deadline,
    };
    let mut budget = new_budget();
    let mut owners = HashMap::new();
    let cutoff = collector.min_date_ms;
    let deltas = collector
        .prior_kind("cursor")
        .filter(|prior| inventory_complete && deltas_fit(prior, dbs.len(), collector.cursor_tombstones))
        .and_then(|_| {
            dbs.iter()
                .enumerate()
                .map(|(i, db)| read_delta(collector, db, util::filekey("cursor", db), i, &mut owners, &mut budget))
                .collect::<Option<Vec<_>>>()
        })
        .filter(|deltas| {
            !deltas.iter().enumerate().any(|(i, delta)| {
                delta.runs.iter().any(|run| {
                    run_id(run, cutoff).is_some_and(|id| owners.get(&id).is_some_and(|previous| i < *previous))
                })
            })
        });

    if let Some(deltas) = deltas {
        seen.committed.extend(owners.into_keys());
        collector.cursor_snapshot = Some(if collector.cursor_incremental && !collector.messages_wanted {
            "delta"
        } else {
            "same"
        });
        for mut delta in deltas {
            let extends = !delta.runs.is_empty();
            let mut unreadable = sqlite::unreadable_before(collector, "cursor", &delta.key);
            let mut copies = collector
                .prior_print("cursor", &delta.key)
                .is_some_and(|prior| prior.msg_copies());
            for run in delta.runs {
                copies |= emit_run(
                    collector,
                    &delta.key,
                    &mut agents,
                    &mut seen,
                    &mut unreadable,
                    &run,
                    MessageTo::Send,
                    None,
                );
                if collector.row_cap {
                    discard_set(collector);
                    return "ok";
                }
            }
            seen.finish_store(true);
            delta.print.msg_copies = copies.then_some(true);
            publish_print(collector, &delta.key, delta.print, &unreadable);
            if extends {
                collector.read_extend("cursor", &delta.key);
            }
        }
    } else {
        drop(owners);
        budget = new_budget();
        let same_store_set = inventory_complete
            && collector.prior_kind("cursor").is_some_and(|prior| {
                held_stores(prior) == dbs.len()
                    && dbs
                        .iter()
                        .all(|db| prior.get_str(&util::filekey("cursor", db)).is_some())
            });
        let mut failed = 0;
        for db in &dbs {
            let key = util::filekey("cursor", db);
            if read_full(collector, db, &key, &mut agents, &mut seen, &mut budget, same_store_set) {
                collector.read_whole("cursor", &key);
            } else {
                if collector.expired() || collector.row_cap || budget.exceeded_rows() {
                    collector.truncated = true;
                    discard_set(collector);
                    return "ok";
                }
                collector.read_failure("cursor", key);
                failed += 1;
            }
        }
        if failed > 0 {
            collector.cursor_snapshot = None;
            if failed == dbs.len() {
                return "error";
            }
        }
    }
    let threads = if agents.is_empty() || collector.expired() {
        HashMap::new()
    } else {
        t3_threads(home, collector)
    };
    for (agent, cwd) in agents {
        collector.note_session("cursor", None, &agent, cwd);
        if let Some((thread, instance)) = threads.get(&agent) {
            collector.note_t3("cursor", &agent, thread, instance);
        }
    }
    "ok"
}
