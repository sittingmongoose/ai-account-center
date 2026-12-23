use crate::collector::{Collector, Tokens};
use crate::fsx::private_files::{
    DirLock, HeldLock, TEMP_SUFFIX, locked_dir, open_temp, private_dir, read_capped, write_replacing,
};
use crate::prior::{CompactHash, PriorKindMap, PriorPrint, PriorState};
use crate::read::fast_hash::key_hash;
use crate::sealed_bin::{Reader, Writer, unsealed};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::fs;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

const ENTRY_MAGIC: &[u8; 8] = b"AACRECE1";
const REREAD_MAGIC: &[u8; 8] = b"AACRECR1";
const FRESH_SPOOL_MAGIC: &[u8; 8] = b"AACRECF2";
const MAX_ENTRY_BYTES: u64 = 256 * 1024 * 1024;
const MAX_REREAD_BYTES: u64 = 4 * 1024 * 1024;
const ENTRY_SUFFIX: &str = ".rec";
const KEPT_SUFFIX: &str = ".kep";
const REREAD_NAME: &str = "reread.bin";
const FRESH_SPOOL_NAME: &str = "fresh.spool";
const STAGE_SPOOL_NAME: &str = "stage.spool";
pub const FOLDER: &str = "analytics-records-v1";
const KINDS: [&str; 9] = [
    "antigravity",
    "claude",
    "codex",
    "cursor",
    "devin",
    "grok",
    "muse",
    "omp",
    "vibe",
];
const SESSION_KINDS: [&str; 6] = ["claude", "codex", "grok", "muse", "omp", "vibe"];
const PRUNED_KINDS: [&str; 3] = ["claude", "codex", "omp"];
const MATCHED_BY_COUNTS: [&str; 2] = ["claude", "codex"];
const COUNTED_EACH_TIME: [&str; 1] = ["codex"];
const TOMBSTONE_KINDS: [&str; 8] = ["claude", "codex", "cursor", "devin", "grok", "muse", "omp", "vibe"];
pub const TOMBSTONE_HEAD: &str = "aac-gone-v1:";
const UNDECIDED_NAME: &str = "aac-undecided-v1:";
const BACKFILL_BYTES: u64 = 512 * 1024 * 1024;
const SPILL_RECORD_BUDGET: usize = 16_384;
const FRESH_MEM_BUDGET: usize = 512 * 1024;
const STAGE_MEM_BUDGET: usize = 512 * 1024;
const EXISTING_REC: u8 = 1;
const EXISTING_KEPT: u8 = 2;
const EXISTING_BOTH: u8 = EXISTING_REC | EXISTING_KEPT;

pub fn kind_folder(kind: &str) -> String {
    format!("{kind}.r{}", crate::read::reader_revision(kind))
}

pub(crate) fn catch_up_id(record: u64) -> String {
    format!("catch-up:{record:016x}")
}

pub(crate) fn is_tombstone(print: &PriorPrint) -> bool {
    print.head_string().is_some_and(|head| head.starts_with(TOMBSTONE_HEAD))
}

pub(crate) fn is_fresh_tombstone(print: &crate::util::Print) -> bool {
    print.head.starts_with(TOMBSTONE_HEAD)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Whole,
    Extend,
    Exact,
}

impl Mode {
    fn to_u8(self) -> u8 {
        match self {
            Self::Whole => 0,
            Self::Extend => 1,
            Self::Exact => 2,
        }
    }

    fn from_u8(byte: u8) -> Option<Self> {
        match byte {
            0 => Some(Self::Whole),
            1 => Some(Self::Extend),
            2 => Some(Self::Exact),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clock {
    Verified,
    Estimated,
}

pub struct Record<'a> {
    pub kind: &'a str,
    pub filekey: &'a str,
    pub ids: &'a [&'a str],
    pub at: i64,
    pub hour: &'a str,
    pub model: &'a str,
    pub provider: Option<&'a str>,
    pub session: Option<&'a str>,
    pub tokens: Tokens,
    pub cost: f64,
    pub clock: Clock,
    pub stamped: bool,
    pub events: u64,
}

#[derive(Clone)]
enum Ids {
    One(u64),
    Many(Box<[u64]>),
}

impl From<Vec<u64>> for Ids {
    fn from(ids: Vec<u64>) -> Ids {
        match ids.as_slice() {
            [id] => Ids::One(*id),
            _ => Ids::Many(ids.into_boxed_slice()),
        }
    }
}

impl std::ops::Deref for Ids {
    type Target = [u64];

    fn deref(&self) -> &[u64] {
        match self {
            Ids::One(id) => std::slice::from_ref(id),
            Ids::Many(ids) => ids,
        }
    }
}

#[derive(Clone)]
struct Rec {
    ids: Ids,
    at: i64,
    model: u32,
    provider: u32,
    session: u32,
    tokens: Tokens,
    cost: f64,
    clock: Clock,
    stamped: bool,
    eventless: bool,
    kept: bool,
}

impl Rec {
    fn as_record<'a>(&self, kind: &'a str, filekey: &'a str, names: &'a Names, hour: &'a str) -> Record<'a> {
        Record {
            kind,
            filekey,
            ids: &[],
            at: self.at,
            hour,
            model: names.text(self.model).unwrap_or_default(),
            provider: names.text(self.provider),
            session: names.text(self.session),
            tokens: self.tokens,
            cost: self.cost,
            clock: self.clock,
            stamped: self.stamped,
            events: u64::from(!self.eventless),
        }
    }
}

const NAMES_SCANNED: usize = 16;

#[derive(Default)]
struct Names {
    list: Vec<Box<str>>,
    index: Option<HashMap<Box<str>, u32>>,
}

impl Names {
    fn find(&self, text: &str) -> Option<u32> {
        match &self.index {
            Some(index) => index.get(text).copied(),
            None => self
                .list
                .iter()
                .position(|name| &**name == text)
                .map(|at| at as u32 + 1),
        }
    }

    fn add(&mut self, text: &str) -> u32 {
        self.list.push(text.into());
        let id = self.list.len() as u32;
        match self.index.as_mut() {
            Some(index) => {
                index.insert(text.into(), id);
            }
            None if self.list.len() > NAMES_SCANNED => {
                self.index = Some(
                    self.list
                        .iter()
                        .enumerate()
                        .map(|(at, name)| (name.clone(), at as u32 + 1))
                        .collect(),
                );
            }
            None => {}
        }
        id
    }

    fn known(&self, text: Option<&str>) -> Option<u32> {
        text.map_or(Some(0), |text| self.find(text))
    }

    fn id(&mut self, text: Option<&str>) -> u32 {
        let Some(text) = text else {
            return 0;
        };
        self.find(text).unwrap_or_else(|| self.add(text))
    }

    fn text(&self, id: u32) -> Option<&str> {
        id.checked_sub(1)
            .and_then(|i| self.list.get(i as usize))
            .map(|name| &**name)
    }

    fn approx_bytes(&self) -> usize {
        self.list.capacity() * std::mem::size_of::<Box<str>>()
            + self.list.iter().map(|name| name.len()).sum::<usize>()
            + self.index.as_ref().map_or(0, |index| index.capacity() * 40)
    }
}

#[derive(Default)]
struct IdSet(Vec<u64>);

impl IdSet {
    fn of(mut ids: Vec<u64>) -> IdSet {
        ids.sort_unstable();
        ids.dedup();
        ids.shrink_to_fit();
        IdSet(ids)
    }

    fn contains(&self, id: &u64) -> bool {
        self.0.binary_search(id).is_ok()
    }
}

#[derive(Default)]
struct Records {
    names: Names,
    recs: Vec<Rec>,
    seen: Vec<u64>,
    sessions: Option<HashSet<String>>,
    undecided: usize,
}

impl Records {
    fn note(&mut self, usage: &Record<'_>) {
        let mut ids: Vec<u64> = usage.ids.iter().map(|id| key_hash(id)).collect();
        ids.sort_unstable();
        ids.dedup();
        let rec = Rec {
            ids: Ids::from(ids),
            at: usage.at,
            model: self.names.id(Some(usage.model)),
            provider: self.names.id(usage.provider),
            session: self.names.id(usage.session),
            tokens: usage.tokens,
            cost: usage.cost,
            clock: usage.clock,
            stamped: usage.stamped,
            eventless: usage.events == 0,
            kept: false,
        };
        if self.recs.capacity() == 0 {
            self.recs.reserve_exact(1);
        }
        self.recs.push(rec);
    }

    fn adopt(&mut self, from: &Names, rec: &Rec, kept: bool) -> Rec {
        Rec {
            model: self.names.id(from.text(rec.model)),
            provider: self.names.id(from.text(rec.provider)),
            session: self.names.id(from.text(rec.session)),
            kept,
            ..rec.clone()
        }
    }

    fn merge_from(&mut self, mut later: Records) {
        for rec in later.recs {
            let adopted = self.adopt(&later.names, &rec, rec.kept);
            self.recs.push(adopted);
        }
        self.seen.append(&mut later.seen);
        if later.sessions.is_some() {
            self.sessions = later.sessions;
        }
    }

    fn saw(&mut self, ids: &[&str]) {
        self.seen.extend(ids.iter().map(|id| key_hash(id)));
    }

    fn has_session(&self, session: Option<&str>) -> bool {
        self.sessions
            .as_ref()
            .is_none_or(|sessions| session.is_none_or(|session| sessions.contains(session)))
    }

    fn decided(&self) -> usize {
        self.recs.len() - self.undecided
    }

    fn ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.recs
            .iter()
            .flat_map(|rec| rec.ids.iter().copied())
            .chain(self.seen.iter().copied())
    }

    fn mem_items(&self) -> usize {
        self.recs.len() + self.seen.len()
    }

