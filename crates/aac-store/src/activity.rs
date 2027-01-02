use crate::contract::{self, HOUR_MS, Report};
use crate::db::{self, Key};
use crate::engine::{self, DAY_MS, Db, Engine, LogId, Projector, ReplayReadings, begin, now_ms};
use crate::error::Result;
use crate::event::Event;
use crate::fail;
use crate::log::Finding;
use crate::msgpack;
use crate::pack::{Cursor, put_varint};
use redb::{
    ReadTransaction, ReadableDatabase, ReadableTable, ReadableTableMetadata, TableDefinition, WriteTransaction,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Range;

pub const ACTIVITY_PROJECTOR_VERSION: u32 = 4;
pub const SETTLE_HOURS: u32 = 72;
pub const CLOSE_AFTER_MS: u64 = 74 * HOUR_MS;
const CELLS_PER_EVENT: usize = 2000;
const MSGS_PER_EVENT: usize = 2000;
const SESSIONS_PER_EVENT: usize = 1000;
const READ_LOG_EVERY_MS: u64 = HOUR_MS;
const WHOLE_READ_GAP_MS: u64 = 6 * HOUR_MS;
const PRUNE_BATCH: usize = 10_000;
const DEFAULT_SAMPLE: usize = 200;
const MAX_SAMPLE: usize = 2000;
const MAX_ROWS: usize = 400_000;

type Bytes = TableDefinition<'static, &'static [u8], &'static [u8]>;
type Index = TableDefinition<'static, &'static [u8], ()>;

pub const ACT_DICT: Bytes = TableDefinition::new("act_dict");
pub const ACT_DICT_REV: TableDefinition<'static, &'static [u8], u32> = TableDefinition::new("act_dict_rev");
pub const ACT_HOUR: Bytes = TableDefinition::new("act_hour");
pub const ACT_SESSION: Bytes = TableDefinition::new("act_session");
pub const ACT_SESSION_BY_LAST: Bytes = TableDefinition::new("act_session_by_last");
pub const ACT_COVER: Bytes = TableDefinition::new("act_cover");
pub const ACT_SOURCE: Bytes = TableDefinition::new("act_source");
pub const ACT_DAY_CLOSED: Index = TableDefinition::new("act_day_closed");
pub const ACT_SCAN: Bytes = TableDefinition::new("act_scan");
pub const ACT_LIVE: Bytes = TableDefinition::new("act_live");
pub const ACT_BACKFILL: Bytes = TableDefinition::new("act_backfill");
pub const ACT_MSG: Bytes = TableDefinition::new("act_msg");
const ACT_MSG_LOCATION: TableDefinition<'static, &'static [u8], (u32, bool)> = TableDefinition::new("act_msg_location");
const LEGACY_MSG_BY_KEY: TableDefinition<'static, &'static [u8], u32> = TableDefinition::new("act_msg_by_key");
const ACT_MSG_REPLAY: TableDefinition<'static, u64, (u64, &'static [u8])> = TableDefinition::new("act_msg_replay");
const LEGACY_MSG_DISPLACED: Index = TableDefinition::new("act_msg_displaced");

const K_COMPUTER: u8 = 1;
const K_TOOL: u8 = 2;
const K_ROUTE: u8 = 3;
const K_MODEL: u8 = 4;
const K_ACCOUNT: u8 = 5;
const K_EFFORT: u8 = 6;
const K_SIGNATURE: u8 = 7;
const K_THREAD: u8 = 8;
const K_MSG_ROUTE: u8 = 9;
const K_MSG_MODEL: u8 = 10;
const K_MSG_ACCOUNT: u8 = 11;
const K_MSG_EFFORT: u8 = 12;
const KINDS: [u8; 12] = [
    K_COMPUTER,
    K_TOOL,
    K_ROUTE,
    K_MODEL,
    K_ACCOUNT,
    K_EFFORT,
    K_SIGNATURE,
    K_THREAD,
    K_MSG_ROUTE,
    K_MSG_MODEL,
    K_MSG_ACCOUNT,
    K_MSG_EFFORT,
];

const BAD_STATES: [&str; 2] = ["unreadable", "scan_failed"];

pub fn create_tables(txn: &WriteTransaction) -> Result<()> {
    for def in [
        ACT_DICT,
        ACT_HOUR,
        ACT_SESSION,
        ACT_COVER,
        ACT_SOURCE,
        ACT_SCAN,
        ACT_LIVE,
        ACT_BACKFILL,
        ACT_MSG,
    ] {
        txn.open_table(def)?;
    }
    txn.open_table(ACT_DICT_REV)?;
    txn.open_table(ACT_SESSION_BY_LAST)?;
    txn.open_table(ACT_DAY_CLOSED)?;
    txn.open_table(ACT_MSG_LOCATION)?;
    txn.open_table(ACT_MSG_REPLAY)?;
    Ok(())
}

fn intern(txn: &WriteTransaction, kind: u8, text: &str) -> Result<u32> {
    if text.len() > 512 {
        fail!("invalid", "dictionary text is over 512 bytes");
    }
    let rev_key = Key::new().u8(kind).bytes(text.as_bytes());
    let mut rev = txn.open_table(ACT_DICT_REV)?;
    if let Some(id) = rev.get(rev_key.as_slice())? {
        return Ok(id.value());
    }
    let counter = format!("act_dict_next:{kind}");
    let next: u32 = db::get_meta(txn, &counter)?.and_then(|v| v.parse().ok()).unwrap_or(1);
    db::set_meta(txn, &counter, &(next + 1).to_string())?;
    rev.insert(rev_key.as_slice(), next)?;
    txn.open_table(ACT_DICT)?
        .insert(Key::new().u8(kind).u32(next).as_slice(), text.as_bytes())?;
    Ok(next)
}

fn intern_opt(txn: &WriteTransaction, kind: u8, text: Option<&str>) -> Result<u32> {
    match text {
        Some(t) => intern(txn, kind, t),
        None => Ok(0),
    }
}

struct Names<'t, T: ReadableTable<&'static [u8], &'static [u8]>> {
    dict: &'t T,
    cache: HashMap<(u8, u32), String>,
}