    fn approx_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.names.approx_bytes()
            + self.recs.capacity() * std::mem::size_of::<Rec>()
            + self.seen.capacity() * std::mem::size_of::<u64>()
            + self.sessions.as_ref().map_or(0, |sessions| {
                sessions.capacity() * 32 + sessions.iter().map(String::len).sum::<usize>()
            })
    }

    fn encode_spool(&self, home: &str, kind: &str, filekey: &str, mode: Mode) -> Vec<u8> {
        let entry = self.encode(home, kind, filekey, crate::read::reader_revision(kind));
        let mut out = Writer(FRESH_SPOOL_MAGIC.to_vec());
        out.str(filekey);
        out.u8(mode.to_u8());
        out.u32(self.seen.len() as u32);
        for id in &self.seen {
            out.u64(*id);
        }
        match &self.sessions {
            None => out.u8(0),
            Some(sessions) => {
                out.u8(1);
                out.u32(sessions.len() as u32);
                for session in sessions {
                    out.str(session);
                }
            }
        }
        out.0.extend_from_slice(&entry);
        drop(entry);
        out.sealed()
    }

    fn decode_spool(bytes: &[u8], home: &str, kind: &str) -> Option<(String, Mode, Records)> {
        let end = unsealed(bytes, FRESH_SPOOL_MAGIC)?;
        let mut input = Reader {
            data: &bytes[..end],
            at: FRESH_SPOOL_MAGIC.len(),
        };
        let filekey = input.str()?.to_string();
        let mode = Mode::from_u8(input.u8()?)?;
        let count = input.count(8)?;
        let mut seen = Vec::with_capacity(count);
        for _ in 0..count {
            seen.push(input.u64()?);
        }
        let sessions = match input.u8()? {
            0 => None,
            1 => {
                let count = input.count(4)?;
                let mut sessions = HashSet::with_capacity(count);
                for _ in 0..count {
                    sessions.insert(input.str()?.to_string());
                }
                Some(sessions)
            }
            _ => return None,
        };
        let mut records = Records::decode(
            &bytes[input.at..end],
            home,
            kind,
            &filekey,
            crate::read::reader_revision(kind),
        )?;
        records.seen = seen;
        records.sessions = sessions;
        Some((filekey, mode, records))
    }

    fn encode(&self, home: &str, kind: &str, filekey: &str, revision: u16) -> Vec<u8> {
        let mut out = Writer(ENTRY_MAGIC.to_vec());
        out.str(home);
        out.str(kind);
        out.str(filekey);
        out.u32(u32::from(revision));
        let undecided = (self.undecided > 0).then(|| format!("{UNDECIDED_NAME}{}", self.undecided));
        out.u32((self.names.list.len() + usize::from(undecided.is_some())) as u32);
        for name in self.names.list.iter().map(|name| &**name).chain(undecided.as_deref()) {
            out.str(name);
        }
        out.u32(self.recs.len() as u32);
        for rec in &self.recs {
            out.varint(rec.ids.len() as u64);
            for id in rec.ids.iter() {
                out.u64(*id);
            }
            out.u64(rec.at as u64);
            out.varint(u64::from(rec.model));
            out.varint(u64::from(rec.provider));
            out.varint(u64::from(rec.session));
            for token in rec.tokens {
                out.varint(token);
            }
            out.f64(rec.cost);
            out.u8(u8::from(rec.clock == Clock::Estimated)
                | (u8::from(rec.kept) << 1)
                | (u8::from(rec.stamped) << 2)
                | (u8::from(rec.eventless) << 3));
        }
        out.sealed()
    }

    fn decode(bytes: &[u8], home: &str, kind: &str, filekey: &str, revision: u16) -> Option<Records> {
        let end = unsealed(bytes, ENTRY_MAGIC)?;
        let mut input = Reader {
            data: &bytes[..end],
            at: ENTRY_MAGIC.len(),
        };
        if input.str()? != home || input.str()? != kind || input.str()? != filekey {
            return None;
        }
        if input.u32()? != u32::from(revision) {
            return None;
        }
        let mut records = Records::default();
        let mut names = input.count(4)?;
        while names > 0 {
            names -= 1;
            let name = input.str()?;
            if names == 0
                && let Some(undecided) = name.strip_prefix(UNDECIDED_NAME)
            {
                records.undecided = undecided.parse().ok()?;
                break;
            }
            if records.names.find(name).is_some() {
                return None;
            }
            records.names.add(name);
        }
        let known = |id: u64| -> Option<u32> {
            let id = u32::try_from(id).ok()?;
            (id as usize <= records.names.list.len()).then_some(id)
        };
        let count = input.count(22)?;
        let mut recs = Vec::with_capacity(count);
        for _ in 0..count {
            let n = usize::try_from(input.varint()?).ok()?;
            if n == 0 || n.checked_mul(8)? > end - input.at {
                return None;
            }
            let mut ids = Vec::with_capacity(n);
            for _ in 0..n {
                ids.push(input.u64()?);
            }
            let at = input.u64()? as i64;
            let model = known(input.varint()?)?;
            let provider = known(input.varint()?)?;
            let session = known(input.varint()?)?;
            let tokens = [input.varint()?, input.varint()?, input.varint()?, input.varint()?];
            let cost = input.f64()?;
            let flags = input.u8()?;
            if model == 0 || flags > 15 {
                return None;
            }
            recs.push(Rec {
                ids: Ids::from(ids),
                at,
                model,
                provider,
                session,
                tokens,
                cost,
                clock: if flags & 1 == 1 {
                    Clock::Estimated
                } else {
                    Clock::Verified
                },
                stamped: flags & 4 == 4,
                eventless: flags & 8 == 8,
                kept: flags & 2 == 2,
            });
        }
        records.recs = recs;
        (input.at == end && records.undecided <= records.recs.len()).then_some(records)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Turn {
    Shown,
    InsideTotal,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Written {
    BeforeLastReading,
    SinceLastReading,
}

struct TurnMatch<'a> {
    fresh: &'a mut Records,
    old: &'a Records,
    shows: Vec<Option<usize>>,
    missing: Vec<usize>,
    found: HashMap<usize, Turn>,
}

impl TurnMatch<'_> {
    fn pair(&mut self, old: usize, fresh: usize) {
        self.shows[fresh] = Some(old);
        let known = &self.old.recs[old].ids;
        let rec = &mut self.fresh.recs[fresh];
        if known[..] != rec.ids[..] {
            let mut ids = [&rec.ids[..], &known[..]].concat();
            ids.sort_unstable();
            ids.dedup();
            rec.ids = Ids::from(ids);
        }
        self.found.insert(old, Turn::Shown);
    }

    fn take_missing(&mut self, mut take: impl FnMut(&mut Self, usize) -> bool) {
        let mut missing = std::mem::take(&mut self.missing);
        missing.retain(|&at| !take(self, at));
        self.missing = missing;
    }

    fn by_id(&mut self, each_occurrence: bool) {
        let mut holders: Vec<(u64, usize)> = self
            .fresh
            .recs
            .iter()
            .enumerate()
            .flat_map(|(at, rec)| rec.ids.iter().map(move |id| (*id, at)))
            .collect();
        holders.sort_unstable();
        let seen: HashSet<u64> = self.fresh.seen.iter().copied().collect();
        self.take_missing(|turns, at| {
            let held = |id: u64| {
                holders[holders.partition_point(|(held, _)| *held < id)..]
                    .iter()
                    .take_while(move |(held, _)| *held == id)
                    .map(|(_, fresh)| *fresh)
            };
            let ids = &turns.old.recs[at].ids;
            if let Some(fresh) = ids
                .iter()
                .find_map(|id| held(*id).find(|&fresh| turns.shows[fresh].is_none()))
            {
                turns.pair(at, fresh);
                return true;
            }
            let named = !each_occurrence && ids.iter().any(|id| seen.contains(id) || held(*id).next().is_some());
            if named {
                turns.found.insert(at, Turn::Shown);
            }
            named
        });
    }

    fn by_counts(&mut self, totals: &HashSet<usize>, written: Written) {
        let newest = self.old.recs.iter().map(|rec| rec.at).max();
        let mut again: HashMap<Tokens, VecDeque<usize>> = HashMap::new();
        for (at, rec) in self.fresh.recs.iter().enumerate() {
            let within = Some(rec.at) <= newest;
            if self.shows[at].is_none() && !totals.contains(&at) && within == (written == Written::BeforeLastReading) {
                again.entry(rec.tokens).or_default().push_back(at);
            }
        }
        self.take_missing(|turns, at| {
            let rec = &turns.old.recs[at];
            if rec.kept && written == Written::SinceLastReading {
                return false;
            }
            again
                .get_mut(&rec.tokens)
                .and_then(VecDeque::pop_front)
                .map(|fresh| turns.pair(at, fresh))
                .is_some()
        });
    }

    fn cover(&mut self, old: usize, fresh: usize, room: &mut Tokens) {
        let rec = &mut self.fresh.recs[fresh];
        for ((room, rest), own) in room.iter_mut().zip(&mut rec.tokens).zip(self.old.recs[old].tokens) {
            *room -= own;
            *rest -= own;
        }
        rec.eventless |= rec.tokens == Tokens::default();
        self.found.insert(old, Turn::InsideTotal);
    }

    fn run_that_fills(&self, room: &Tokens) -> Option<std::ops::Range<usize>> {
        let mut sum = Tokens::default();
        let mut start = 0;
        for (end, &at) in self.missing.iter().enumerate() {
            for (sum, own) in sum.iter_mut().zip(self.old.recs[at].tokens) {
                *sum = sum.saturating_add(own);
            }
            while sum.iter().zip(room).any(|(sum, room)| sum > room) {
                for (sum, own) in sum.iter_mut().zip(self.old.recs[self.missing[start]].tokens) {
                    *sum = sum.saturating_sub(own);
                }
                start += 1;
            }
            if sum == *room {
                return Some(start..end + 1);
            }
        }
        None
    }

    fn inside_totals(&mut self, totals: &[usize]) {
        let mut rooms: VecDeque<(usize, Tokens)> = VecDeque::new();
        for &fresh in totals {
            let mut room = self.fresh.recs[fresh].tokens;
            if let Some(old) = self.shows[fresh] {
                for (room, own) in room.iter_mut().zip(self.old.recs[old].tokens) {
                    *room = room.saturating_sub(own);
                }
            }
            if room == Tokens::default() {
                continue;
            }
            match self.run_that_fills(&room) {
                Some(run) => {
                    let covered: Vec<usize> = self.missing.drain(run).collect();
                    for old in covered {
                        self.cover(old, fresh, &mut room);
                    }
                }
                None => rooms.push_back((fresh, room)),
            }
        }
        self.take_missing(|turns, at| {
            let tokens = turns.old.recs[at].tokens;
            let Some((fresh, room)) = rooms
                .iter_mut()
                .find(|(_, room)| room.iter().zip(tokens).all(|(room, own)| *room >= own))
            else {
                return false;
            };
            turns.cover(at, *fresh, room);
            true
        });
    }

    fn by_instant(&mut self) {
        let mut rewritten: HashMap<(u32, i64), Vec<usize>> = HashMap::new();
        for (at, rec) in self.fresh.recs.iter().enumerate().rev() {
            if self.shows[at].is_none() && rec.tokens != Tokens::default() {
                rewritten.entry((rec.session, rec.at)).or_default().push(at);
            }
        }
        let at_its_instant = |turns: &Self, at: usize| {
            let rec = &turns.old.recs[at];
            let session = turns.fresh.names.known(turns.old.names.text(rec.session))?;
            rewritten.get(&(session, rec.at))
        };
        self.take_missing(|turns, at| {
            let one = at_its_instant(turns, at)
                .and_then(|held| held.iter().rev().copied().find(|&fresh| turns.shows[fresh].is_none()));
            one.map(|fresh| turns.pair(at, fresh)).is_some()
        });
        self.take_missing(|turns, at| {
            let shared = at_its_instant(turns, at)
                .and_then(|held| held.last().copied())
                .filter(|_| !turns.old.recs[at].kept);
            shared.map(|fresh| turns.pair(at, fresh)).is_some()
        });
    }
}

fn match_turns(kind: &str, fresh: &mut Records, old: &Records, open: std::ops::Range<usize>) -> HashMap<usize, Turn> {
    let mut missing: Vec<usize> = open.collect();
    missing.sort_by_key(|&at| (old.recs[at].kept, old.recs[at].at));
    let marks: HashSet<u64> = fresh.seen.iter().copied().collect();
    let totals: Vec<usize> = (0..fresh.recs.len())
        .filter(|&at| {
            !marks.is_empty()
                && fresh.recs[at]
                    .ids
                    .iter()
                    .any(|id| marks.contains(&key_hash(&catch_up_id(*id))))
        })
        .collect();
    let mut turns = TurnMatch {
        shows: vec![None; fresh.recs.len()],
        fresh,
        old,
        missing,
        found: HashMap::new(),
    };
    turns.by_id(COUNTED_EACH_TIME.contains(&kind));
    turns.take_missing(|turns, at| {
        let empty = turns.old.recs[at].tokens == Tokens::default();
        if empty {
            turns.found.insert(at, Turn::Shown);
        }
        empty
    });
    if turns.missing.is_empty() {
        return turns.found;
    }
    let (known, new): (Vec<usize>, Vec<usize>) = totals.iter().copied().partition(|&at| turns.shows[at].is_some());
    let by_counts = MATCHED_BY_COUNTS.contains(&kind);
    let totals: HashSet<usize> = totals.into_iter().collect();
    turns.inside_totals(&known);
    if by_counts {
        turns.by_counts(&totals, Written::BeforeLastReading);
    }
    turns.inside_totals(&new);
    if by_counts {
        turns.by_counts(&totals, Written::SinceLastReading);
    }
    turns.by_instant();
    turns.found
}

struct Elsewhere {
    ids: HashSet<u64>,
    unsure: bool,
}

struct DirCache {
    root: PathBuf,
    ensured: HashSet<String>,
    wrote_temp: HashSet<String>,
}

impl DirCache {
    fn new(root: PathBuf) -> Self {
        Self {
            root,
            ensured: HashSet::new(),
            wrote_temp: HashSet::new(),
        }
    }

    fn kind_dir(&self, kind: &str) -> PathBuf {
        self.root.join(kind_folder(kind))
    }

    fn entry_name(kind: &str, filekey: &str, kept: bool) -> Option<String> {
        let suffix = if kept { KEPT_SUFFIX } else { ENTRY_SUFFIX };
        (valid_kind(kind) && valid_filekey(filekey)).then(|| format!("{filekey}{suffix}"))
    }

    fn entry_path(&self, kind: &str, filekey: &str, kept: bool) -> Option<PathBuf> {
        Self::entry_name(kind, filekey, kept).map(|name| self.kind_dir(kind).join(name))
    }

    fn existing_mask(&self, kind: &str, filekey: &str) -> u8 {
        let mut mask = 0;
        if self.entry_path(kind, filekey, false).is_some_and(|path| path.exists()) {
            mask |= EXISTING_REC;
        }
        if self.entry_path(kind, filekey, true).is_some_and(|path| path.exists()) {
            mask |= EXISTING_KEPT;
        }
        mask
    }

    fn ensure_kind_dir(&mut self, kind: &str) -> Option<PathBuf> {
        let folder = self.kind_dir(kind);
        if self.ensured.contains(kind) {
            return Some(folder);
        }
        private_dir(&folder)?;
        self.ensured.insert(kind.to_string());
        Some(folder)
    }

    fn note_temp(&mut self, kind: &str) {
        self.wrote_temp.insert(kind.to_string());
    }

    fn remove_entries(&self, kind: &str, filekey: &str, skip_kept: Option<bool>, mask: u8) {
        if mask == 0 {
            return;
        }
        for kept in [false, true] {
            let bit = if kept { EXISTING_KEPT } else { EXISTING_REC };
            if skip_kept != Some(kept)
                && mask & bit != 0
                && let Some(path) = self.entry_path(kind, filekey, kept)
            {
                let _ = fs::remove_file(path);
            }
        }
    }

    fn cleanup_temps(&self) {
        clean_and_collect_stored(&self.root, false);
        for kind in &self.wrote_temp {
            clean_and_collect_stored(&self.kind_dir(kind), false);
        }
    }

    fn remove_stale_folders(&self) {
        let current: HashSet<String> = KINDS.iter().map(|kind| kind_folder(kind)).collect();
        let Ok(names) = fs::read_dir(&self.root) else {
            return;
        };
        for name in names.flatten() {
            let text = name.file_name().to_string_lossy().into_owned();
            let ours = KINDS
                .iter()
                .any(|kind| text == *kind || text.strip_prefix(kind).is_some_and(|rest| rest.starts_with(".r")));
            if ours && !current.contains(&text) && name.file_type().is_ok_and(|kind| kind.is_dir()) {
                let _ = fs::remove_dir_all(name.path());
            }
        }
    }
}

fn write_frame(writer: &mut BufWriter<fs::File>, payload: &[u8]) -> std::io::Result<u64> {
    let len = u32::try_from(payload.len())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "frame too large"))?;
    writer.write_all(&len.to_le_bytes())?;
    writer.write_all(payload)?;
    Ok(4 + u64::from(len))
}

fn read_first_byte(reader: &mut BufReader<fs::File>, byte: &mut [u8; 1]) -> std::io::Result<bool> {
    loop {
        match reader.read(byte) {
            Ok(0) => return Ok(false),
            Ok(_) => return Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
}

fn read_frame_into(reader: &mut BufReader<fs::File>, buf: &mut Vec<u8>) -> std::io::Result<Option<usize>> {
    let mut head = [0u8; 4];
    let mut first = [0u8; 1];
    if !read_first_byte(reader, &mut first)? {
        return Ok(None);
    }
    head[0] = first[0];
    reader.read_exact(&mut head[1..])?;
    let len = u32::from_le_bytes(head) as usize;
    if len as u64 > MAX_ENTRY_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "frame exceeds cap",
        ));
    }
    buf.resize(len, 0);
    reader.read_exact(buf)?;
    Ok(Some(len))
}

struct FreshSpool {
    path: PathBuf,
    writer: Option<BufWriter<fs::File>>,
    written: u64,
    forgotten_before: HashMap<String, u64>,
}

impl Drop for FreshSpool {
    fn drop(&mut self) {
        self.writer = None;
        let _ = fs::remove_file(&self.path);
    }
}

impl FreshSpool {
    fn open(dir: &Path) -> std::io::Result<Self> {
        let (path, file) = open_temp(dir, FRESH_SPOOL_NAME)?;
        Ok(Self {
            path,
            writer: Some(BufWriter::new(file)),
            written: 0,
            forgotten_before: HashMap::new(),
        })
    }

    fn write_entry(&mut self, home: &str, kind: &str, filekey: &str, mode: Mode, records: &Records) -> bool {
        let Some(writer) = self.writer.as_mut() else {
            return false;
        };
        let frame = records.encode_spool(home, kind, filekey, mode);
        match write_frame(writer, &frame) {
            Ok(bytes) => {
                self.written = self.written.saturating_add(bytes);
                true
            }
            Err(_) => {
                self.abort_tail();
                false
            }
        }
    }

    fn abort_tail(&mut self) {
        if let Some(mut writer) = self.writer.take() {
            let _ = writer.flush();
            if let Ok(file) = writer.into_inner() {
                let _ = file.set_len(self.written);
            }
        }
    }

    fn finish_writing(&mut self) -> bool {
        let Some(mut writer) = self.writer.take() else {
            return true;
        };
        if writer.flush().is_err() {
            if let Ok(file) = writer.into_inner() {
                let _ = file.set_len(self.written);
            }
            return false;
        }
        true
    }

    fn for_each(&self, home: &str, kind: &str, mut visit: impl FnMut(String, Mode, Records)) -> bool {
        let Ok(file) = crate::fsx::open_regular(&self.path) else {
            return false;
        };
        let mut reader = BufReader::new(file);
        let mut buf = Vec::new();
        let mut pos = 0u64;
        loop {
            let len = match read_frame_into(&mut reader, &mut buf) {
                Ok(Some(len)) => len,
                Ok(None) => return true,
                Err(_) => return false,
            };
            let frame_start = pos;
            pos = pos.saturating_add(4 + len as u64);
            let Some((filekey, mode, records)) = Records::decode_spool(&buf, home, kind) else {
                return false;
            };
            if self
                .forgotten_before
                .get(&filekey)
                .is_some_and(|&cut| frame_start < cut)
            {
                continue;
            }
            visit(filekey, mode, records);
        }
    }
}

#[derive(Default)]
struct KindFresh {
    active: HashMap<String, Records>,
    finished: Vec<(String, Mode, Records)>,
    finished_index: HashMap<String, usize>,
    finished_bytes: usize,
    finished_records: usize,
    retained_ids: Vec<u64>,
    retained_delivered: HashSet<u64>,
    spool: Option<FreshSpool>,
    spool_failed: bool,
}

impl KindFresh {
    fn is_empty(&self) -> bool {
        self.active.is_empty() && self.finished.is_empty() && self.spool.is_none()
    }

    fn entry_overhead(filekey: &str) -> usize {
        128 + filekey.len()
    }

    fn forget_files(&mut self, filekeys: &HashSet<String>) {
        self.active.retain(|filekey, _| !filekeys.contains(filekey));
        if !self.finished.is_empty() && filekeys.iter().any(|key| self.finished_index.contains_key(key)) {
            let old = std::mem::take(&mut self.finished);
            self.finished_index.clear();
            self.finished_bytes = 0;
            self.finished_records = 0;
            for (filekey, mode, records) in old {
                if !filekeys.contains(&filekey) {
                    let idx = self.finished.len();
                    self.finished_bytes = self
                        .finished_bytes
                        .saturating_add(Self::entry_overhead(&filekey) + records.approx_bytes());
                    self.finished_records = self.finished_records.saturating_add(records.mem_items());
                    self.finished_index.insert(filekey.clone(), idx);
                    self.finished.push((filekey, mode, records));
                }
            }
        }
        if let Some(spool) = self.spool.as_mut() {
            for filekey in filekeys {
                spool.forgotten_before.insert(filekey.clone(), spool.written);
            }
        }
    }

    fn finish_read(&mut self, dirs: &mut DirCache, home: &str, kind: &str, filekey: &str, mode: Mode) {
        let mut records = self.active.remove(filekey).unwrap_or_default();
        records.recs.shrink_to_fit();
        records.seen.shrink_to_fit();
        if self.spool.is_some() {
            if !self.spool_failed
                && !self
                    .spool
                    .as_mut()
                    .is_some_and(|spool| spool.write_entry(home, kind, filekey, mode, &records))
            {
                self.spool_failed = true;
            }
            return;
        }
        if self.spool_failed {
            return;
        }
        if let Some(&idx) = self.finished_index.get(filekey) {
            let (_, existing_mode, existing) = &mut self.finished[idx];
            self.finished_bytes = self.finished_bytes.saturating_sub(existing.approx_bytes());
            self.finished_records = self.finished_records.saturating_sub(existing.mem_items());
            existing.merge_from(records);
            existing.recs.shrink_to_fit();
            existing.seen.shrink_to_fit();
            if mode != Mode::Extend {
                *existing_mode = mode;
            }
            self.finished_bytes = self.finished_bytes.saturating_add(existing.approx_bytes());
            self.finished_records = self.finished_records.saturating_add(existing.mem_items());
        } else {
            let add_bytes = Self::entry_overhead(filekey) + records.approx_bytes();
            let add_records = records.mem_items();
            let idx = self.finished.len();
            self.finished_bytes = self.finished_bytes.saturating_add(add_bytes);
            self.finished_records = self.finished_records.saturating_add(add_records);
            self.finished_index.insert(filekey.to_string(), idx);
            self.finished.push((filekey.to_string(), mode, records));
        }
        if self.finished_bytes > FRESH_MEM_BUDGET || self.finished_records > SPILL_RECORD_BUDGET {
            self.flush_to_spool(dirs, home, kind);
        }
    }

    fn flush_to_spool(&mut self, dirs: &mut DirCache, home: &str, kind: &str) {
        let Some(dir) = dirs.ensure_kind_dir(kind) else {
            self.drop_over_budget();
            return;
        };
        dirs.note_temp(kind);
        let Ok(mut spool) = FreshSpool::open(&dir) else {
            self.drop_over_budget();
            return;
        };
        for (filekey, mode, records) in &self.finished {
            if !spool.write_entry(home, kind, filekey, *mode, records) {
                drop(spool);
                self.drop_over_budget();
                return;
            }
        }
        self.finished.clear();
        self.finished.shrink_to_fit();
        self.finished_index.clear();
        self.finished_index.shrink_to_fit();
        self.finished_bytes = 0;
        self.finished_records = 0;
        self.spool = Some(spool);
    }

    fn drop_over_budget(&mut self) {
        self.spool_failed = true;
        self.finished.clear();
        self.finished.shrink_to_fit();
        self.finished_index.clear();
        self.finished_index.shrink_to_fit();
        self.finished_bytes = 0;
        self.finished_records = 0;
    }

    fn seal_for_reading(&mut self) {
        if let Some(spool) = self.spool.as_mut()
            && !spool.finish_writing()
        {
            self.spool_failed = true;
        }
    }

    fn collect_ids(&self, home: &str, kind: &str) -> Option<IdSet> {
        let mut ids = self.retained_ids.clone();
        for records in self.active.values() {
            ids.extend(records.ids());
        }
        for (_, _, records) in &self.finished {
            ids.extend(records.ids());
        }
        if let Some(spool) = &self.spool
            && !spool.for_each(home, kind, |_, _, records| {
                ids.extend(records.ids());
            })
        {
            return None;
        }
        Some(IdSet::of(ids))
    }

    fn collect_delivered_hashes(&self, collector: &Collector, home: &str, kind: &str) -> Option<HashSet<u64>> {
        let mut delivered = self.retained_delivered.clone();
        for (filekey, _, _) in &self.finished {
            if Evidence::listed(collector, kind, filekey) {
                delivered.insert(key_hash(filekey));
            }
        }
        if let Some(spool) = &self.spool
            && !spool.for_each(home, kind, |filekey, _, _| {
                if Evidence::listed(collector, kind, &filekey) {
                    delivered.insert(key_hash(&filekey));
                }
            })
        {
            return None;
        }
        Some(delivered)
    }

    fn take_finished(
        &mut self,
        collector: &Collector,
        kind: &str,
        retain_unspilled_ids: bool,
    ) -> Vec<(String, Mode, Records)> {
        let finished = std::mem::take(&mut self.finished);
        self.finished_index.clear();
        self.finished_bytes = 0;
        self.finished_records = 0;
        for (filekey, _, records) in &finished {
            if retain_unspilled_ids {
                self.retained_ids.extend(records.ids());
            }
            if Evidence::listed(collector, kind, filekey) {
                self.retained_delivered.insert(key_hash(filekey));
            }
        }
        finished
    }
}

#[derive(Default)]
struct FreshBuffer {
    kinds: HashMap<String, KindFresh>,
}

impl FreshBuffer {
    fn note(&mut self, usage: &Record<'_>, min_date_ms: i64) {
        if usage.ids.is_empty() || usage.at < min_date_ms {
            return;
        }
        self.kinds
            .entry(usage.kind.to_string())
            .or_default()
            .active
            .entry(usage.filekey.to_string())
            .or_default()
            .note(usage);
    }

    fn saw(&mut self, kind: &str, filekey: &str, ids: &[&str]) {
        if ids.is_empty() {
            return;
        }
        self.kinds
            .entry(kind.to_string())
            .or_default()
            .active
            .entry(filekey.to_string())
            .or_default()
            .saw(ids);
    }

    fn sessions(&mut self, kind: &str, filekey: &str, sessions: HashSet<String>) {
        self.kinds
            .entry(kind.to_string())
            .or_default()
            .active
            .entry(filekey.to_string())
            .or_default()
            .sessions = Some(sessions);
    }

    fn forget_files(&mut self, filekeys: &HashSet<String>) {
        for fresh in self.kinds.values_mut() {
            fresh.forget_files(filekeys);
        }
    }

    fn finish_read(&mut self, dirs: &mut DirCache, home: &str, kind: &str, filekey: &str, mode: Mode) {
        self.kinds
            .entry(kind.to_string())
            .or_default()
            .finish_read(dirs, home, kind, filekey, mode);
    }

    fn take_kind(&mut self, kind: &str) -> KindFresh {
        self.kinds.remove(kind).unwrap_or_default()
    }
}

struct Staged {
    kind: String,
    filekey: String,
    entry: Option<(Vec<u8>, bool)>,
    existing: u8,
}

impl Staged {
    fn approx_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.kind.capacity()
            + self.filekey.capacity()
            + self.entry.as_ref().map_or(0, |(bytes, _)| bytes.capacity())
    }
}

struct StageHeader {
    kind: String,
    filekey: String,
    existing: u8,
    flags: u8,
    payload_len: usize,
}

fn write_stage_entry(
    writer: &mut BufWriter<fs::File>,
    kind: &str,
    filekey: &str,
    entry: Option<(&[u8], bool)>,
    existing: u8,
) -> std::io::Result<u64> {
    let kind_len =
        u16::try_from(kind.len()).map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "kind too long"))?;
    let key_len = u16::try_from(filekey.len())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "key too long"))?;
    let (flags, payload): (u8, &[u8]) = match entry {
        None => (0, &[]),
        Some((bytes, false)) => (1, bytes),
        Some((bytes, true)) => (2, bytes),
    };
    let payload_len = u32::try_from(payload.len())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "staged entry too large"))?;
    writer.write_all(&kind_len.to_le_bytes())?;
    writer.write_all(kind.as_bytes())?;
    writer.write_all(&key_len.to_le_bytes())?;
    writer.write_all(filekey.as_bytes())?;
    writer.write_all(&[existing, flags])?;
    writer.write_all(&payload_len.to_le_bytes())?;
    writer.write_all(payload)?;
    Ok(10 + u64::from(kind_len) + u64::from(key_len) + u64::from(payload_len))
}