impl<'t, T: ReadableTable<&'static [u8], &'static [u8]>> Names<'t, T> {
    fn new(dict: &'t T) -> Self {
        Names {
            dict,
            cache: HashMap::new(),
        }
    }
    fn get(&mut self, kind: u8, id: u32) -> Result<String> {
        if let Some(t) = self.cache.get(&(kind, id)) {
            return Ok(t.clone());
        }
        let text = match self.dict.get(Key::new().u8(kind).u32(id).as_slice())? {
            Some(v) => String::from_utf8_lossy(v.value()).into_owned(),
            None => fail!("corrupt", "activity dictionary id {kind}:{id} is missing"),
        };
        self.cache.insert((kind, id), text.clone());
        Ok(text)
    }
    fn opt(&mut self, kind: u8, id: u32) -> Result<Option<String>> {
        if id == 0 {
            Ok(None)
        } else {
            self.get(kind, id).map(Some)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    pub hour: u8,
    pub session: [u8; 8],
    pub route: u32,
    pub model: u32,
    pub effort: u32,
    pub account: u32,
    pub i: u64,
    pub o: u64,
    pub cw: u64,
    pub cr: u64,
    pub reasoning: Option<u64>,
    pub logged: Option<u64>,
    pub cost: Option<u64>,
    pub fallback: Option<u64>,
    pub events: Option<u64>,
    pub quality: u32,
}

type CellId = (u8, [u8; 8], u32, u32, u32, u32);

impl Cell {
    fn id(&self) -> CellId {
        (
            self.hour,
            self.session,
            self.route,
            self.model,
            self.effort,
            self.account,
        )
    }
    fn tokens(&self) -> u64 {
        self.i + self.o + self.cw + self.cr
    }
}

const NO_SESSION: [u8; 8] = [0; 8];

fn session_bytes(hex: Option<&str>) -> [u8; 8] {
    let mut out = NO_SESSION;
    if let Some(h) = hex {
        for (i, chunk) in h.as_bytes().chunks(2).take(8).enumerate() {
            let s = std::str::from_utf8(chunk).unwrap_or("00");
            out[i] = u8::from_str_radix(s, 16).unwrap_or(0);
        }
    }
    out
}

fn session_hex(b: &[u8; 8]) -> Option<String> {
    if *b == NO_SESSION {
        None
    } else {
        Some(b.iter().map(|x| format!("{x:02x}")).collect())
    }
}

fn put_opt(out: &mut Vec<u8>, v: Option<u64>) {
    put_varint(out, v.map(|x| x + 1).unwrap_or(0));
}

fn read_opt(c: &mut Cursor<'_>) -> Result<Option<u64>> {
    let v = c.varint()?;
    Ok(if v == 0 { None } else { Some(v - 1) })
}

const CELLS_VERSION: u8 = 2;

pub fn encode_cells(cells: &[Cell]) -> Vec<u8> {
    let mut sorted: Vec<&Cell> = cells.iter().collect();
    sorted.sort_by_key(|c| c.id());
    let mut out = Vec::with_capacity(4 + cells.len() * 24);
    out.push(CELLS_VERSION);
    put_varint(&mut out, sorted.len() as u64);
    for c in sorted {
        out.push(c.hour);
        out.extend_from_slice(&c.session);
        for v in [c.route, c.model, c.effort, c.account] {
            put_varint(&mut out, v as u64);
        }
        for v in [c.i, c.o, c.cw, c.cr] {
            put_varint(&mut out, v);
        }
        for v in [c.reasoning, c.logged, c.cost, c.fallback, c.events] {
            put_opt(&mut out, v);
        }
        put_varint(&mut out, c.quality as u64);
    }
    out
}

pub fn decode_cells(bytes: &[u8]) -> Result<Vec<Cell>> {
    let mut c = Cursor::new(bytes);
    let version = c.u8()?;
    if version != 1 && version != CELLS_VERSION {
        fail!("unsupported", "activity day value version");
    }
    let n = c.varint()? as usize;
    if n > 1_000_000 {
        fail!("corrupt", "activity day value count");
    }
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let hour = c.u8()?;
        if hour > 23 {
            fail!("corrupt", "activity hour of day");
        }
        let session: [u8; 8] = c.take(8)?.try_into().unwrap();
        let mut ids = [0u32; 4];
        for id in ids.iter_mut() {
            let v = c.varint()?;
            if v > u32::MAX as u64 {
                fail!("corrupt", "activity dictionary id");
            }
            *id = v as u32;
        }
        let (i, o, cw, cr) = (c.varint()?, c.varint()?, c.varint()?, c.varint()?);
        out.push(Cell {
            hour,
            session,
            route: ids[0],
            model: ids[1],
            effort: ids[2],
            account: ids[3],
            i,
            o,
            cw,
            cr,
            reasoning: read_opt(&mut c)?,
            logged: read_opt(&mut c)?,
            cost: read_opt(&mut c)?,
            fallback: read_opt(&mut c)?,
            events: read_opt(&mut c)?,
            quality: if version >= 2 {
                let q = c.varint()?;
                if q > u32::MAX as u64 {
                    fail!("corrupt", "activity cell quality");
                }
                q as u32
            } else {
                0
            },
        });
    }
    c.finish()?;
    Ok(out)
}

fn day_key(day: u32, c: u32, t: u32) -> Key {
    Key::new().u32(day).u32(c).u32(t)
}

fn load_day(txn: &WriteTransaction, day: u32, c: u32, t: u32) -> Result<Vec<Cell>> {
    let table = txn.open_table(ACT_HOUR)?;
    let value = table.get(day_key(day, c, t).as_slice())?.map(|v| v.value().to_vec());
    match value {
        Some(b) => decode_cells(&b),
        None => Ok(Vec::new()),
    }
}

fn store_day(txn: &WriteTransaction, day: u32, c: u32, t: u32, cells: &[Cell]) -> Result<()> {
    let mut table = txn.open_table(ACT_HOUR)?;
    let key = day_key(day, c, t);
    if cells.is_empty() {
        table.remove(key.as_slice())?;
    } else {
        table.insert(key.as_slice(), encode_cells(cells).as_slice())?;
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MsgRec {
    pub off: u32,
    pub key: [u8; 8],
    pub session: [u8; 8],
    pub thread: u32,
    pub route: u32,
    pub model: u32,
    pub effort: u32,
    pub account: u32,
    pub i: u64,
    pub o: u64,
    pub cw: u64,
    pub cr: u64,
    pub reasoning: Option<u64>,
    pub logged: Option<u64>,
    pub cost: Option<u64>,
    pub fallback: Option<u64>,
}

const MSGS_VERSION: u8 = 1;
const MAX_MSG_BLOCK_BYTES: usize = 64 << 20;

fn message_position(message: &MsgRec) -> (u32, [u8; 8]) {
    (message.off, message.key)
}

pub fn encode_msgs(msgs: &[MsgRec]) -> Result<Vec<u8>> {
    let mut sorted: Vec<&MsgRec> = msgs.iter().collect();
    sorted.sort_by_key(|m| message_position(m));
    let mut payload = Vec::with_capacity(4 + msgs.len() * 32);
    put_varint(&mut payload, sorted.len() as u64);
    for m in sorted {
        put_varint(&mut payload, m.off as u64);
        payload.extend_from_slice(&m.key);
        payload.extend_from_slice(&m.session);
        for v in [m.thread, m.route, m.model, m.effort, m.account] {
            put_varint(&mut payload, v as u64);
        }
        for v in [m.i, m.o, m.cw, m.cr] {
            put_varint(&mut payload, v);
        }
        for v in [m.reasoning, m.logged, m.cost, m.fallback] {
            put_opt(&mut payload, v);
        }
    }
    let mut out = vec![MSGS_VERSION];
    out.extend_from_slice(&zstd::bulk::compress(&payload, 9)?);
    Ok(out)
}

pub fn decode_msgs(bytes: &[u8]) -> Result<Vec<MsgRec>> {
    if bytes.first() != Some(&MSGS_VERSION) {
        fail!("unsupported", "activity message block version");
    }
    let payload = zstd::bulk::decompress(&bytes[1..], MAX_MSG_BLOCK_BYTES)
        .map_err(|_| crate::error::Error::new("corrupt", "activity message block does not decompress"))?;
    let mut c = Cursor::new(&payload);
    let n = c.varint()? as usize;
    if n > 1_000_000 {
        fail!("corrupt", "activity message block count");
    }
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let off = c.varint()?;
        if off >= HOUR_MS {
            fail!("corrupt", "activity message offset inside its hour");
        }
        let key: [u8; 8] = c.take(8)?.try_into().unwrap();
        let session: [u8; 8] = c.take(8)?.try_into().unwrap();
        let mut ids = [0u32; 5];
        for id in ids.iter_mut() {
            let v = c.varint()?;
            if v > u32::MAX as u64 {
                fail!("corrupt", "activity dictionary id");
            }
            *id = v as u32;
        }
        let (i, o, cw, cr) = (c.varint()?, c.varint()?, c.varint()?, c.varint()?);
        out.push(MsgRec {
            off: off as u32,
            key,
            session,
            thread: ids[0],
            route: ids[1],
            model: ids[2],
            effort: ids[3],
            account: ids[4],
            i,
            o,
            cw,
            cr,
            reasoning: read_opt(&mut c)?,
            logged: read_opt(&mut c)?,
            cost: read_opt(&mut c)?,
            fallback: read_opt(&mut c)?,
        });
    }
    c.finish()?;
    Ok(out)
}

fn msg_key(day: u32, c: u32, t: u32, hour: u8) -> Key {
    Key::new().u32(day).u32(c).u32(t).u8(hour)
}

fn msg_identity(c: u32, t: u32, key: &[u8; 8]) -> Key {
    Key::new().u32(c).u32(t).bytes(key)
}

fn load_msgs(txn: &WriteTransaction, day: u32, c: u32, t: u32, hour: u8) -> Result<Vec<MsgRec>> {
    let table = txn.open_table(ACT_MSG)?;
    let value = table
        .get(msg_key(day, c, t, hour).as_slice())?
        .map(|v| v.value().to_vec());
    match value {
        Some(b) => decode_msgs(&b),
        None => Ok(Vec::new()),
    }
}

fn store_msgs(txn: &WriteTransaction, day: u32, c: u32, t: u32, hour: u8, msgs: &[MsgRec]) -> Result<()> {
    let mut table = txn.open_table(ACT_MSG)?;
    let key = msg_key(day, c, t, hour);
    if msgs.is_empty() {
        table.remove(key.as_slice())?;
    } else {
        table.insert(key.as_slice(), encode_msgs(msgs)?.as_slice())?;
    }
    Ok(())
}

fn is_zero(v: &u64) -> bool {
    *v == 0
}

fn is_zero32(v: &u32) -> bool {
    *v == 0
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct CellEv {
    pub h: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub s: Option<String>,
    #[serde(default)]
    pub r: String,
    pub m: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub e: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub i: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub o: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cw: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cr: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ln: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cn: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ev: Option<u64>,
    #[serde(default, skip_serializing_if = "is_zero32")]
    pub q: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct DelEv {
    pub h: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub s: Option<String>,
    #[serde(default)]
    pub r: String,
    pub m: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub e: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct PartEv {
    #[serde(default)]
    pub r: String,
    pub m: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub i: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub o: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cw: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cr: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ln: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cn: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fb: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct SessEv {
    pub k: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hs: Option<String>,
    pub c: String,
    pub f: u64,
    pub l: u64,
    #[serde(default)]
    pub p: Vec<PartEv>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tg: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwk: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwp: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero32")]
    pub q: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct MsgEv {
    pub at: u64,
    pub k: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub s: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub th: Option<String>,
    #[serde(default)]
    pub r: String,
    pub m: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub e: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub i: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub o: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cw: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cr: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ln: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cn: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fb: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct MsgsEv {
    c: String,
    t: String,
    #[serde(default)]
    put: Vec<MsgEv>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    clear: Vec<u32>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct CellsEv {
    c: String,
    t: String,
    #[serde(default)]
    put: Vec<CellEv>,
    #[serde(default)]
    del: Vec<DelEv>,
    #[serde(default)]
    s: Vec<SessEv>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    session_owners: BTreeMap<String, (String, u64)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    remove_sessions: Vec<SessEv>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct CountsRow {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roots: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub found: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub newest_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub future_dated: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unusable_messages: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub messages_without_usage: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unmeasured_files: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unread_usage: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_clock: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unreadable_records: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub freshness: Option<contract::Freshness>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct RootRow {
    pub root: String,
    pub origin: String,
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cause: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counts: Option<CountsRow>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct ReadRow {
    pub at: u64,
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cause: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub computer_answered: Option<bool>,
    #[serde(default)]
    pub complete: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_from_h: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_to_h: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counts: Option<CountsRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roots: Vec<RootRow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

impl ReadRow {
    fn refused_messages(&self) -> bool {
        self.counts
            .as_ref()
            .is_some_and(|c| c.unusable_messages.is_some() || c.messages_without_usage.is_some())
    }

    fn signature(
        &self,
    ) -> (
        String,
        Option<String>,
        bool,
        Option<u64>,
        Option<u64>,
        bool,
        bool,
        Option<u64>,
    ) {
        (
            self.state.clone(),
            self.cause.clone(),
            self.complete,
            self.counts.as_ref().and_then(|c| c.future_dated),
            self.counts.as_ref().and_then(|c| c.unmeasured_files),
            self.counts.as_ref().is_some_and(|c| c.unread_usage == Some(true)),
            self.counts.as_ref().is_some_and(|c| c.estimated_clock == Some(true)),
            self.counts.as_ref().and_then(|c| c.unreadable_records),
        )
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct ReadEvEntry {
    c: String,
    t: String,
    #[serde(flatten)]
    read: ReadRow,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct ReadEv {
    reads: Vec<ReadEvEntry>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct DayClosedEv {
    day: u32,
    part: u32,
    parts: u32,
    #[serde(default)]
    src: Vec<CellsEv>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    msgs: Vec<MsgsEv>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct BackfillRow {
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files_read: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files_total: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oldest_h: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cause: Option<String>,
    pub at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct BackfillEv {
    c: String,
    t: String,
    #[serde(flatten)]
    row: BackfillRow,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
struct PartRow {
    r: u32,
    m: u32,
    i: u64,
    o: u64,
    cw: u64,
    cr: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ln: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cn: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fb: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
struct SessionRow {
    c: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hs: Option<String>,
    f: u64,
    l: u64,
    #[serde(default)]
    p: Vec<PartRow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tg: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cwk: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cwp: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero32")]
    q: u32,
}

impl SessionRow {
    fn tokens(&self) -> u64 {
        self.p.iter().map(|p| p.i + p.o + p.cw + p.cr).sum()
    }
    fn cost(&self) -> u64 {
        self.p.iter().map(|p| p.cn.or(p.ln).unwrap_or(0)).sum()
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
struct CompleteCoverage {
    latest_at: u64,
    observed_at_by_hour: BTreeMap<u32, u64>,
}

impl CompleteCoverage {
    fn settled_hour(&self) -> u32 {
        ((self.latest_at / HOUR_MS) as u32).saturating_sub(SETTLE_HOURS)
    }

    fn observe(&mut self, from: u32, through: u32, at: u64) {
        self.latest_at = self.latest_at.max(at);
        let settled = self.settled_hour();
        self.observed_at_by_hour.retain(|hour, _| *hour >= settled);
        for hour in from.max(settled)..=through {
            let latest = self.observed_at_by_hour.entry(hour).or_default();
            *latest = (*latest).max(at);
        }
    }

    fn observe_read(&mut self, read: &ReadRow) {
        if read.kind.is_none()
            && read.complete
            && let (Some(from), Some(to)) = (read.cover_from_h, read.cover_to_h)
            && from < to
        {
            self.observe(from, to - 1, read.at);
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
struct SourceRow {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    first_h: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_h: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    settle_h: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_complete: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    late: Option<LateGap>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    complete_coverage: Option<CompleteCoverage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    read: Option<ReadRow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    backfill_read: Option<ReadRow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bad_since: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    skipped_reads: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    skipped_before_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_skipped_read_ms: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
struct LateGap {
    from: u64,
    since: u64,
    #[serde(default)]
    said: bool,
}

fn get_bytes(txn: &WriteTransaction, def: Bytes, key: &[u8]) -> Result<Option<Vec<u8>>> {
    let table = txn.open_table(def)?;
    let value = table.get(key)?.map(|v| v.value().to_vec());
    Ok(value)
}

fn put_bytes(txn: &WriteTransaction, def: Bytes, key: &[u8], value: &[u8]) -> Result<()> {
    txn.open_table(def)?.insert(key, value)?;
    Ok(())
}

fn read_source(txn: &WriteTransaction, c: u32, t: u32) -> Result<SourceRow> {
    match get_bytes(txn, ACT_SOURCE, Key::new().u32(c).u32(t).as_slice())? {
        Some(b) => db::unpack(&b),
        None => Ok(SourceRow::default()),
    }
}

fn write_source(txn: &WriteTransaction, c: u32, t: u32, row: &SourceRow) -> Result<()> {
    put_bytes(txn, ACT_SOURCE, Key::new().u32(c).u32(t).as_slice(), &db::pack(row)?)
}

fn live_read_key(computer: &str, tool: &str) -> Key {
    Key::new().bytes(computer.as_bytes()).u8(0).bytes(tool.as_bytes())
}

fn complete_coverage(
    txn: &WriteTransaction,
    c: u32,
    t: u32,
    src: &SourceRow,
    report: &Report,
) -> Result<CompleteCoverage> {
    if let Some(coverage) = &src.complete_coverage {
        return Ok(coverage.clone());
    }
    let key = live_read_key(&report.computer, &report.tool);
    let live = get_bytes(txn, ACT_LIVE, key.as_slice())?
        .map(|row| db::unpack(&row))
        .transpose()?;
    recover_complete_coverage(txn, c, t, src, live.as_ref())
}

fn recover_complete_coverage(
    txn: &WriteTransaction,
    c: u32,
    t: u32,
    src: &SourceRow,
    live: Option<&ReadRow>,
) -> Result<CompleteCoverage> {
    let mut coverage = CompleteCoverage::default();
    if let Some(settled) = src.settle_h {
        let prefix = Key::new().u32(c).u32(t);
        let lo = prefix.clone().u64(u64::from(settled) * HOUR_MS);
        let hi = prefix.u64(u64::MAX);
        for item in txn.open_table(ACT_SCAN)?.range(lo.as_slice()..=hi.as_slice())? {
            let (_, row) = item?;
            coverage.observe_read(&db::unpack(row.value())?);
        }
    }
    if let Some(row) = live {
        coverage.observe_read(row);
    }
    Ok(coverage)
}

fn restore_live_coverage(db: &Db<'_>) -> Result<()> {
    let txn = begin(db)?;
    let mut restored = false;
    {
        let live = txn.open_table(ACT_LIVE)?;
        let dictionary = txn.open_table(ACT_DICT_REV)?;
        for item in live.iter()? {
            let (key, value) = item?;
            let Ok(row) = db::unpack::<ReadRow>(value.value()) else {
                continue;
            };
            if !row.complete || row.kind.is_some() {
                continue;
            }
            let Some((computer, tool)) = std::str::from_utf8(key.value())
                .ok()
                .and_then(|key| key.split_once('\0'))
            else {
                continue;
            };
            let (Some(c), Some(t)) = (
                db::lookup_id(&dictionary, K_COMPUTER, computer)?,
                db::lookup_id(&dictionary, K_TOOL, tool)?,
            ) else {
                continue;
            };
            let mut source = read_source(&txn, c, t)?;
            if source.complete_coverage.is_none() {
                let coverage = recover_complete_coverage(&txn, c, t, &source, Some(&row))?;
                if coverage.latest_at != 0 {
                    source.last_complete = source.last_complete.max(Some(coverage.latest_at));
                    source.complete_coverage = Some(coverage);
                    write_source(&txn, c, t, &source)?;
                    restored = true;
                }
            }
        }
    }
    if restored {
        txn.commit()?;
    }
    Ok(())
}

fn closed_through<T: ReadableTable<&'static [u8], ()>>(table: &T) -> Result<Option<u32>> {
    Ok(table.last()?.map(|(k, _)| db::be_u32(k.value(), 0)))
}

pub struct ActivityProjector;

const RECOVERY_EPOCH: &str = "activity_recovery_epoch";

pub fn recovery_epoch(engine: &Engine) -> Result<u64> {
    Ok(engine
        .get_meta(RECOVERY_EPOCH)?
        .and_then(|epoch| epoch.parse().ok())
        .unwrap_or(0))
}

impl Projector for ActivityProjector {
    fn name(&self) -> &'static str {
        "activity"
    }
    fn version(&self) -> u32 {
        ACTIVITY_PROJECTOR_VERSION
    }
    fn reads(&self, _log: LogId) -> bool {
        true
    }
    fn apply(&self, txn: &WriteTransaction, _log: LogId, event: &Event) -> Result<Vec<Finding>> {
        apply_activity_event(txn, event)
    }
    fn apply_replay(
        &self,
        txn: &WriteTransaction,
        log: LogId,
        event: &Event,
        _readings: ReplayReadings,
    ) -> Result<Vec<Finding>> {
        if log == LogId::Readings && event.event_type == "activity.messages" {
            let ev: MsgsEv = serde_json::from_value(msgpack::to_json(&event.payload))?;
            intern(txn, K_COMPUTER, &ev.c)?;
            intern(txn, K_TOOL, &ev.t)?;
            let payload = msgpack::encode(&event.payload)?;
            txn.open_table(ACT_MSG_REPLAY)?
                .insert(event.sequence_id, (event.observed_at_ms, payload.as_slice()))?;
            return Ok(Vec::new());
        }
        apply_activity_event(txn, event)
    }
    fn before_replay(
        &self,
        db: &Db<'_>,
        log: LogId,
        event: &Event,
        flush: &mut dyn FnMut() -> Result<()>,
    ) -> Result<()> {
        if log == LogId::Ledger
            && matches!(event.event_type.as_str(), "activity.messages" | "activity.day_closed")
            && readings_messages_due(db, event.observed_at_ms)?
        {
            flush()?;
            replay_readings_messages(db, event.observed_at_ms)?;
        }
        Ok(())
    }
    fn finish_replay(&self, db: &Db<'_>) -> Result<()> {
        replay_readings_messages(db, u64::MAX)?;
        restore_live_coverage(db)
    }
    fn reset(&self, txn: &WriteTransaction) -> Result<()> {
        txn.delete_table(ACT_LIVE)?;
        self.reset_for_version_change(txn)
    }
    fn reset_for_version_change(&self, txn: &WriteTransaction) -> Result<()> {
        let epoch: u64 = db::get_meta(txn, RECOVERY_EPOCH)?
            .and_then(|epoch| epoch.parse().ok())
            .unwrap_or(0);
        db::set_meta(txn, RECOVERY_EPOCH, &epoch.saturating_add(1).to_string())?;
        for def in [
            ACT_DICT,
            ACT_HOUR,
            ACT_SESSION,
            ACT_COVER,
            ACT_SOURCE,
            ACT_SCAN,
            ACT_BACKFILL,
            ACT_MSG,
        ] {
            txn.delete_table(def)?;
        }
        txn.delete_table(ACT_DICT_REV)?;
        txn.delete_table(ACT_SESSION_BY_LAST)?;
        txn.delete_table(ACT_DAY_CLOSED)?;
        txn.delete_table(ACT_MSG_LOCATION)?;
        txn.delete_table(ACT_MSG_REPLAY)?;
        txn.delete_table(LEGACY_MSG_BY_KEY)?;
        txn.delete_table(LEGACY_MSG_DISPLACED)?;
        for kind in KINDS {
            txn.open_table(db::META)?
                .remove(format!("act_dict_next:{kind}").as_str())?;
        }
        create_tables(txn)
    }
}

fn apply_activity_event(txn: &WriteTransaction, event: &Event) -> Result<Vec<Finding>> {
    match event.event_type.as_str() {
        "activity.cells" => {
            let ev: CellsEv = serde_json::from_value(msgpack::to_json(&event.payload))?;
            project_cells(txn, &ev)?;
        }
        "activity.messages" => {
            let ev: MsgsEv = serde_json::from_value(msgpack::to_json(&event.payload))?;
            project_messages(txn, &ev, MessageSource::Write)?;
        }
        "activity.read" => {
            let ev: ReadEv = serde_json::from_value(msgpack::to_json(&event.payload))?;
            for entry in &ev.reads {
                project_read(txn, entry)?;
            }
        }
        "activity.day_closed" => {
            let ev: DayClosedEv = serde_json::from_value(msgpack::to_json(&event.payload))?;
            project_day_closed(txn, &ev)?;
        }
        "activity.backfill" => {
            let ev: BackfillEv = serde_json::from_value(msgpack::to_json(&event.payload))?;
            let c = intern(txn, K_COMPUTER, &ev.c)?;
            let t = intern(txn, K_TOOL, &ev.t)?;
            put_bytes(
                txn,
                ACT_BACKFILL,
                Key::new().u32(c).u32(t).as_slice(),
                &db::pack(&ev.row)?,
            )?;
        }
        _ => {}
    }
    Ok(Vec::new())
}

fn readings_messages_due(db: &Db<'_>, through_ms: u64) -> Result<bool> {
    let read = db.begin_read()?;
    let pending = read.open_table(ACT_MSG_REPLAY)?;
    Ok(pending
        .first()?
        .is_some_and(|(_, record)| record.value().0 <= through_ms))
}

fn replay_readings_messages(db: &Db<'_>, through_ms: u64) -> Result<()> {
    while readings_messages_due(db, through_ms)? {
        let txn = begin(db)?;
        {
            let mut pending = txn.open_table(ACT_MSG_REPLAY)?;
            for _ in 0..engine::PROJECTOR_BATCH {
                let (sequence, ev) = match pending.first()? {
                    Some((sequence, record)) if record.value().0 <= through_ms => {
                        let ev: MsgsEv = msgpack::from_bytes(record.value().1)?;
                        (sequence.value(), ev)
                    }
                    _ => break,
                };
                project_messages(&txn, &ev, MessageSource::Write)?;
                pending.remove(sequence)?;
            }
        }
        txn.commit()?;
    }
    Ok(())
}

fn cell_from_ev(txn: &WriteTransaction, ev: &CellEv) -> Result<(u32, Cell)> {
    Ok((
        ev.h / 24,
        Cell {
            hour: (ev.h % 24) as u8,
            session: session_bytes(ev.s.as_deref()),
            route: intern(txn, K_ROUTE, &ev.r)?,
            model: intern(txn, K_MODEL, &ev.m)?,
            effort: intern_opt(txn, K_EFFORT, ev.e.as_deref())?,
            account: intern_opt(txn, K_ACCOUNT, ev.a.as_deref())?,
            i: ev.i,
            o: ev.o,
            cw: ev.cw,
            cr: ev.cr,
            reasoning: ev.rs,
            logged: ev.ln,
            cost: ev.cn,
            fallback: ev.fb,
            events: ev.ev,
            quality: ev.q,
        },
    ))
}

fn del_id(txn: &WriteTransaction, ev: &DelEv) -> Result<(u32, CellId)> {
    Ok((
        ev.h / 24,
        (
            (ev.h % 24) as u8,
            session_bytes(ev.s.as_deref()),
            intern(txn, K_ROUTE, &ev.r)?,
            intern(txn, K_MODEL, &ev.m)?,
            intern_opt(txn, K_EFFORT, ev.e.as_deref())?,
            intern_opt(txn, K_ACCOUNT, ev.a.as_deref())?,
        ),
    ))
}

fn project_cells(txn: &WriteTransaction, ev: &CellsEv) -> Result<()> {
    let c = intern(txn, K_COMPUTER, &ev.c)?;
    let t = intern(txn, K_TOOL, &ev.t)?;
    let mut days: BTreeMap<u32, (Vec<CellId>, Vec<Cell>)> = BTreeMap::new();
    for d in &ev.del {
        let (day, id) = del_id(txn, d)?;
        days.entry(day).or_default().0.push(id);
    }
    let mut first: Option<u32> = None;
    let mut last: Option<u32> = None;
    for p in &ev.put {
        let (day, cell) = cell_from_ev(txn, p)?;
        first = Some(first.map_or(p.h, |f| f.min(p.h)));
        last = Some(last.map_or(p.h, |l| l.max(p.h)));
        days.entry(day).or_default().1.push(cell);
    }
    for (day, (dels, puts)) in days {
        let mut cells: BTreeMap<CellId, Cell> = load_day(txn, day, c, t)?.into_iter().map(|x| (x.id(), x)).collect();
        for id in dels {
            cells.remove(&id);
        }
        for cell in puts {
            cells.insert(cell.id(), cell);
        }
        let list: Vec<Cell> = cells.into_values().collect();
        store_day(txn, day, c, t, &list)?;
    }
    if first.is_some() {
        let mut src = read_source(txn, c, t)?;
        src.first_h = match (src.first_h, first) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        src.last_h = match (src.last_h, last) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        write_source(txn, c, t, &src)?;
    }
    for s in &ev.s {
        merge_session(txn, t, s)?;
    }
    for (key, (owner, observed_through)) in &ev.session_owners {
        let key = session_bytes(Some(key));
        if let Some(mut row) = load_session(txn, t, &key)?
            && row.c == c
            && row.l <= *observed_through
        {
            row.c = intern(txn, K_COMPUTER, owner)?;
            put_bytes(txn, ACT_SESSION, session_key(t, &key).as_slice(), &db::pack(&row)?)?;
        }
    }
    for obsolete in &ev.remove_sessions {
        let key = session_bytes(Some(&obsolete.k));
        let expected = session_row(txn, obsolete)?;
        if expected.c == c && load_session(txn, t, &key)?.as_ref() == Some(&expected) {
            txn.open_table(ACT_SESSION)?.remove(session_key(t, &key).as_slice())?;
            txn.open_table(ACT_SESSION_BY_LAST)?.remove(
                Key::new()
                    .u32((expected.l / HOUR_MS) as u32)
                    .u32(t)
                    .bytes(&key)
                    .as_slice(),
            )?;
        }
    }
    Ok(())
}

fn part_row(txn: &WriteTransaction, p: &PartEv) -> Result<PartRow> {
    Ok(PartRow {
        r: intern(txn, K_ROUTE, &p.r)?,
        m: intern(txn, K_MODEL, &p.m)?,
        i: p.i,
        o: p.o,
        cw: p.cw,
        cr: p.cr,
        ln: p.ln,
        cn: p.cn,
        fb: p.fb,
    })
}

fn merged_session(stored: Option<&SessionRow>, incoming: &SessionRow) -> SessionRow {
    let Some(old) = stored else {
        return incoming.clone();
    };
    let mut out = old.clone();
    out.f = old.f.min(incoming.f);
    out.l = old.l.max(incoming.l);
    let rank = |s: &SessionRow| (s.tokens(), s.cost());
    if rank(incoming) > rank(old) || old.c == 0 {
        out.p = incoming.p.clone();
        out.c = incoming.c;
        out.q = incoming.q;
    }
    out.hs = old.hs.clone().max(incoming.hs.clone());
    out.tg = old.tg.clone().max(incoming.tg.clone());
    if incoming.cwk.is_some() && (old.cwk.is_none() || incoming.cwk < old.cwk) {
        out.cwk = incoming.cwk.clone();
        out.cwp = incoming.cwp.clone();
    }
    out
}

fn session_row(txn: &WriteTransaction, s: &SessEv) -> Result<SessionRow> {
    Ok(SessionRow {
        c: intern(txn, K_COMPUTER, &s.c)?,
        hs: s.hs.clone(),
        f: s.f,
        l: s.l,
        p: s.p.iter().map(|p| part_row(txn, p)).collect::<Result<Vec<_>>>()?,
        tg: s.tg.clone(),
        cwk: s.cwk.clone(),
        cwp: s.cwp.clone(),
        q: s.q,
    })
}

fn session_key(t: u32, key: &[u8; 8]) -> Key {
    Key::new().u32(t).bytes(key)
}

fn load_session(txn: &WriteTransaction, t: u32, key: &[u8; 8]) -> Result<Option<SessionRow>> {
    match get_bytes(txn, ACT_SESSION, session_key(t, key).as_slice())? {
        Some(b) => Ok(Some(db::unpack(&b)?)),
        None => Ok(None),
    }
}

fn merge_session(txn: &WriteTransaction, t: u32, s: &SessEv) -> Result<()> {
    let key = session_bytes(Some(&s.k));
    let incoming = session_row(txn, s)?;
    let stored = load_session(txn, t, &key)?;
    let merged = merged_session(stored.as_ref(), &incoming);
    if stored.as_ref() == Some(&merged) {
        return Ok(());
    }
    let mut pairs: Vec<(u32, u32)> = merged.p.iter().map(|p| (p.r, p.m)).collect();
    pairs.sort();
    pairs.dedup();
    let text = format!(
        "{t}|{}",
        pairs
            .iter()
            .map(|(r, m)| format!("{r}:{m}"))
            .collect::<Vec<_>>()
            .join(";")
    );
    let sig = intern(txn, K_SIGNATURE, &text)?;
    let mut entry = Vec::with_capacity(20);
    entry.extend_from_slice(&merged.f.to_be_bytes());
    entry.extend_from_slice(&merged.l.to_be_bytes());
    entry.extend_from_slice(&sig.to_be_bytes());
    let mut index = txn.open_table(ACT_SESSION_BY_LAST)?;
    if let Some(old) = &stored {
        index.remove(Key::new().u32((old.l / HOUR_MS) as u32).u32(t).bytes(&key).as_slice())?;
    }
    index.insert(
        Key::new()
            .u32((merged.l / HOUR_MS) as u32)
            .u32(t)
            .bytes(&key)
            .as_slice(),
        entry.as_slice(),
    )?;
    drop(index);
    put_bytes(txn, ACT_SESSION, session_key(t, &key).as_slice(), &db::pack(&merged)?)
}

fn tells_a_gap(read: &ReadRow) -> bool {
    matches!(
        read.state.as_str(),
        "partial" | "cached" | "scanning" | "unreadable" | "scan_failed"
    )
}

fn computer_answered(read: &ReadRow) -> bool {
    read.computer_answered.unwrap_or(true)
}

fn first_read_at(txn: &WriteTransaction, c: u32, t: u32) -> Result<Option<u64>> {
    let prefix = Key::new().u32(c).u32(t);
    let lo = prefix.clone().u64(0);
    let hi = prefix.u64(u64::MAX);
    for item in txn.open_table(ACT_SCAN)?.range(lo.as_slice()..=hi.as_slice())? {
        let (_, row) = item?;
        let read: ReadRow = db::unpack(row.value())?;
        if read.kind.is_none() {
            return Ok(Some(read.at));
        }
    }
    Ok(None)
}

fn whole_read_note(
    txn: &WriteTransaction,
    c: u32,
    t: u32,
    src: &mut SourceRow,
    entry: &ReadEvEntry,
) -> Result<Option<WholeReadNote>> {
    let read = &entry.read;
    let note = |since: u64, whole: bool| WholeReadNote {
        computer: entry.c.clone(),
        source: entry.t.clone(),
        at: read.at,
        since,
        state: read.state.clone(),
        cause: read.cause.clone(),
        whole,
    };
    if read.complete {
        let Some(late) = src.late.take() else {
            return Ok(None);
        };
        return Ok(late.said.then(|| note(late.since, true)));
    }
    if !tells_a_gap(read) || !computer_answered(read) {
        return Ok(None);
    }
    let Some(mut late) = src.late else {
        let since = match src.last_complete {
            Some(since) => since,
            None => first_read_at(txn, c, t)?.unwrap_or(read.at),
        };
        src.late = Some(LateGap {
            from: read.at,
            since,
            said: false,
        });
        return Ok(None);
    };
    if late.said || read.at < late.from.saturating_add(WHOLE_READ_GAP_MS) {
        return Ok(None);
    }
    late.said = true;
    let since = late.since;
    src.late = Some(late);
    Ok(Some(note(since, false)))
}

fn project_read(txn: &WriteTransaction, entry: &ReadEvEntry) -> Result<()> {
    let c = intern(txn, K_COMPUTER, &entry.c)?;
    let t = intern(txn, K_TOOL, &entry.t)?;
    let r = &entry.read;
    let mut src = read_source(txn, c, t)?;
    let live = r.kind.is_none();
    let newest = live && src.read.as_ref().map(|old| r.at >= old.at).unwrap_or(true);
    if newest {
        if BAD_STATES.contains(&r.state.as_str()) {
            src.bad_since = src.bad_since.or(Some(r.at));
        } else {
            src.bad_since = None;
        }
        src.read = Some(r.clone());
    }
    if r.kind.as_deref() == Some("backfill") && src.backfill_read.as_ref().is_none_or(|old| r.at >= old.at) {
        src.backfill_read = Some(r.clone());
    }
    if r.complete && live {
        src.last_complete = Some(src.last_complete.unwrap_or(0).max(r.at));
        let settle = ((r.at / HOUR_MS) as u32).saturating_sub(SETTLE_HOURS);
        src.settle_h = Some(src.settle_h.unwrap_or(0).max(settle));
    }
    write_source(txn, c, t, &src)?;
    if r.complete
        && let (Some(from), Some(to)) = (r.cover_from_h, r.cover_to_h)
        && from < to
    {
        add_cover(txn, c, t, from, to)?;
    }
    put_bytes(
        txn,
        ACT_SCAN,
        Key::new().u32(c).u32(t).u64(r.at).as_slice(),
        &db::pack(r)?,
    )
}

fn extends_cover(txn: &WriteTransaction, c: u32, t: u32, read: &ReadRow) -> Result<bool> {
    let (Some(from), Some(to)) = (read.cover_from_h, read.cover_to_h) else {
        return Ok(false);
    };
    let prefix = Key::new().u32(c).u32(t);
    let lo = prefix.clone().u32(0);
    let hi = prefix.u32(from);
    let table = txn.open_table(ACT_COVER)?;
    let cover = table.range(lo.as_slice()..=hi.as_slice())?.next_back().transpose()?;
    Ok(cover.is_none_or(|(_, end)| db::be_u32(end.value(), 0) < to))
}

fn add_cover(txn: &WriteTransaction, c: u32, t: u32, from: u32, to: u32) -> Result<()> {
    let prefix = Key::new().u32(c).u32(t);
    let lo = prefix.clone().u32(0);
    let hi = prefix.clone().u32(u32::MAX);
    let mut table = txn.open_table(ACT_COVER)?;
    let (mut start, mut end) = (from, to);
    let mut remove = Vec::new();
    for item in table.range(lo.as_slice()..=hi.as_slice())? {
        let (k, v) = item?;
        let s = db::be_u32(k.value(), 8);
        let e = db::be_u32(v.value(), 0);
        if e < start || s > end {
            continue;
        }
        start = start.min(s);
        end = end.max(e);
        remove.push(k.value().to_vec());
    }
    for k in remove {
        table.remove(k.as_slice())?;
    }
    table.insert(prefix.u32(start).as_slice(), end.to_be_bytes().as_slice())?;
    Ok(())
}

fn msg_from_ev(txn: &WriteTransaction, ev: &MsgEv) -> Result<MsgRec> {
    Ok(MsgRec {
        off: (ev.at % HOUR_MS) as u32,
        key: session_bytes(Some(&ev.k)),
        session: session_bytes(ev.s.as_deref()),
        thread: intern_opt(txn, K_THREAD, ev.th.as_deref())?,
        route: intern(txn, K_MSG_ROUTE, &ev.r)?,
        model: intern(txn, K_MSG_MODEL, &ev.m)?,
        effort: intern_opt(txn, K_MSG_EFFORT, ev.e.as_deref())?,
        account: intern_opt(txn, K_MSG_ACCOUNT, ev.a.as_deref())?,
        i: ev.i,
        o: ev.o,
        cw: ev.cw,
        cr: ev.cr,
        reasoning: ev.rs,
        logged: ev.ln,
        cost: ev.cn,
        fallback: ev.fb,
    })
}

enum MessageSource {
    Write,
    Snapshot,
}

#[derive(Default)]
struct MessageHourChanges {
    clear: bool,
    remove: BTreeSet<[u8; 8]>,
    put: BTreeMap<[u8; 8], MsgRec>,
}

impl MessageHourChanges {
    fn merge(mut self, mut held: Vec<MsgRec>) -> Vec<MsgRec> {
        if !held.is_empty() {
            held.reverse();
            let mut seen = HashSet::with_capacity(held.len());
            held.retain_mut(|message| {
                if self.remove.contains(&message.key) || !seen.insert(message.key) {
                    return false;
                }
                if let Some(updated) = self.put.remove(&message.key) {
                    *message = updated;
                }
                true
            });
        }
        held.reserve_exact(self.put.len());
        held.extend(self.put.into_values());
        held
    }
}

fn project_messages(txn: &WriteTransaction, ev: &MsgsEv, source: MessageSource) -> Result<()> {
    let c = intern(txn, K_COMPUTER, &ev.c)?;
    let t = intern(txn, K_TOOL, &ev.t)?;
    let mut locations = txn.open_table(ACT_MSG_LOCATION)?;
    let is_write = matches!(source, MessageSource::Write);
    let mut hours: BTreeMap<u32, MessageHourChanges> = BTreeMap::new();
    for &h in ev.clear.iter().filter(|_| is_write) {
        let changes = hours.entry(h).or_default();
        if changes.clear {
            continue;
        }
        changes.clear = true;
        for rec in load_msgs(txn, h / 24, c, t, (h % 24) as u8)? {
            locations.remove(msg_identity(c, t, &rec.key).as_slice())?;
        }
    }
    for p in &ev.put {
        let h = (p.at / HOUR_MS) as u32;
        let rec = msg_from_ev(txn, p)?;
        let identity = msg_identity(c, t, &rec.key);
        let previous = locations.get(identity.as_slice())?.map(|location| location.value());
        if !is_write && previous.is_some_and(|(_, written)| written) {
            continue;
        }
        if let Some((previous_hour, _)) = previous
            && previous_hour != h
        {
            let changes = hours.entry(previous_hour).or_default();
            changes.put.remove(&rec.key);
            changes.remove.insert(rec.key);
        }
        if previous != Some((h, is_write)) {
            locations.insert(identity.as_slice(), (h, is_write))?;
        }
        hours.entry(h).or_default().put.insert(rec.key, rec);
    }
    for (h, changes) in hours {
        let (day, hour) = (h / 24, (h % 24) as u8);
        let held = if changes.clear {
            Vec::new()
        } else {
            load_msgs(txn, day, c, t, hour)?
        };
        store_msgs(txn, day, c, t, hour, &changes.merge(held))?;
    }
    Ok(())
}

fn project_day_closed(txn: &WriteTransaction, ev: &DayClosedEv) -> Result<()> {
    if ev.part == 0 {
        let lo = Key::new().u32(ev.day);
        let hi = Key::new().u32(ev.day).u32(u32::MAX).u32(u32::MAX);
        let mut keys = Vec::new();
        {
            let table = txn.open_table(ACT_HOUR)?;
            for item in table.range(lo.as_slice()..=hi.as_slice())? {
                keys.push(item?.0.value().to_vec());
            }
        }
        let mut table = txn.open_table(ACT_HOUR)?;
        for k in keys {
            table.remove(k.as_slice())?;
        }
        drop(table);
        txn.open_table(ACT_DAY_CLOSED)?
            .insert(Key::new().u32(ev.day).as_slice(), ())?;
    }
    for src in &ev.src {
        project_cells(txn, src)?;
    }
    for msgs in &ev.msgs {
        project_messages(txn, msgs, MessageSource::Snapshot)?;
    }
    Ok(())
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IngestResult {
    pub accepted: usize,
    pub refused: Vec<Json>,
    #[serde(skip)]
    pub skipped_cell_hours: BTreeMap<usize, Vec<u32>>,
    #[serde(skip)]
    pub skipped_observed_at_ms: BTreeMap<usize, u64>,
    pub put: usize,
    pub deleted: usize,
    pub sessions: usize,
    pub messages: usize,
    pub events: usize,
    pub reads_logged: usize,
    pub late: Vec<WholeReadNote>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct WholeReadNote {
    pub computer: String,
    pub source: String,
    pub at: u64,
    pub since: u64,
    pub state: String,
    pub cause: Option<String>,
    pub whole: bool,
}

impl IngestResult {
    pub fn refused_indices(&self) -> HashSet<usize> {
        self.refused
            .iter()
            .filter_map(|refusal| refusal["index"].as_u64().map(|index| index as usize))
            .collect()
    }
}

struct Prepared<'a> {
    checked: contract::Checked<'a>,
    verified_grok_window: bool,
    hours: BTreeMap<u32, Vec<CellEv>>,
    msgs: BTreeMap<u32, Vec<MsgEv>>,
    same: BTreeSet<u32>,
}

fn nano_opt(v: Option<f64>) -> Option<u64> {
    v.map(contract::nano)
}

fn prepare(report: &Report, message_hours: Option<std::ops::RangeInclusive<u32>>) -> Result<Prepared<'_>> {
    let checked = report.check()?;
    type Identity<'a> = (Option<&'a str>, &'a str, &'a str, Option<&'a str>, Option<&'a str>);
    let mut hours: BTreeMap<u32, BTreeMap<Identity<'_>, CellEv>> = BTreeMap::new();
    for ((cell, hour_ms), quality) in report
        .cells
        .iter()
        .zip(checked.cell_hours.iter())
        .zip(checked.cell_quality.iter())
    {
        let Some(hour_ms) = hour_ms else { continue };
        let tokens = cell.input_tokens + cell.output_tokens + cell.cache_creation_tokens + cell.cache_read_tokens;
        let cost = cell.cost_usd.unwrap_or(0.0) + cell.logged_cost_usd.unwrap_or(0.0);
        if tokens == 0 && cost == 0.0 {
            continue;
        }
        let h = (hour_ms / HOUR_MS) as u32;
        let ev = CellEv {
            h,
            s: cell.session_key.clone(),
            r: cell.route.clone(),
            m: cell.model_raw.clone(),
            e: cell.effort.clone(),
            a: cell.account_key.clone(),
            i: cell.input_tokens,
            o: cell.output_tokens,
            cw: cell.cache_creation_tokens,
            cr: cell.cache_read_tokens,
            rs: cell.reasoning_output_tokens,
            ln: nano_opt(cell.logged_cost_usd),
            cn: nano_opt(cell.cost_usd),
            fb: nano_opt(cell.fallback_cost_usd),
            ev: cell.events,
            q: *quality,
        };
        let id = (
            cell.session_key.as_deref(),
            cell.route.as_str(),
            cell.model_raw.as_str(),
            cell.effort.as_deref(),
            cell.account_key.as_deref(),
        );
        let slot = hours.entry(h).or_default();
        match slot.get_mut(&id) {
            Some(existing) => {
                let sum = |a: Option<u64>, b: Option<u64>| match (a, b) {
                    (Some(x), Some(y)) => Some(x + y),
                    _ => None,
                };
                existing.i += ev.i;
                existing.o += ev.o;
                existing.cw += ev.cw;
                existing.cr += ev.cr;
                existing.rs = sum(existing.rs, ev.rs);
                existing.ln = match (existing.ln, ev.ln) {
                    (None, None) => None,
                    (a, b) => Some(a.unwrap_or(0) + b.unwrap_or(0)),
                };
                existing.cn = sum(existing.cn, ev.cn);
                existing.fb = sum(existing.fb, ev.fb);
                existing.ev = sum(existing.ev, ev.ev);
                existing.q |= ev.q;
            }
            None => {
                slot.insert(id, ev);
            }
        }
    }
    let selected = select_messages(&checked, |hour| {
        message_hours.as_ref().is_none_or(|hours| hours.contains(&hour))
    });
    let msgs = prepare_messages(&checked, selected.into_values());
    Ok(Prepared {
        verified_grok_window: false,
        checked,
        hours: hours.into_iter().map(|(h, m)| (h, m.into_values().collect())).collect(),
        msgs,
        same: report.same_days.iter().copied().collect(),
    })
}

fn select_messages<'a>(
    checked: &contract::Checked<'a>,
    include_hour: impl Fn(u32) -> bool,
) -> BTreeMap<&'a str, (usize, u64)> {
    let mut selected = BTreeMap::new();
    for (index, (message, at)) in checked.report.messages.iter().zip(&checked.message_ats).enumerate() {
        if let Some(at) = at
            && include_hour((at / HOUR_MS) as u32)
        {
            selected.insert(message.key.as_str(), (index, *at));
        }
    }
    selected
}

fn prepare_messages(
    checked: &contract::Checked<'_>,
    selected: impl Iterator<Item = (usize, u64)>,
) -> BTreeMap<u32, Vec<MsgEv>> {
    let mut msgs: BTreeMap<u32, Vec<MsgEv>> = BTreeMap::new();
    for (index, at) in selected {
        msgs.entry((at / HOUR_MS) as u32)
            .or_default()
            .push(message_event(&checked.report.messages[index], at));
    }
    msgs
}

fn message_event(message: &contract::Message, at: u64) -> MsgEv {
    MsgEv {
        at,
        k: message.key.clone(),
        s: message.session_key.clone(),
        th: message.thread.clone(),
        r: message.route.clone(),
        m: message.model_raw.clone(),
        e: message.effort.clone(),
        a: message.account_key.clone(),
        i: message.input_tokens,
        o: message.output_tokens,
        cw: message.cache_creation_tokens,
        cr: message.cache_read_tokens,
        rs: message.reasoning_output_tokens,
        ln: nano_opt(message.logged_cost_usd),
        cn: nano_opt(message.cost_usd),
        fb: nano_opt(message.fallback_cost_usd),
    }
}

fn sess_ev(s: &contract::Session, computer: &str, (f, l): (u64, u64)) -> SessEv {
    SessEv {
        k: s.session_key.clone(),
        hs: s.session_hash.clone(),
        c: computer.to_string(),
        f,
        l,
        p: s.parts
            .iter()
            .map(|p| PartEv {
                r: p.route.clone(),
                m: p.model_raw.clone(),
                i: p.input_tokens,
                o: p.output_tokens,
                cw: p.cache_creation_tokens,
                cr: p.cache_read_tokens,
                ln: nano_opt(p.logged_cost_usd),
                cn: nano_opt(p.cost_usd),
                fb: nano_opt(p.fallback_cost_usd),
            })
            .collect(),
        tg: s.target.clone(),
        cwk: s.cwd.as_ref().map(|c| c.key.clone()),
        cwp: s.cwd.as_ref().map(|c| c.path.clone()),
        q: s.quality_bits().unwrap_or(0),
    }
}

fn ev_from_cell(names: &mut dyn FnMut(u8, u32) -> Result<Option<String>>, day: u32, c: &Cell) -> Result<CellEv> {
    Ok(CellEv {
        h: day * 24 + c.hour as u32,
        s: session_hex(&c.session),
        r: names(K_ROUTE, c.route)?.unwrap_or_default(),
        m: names(K_MODEL, c.model)?.unwrap_or_default(),
        e: if c.effort == 0 {
            None
        } else {
            names(K_EFFORT, c.effort)?
        },
        a: if c.account == 0 {
            None
        } else {
            names(K_ACCOUNT, c.account)?
        },
        i: c.i,
        o: c.o,
        cw: c.cw,
        cr: c.cr,
        rs: c.reasoning,
        ln: c.logged,
        cn: c.cost,
        fb: c.fallback,
        ev: c.events,
        q: c.quality,
    })
}

fn hex8(b: &[u8; 8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn ev_from_msg(
    names: &mut dyn FnMut(u8, u32) -> Result<Option<String>>,
    day: u32,
    hour: u8,
    m: &MsgRec,
) -> Result<MsgEv> {
    Ok(MsgEv {
        at: day as u64 * DAY_MS + hour as u64 * HOUR_MS + m.off as u64,
        k: hex8(&m.key),
        s: session_hex(&m.session),
        th: if m.thread == 0 {
            None
        } else {
            names(K_THREAD, m.thread)?
        },
        r: names(K_MSG_ROUTE, m.route)?.unwrap_or_default(),
        m: names(K_MSG_MODEL, m.model)?.unwrap_or_default(),
        e: if m.effort == 0 {
            None
        } else {
            names(K_MSG_EFFORT, m.effort)?
        },
        a: if m.account == 0 {
            None
        } else {
            names(K_MSG_ACCOUNT, m.account)?
        },
        i: m.i,
        o: m.o,
        cw: m.cw,
        cr: m.cr,
        rs: m.reasoning,
        ln: m.logged,
        cn: m.cost,
        fb: m.fallback,
    })
}

fn dict_text(txn: &WriteTransaction, kind: u8, id: u32) -> Result<Option<String>> {
    if id == 0 && kind != K_ROUTE {
        return Ok(None);
    }
    let table = txn.open_table(ACT_DICT)?;
    let text = table
        .get(Key::new().u8(kind).u32(id).as_slice())?
        .map(|v| String::from_utf8_lossy(v.value()).into_owned());
    Ok(text)
}

struct ReportChanges {
    puts: Vec<CellEv>,
    deletions: Vec<DelEv>,
    sessions: Vec<SessEv>,
    skipped_hours: Vec<u32>,
    skipped_observed_at: u64,
}

fn decide<'a>(
    txn: &WriteTransaction,
    p: &Prepared<'a>,
    wanted: &dyn Fn(u32) -> bool,
    observations: &mut BTreeMap<(&'a str, &'a str), CompleteCoverage>,
) -> Result<ReportChanges> {
    let r = p.checked.report;
    let kind = p.checked.kind;
    let live = kind == "live";
    let c = intern(txn, K_COMPUTER, &r.computer)?;
    let t = intern(txn, K_TOOL, &r.tool)?;
    let src = read_source(txn, c, t)?;
    let read_at = p.checked.read_at_ms;
    let read_h = (read_at / HOUR_MS) as u32;
    let cover_from = p
        .checked
        .cover_from_ms
        .filter(|_| live && (r.complete || p.verified_grok_window))
        .map(|m| (m / HOUR_MS) as u32);
    let prior = match cover_from.map(|_| observations.entry((&r.computer, &r.tool))) {
        Some(std::collections::btree_map::Entry::Occupied(entry)) => Some(entry.into_mut()),
        Some(std::collections::btree_map::Entry::Vacant(entry)) => {
            Some(entry.insert(complete_coverage(txn, c, t, &src, r)?))
        }
        None => None,
    };
    let settle = src.settle_h.max(prior.as_deref().map(CompleteCoverage::settled_hour));
    let newest_read_at = if cover_from.is_some() {
        let live_at = get_bytes(txn, ACT_LIVE, live_read_key(&r.computer, &r.tool).as_slice())?
            .map(|row| db::unpack::<ReadRow>(&row))
            .transpose()?
            .map(|row| row.at);
        [
            src.last_complete,
            src.read.as_ref().map(|row| row.at),
            live_at,
            prior.as_deref().map(|coverage| coverage.latest_at).filter(|at| *at > 0),
        ]
        .into_iter()
        .flatten()
        .max()
    } else {
        None
    };
    let stale = newest_read_at.is_some_and(|at| at > read_at);
    let replace_span = cover_from.map(|from| (from.max(settle.unwrap_or(0)), read_h));
    let mut days: BTreeSet<u32> = p.hours.keys().map(|h| h / 24).collect();
    if let Some((a, b)) = replace_span {
        for d in a / 24..=b / 24 {
            days.insert(d);
        }
    }
    days.retain(|d| wanted(*d) && !p.same.contains(d));
    let mut puts = Vec::new();
    let mut dels = Vec::new();
    let mut skipped_hours = Vec::new();
    let mut skipped_observed_at = 0u64;
    for day in days {
        let stored = load_day(txn, day, c, t)?;
        let mut by_hour: BTreeMap<u8, Vec<Cell>> = BTreeMap::new();
        for cell in stored {
            by_hour.entry(cell.hour).or_default().push(cell);
        }
        let mut hours: BTreeSet<u32> = (day * 24..day * 24 + 24).filter(|h| p.hours.contains_key(h)).collect();
        if let Some((a, b)) = replace_span {
            for hour in by_hour.keys() {
                let h = day * 24 + *hour as u32;
                if h >= a && h <= b {
                    hours.insert(h);
                }
            }
        }
        for h in hours {
            if live && settle.map(|s| h < s).unwrap_or(false) {
                continue;
            }
            if let Some(at) = prior
                .as_ref()
                .and_then(|coverage| coverage.observed_at_by_hour.get(&h))
                .filter(|at| **at > read_at)
            {
                skipped_observed_at = skipped_observed_at.max(*at);
                skipped_hours.push(h);
                continue;
            }
            let incoming: Vec<Cell> = match p.hours.get(&h) {
                Some(list) => list
                    .iter()
                    .map(|e| cell_from_ev(txn, e).map(|x| x.1))
                    .collect::<Result<_>>()?,
                None => Vec::new(),
            };
            let current = by_hour.remove(&((h % 24) as u8)).unwrap_or_default();
            let in_replace_span = replace_span.map(|(a, b)| h >= a && h <= b).unwrap_or(false);
            let replace = in_replace_span && !stale;
            if !replace {
                let tokens = |cells: &[Cell]| cells.iter().map(Cell::tokens).sum::<u64>();
                let tied = |cells: &[Cell]| cells.iter().filter(|x| x.session != NO_SESSION).count();
                let (a, b) = (tokens(&incoming), tokens(&current));
                if !(a > b || (a == b && a > 0 && tied(&incoming) > tied(&current))) {
                    if stale && in_replace_span {
                        skipped_observed_at = skipped_observed_at.max(newest_read_at.unwrap_or(0));
                        skipped_hours.push(h);
                    }
                    continue;
                }
            }
            let now: BTreeMap<CellId, &Cell> = incoming.iter().map(|x| (x.id(), x)).collect();
            let was: BTreeMap<CellId, &Cell> = current.iter().map(|x| (x.id(), x)).collect();
            let mut text = |kind: u8, id: u32| dict_text(txn, kind, id);
            for (id, cell) in &was {
                if !now.contains_key(id) {
                    let ev = ev_from_cell(&mut text, day, cell)?;
                    dels.push(DelEv {
                        h: ev.h,
                        s: ev.s,
                        r: ev.r,
                        m: ev.m,
                        e: ev.e,
                        a: ev.a,
                    });
                }
            }
            for (id, cell) in &now {
                if was.get(id) != Some(cell) {
                    puts.push(ev_from_cell(&mut text, day, cell)?);
                }
            }
        }
    }
    if r.complete
        && let (Some(coverage), Some(from)) = (prior, cover_from)
    {
        coverage.observe(from, read_h, read_at);
    }
    let mut sessions = Vec::new();
    for (s, span) in r.sessions.iter().zip(p.checked.session_spans.iter()) {
        let Some(span) = span else { continue };
        let ev = sess_ev(s, &r.computer, *span);
        if !wanted((ev.l / DAY_MS) as u32) {
            continue;
        }
        let key = session_bytes(Some(&ev.k));
        let stored = load_session(txn, t, &key)?;
        let incoming = session_row(txn, &ev)?;
        if stored.as_ref() != Some(&merged_session(stored.as_ref(), &incoming)) {
            sessions.push(ev);
        }
    }
    Ok(ReportChanges {
        puts,
        deletions: dels,
        sessions,
        skipped_hours,
        skipped_observed_at,
    })
}

#[derive(Default)]
struct SessionCorrections {
    owners: BTreeMap<String, (String, u64)>,
    obsolete: Vec<SessEv>,
}

fn push_cells(
    batch: &mut engine::Batch<'_>,
    c: &str,
    t: &str,
    puts: Vec<CellEv>,
    dels: Vec<DelEv>,
    sessions: Vec<SessEv>,
    corrections: SessionCorrections,
) -> Result<usize> {
    let mut events = 0;
    let mut puts = puts.into_iter().peekable();
    let mut dels = dels.into_iter().peekable();
    let mut sessions = sessions.into_iter().peekable();
    let mut session_owners = corrections.owners.into_iter().peekable();
    let mut obsolete = corrections.obsolete.into_iter().peekable();
    while puts.peek().is_some()
        || dels.peek().is_some()
        || sessions.peek().is_some()
        || session_owners.peek().is_some()
        || obsolete.peek().is_some()
    {
        let ev = CellsEv {
            c: c.to_string(),
            t: t.to_string(),
            del: dels.by_ref().take(CELLS_PER_EVENT).collect(),
            put: puts.by_ref().take(CELLS_PER_EVENT).collect(),
            s: sessions.by_ref().take(SESSIONS_PER_EVENT).collect(),
            session_owners: session_owners.by_ref().take(SESSIONS_PER_EVENT).collect(),
            remove_sessions: obsolete.by_ref().take(SESSIONS_PER_EVENT).collect(),
        };
        let mut event = Event::new(
            "activity.cells",
            now_ms(),
            msgpack::from_json(&serde_json::to_value(&ev)?)?,
        );
        event.source_at_ms = ev.put.iter().map(|x| x.h as u64 * HOUR_MS).min();
        if t == "grok" {
            batch.push_compact(event)?;
        } else {
            batch.push(event)?;
        }
        events += 1;
    }
    Ok(events)
}

fn decide_messages(txn: &WriteTransaction, report: &Report, msgs: &BTreeMap<u32, Vec<MsgEv>>) -> Result<Vec<MsgEv>> {
    let c = intern(txn, K_COMPUTER, &report.computer)?;
    let t = intern(txn, K_TOOL, &report.tool)?;
    let mut puts = Vec::new();
    for (h, list) in msgs {
        let (day, hour) = (h / 24, (h % 24) as u8);
        let stored: BTreeMap<[u8; 8], MsgRec> = load_msgs(txn, day, c, t, hour)?
            .into_iter()
            .map(|m| (m.key, m))
            .collect();
        for ev in list {
            let rec = msg_from_ev(txn, ev)?;
            if stored.get(&rec.key) != Some(&rec) {
                puts.push(ev.clone());
            }
        }
    }
    Ok(puts)
}

fn push_messages(batch: &mut engine::Batch<'_>, c: &str, t: &str, puts: Vec<MsgEv>, clear: Vec<u32>) -> Result<usize> {
    let mut events = 0;
    let mut puts = puts.into_iter().peekable();
    let mut clear = clear.into_iter().peekable();
    while puts.peek().is_some() || clear.peek().is_some() {
        let ev = MsgsEv {
            c: c.to_string(),
            t: t.to_string(),
            put: if clear.peek().is_some() {
                Vec::new()
            } else {
                puts.by_ref().take(MSGS_PER_EVENT).collect()
            },
            clear: clear.by_ref().take(MSGS_PER_EVENT).collect(),
        };
        push_message_event(batch, ev)?;
        events += 1;
    }
    Ok(events)
}

fn push_message_event(batch: &mut engine::Batch<'_>, message_batch: MsgsEv) -> Result<()> {
    let mut event = Event::new(
        "activity.messages",
        now_ms(),
        msgpack::from_json(&serde_json::to_value(&message_batch)?)?,
    );
    event.source_at_ms = message_batch.put.iter().map(|x| x.at).min();
    if message_batch.t == "grok" {
        batch.push_compact(event)?;
    } else {
        batch.push(event)?;
    }
    Ok(())
}

fn push_scanner_messages(
    batch: &mut engine::Batch<'_>,
    report: &Report,
    (computer, tool): (u32, u32),
    selected: &BTreeMap<&str, (usize, u64)>,
) -> Result<()> {
    let mut hours = BTreeMap::<u32, Vec<(usize, u64)>>::new();
    for &(index, at) in selected.values() {
        hours.entry((at / HOUR_MS) as u32).or_default().push((index, at));
    }
    let mut put = Vec::with_capacity(MSGS_PER_EVENT.min(selected.len()));
    let flush = |batch: &mut engine::Batch<'_>, put| {
        push_message_event(
            batch,
            MsgsEv {
                c: report.computer.clone(),
                t: report.tool.clone(),
                put,
                clear: Vec::new(),
            },
        )
    };
    for (hour, mut list) in hours {
        let stored = load_msgs(batch.txn, hour / 24, computer, tool, (hour % 24) as u8)?;
        if !stored.is_empty() {
            let mut writes = 0;
            for read in 0..list.len() {
                let (index, at) = list[read];
                let incoming = msg_from_ev(batch.txn, &message_event(&report.messages[index], at))?;
                if stored
                    .binary_search_by_key(&message_position(&incoming), message_position)
                    .ok()
                    .is_none_or(|found| stored[found] != incoming)
                {
                    list[writes] = (index, at);
                    writes += 1;
                }
            }
            list.truncate(writes);
        }
        drop(stored);
        for (index, at) in list {
            put.push(message_event(&report.messages[index], at));
            if put.len() == MSGS_PER_EVENT {
                flush(batch, std::mem::replace(&mut put, Vec::with_capacity(MSGS_PER_EVENT)))?;
            }
        }
    }
    if !put.is_empty() {
        flush(batch, put)?;
    }
    Ok(())
}

fn ingest_prepared_messages(engine: &Engine, prepared: &[(usize, Prepared<'_>)]) -> Result<(usize, usize)> {
    if prepared.iter().all(|(_, p)| p.msgs.is_empty()) {
        return Ok((0, 0));
    }
    engine.commit(LogId::Ledger, |batch| {
        let (mut messages, mut events) = (0, 0);
        for (_, p) in prepared.iter().filter(|(_, p)| !p.msgs.is_empty()) {
            let r = p.checked.report;
            let puts = decide_messages(batch.txn, r, &p.msgs)?;
            messages += puts.len();
            events += push_messages(batch, &r.computer, &r.tool, puts, Vec::new())?;
        }
        Ok((messages, events))
    })
}

#[derive(Clone, Copy)]
struct MessagePlace {
    key: [u8; 8],
    at: Option<u64>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Published {
    pub entries: Vec<usize>,
    pub refused_without_usage: usize,
}

struct MessageDecision {
    wins: Vec<bool>,
    published: Published,
}

pub struct PendingMessages<'r> {
    checked: contract::Checked<'r>,
    now_ms: u64,
    places: Vec<MessagePlace>,
}

impl<'r> PendingMessages<'r> {
    pub fn new(read: &'r Report) -> Result<Self> {
        Self::at(read, now_ms())
    }

    pub fn at(read: &'r Report, now_ms: u64) -> Result<Self> {
        Ok(Self {
            checked: read.check_at(now_ms)?,
            now_ms,
            places: Vec::new(),
        })
    }

    pub fn place(&mut self, key: &str, at: &str) -> Result<()> {
        if !contract::hex16_ok(key) {
            fail!("invalid", "a message names a malformed key");
        }
        let at = self.checked.clock.message_at(at)?;
        self.places.push(MessagePlace {
            key: session_bytes(Some(key)),
            at,
        });
        Ok(())
    }

    pub fn publish(
        self,
        engine: &Engine,
        window: usize,
        mut bodies: impl FnMut(Range<usize>) -> Result<Vec<contract::Message>>,
    ) -> Result<Published> {
        if self.places.is_empty() {
            return Ok(Published {
                entries: Vec::new(),
                refused_without_usage: 0,
            });
        }
        let decision = engine.commit(LogId::Ledger, |batch| self.decide(batch.txn))?;
        for (start, wins) in (0..).step_by(window.max(1)).zip(decision.wins.chunks(window.max(1))) {
            let report = Report {
                messages: bodies(start..start + wins.len())?,
                ..self.checked.report.clone()
            };
            let checked = report.check_at(self.now_ms)?;
            let places = &self.places[start..start + wins.len()];
            if checked.message_ats.iter().ne(places.iter().map(|place| &place.at)) {
                fail!("invalid", "the pending messages are not the ones that were decided on");
            }
            let selected: BTreeMap<&str, (usize, u64)> = report
                .messages
                .iter()
                .zip(places)
                .zip(wins)
                .enumerate()
                .filter_map(|(index, ((message, place), wins))| {
                    let at = place.at.filter(|_| *wins)?;
                    Some((message.key.as_str(), (index, at)))
                })
                .collect();
            engine.commit(LogId::Ledger, |batch| {
                let computer = intern(batch.txn, K_COMPUTER, &report.computer)?;
                let tool = intern(batch.txn, K_TOOL, &report.tool)?;
                push_scanner_messages(batch, &report, (computer, tool), &selected)
            })?;
        }
        Ok(decision.published)
    }

    fn decide(&self, txn: &WriteTransaction) -> Result<MessageDecision> {
        let (checked, report) = (&self.checked, self.checked.report);
        let c = intern(txn, K_COMPUTER, &report.computer)?;
        let t = intern(txn, K_TOOL, &report.tool)?;
        let src = read_source(txn, c, t)?;
        let settle_h = src.settle_h;
        let read_h = (checked.read_at_ms / HOUR_MS) as u32;
        let live_window_start_h = (checked.read_at_ms.saturating_sub(31 * DAY_MS) / HOUR_MS) as u32;
        let covered = if report.complete {
            checked.cover_from_ms.map(|from| ((from / HOUR_MS) as u32, read_h))
        } else {
            None
        };
        let observed = match covered {
            Some(_) => complete_coverage(txn, c, t, &src, report)?.observed_at_by_hour,
            None => BTreeMap::new(),
        };
        let observed_later = |h: u32| observed.get(&h).is_some_and(|at| *at > checked.read_at_ms);
        let mut days: BTreeMap<u32, u32> = BTreeMap::new();
        let mut winners: HashMap<[u8; 8], usize> = HashMap::new();
        for (index, place) in self.places.iter().enumerate() {
            let Some(at) = place.at else { continue };
            let h = (at / HOUR_MS) as u32;
            let hours = match days.entry(h / 24) {
                std::collections::btree_map::Entry::Occupied(day) => *day.get(),
                std::collections::btree_map::Entry::Vacant(day) => *day.insert(
                    load_day(txn, h / 24, c, t)?
                        .into_iter()
                        .fold(0, |mask, cell| mask | (1 << cell.hour)),
                ),
            };
            if hours & (1 << (h % 24)) != 0 {
                winners.insert(place.key, index);
            }
        }
        let mut decision = MessageDecision {
            wins: Vec::with_capacity(self.places.len()),
            published: Published {
                entries: Vec::new(),
                refused_without_usage: 0,
            },
        };
        for (index, place) in self.places.iter().enumerate() {
            let winner = winners.get(&place.key).copied();
            decision.wins.push(winner == Some(index));
            let Some(at) = place.at else { continue };
            let h = (at / HOUR_MS) as u32;
            if winner.is_some_and(|winner| index <= winner)
                || settle_h.is_some_and(|settle| h < settle)
                || h < live_window_start_h
                || covered.is_some_and(|(from, to)| h >= from && h <= to && !observed_later(h))
            {
                decision.published.entries.push(index);
                decision.published.refused_without_usage += usize::from(winner.is_none());
            }
        }
        Ok(decision)
    }
}

fn counts_row(c: &contract::Counts) -> CountsRow {
    CountsRow {
        roots: c.roots,
        found: c.files_found,
        read: c.files_read,
        failed: c.files_failed,
        newest_ms: c.newest_mtime.as_ref().and_then(contract::Mtime::ms),
        future_dated: c.future_dated.filter(|n| *n > 0),
        unusable_messages: c.unusable_messages.filter(|n| *n > 0),
        messages_without_usage: None,
        unmeasured_files: c.unmeasured_files.filter(|n| *n > 0),
        unread_usage: c.unread_usage.filter(|on| *on),
        estimated_clock: c.estimated_clock.filter(|on| *on),
        unreadable_records: c.unreadable_records.filter(|n| *n > 0),
        freshness: c.freshness.clone(),
    }
}

fn read_row(p: &Prepared<'_>) -> ReadRow {
    let r = p.checked.report;
    let read_h = (p.checked.read_at_ms / HOUR_MS) as u32;
    let (cover_from_h, cover_to_h) = if r.complete {
        let from = if p.checked.kind == "live" {
            p.checked.cover_from_ms.map(|m| (m / HOUR_MS) as u32)
        } else {
            p.hours
                .keys()
                .next()
                .copied()
                .or(p.checked.cover_from_ms.map(|m| (m / HOUR_MS) as u32))
        };
        (from, from.map(|_| read_h + 1))
    } else {
        (None, None)
    };
    ReadRow {
        at: p.checked.read_at_ms,
        state: r.state.clone(),
        cause: r.cause.clone(),
        computer_answered: r.computer_answered,
        complete: r.complete,
        cover_from_h,
        cover_to_h,
        counts: match (r.counts.as_ref().map(counts_row), p.checked.future_dated) {
            (counts, 0) => counts,
            (counts, n) => Some(CountsRow {
                future_dated: Some(n),
                ..counts.unwrap_or_default()
            }),
        },
        roots: r
            .roots
            .iter()
            .map(|x| RootRow {
                root: x.root.clone(),
                origin: x.origin.clone(),
                state: x.state.clone(),
                cause: x.cause.clone(),
                counts: x.counts.as_ref().map(counts_row),
            })
            .collect(),
        kind: if p.checked.kind == "live" {
            None
        } else {
            Some(p.checked.kind.to_string())
        },
    }
}

fn mixed_live_read(entry: &ReadEvEntry) -> bool {
    entry.read.kind.is_none()
        && entry
            .read
            .counts
            .as_ref()
            .and_then(|c| c.unreadable_records)
            .is_some_and(|count| count > 0)
        && matches!(entry.read.state.as_str(), "partial" | "cached" | "scanning")
}

fn retains_cells(txn: &WriteTransaction, computer: &str, tool: &str) -> Result<bool> {
    let c = intern(txn, K_COMPUTER, computer)?;
    let t = intern(txn, K_TOOL, tool)?;
    let src = read_source(txn, c, t)?;
    let (Some(first), Some(last)) = (src.first_h, src.last_h) else {
        return Ok(false);
    };
    for day in first / 24..=last / 24 {
        if !load_day(txn, day, c, t)?.is_empty() {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn ingest(engine: &Engine, reports: &[Report]) -> Result<IngestResult> {
    ingest_reports(engine, reports, false)
}

pub fn ingest_scanner_reports(engine: &Engine, reports: &[Report]) -> Result<IngestResult> {
    ingest_reports(engine, reports, true)
}

fn ingest_reports(engine: &Engine, reports: &[Report], verified_scanner: bool) -> Result<IngestResult> {
    let mut result = IngestResult::default();
    let mut prepared = Vec::new();
    for (index, report) in reports.iter().enumerate() {
        match prepare(report, None) {
            Ok(mut p) => {
                p.verified_grok_window = verified_scanner && report.tool == "grok" && report.cover_from.is_some();
                prepared.push((index, p));
            }
            Err(e) => result
                .refused
                .push(json!({ "index": index, "code": e.code, "message": e.message })),
        }
    }
    result.accepted = prepared.len();
    if prepared.is_empty() {
        return Ok(result);
    }
    let mut touched = vec![false; prepared.len()];
    let mut closed: Option<u32> = None;
    let mut observations = BTreeMap::new();
    let mut logs = engine.lock_logs()?;
    for log in [LogId::Readings, LogId::Ledger] {
        observations.clear();
        let (put, del, sess, events) = engine.commit_locked(&mut logs, log, |batch| {
            if log == LogId::Readings {
                closed = closed_through(&batch.txn.open_table(ACT_DAY_CLOSED)?)?;
            }
            let ct = closed;
            let wanted = move |d: u32| match (log, ct) {
                (LogId::Readings, Some(c)) => d > c,
                (LogId::Readings, None) => true,
                (LogId::Ledger, Some(c)) => d <= c,
                (LogId::Ledger, None) => false,
            };
            let (mut put, mut del, mut sess, mut events) = (0, 0, 0, 0);
            for (accepted_index, (report_index, p)) in prepared.iter().enumerate() {
                let changes = decide(batch.txn, p, &wanted, &mut observations)?;
                if !changes.puts.is_empty() || !changes.deletions.is_empty() {
                    touched[accepted_index] = true;
                }
                if !changes.skipped_hours.is_empty() {
                    result
                        .skipped_cell_hours
                        .entry(*report_index)
                        .or_default()
                        .extend(changes.skipped_hours);
                    let observed = result.skipped_observed_at_ms.entry(*report_index).or_default();
                    *observed = (*observed).max(changes.skipped_observed_at);
                }
                put += changes.puts.len();
                del += changes.deletions.len();
                sess += changes.sessions.len();
                let r = p.checked.report;
                events += push_cells(
                    batch,
                    &r.computer,
                    &r.tool,
                    changes.puts,
                    changes.deletions,
                    changes.sessions,
                    SessionCorrections::default(),
                )?;
            }
            Ok((put, del, sess, events))
        })?;
        result.put += put;
        result.deleted += del;
        result.sessions += sess;
        result.events += events;
    }
    if !observations.is_empty() {
        engine.with_db(|db| {
            let txn = begin(db)?;
            for ((computer, tool), coverage) in observations {
                let c = intern(&txn, K_COMPUTER, computer)?;
                let t = intern(&txn, K_TOOL, tool)?;
                let mut src = read_source(&txn, c, t)?;
                if src.complete_coverage.as_ref() != Some(&coverage) {
                    src.complete_coverage = Some(coverage);
                    write_source(&txn, c, t, &src)?;
                }
            }
            txn.commit()?;
            Ok(())
        })?;
    }
    drop(logs);
    let (messages, events) = ingest_prepared_messages(engine, &prepared)?;
    result.messages = messages;
    result.events += events;
    let mut reads: Vec<ReadEvEntry> = prepared
        .iter()
        .map(|(_, p)| ReadEvEntry {
            c: p.checked.report.computer.clone(),
            t: p.checked.report.tool.clone(),
            read: read_row(p),
        })
        .collect();
    if reads
        .iter()
        .enumerate()
        .any(|(index, entry)| !touched[index] && mixed_live_read(entry))
    {
        engine.with_db(|db| {
            let txn = begin(db)?;
            for (index, entry) in reads.iter_mut().enumerate() {
                if touched[index] || !mixed_live_read(entry) {
                    continue;
                }
                if !retains_cells(&txn, &entry.c, &entry.t)? {
                    entry.read.state = "unreadable".into();
                    entry.read.cause = Some("read_failed".into());
                }
            }
            txn.commit()?;
            Ok(())
        })?;
    }
    let logged = engine.commit(LogId::Ledger, |batch| {
        let mut due = Vec::new();
        for entry in &reads {
            let c = intern(batch.txn, K_COMPUTER, &entry.c)?;
            let t = intern(batch.txn, K_TOOL, &entry.t)?;
            let src = read_source(batch.txn, c, t)?;
            let log_it = match &src.read {
                _ if entry.read.kind.is_some() => {
                    entry.read.complete
                        || entry.read.kind.as_deref() == Some("import")
                        || entry.read.counts.as_ref().and_then(|c| c.unreadable_records).is_some()
                }
                None => true,
                Some(old) => {
                    entry.read.at > old.at
                        && (entry.read.refused_messages()
                            || old.refused_messages()
                            || old.signature() != entry.read.signature()
                            || entry.read.at >= old.at + READ_LOG_EVERY_MS
                            || entry.read.cover_to_h > old.cover_to_h
                            || entry.read.kind != old.kind)
                }
            };
            if log_it || (entry.read.kind.is_none() && extends_cover(batch.txn, c, t, &entry.read)?) {
                due.push(entry.clone());
            }
        }
        if due.is_empty() {
            return Ok(0);
        }
        let n = due.len();
        let ev = ReadEv { reads: due };
        let event = Event::new(
            "activity.read",
            now_ms(),
            msgpack::from_json(&serde_json::to_value(&ev)?)?,
        );
        batch.push(event)?;
        Ok(n)
    })?;
    result.reads_logged = logged;
    engine.with_db(|db| {
        let txn = begin(db)?;
        {
            let mut live = txn.open_table(ACT_LIVE)?;
            for (position, entry) in reads.iter().enumerate() {
                let report_index = prepared[position].0;
                if entry.read.kind.is_none()
                    && result
                        .skipped_cell_hours
                        .get(&report_index)
                        .is_some_and(|hours| !hours.is_empty())
                {
                    let c = intern(&txn, K_COMPUTER, &entry.c)?;
                    let t = intern(&txn, K_TOOL, &entry.t)?;
                    let mut src = read_source(&txn, c, t)?;
                    src.skipped_reads = Some(src.skipped_reads.unwrap_or(0).saturating_add(1));
                    if let Some(watermark) = result.skipped_observed_at_ms.get(&report_index).copied() {
                        src.skipped_before_ms = Some(src.skipped_before_ms.unwrap_or(0).max(watermark));
                    }
                    src.last_skipped_read_ms = Some(src.last_skipped_read_ms.unwrap_or(0).max(entry.read.at));
                    write_source(&txn, c, t, &src)?;
                }
                if entry.read.kind.is_some() {
                    continue;
                }
                let key = live_read_key(&entry.c, &entry.t);
                let previous: Option<ReadRow> = live.get(key.as_slice())?.and_then(|row| db::unpack(row.value()).ok());
                let c = intern(&txn, K_COMPUTER, &entry.c)?;
                let t = intern(&txn, K_TOOL, &entry.t)?;
                let mut src = read_source(&txn, c, t)?;
                let stored = src.clone();
                if let Some(note) = whole_read_note(&txn, c, t, &mut src, entry)? {
                    result.late.push(note);
                }
                let complete_at = entry
                    .read
                    .complete
                    .then_some(entry.read.at)
                    .max(previous.as_ref().filter(|row| row.complete).map(|row| row.at));
                if let Some(at) = complete_at
                    && src.last_complete.is_none_or(|old| at > old)
                {
                    src.last_complete = Some(at);
                }
                if src != stored {
                    write_source(&txn, c, t, &src)?;
                }
                if previous.is_none_or(|row| entry.read.at >= row.at) {
                    live.insert(key.as_slice(), db::pack(&entry.read)?.as_slice())?;
                }
            }
        }
        txn.commit()?;
        Ok(())
    })?;
    Ok(result)
}

pub fn repair_remote_import(
    engine: &Engine,
    raw: &Report,
    selected: &Report,
    original_sessions: &BTreeMap<String, (String, u64)>,
    obsolete_format: bool,
) -> Result<()> {
    repair_projection(engine, raw, selected, original_sessions, obsolete_format).map(|_| ())
}

pub fn reconcile_claude_projection(
    engine: &Engine,
    raw: &Report,
    selected: &Report,
    original_sessions: &BTreeMap<String, (String, u64)>,
) -> Result<bool> {
    repair_projection(engine, raw, selected, original_sessions, false)
}

fn repair_projection(
    engine: &Engine,
    raw: &Report,
    selected: &Report,
    original_sessions: &BTreeMap<String, (String, u64)>,
    obsolete_format: bool,
) -> Result<bool> {
    if (!obsolete_format && raw.tool != "claude")
        || selected.tool != raw.tool
        || selected.computer != raw.computer
        || raw.kind.as_deref() != Some("import")
        || selected.kind != raw.kind
    {
        fail!("invalid", "Analytics import repair must address one source");
    }
    let raw_rows = prepare(raw, None)?;
    let kept_rows = prepare(selected, None)?;
    let mut closed = None;
    let mut converged = true;
    for log in [LogId::Readings, LogId::Ledger] {
        engine.commit(log, |batch| {
            let txn = batch.txn;
            if log == LogId::Readings {
                closed = closed_through(&txn.open_table(ACT_DAY_CLOSED)?)?;
            }
            let computer = intern(txn, K_COMPUTER, &raw.computer)?;
            let tool = intern(txn, K_TOOL, &raw.tool)?;
            let days: BTreeSet<_> = raw_rows.hours.keys().map(|hour| *hour / 24).collect();
            let mut puts = Vec::new();
            let mut dels = Vec::new();
            let mut corrections = SessionCorrections::default();
            if obsolete_format {
                for (session, span) in raw.sessions.iter().zip(&raw_rows.checked.session_spans) {
                    let Some(span) = span else { continue };
                    let ev = sess_ev(session, &raw.computer, *span);
                    if closed.is_some_and(|last| (ev.l / DAY_MS) as u32 <= last) == (log == LogId::Ledger) {
                        let key = session_bytes(Some(&ev.k));
                        if load_session(txn, tool, &key)?.as_ref() == Some(&session_row(txn, &ev)?) {
                            corrections.obsolete.push(ev);
                        }
                    }
                }
            }
            for day in days {
                let in_ledger = closed.is_some_and(|last| day <= last);
                if in_ledger != (log == LogId::Ledger) {
                    continue;
                }
                let stored: BTreeMap<_, _> = load_day(txn, day, computer, tool)?
                    .into_iter()
                    .map(|cell| (cell.id(), cell))
                    .collect();
                for (hour, incoming) in raw_rows.hours.range(day * 24..(day + 1) * 24) {
                    let mut retained = BTreeMap::new();
                    for ev in kept_rows.hours.get(hour).into_iter().flatten() {
                        retained.insert(cell_from_ev(txn, ev)?.1.id(), ev);
                    }
                    for ev in incoming {
                        let (_, cell) = cell_from_ev(txn, ev)?;
                        let id = cell.id();
                        let target = retained.get(&id).copied();
                        if target == Some(ev) {
                            continue;
                        }
                        if stored.get(&id) != Some(&cell) {
                            let target_cell = target
                                .map(|ev| cell_from_ev(txn, ev).map(|(_, cell)| cell))
                                .transpose()?;
                            converged &= stored.get(&id) == target_cell.as_ref();
                            continue;
                        }
                        match target {
                            Some(kept) => puts.push(kept.clone()),
                            None => {
                                if let Some(key) = &ev.s
                                    && let Some(target) = original_sessions.get(key)
                                {
                                    corrections.owners.insert(key.clone(), target.clone());
                                }
                                dels.push(DelEv {
                                    h: ev.h,
                                    s: ev.s.clone(),
                                    r: ev.r.clone(),
                                    m: ev.m.clone(),
                                    e: ev.e.clone(),
                                    a: ev.a.clone(),
                                });
                            }
                        }
                    }
                }
            }
            push_cells(batch, &raw.computer, &raw.tool, puts, dels, Vec::new(), corrections).map(|_| ())
        })?;
    }
    Ok(converged)
}

pub fn session_computers(
    engine: &Engine,
    tool: &str,
    keys: &BTreeSet<String>,
    days: &BTreeSet<u32>,
) -> Result<BTreeMap<String, BTreeSet<String>>> {
    engine.with_db(|db| {
        let read = db.begin_read()?;
        let reversed = read.open_table(ACT_DICT_REV)?;
        let Some(tool) = reversed.get(Key::new().u8(K_TOOL).bytes(tool.as_bytes()).as_slice())? else {
            return Ok(BTreeMap::new());
        };
        let dict = read.open_table(ACT_DICT)?;
        let mut names = Names::new(&dict);
        let sessions = read.open_table(ACT_SESSION)?;
        let tool = tool.value();
        let keys: BTreeMap<_, _> = keys
            .iter()
            .map(|key| (session_bytes(Some(key)), key))
            .filter(|(bytes, _)| *bytes != NO_SESSION)
            .collect();
        let mut computers = BTreeMap::<String, BTreeSet<String>>::new();
        for (bytes, key) in &keys {
            let index = session_key(tool, bytes);
            if let Some(value) = sessions.get(index.as_slice())? {
                let row: SessionRow = db::unpack(value.value())?;
                if row.c != 0 {
                    computers
                        .entry((*key).clone())
                        .or_default()
                        .insert(names.get(K_COMPUTER, row.c)?);
                }
            }
        }
        let hours = read.open_table(ACT_HOUR)?;
        for &day in days {
            let first = Key::new().u32(day);
            let last = Key::new().u32(day).u32(u32::MAX).u32(u32::MAX);
            for entry in hours.range(first.as_slice()..=last.as_slice())? {
                let (id, value) = entry?;
                if db::be_u32(id.value(), 8) != tool {
                    continue;
                }
                let computer = db::be_u32(id.value(), 4);
                for cell in decode_cells(value.value())? {
                    if let Some(key) = keys.get(&cell.session) {
                        computers
                            .entry((*key).clone())
                            .or_default()
                            .insert(names.get(K_COMPUTER, computer)?);
                    }
                }
            }
        }
        Ok(computers)
    })
}

pub fn backfill_mark(engine: &Engine, computer: &str, tool: &str, row: BackfillRow) -> Result<()> {
    if !contract::ident_ok(computer) || !contract::ident_ok(tool) {
        fail!("invalid", "computer and tool are lower-case identifiers");
    }
    if !["pending", "running", "done", "failed"].contains(&row.state.as_str())
        || row.cause.as_deref().map(|c| !contract::cause_ok(c)).unwrap_or(false)
    {
        fail!("invalid", "unknown backfill state");
    }
    let ev = BackfillEv {
        c: computer.to_string(),
        t: tool.to_string(),
        row,
    };
    engine.commit(LogId::Ledger, |batch| {
        let event = Event::new(
            "activity.backfill",
            now_ms(),
            msgpack::from_json(&serde_json::to_value(&ev)?)?,
        );
        batch.push(event).map(|_| ())
    })
}

pub fn close_days(engine: &Engine, now: u64) -> Result<Json> {
    if let Some(file) = engine.day_close_waits_for(now)? {
        return Ok(json!({ "closed": [], "waitsFor": file }));
    }
    let mut closed = Vec::new();
    loop {
        let day = engine.commit(LogId::Ledger, |batch| {
            let txn = batch.txn;
            let ct = closed_through(&txn.open_table(ACT_DAY_CLOSED)?)?;
            let start = ct.map(|d| d + 1).unwrap_or(0);
            let next = {
                let lo = Key::new().u32(start);
                let cell_day = txn
                    .open_table(ACT_HOUR)?
                    .range(lo.as_slice()..)?
                    .next()
                    .transpose()?
                    .map(|(k, _)| db::be_u32(k.value(), 0));
                let msg_day = txn
                    .open_table(ACT_MSG)?
                    .range(lo.as_slice()..)?
                    .next()
                    .transpose()?
                    .map(|(k, _)| db::be_u32(k.value(), 0));
                match (cell_day, msg_day) {
                    (Some(a), Some(b)) => a.min(b),
                    (Some(a), None) => a,
                    (None, Some(b)) => b,
                    (None, None) => return Ok(None),
                }
            };
            if now < (next as u64 + 1) * DAY_MS + CLOSE_AFTER_MS {
                return Ok(None);
            }
            let mut sources: Vec<CellsEv> = Vec::new();
            {
                let table = txn.open_table(ACT_HOUR)?;
                let lo = Key::new().u32(next);
                let hi = Key::new().u32(next).u32(u32::MAX).u32(u32::MAX);
                let rows: Vec<(Vec<u8>, Vec<u8>)> = table
                    .range(lo.as_slice()..=hi.as_slice())?
                    .map(|item| item.map(|(k, v)| (k.value().to_vec(), v.value().to_vec())))
                    .collect::<std::result::Result<_, _>>()?;
                drop(table);
                let mut text = |kind: u8, id: u32| dict_text(txn, kind, id);
                for (k, v) in rows {
                    let (c, t) = (db::be_u32(&k, 4), db::be_u32(&k, 8));
                    let cells = decode_cells(&v)?;
                    let mut ev = CellsEv {
                        c: text(K_COMPUTER, c)?.unwrap_or_default(),
                        t: text(K_TOOL, t)?.unwrap_or_default(),
                        ..Default::default()
                    };
                    for cell in &cells {
                        ev.put.push(ev_from_cell(&mut text, next, cell)?);
                    }
                    sources.push(ev);
                }
            }
            let day_msgs: Vec<MsgsEv> = {
                let table = txn.open_table(ACT_MSG)?;
                let lo = Key::new().u32(next);
                let hi = Key::new().u32(next).u32(u32::MAX).u32(u32::MAX).u8(u8::MAX);
                let rows: Vec<(Vec<u8>, Vec<u8>)> = table
                    .range(lo.as_slice()..=hi.as_slice())?
                    .map(|item| item.map(|(k, v)| (k.value().to_vec(), v.value().to_vec())))
                    .collect::<std::result::Result<_, _>>()?;
                drop(table);
                let mut text = |kind: u8, id: u32| dict_text(txn, kind, id);
                let mut by_source: BTreeMap<(String, String), Vec<MsgEv>> = BTreeMap::new();
                for (k, v) in rows {
                    let (c, t, hour) = (db::be_u32(&k, 4), db::be_u32(&k, 8), k[12]);
                    let name = (
                        text(K_COMPUTER, c)?.unwrap_or_default(),
                        text(K_TOOL, t)?.unwrap_or_default(),
                    );
                    for rec in &decode_msgs(&v)? {
                        by_source
                            .entry(name.clone())
                            .or_default()
                            .push(ev_from_msg(&mut text, next, hour, rec)?);
                    }
                }
                by_source
                    .into_iter()
                    .map(|((c, t), put)| MsgsEv {
                        c,
                        t,
                        put,
                        clear: Vec::new(),
                    })
                    .collect()
            };
            let mut sessions: Vec<(String, SessEv)> = Vec::new();
            {
                let index = txn.open_table(ACT_SESSION_BY_LAST)?;
                let lo = Key::new().u32(start * 24);
                let hi = Key::new().u32(next * 24 + 23).u32(u32::MAX).bytes(&[0xff; 8]);
                let keys: Vec<Vec<u8>> = index
                    .range(lo.as_slice()..=hi.as_slice())?
                    .map(|item| item.map(|(k, _)| k.value().to_vec()))
                    .collect::<std::result::Result<_, _>>()?;
                drop(index);
                for k in keys {
                    let t = db::be_u32(&k, 4);
                    let key: [u8; 8] = k[8..16].try_into().unwrap();
                    if let Some(row) = load_session(txn, t, &key)? {
                        let tool = dict_text(txn, K_TOOL, t)?.unwrap_or_default();
                        sessions.push((tool, session_ev_from_row(txn, &key, &row)?));
                    }
                }
            }
            let mut parts: Vec<DayClosedEv> = Vec::new();
            let mut current = DayClosedEv {
                day: next,
                ..Default::default()
            };
            let mut size = 0;
            for src in sources {
                let mut rest = src.put;
                while !rest.is_empty() {
                    let room = CELLS_PER_EVENT - size;
                    let take: Vec<CellEv> = rest.drain(..room.min(rest.len())).collect();
                    size += take.len();
                    current.src.push(CellsEv {
                        c: src.c.clone(),
                        t: src.t.clone(),
                        put: take,
                        ..Default::default()
                    });
                    if size >= CELLS_PER_EVENT {
                        parts.push(std::mem::take(&mut current));
                        current.day = next;
                        size = 0;
                    }
                }
            }
            let mut by_tool: BTreeMap<String, Vec<SessEv>> = BTreeMap::new();
            for (tool, s) in sessions {
                by_tool.entry(tool).or_default().push(s);
            }
            for (tool, list) in by_tool {
                for chunk in list.chunks(SESSIONS_PER_EVENT) {
                    current.src.push(CellsEv {
                        c: chunk[0].c.clone(),
                        t: tool.clone(),
                        s: chunk.to_vec(),
                        ..Default::default()
                    });
                    parts.push(std::mem::take(&mut current));
                    current.day = next;
                }
            }
            for src in day_msgs {
                for chunk in src.put.chunks(MSGS_PER_EVENT) {
                    current.msgs.push(MsgsEv {
                        c: src.c.clone(),
                        t: src.t.clone(),
                        put: chunk.to_vec(),
                        clear: Vec::new(),
                    });
                    parts.push(std::mem::take(&mut current));
                    current.day = next;
                }
            }
            if !current.src.is_empty() || !current.msgs.is_empty() || parts.is_empty() {
                parts.push(current);
            }
            let total = parts.len() as u32;
            for (i, mut part) in parts.into_iter().enumerate() {
                part.part = i as u32;
                part.parts = total;
                let mut event = Event::new(
                    "activity.day_closed",
                    now_ms(),
                    msgpack::from_json(&serde_json::to_value(&part)?)?,
                );
                event.idempotency_key = Some(format!("{next}:{i}"));
                batch.push(event)?;
            }
            Ok(Some(next))
        })?;
        match day {
            Some(d) => closed.push(d),
            None => break,
        }
    }
    Ok(json!({ "closed": closed }))
}

fn session_ev_from_row(txn: &WriteTransaction, key: &[u8; 8], row: &SessionRow) -> Result<SessEv> {
    Ok(SessEv {
        k: session_hex(key).unwrap_or_default(),
        hs: row.hs.clone(),
        c: dict_text(txn, K_COMPUTER, row.c)?.unwrap_or_default(),
        f: row.f,
        l: row.l,
        p: row
            .p
            .iter()
            .map(|p| {
                Ok(PartEv {
                    r: dict_text(txn, K_ROUTE, p.r)?.unwrap_or_default(),
                    m: dict_text(txn, K_MODEL, p.m)?.unwrap_or_default(),
                    i: p.i,
                    o: p.o,
                    cw: p.cw,
                    cr: p.cr,
                    ln: p.ln,
                    cn: p.cn,
                    fb: p.fb,
                })
            })
            .collect::<Result<Vec<_>>>()?,
        tg: row.tg.clone(),
        cwk: row.cwk.clone(),
        cwp: row.cwp.clone(),
        q: row.q,
    })
}

pub fn oldest_open_day(engine: &Engine) -> Result<Option<u32>> {
    engine.with_db(|db| {
        let read = db.begin_read()?;
        let ct = closed_through(&read.open_table(ACT_DAY_CLOSED)?)?;
        let start = ct.map(|d| d + 1).unwrap_or(0);
        let hours = read.open_table(ACT_HOUR)?;
        let cell_day = hours
            .range(Key::new().u32(start).as_slice()..)?
            .next()
            .transpose()?
            .map(|(k, _)| db::be_u32(k.value(), 0));
        let index = read.open_table(ACT_SESSION_BY_LAST)?;
        let session_day = index
            .range(Key::new().u32(start.saturating_mul(24)).as_slice()..)?
            .next()
            .transpose()?
            .map(|(k, _)| db::be_u32(k.value(), 0) / 24);
        let msg_day = read
            .open_table(ACT_MSG)?
            .range(Key::new().u32(start).as_slice()..)?
            .next()
            .transpose()?
            .map(|(k, _)| db::be_u32(k.value(), 0));
        Ok([cell_day, session_day, msg_day].into_iter().flatten().min())
    })
}

pub fn prune(engine: &Engine, now: u64, retention_days: Option<u64>) -> Result<Json> {
    let Some(days) = retention_days else {
        return Ok(json!({ "removedRows": 0, "cutoffMs": null }));
    };
    let cutoff = now.saturating_sub(days * DAY_MS);
    let cutoff_day = (cutoff / DAY_MS) as u32;
    let cutoff_h = (cutoff / HOUR_MS) as u32;
    let mut removed = 0usize;
    loop {
        let _logs = engine.lock_logs()?;
        let n = engine.with_db(|db| {
            let txn = begin(db)?;
            let mut n = 0usize;
            let hour_keys: Vec<Vec<u8>> = {
                let t = txn.open_table(ACT_HOUR)?;
                t.range(..Key::new().u32(cutoff_day).as_slice())?
                    .take(PRUNE_BATCH)
                    .map(|i| i.map(|(k, _)| k.value().to_vec()))
                    .collect::<std::result::Result<_, _>>()?
            };
            {
                let mut t = txn.open_table(ACT_HOUR)?;
                for k in &hour_keys {
                    t.remove(k.as_slice())?;
                }
            }
            n += hour_keys.len();
            let session_keys: Vec<Vec<u8>> = {
                let t = txn.open_table(ACT_SESSION_BY_LAST)?;
                t.range(..Key::new().u32(cutoff_h).as_slice())?
                    .take(PRUNE_BATCH)
                    .map(|i| i.map(|(k, _)| k.value().to_vec()))
                    .collect::<std::result::Result<_, _>>()?
            };
            {
                let mut index = txn.open_table(ACT_SESSION_BY_LAST)?;
                let mut rows = txn.open_table(ACT_SESSION)?;
                for k in &session_keys {
                    index.remove(k.as_slice())?;
                    rows.remove(&k[4..16])?;
                }
            }
            n += session_keys.len();
            let (covers, scans): (Vec<Vec<u8>>, Vec<Vec<u8>>) = {
                let cover = txn.open_table(ACT_COVER)?;
                let mut covers = Vec::new();
                for item in cover.iter()? {
                    let (k, v) = item?;
                    if db::be_u32(v.value(), 0) <= cutoff_h {
                        covers.push(k.value().to_vec());
                    }
                    if covers.len() >= PRUNE_BATCH {
                        break;
                    }
                }
                let scan = txn.open_table(ACT_SCAN)?;
                let mut scans = Vec::new();
                for item in scan.iter()? {
                    let (k, _) = item?;
                    if db::be_u64(k.value(), 8) < cutoff {
                        scans.push(k.value().to_vec());
                    }
                    if scans.len() >= PRUNE_BATCH {
                        break;
                    }
                }
                (covers, scans)
            };
            {
                let mut t = txn.open_table(ACT_COVER)?;
                for k in &covers {
                    t.remove(k.as_slice())?;
                }
                let mut t = txn.open_table(ACT_SCAN)?;
                for k in &scans {
                    t.remove(k.as_slice())?;
                }
            }
            n += covers.len() + scans.len();
            let msg_keys: Vec<Vec<u8>> = {
                let t = txn.open_table(ACT_MSG)?;
                t.range(..Key::new().u32(cutoff_day).as_slice())?
                    .take(PRUNE_BATCH)
                    .map(|i| i.map(|(k, _)| k.value().to_vec()))
                    .collect::<std::result::Result<_, _>>()?
            };
            {
                let mut messages = txn.open_table(ACT_MSG)?;
                let mut locations = txn.open_table(ACT_MSG_LOCATION)?;
                for k in &msg_keys {
                    let (c, t) = (db::be_u32(k, 4), db::be_u32(k, 8));
                    if let Some(block) = messages.remove(k.as_slice())? {
                        for message in decode_msgs(block.value())? {
                            locations.remove(msg_identity(c, t, &message.key).as_slice())?;
                        }
                    }
                }
            }
            n += msg_keys.len();
            txn.commit()?;
            Ok((
                n,
                [
                    hour_keys.len(),
                    session_keys.len(),
                    covers.len(),
                    scans.len(),
                    msg_keys.len(),
                ]
                .iter()
                .any(|x| *x >= PRUNE_BATCH),
            ))
        })?;
        removed += n.0;
        if !n.1 {
            break;
        }
    }
    Ok(json!({ "removedRows": removed, "cutoffMs": cutoff }))
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RangeQuery {
    pub from_ms: u64,
    pub to_ms: u64,
    #[serde(default)]
    pub resolution: Option<String>,
    #[serde(default)]
    pub day_starts: Vec<u64>,
    #[serde(default)]
    pub by_computer: bool,
    #[serde(default)]
    pub session_sample: Option<usize>,
    #[serde(default)]
    pub dense_days: Vec<u64>,
}

fn names_list(map: &mut BTreeMap<String, usize>, list: &mut Vec<String>, text: String) -> usize {
    if let Some(i) = map.get(&text) {
        return *i;
    }
    let i = list.len();
    map.insert(text.clone(), i);
    list.push(text);
    i
}

#[derive(Default, Clone)]
struct Sum {
    i: u64,
    o: u64,
    cw: u64,
    cr: u64,
    logged: Option<u64>,
    cost: u64,
    cost_missing: bool,
    fallback: u64,
    fallback_missing: bool,
    events: u64,
    events_missing: bool,
    last: u64,
}

impl Sum {
    fn add(&mut self, at: u64, c: &Cell) {
        self.last = self.last.max(at);
        self.i += c.i;
        self.o += c.o;
        self.cw += c.cw;
        self.cr += c.cr;
        if let Some(l) = c.logged {
            self.logged = Some(self.logged.unwrap_or(0) + l);
        }
        match c.cost {
            Some(v) => self.cost += v,
            None => self.cost_missing = true,
        }
        match c.fallback {
            Some(v) => self.fallback += v,
            None => self.fallback_missing = true,
        }
        match c.events {
            Some(v) => self.events += v,
            None => self.events_missing = true,
        }
    }
    fn known(v: u64, missing: bool) -> Json {
        if missing { Json::Null } else { json!(v) }
    }
}

fn opt_json(v: Option<u64>) -> Json {
    v.map(|x| json!(x)).unwrap_or(Json::Null)
}

pub fn range(engine: &Engine, q: &RangeQuery) -> Result<Json> {
    let day_res = q.resolution.as_deref() == Some("day");
    if q.to_ms < q.from_ms {
        fail!("invalid", "the range ends before it starts");
    }
    if day_res && (q.day_starts.len() < 2 || q.day_starts.windows(2).any(|w| w[0] >= w[1])) {
        fail!("invalid", "day buckets need ascending starts");
    }
    engine.with_db(|db| {
        let read = db.begin_read()?;
        let dict = read.open_table(ACT_DICT)?;
        let mut names = Names::new(&dict);
        let hours = read.open_table(ACT_HOUR)?;
        let (mut tools_m, mut routes_m, mut models_m, mut comps_m) =
            (BTreeMap::new(), BTreeMap::new(), BTreeMap::new(), BTreeMap::new());
        let (mut tools, mut routes, mut models, mut comps) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut sums: BTreeMap<(u64, u32, u32, u32, u32, u32, u8), Sum> = BTreeMap::new();
        let mut flagged: BTreeMap<(u32, u32), (u64, u64)> = BTreeMap::new();
        let lo = Key::new().u32((q.from_ms / DAY_MS) as u32);
        let hi = Key::new().u32((q.to_ms / DAY_MS) as u32).u32(u32::MAX).u32(u32::MAX);
        for item in hours.range(lo.as_slice()..=hi.as_slice())? {
            let (k, v) = item?;
            let day = db::be_u32(k.value(), 0);
            let (c, t) = (db::be_u32(k.value(), 4), db::be_u32(k.value(), 8));
            for cell in decode_cells(v.value())? {
                let at = (day as u64 * 24 + cell.hour as u64) * HOUR_MS;
                if at < q.from_ms || at > q.to_ms {
                    continue;
                }
                let bucket = if day_res {
                    let i = q.day_starts.partition_point(|s| *s <= at);
                    if i == 0 || i >= q.day_starts.len() {
                        continue;
                    }
                    q.day_starts[i - 1]
                } else {
                    at
                };
                let dense = day_res && q.dense_days.contains(&bucket);
                let key = (
                    if dense { at } else { bucket },
                    if q.by_computer { c } else { 0 },
                    t,
                    cell.route,
                    cell.model,
                    cell.quality,
                    if day_res && !dense { 1u8 } else { 0u8 },
                );
                sums.entry(key).or_default().add(at, &cell);
                if cell.quality != 0 {
                    let span = flagged.entry((t, cell.quality)).or_insert((at, at));
                    span.0 = span.0.min(at);
                    span.1 = span.1.max(at);
                }
                if sums.len() > MAX_ROWS {
                    fail!("too_large", "the range holds too many rows; ask for day buckets");
                }
            }
        }
        let mut rows = Vec::with_capacity(sums.len());
        for ((bucket, c, t, r, m, quality, day_row), s) in sums {
            let ci = if q.by_computer {
                json!(names_list(&mut comps_m, &mut comps, names.get(K_COMPUTER, c)?))
            } else {
                Json::Null
            };
            let ti = names_list(&mut tools_m, &mut tools, names.get(K_TOOL, t)?);
            let ri = names_list(&mut routes_m, &mut routes, names.get(K_ROUTE, r)?);
            let mi = names_list(&mut models_m, &mut models, names.get(K_MODEL, m)?);
            rows.push(json!([
                bucket,
                ci,
                ti,
                ri,
                mi,
                s.i,
                s.o,
                s.cw,
                s.cr,
                opt_json(s.logged),
                Sum::known(s.cost, s.cost_missing),
                Sum::known(s.fallback, s.fallback_missing),
                Sum::known(s.events, s.events_missing),
                quality,
                day_row,
                s.last
            ]));
        }
        let mut quality_out = Vec::with_capacity(flagged.len());
        for ((t, bits), (first, last)) in flagged {
            quality_out.push(json!({
                "tool": names.get(K_TOOL, t)?, "flags": contract::quality_words(bits),
                "fromMs": first, "toMs": last + HOUR_MS,
            }));
        }
        let index = read.open_table(ACT_SESSION_BY_LAST)?;
        let sessions_t = read.open_table(ACT_SESSION)?;
        let limit = q.session_sample.unwrap_or(DEFAULT_SAMPLE).min(MAX_SAMPLE);
        let mut total = 0u64;
        let mut by_signature: BTreeMap<u32, u64> = BTreeMap::new();
        let mut sample = Vec::new();
        let from_h = (q.from_ms / HOUR_MS) as u32;
        for item in index.range(Key::new().u32(from_h).as_slice()..)?.rev() {
            let (k, v) = item?;
            let entry = v.value();
            if entry.len() != 20 {
                fail!("corrupt", "activity session index entry");
            }
            let (first, last, sig) = (db::be_u64(entry, 0), db::be_u64(entry, 8), db::be_u32(entry, 16));
            if first > q.to_ms || last < q.from_ms {
                continue;
            }
            total += 1;
            *by_signature.entry(sig).or_default() += 1;
            let t = db::be_u32(k.value(), 4);
            let key: [u8; 8] = k.value()[8..16].try_into().unwrap();
            if sample.len() < limit {
                let Some(v) = sessions_t.get(session_key(t, &key).as_slice())? else {
                    continue;
                };
                let row: SessionRow = db::unpack(v.value())?;
                let parts = row
                    .p
                    .iter()
                    .map(|p| {
                        Ok(json!({
                            "route": names.get(K_ROUTE, p.r)?, "modelRaw": names.get(K_MODEL, p.m)?,
                            "inputTokens": p.i, "outputTokens": p.o, "cacheCreationTokens": p.cw, "cacheReadTokens": p.cr,
                            "loggedCostUsd": p.ln.map(|x| x as f64 / 1e9), "costUsd": p.cn.map(|x| x as f64 / 1e9),
                            "fallbackCostUsd": p.fb.map(|x| x as f64 / 1e9),
                        }))
                    })
                    .collect::<Result<Vec<_>>>()?;
                sample.push(json!({
                    "tool": names.get(K_TOOL, t)?, "sessionKey": session_hex(&key), "computer": names.opt(K_COMPUTER, row.c)?,
                    "firstMs": row.f, "lastMs": row.l, "target": row.tg, "parts": parts,
                    "quality": contract::quality_words(row.q),
                }));
            }
        }
        let mut sig_out = Vec::with_capacity(by_signature.len());
        for (sig, count) in by_signature {
            let text = names.get(K_SIGNATURE, sig)?;
            let (t, rest) = text.split_once('|').unwrap_or(("0", ""));
            let id = |s: &str| s.parse::<u32>().unwrap_or(0);
            let mut pairs = Vec::new();
            for pair in rest.split(';').filter(|p| !p.is_empty()) {
                let (r, m) = pair.split_once(':').unwrap_or(("0", "0"));
                pairs.push(json!([names.get(K_ROUTE, id(r))?, names.get(K_MODEL, id(m))?]));
            }
            sig_out.push(json!({ "tool": names.get(K_TOOL, id(t))?, "pairs": pairs, "count": count }));
        }
        Ok(json!({
            "columns": ["bucketMs", "computer", "tool", "route", "modelRaw", "inputTokens", "outputTokens",
                        "cacheCreationTokens", "cacheReadTokens", "loggedCostNano", "costNano", "fallbackCostNano", "events",
                        "quality"],
            "computers": comps, "tools": tools, "routes": routes, "models": models, "rows": rows,
            "quality": quality_out,
            "sessions": { "total": total, "signatures": sig_out, "sample": sample, "truncated": total > sample.len() as u64 },
        }))
    })
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SourcesQuery {
    pub from_ms: u64,
    pub to_ms: u64,
}

pub fn settled_before(engine: &Engine, computer: &str) -> Result<HashMap<String, u64>> {
    engine.with_db(|db| {
        let txn = db.begin_read()?;
        let dict = txn.open_table(ACT_DICT)?;
        let mut names = Names::new(&dict);
        let sources = txn.open_table(ACT_SOURCE)?;
        let mut result = HashMap::new();
        for entry in sources.iter()? {
            let (key, value) = entry?;
            if names.get(K_COMPUTER, db::be_u32(key.value(), 0))? != computer {
                continue;
            }
            let row: SourceRow = db::unpack(value.value())?;
            if let Some(hour) = row.settle_h {
                result.insert(names.get(K_TOOL, db::be_u32(key.value(), 4))?, hour as u64 * HOUR_MS);
            }
        }
        Ok(result)
    })
}

pub fn note_messages_without_usage(engine: &Engine, computer: &str, tool: &str, messages: u64) -> Result<()> {
    engine.commit(LogId::Ledger, |batch| {
        let key = live_read_key(computer, tool);
        let Some(row) = get_bytes(batch.txn, ACT_LIVE, key.as_slice())? else {
            return Ok(());
        };
        let mut read: ReadRow = db::unpack(&row)?;
        read.counts.get_or_insert_default().messages_without_usage = Some(messages);
        put_bytes(batch.txn, ACT_LIVE, key.as_slice(), &db::pack(&read)?)?;
        let noted = ReadEv {
            reads: vec![ReadEvEntry {
                c: computer.to_owned(),
                t: tool.to_owned(),
                read,
            }],
        };
        batch.push(Event::new(
            "activity.read",
            now_ms(),
            msgpack::from_json(&serde_json::to_value(&noted)?)?,
        ))?;
        Ok(())
    })
}

pub fn dated_ahead_since(engine: &Engine, computer: &str, tool: &str) -> Result<Option<u64>> {
    engine.with_db(|db| {
        let txn = db.begin_read()?;
        let dict = txn.open_table(ACT_DICT)?;
        let mut names = Names::new(&dict);
        let sources = txn.open_table(ACT_SOURCE)?;
        let scans = txn.open_table(ACT_SCAN)?;
        for entry in sources.iter()? {
            let (key, _) = entry?;
            let (c, t) = (db::be_u32(key.value(), 0), db::be_u32(key.value(), 4));
            if names.get(K_COMPUTER, c)? != computer || names.get(K_TOOL, t)? != tool {
                continue;
            }
            let prefix = Key::new().u32(c).u32(t);
            let (lo, hi) = (prefix.clone().u64(0), prefix.u64(u64::MAX));
            let mut since = None;
            for noted in scans.range(lo.as_slice()..=hi.as_slice())?.rev() {
                let (_, row) = noted?;
                let read: ReadRow = db::unpack(row.value())?;
                if read.kind.is_some() {
                    continue;
                }
                if read.counts.as_ref().and_then(|counts| counts.future_dated).is_none() {
                    break;
                }
                since = Some(read.at);
            }
            return Ok(since);
        }
        Ok(None)
    })
}

pub fn sources(engine: &Engine, q: &SourcesQuery) -> Result<Json> {
    engine.with_db(|db| {
        let read = db.begin_read()?;
        let dict = read.open_table(ACT_DICT)?;
        let mut names = Names::new(&dict);
        let source_t = read.open_table(ACT_SOURCE)?;
        let live_t = read.open_table(ACT_LIVE)?;
        let backfill_t = read.open_table(ACT_BACKFILL)?;
        let cover_t = read.open_table(ACT_COVER)?;
        let scan_t = read.open_table(ACT_SCAN)?;
        let hours = read.open_table(ACT_HOUR)?;
        let mut kept: HashMap<(String, String), (u64, bool)> = HashMap::new();
        let lo = Key::new().u32((q.from_ms / DAY_MS) as u32);
        let hi = Key::new().u32((q.to_ms / DAY_MS) as u32).u32(u32::MAX).u32(u32::MAX);
        for item in hours.range(lo.as_slice()..=hi.as_slice())? {
            let (k, v) = item?;
            let day = db::be_u32(k.value(), 0);
            let (c, t) = (db::be_u32(k.value(), 4), db::be_u32(k.value(), 8));
            let mut events = 0;
            let mut missing = false;
            let mut held = false;
            for cell in decode_cells(v.value())? {
                let at = (day as u64 * 24 + cell.hour as u64) * HOUR_MS;
                if at < q.from_ms || at > q.to_ms {
                    continue;
                }
                held = true;
                events += cell.events.unwrap_or(0);
                missing |= cell.events.is_none();
            }
            if held {
                let entry = kept.entry((names.get(K_COMPUTER, c)?, names.get(K_TOOL, t)?)).or_default();
                entry.0 += events;
                entry.1 |= missing;
            }
        }
        let usage_events = |cn: &str, tn: &str| match kept.get(&(cn.to_owned(), tn.to_owned())) {
            Some((events, missing)) => Sum::known(*events, *missing),
            None => json!(0),
        };
        let mut out = Vec::new();
        let mut per_computer: BTreeMap<String, (Option<u32>, Option<u32>, Option<u64>, Vec<(u32, u32)>)> = BTreeMap::new();
        let mut per_tool: BTreeMap<(String, String), (Option<u32>, Vec<(u32, u32)>)> = BTreeMap::new();
        let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
        for item in source_t.iter()? {
            let (k, v) = item?;
            let (c, t) = (db::be_u32(k.value(), 0), db::be_u32(k.value(), 4));
            let src: SourceRow = db::unpack(v.value())?;
            let (cn, tn) = (names.get(K_COMPUTER, c)?, names.get(K_TOOL, t)?);
            seen.insert((cn.clone(), tn.clone()));
            let live: Option<ReadRow> = live_t
                .get(live_read_key(&cn, &tn).as_slice())?
                .map(|v| db::unpack(v.value()))
                .transpose()?;
            let backfill: Option<BackfillRow> = backfill_t
                .get(Key::new().u32(c).u32(t).as_slice())?
                .map(|v| db::unpack(v.value()))
                .transpose()?;
            let mut covers = Vec::new();
            let lo = Key::new().u32(c).u32(t).u32(0);
            let hi = Key::new().u32(c).u32(t).u32(u32::MAX);
            for item in cover_t.range(lo.as_slice()..=hi.as_slice())? {
                let (k, v) = item?;
                covers.push((db::be_u32(k.value(), 8), db::be_u32(v.value(), 0)));
            }
            let last_read = live.as_ref().map(|l| l.at).max(src.read.as_ref().map(|r| r.at));
            let last_complete = src.last_complete.max(live.as_ref().filter(|r| r.complete).map(|r| r.at));
            let entry = per_computer.entry(cn.clone()).or_default();
            entry.0 = match (entry.0, src.first_h) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            entry.1 = match (entry.1, src.last_h) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            };
            entry.2 = entry.2.max(last_read);
            entry.3.extend(covers.iter().copied());
            let tool = per_tool.entry((cn.clone(), tn.clone())).or_default();
            tool.0 = match (tool.0, src.first_h) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            tool.1.extend(covers.iter().copied());
            let current = live
                .as_ref()
                .filter(|row| src.read.as_ref().is_none_or(|logged| row.at >= logged.at))
                .or(src.read.as_ref());
            let mut historical = src.backfill_read;
            if historical.is_none() && let Some(job) = backfill.as_ref().filter(|b| b.state != "done") {
                let lo = Key::new().u32(c).u32(t).u64(job.started.unwrap_or(0));
                let hi = Key::new().u32(c).u32(t).u64(if job.state == "failed" { job.at } else { u64::MAX });
                for item in scan_t.range(lo.as_slice()..=hi.as_slice())?.rev() {
                    let (_, row) = item?;
                    let row: ReadRow = db::unpack(row.value())?;
                    if row.kind.as_deref() == Some("backfill") {
                        historical = Some(row);
                        break;
                    }
                }
            }
            let mut source = json!({
                "computer": cn, "tool": tn,
                "oldestMs": src.first_h.map(|h| h as u64 * HOUR_MS), "newestMs": src.last_h.map(|h| h as u64 * HOUR_MS),
                "lastReadMs": last_read, "lastCompleteMs": last_complete,
                "state": current.map(|r| r.state.clone()), "cause": current.and_then(|r| r.cause.clone()),
                "complete": current.map(|r| r.complete), "counts": current.and_then(|r| r.counts.clone()),
                "roots": current.map(|r| r.roots.clone()).unwrap_or_default(),
                "badSinceMs": src.bad_since, "backfill": backfill,
                "futureDated": current.and_then(|r| r.counts.as_ref()).and_then(|c| c.future_dated),
                "skippedReads": src.skipped_reads, "skippedBeforeMs": src.skipped_before_ms,
                "lastSkippedReadMs": src.last_skipped_read_ms,
                "covered": covers.iter().map(|(a, b)| json!([*a as u64 * HOUR_MS, *b as u64 * HOUR_MS])).collect::<Vec<_>>(),
                "usageEvents": usage_events(&cn, &tn),
            });
            if let Some(historical) = historical.filter(|r| !r.complete)
                && backfill.as_ref().is_none_or(|b| b.state != "done" || b.at < historical.at)
                && let Some(count) = historical.counts.and_then(|c| c.unreadable_records).filter(|n| *n > 0)
            {
                source["backfillRead"] = json!({
                    "state": historical.state, "cause": historical.cause, "unreadableRecords": count,
                });
            }
            out.push(source);
        }
        for item in live_t.iter()? {
            let (k, v) = item?;
            let raw = k.value();
            let Some(split) = raw.iter().position(|b| *b == 0) else { continue };
            let (cn, tn) = (String::from_utf8_lossy(&raw[..split]).into_owned(), String::from_utf8_lossy(&raw[split + 1..]).into_owned());
            if seen.contains(&(cn.clone(), tn.clone())) {
                continue;
            }
            let live: ReadRow = db::unpack(v.value())?;
            let entry = per_computer.entry(cn.clone()).or_default();
            entry.2 = entry.2.max(Some(live.at));
            out.push(json!({
                "computer": cn, "tool": tn, "oldestMs": null, "newestMs": null, "lastReadMs": live.at,
                "lastCompleteMs": null, "state": live.state, "cause": live.cause, "complete": live.complete,
                "futureDated": live.counts.as_ref().and_then(|c| c.future_dated),
                "counts": live.counts, "roots": live.roots, "badSinceMs": null, "backfill": null, "covered": [],
                "skippedReads": null, "skippedBeforeMs": null, "lastSkippedReadMs": null,
                "usageEvents": usage_events(&cn, &tn),
            }));
        }
        let (from_h, to_h) = ((q.from_ms / HOUR_MS) as u32, (q.to_ms / HOUR_MS) as u32 + 1);
        let mut computers = Vec::new();
        for (cn, (first, last, last_read, mut covers)) in per_computer {
            covers.sort();
            let merged = merge_spans(covers);
            let gaps = gaps_between(first, &merged, from_h, to_h);
            let start = [first, merged.first().map(|m| m.0)].into_iter().flatten().min();
            let mut tool_gaps: Vec<(String, Vec<(u32, u32)>)> = Vec::new();
            for ((tcn, tn), (tfirst, tcovers)) in &per_tool {
                if tcn != &cn {
                    continue;
                }
                let mut tcovers = tcovers.clone();
                tcovers.sort();
                let gaps = gaps_between(*tfirst, &merge_spans(tcovers), from_h, to_h);
                if !gaps.is_empty() {
                    tool_gaps.push((tn.clone(), gaps));
                }
            }
            computers.push(json!({
                "computer": cn,
                "oldestMs": start.map(|h| h as u64 * HOUR_MS),
                "newestMs": last.map(|h| h as u64 * HOUR_MS),
                "lastReadMs": last_read,
                "covered": !merged.is_empty(),
                "gaps": gaps.iter().map(|(a, b)| json!([*a as u64 * HOUR_MS, *b as u64 * HOUR_MS])).collect::<Vec<_>>(),
                "toolGaps": tool_gaps.iter().map(|(tool, gaps)| json!({
                    "tool": tool,
                    "gaps": gaps.iter().map(|(a, b)| json!([*a as u64 * HOUR_MS, *b as u64 * HOUR_MS])).collect::<Vec<_>>(),
                })).collect::<Vec<_>>(),
            }));
        }
        Ok(json!({ "sources": out, "computers": computers }))
    })
}

fn merge_spans(mut spans: Vec<(u32, u32)>) -> Vec<(u32, u32)> {
    let mut merged: Vec<(u32, u32)> = Vec::new();
    for (a, b) in spans.drain(..) {
        match merged.last_mut() {
            Some(m) if a <= m.1 => m.1 = m.1.max(b),
            _ => merged.push((a, b)),
        }
    }
    merged
}

fn gaps_between(first: Option<u32>, merged: &[(u32, u32)], from_h: u32, to_h: u32) -> Vec<(u32, u32)> {
    let mut gaps = Vec::new();
    let Some(start) = [first, merged.first().map(|m| m.0)].into_iter().flatten().min() else {
        return gaps;
    };
    let mut at = from_h.max(start);
    for (a, b) in merged {
        if *b <= at {
            continue;
        }
        if *a > at {
            gaps.push((at, (*a).min(to_h)));
        }
        at = at.max(*b);
        if at >= to_h {
            break;
        }
    }
    if at < to_h {
        gaps.push((at, to_h));
    }
    gaps.retain(|(a, b)| a < b);
    gaps
}

pub fn oldest(engine: &Engine) -> Result<Json> {
    engine.with_db(|db| {
        let read = db.begin_read()?;
        let table = read.open_table(ACT_SOURCE)?;
        let mut oldest: Option<u32> = None;
        for item in table.iter()? {
            let (_, v) = item?;
            let src: SourceRow = db::unpack(v.value())?;
            if let Some(h) = src.first_h {
                oldest = Some(oldest.map_or(h, |o| o.min(h)));
            }
        }
        Ok(json!(oldest.map(|h| h as u64 * HOUR_MS)))
    })
}

pub fn models(engine: &Engine) -> Result<Json> {
    engine.with_db(|db| {
        let read = db.begin_read()?;
        let dict = read.open_table(ACT_DICT)?;
        let names = |kind: u8| -> Result<Vec<String>> {
            let lo = Key::new().u8(kind).u32(0);
            let hi = Key::new().u8(kind).u32(u32::MAX);
            let mut out = Vec::new();
            for item in dict.range(lo.as_slice()..=hi.as_slice())? {
                let (_, v) = item?;
                out.push(String::from_utf8_lossy(v.value()).into_owned());
            }
            Ok(out)
        };
        Ok(json!({ "models": names(K_MODEL)?, "routes": names(K_ROUTE)? }))
    })
}

pub fn counts(engine: &Engine) -> Result<Json> {
    engine.with_db(|db| {
        let read = db.begin_read()?;
        let mut cells = 0u64;
        let mut bytes = 0u64;
        for item in read.open_table(ACT_HOUR)?.iter()? {
            let (_, v) = item?;
            bytes += v.value().len() as u64;
            cells += decode_cells(v.value())?.len() as u64;
        }
        let mut messages = 0u64;
        for item in read.open_table(ACT_MSG)?.iter()? {
            let (_, v) = item?;
            messages += decode_msgs(v.value())?.len() as u64;
        }
        Ok(json!({
            "dayValues": read.open_table(ACT_HOUR)?.len()?,
            "cells": cells,
            "cellBytes": bytes,
            "messages": messages,
            "sessions": read.open_table(ACT_SESSION)?.len()?,
            "covers": read.open_table(ACT_COVER)?.len()?,
            "scans": read.open_table(ACT_SCAN)?.len()?,
            "closedDays": read.open_table(ACT_DAY_CLOSED)?.len()?,
            "sources": read.open_table(ACT_SOURCE)?.len()?,
        }))
    })
}

pub fn dump_cells(engine: &Engine) -> Result<Vec<(String, String, CellEv)>> {
    engine.with_db(|db| {
        let read = db.begin_read()?;
        let dict = read.open_table(ACT_DICT)?;
        let mut names = Names::new(&dict);
        let mut out = Vec::new();
        for item in read.open_table(ACT_HOUR)?.iter()? {
            let (k, v) = item?;
            let day = db::be_u32(k.value(), 0);
            let (c, t) = (db::be_u32(k.value(), 4), db::be_u32(k.value(), 8));
            let (cn, tn) = (names.get(K_COMPUTER, c)?, names.get(K_TOOL, t)?);
            for cell in decode_cells(v.value())? {
                let mut text = |kind: u8, id: u32| -> Result<Option<String>> {
                    if id == 0 && kind != K_ROUTE {
                        Ok(None)
                    } else {
                        names.get(kind, id).map(Some)
                    }
                };
                out.push((cn.clone(), tn.clone(), ev_from_cell(&mut text, day, &cell)?));
            }
        }
        out.sort_by(|a, b| {
            (
                a.0.clone(),
                a.1.clone(),
                a.2.h,
                a.2.s.clone(),
                a.2.r.clone(),
                a.2.m.clone(),
            )
                .cmp(&(
                    b.0.clone(),
                    b.1.clone(),
                    b.2.h,
                    b.2.s.clone(),
                    b.2.r.clone(),
                    b.2.m.clone(),
                ))
        });
        Ok(out)
    })
}

pub fn dump_messages(engine: &Engine) -> Result<Vec<(String, String, MsgEv)>> {
    engine.with_db(|db| {
        let read = db.begin_read()?;
        let dict = read.open_table(ACT_DICT)?;
        let mut names = Names::new(&dict);
        let mut out = Vec::new();
        for item in read.open_table(ACT_MSG)?.iter()? {
            let (k, v) = item?;
            let day = db::be_u32(k.value(), 0);
            let (c, t, hour) = (db::be_u32(k.value(), 4), db::be_u32(k.value(), 8), k.value()[12]);
            let (cn, tn) = (names.get(K_COMPUTER, c)?, names.get(K_TOOL, t)?);
            for rec in decode_msgs(v.value())? {
                let mut text = |kind: u8, id: u32| -> Result<Option<String>> {
                    if id == 0 && kind != K_MSG_ROUTE {
                        Ok(None)
                    } else {
                        names.get(kind, id).map(Some)
                    }
                };
                out.push((cn.clone(), tn.clone(), ev_from_msg(&mut text, day, hour, &rec)?));
            }
        }
        out.sort_by(|a, b| {
            (a.0.clone(), a.1.clone(), a.2.at, a.2.k.clone()).cmp(&(b.0.clone(), b.1.clone(), b.2.at, b.2.k.clone()))
        });
        Ok(out)
    })
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MessagesQuery {
    pub computer: String,
    pub tool: String,
    pub from_ms: u64,
    pub to_ms: u64,
    #[serde(default)]
    pub limit: Option<usize>,
}

const MAX_MSG_QUERY: usize = 20_000;

fn usd_json(v: Option<u64>) -> Json {
    v.map(|n| json!(n as f64 / 1e9)).unwrap_or(Json::Null)
}

pub fn messages(engine: &Engine, q: &MessagesQuery) -> Result<Json> {
    if !contract::ident_ok(&q.computer) || !contract::ident_ok(&q.tool) {
        fail!("invalid", "computer and tool are lower-case identifiers");
    }
    let limit = q.limit.unwrap_or(1000).clamp(1, MAX_MSG_QUERY);
    engine.with_db(|db| {
        let read = db.begin_read()?;
        let rev = read.open_table(ACT_DICT_REV)?;
        let (Some(c), Some(t)) = (
            db::lookup_id(&rev, K_COMPUTER, &q.computer)?,
            db::lookup_id(&rev, K_TOOL, &q.tool)?,
        ) else {
            return Ok(json!({ "messages": [], "truncated": false }));
        };
        drop(rev);
        let dict = read.open_table(ACT_DICT)?;
        let mut names = Names::new(&dict);
        let table = read.open_table(ACT_MSG)?;
        let first_day = (q.from_ms / DAY_MS) as u32;
        let last_day = (q.to_ms / DAY_MS) as u32;
        let lo = Key::new().u32(first_day).u32(c).u32(t);
        let hi = Key::new().u32(last_day).u32(c).u32(t).u8(u8::MAX);
        let mut out: Vec<Json> = Vec::new();
        let mut truncated = false;
        'blocks: for item in table.range(lo.as_slice()..=hi.as_slice())? {
            let (k, v) = item?;
            if !source_matches(k.value(), c, t) {
                continue;
            }
            let day = db::be_u32(k.value(), 0);
            let hour = k.value()[12];
            for rec in decode_msgs(v.value())? {
                let at = day as u64 * DAY_MS + hour as u64 * HOUR_MS + rec.off as u64;
                if at < q.from_ms || at > q.to_ms {
                    continue;
                }
                if out.len() >= limit {
                    truncated = true;
                    break 'blocks;
                }
                out.push(json!({
                    "at": crate::usage::iso(at as i64),
                    "key": hex8(&rec.key),
                    "sessionKey": session_hex(&rec.session),
                    "thread": names.opt(K_THREAD, rec.thread)?,
                    "route": names.get(K_MSG_ROUTE, rec.route)?,
                    "modelRaw": names.get(K_MSG_MODEL, rec.model)?,
                    "effort": names.opt(K_MSG_EFFORT, rec.effort)?,
                    "accountKey": names.opt(K_MSG_ACCOUNT, rec.account)?,
                    "inputTokens": rec.i,
                    "outputTokens": rec.o,
                    "cacheCreationTokens": rec.cw,
                    "cacheReadTokens": rec.cr,
                    "reasoningOutputTokens": rec.reasoning,
                    "loggedCostUsd": usd_json(rec.logged),
                    "costUsd": usd_json(rec.cost),
                    "fallbackCostUsd": usd_json(rec.fallback),
                }));
            }
        }
        Ok(json!({ "messages": out, "truncated": truncated }))
    })
}

fn source_matches(key: &[u8], computer: u32, tool: u32) -> bool {
    db::be_u32(key, 4) == computer && db::be_u32(key, 8) == tool
}

#[derive(Default, Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HourTotals {
    pub cells: usize,
    pub tokens: u64,
    pub messages: usize,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HourDiffKind {
    Higher,
    Lower,
    MissingInStore,
    MissingInReread,
}

impl HourDiffKind {
    pub fn as_str(self) -> &'static str {
        match self {
            HourDiffKind::Higher => "higher",
            HourDiffKind::Lower => "lower",
            HourDiffKind::MissingInStore => "missing_in_store",
            HourDiffKind::MissingInReread => "missing_in_reread",
        }
    }
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HourDiff {
    pub hour: u32,
    pub kind: HourDiffKind,
    pub stored_cells: usize,
    pub stored_tokens: u64,
    pub reread_cells: usize,
    pub reread_tokens: u64,
}

#[derive(Default, Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReimportResult {
    pub before: HourTotals,
    pub after: HourTotals,
    pub messages_added: usize,
    pub messages_unchanged: usize,
    pub message_conflicts: usize,
    pub messages_skipped_without_cells: usize,
    pub events: usize,
    pub hour_diffs: Vec<HourDiff>,
    pub dry_run: bool,
}

#[derive(Serialize)]
struct ReimportMsgsEv<'a> {
    c: &'a str,
    t: &'a str,
    put: Vec<MsgEv>,
}

pub fn hour_totals(engine: &Engine, computer: &str, tool: &str, from_h: u32, to_h: u32) -> Result<HourTotals> {
    engine.with_db(|db| read_hour_totals(&db.begin_read()?, computer, tool, from_h..=to_h))
}

fn read_hour_totals(
    read: &ReadTransaction,
    computer: &str,
    tool: &str,
    range: std::ops::RangeInclusive<u32>,
) -> Result<HourTotals> {
    let mut totals = HourTotals::default();
    let rev = read.open_table(ACT_DICT_REV)?;
    let (Some(c), Some(t)) = (
        db::lookup_id(&rev, K_COMPUTER, computer)?,
        db::lookup_id(&rev, K_TOOL, tool)?,
    ) else {
        return Ok(totals);
    };
    let hours = read.open_table(ACT_HOUR)?;
    let messages = read.open_table(ACT_MSG)?;
    for day in range.start() / 24..=range.end() / 24 {
        let midnight = day * 24;
        let first = range.start().saturating_sub(midnight) as u8;
        let last = (range.end() - midnight).min(23) as u8;
        let day_cells = hours
            .get(day_key(day, c, t).as_slice())?
            .map(|v| decode_cells(v.value()))
            .transpose()?
            .unwrap_or_default();
        for cell in &day_cells {
            if (first..=last).contains(&cell.hour) {
                totals.cells += 1;
                totals.tokens += cell.tokens();
            }
        }
        let lo = msg_key(day, c, t, first);
        let hi = msg_key(day, c, t, last);
        for item in messages.range(lo.as_slice()..=hi.as_slice())? {
            let (_, v) = item?;
            totals.messages += decode_msgs(v.value())?.len();
        }
    }
    Ok(totals)
}

fn classify_hour_diff(
    hour: u32,
    stored_cells: usize,
    stored_tokens: u64,
    reread_cells: usize,
    reread_tokens: u64,
) -> Option<HourDiff> {
    let kind = match (stored_cells > 0, reread_cells > 0) {
        (false, false) => return None,
        (false, true) => HourDiffKind::MissingInStore,
        (true, false) => HourDiffKind::MissingInReread,
        (true, true) => match (reread_tokens, reread_cells).cmp(&(stored_tokens, stored_cells)) {
            std::cmp::Ordering::Greater => HourDiffKind::Higher,
            std::cmp::Ordering::Less => HourDiffKind::Lower,
            std::cmp::Ordering::Equal => return None,
        },
    };
    Some(HourDiff {
        hour,
        kind,
        stored_cells,
        stored_tokens,
        reread_cells,
        reread_tokens,
    })
}

fn same_msg_value(stored: &MsgEv, incoming: &MsgEv) -> bool {
    stored.at == incoming.at
        && stored.k == incoming.k
        && stored.s == session_hex(&session_bytes(incoming.s.as_deref()))
        && stored.th == incoming.th
        && stored.r == incoming.r
        && stored.m == incoming.m
        && stored.e == incoming.e
        && stored.a == incoming.a
        && stored.i == incoming.i
        && stored.o == incoming.o
        && stored.cw == incoming.cw
        && stored.cr == incoming.cr
        && stored.rs == incoming.rs
        && stored.ln == incoming.ln
        && stored.cn == incoming.cn
        && stored.fb == incoming.fb
}

fn preview_against_empty(p: &Prepared<'_>, from_h: u32, to_h: u32) -> ReimportResult {
    let mut hour_diffs = Vec::new();
    for (&h, cells) in p.hours.range(from_h..=to_h) {
        let reread_tokens: u64 = cells.iter().map(|e| e.i + e.o + e.cw + e.cr).sum();
        if let Some(diff) = classify_hour_diff(h, 0, 0, cells.len(), reread_tokens) {
            hour_diffs.push(diff);
        }
    }
    let skipped_without_cells: usize = p.msgs.range(from_h..=to_h).map(|(_, list)| list.len()).sum();
    ReimportResult {
        before: HourTotals::default(),
        after: HourTotals::default(),
        messages_added: 0,
        messages_unchanged: 0,
        message_conflicts: 0,
        messages_skipped_without_cells: skipped_without_cells,
        events: 0,
        hour_diffs,
        dry_run: true,
    }
}

fn prepare_reimport(report: &Report, from_h: u32, to_h: u32) -> Result<Prepared<'_>> {
    if from_h > to_h || to_h - from_h > 24 * 366 * 10 {
        fail!("invalid", "the re-import range is inverted or over ten years");
    }
    prepare(report, Some(from_h..=to_h))
}

fn reimport_preview(
    read: Option<&ReadTransaction>,
    p: &Prepared<'_>,
    from_h: u32,
    to_h: u32,
) -> Result<ReimportResult> {
    let Some(read) = read else {
        return Ok(preview_against_empty(p, from_h, to_h));
    };
    let report = p.checked.report;
    let rev = read.open_table(ACT_DICT_REV)?;
    let (Some(c), Some(t)) = (
        db::lookup_id(&rev, K_COMPUTER, &report.computer)?,
        db::lookup_id(&rev, K_TOOL, &report.tool)?,
    ) else {
        return Ok(preview_against_empty(p, from_h, to_h));
    };
    let hours = read.open_table(ACT_HOUR)?;
    let messages = read.open_table(ACT_MSG)?;
    let locations = read.open_table(ACT_MSG_LOCATION)?;
    let dict = read.open_table(ACT_DICT)?;
    let mut names = Names::new(&dict);
    let mut text = |kind, id| names.opt(kind, id);
    let mut before = HourTotals::default();
    let mut messages_added = 0usize;
    let mut messages_unchanged = 0usize;
    let mut message_conflicts = 0usize;
    let mut messages_skipped_without_cells = 0usize;
    let mut hour_diffs = Vec::new();
    for day in from_h / 24..=to_h / 24 {
        let midnight = day * 24;
        let first = from_h.saturating_sub(midnight) as u8;
        let last = (to_h - midnight).min(23) as u8;
        let day_cells = hours
            .get(day_key(day, c, t).as_slice())?
            .map(|v| decode_cells(v.value()))
            .transpose()?
            .unwrap_or_default();
        let mut cells = day_cells.as_slice();
        cells = &cells[cells.partition_point(|cell| cell.hour < first)..];
        let mut msg_blocks: BTreeMap<u8, Vec<MsgRec>> = BTreeMap::new();
        let lo = msg_key(day, c, t, first);
        let hi = msg_key(day, c, t, last);
        for item in messages.range(lo.as_slice()..=hi.as_slice())? {
            let (k, v) = item?;
            let hour = k.value()[12];
            msg_blocks.insert(hour, decode_msgs(v.value())?);
        }
        for hour in first..=last {
            let h = midnight + u32::from(hour);
            let (current_cells, remaining) = cells.split_at(cells.partition_point(|cell| cell.hour == hour));
            cells = remaining;
            let current_msgs = msg_blocks.remove(&hour).unwrap_or_default();
            let stored_tokens: u64 = current_cells.iter().map(Cell::tokens).sum();
            before.cells += current_cells.len();
            before.tokens += stored_tokens;
            before.messages += current_msgs.len();

            let incoming_cells = p.hours.get(&h).map(Vec::as_slice).unwrap_or_default();
            let reread_tokens: u64 = incoming_cells.iter().map(|e| e.i + e.o + e.cw + e.cr).sum();
            if let Some(diff) = classify_hour_diff(
                h,
                current_cells.len(),
                stored_tokens,
                incoming_cells.len(),
                reread_tokens,
            ) {
                hour_diffs.push(diff);
            }

            if let Some(incoming_msgs) = p.msgs.get(&h) {
                if current_cells.is_empty() {
                    messages_skipped_without_cells += incoming_msgs.len();
                    continue;
                }
                let stored_by_key: BTreeMap<[u8; 8], &MsgRec> = current_msgs.iter().map(|m| (m.key, m)).collect();
                for ev in incoming_msgs {
                    let key = session_bytes(Some(&ev.k));
                    match stored_by_key.get(&key) {
                        None if locations.get(msg_identity(c, t, &key).as_slice())?.is_some() => {
                            message_conflicts += 1;
                        }
                        None => messages_added += 1,
                        Some(rec) => {
                            let stored_ev = ev_from_msg(&mut text, day, hour, rec)?;
                            if same_msg_value(&stored_ev, ev) {
                                messages_unchanged += 1;
                            } else {
                                message_conflicts += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    let after = HourTotals {
        cells: before.cells,
        tokens: before.tokens,
        messages: before.messages + messages_added,
    };
    Ok(ReimportResult {
        before,
        after,
        messages_added,
        messages_unchanged,
        message_conflicts,
        messages_skipped_without_cells,
        events: 0,
        hour_diffs,
        dry_run: true,
    })
}

pub fn preview_reimport_hours(
    dir: &std::path::Path,
    report: &Report,
    from_h: u32,
    to_h: u32,
) -> Result<ReimportResult> {
    let p = prepare_reimport(report, from_h, to_h)?;
    let db = engine::open_read_only(dir)?;
    let read = db.map(|db| db.begin_read()).transpose()?;
    reimport_preview(read.as_ref(), &p, from_h, to_h)
}

pub fn reimport_hours(
    engine: &Engine,
    report: &Report,
    from_h: u32,
    to_h: u32,
    dry_run: bool,
) -> Result<ReimportResult> {
    let p = prepare_reimport(report, from_h, to_h)?;
    if dry_run {
        return engine.with_db(|db| reimport_preview(Some(&db.begin_read()?), &p, from_h, to_h));
    }
    let mut logs = engine.lock_logs()?;
    let mut result = engine.with_db(|db| reimport_preview(Some(&db.begin_read()?), &p, from_h, to_h))?;
    result.dry_run = false;
    if result.messages_added == 0 {
        return Ok(result);
    }
    let (added, events) = engine.commit_locked(&mut logs, LogId::Ledger, |batch| {
        let msg_puts = decide_additive_messages(batch.txn, &p, from_h, to_h)?;
        let added = msg_puts.len();
        let events = push_reimport_messages(batch, &report.computer, &report.tool, msg_puts)?;
        Ok((added, events))
    })?;
    drop(logs);
    result.messages_added = added;
    result.events = events;
    result.after = hour_totals(engine, &report.computer, &report.tool, from_h, to_h)?;
    Ok(result)
}

fn decide_additive_messages(txn: &WriteTransaction, p: &Prepared<'_>, from_h: u32, to_h: u32) -> Result<Vec<MsgEv>> {
    let r = p.checked.report;
    let ids = {
        let rev = txn.open_table(ACT_DICT_REV)?;
        (
            db::lookup_id(&rev, K_COMPUTER, &r.computer)?,
            db::lookup_id(&rev, K_TOOL, &r.tool)?,
        )
    };
    let (Some(c), Some(t)) = ids else {
        return Ok(Vec::new());
    };
    let locations = txn.open_table(ACT_MSG_LOCATION)?;
    let mut days: BTreeMap<u32, u32> = BTreeMap::new();
    let mut puts = Vec::new();
    for (&h, list) in p.msgs.range(from_h..=to_h) {
        let (day, hour) = (h / 24, (h % 24) as u8);
        let mask = match days.entry(day) {
            std::collections::btree_map::Entry::Occupied(entry) => *entry.get(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                let hours = load_day(txn, day, c, t)?
                    .into_iter()
                    .fold(0u32, |bits, cell| bits | (1u32 << cell.hour));
                *entry.insert(hours)
            }
        };
        if mask & (1u32 << hour) == 0 {
            continue;
        }
        for ev in list {
            let key = session_bytes(Some(&ev.k));
            if locations.get(msg_identity(c, t, &key).as_slice())?.is_none() {
                puts.push(ev.clone());
            }
        }
    }
    Ok(puts)
}

fn push_reimport_messages(batch: &mut engine::Batch<'_>, c: &str, t: &str, puts: Vec<MsgEv>) -> Result<usize> {
    let mut events = 0;
    let mut puts = puts.into_iter().peekable();
    while puts.peek().is_some() {
        let put: Vec<MsgEv> = puts.by_ref().take(MSGS_PER_EVENT).collect();
        let source_at_ms = put.iter().map(|x| x.at).min();
        let ev = ReimportMsgsEv { c, t, put };
        let mut event = Event::new(
            "activity.messages",
            now_ms(),
            msgpack::from_json(&serde_json::to_value(&ev)?)?,
        );
        event.source_at_ms = source_at_ms;
        batch.push(event)?;
        events += 1;
    }
    Ok(events)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn msgs_round_trip() {
        let msgs = vec![
            MsgRec {
                off: 61_500,
                key: [1, 2, 3, 4, 5, 6, 7, 8],
                session: [8, 7, 6, 5, 4, 3, 2, 1],
                thread: 3,
                route: 1,
                model: 2,
                effort: 0,
                account: 7,
                i: 10,
                o: 5,
                cw: 0,
                cr: 900,
                reasoning: Some(4),
                logged: None,
                cost: Some(1234),
                fallback: Some(0),
            },
            MsgRec {
                off: 0,
                key: [9; 8],
                session: NO_SESSION,
                thread: 0,
                route: 1,
                model: 2,
                effort: 2,
                account: 0,
                i: 0,
                o: 1,
                cw: 2,
                cr: 3,
                reasoning: None,
                logged: Some(55),
                cost: None,
                fallback: None,
            },
        ];
        let mut sorted = msgs.clone();
        sorted.sort_by_key(|m| (m.off, m.key));
        assert_eq!(decode_msgs(&encode_msgs(&msgs).unwrap()).unwrap(), sorted);
        assert!(decode_msgs(&[]).is_err());
        assert!(decode_msgs(&[1, 2, 3]).is_err());
        assert!(decode_msgs(&[9, 2, 3]).is_err());

        let mut latest = msgs[0].clone();
        latest.off += 1;
        latest.i += 1;
        let mut replacement = msgs[1].clone();
        replacement.off += 2;
        replacement.o += 2;
        let changes = MessageHourChanges {
            clear: false,
            remove: BTreeSet::from([replacement.key]),
            put: BTreeMap::from([(replacement.key, replacement.clone())]),
        };
        let kept = changes.merge(vec![msgs[0].clone(), msgs[1].clone(), latest.clone()]);
        assert_eq!(
            encode_msgs(&kept).unwrap(),
            encode_msgs(&[latest, replacement]).unwrap()
        );
    }

    #[test]
    fn cells_round_trip() {
        let cells = vec![
            Cell {
                hour: 3,
                session: [1, 2, 3, 4, 5, 6, 7, 8],
                route: 1,
                model: 2,
                effort: 0,
                account: 0,
                i: 5,
                o: 6,
                cw: 0,
                cr: 900,
                reasoning: None,
                logged: Some(0),
                cost: Some(1234),
                fallback: None,
                events: Some(3),
                quality: 0,
            },
            Cell {
                hour: 0,
                session: NO_SESSION,
                route: 1,
                model: 3,
                effort: 2,
                account: 7,
                i: 0,
                o: 1,
                cw: 2,
                cr: 3,
                reasoning: Some(1),
                logged: None,
                cost: None,
                fallback: Some(9),
                events: None,
                quality: 1,
            },
        ];
        let bytes = encode_cells(&cells);
        let mut back = decode_cells(&bytes).unwrap();
        back.sort_by_key(|c| c.id());
        let mut want = cells.clone();
        want.sort_by_key(|c| c.id());
        assert_eq!(back, want);
        assert!(decode_cells(&bytes[..bytes.len() - 1]).is_err());
    }

    #[test]
    fn version_one_values_read_as_quality_zero() {
        let cell = Cell {
            hour: 1,
            session: NO_SESSION,
            route: 0,
            model: 1,
            effort: 0,
            account: 0,
            i: 1,
            o: 2,
            cw: 0,
            cr: 0,
            reasoning: None,
            logged: None,
            cost: None,
            fallback: None,
            events: None,
            quality: 0,
        };
        let mut v1 = encode_cells(std::slice::from_ref(&cell));
        v1[0] = 1;
        v1.pop();
        assert_eq!(decode_cells(&v1).unwrap(), vec![cell]);
    }
}