fn read_stage_header(reader: &mut BufReader<fs::File>) -> std::io::Result<Option<StageHeader>> {
    let mut first = [0u8; 1];
    if !read_first_byte(reader, &mut first)? {
        return Ok(None);
    }
    let mut second = [0u8; 1];
    reader.read_exact(&mut second)?;
    let kind_len = u16::from_le_bytes([first[0], second[0]]) as usize;
    let mut kind_bytes = vec![0u8; kind_len];
    reader.read_exact(&mut kind_bytes)?;
    let kind = String::from_utf8(kind_bytes)
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid kind utf8"))?;
    let mut key_len_bytes = [0u8; 2];
    reader.read_exact(&mut key_len_bytes)?;
    let key_len = u16::from_le_bytes(key_len_bytes) as usize;
    let mut key_bytes = vec![0u8; key_len];
    reader.read_exact(&mut key_bytes)?;
    let filekey = String::from_utf8(key_bytes)
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid key utf8"))?;
    let mut meta = [0u8; 6];
    reader.read_exact(&mut meta)?;
    let existing = meta[0];
    let flags = meta[1];
    let payload_len = u32::from_le_bytes([meta[2], meta[3], meta[4], meta[5]]) as usize;
    if flags > 2 || payload_len as u64 > MAX_ENTRY_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid stage header",
        ));
    }
    Ok(Some(StageHeader {
        kind,
        filekey,
        existing,
        flags,
        payload_len,
    }))
}

#[derive(Default)]
struct StageQueue {
    entries: Vec<Staged>,
    mem_bytes: usize,
    spool_path: Option<PathBuf>,
    spool: Option<BufWriter<fs::File>>,
    spool_written: u64,
    spool_failed: bool,
}

impl Drop for StageQueue {
    fn drop(&mut self) {
        self.spool = None;
        if let Some(path) = self.spool_path.take() {
            let _ = fs::remove_file(path);
        }
    }
}

impl StageQueue {
    fn push(
        &mut self,
        dirs: &mut DirCache,
        kind: &str,
        filekey: &str,
        entry: Option<(Vec<u8>, bool)>,
        existing: u8,
    ) -> bool {
        if let Some(writer) = self.spool.as_mut() {
            let entry_ref = entry.as_ref().map(|(bytes, kept)| (bytes.as_slice(), *kept));
            return match write_stage_entry(writer, kind, filekey, entry_ref, existing) {
                Ok(written) => {
                    self.spool_written = self.spool_written.saturating_add(written);
                    true
                }
                Err(_) => {
                    self.abort_spool_tail();
                    false
                }
            };
        }
        if self.spool_failed {
            return false;
        }
        let staged = Staged {
            kind: kind.to_string(),
            filekey: filekey.to_string(),
            entry,
            existing,
        };
        let add = staged.approx_bytes();
        if self.mem_bytes.saturating_add(add) <= STAGE_MEM_BUDGET {
            self.mem_bytes = self.mem_bytes.saturating_add(add);
            self.entries.push(staged);
            return true;
        }
        let opened = private_dir(&dirs.root).and_then(|()| open_temp(&dirs.root, STAGE_SPOOL_NAME).ok());
        let Some((path, file)) = opened else {
            self.spool_failed = true;
            return false;
        };
        let mut writer = BufWriter::new(file);
        let mut written = 0u64;
        for held in &self.entries {
            let entry_ref = held.entry.as_ref().map(|(bytes, kept)| (bytes.as_slice(), *kept));
            match write_stage_entry(&mut writer, &held.kind, &held.filekey, entry_ref, held.existing) {
                Ok(n) => written = written.saturating_add(n),
                Err(_) => {
                    drop(writer);
                    let _ = fs::remove_file(&path);
                    self.spool_failed = true;
                    return false;
                }
            }
        }
        let entry_ref = staged.entry.as_ref().map(|(bytes, kept)| (bytes.as_slice(), *kept));
        match write_stage_entry(&mut writer, &staged.kind, &staged.filekey, entry_ref, staged.existing) {
            Ok(n) => written = written.saturating_add(n),
            Err(_) => {
                drop(writer);
                let _ = fs::remove_file(&path);
                self.spool_failed = true;
                return false;
            }
        }
        self.entries.clear();
        self.entries.shrink_to_fit();
        self.mem_bytes = 0;
        self.spool_path = Some(path);
        self.spool = Some(writer);
        self.spool_written = written;
        true
    }

    fn abort_spool_tail(&mut self) {
        self.spool_failed = true;
        if let Some(mut writer) = self.spool.take() {
            let _ = writer.flush();
            if let Ok(file) = writer.into_inner() {
                let _ = file.set_len(self.spool_written);
            }
        }
    }

    fn flush_spool(&mut self) {
        if let Some(writer) = self.spool.as_mut()
            && writer.flush().is_err()
        {
            self.abort_spool_tail();
        }
    }

    fn for_each_header(&mut self, kind: &str, mut visit: impl FnMut(&str, bool)) {
        self.flush_spool();
        if let Some(path) = &self.spool_path
            && let Ok(file) = crate::fsx::open_regular(path)
        {
            let mut reader = BufReader::new(file);
            while let Ok(Some(header)) = read_stage_header(&mut reader) {
                if header.payload_len > 0 && reader.seek_relative(header.payload_len as i64).is_err() {
                    break;
                }
                if header.kind == kind {
                    visit(&header.filekey, header.flags != 0);
                }
            }
        }
        for staged in &self.entries {
            if staged.kind == kind {
                visit(&staged.filekey, staged.entry.is_some());
            }
        }
    }

    fn filekeys_for(&mut self, kind: &str) -> HashSet<CompactHash> {
        let mut keys = HashSet::new();
        self.for_each_header(kind, |filekey, _| {
            keys.insert(CompactHash::from_text(filekey));
        });
        keys
    }

    fn drain_commit(&mut self, mut visit: impl FnMut(&str, &str, Option<(&[u8], bool)>, u8)) {
        self.flush_spool();
        self.spool = None;
        if let Some(path) = self.spool_path.take() {
            if let Ok(file) = crate::fsx::open_regular(&path) {
                let mut reader = BufReader::new(file);
                let mut payload = Vec::new();
                while let Ok(Some(header)) = read_stage_header(&mut reader) {
                    let entry = if header.flags == 0 {
                        if header.payload_len > 0 && reader.seek_relative(header.payload_len as i64).is_err() {
                            break;
                        }
                        None
                    } else {
                        payload.resize(header.payload_len, 0);
                        if reader.read_exact(&mut payload).is_err() {
                            break;
                        }
                        Some((payload.as_slice(), header.flags == 2))
                    };
                    visit(&header.kind, &header.filekey, entry, header.existing);
                }
            }
            let _ = fs::remove_file(path);
        }
        self.mem_bytes = 0;
        for staged in std::mem::take(&mut self.entries) {
            let entry = staged.entry.as_ref().map(|(bytes, kept)| (bytes.as_slice(), *kept));
            visit(&staged.kind, &staged.filekey, entry, staged.existing);
        }
    }
}

pub enum Closed {
    Busy,
    Unavailable,
}

pub struct Evidence {
    dirs: DirCache,
    home: String,
    _lock: HeldLock,
    fresh: FreshBuffer,
    staged: StageQueue,
    rereading: HashMap<(String, String), Option<bool>>,
    reread_next: BTreeSet<(String, String)>,
    unheld: HashMap<String, HashSet<String>>,
    kind_fresh: HashMap<String, (KindFresh, Option<IdSet>)>,
    backfill: HashMap<String, BackfillPlan>,
    uncovered: HashSet<(String, String)>,
}

fn prefix_bucket(text: &str, index: usize) -> usize {
    text.as_bytes().get(index).map_or(0, |&b| usize::from(b) + 1)
}

enum BackfillBound {
    All,
    Through(i64, CompactHash),
    Before(i64, usize, usize),
}

struct BackfillPlan {
    stored: HashSet<u64>,
    min_date_ms: i64,
    bound: BackfillBound,
}

impl BackfillPlan {
    fn already_recorded(key: &str, print: &PriorPrint, stored: &HashSet<u64>) -> bool {
        print.recorded() && stored.contains(&key_hash(key))
    }

    fn prefix_cutoff(
        prints: &PriorKindMap,
        stored: &HashSet<u64>,
        newest: i64,
        depth: usize,
        prev_b0: Option<usize>,
        spent: &mut u64,
        budget: u64,
    ) -> usize {
        let mut sizes = [0u64; 257];
        for (hash, print) in prints.iter() {
            if is_tombstone(print) || print.newest_usage_ms() != Some(newest) {
                continue;
            }
            let bucket = hash.with_str(|key| {
                if Self::already_recorded(key, print, stored) {
                    return None;
                }
                if prev_b0.is_some_and(|want| prefix_bucket(key, 0) != want) {
                    return None;
                }
                Some(prefix_bucket(key, depth))
            });
            if let Some(b) = bucket {
                sizes[b] = sizes[b].saturating_add(print.size().unwrap_or(0));
            }
        }
        for (bucket, &bucket_size) in sizes.iter().enumerate() {
            if spent.saturating_add(bucket_size) <= budget {
                *spent = spent.saturating_add(bucket_size);
            } else {
                return bucket;
            }
        }
        256
    }

    fn build(prints: &PriorKindMap, stored: HashSet<u64>, min_date_ms: i64, budget: u64) -> Option<Self> {
        let mut by_newest: BTreeMap<i64, u64> = BTreeMap::new();
        let mut count = 0usize;
        let mut total = 0u64;
        for (hash, print) in prints.iter() {
            if is_tombstone(print) {
                continue;
            }
            let Some(newest) = print.newest_usage_ms().filter(|newest| *newest >= min_date_ms) else {
                continue;
            };
            if hash.with_str(|key| Self::already_recorded(key, print, &stored)) {
                continue;
            }
            let size = print.size().unwrap_or(0);
            count += 1;
            total = total.saturating_add(size);
            let slot = by_newest.entry(newest).or_default();
            *slot = slot.saturating_add(size);
        }
        if count == 0 {
            return None;
        }
        if total <= budget {
            return Some(BackfillPlan {
                stored,
                min_date_ms,
                bound: BackfillBound::All,
            });
        }
        let mut spent = 0u64;
        let mut boundary_newest = None;
        for (&newest, &bucket_size) in by_newest.iter().rev() {
            if spent.saturating_add(bucket_size) <= budget {
                spent = spent.saturating_add(bucket_size);
            } else {
                boundary_newest = Some(newest);
                break;
            }
        }
        let Some(boundary_newest) = boundary_newest else {
            return Some(BackfillPlan {
                stored,
                min_date_ms,
                bound: BackfillBound::All,
            });
        };
        let boundary_b0 = Self::prefix_cutoff(prints, &stored, boundary_newest, 0, None, &mut spent, budget);
        let boundary_b1 = Self::prefix_cutoff(
            prints,
            &stored,
            boundary_newest,
            1,
            Some(boundary_b0),
            &mut spent,
            budget,
        );
        let mut items: Vec<(u64, CompactHash)> = prints
            .iter()
            .filter(|(_, print)| !is_tombstone(print) && print.newest_usage_ms() == Some(boundary_newest))
            .filter_map(|(hash, print)| {
                let keep = hash.with_str(|key| {
                    !Self::already_recorded(key, print, &stored)
                        && prefix_bucket(key, 0) == boundary_b0
                        && prefix_bucket(key, 1) == boundary_b1
                });
                keep.then(|| (print.size().unwrap_or(0), hash))
            })
            .collect();
        items.sort_by(|a, b| a.1.cmp(&b.1));
        let mut last = None;
        for (size, hash) in items {
            if spent > 0 && spent.saturating_add(size) > budget {
                break;
            }
            spent = spent.saturating_add(size);
            last = Some(hash);
        }
        let bound = match last {
            Some(hash) => BackfillBound::Through(boundary_newest, hash),
            None => BackfillBound::Before(boundary_newest, boundary_b0, boundary_b1),
        };
        Some(BackfillPlan {
            stored,
            min_date_ms,
            bound,
        })
    }

    fn contains(&self, key: &str, print: &PriorPrint) -> bool {
        if is_tombstone(print) {
            return false;
        }
        let Some(newest) = print.newest_usage_ms().filter(|newest| *newest >= self.min_date_ms) else {
            return false;
        };
        if Self::already_recorded(key, print, &self.stored) {
            return false;
        }
        match &self.bound {
            BackfillBound::All => true,
            BackfillBound::Through(cutoff_newest, cutoff_hash) => {
                newest > *cutoff_newest || (newest == *cutoff_newest && cutoff_hash.with_str(|cutoff| key <= cutoff))
            }
            BackfillBound::Before(cutoff_newest, cutoff_b0, cutoff_b1) => {
                newest > *cutoff_newest
                    || (newest == *cutoff_newest
                        && (prefix_bucket(key, 0), prefix_bucket(key, 1)) < (*cutoff_b0, *cutoff_b1))
            }
        }
    }
}

fn valid_filekey(filekey: &str) -> bool {
    filekey.len() == 64 && filekey.bytes().all(|b| b.is_ascii_hexdigit())
}

fn valid_kind(kind: &str) -> bool {
    crate::protocol::KINDS.contains(&kind)
}

fn parse_entry_name(name: &str) -> Option<(&str, bool)> {
    let (key, kept) = match (name.strip_suffix(ENTRY_SUFFIX), name.strip_suffix(KEPT_SUFFIX)) {
        (Some(key), _) => (key, false),
        (_, Some(key)) => (key, true),
        _ => return None,
    };
    valid_filekey(key).then_some((key, kept))
}

impl Evidence {
    pub fn open(
        index: &Path,
        home: &Path,
        kinds: &[String],
        prior: &mut PriorState,
        min_date_ms: i64,
    ) -> Result<Evidence, Closed> {
        if !kinds.iter().any(|kind| KINDS.contains(&kind.as_str())) {
            return Err(Closed::Unavailable);
        }
        let dir = index.with_file_name(FOLDER);
        let lock = match locked_dir(&dir) {
            DirLock::Held(lock) => lock,
            DirLock::Busy => return Err(Closed::Busy),
            DirLock::Unavailable => return Err(Closed::Unavailable),
        };
        let home = crate::util::path_text(home);
        let mut opened_stored: HashMap<String, HashSet<u64>> = HashMap::new();
        for kind in KINDS {
            let want_stored = SESSION_KINDS.contains(&kind)
                && kinds.iter().any(|wanted| wanted == kind)
                && prior.kinds.contains_key(kind);
            let stored = clean_and_collect_stored(&dir.join(kind_folder(kind)), want_stored);
            if want_stored {
                opened_stored.insert(kind.to_string(), stored);
            }
        }
        let mut rereading = HashMap::new();
        let mut reread_next = BTreeSet::new();
        for (kind, filekey) in Self::take_rereads(&dir, &home) {
            if kinds.iter().any(|wanted| wanted == &kind) {
                let prior_state = prior.kinds.get_mut(&kind).and_then(|prints| {
                    let state = prints
                        .get_str(&filekey)
                        .filter(|print| {
                            !is_tombstone(print) && print.newest_usage_ms().is_some_and(|newest| newest >= min_date_ms)
                        })
                        .map(|print| print.recorded());
                    prints.forget(&filekey);
                    state
                });
                rereading.insert((kind, filekey), prior_state);
            } else {
                reread_next.insert((kind, filekey));
            }
        }
        let mut evidence = Evidence {
            dirs: DirCache::new(dir),
            home,
            _lock: lock,
            fresh: FreshBuffer::default(),
            staged: StageQueue::default(),
            rereading,
            reread_next,
            unheld: HashMap::new(),
            kind_fresh: HashMap::new(),
            backfill: HashMap::new(),
            uncovered: HashSet::new(),
        };
        evidence.backfill = evidence.plan_backfill(kinds, prior, min_date_ms, &mut opened_stored);
        Ok(evidence)
    }

    pub fn waits_for_index(kind: &str) -> bool {
        KINDS.contains(&kind)
    }

    fn plan_backfill(
        &self,
        kinds: &[String],
        prior: &PriorState,
        min_date_ms: i64,
        opened_stored: &mut HashMap<String, HashSet<u64>>,
    ) -> HashMap<String, BackfillPlan> {
        let mut out = HashMap::new();
        for kind in kinds.iter().filter(|kind| SESSION_KINDS.contains(&kind.as_str())) {
            let Some(prints) = prior.kinds.get(kind) else {
                continue;
            };
            let stored = opened_stored.remove(kind).unwrap_or_else(|| self.stored_set(kind));
            if let Some(plan) = BackfillPlan::build(prints, stored, min_date_ms, BACKFILL_BYTES) {
                out.insert(kind.clone(), plan);
            }
        }
        out
    }

    pub(crate) fn backfills(&self, kind: &str, filekey: &str, print: &PriorPrint) -> bool {
        self.backfill
            .get(kind)
            .is_some_and(|plan| plan.contains(filekey, print))
    }

    pub(crate) fn backfills_hash(&self, kind: &str, hash: &CompactHash, print: &PriorPrint) -> bool {
        self.backfill
            .get(kind)
            .is_some_and(|plan| hash.with_str(|key| plan.contains(key, print)))
    }

    pub(crate) fn drop_kind(&mut self, kind: &str) {
        self.backfill.remove(kind);
    }

    pub(crate) fn backfilling(&self) -> bool {
        !self.backfill.is_empty()
    }

    fn take_rereads(dir: &Path, home: &str) -> HashSet<(String, String)> {
        let path = dir.join(REREAD_NAME);
        let decoded = read_capped(&path, MAX_REREAD_BYTES).and_then(|bytes| {
            let end = unsealed(&bytes, REREAD_MAGIC)?;
            let mut input = Reader {
                data: &bytes[..end],
                at: REREAD_MAGIC.len(),
            };
            if input.str()? != home {
                return None;
            }
            let mut out = HashSet::new();
            for _ in 0..input.count(8)? {
                let kind = input.str()?.to_string();
                let filekey = input.str()?.to_string();
                if valid_kind(&kind) && valid_filekey(&filekey) {
                    out.insert((kind, filekey));
                }
            }
            (input.at == end).then_some(out)
        });
        let _ = fs::remove_file(&path);
        decoded.unwrap_or_default()
    }

    fn load(&self, kind: &str, filekey: &str) -> Option<Records> {
        let revision = crate::read::reader_revision(kind);
        [false, true].into_iter().find_map(|kept| {
            let bytes = read_capped(&self.dirs.entry_path(kind, filekey, kept)?, MAX_ENTRY_BYTES)?;
            Records::decode(&bytes, &self.home, kind, filekey, revision)
        })
    }

    pub(crate) fn note(&mut self, usage: &Record<'_>, min_date_ms: i64) {
        self.fresh.note(usage, min_date_ms);
    }

    pub(crate) fn saw(&mut self, kind: &str, filekey: &str, ids: &[&str]) {
        self.fresh.saw(kind, filekey, ids);
    }

    pub(crate) fn sessions(&mut self, kind: &str, filekey: &str, sessions: HashSet<String>) {
        self.fresh.sessions(kind, filekey, sessions);
    }

    pub(crate) fn forget_files(&mut self, filekeys: &HashSet<String>) {
        self.fresh.forget_files(filekeys);
    }

    pub(crate) fn read_whole(&mut self, kind: &str, filekey: &str) {
        self.fresh
            .finish_read(&mut self.dirs, &self.home, kind, filekey, Mode::Whole);
    }

    pub(crate) fn read_exact(&mut self, kind: &str, filekey: &str) {
        self.fresh
            .finish_read(&mut self.dirs, &self.home, kind, filekey, Mode::Exact);
    }

    pub(crate) fn read_extend(&mut self, kind: &str, filekey: &str) {
        self.fresh
            .finish_read(&mut self.dirs, &self.home, kind, filekey, Mode::Extend);
    }

    pub(crate) fn keeps_removed(&self, kind: &str, filekey: &str) -> bool {
        self.dirs.existing_mask(kind, filekey) & EXISTING_KEPT != 0
    }

    pub(crate) fn holds(&self, collector: &Collector, kind: &str, filekey: &str) -> bool {
        self.held(collector, kind, filekey) && self.load(kind, filekey).is_some()
    }

    fn held(&self, collector: &Collector, kind: &str, filekey: &str) -> bool {
        collector.prior_print(kind, filekey).is_some()
            || !self.rereading.is_empty() && self.rereading.contains_key(&(kind.to_string(), filekey.to_string()))
    }

    fn each_stored(&self, kind: &str, mut visit: impl FnMut(&str, bool)) {
        let Ok(names) = fs::read_dir(self.dirs.kind_dir(kind)) else {
            return;
        };
        for entry in names.flatten() {
            let name = entry.file_name();
            if let Some((key, kept)) = parse_entry_name(&name.to_string_lossy()) {
                visit(key, kept);
            }
        }
    }

    fn stored_set(&self, kind: &str) -> HashSet<u64> {
        let mut stored = HashSet::new();
        self.each_stored(kind, |key, _| {
            stored.insert(key_hash(key));
        });
        stored
    }

    fn scan_other_ids(&self, kind: &str, include: impl Fn(&str) -> bool) -> (HashSet<u64>, Vec<String>) {
        let mut ids = HashSet::new();
        let mut damaged = Vec::new();
        self.each_stored(kind, |key, _| {
            if include(key) {
                match self.load(kind, key) {
                    Some(records) => ids.extend(records.ids()),
                    None => damaged.push(key.to_string()),
                }
            }
        });
        (ids, damaged)
    }

    fn listed(collector: &Collector, kind: &str, filekey: &str) -> bool {
        collector
            .fresh
            .get(kind)
            .is_some_and(|prints| prints.contains_key(filekey))
    }

    pub fn decide(collector: &mut Collector, kind: &str, cut: bool) {
        let Some(mut evidence) = collector.evidence.take() else {
            return;
        };
        let mut kind_fresh = evidence.fresh.take_kind(kind);
        kind_fresh.seal_for_reading();
        if KINDS.contains(&kind) {
            let unheld = if cut {
                HashSet::new()
            } else {
                evidence.unheld_files(collector, kind)
            };
            evidence.unheld.insert(kind.to_string(), unheld);
            if kind_fresh.spool_failed {
                collector.usage_partial.insert(kind.to_string());
            }
            let retain_unspilled_ids = Self::buries(collector, kind);
            let read_ids = evidence.settle(collector, kind, &mut kind_fresh, cut, retain_unspilled_ids);
            if cut || collector.usage_partial.contains(kind) {
                let mut deferred = false;
                for (k, filekey) in evidence.rereading.keys() {
                    if k == kind && !Self::listed(collector, kind, filekey) {
                        evidence.reread_next.insert((kind.to_string(), filekey.clone()));
                        deferred = true;
                    }
                }
                if deferred {
                    collector.usage_partial.insert(kind.to_string());
                }
            }
            if retain_unspilled_ids {
                evidence.kind_fresh.insert(kind.to_string(), (kind_fresh, read_ids));
            }
        }
        collector.evidence = Some(evidence);
    }

    fn is_grave(collector: &Collector, kind: &str, filekey: &str) -> bool {
        collector.prior_print(kind, filekey).is_some_and(is_tombstone)
    }

    fn settle(
        &mut self,
        collector: &mut Collector,
        kind: &str,
        kind_fresh: &mut KindFresh,
        cut: bool,
        retain_unspilled_ids: bool,
    ) -> Option<IdSet> {
        if kind_fresh.is_empty() {
            return None;
        }
        let mut has_stored = false;
        let mut kept_candidates: Vec<String> = Vec::new();
        self.each_stored(kind, |filekey, kept| {
            has_stored = true;
            if kept && self.held(collector, kind, filekey) && !Self::is_grave(collector, kind, filekey) {
                kept_candidates.push(filekey.to_string());
            }
        });
        let mut delivered_hashes: Option<HashSet<u64>> = None;
        let mut read_ids: Option<IdSet> = None;
        if !kept_candidates.is_empty() {
            let Some(delivered) = kind_fresh.collect_delivered_hashes(collector, &self.home, kind) else {
                collector.withhold_kind(kind);
                return None;
            };
            let kept_undelivered: Vec<String> = kept_candidates
                .into_iter()
                .filter(|filekey| !delivered.contains(&key_hash(filekey)))
                .collect();
            delivered_hashes = Some(delivered);
            if !kept_undelivered.is_empty() {
                let Some(ids) = kind_fresh.collect_ids(&self.home, kind) else {
                    collector.withhold_kind(kind);
                    return None;
                };
                let mut holders: Vec<String> = Vec::new();
                for filekey in &kept_undelivered {
                    match self.load(kind, filekey) {
                        Some(records) => {
                            if records
                                .recs
                                .iter()
                                .any(|rec| rec.kept && rec.ids.iter().any(|id| ids.contains(id)))
                            {
                                holders.push(filekey.clone());
                            }
                        }
                        None => {
                            self.reread_next.insert((kind.to_string(), filekey.clone()));
                        }
                    }
                }
                if !holders.is_empty() {
                    for holder in holders {
                        self.reread_next.insert((kind.to_string(), holder));
                    }
                    collector.withhold_kind(kind);
                    return Some(ids);
                }
                read_ids = Some(ids);
            }
        }
        let mut elsewhere: Option<Elsewhere> = None;
        let mut corrupt = false;
        let min_date_ms = collector.min_date_ms;
        let now_ms = collector.now_ms;
        let home = self.home.clone();
        let finished = kind_fresh.take_finished(collector, kind, retain_unspilled_ids);
        let kind_fresh_ref: &KindFresh = kind_fresh;
        let mut settle_one = |filekey: String, mode: Mode, mut fresh: Records| {
            if !Self::listed(collector, kind, &filekey) {
                return;
            }
            let existing = if has_stored {
                self.dirs.existing_mask(kind, &filekey)
            } else {
                0
            };
            let read_without_usage = existing == 0
                && collector
                    .prior_print(kind, &filekey)
                    .is_some_and(|print| print.has_newest_usage_key() && print.newest_usage_ms().is_none());
            let old = if read_without_usage {
                Some(Records::default())
            } else {
                (existing != 0 && self.held(collector, kind, &filekey))
                    .then(|| self.load(kind, &filekey))
                    .flatten()
            };
            let partial_read = cut
                && crate::collector::resumable(kind)
                && collector
                    .fresh
                    .get(kind)
                    .and_then(|prints| prints.get(&filekey))
                    .is_some_and(|print| print.progress.as_ref().is_some_and(|p| p.through.is_some()));
            let extends = mode == Mode::Extend;
            if extends && old.is_none() {
                self.uncovered.insert((kind.to_string(), filekey.clone()));
                let _ = self.staged.push(&mut self.dirs, kind, &filekey, None, existing);
                return;
            }
            if let Some(old) = old.filter(|_| mode != Mode::Exact || partial_read) {
                let present: HashSet<u64> = fresh.ids().collect();
                let whole_files = SESSION_KINDS.contains(&kind);
                let pruned = PRUNED_KINDS.contains(&kind);
                let decided = if extends { old.decided() } else { 0 };
                let found_turns = if pruned {
                    match_turns(kind, &mut fresh, &old, decided..old.recs.len())
                } else {
                    HashMap::new()
                };
                let each_time = COUNTED_EACH_TIME.contains(&kind);
                let rereads = self.rereading.contains_key(&(kind.to_string(), filekey.clone()));
                let mut undecided: Vec<Rec> = Vec::new();
                let mut held_for_reread = false;
                for (at, rec) in old.recs.iter().enumerate() {
                    let moved = |held: &dyn Fn(&u64) -> bool| {
                        rec.ids
                            .iter()
                            .any(|id| held(id) && !(each_time && present.contains(id)))
                    };
                    let turn = found_turns.get(&at);
                    let shown = if pruned && (at >= decided || each_time) {
                        turn == Some(&Turn::Shown)
                    } else {
                        rec.ids.iter().any(|id| present.contains(id))
                    };
                    if rec.at < min_date_ms || shown {
                        continue;
                    }
                    if at < decided || turn == Some(&Turn::InsideTotal) {
                        let carried = fresh.adopt(&old.names, rec, rec.kept && turn.is_none());
                        fresh.recs.push(carried);
                        continue;
                    }
                    if partial_read {
                        undecided.push(fresh.adopt(&old.names, rec, rec.kept));
                        continue;
                    }
                    let session = old.names.text(rec.session);
                    let in_place = whole_files && !rec.kept && fresh.has_session(session);
                    if in_place && !pruned {
                        continue;
                    }
                    if read_ids.is_none() {
                        match kind_fresh_ref.collect_ids(&home, kind) {
                            Some(ids) => read_ids = Some(ids),
                            None => {
                                corrupt = true;
                                return;
                            }
                        }
                    }
                    if read_ids.as_ref().is_some_and(|ids| moved(&|id| ids.contains(id))) {
                        continue;
                    }
                    if !rec.kept || rereads {
                        if delivered_hashes.is_none() {
                            match kind_fresh_ref.collect_delivered_hashes(collector, &home, kind) {
                                Some(delivered) => delivered_hashes = Some(delivered),
                                None => {
                                    corrupt = true;
                                    return;
                                }
                            }
                        }
                        let delivered = delivered_hashes.as_ref();
                        let others = elsewhere.get_or_insert_with(|| {
                            let is_delivered = |k: &str| delivered.is_some_and(|set| set.contains(&key_hash(k)));
                            let (ids, damaged) =
                                self.scan_other_ids(kind, |k| !is_delivered(k) && self.held(collector, kind, k));
                            if pruned {
                                for key in &damaged {
                                    self.dirs.remove_entries(kind, key, None, EXISTING_BOTH);
                                }
                            }
                            let unsure = pruned
                                && (!damaged.is_empty()
                                    || self.leaves_uncovered(collector, kind, &mut None, |hash| {
                                        hash.with_str(is_delivered)
                                    }));
                            Elsewhere { ids, unsure }
                        });
                        if moved(&|id| others.ids.contains(id)) {
                            continue;
                        }
                        if in_place && others.unsure {
                            let carried = fresh.adopt(&old.names, rec, false);
                            fresh.recs.push(carried);
                            held_for_reread = true;
                            continue;
                        }
                    }
                    let Some(hour) = crate::util::hour_label(rec.at, now_ms) else {
                        continue;
                    };
                    let usage = rec.as_record(kind, &filekey, &old.names, &hour);
                    if collector.usage_rows(&usage) {
                        let kept = fresh.adopt(&old.names, rec, true);
                        fresh.recs.push(kept);
                        if cut {
                            held_for_reread = true;
                        }
                    } else if cut {
                        let carried = fresh.adopt(&old.names, rec, rec.kept);
                        fresh.recs.push(carried);
                        held_for_reread = true;
                    }
                }
                fresh.undecided = undecided.len();
                fresh.recs.append(&mut undecided);
                if held_for_reread {
                    self.reread_next.insert((kind.to_string(), filekey.clone()));
                    collector.usage_partial.insert(kind.to_string());
                }
            }
            let bytes = (!fresh.recs.is_empty())
                .then(|| fresh.encode(&home, kind, &filekey, crate::read::reader_revision(kind)));
            let kept = fresh.recs.iter().any(|rec| rec.kept);
            drop(fresh);
            let _ = self.staged.push(
                &mut self.dirs,
                kind,
                &filekey,
                bytes.map(|bytes| (bytes, kept)),
                existing,
            );
        };
        for (filekey, mode, fresh) in finished {
            settle_one(filekey, mode, fresh);
        }
        let ok = kind_fresh_ref
            .spool
            .as_ref()
            .is_none_or(|spool| spool.for_each(&home, kind, settle_one));
        if !ok || corrupt {
            collector.withhold_kind(kind);
        }
        read_ids
    }

    fn commit(
        mut self,
        delivered: impl Fn(&str, &str) -> bool,
        unheld: &HashMap<String, HashSet<String>>,
    ) -> CommitReport {
        let mut report = CommitReport::default();
        let mut staged = std::mem::take(&mut self.staged);
        staged.drain_commit(|kind, filekey, entry, existing| {
            if !delivered(kind, filekey) {
                if !self.rereading.is_empty() && self.rereading.contains_key(&(kind.to_string(), filekey.to_string())) {
                    self.reread_next.insert((kind.to_string(), filekey.to_string()));
                }
                return;
            }
            let current = match entry {
                Some((bytes, kept)) => {
                    let written = DirCache::entry_name(kind, filekey, kept).is_some_and(|name| {
                        self.dirs.ensure_kind_dir(kind).is_some_and(|folder| {
                            if write_replacing(&folder, &name, bytes).is_ok() {
                                true
                            } else {
                                self.dirs.note_temp(kind);
                                false
                            }
                        })
                    });
                    if !written {
                        report.failed.push((kind.to_string(), filekey.to_string()));
                        return;
                    }
                    Some(kept)
                }
                None => None,
            };
            self.dirs.remove_entries(kind, filekey, current, existing);
        });
        drop(staged);
        self.dirs.cleanup_temps();
        self.dirs.remove_stale_folders();
        for (kind, keys) in unheld {
            for filekey in keys {
                if !delivered(kind, filekey) {
                    self.dirs.remove_entries(kind, filekey, None, EXISTING_BOTH);
                }
            }
        }
        if !self.reread_next.is_empty() {
            let mut out = Writer(REREAD_MAGIC.to_vec());
            out.str(&self.home);
            out.u32(self.reread_next.len() as u32);
            for (kind, filekey) in &self.reread_next {
                out.str(kind);
                out.str(filekey);
            }
            let _ = write_replacing(&self.dirs.root, REREAD_NAME, &out.sealed());
        }
        report
    }

    fn unheld_files(&self, collector: &Collector, kind: &str) -> HashSet<String> {
        let mut unheld = HashSet::new();
        if collector.ledger_missing_buckets(kind) {
            return unheld;
        }
        self.each_stored(kind, |filekey, _| {
            if !self.held(collector, kind, filekey) && !Self::listed(collector, kind, filekey) {
                unheld.insert(filekey.to_string());
            }
        });
        unheld
    }

    fn buries(collector: &Collector, kind: &str) -> bool {
        TOMBSTONE_KINDS.contains(&kind) && (kind != "cursor" || collector.cursor_tombstones)
    }

    pub fn tombstones(collector: &mut Collector, kind: &str, complete: bool) -> bool {
        if !Self::buries(collector, kind) {
            return true;
        }
        let Some(mut evidence) = collector.evidence.take() else {
            return true;
        };
        let whole = evidence.bury(collector, kind, complete);
        collector.evidence = Some(evidence);
        whole
    }

    fn leaves_uncovered(
        &self,
        collector: &Collector,
        kind: &str,
        stored: &mut Option<HashSet<u64>>,
        covered: impl Fn(&CompactHash) -> bool,
    ) -> bool {
        collector
            .prior_kind(kind)
            .into_iter()
            .flat_map(|prior| prior.iter())
            .any(|(hash, print)| {
                if !print
                    .newest_usage_ms()
                    .is_some_and(|newest| newest >= collector.min_date_ms)
                    || is_tombstone(print)
                {
                    return false;
                }
                let settled = collector
                    .settled
                    .get(kind)
                    .is_some_and(|entries| entries.contains_key(&hash));
                let covered = covered(&hash);
                hash.with_str(|key| {
                    if !settled && !Self::listed(collector, kind, key) {
                        return false;
                    }
                    let known = covered
                        || stored
                            .get_or_insert_with(|| self.stored_set(kind))
                            .contains(&key_hash(key));
                    !known || self.uncovered.contains(&(kind.to_string(), key.to_owned()))
                })
            })
    }

    fn bury(&mut self, collector: &mut Collector, kind: &str, complete: bool) -> bool {
        let kind_fresh = self.kind_fresh.remove(kind);
        let mut stored: Option<HashSet<u64>> = None;
        let min_date_ms = collector.min_date_ms;
        let in_settled = |collector: &Collector, hash: &CompactHash| {
            collector
                .settled
                .get(kind)
                .is_some_and(|entries| entries.contains_key(hash))
        };
        let in_window = |print: &PriorPrint| print.newest_usage_ms().is_some_and(|newest| newest >= min_date_ms);
        let grok_replaced =
            |collector: &Collector, key: &str| kind == crate::read::grok::KIND && collector.is_replaced(kind, key);
        let mut graves: Vec<Grave> = Vec::new();
        let mut gone: Vec<String> = Vec::new();
        let mut withheld: HashSet<String> = HashSet::new();
        let can_bury = |key: &str, recorded: bool, stored: &mut Option<HashSet<u64>>| {
            (complete || grok_replaced(collector, key))
                && (recorded
                    || stored
                        .get_or_insert_with(|| self.stored_set(kind))
                        .contains(&key_hash(key)))
        };
        for (hash, print) in collector.prior_kind(kind).into_iter().flat_map(|prior| prior.iter()) {
            if in_settled(collector, &hash) {
                continue;
            }
            hash.with_str(|key| {
                if Self::listed(collector, kind, key) {
                    return;
                }
                if is_tombstone(print) {
                    let resume = print.read_through().and_then(|from| {
                        serde_json::from_value::<crate::protocol::AggregateCursor>(print.read_state_json())
                            .ok()
                            .filter(|cursor| cursor.aggregate_page)
                            .map(|cursor| (from, cursor.after))
                    });
                    if in_window(print) {
                        withheld.insert(key.to_owned());
                    }
                    graves.push(Grave {
                        key: key.to_owned(),
                        head: print.head_string(),
                        resume,
                    });
                } else if in_window(print) && can_bury(key, print.recorded(), &mut stored) {
                    if print.recorded() {
                        withheld.insert(key.to_owned());
                    }
                    gone.push(key.to_owned());
                }
            });
        }
        for ((k, key), prior_state) in &self.rereading {
            if k == kind
                && let Some(recorded) = *prior_state
                && !Self::listed(collector, kind, key)
                && !in_settled(collector, &CompactHash::from_text(key))
                && can_bury(key, recorded, &mut stored)
            {
                if recorded {
                    withheld.insert(key.to_owned());
                }
                gone.push(key.to_owned());
            }
        }
        let staged = if gone.is_empty() {
            HashSet::new()
        } else {
            self.staged.filekeys_for(kind)
        };
        let uncovered =
            !gone.is_empty() && self.leaves_uncovered(collector, kind, &mut stored, |hash| staged.contains(hash));
        let mut whole = true;
        let read_ids = if !graves.is_empty() || (!uncovered && !gone.is_empty()) {
            match kind_fresh {
                Some((_, Some(ids))) => ids,
                Some((fresh, None)) => match fresh.collect_ids(&self.home, kind) {
                    Some(ids) => ids,
                    None => {
                        whole = false;
                        IdSet::default()
                    }
                },
                None => IdSet::default(),
            }
        } else {
            drop(kind_fresh);
            IdSet::default()
        };
        let mut released: Vec<String> = Vec::new();
        for Grave { key, head, resume } in graves {
            let Some(old) = self.load(kind, &key) else {
                if withheld.contains(&key) {
                    whole = false;
                } else {
                    released.push(key);
                }
                continue;
            };
            let kept: Vec<&Rec> = old
                .recs
                .iter()
                .filter(|rec| rec.at >= min_date_ms && !rec.ids.iter().any(|id| read_ids.contains(id)))
                .collect();
            if kept.is_empty() && complete {
                released.push(key);
                continue;
            }
            if let Some(resume) = resume {
                if head.as_deref() == Some(grave_head(&old, &kept).as_str()) {
                    collector.grave_resumes.insert((kind.to_string(), key.clone()), resume);
                }
                whole &= self.raise(collector, kind, &key, &old, &kept, None);
            } else {
                whole &= self.raise(collector, kind, &key, &old, &kept, head.as_deref());
            }
        }
        if complete && uncovered {
            whole = false;
        }
        if !uncovered && !gone.is_empty() {
            let gone_keys: HashSet<&str> = gone.iter().map(String::as_str).collect();
            let (mut elsewhere, damaged) = self.scan_other_ids(kind, |key| {
                !gone_keys.contains(key)
                    && !staged.contains(&CompactHash::from_text(key))
                    && (self.held(collector, kind, key) || Self::listed(collector, kind, key))
            });
            if damaged.is_empty() {
                for key in &gone {
                    let Some(old) = self.load(kind, key) else {
                        if withheld.contains(key) {
                            whole = false;
                        } else {
                            released.push(key.clone());
                        }
                        continue;
                    };
                    let kept: Vec<&Rec> = old
                        .recs
                        .iter()
                        .filter(|rec| {
                            rec.at >= min_date_ms
                                && !rec.ids.iter().any(|id| read_ids.contains(id) || elsewhere.contains(id))
                        })
                        .collect();
                    if kept.is_empty() || !collector.rows_fit(kept.len()) {
                        released.push(key.clone());
                        continue;
                    }
                    elsewhere.extend(kept.iter().flat_map(|rec| rec.ids.iter().copied()));
                    whole &= self.raise(collector, kind, key, &old, &kept, None);
                }
            } else {
                for key in damaged {
                    self.dirs.remove_entries(kind, &key, None, EXISTING_BOTH);
                }
                stored = None;
                whole = false;
            }
        }
        if let Some(unheld) = self.unheld.get_mut(kind) {
            unheld.extend(released);
        }
        self.mark_recorded(collector, kind, &mut stored);
        whole
    }

    fn mark_recorded(&mut self, collector: &mut Collector, kind: &str, stored: &mut Option<HashSet<u64>>) {
        let Some(fresh) = collector.fresh.get_mut(kind) else {
            return;
        };
        if fresh.is_empty() {
            return;
        }
        let stored_set = stored.get_or_insert_with(|| self.stored_set(kind));
        let prior_map = collector.prior.kinds.get(kind);
        for (key, print) in fresh.iter_mut() {
            print.recorded = !is_fresh_tombstone(print)
                && !print.read_evidence
                && stored_set.contains(&key_hash(key))
                && prior_map
                    .and_then(|prior| prior.get_str(key))
                    .is_some_and(PriorPrint::recorded);
        }
        self.staged.for_each_header(kind, |filekey, has_entry| {
            if let Some(print) = fresh.get_mut(filekey)
                && !is_fresh_tombstone(print)
            {
                print.recorded = has_entry;
            }
        });
    }

    fn raise(
        &mut self,
        collector: &mut Collector,
        kind: &str,
        filekey: &str,
        old: &Records,
        kept: &[&Rec],
        prior_head: Option<&str>,
    ) -> bool {
        let head = grave_head(old, kept);
        let newest = kept.iter().map(|rec| rec.at).max();
        if prior_head != Some(head.as_str()) {
            let mut entry = Records::default();
            let mut whole = true;
            for rec in kept {
                let Some(hour) = crate::util::hour_label(rec.at, collector.now_ms) else {
                    continue;
                };
                let usage = rec.as_record(kind, filekey, &old.names, &hour);
                whole &= collector.usage_rows(&usage);
                let carried = entry.adopt(&old.names, rec, true);
                entry.recs.push(carried);
            }
            if !whole {
                collector.drop_file_rows(&HashSet::from([filekey.to_string()]));
                return false;
            }
            let bytes = (!entry.recs.is_empty())
                .then(|| entry.encode(&self.home, kind, filekey, crate::read::reader_revision(kind)));
            let _ = self.staged.push(
                &mut self.dirs,
                kind,
                filekey,
                bytes.map(|bytes| (bytes, true)),
                EXISTING_BOTH,
            );
        }
        collector.keep_in_place(filekey);
        let mut print = crate::util::Print::plain(0, newest.unwrap_or(0), head.clone(), head);
        print.newest_usage_ms = newest;
        print.usage_clock = true;
        print.reader_revision = crate::read::reader_revision(kind);
        if kept.iter().any(|rec| rec.clock == Clock::Estimated) {
            print.estimated_clock = Some(true);
        }
        collector
            .fresh
            .entry(kind.to_string())
            .or_default()
            .insert(filekey.to_string(), print);
        true
    }
}

fn grave_digest(old: &Records, kept: &[&Rec]) -> String {
    let mut lines: Vec<String> = kept
        .iter()
        .map(|rec| {
            format!(
                "{:?}|{}|{}|{}|{}|{:?}|{}|{}",
                &rec.ids[..],
                rec.at,
                old.names.text(rec.model).unwrap_or_default(),
                old.names.text(rec.provider).unwrap_or_default(),
                old.names.text(rec.session).unwrap_or_default(),
                rec.tokens,
                rec.cost.to_bits(),
                u8::from(rec.clock == Clock::Estimated)
            )
        })
        .collect();
    lines.sort();
    crate::util::sha256_hex(lines.join("\n").as_bytes())[..32].to_string()
}

struct Grave {
    key: String,
    head: Option<String>,
    resume: Option<(u64, crate::protocol::AggregateKey)>,
}

fn grave_head(old: &Records, kept: &[&Rec]) -> String {
    format!("{TOMBSTONE_HEAD}{}", grave_digest(old, kept))
}

#[derive(Default)]
pub struct CommitReport {
    pub failed: Vec<(String, String)>,
}

pub struct Plan {
    evidence: Evidence,
    unheld: HashMap<String, HashSet<String>>,
}

impl Plan {
    pub fn of(collector: &mut Collector) -> Option<Plan> {
        collector.evidence.take().map(|mut evidence| Plan {
            unheld: std::mem::take(&mut evidence.unheld),
            evidence,
        })
    }

    pub fn commit(self, delivered: impl Fn(&str, &str) -> bool) -> CommitReport {
        self.evidence.commit(delivered, &self.unheld)
    }
}

fn clean_and_collect_stored(dir: &Path, collect: bool) -> HashSet<u64> {
    let mut stored = HashSet::new();
    let Ok(names) = fs::read_dir(dir) else {
        return stored;
    };
    for entry in names.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.ends_with(TEMP_SUFFIX) {
            let _ = fs::remove_file(entry.path());
            continue;
        }
        if !collect {
            continue;
        }
        if let Some((key, _)) = parse_entry_name(&name) {
            stored.insert(key_hash(key));
        }
    }
    stored
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grave_digest_lists_each_records_ids_as_before() {
        let mut old = Records::default();
        let model = old.names.add("m");
        let one = Rec {
            ids: Ids::from(vec![7]),
            at: 1,
            model,
            provider: 0,
            session: 0,
            tokens: [1, 2, 3, 4],
            cost: 0.5,
            clock: Clock::Verified,
            stamped: false,
            eventless: false,
            kept: false,
        };
        let two = Rec {
            ids: Ids::from(vec![8, 9]),
            ..one.clone()
        };
        let line = |ids: &str| format!("{ids}|1|m|||[1, 2, 3, 4]|{}|0", 0.5f64.to_bits());
        let lines = format!("{}\n{}", line("[7]"), line("[8, 9]"));
        let expected = crate::util::sha256_hex(lines.as_bytes())[..32].to_string();
        assert_eq!(grave_digest(&old, &[&two, &one]), expected);
    }

    #[test]
    fn a_spilled_file_gives_back_the_same_records_ids_and_sessions() {
        let dir = tempfile::tempdir().expect("scratch dir");
        let usage = |ids: &'static [&'static str], session: &'static str, at: i64| Record {
            kind: "omp",
            filekey: "f",
            ids,
            at,
            hour: "",
            model: "m",
            provider: Some("p"),
            session: Some(session),
            tokens: [1, 2, 3, 4],
            cost: 0.25,
            clock: Clock::Verified,
            stamped: true,
            events: 1,
        };
        let fill = |records: &mut Records| {
            records.note(&usage(&["a", "b"], "s1", 10));
            records.saw(&["c"]);
            records.sessions = Some(HashSet::from(["s1".to_string(), "s2".to_string()]));
        };
        let mut kept = Records::default();
        fill(&mut kept);
        let mut spool = FreshSpool::open(dir.path()).expect("open spool");
        assert!(spool.write_entry("h", "omp", "f", Mode::Whole, &kept));
        assert!(spool.finish_writing());
        let mut found = Vec::new();
        assert!(spool.for_each("h", "omp", |key, mode, records| {
            found.push((key, mode, records));
        }));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, "f");
        assert!(found[0].1 == Mode::Whole);
        let sorted = |mut ids: Vec<u64>| {
            ids.sort_unstable();
            ids
        };
        assert_eq!(sorted(found[0].2.ids().collect()), sorted(kept.ids().collect()));
        assert_eq!(found[0].2.sessions, kept.sessions);
        assert_eq!(found[0].2.encode("h", "omp", "f", 1), kept.encode("h", "omp", "f", 1));
        fs::write(&spool.path, b"damaged").expect("damage the spool");
        assert!(!spool.for_each("h", "omp", |_, _, _| {}));
    }

    #[test]
    fn an_entry_says_how_many_of_its_last_records_are_undecided() {
        let mut records = Records::default();
        for (at, id) in [(10, "a"), (11, "b"), (12, "c")] {
            records.note(&Record {
                kind: "codex",
                filekey: "f",
                ids: &[id],
                at,
                hour: "",
                model: "m",
                provider: None,
                session: Some("s"),
                tokens: [1, 2, 3, 4],
                cost: 0.0,
                clock: Clock::Verified,
                stamped: true,
                events: 1,
            });
        }
        let settled = records.encode("h", "codex", "f", 1);
        for undecided in 0..=3 {
            records.undecided = undecided;
            let bytes = records.encode("h", "codex", "f", 1);
            assert_eq!(bytes == settled, undecided == 0);
            let read = Records::decode(&bytes, "h", "codex", "f", 1).expect("an entry");
            assert_eq!(read.undecided, undecided);
            assert_eq!(read.recs.len(), 3);
            assert_eq!(read.names.list, records.names.list);
            assert_eq!(read.encode("h", "codex", "f", 1), bytes);
        }
        records.undecided = 4;
        let bytes = records.encode("h", "codex", "f", 1);
        assert!(Records::decode(&bytes, "h", "codex", "f", 1).is_none());
    }

    #[test]
    fn backfill_plan_matches_sorted_budget_selection_across_boundaries() {
        let mut raw = serde_json::Map::new();
        for i in 0..80u64 {
            let key = format!("{:02x}{:02x}{:060x}", (i / 10) % 4, i % 10, i);
            let newest = 1_000 + ((i % 3) as i64) * 100;
            let size = match i % 5 {
                0 => 0,
                1 => 50,
                _ => 100 + i,
            };
            let mut print = serde_json::json!({
                "newestUsageMs": newest,
                "size": size,
                "mtimeMs": newest,
                "head": if i == 7 { format!("{TOMBSTONE_HEAD}abc") } else { "h".to_string() },
                "tail": "t",
            });
            if i == 2 {
                print["recorded"] = serde_json::json!(true);
            }
            raw.insert(key, print);
        }
        raw.insert(
            "custom-key-alpha".to_string(),
            serde_json::json!({
                "newestUsageMs": 1_200,
                "size": 75,
                "mtimeMs": 1_200,
                "head": "h",
                "tail": "t",
                "recorded": true
            }),
        );
        raw.insert(
            "custom-key-zeta".to_string(),
            serde_json::json!({"newestUsageMs": 1_200, "size": 75, "mtimeMs": 1_200, "head": "h", "tail": "t"}),
        );
        let prior = PriorState::from_map(&serde_json::Map::from_iter([(
            "codex".to_string(),
            serde_json::Value::Object(raw),
        )]));
        let prints = prior.kinds.get("codex").expect("codex prints");
        let stored: HashSet<u64> = [
            key_hash(&format!("{:02x}{:02x}{:060x}", 0u64, 2u64, 2u64)),
            key_hash("custom-key-alpha"),
        ]
        .into_iter()
        .collect();
        for budget in [0u64, 1, 50, 75, 250, 1_500, 3_000, 100_000] {
            let mut wanted: Vec<(i64, u64, CompactHash)> = prints
                .iter()
                .filter(|(_, print)| !is_tombstone(print))
                .filter_map(|(hash, print)| {
                    let newest = print.newest_usage_ms().filter(|newest| *newest >= 1_100)?;
                    (!stored.contains(&key_hash(&hash.to_hex_string())))
                        .then(|| (newest, print.size().unwrap_or(0), hash))
                })
                .collect();
            wanted.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.2.cmp(&b.2)));
            let mut spent = 0u64;
            let mut expected = HashSet::new();
            for (_, size, hash) in wanted {
                if spent > 0 && spent.saturating_add(size) > budget {
                    break;
                }
                spent = spent.saturating_add(size);
                expected.insert(hash.to_hex_string());
            }
            let plan = BackfillPlan::build(prints, stored.clone(), 1_100, budget);
            let actual: HashSet<String> = prints
                .iter()
                .filter_map(|(hash, print)| {
                    let key = hash.to_hex_string();
                    plan.as_ref()
                        .is_some_and(|plan| plan.contains(&key, print))
                        .then_some(key)
                })
                .collect();
            assert_eq!(actual, expected, "budget {budget}");
        }
    }

    #[test]
    fn stale_stored_file_without_recorded_mark_stays_in_backfill_plan() {
        let recorded_key = format!("{:064x}", 1u64);
        let stale_key = format!("{:064x}", 2u64);
        let missing_key = format!("{:064x}", 3u64);
        let mut raw = serde_json::Map::new();
        raw.insert(
            recorded_key.clone(),
            serde_json::json!({
                "newestUsageMs": 1_200,
                "size": 100,
                "mtimeMs": 1_200,
                "head": "h",
                "tail": "t",
                "recorded": true
            }),
        );
        raw.insert(
            stale_key.clone(),
            serde_json::json!({
                "newestUsageMs": 1_200,
                "size": 100,
                "mtimeMs": 1_200,
                "head": "h",
                "tail": "t"
            }),
        );
        raw.insert(
            missing_key.clone(),
            serde_json::json!({
                "newestUsageMs": 1_100,
                "size": 100,
                "mtimeMs": 1_100,
                "head": "h",
                "tail": "t"
            }),
        );
        let prior = PriorState::from_map(&serde_json::Map::from_iter([(
            "codex".to_string(),
            serde_json::Value::Object(raw),
        )]));
        let prints = prior.kinds.get("codex").expect("codex prints");
        let stored: HashSet<u64> = [key_hash(&recorded_key), key_hash(&stale_key)].into_iter().collect();
        let full = BackfillPlan::build(prints, stored.clone(), 1_000, 1_000).expect("full plan");
        assert!(!full.contains(&recorded_key, prints.get_str(&recorded_key).expect("rec")));
        assert!(full.contains(&stale_key, prints.get_str(&stale_key).expect("stale")));
        assert!(full.contains(&missing_key, prints.get_str(&missing_key).expect("missing")));
        let tight = BackfillPlan::build(prints, stored, 1_000, 100).expect("tight plan");
        assert!(!tight.contains(&recorded_key, prints.get_str(&recorded_key).expect("rec")));
        assert!(tight.contains(&stale_key, prints.get_str(&stale_key).expect("stale")));
        assert!(!tight.contains(&missing_key, prints.get_str(&missing_key).expect("missing")));
    }

    #[test]
    fn read_done_keeps_small_bursts_in_memory_and_spills_past_budget() {
        let dir = tempfile::tempdir().expect("evidence dir");
        let index = dir.path().join("scan-index.json");
        let home = dir.path().join("home");
        fs::create_dir_all(&home).expect("home");
        let mut prior = PriorState::default();
        let kinds = vec!["codex".to_string()];
        let mut evidence = Evidence::open(&index, &home, &kinds, &mut prior, 0)
            .ok()
            .expect("open evidence");
        let small_key = format!("{:064x}", 1u64);
        evidence.note(
            &Record {
                kind: "codex",
                filekey: &small_key,
                ids: &["r-small"],
                at: 10,
                hour: "2026-12-17 10:00",
                model: "m",
                provider: Some("p"),
                session: Some("s-small"),
                tokens: [1, 0, 0, 0],
                cost: 0.0,
                clock: Clock::Verified,
                stamped: false,
                events: 1,
            },
            0,
        );
        evidence.read_whole("codex", &small_key);
        let spool_path = evidence
            .dirs
            .kind_dir("codex")
            .join(format!("{FRESH_SPOOL_NAME}{TEMP_SUFFIX}"));
        assert!(!spool_path.exists(), "small burst below budget must not spill to disk");
        assert!(evidence.fresh.kinds["codex"].spool.is_none());
        assert_eq!(evidence.fresh.kinds["codex"].finished.len(), 1);

        let large_key = format!("{:064x}", 2u64);
        for i in 0..=SPILL_RECORD_BUDGET {
            let id = format!("r-{i}");
            let ids = [id.as_str()];
            let rec = Record {
                kind: "codex",
                filekey: &large_key,
                ids: &ids,
                at: 20,
                hour: "2026-12-17 10:00",
                model: "m",
                provider: Some("p"),
                session: Some("s-large"),
                tokens: [1, 0, 0, 0],
                cost: 0.0,
                clock: Clock::Verified,
                stamped: false,
                events: 1,
            };
            evidence.note(&rec, 0);
        }
        evidence.read_whole("codex", &large_key);
        assert!(spool_path.exists(), "crossing SPILL_RECORD_BUDGET must spill to disk");
        let mut kind_fresh = evidence.fresh.take_kind("codex");
        assert!(kind_fresh.finished.is_empty());
        assert_eq!(kind_fresh.finished_records, 0);
        assert_eq!(kind_fresh.finished_bytes, 0);
        kind_fresh.seal_for_reading();
        let mut counts = HashMap::new();
        assert!(
            kind_fresh
                .spool
                .as_ref()
                .expect("spool")
                .for_each(&evidence.home, "codex", |key, _, records| {
                    counts.insert(key, records.recs.len());
                })
        );
        assert_eq!(counts.get(&small_key), Some(&1));
        assert_eq!(counts.get(&large_key), Some(&(SPILL_RECORD_BUDGET + 1)));
        drop(kind_fresh);
        assert!(!spool_path.exists());
    }

    #[test]
    fn many_single_record_files_spill_and_keep_memory_bounded() {
        let dir = tempfile::tempdir().expect("evidence dir");
        let index = dir.path().join("scan-index.json");
        let home = dir.path().join("home");
        fs::create_dir_all(&home).expect("home");
        let mut prior = PriorState::default();
        let kinds = vec!["omp".to_string()];
        let mut evidence = Evidence::open(&index, &home, &kinds, &mut prior, 0)
            .ok()
            .expect("open evidence");
        for i in 0..2_000u64 {
            let key = format!("{i:064x}");
            let id = format!("id-{i}");
            let ids = [id.as_str()];
            evidence.note(
                &Record {
                    kind: "omp",
                    filekey: &key,
                    ids: &ids,
                    at: 20,
                    hour: "2026-12-17 10:00",
                    model: "m",
                    provider: Some("p"),
                    session: Some("s"),
                    tokens: [1, 0, 0, 0],
                    cost: 0.0,
                    clock: Clock::Verified,
                    stamped: false,
                    events: 1,
                },
                0,
            );
            evidence.read_whole("omp", &key);
            let kf = &evidence.fresh.kinds["omp"];
            assert!(kf.finished_bytes <= FRESH_MEM_BUDGET);
        }
        assert!(evidence.fresh.kinds["omp"].spool.is_some());
        assert!(evidence.fresh.kinds["omp"].finished.is_empty());
        let mut staged_count = 0usize;
        for i in 0..2_000u64 {
            let key = format!("{i:064x}");
            assert!(
                evidence
                    .staged
                    .push(&mut evidence.dirs, "omp", &key, Some((vec![0u8; 400], false)), 0)
            );
            assert!(evidence.staged.mem_bytes <= STAGE_MEM_BUDGET);
            staged_count += 1;
        }
        assert!(evidence.staged.spool_path.is_some());
        assert!(evidence.staged.entries.is_empty());
        let mut seen = 0usize;
        evidence.staged.for_each_header("omp", |_, has_entry| {
            assert!(has_entry);
            seen += 1;
        });
        assert_eq!(seen, staged_count);
    }

    #[cfg(unix)]
    #[test]
    fn blocked_spool_keeps_memory_bounded_and_reports_partial() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("evidence dir");
        let index = dir.path().join("scan-index.json");
        let home = dir.path().join("home");
        fs::create_dir_all(&home).expect("home");
        let mut prior = PriorState::default();
        let kinds = vec!["omp".to_string()];
        let mut evidence = Evidence::open(&index, &home, &kinds, &mut prior, 0)
            .ok()
            .expect("open evidence");
        let kind_dir = evidence.dirs.kind_dir("omp");
        fs::create_dir_all(&kind_dir).expect("kind dir");
        fs::set_permissions(&kind_dir, fs::Permissions::from_mode(0o500)).expect("ro");
        for i in 0..2_000u64 {
            let key = format!("{i:064x}");
            let id = format!("id-{i}");
            let ids = [id.as_str()];
            evidence.note(
                &Record {
                    kind: "omp",
                    filekey: &key,
                    ids: &ids,
                    at: 20,
                    hour: "2026-12-17 10:00",
                    model: "m",
                    provider: Some("p"),
                    session: Some("s"),
                    tokens: [1, 0, 0, 0],
                    cost: 0.0,
                    clock: Clock::Verified,
                    stamped: false,
                    events: 1,
                },
                0,
            );
            evidence.read_whole("omp", &key);
            let kf = &evidence.fresh.kinds["omp"];
            assert!(kf.finished_bytes <= FRESH_MEM_BUDGET);
        }
        let kf = &evidence.fresh.kinds["omp"];
        assert!(kf.spool_failed);
        assert!(kf.finished_bytes <= FRESH_MEM_BUDGET);
        let _ = fs::set_permissions(&kind_dir, fs::Permissions::from_mode(0o700));
    }

    #[test]
    fn bury_stored_lookup_handles_late_absent_unrecorded_print_and_clean_neighbor() {
        let dir = tempfile::tempdir().expect("evidence dir");
        let index = dir.path().join("scan-index.json");
        let home = dir.path().join("home");
        fs::create_dir_all(&home).expect("home");
        let home_text = crate::util::path_text(&home);
        let key_absent = format!("{:064x}", 0x11u64);
        let key_present = format!("{:064x}", 0x22u64);
        let at = 1_765_965_600_000i64;
        let kind_dir = index.with_file_name(FOLDER).join(kind_folder("omp"));
        fs::create_dir_all(&kind_dir).expect("kind dir");
        let write_entry = |filekey: &str, id: &'static str, tokens: u64| {
            let mut records = Records::default();
            records.note(&Record {
                kind: "omp",
                filekey,
                ids: &[id],
                at,
                hour: "2026-12-17 10:00",
                model: "m",
                provider: Some("p"),
                session: Some("s"),
                tokens: [tokens, 0, 0, 0],
                cost: 0.0,
                clock: Clock::Verified,
                stamped: false,
                events: 1,
            });
            let bytes = records.encode(&home_text, "omp", filekey, crate::read::reader_revision("omp"));
            fs::write(kind_dir.join(format!("{filekey}{ENTRY_SUFFIX}")), bytes).expect("write rec");
        };
        write_entry(&key_absent, "rec-absent", 42);
        write_entry(&key_present, "rec-present", 10);

        let make_prior = |include_absent: bool| {
            let mut omp = serde_json::Map::new();
            omp.insert(
                key_present.clone(),
                serde_json::json!({"newestUsageMs": at, "size": 100, "mtimeMs": at, "head": "h", "tail": "t", "recorded": true}),
            );
            if include_absent {
                omp.insert(
                    key_absent.clone(),
                    serde_json::json!({"newestUsageMs": at, "size": 100, "mtimeMs": at, "head": "h", "tail": "t"}),
                );
            }
            PriorState::from_map(&serde_json::Map::from_iter([(
                "omp".to_string(),
                serde_json::Value::Object(omp),
            )]))
        };

        let mut prior = make_prior(true);
        let kinds = vec!["omp".to_string()];
        let mut ev = Evidence::open(&index, &home, &kinds, &mut prior, at - 3_600_000)
            .ok()
            .expect("open");
        let mut collector = Collector::with_message_prior(at - 3_600_000, 60.0, prior, false);
        collector.now_ms = at + 60_000;
        collector.fresh.entry("omp".to_string()).or_default().insert(
            key_present.clone(),
            crate::util::Print::plain(100, at, "h".to_string(), "t".to_string()),
        );
        assert!(ev.bury(&mut collector, "omp", true));
        let grave = collector.fresh["omp"]
            .get(&key_absent)
            .expect("absent unrecorded print with stored entry must raise grave");
        assert!(is_fresh_tombstone(grave));
        assert!(collector.fresh["omp"][&key_present].recorded);
        drop(ev);

        let mut prior_clean = make_prior(false);
        let kinds = vec!["omp".to_string()];
        let mut ev_clean = Evidence::open(&index, &home, &kinds, &mut prior_clean, at - 3_600_000)
            .ok()
            .expect("open clean");
        let mut collector_clean = Collector::with_message_prior(at - 3_600_000, 60.0, prior_clean, false);
        collector_clean.now_ms = at + 60_000;
        collector_clean.fresh.entry("omp".to_string()).or_default().insert(
            key_present.clone(),
            crate::util::Print::plain(100, at, "h".to_string(), "t".to_string()),
        );
        assert!(ev_clean.bury(&mut collector_clean, "omp", true));
        assert_eq!(collector_clean.fresh["omp"].len(), 1);
        assert!(!is_fresh_tombstone(&collector_clean.fresh["omp"][&key_present]));
        assert!(collector_clean.fresh["omp"][&key_present].recorded);
    }
}
