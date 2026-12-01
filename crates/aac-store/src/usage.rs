//! Usage readings (docs/store.md phase 1): the sampler's observations become `usage.sampled`
//! (something changed) or `usage.seen` (unchanged, at most once per five-minute bucket), and the
//! usage projector keeps readings as spans, account states, reset periods and rollups.

use crate::db::{self, Bytes, Index, Key};
use crate::engine::{Batch, DAY_MS, Engine, LogId, Projector, ReplayReadings, begin, civil_from_days, now_ms};
use crate::error::Result;
use crate::event::Event;
use crate::fail;
use crate::log::Finding;
use crate::msgpack;
use crate::pack;
use redb::{ReadableDatabase, ReadableTable, ReadableTableMetadata, WriteTransaction};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};

pub const HOUR_MS: u64 = 3_600_000;
const BUCKET_MS: u64 = 5 * 60_000;
/// Readings further apart than this are a gap, not coverage.
const COVER_GAP_MS: u64 = 10 * 60_000;
const RESET_SHIFT_MS: u64 = 10 * 60_000;
const RESET_DROP_POINTS: f64 = 1.0;
const MAX_WINDOWS: usize = 256;
/// A day closes this long after it ends, so late samples of that day still count.
const CLOSE_GRACE_MS: u64 = 2 * HOUR_MS;
const PRUNE_BATCH: usize = 10_000;
const DAY_CLOSED_SERIES_PER_EVENT: usize = 128;
const STATUSES: [&str; 5] = ["ok", "cached", "unavailable", "error", "needs_sign_in"];
const PLATFORMS: [&str; 3] = ["ubuntu", "mac", "windows"];

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default, deny_unknown_fields)]
pub struct AccountObs {
    pub identity: String,
    pub provider: String,
    pub account_id: String,
    pub plan: Option<String>,
    pub platform: String,
    pub source: String,
    pub status: String,
    pub is_active: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default, deny_unknown_fields)]
pub struct WindowObs {
    pub identity: String,
    pub key: String,
    pub label: String,
    pub kind: Option<String>,
    pub unit: Option<String>,
    pub used_pct: Option<f64>,
    pub remaining_pct: Option<f64>,
    pub used: Option<f64>,
    pub limit: Option<f64>,
    pub remaining: Option<f64>,
    pub reset_at_ms: Option<i64>,
    pub expires_at_ms: Option<i64>,
    pub window_minutes: Option<f64>,
    pub unlimited: Option<bool>,
    pub enabled: Option<bool>,
    pub cached_sampled_at_ms: Option<i64>,
    pub pool_id: Option<String>,
    pub pool_id_source: Option<String>,
    pub pool_label: Option<String>,
    pub model_ids: Option<Vec<String>>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Sampled {
    pub account: AccountObs,
    pub sampled_at_ms: i64,
    pub observed_at_ms: i64,
    pub windows: Vec<WindowObs>,
    pub import_ref: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Seen {
    pub account_identity: String,
    pub sampled_at_ms: i64,
    pub observed_at_ms: i64,
    pub import_ref: Option<String>,
}

/// One `usage.sampled` event: every changed account of one sampling tick.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default, deny_unknown_fields)]
pub struct SampledBatch {
    pub observations: Vec<Sampled>,
}

/// One `usage.seen` event: every unchanged account of one sampling tick.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default, deny_unknown_fields)]
pub struct SeenBatch {
    pub accounts: Vec<Seen>,
}

/// At most this many accounts share one event.
const ACCOUNTS_PER_EVENT: usize = 64;

/// A persisted string: bounded, no control characters, nothing shaped like a credential.
pub(crate) fn text_ok(s: &str, max: usize) -> bool {
    !s.is_empty() && s.len() <= max && !s.chars().any(|c| c.is_control()) && !crate::secret::looks_secret(s)
}

fn opt_text_ok(s: &Option<String>, max: usize) -> bool {
    s.as_ref().map(|v| text_ok(v, max)).unwrap_or(true)
}

/// An account id: as `text_ok`, except that exactly `<provider>:<email address>` is an account
/// id, not userinfo (`secret::account_id_looks_secret`).
fn account_id_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && !s.chars().any(|c| c.is_control()) && !crate::secret::account_id_looks_secret(s)
}

impl Sampled {
    pub fn validate(&self) -> Result<()> {
        let a = &self.account;
        let hex = a.identity.len() == 64
            && a.identity
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase());
        if !hex
            || !text_ok(&a.identity, 64)
            || !text_ok(&a.provider, 64)
            || !account_id_ok(&a.account_id)
            || !opt_text_ok(&a.plan, 80)
            || !PLATFORMS.contains(&a.platform.as_str())
            || !STATUSES.contains(&a.status.as_str())
            || !text_ok(&a.source, 120)
            || self.sampled_at_ms < 0
            || self.observed_at_ms < 0
            || self.windows.len() > MAX_WINDOWS
            || !opt_text_ok(&self.import_ref, 512)
        {
            fail!("invalid", "observation fails validation");
        }
        if !self.windows.iter().all(window_ok) {
            fail!("invalid", "window fails validation");
        }
        Ok(())
    }

    /// What decides "unchanged": the windows (every field, in order) and the account's source,
    /// platform and active flag, as the JSON history compared them.
    fn digest(&self) -> Result<String> {
        let basis = json!({
            "windows": serde_json::to_value(&self.windows)?,
            "source": self.account.source,
            "platform": self.account.platform,
            "active": self.account.is_active,
        });
        Ok(crate::fsx::sha256_hex(&msgpack::encode(&msgpack::from_json(&basis)?)?))
    }
}

/// Every persisted string of a window passes the text checks.
fn window_ok(w: &WindowObs) -> bool {
    let models_ok = w
        .model_ids
        .as_ref()
        .map(|m| m.len() <= 64 && m.iter().all(|x| text_ok(x, 160)))
        .unwrap_or(true);
    text_ok(&w.identity, 512)
        && text_ok(&w.key, 64)
        && text_ok(&w.label, 80)
        && opt_text_ok(&w.kind, 32)
        && opt_text_ok(&w.unit, 40)
        && opt_text_ok(&w.pool_id, 160)
        && opt_text_ok(&w.pool_id_source, 64)
        && opt_text_ok(&w.pool_label, 80)
        && models_ok
}

// ----------------------------------------------------------------------------- stored values

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Vals {
    pub cached: bool,
    pub unlimited: Option<bool>,
    pub enabled: Option<bool>,
    pub used_pct: Option<f64>,
    pub remaining_pct: Option<f64>,
    pub used: Option<f64>,
    pub limit: Option<f64>,
    pub remaining: Option<f64>,
    pub reset_at: Option<i64>,
    pub expires_at: Option<i64>,
    pub window_minutes: Option<f64>,
    pub cached_sampled_at: Option<i64>,
}

impl Vals {
    fn from_obs(w: &WindowObs) -> Vals {
        Vals {
            cached: w.cached_sampled_at_ms.is_some(),
            unlimited: w.unlimited,
            enabled: w.enabled,
            used_pct: w.used_pct,
            remaining_pct: w.remaining_pct,
            used: w.used,
            limit: w.limit,
            remaining: w.remaining,
            reset_at: w.reset_at_ms,
            expires_at: w.expires_at_ms,
            window_minutes: w.window_minutes,
            cached_sampled_at: w.cached_sampled_at_ms,
        }
    }

    fn same(&self, other: &Vals) -> bool {
        let f = |a: Option<f64>, b: Option<f64>| a.map(f64::to_bits) == b.map(f64::to_bits);
        self.cached == other.cached
            && self.unlimited == other.unlimited
            && self.enabled == other.enabled
            && f(self.used_pct, other.used_pct)
            && f(self.remaining_pct, other.remaining_pct)
            && f(self.used, other.used)
            && f(self.limit, other.limit)
            && f(self.remaining, other.remaining)
            && self.reset_at == other.reset_at
            && self.expires_at == other.expires_at
            && f(self.window_minutes, other.window_minutes)
            && self.cached_sampled_at == other.cached_sampled_at
    }
}

/// A reading span: the same values observed from its start time through `last_seen`. The open
/// span of each series lives only in `latest`; it enters its `reading_day` value when it closes,
/// so an unchanged sighting rewrites one small row and a change rewrites one day value.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Row {
    pub vals: Vals,
    pub last_seen: u64,
}

const ROW_HEADER: usize = 12;

impl Row {
    pub fn encode(&self) -> Vec<u8> {
        let v = &self.vals;
        let mut out = Vec::with_capacity(64);
        out.push(1);
        let mut flags = 0u8;
        if v.cached {
            flags |= 1;
        }
        if let Some(u) = v.unlimited {
            flags |= 2 | if u { 4 } else { 0 };
        }
        if let Some(e) = v.enabled {
            flags |= 8 | if e { 16 } else { 0 };
        }
        out.push(flags);
        let floats = [v.used_pct, v.remaining_pct, v.used, v.limit, v.remaining];
        let times = [v.reset_at, v.expires_at];
        let mut mask = 0u16;
        for (i, f) in floats.iter().enumerate() {
            if f.is_some() {
                mask |= 1 << i;
            }
        }
        for (i, t) in times.iter().enumerate() {
            if t.is_some() {
                mask |= 1 << (5 + i);
            }
        }
        if v.window_minutes.is_some() {
            mask |= 1 << 7;
        }
        if v.cached_sampled_at.is_some() {
            mask |= 1 << 8;
        }
        out.extend_from_slice(&mask.to_be_bytes());
        out.extend_from_slice(&self.last_seen.to_be_bytes());
        for f in floats.iter().flatten() {
            out.extend_from_slice(&f.to_be_bytes());
        }
        for t in times.iter().flatten() {
            out.extend_from_slice(&t.to_be_bytes());
        }
        if let Some(m) = v.window_minutes {
            out.extend_from_slice(&m.to_be_bytes());
        }
        if let Some(c) = v.cached_sampled_at {
            out.extend_from_slice(&c.to_be_bytes());
        }
        out
    }

    pub fn decode(b: &[u8]) -> Result<Row> {
        if b.len() < ROW_HEADER || b[0] != 1 {
            fail!("corrupt", "reading value");
        }
        let flags = b[1];
        let mask = u16::from_be_bytes([b[2], b[3]]);
        let mut at = ROW_HEADER;
        let mut next8 = || -> Result<[u8; 8]> {
            if at + 8 > b.len() {
                fail!("corrupt", "reading value is short");
            }
            let v: [u8; 8] = b[at..at + 8].try_into().unwrap();
            at += 8;
            Ok(v)
        };
        let mut floats = [None; 5];
        for (i, slot) in floats.iter_mut().enumerate() {
            if mask & (1 << i) != 0 {
                *slot = Some(f64::from_be_bytes(next8()?));
            }
        }
        let mut times = [None; 2];
        for (i, slot) in times.iter_mut().enumerate() {
            if mask & (1 << (5 + i)) != 0 {
                *slot = Some(i64::from_be_bytes(next8()?));
            }
        }
        let window_minutes = if mask & (1 << 7) != 0 {
            Some(f64::from_be_bytes(next8()?))
        } else {
            None
        };
        let cached_sampled_at = if mask & (1 << 8) != 0 {
            Some(i64::from_be_bytes(next8()?))
        } else {
            None
        };
        Ok(Row {
            vals: Vals {
                cached: flags & 1 != 0,
                unlimited: if flags & 2 != 0 { Some(flags & 4 != 0) } else { None },
                enabled: if flags & 8 != 0 { Some(flags & 16 != 0) } else { None },
                used_pct: floats[0],
                remaining_pct: floats[1],
                used: floats[2],
                limit: floats[3],
                remaining: floats[4],
                reset_at: times[0],
                expires_at: times[1],
                window_minutes,
                cached_sampled_at,
            },
            last_seen: db::be_u64(b, 4),
        })
    }
}

/// Hourly and daily rollup (docs/store.md 3.1).
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Rollup {
    pub consumed: f64,
    pub credits_spent: f64,
    pub credits_added: f64,
    pub first_used: Option<f64>,
    pub last_used: Option<f64>,
    pub min_used: Option<f64>,
    pub max_used: Option<f64>,
    pub covered_ms: u64,
    pub rows: u32,
    /// Fresh (non-cached, percent-bearing) sightings that found the percentage unchanged. Coverage alone cannot
    /// tell this from a cached reading's: an hour with this and no `first_used` was watched and did not move.
    pub fresh_rows: u32,
    /// A fresh percentage changed or a reset was observed, even when neither added consumption.
    pub changed: bool,
    pub resets: u32,
    pub late_rows: u32,
    pub last_reset_ms: Option<i64>,
}

// A rollup covers at most one day. Reserve the top bit of the fresh-sighting count for
// movement, keeping both the packed value and the day-close ledger readable by older builds.
const ROLLUP_CHANGED: u32 = 1 << 31;

impl Rollup {
    fn reading_flags(&self) -> u32 {
        self.fresh_rows.min(ROLLUP_CHANGED - 1) | if self.changed { ROLLUP_CHANGED } else { 0 }
    }

    fn has_movement(&self) -> bool {
        self.changed
            || self.consumed > 0.0
            || self.resets > 0
            // Differing extrema also prove a change in older archives without the flag.
            || self.min_used.zip(self.max_used).is_some_and(|(low, high)| low < high)
    }

    /// A presence mask, then only the present fields. Percentages keep f32 precision
    /// (rollups are summaries shown to two decimals), whole ones in a byte or two; credits keep
    /// f64 precision. Self-delimiting, so a day's hours follow each other in one value.
    pub fn encode_into(&self, out: &mut Vec<u8>) {
        let mut mask = 0u64;
        let reading_flags = self.reading_flags();
        let bits = [
            self.consumed != 0.0,
            self.credits_spent != 0.0,
            self.credits_added != 0.0,
            self.first_used.is_some(),
            self.covered_ms != 0,
            self.rows != 0,
            self.resets != 0,
            self.late_rows != 0,
            self.last_reset_ms.is_some(),
            reading_flags != 0,
        ];
        for (i, on) in bits.iter().enumerate() {
            if *on {
                mask |= 1 << i;
            }
        }
        pack::put_varint(out, mask);
        if bits[0] {
            pack::put_small_f32(out, self.consumed);
        }
        if bits[1] {
            pack::put_plain_float(out, self.credits_spent);
        }
        if bits[2] {
            pack::put_plain_float(out, self.credits_added);
        }
        if bits[3] {
            for f in [self.first_used, self.last_used, self.min_used, self.max_used] {
                pack::put_small_f32(out, f.unwrap_or(0.0));
            }
        }
        if bits[4] {
            pack::put_varint(out, self.covered_ms.min(u32::MAX as u64));
        }
        for (on, n) in [(bits[5], self.rows), (bits[6], self.resets), (bits[7], self.late_rows)] {
            if on {
                pack::put_varint(out, n as u64);
            }
        }
        if let Some(t) = self.last_reset_ms {
            pack::put_svarint(out, t);
        }
        if bits[9] {
            pack::put_varint(out, u64::from(reading_flags));
        }
    }

    pub fn decode_from(c: &mut pack::Cursor<'_>) -> Result<Rollup> {
        let mask = c.varint()?;
        if mask >> 10 != 0 {
            fail!("corrupt", "rollup value");
        }
        let on = |i: u64| mask & (1 << i) != 0;
        let count = |c: &mut pack::Cursor<'_>| -> Result<u32> {
            match u32::try_from(c.varint()?) {
                Ok(n) => Ok(n),
                Err(_) => fail!("corrupt", "rollup count"),
            }
        };
        let mut r = Rollup::default();
        if on(0) {
            r.consumed = pack::read_small_f32(c)?;
        }
        if on(1) {
            r.credits_spent = pack::read_plain_float(c)?;
        }
        if on(2) {
            r.credits_added = pack::read_plain_float(c)?;
        }
        if on(3) {
            r.first_used = Some(pack::read_small_f32(c)?);
            r.last_used = Some(pack::read_small_f32(c)?);
            r.min_used = Some(pack::read_small_f32(c)?);
            r.max_used = Some(pack::read_small_f32(c)?);
        }
        if on(4) {
            r.covered_ms = c.varint()?;
        }
        if on(5) {
            r.rows = count(c)?;
        }
        if on(6) {
            r.resets = count(c)?;
        }
        if on(7) {
            r.late_rows = count(c)?;
        }
        if on(8) {
            r.last_reset_ms = Some(c.svarint()?);
        }
        if on(9) {
            let flags = count(c)?;
            r.fresh_rows = flags & !ROLLUP_CHANGED;
            r.changed = flags & ROLLUP_CHANGED != 0;
        }
        Ok(r)
    }

    /// One `rollup_day` value.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(32);
        self.encode_into(&mut out);
        out
    }

    pub fn decode(b: &[u8]) -> Result<Rollup> {
        let mut c = pack::Cursor::new(b);
        let rollup = Rollup::decode_from(&mut c)?;
        c.finish()?;
        Ok(rollup)
    }

    fn note_used(&mut self, used: f64) {
        if self.first_used.is_none() {
            self.first_used = Some(used);
        }
        self.last_used = Some(used);
        self.min_used = Some(self.min_used.map(|m| m.min(used)).unwrap_or(used));
        self.max_used = Some(self.max_used.map(|m| m.max(used)).unwrap_or(used));
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct AccountMeta {
    pub identity: String,
    pub provider: String,
    pub account_id: String,
    pub plan: Option<String>,
    pub platform: String,
    pub first_ms: i64,
    pub last_ms: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct WindowMeta {
    pub identity: String,
    pub key: String,
    pub kind: Option<String>,
    pub unit: Option<String>,
    pub pool_id: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct SeriesMeta {
    pub first_ms: i64,
    pub last_ms: i64,
    pub rows: u64,
    pub label: String,
    pub window_minutes: Option<f64>,
    pub pool_id_source: Option<String>,
    pub pool_label: Option<String>,
    pub model_ids: Option<Vec<String>>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct AccountLatest {
    pub state_t: i64,
    pub sampled_ms: i64,
    pub digest: String,
    pub status: String,
    pub window_ids: Vec<u32>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct AccountState {
    pub status: String,
    pub is_active: bool,
    pub source: String,
    pub platform: String,
    pub observed_ms: i64,
    pub last_seen: i64,
    pub last_observed: i64,
}

impl AccountState {
    /// v2: version, status/platform/active flags, source dictionary id, three i64 times.
    /// The log remains the authority; old MessagePack v1 rows can coexist during migration.
    pub fn encode(&self, txn: &WriteTransaction) -> Result<Vec<u8>> {
        let Some(status) = STATUSES.iter().position(|s| *s == self.status) else {
            fail!("corrupt", "account state status");
        };
        let Some(platform) = PLATFORMS.iter().position(|p| *p == self.platform) else {
            fail!("corrupt", "account state platform");
        };
        let source = db::intern(txn, db::KIND_SOURCE, &self.source)?;
        let mut out = Vec::with_capacity(30);
        out.extend_from_slice(&[
            2,
            status as u8 | ((platform as u8) << 3) | ((self.is_active as u8) << 5),
        ]);
        out.extend_from_slice(&source.to_be_bytes());
        for time in [self.observed_ms, self.last_seen, self.last_observed] {
            out.extend_from_slice(&time.to_be_bytes());
        }
        Ok(out)
    }

    pub fn decode<T: ReadableTable<&'static [u8], &'static [u8]>>(bytes: &[u8], dict: &T) -> Result<Self> {
        if bytes.first() == Some(&1) {
            return db::unpack(bytes);
        }
        if bytes.len() != 30 || bytes[0] != 2 || bytes[1] & 0xc0 != 0 {
            fail!("corrupt", "account state encoding");
        }
        let Some(status) = STATUSES.get((bytes[1] & 7) as usize) else {
            fail!("corrupt", "account state status");
        };
        let Some(platform) = PLATFORMS.get(((bytes[1] >> 3) & 3) as usize) else {
            fail!("corrupt", "account state platform");
        };
        let Some(source) = db::lookup_text(dict, db::KIND_SOURCE, db::be_u32(bytes, 2))? else {
            fail!("corrupt", "account state source dictionary entry missing");
        };
        let time = |at| i64::from_be_bytes(bytes[at..at + 8].try_into().unwrap());
        Ok(Self {
            status: (*status).into(),
            platform: (*platform).into(),
            source,
            is_active: bytes[1] & 32 != 0,
            observed_ms: time(6),
            last_seen: time(14),
            last_observed: time(22),
        })
    }
}

/// Bounded, resumable value migration. Keys and event logs never change. Rollback rewrites
/// v2 states to their original v1 representation before lowering the schema admission marker.
pub fn migrate_account_states(engine: &Engine, legacy: bool) -> Result<Json> {
    if !legacy && engine.get_meta("account_state_format")?.as_deref() == Some("2") {
        return Ok(json!({ "rewrittenStates": 0, "valueVersion": 2 }));
    }
    // Rollback is offline and excludes writers for the entire conversion, including the
    // final marker change. Forward migration yields the writer between bounded batches.
    let _rollback_lock = legacy.then(|| engine.lock_logs());
    let mut rewritten = 0;
    let mut repacked = false;
    let mut after: Option<Vec<u8>> = None;
    loop {
        let _logs = if legacy { None } else { Some(engine.lock_logs()) };
        let (last, count) = engine.with_db(|database| {
            let txn = begin(database)?;
            let mut pending = Vec::new();
            let mut last = None;
            {
                let table = txn.open_table(db::ACCOUNT_STATE)?;
                let dict = txn.open_table(db::DICT)?;
                let low = after
                    .as_deref()
                    .map(std::ops::Bound::Excluded)
                    .unwrap_or(std::ops::Bound::Unbounded);
                for entry in table.range::<&[u8]>((low, std::ops::Bound::Unbounded))?.take(1000) {
                    let (key, value) = entry?;
                    last = Some(key.value().to_vec());
                    if value.value().first() == Some(&if legacy { 2 } else { 1 }) {
                        pending.push((key.value().to_vec(), AccountState::decode(value.value(), &dict)?));
                    }
                }
            }
            if !legacy && !pending.is_empty() {
                db::set_meta(&txn, "store_schema_version", &db::STORE_SCHEMA_VERSION.to_string())?;
            }
            for (key, state) in &pending {
                let value = if legacy { db::pack(state)? } else { state.encode(&txn)? };
                txn.open_table(db::ACCOUNT_STATE)?
                    .insert(key.as_slice(), value.as_slice())?;
            }
            // Only a finished rollback permits an older build to open this file.
            if last.is_none() {
                if !legacy {
                    repacked = repack_account_states(&txn)?;
                }
                db::set_meta(&txn, "account_state_format", if legacy { "1" } else { "2" })?;
                if legacy {
                    db::set_meta(&txn, "store_schema_version", "1")?;
                }
            }
            if !pending.is_empty() || last.is_none() {
                txn.commit()?;
            }
            Ok((last, pending.len()))
        })?;
        rewritten += count;
        after = last;
        if after.is_none() {
            break;
        }
    }
    Ok(json!({ "rewrittenStates": rewritten, "repackedStates": repacked, "valueVersion": if legacy { 1 } else { 2 } }))
}

/// Replacing values leaves their old B-tree leaf allocation intact. Repack a small fragmented
/// state table once, at migration completion, then let normal file compaction reclaim its pages.
/// A single atomic rename preserves concurrent reader snapshots; the row cap bounds writer work.
fn repack_account_states(txn: &WriteTransaction) -> Result<bool> {
    const STAGED: Bytes = redb::TableDefinition::new("__capture_state_repack");
    {
        let table = txn.open_table(db::ACCOUNT_STATE)?;
        let count = table.len()?;
        let stats = table.stats()?;
        if !(128..=100_000).contains(&count) || stats.fragmented_bytes() <= stats.stored_bytes() / 2 {
            return Ok(false);
        }
        txn.delete_table(STAGED)?;
        let mut staged = txn.open_table(STAGED)?;
        for row in table.iter()? {
            let (key, value) = row?;
            staged.insert(key.value(), value.value())?;
        }
    }
    txn.delete_table(db::ACCOUNT_STATE)?;
    txn.rename_table(STAGED, db::ACCOUNT_STATE)?;
    Ok(true)
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Period {
    pub reset_at_ms: Option<i64>,
    pub end_ms: i64,
    pub start_used: f64,
    pub end_used: f64,
    pub max_used: f64,
    pub consumed: f64,
    pub hit_limit_ms: Option<i64>,
    pub rows: u32,
    #[serde(rename = "final")]
    pub is_final: bool,
    pub emitted: bool,
}

// ----------------------------------------------------------------------------- table helpers

fn get(txn: &WriteTransaction, def: Bytes, key: &[u8]) -> Result<Option<Vec<u8>>> {
    let table = txn.open_table(def)?;
    let value = table.get(key)?.map(|v| v.value().to_vec());
    Ok(value)
}

fn put(txn: &WriteTransaction, def: Bytes, key: &[u8], value: &[u8]) -> Result<()> {
    txn.open_table(def)?.insert(key, value)?;
    Ok(())
}

fn put_index(txn: &WriteTransaction, def: Index, key: &[u8]) -> Result<()> {
    txn.open_table(def)?.insert(key, ())?;
    Ok(())
}

fn has_index(txn: &WriteTransaction, def: Index, key: &[u8]) -> Result<bool> {
    Ok(txn.open_table(def)?.get(key)?.is_some())
}

fn hour_of(t: u64) -> u32 {
    (t / HOUR_MS) as u32
}

fn day_of(t: u64) -> u32 {
    (t / DAY_MS) as u32
}

fn day_closed(txn: &WriteTransaction, t: u64) -> Result<bool> {
    has_index(txn, db::DAY_CLOSED, Key::new().u32(day_of(t)).as_slice())
}

/// Applies `f` to the hour and day rollups holding `t`, unless that day is closed.
fn with_rollups(txn: &WriteTransaction, a: u32, w: u32, t: u64, f: impl Fn(&mut Rollup)) -> Result<bool> {
    if day_closed(txn, t)? {
        return Ok(false);
    }
    let key = Key::new().u32(a).u32(w).u32(day_of(t));
    let mut hours = match get(txn, db::ROLLUP_HOURS, key.as_slice())? {
        Some(b) => pack::decode_hours(&b)?,
        None => Vec::new(),
    };
    let hour = (hour_of(t) % 24) as u8;
    let slot = match hours.binary_search_by_key(&hour, |(h, _)| *h) {
        Ok(i) => i,
        Err(i) => {
            hours.insert(i, (hour, Rollup::default()));
            i
        }
    };
    f(&mut hours[slot].1);
    put(txn, db::ROLLUP_HOURS, key.as_slice(), &pack::encode_hours(&hours))?;
    let mut rollup = match get(txn, db::ROLLUP_DAY, key.as_slice())? {
        Some(b) => Rollup::decode(&b)?,
        None => Rollup::default(),
    };
    f(&mut rollup);
    put(txn, db::ROLLUP_DAY, key.as_slice(), &rollup.encode())?;
    Ok(true)
}

fn note_late(txn: &WriteTransaction, a: u32, w: u32, t: u64) -> Result<()> {
    // A closed day's rollups are final; the late reading is only counted.
    let key = Key::new().u32(a).u32(w).u32(day_of(t));
    if let Some(b) = get(txn, db::ROLLUP_DAY, key.as_slice())? {
        let mut rollup = Rollup::decode(&b)?;
        rollup.late_rows += 1;
        put(txn, db::ROLLUP_DAY, key.as_slice(), &rollup.encode())?;
    }
    Ok(())
}

/// Adds the observed span `[from, to]` to coverage when the readings are close enough.
fn cover(txn: &WriteTransaction, a: u32, w: u32, from: u64, to: u64) -> Result<()> {
    if to <= from || to - from > COVER_GAP_MS {
        return Ok(());
    }
    let mut start = from;
    while start < to {
        let hour_end = (start / HOUR_MS + 1) * HOUR_MS;
        let end = hour_end.min(to);
        let span = end - start;
        if span > 0 {
            with_rollups(txn, a, w, end - 1, |r| r.covered_ms += span)?;
        }
        start = end;
    }
    Ok(())
}

fn upcoming(reset: Option<i64>, at: i64) -> bool {
    reset.map(|r| r > at).unwrap_or(false)
}

/// Whether a reset happened between two readings (the rules of agent-usage-history.ts).
pub fn is_reset(prev_t: i64, prev: &Vals, t: i64, now: &Vals) -> bool {
    is_reset_with_shift(prev_t, prev, t, now, true)
}

fn is_reset_with_shift(prev_t: i64, prev: &Vals, t: i64, now: &Vals, allow_expired_shift: bool) -> bool {
    let (Some(up), Some(u)) = (prev.used_pct, now.used_pct) else {
        return false;
    };
    if [prev.reset_at, now.reset_at]
        .iter()
        .flatten()
        .any(|&r| prev_t < r && r <= t)
    {
        return true;
    }
    let both_upcoming = upcoming(prev.reset_at, prev_t) && upcoming(now.reset_at, t);
    if let (Some(prev_reset), Some(now_reset)) = (prev.reset_at, now.reset_at)
        && (allow_expired_shift || both_upcoming)
        && prev_reset.abs_diff(now_reset) > RESET_SHIFT_MS
    {
        return true;
    }
    up - u > if both_upcoming { RESET_DROP_POINTS } else { 0.0 }
}

// ----------------------------------------------------------------------------- the projector

pub struct UsageProjector;

/// Bump when projection rules change: the usage tables are then rebuilt from the logs.
pub const USAGE_PROJECTOR_VERSION: u32 = 4;

impl Projector for UsageProjector {
    fn name(&self) -> &'static str {
        "usage"
    }
    fn version(&self) -> u32 {
        USAGE_PROJECTOR_VERSION
    }
    fn reads(&self, _log: LogId) -> bool {
        true
    }
    fn apply(&self, txn: &WriteTransaction, _log: LogId, event: &Event) -> Result<Vec<Finding>> {
        match event.event_type.as_str() {
            "usage.sampled" => {
                let batch: SampledBatch = serde_json::from_value(msgpack::to_json(&event.payload))?;
                for sampled in &batch.observations {
                    project_sampled(txn, sampled)?;
                }
            }
            "usage.seen" => {
                let batch: SeenBatch = serde_json::from_value(msgpack::to_json(&event.payload))?;
                for seen in &batch.accounts {
                    project_seen(txn, seen)?;
                }
            }
            "usage.day_closed" => {
                project_day_closed(txn, &msgpack::to_json(&event.payload), None)?;
            }
            // Disclosed findings come back with a rebuild (2.6).
            "store.integrity_detected" => {
                return Ok(vec![crate::engine::finding_from_json(&msgpack::to_json(
                    &event.payload,
                ))]);
            }
            _ => {}
        }
        Ok(Vec::new())
    }
    fn apply_replay(
        &self,
        txn: &WriteTransaction,
        log: LogId,
        event: &Event,
        readings: ReplayReadings,
    ) -> Result<Vec<Finding>> {
        if event.event_type == "usage.day_closed" {
            let payload = msgpack::to_json(&event.payload);
            let complete = project_day_closed(txn, &payload, Some(readings))?;
            let mut findings = Vec::new();
            if !complete {
                findings.push(crate::engine::finding(
                    "readings",
                    "late_rows_unavailable",
                    "Some archived late-reading counts could not be reconstructed from the retained readings",
                ));
            }
            if readings != ReplayReadings::Complete {
                findings.extend(open_period_heads(txn, &payload)?);
            }
            return Ok(findings);
        }
        self.apply(txn, log, event)
    }
    fn finish_replay(&self, db: &redb::Database) -> Result<()> {
        finish_closed_rollups(db)
    }
    fn reset(&self, txn: &WriteTransaction) -> Result<()> {
        for def in [
            db::ACCOUNT,
            db::WINDOW,
            db::SERIES,
            db::READING_DAY,
            db::LATEST,
            db::ACCOUNT_LATEST,
            db::ACCOUNT_STATE,
            db::PERIOD,
            db::ROLLUP_HOURS,
            db::ROLLUP_DAY,
            CLOSED_ROLLUP_CORRECTIONS,
            CLOSED_REPLAY_DAYS,
        ] {
            txn.delete_table(def)?;
        }
        for def in [db::SERIES_BY_PROVIDER, db::DAY_CLOSED, CLOSED_REPLAY_ARCHIVED] {
            txn.delete_table(def)?;
        }
        db::set_meta(txn, "closed_through_day", "")?;
        // The dictionaries hold only this projector's strings: a rebuild starts them again.
        txn.delete_table(db::DICT)?;
        txn.delete_table(db::DICT_REV)?;
        for kind in [
            db::KIND_ACCOUNT,
            db::KIND_WINDOW,
            db::KIND_PROVIDER,
            db::KIND_SOURCE,
            db::KIND_EVENT_TYPE,
        ] {
            txn.open_table(db::META)?.remove(format!("dict_next:{kind}").as_str())?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct ArchiveBounds {
    first_lo: i64,
    first_hi: i64,
    last_lo: i64,
    last_hi: i64,
}

fn archive_bounds(day: u32, hours: &[(u8, Rollup)], periods: &[(u64, Period)]) -> ArchiveBounds {
    let day_start = i64::from(day) * DAY_MS as i64;
    let day_end = (i64::from(day) + 1) * DAY_MS as i64 - 1;
    let (mut first_lo, mut first_hi) = match hours.first() {
        Some((h, _)) => {
            let start = day_start + i64::from(*h) * HOUR_MS as i64;
            (start, start + HOUR_MS as i64 - 1)
        }
        None => (day_start, day_end),
    };
    let (mut last_lo, mut last_hi) = match hours.last() {
        Some((h, _)) => {
            let start = day_start + i64::from(*h) * HOUR_MS as i64;
            (start, start + HOUR_MS as i64 - 1)
        }
        None => (day_start, day_end),
    };
    for &(start, ref period) in periods {
        let p_start = start as i64;
        if p_start < first_lo {
            first_lo = p_start;
            first_hi = first_hi.min(p_start);
        }
        if period.end_ms > last_hi {
            last_lo = last_lo.max(period.end_ms);
            last_hi = period.end_ms;
        }
    }
    ArchiveBounds {
        first_lo,
        first_hi,
        last_lo,
        last_hi,
    }
}

fn upsert_account(txn: &WriteTransaction, a: u32, obs: &AccountObs, t: i64) -> Result<()> {
    let key = Key::new().u32(a);
    let existing: Option<AccountMeta> = match get(txn, db::ACCOUNT, key.as_slice())? {
        Some(b) => Some(db::unpack(&b)?),
        None => None,
    };
    let first = existing.as_ref().map(|m| m.first_ms.min(t)).unwrap_or(t);
    let last = existing.as_ref().map(|m| m.last_ms.max(t)).unwrap_or(t);
    let meta = AccountMeta {
        identity: obs.identity.clone(),
        provider: obs.provider.clone(),
        account_id: obs.account_id.clone(),
        plan: obs.plan.clone(),
        platform: obs.platform.clone(),
        first_ms: first,
        last_ms: last,
    };
    if existing.as_ref() != Some(&meta) {
        put(txn, db::ACCOUNT, key.as_slice(), &db::pack(&meta)?)?;
    }
    Ok(())
}

fn upsert_account_from_close(txn: &WriteTransaction, a: u32, obs: &AccountObs, bounds: ArchiveBounds) -> Result<()> {
    let key = Key::new().u32(a);
    let existing: Option<AccountMeta> = match get(txn, db::ACCOUNT, key.as_slice())? {
        Some(b) => Some(db::unpack(&b)?),
        None => None,
    };
    let meta = match existing.clone() {
        None => AccountMeta {
            identity: obs.identity.clone(),
            provider: obs.provider.clone(),
            account_id: obs.account_id.clone(),
            plan: obs.plan.clone(),
            platform: obs.platform.clone(),
            first_ms: bounds.first_lo,
            last_ms: bounds.last_hi,
        },
        Some(mut meta) => {
            if meta.first_ms > bounds.first_hi {
                meta.first_ms = bounds.first_lo;
            }
            if meta.last_ms < bounds.last_lo {
                meta.last_ms = bounds.last_hi;
                meta.account_id = obs.account_id.clone();
                meta.plan = obs.plan.clone();
                meta.platform = obs.platform.clone();
            }
            meta
        }
    };
    if existing.as_ref() != Some(&meta) {
        put(txn, db::ACCOUNT, key.as_slice(), &db::pack(&meta)?)?;
    }
    Ok(())
}

fn upsert_window(txn: &WriteTransaction, a: u32, p: u32, w: u32, obs: &WindowObs, t: i64) -> Result<SeriesMeta> {
    let wkey = Key::new().u32(w);
    if get(txn, db::WINDOW, wkey.as_slice())?.is_none() {
        let meta = WindowMeta {
            identity: obs.identity.clone(),
            key: obs.key.clone(),
            kind: obs.kind.clone(),
            unit: obs.unit.clone(),
            pool_id: obs.pool_id.clone(),
        };
        put(txn, db::WINDOW, wkey.as_slice(), &db::pack(&meta)?)?;
    }
    let skey = Key::new().u32(a).u32(w);
    let existing: Option<SeriesMeta> = match get(txn, db::SERIES, skey.as_slice())? {
        Some(b) => Some(db::unpack(&b)?),
        None => None,
    };
    if existing.is_none() {
        put_index(txn, db::SERIES_BY_PROVIDER, Key::new().u32(p).u32(a).u32(w).as_slice())?;
    }
    let mut meta = existing.unwrap_or(SeriesMeta {
        first_ms: t,
        last_ms: t,
        ..Default::default()
    });
    meta.first_ms = meta.first_ms.min(t);
    meta.last_ms = meta.last_ms.max(t);
    meta.label = obs.label.clone();
    meta.window_minutes = obs.window_minutes;
    meta.pool_id_source = obs.pool_id_source.clone();
    meta.pool_label = obs.pool_label.clone();
    meta.model_ids = obs.model_ids.clone();
    Ok(meta)
}

fn upsert_window_from_close(
    txn: &WriteTransaction,
    a: u32,
    p: u32,
    w: u32,
    obs: &WindowObs,
    bounds: ArchiveBounds,
) -> Result<()> {
    let wkey = Key::new().u32(w);
    if get(txn, db::WINDOW, wkey.as_slice())?.is_none() {
        let meta = WindowMeta {
            identity: obs.identity.clone(),
            key: obs.key.clone(),
            kind: obs.kind.clone(),
            unit: obs.unit.clone(),
            pool_id: obs.pool_id.clone(),
        };
        put(txn, db::WINDOW, wkey.as_slice(), &db::pack(&meta)?)?;
    }
    let skey = Key::new().u32(a).u32(w);
    let existing: Option<SeriesMeta> = match get(txn, db::SERIES, skey.as_slice())? {
        Some(b) => Some(db::unpack(&b)?),
        None => None,
    };
    if existing.is_none() {
        put_index(txn, db::SERIES_BY_PROVIDER, Key::new().u32(p).u32(a).u32(w).as_slice())?;
    }
    let meta = match existing.clone() {
        None => SeriesMeta {
            first_ms: bounds.first_lo,
            last_ms: bounds.last_hi,
            rows: 0,
            label: obs.label.clone(),
            window_minutes: obs.window_minutes,
            pool_id_source: obs.pool_id_source.clone(),
            pool_label: obs.pool_label.clone(),
            model_ids: obs.model_ids.clone(),
        },
        Some(mut meta) => {
            if meta.first_ms > bounds.first_hi {
                meta.first_ms = bounds.first_lo;
            }
            if meta.last_ms < bounds.last_lo {
                meta.last_ms = bounds.last_hi;
                meta.label = obs.label.clone();
                meta.window_minutes = obs.window_minutes;
                meta.pool_id_source = obs.pool_id_source.clone();
                meta.pool_label = obs.pool_label.clone();
                meta.model_ids = obs.model_ids.clone();
            }
            meta
        }
    };
    if existing.as_ref() != Some(&meta) {
        put_series(txn, a, w, &meta)?;
    }
    Ok(())
}

fn put_series(txn: &WriteTransaction, a: u32, w: u32, meta: &SeriesMeta) -> Result<()> {
    put(txn, db::SERIES, Key::new().u32(a).u32(w).as_slice(), &db::pack(meta)?)
}

struct Latest {
    t_first: u64,
    period_start: u64,
    row: Row,
}

fn read_latest(txn: &WriteTransaction, a: u32, w: u32) -> Result<Option<Latest>> {
    Ok(match get(txn, db::LATEST, Key::new().u32(a).u32(w).as_slice())? {
        Some(b) if b.len() >= 16 => Some(Latest {
            t_first: db::be_u64(&b, 0),
            period_start: db::be_u64(&b, 8),
            row: Row::decode(&b[16..])?,
        }),
        _ => None,
    })
}

/// Writes the series' open span to `latest`.
fn write_latest(txn: &WriteTransaction, a: u32, w: u32, latest: &Latest) -> Result<()> {
    let mut b = Vec::with_capacity(80);
    b.extend_from_slice(&latest.t_first.to_be_bytes());
    b.extend_from_slice(&latest.period_start.to_be_bytes());
    b.extend_from_slice(&latest.row.encode());
    put(txn, db::LATEST, Key::new().u32(a).u32(w).as_slice(), &b)
}

/// Adds a closed span to its day value (a span starting at the same time is replaced).
fn close_span(txn: &WriteTransaction, a: u32, w: u32, t_first: u64, row: &Row) -> Result<()> {
    let day = day_of(t_first);
    let key = Key::new().u32(a).u32(w).u32(day);
    let mut spans = match get(txn, db::READING_DAY, key.as_slice())? {
        Some(b) => pack::decode_spans(day, &b)?,
        None => Vec::new(),
    };
    match spans.binary_search_by_key(&t_first, |(t, _)| *t) {
        Ok(i) => spans[i].1 = row.clone(),
        Err(i) => spans.insert(i, (t_first, row.clone())),
    }
    put(txn, db::READING_DAY, key.as_slice(), &pack::encode_spans(day, &spans)?)
}

fn read_period(txn: &WriteTransaction, a: u32, w: u32, start: u64) -> Result<Option<Period>> {
    match get(txn, db::PERIOD, Key::new().u32(a).u32(w).u64(start).as_slice())? {
        Some(b) => Ok(Some(db::unpack(&b)?)),
        None => Ok(None),
    }
}

fn write_period(txn: &WriteTransaction, a: u32, w: u32, start: u64, period: &Period) -> Result<()> {
    put(
        txn,
        db::PERIOD,
        Key::new().u32(a).u32(w).u64(start).as_slice(),
        &db::pack(period)?,
    )
}

fn project_sampled(txn: &WriteTransaction, s: &Sampled) -> Result<()> {
    s.validate()?;
    let t = s.sampled_at_ms as u64;
    let a = db::intern(txn, db::KIND_ACCOUNT, &s.account.identity)?;
    let p = db::intern(txn, db::KIND_PROVIDER, &s.account.provider)?;
    upsert_account(txn, a, &s.account, s.sampled_at_ms)?;

    // The account's state span.
    let al_key = Key::new().u32(a);
    let previous: Option<AccountLatest> = match get(txn, db::ACCOUNT_LATEST, al_key.as_slice())? {
        Some(b) => Some(db::unpack(&b)?),
        None => None,
    };
    let state = AccountState {
        status: s.account.status.clone(),
        is_active: s.account.is_active,
        source: s.account.source.clone(),
        platform: s.account.platform.clone(),
        observed_ms: s.observed_at_ms,
        last_seen: s.sampled_at_ms,
        last_observed: s.observed_at_ms,
    };
    let mut state_t = s.sampled_at_ms;
    let mut extended = false;
    if let Some(prev) = &previous {
        let key = Key::new().u32(a).u64(prev.state_t as u64);
        if let Some(b) = get(txn, db::ACCOUNT_STATE, key.as_slice())? {
            let mut old = AccountState::decode(&b, &txn.open_table(db::DICT)?)?;
            let same = old.status == state.status
                && old.is_active == state.is_active
                && old.source == state.source
                && old.platform == state.platform;
            // An unchanged state continues its span only while sightings are close together:
            // a longer silence is a gap, and a gap starts a new span.
            let close = s.sampled_at_ms - old.last_seen <= COVER_GAP_MS as i64;
            if same && close && s.sampled_at_ms >= prev.state_t {
                old.last_seen = old.last_seen.max(s.sampled_at_ms);
                old.last_observed = s.observed_at_ms;
                put(txn, db::ACCOUNT_STATE, key.as_slice(), &old.encode(txn)?)?;
                state_t = prev.state_t;
                extended = true;
            }
        }
    }
    if !extended {
        // A new state span (on the same key as the previous one, the newer observation wins).
        put(
            txn,
            db::ACCOUNT_STATE,
            Key::new().u32(a).u64(t).as_slice(),
            &state.encode(txn)?,
        )?;
    }

    let mut window_ids = Vec::with_capacity(s.windows.len());
    let closed = day_closed(txn, t)?;
    for win in &s.windows {
        let w = db::intern(txn, db::KIND_WINDOW, &win.identity)?;
        window_ids.push(w);
        let mut series = upsert_window(txn, a, p, w, win, s.sampled_at_ms)?;
        let vals = Vals::from_obs(win);
        let latest = read_latest(txn, a, w)?;
        match latest {
            Some(mut l)
                if l.row.vals.same(&vals) && t >= l.t_first && t.saturating_sub(l.row.last_seen) <= COVER_GAP_MS =>
            {
                cover(txn, a, w, l.row.last_seen, t)?;
                // A fresh percentage seen again unchanged is a watched hour, not an unread one; the sighting
                // carries no delta. Cached readings and coverage alone stay out of this count.
                if !closed && !vals.cached && vals.used_pct.is_some() {
                    with_rollups(txn, a, w, t, |r| r.fresh_rows += 1)?;
                }
                l.row.last_seen = l.row.last_seen.max(t);
                write_latest(txn, a, w, &l)?;
            }
            prev => {
                let mut period_start = prev.as_ref().map(|l| l.period_start).unwrap_or(0);
                if let Some(l) = &prev {
                    cover(txn, a, w, l.row.last_seen, t)?;
                }
                // Consumption and reset periods use measured, fresh percentages only.
                if let (Some(u), false) = (vals.used_pct, vals.cached) {
                    let prev_used = prev
                        .as_ref()
                        .filter(|l| !l.row.vals.cached && l.row.vals.used_pct.is_some());
                    match prev_used {
                        Some(l) => {
                            let prev_t = l.row.last_seen as i64;
                            let up = l.row.vals.used_pct.unwrap();
                            let reset = is_reset(prev_t, &l.row.vals, s.sampled_at_ms, &vals);
                            let added = if reset { u.max(0.0) } else { (u - up).max(0.0) };
                            let mut period_changed = true;
                            if let Some(mut period) = read_period(txn, a, w, period_start)? {
                                if period.is_final && s.sampled_at_ms <= period.end_ms {
                                    period_changed = false;
                                } else if reset {
                                    period.is_final = true;
                                    write_period(txn, a, w, period_start, &period)?;
                                }
                            }
                            if reset {
                                period_start = t;
                                write_period(
                                    txn,
                                    a,
                                    w,
                                    t,
                                    &Period {
                                        reset_at_ms: vals.reset_at,
                                        end_ms: s.sampled_at_ms,
                                        start_used: u,
                                        end_used: u,
                                        max_used: u,
                                        consumed: added,
                                        hit_limit_ms: if u >= 100.0 { Some(s.sampled_at_ms) } else { None },
                                        rows: 1,
                                        is_final: false,
                                        emitted: false,
                                    },
                                )?;
                            } else if period_changed && let Some(mut period) = read_period(txn, a, w, period_start)? {
                                period.consumed += added;
                                period.end_used = u;
                                period.end_ms = period.end_ms.max(s.sampled_at_ms);
                                period.max_used = period.max_used.max(u);
                                period.rows += 1;
                                if vals.reset_at.is_some() {
                                    period.reset_at_ms = vals.reset_at;
                                }
                                if u >= 100.0 && period.hit_limit_ms.is_none() {
                                    period.hit_limit_ms = Some(s.sampled_at_ms);
                                }
                                write_period(txn, a, w, period_start, &period)?;
                            }
                            if !closed {
                                with_rollups(txn, a, w, t, |r| {
                                    r.consumed += added;
                                    r.changed |= reset || u != up;
                                    if reset {
                                        r.resets += 1;
                                        r.last_reset_ms = Some(t as i64);
                                    }
                                })?;
                            }
                        }
                        None => {
                            period_start = t;
                            if read_period(txn, a, w, t)?.is_none() {
                                write_period(
                                    txn,
                                    a,
                                    w,
                                    t,
                                    &Period {
                                        reset_at_ms: vals.reset_at,
                                        end_ms: s.sampled_at_ms,
                                        start_used: u,
                                        end_used: u,
                                        max_used: u,
                                        consumed: 0.0,
                                        hit_limit_ms: if u >= 100.0 { Some(s.sampled_at_ms) } else { None },
                                        rows: 1,
                                        is_final: false,
                                        emitted: false,
                                    },
                                )?;
                            }
                        }
                    }
                    if !closed {
                        with_rollups(txn, a, w, t, |r| r.note_used(u))?;
                    }
                } else if let (Some(rem), false, Some(l)) = (vals.remaining, vals.cached, prev.as_ref()) {
                    // Balances: decreases are spending, increases are credit added.
                    if let (Some(old), false) = (l.row.vals.remaining, l.row.vals.cached) {
                        let delta = rem - old;
                        if !closed {
                            with_rollups(txn, a, w, t, |r| {
                                if delta < 0.0 {
                                    r.credits_spent += -delta;
                                } else {
                                    r.credits_added += delta;
                                }
                            })?;
                        }
                    }
                }
                if closed {
                    note_late(txn, a, w, t)?;
                } else {
                    with_rollups(txn, a, w, t, |r| r.rows += 1)?;
                }
                let row = Row { vals, last_seen: t };
                if let Some(l) = prev.as_ref().filter(|l| l.t_first != t) {
                    // The previous span closes, with its final sighting.
                    close_span(txn, a, w, l.t_first, &l.row)?;
                }
                if prev.as_ref().map(|l| l.t_first != t).unwrap_or(true) {
                    series.rows += 1;
                }
                write_latest(
                    txn,
                    a,
                    w,
                    &Latest {
                        t_first: t,
                        period_start,
                        row,
                    },
                )?;
            }
        }
        put_series(txn, a, w, &series)?;
    }

    let latest = AccountLatest {
        state_t,
        sampled_ms: s.sampled_at_ms,
        digest: s.digest()?,
        status: s.account.status.clone(),
        window_ids,
    };
    put(txn, db::ACCOUNT_LATEST, al_key.as_slice(), &db::pack(&latest)?)
}

fn project_seen(txn: &WriteTransaction, seen: &Seen) -> Result<()> {
    let Some(a) = db::lookup_id(&txn.open_table(db::DICT_REV)?, db::KIND_ACCOUNT, &seen.account_identity)? else {
        return Ok(());
    };
    let al_key = Key::new().u32(a);
    let Some(b) = get(txn, db::ACCOUNT_LATEST, al_key.as_slice())? else {
        return Ok(());
    };
    let mut latest: AccountLatest = db::unpack(&b)?;
    if seen.sampled_at_ms < latest.sampled_ms {
        return Ok(());
    }
    let t = seen.sampled_at_ms as u64;
    let closed = day_closed(txn, t)?;
    let state_key = Key::new().u32(a).u64(latest.state_t as u64);
    if let Some(b) = get(txn, db::ACCOUNT_STATE, state_key.as_slice())? {
        let mut state = AccountState::decode(&b, &txn.open_table(db::DICT)?)?;
        if seen.sampled_at_ms - state.last_seen <= COVER_GAP_MS as i64 {
            state.last_seen = state.last_seen.max(seen.sampled_at_ms);
            state.last_observed = seen.observed_at_ms;
            put(txn, db::ACCOUNT_STATE, state_key.as_slice(), &state.encode(txn)?)?;
        } else {
            // After a gap the same state starts a new span, so the gap stays visible.
            state.observed_ms = seen.observed_at_ms;
            state.last_seen = seen.sampled_at_ms;
            state.last_observed = seen.observed_at_ms;
            put(
                txn,
                db::ACCOUNT_STATE,
                Key::new().u32(a).u64(t).as_slice(),
                &state.encode(txn)?,
            )?;
            latest.state_t = seen.sampled_at_ms;
        }
    }
    for &w in &latest.window_ids {
        if let Some(mut l) = read_latest(txn, a, w)? {
            // A Seen event is a fresh read that found the account unchanged: its windows were
            // watched and did not move. Cached windows and windows without a percentage are not.
            let watched = !closed && !l.row.vals.cached && l.row.vals.used_pct.is_some();
            if t.saturating_sub(l.row.last_seen) <= COVER_GAP_MS {
                cover(txn, a, w, l.row.last_seen, t)?;
                if watched {
                    with_rollups(txn, a, w, t, |r| r.fresh_rows += 1)?;
                }
                l.row.last_seen = l.row.last_seen.max(t);
                write_latest(txn, a, w, &l)?;
            } else if t > l.t_first {
                let row = Row {
                    vals: l.row.vals.clone(),
                    last_seen: t,
                };
                close_span(txn, a, w, l.t_first, &l.row)?;
                write_latest(
                    txn,
                    a,
                    w,
                    &Latest {
                        t_first: t,
                        period_start: l.period_start,
                        row,
                    },
                )?;
                if closed {
                    note_late(txn, a, w, t)?;
                } else {
                    if watched {
                        with_rollups(txn, a, w, t, |r| r.fresh_rows += 1)?;
                    }
                    with_rollups(txn, a, w, t, |r| r.rows += 1)?;
                }
                if let Some(b) = get(txn, db::SERIES, Key::new().u32(a).u32(w).as_slice())? {
                    let mut meta: SeriesMeta = db::unpack(&b)?;
                    meta.rows += 1;
                    put_series(txn, a, w, &meta)?;
                }
            }
        }
        if let Some(b) = get(txn, db::SERIES, Key::new().u32(a).u32(w).as_slice())? {
            let mut meta: SeriesMeta = db::unpack(&b)?;
            if meta.last_ms < seen.sampled_at_ms {
                meta.last_ms = seen.sampled_at_ms;
                put_series(txn, a, w, &meta)?;
            }
        }
    }
    latest.sampled_ms = seen.sampled_at_ms;
    put(txn, db::ACCOUNT_LATEST, al_key.as_slice(), &db::pack(&latest)?)
}

/// A rollup in `usage.day_closed`: a positional array (consumed, credits spent, credits added,
/// first used, last used, lowest used, highest used, covered ms, rows, resets, late rows, last
/// reset, fresh sightings with the movement flag), so a day of hourly rows stays small in the
/// ledger kept for good.
fn rollup_to_json(r: &Rollup) -> Json {
    json!([
        r.consumed,
        r.credits_spent,
        r.credits_added,
        r.first_used,
        r.last_used,
        r.min_used,
        r.max_used,
        r.covered_ms,
        r.rows,
        r.resets,
        r.late_rows,
        r.last_reset_ms,
        r.reading_flags()
    ])
}

fn rollup_from_json(v: &Json) -> Result<Rollup> {
    // A 12-element array predates `fresh_rows`: it reads 0, so an old rollup stays "unknown" rather than
    // claiming a watch this build never recorded.
    let Some(a) = v.as_array().filter(|a| (12..=13).contains(&a.len())) else {
        fail!("corrupt", "day_closed rollup is not a 12- or 13-element array");
    };
    let f = |i: usize| a[i].as_f64().unwrap_or(0.0);
    let o = |i: usize| a[i].as_f64();
    let flags = a.get(12).and_then(Json::as_u64).unwrap_or(0) as u32;
    Ok(Rollup {
        consumed: f(0),
        credits_spent: f(1),
        credits_added: f(2),
        first_used: o(3),
        last_used: o(4),
        min_used: o(5),
        max_used: o(6),
        covered_ms: a[7].as_u64().unwrap_or(0),
        rows: a[8].as_u64().unwrap_or(0) as u32,
        resets: a[9].as_u64().unwrap_or(0) as u32,
        late_rows: a[10].as_u64().unwrap_or(0) as u32,
        last_reset_ms: a[11].as_i64(),
        fresh_rows: flags & !ROLLUP_CHANGED,
        changed: flags & ROLLUP_CHANGED != 0,
    })
}

/// How an hour or day rollup's *percentage* series read: a move was recorded (`measured`), a fresh
/// percentage was seen and did not move (`watched`), or no fresh percentage was recorded at all
/// (`unknown`). Credit movement is measured independently in its own fields and never turns the
/// percentage series into a measurement or a zero (REVIEW-r15b M4).
fn rollup_state(r: &Rollup) -> &'static str {
    if r.has_movement() {
        "measured"
    } else if r.first_used.is_some() || r.fresh_rows > 0 {
        "watched"
    } else {
        "unknown"
    }
}

/// A reset-rule change only adds consumption and resets. The rest of the day and every hourly
/// rollup must agree before reusing the replay. Late and retired readings leave the snapshot in force.
fn same_rollup_input(saved: &Rollup, rebuilt: &Rollup) -> bool {
    rebuilt.consumed >= saved.consumed
        && rebuilt.resets >= saved.resets
        && rebuilt.last_reset_ms >= saved.last_reset_ms
        && (!saved.changed || rebuilt.changed)
        && *saved
            == Rollup {
                consumed: saved.consumed,
                resets: saved.resets,
                last_reset_ms: saved.last_reset_ms,
                // `fresh_rows` is a summary this build adds; a day closed before it keeps its saved value (read as 0,
                // "unknown") instead of replaying every old day on the first open.
                fresh_rows: saved.fresh_rows,
                // The archived format may predate movement evidence. Retained readings can
                // add that evidence just as they can prove a reset.
                changed: saved.changed,
                ..rebuilt.clone()
            }
}

// These rows survive a restart between a ledger checkpoint and the final reconciliation.
const CLOSED_ROLLUP_CORRECTIONS: Bytes = Bytes::new("closed_rollup_corrections");
const CLOSED_REPLAY_DAYS: Bytes = Bytes::new("closed_replay_days");
const CLOSED_REPLAY_ARCHIVED: Index = Index::new("closed_replay_archived");

#[derive(Serialize, Deserialize, Default)]
struct ClosedReplayDay {
    expected_parts: u32,
    seen_parts: Vec<u32>,
}

fn record_closed_replay_part(
    txn: &WriteTransaction,
    day: u32,
    part: u32,
    parts: u32,
    archived: &[(u32, u32)],
) -> Result<()> {
    let day_key = Key::new().u32(day);
    let mut state: ClosedReplayDay = match get(txn, CLOSED_REPLAY_DAYS, day_key.as_slice())? {
        Some(bytes) => db::unpack(&bytes)?,
        None => ClosedReplayDay {
            expected_parts: parts,
            seen_parts: Vec::new(),
        },
    };
    if state.expected_parts != parts {
        fail!("corrupt", "day_closed parts mismatch for day");
    }
    if let Err(index) = state.seen_parts.binary_search(&part) {
        state.seen_parts.insert(index, part);
    }
    put(txn, CLOSED_REPLAY_DAYS, day_key.as_slice(), &db::pack(&state)?)?;
    let mut table = txn.open_table(CLOSED_REPLAY_ARCHIVED)?;
    for &(a, w) in archived {
        table.insert(Key::new().u32(day).u32(a).u32(w).as_slice(), ())?;
    }
    Ok(())
}

fn table_exists(read: &redb::ReadTransaction, def: Bytes) -> Result<bool> {
    match read.open_table(def) {
        Ok(_) => Ok(true),
        Err(redb::TableError::TableDoesNotExist(_)) => Ok(false),
        Err(error) => Err(error.into()),
    }
}

#[derive(Serialize, Deserialize)]
struct ResetCorrection {
    deltas: Vec<(u64, f64)>,
    consumed_if_all_kept: Option<f64>,
}

#[derive(Serialize, Deserialize, Default)]
struct DayCorrections {
    /// True once that day's `usage.day_closed` restored its archived snapshot rather than
    /// keeping the rebuilt fast-path rollups or leaving the day open.
    archived: bool,
    hours: Vec<(u8, HourCorrection)>,
}

#[derive(Serialize, Deserialize)]
struct HourCorrection {
    /// True when `retained_hour_correction` verified the hour's full pre-close prefix.
    verified: bool,
    deltas: Vec<(u64, f64)>,
    consumed_if_all_kept: Option<f64>,
}

fn merge_period_deltas(day_corr: &mut DayCorrections, hour: u8, deltas: &[(u64, f64)]) -> bool {
    if deltas.is_empty() {
        return false;
    }
    match day_corr.hours.binary_search_by_key(&hour, |(h, _)| *h) {
        Ok(index) => {
            let existing = &mut day_corr.hours[index].1;
            if existing.verified {
                return false;
            }
            let mut changed = false;
            for &delta in deltas {
                if !existing.deltas.iter().any(|(at, _)| *at == delta.0) {
                    existing.deltas.push(delta);
                    changed = true;
                }
            }
            changed
        }
        Err(index) => {
            let mut deduped: Vec<(u64, f64)> = Vec::with_capacity(deltas.len());
            for &delta in deltas {
                if !deduped.iter().any(|(at, _)| *at == delta.0) {
                    deduped.push(delta);
                }
            }
            day_corr.hours.insert(
                index,
                (
                    hour,
                    HourCorrection {
                        verified: false,
                        deltas: deduped,
                        consumed_if_all_kept: None,
                    },
                ),
            );
            true
        }
    }
}

fn record_cross_day_resets(
    txn: &WriteTransaction,
    (a, w): (u32, u32),
    day: u32,
    recovered_resets: &[(u64, f64)],
) -> Result<()> {
    let mut by_day: std::collections::BTreeMap<u32, Vec<(u8, (u64, f64))>> = std::collections::BTreeMap::new();
    for &(at, extra) in recovered_resets {
        let target_day = day_of(at);
        if target_day != day {
            by_day
                .entry(target_day)
                .or_default()
                .push(((hour_of(at) % 24) as u8, (at, extra)));
        }
    }
    for (target_day, entries) in by_day {
        let target_key = Key::new().u32(a).u32(w).u32(target_day);
        let mut day_corr: DayCorrections = match get(txn, CLOSED_ROLLUP_CORRECTIONS, target_key.as_slice())? {
            Some(bytes) => db::unpack(&bytes)?,
            None => DayCorrections::default(),
        };
        let mut changed = false;
        for (hour, delta) in entries {
            changed |= merge_period_deltas(&mut day_corr, hour, &[delta]);
        }
        if changed {
            put(
                txn,
                CLOSED_ROLLUP_CORRECTIONS,
                target_key.as_slice(),
                &db::pack(&day_corr)?,
            )?;
        }
    }
    Ok(())
}

/// Verify the retained prefix of an archived hour against both reset rules. The archived row
/// count excludes readings that arrived after the close.
fn retained_hour_correction<'a>(
    mut previous: Option<&'a Row>,
    spans: &'a [(u64, Row)],
    saved: &Rollup,
) -> Option<ResetCorrection> {
    let mut by_rule = [Rollup::default(), Rollup::default()];
    let mut deltas = Vec::new();
    for (t, row) in spans.iter().take(saved.rows as usize) {
        if let Some(prev) = previous
            && let (Some(up), Some(u)) = (prev.vals.used_pct, row.vals.used_pct)
            && !prev.vals.cached
            && !row.vals.cached
        {
            let corrected = is_reset(prev.last_seen as i64, &prev.vals, *t as i64, &row.vals);
            let legacy = is_reset_with_shift(prev.last_seen as i64, &prev.vals, *t as i64, &row.vals, false);
            if corrected && prev.vals.same(&row.vals) {
                // An unchanged gap can be a sighting rather than a measurement.
                return None;
            }
            if corrected && !legacy {
                deltas.push((*t, u.max(0.0) - (u - up).max(0.0)));
            }
            for (rollup, reset) in by_rule.iter_mut().zip([legacy, corrected]) {
                let added = if reset { u.max(0.0) } else { (u - up).max(0.0) };
                rollup.consumed = (rollup.consumed + added) as f32 as f64;
                if reset {
                    rollup.resets += 1;
                    rollup.last_reset_ms = Some(*t as i64);
                }
            }
        }
        previous = Some(row);
    }
    let [legacy, corrected] = by_rule;
    let matches =
        |r: &Rollup| (r.resets, r.last_reset_ms, r.consumed) == (saved.resets, saved.last_reset_ms, saved.consumed);
    if matches(&corrected) {
        return Some(ResetCorrection {
            deltas: Vec::new(),
            consumed_if_all_kept: None,
        });
    }
    matches(&legacy).then_some(ResetCorrection {
        deltas,
        consumed_if_all_kept: Some(corrected.consumed),
    })
}

/// Apply corrections and prune unarchived provisional closed-day rollups only after every close
/// part has been replayed. A later close can restore a partially retired period over a split
/// observed in an earlier day's readings, and a multipart close can span replay checkpoints.
fn finish_closed_rollups(db: &redb::Database) -> Result<()> {
    let (has_corrections, has_replay_days) = {
        let read = db.begin_read()?;
        (
            table_exists(&read, CLOSED_ROLLUP_CORRECTIONS)?,
            table_exists(&read, CLOSED_REPLAY_DAYS)?,
        )
    };
    if !has_corrections && !has_replay_days {
        return Ok(());
    }
    let txn = begin(db)?;
    if has_corrections {
        let entries: Vec<(Vec<u8>, DayCorrections)> = {
            let corrections = txn.open_table(CLOSED_ROLLUP_CORRECTIONS)?;
            let mut out = Vec::new();
            for entry in corrections.iter()? {
                let (key, value) = entry?;
                out.push((key.value().to_vec(), db::unpack(value.value())?));
            }
            out
        };
        for (key, day_corr) in entries {
            let key = key.as_slice();
            if !day_corr.archived || day_corr.hours.iter().all(|(_, c)| c.deltas.is_empty()) {
                continue;
            }
            let a = db::be_u32(key, 0);
            let w = db::be_u32(key, 4);
            let Some(hours) = get(&txn, db::ROLLUP_HOURS, key)? else {
                if day_corr.hours.iter().any(|(_, c)| c.verified && !c.deltas.is_empty()) {
                    fail!("corrupt", "pending correction has no archived hours");
                }
                continue;
            };
            let Some(day) = get(&txn, db::ROLLUP_DAY, key)? else {
                fail!("corrupt", "pending correction has no archived day");
            };
            let mut hours = pack::decode_hours(&hours)?;
            let mut day = Rollup::decode(&day)?;
            let mut changed = false;
            for (hour, correction) in day_corr.hours {
                if correction.deltas.is_empty() {
                    continue;
                }
                let Ok(index) = hours.binary_search_by_key(&hour, |(h, _)| *h) else {
                    if correction.verified {
                        fail!("corrupt", "pending correction is outside the archived hours");
                    }
                    continue;
                };
                let saved = &mut hours[index].1;
                let old = (saved.consumed, saved.resets, saved.last_reset_ms);
                let mut all_kept = true;
                for (at, extra) in correction.deltas {
                    if read_period(&txn, a, w, at)?.is_some() {
                        saved.consumed += extra;
                        saved.resets += 1;
                        saved.last_reset_ms = saved.last_reset_ms.max(Some(at as i64));
                    } else {
                        all_kept = false;
                    }
                }
                if all_kept && let Some(consumed) = correction.consumed_if_all_kept {
                    saved.consumed = consumed;
                }
                if (saved.consumed, saved.resets, saved.last_reset_ms) != old {
                    day.consumed += saved.consumed - old.0;
                    day.resets += saved.resets - old.1;
                    day.last_reset_ms = day.last_reset_ms.max(saved.last_reset_ms);
                    changed = true;
                }
            }
            if changed {
                put(&txn, db::ROLLUP_HOURS, key, &pack::encode_hours(&hours))?;
                put(&txn, db::ROLLUP_DAY, key, &day.encode())?;
            }
        }
        txn.delete_table(CLOSED_ROLLUP_CORRECTIONS)?;
    }

    if has_replay_days {
        let mut complete_days = std::collections::HashSet::new();
        let mut has_incomplete = false;
        {
            let days = txn.open_table(CLOSED_REPLAY_DAYS)?;
            for entry in days.iter()? {
                let (key, value) = entry?;
                let day = db::be_u32(key.value(), 0);
                let state: ClosedReplayDay = db::unpack(value.value())?;
                if state.expected_parts > 0 && state.seen_parts.len() == state.expected_parts as usize {
                    complete_days.insert(day);
                } else {
                    has_incomplete = true;
                }
            }
        }
        if !complete_days.is_empty() {
            let unarchived = |def: Bytes| -> Result<Vec<Vec<u8>>> {
                let archived = txn.open_table(CLOSED_REPLAY_ARCHIVED)?;
                let table = txn.open_table(def)?;
                let mut victims = Vec::new();
                for entry in table.iter()? {
                    let (key, _) = entry?;
                    let raw = key.value();
                    let day = db::be_u32(raw, 8);
                    if !complete_days.contains(&day) {
                        continue;
                    }
                    let a = db::be_u32(raw, 0);
                    let w = db::be_u32(raw, 4);
                    if archived.get(Key::new().u32(day).u32(a).u32(w).as_slice())?.is_none() {
                        victims.push(raw.to_vec());
                    }
                }
                Ok(victims)
            };
            let day_victims = unarchived(db::ROLLUP_DAY)?;
            let hour_victims = unarchived(db::ROLLUP_HOURS)?;
            if !day_victims.is_empty() {
                let mut table = txn.open_table(db::ROLLUP_DAY)?;
                for key in &day_victims {
                    table.remove(key.as_slice())?;
                }
            }
            if !hour_victims.is_empty() {
                let mut table = txn.open_table(db::ROLLUP_HOURS)?;
                for key in &hour_victims {
                    table.remove(key.as_slice())?;
                }
            }
            if has_incomplete {
                let mut days = txn.open_table(CLOSED_REPLAY_DAYS)?;
                let mut archived = txn.open_table(CLOSED_REPLAY_ARCHIVED)?;
                for &day in &complete_days {
                    let prefix = Key::new().u32(day);
                    let end = db::prefix_end(prefix.as_slice());
                    days.remove(prefix.as_slice())?;
                    let mut keys = Vec::new();
                    for entry in archived.range(prefix.as_slice()..end.as_slice())? {
                        keys.push(entry?.0.value().to_vec());
                    }
                    for key in keys {
                        archived.remove(key.as_slice())?;
                    }
                }
            }
        }
        if !has_incomplete {
            txn.delete_table(CLOSED_REPLAY_DAYS)?;
            txn.delete_table(CLOSED_REPLAY_ARCHIVED)?;
        }
    }

    txn.commit()?;
    Ok(())
}

fn restore_closed_rollups(
    txn: &WriteTransaction,
    series @ (a, w): (u32, u32),
    day: u32,
    saved_hours: Vec<(u8, Rollup)>,
    mut saved_day: Rollup,
    recovered_resets: &[(u64, f64)],
    replay: Option<ReplayReadings>,
) -> Result<bool> {
    let key = Key::new().u32(a).u32(w).u32(day);
    let key = key.as_slice();
    let Some(replay) = replay else {
        // A normal close snapshots the very rollups already in redb.
        return Ok(true);
    };
    record_cross_day_resets(txn, series, day, recovered_resets)?;
    let rebuilt_day = get(txn, db::ROLLUP_DAY, key)?.map(|b| Rollup::decode(&b)).transpose()?;
    let rebuilt_hours = get(txn, db::ROLLUP_HOURS, key)?
        .map(|b| pack::decode_hours(&b))
        .transpose()?
        .unwrap_or_default();

    let from = u64::from(day) * DAY_MS;
    let readings = txn.open_table(db::READING_DAY)?;
    let open = open_spans_for(&txn.open_table(db::LATEST)?, [series])?;
    let before_day = if from > 0 {
        span_at(&readings, &open, series, from - 1)?
    } else {
        None
    };
    let complete_day =
        replay == ReplayReadings::Complete || (replay == ReplayReadings::RetiredPrefix && before_day.is_some());

    if replay == ReplayReadings::Complete
        && rebuilt_day.as_ref().is_some_and(|r| same_rollup_input(&saved_day, r))
        && rebuilt_hours.len() == saved_hours.len()
        && rebuilt_hours
            .iter()
            .zip(&saved_hours)
            .all(|((hour, rebuilt), (saved_hour, saved))| hour == saved_hour && same_rollup_input(saved, rebuilt))
    {
        return Ok(true);
    }

    // During replay, all retained readings are seen before the close. The difference between
    // that count and the archived count is exact when the day's readings are all present.
    let late_rows = rebuilt_day.as_ref().map_or(0, |r| r.rows).checked_sub(saved_day.rows);
    let late_rows = late_rows.filter(|_| complete_day);
    if let Some(count) = late_rows {
        saved_day.late_rows = saved_day.late_rows.max(count);
    }

    let mut spans = Vec::new();
    visit_spans(&readings, &open, series, (from, from + DAY_MS - 1), |t, row| {
        spans.push((t, row));
        Ok(true)
    })?;
    let mut day_corr: DayCorrections = match get(txn, CLOSED_ROLLUP_CORRECTIONS, key)? {
        Some(bytes) => db::unpack(&bytes)?,
        None => DayCorrections::default(),
    };
    day_corr.archived = true;
    for (hour, saved) in &saved_hours {
        let start = from + u64::from(*hour) * HOUR_MS;
        let lo = spans.partition_point(|(t, _)| *t < start);
        let hi = spans.partition_point(|(t, _)| *t < start + HOUR_MS);
        let previous = if lo > 0 {
            Some(&spans[lo - 1].1)
        } else {
            before_day.as_ref().map(|(_, row)| row)
        };
        let complete_hour = complete_day || (replay == ReplayReadings::RetiredPrefix && previous.is_some());
        let rebuilt_rows = rebuilt_hours.iter().find(|(h, _)| h == hour).map_or(0, |(_, r)| r.rows);
        let exact_spans = hi - lo == rebuilt_rows as usize && rebuilt_rows >= saved.rows;
        let verified = (complete_hour && exact_spans)
            .then(|| retained_hour_correction(previous, &spans[lo..hi], saved))
            .flatten();
        if let Some(correction) = verified {
            let entry = HourCorrection {
                verified: true,
                deltas: correction.deltas,
                consumed_if_all_kept: correction.consumed_if_all_kept,
            };
            match day_corr.hours.binary_search_by_key(hour, |(h, _)| *h) {
                Ok(index) => day_corr.hours[index].1 = entry,
                Err(index) => day_corr.hours.insert(index, (*hour, entry)),
            }
        } else {
            // A complete archived period can also prove its resets when only part of an
            // hour survives.
            let deltas: Vec<_> = recovered_resets
                .iter()
                .copied()
                .filter(|(at, _)| *at >= start && *at < start + HOUR_MS)
                .collect();
            merge_period_deltas(&mut day_corr, *hour, &deltas);
        }
    }
    put(txn, CLOSED_ROLLUP_CORRECTIONS, key, &db::pack(&day_corr)?)?;
    if saved_hours.is_empty() {
        txn.open_table(db::ROLLUP_HOURS)?.remove(key)?;
    } else {
        put(txn, db::ROLLUP_HOURS, key, &pack::encode_hours(&saved_hours))?;
    }
    put(txn, db::ROLLUP_DAY, key, &saved_day.encode())?;
    Ok(late_rows.is_some())
}

fn restore_closed_period(
    txn: &WriteTransaction,
    (a, w): (u32, u32),
    start: u64,
    mut saved: Period,
) -> Result<Vec<(u64, f64)>> {
    if saved.end_ms < 0 || (saved.end_ms as u64) < start {
        fail!("corrupt", "day_closed period ends before it starts");
    }
    // The normal day close already has this exact row. It only needs the emitted marker.
    if read_period(txn, a, w, start)?.as_ref() == Some(&saved) {
        saved.emitted = true;
        write_period(txn, a, w, start, &saved)?;
        return Ok(Vec::new());
    }
    let prefix = Key::new().u32(a).u32(w);
    let first = prefix.clone().u64(start);
    let past_end = prefix.clone().u64(saved.end_ms as u64 + 1);
    let mut overlaps = Vec::<(u64, Period)>::new();
    {
        let table = txn.open_table(db::PERIOD)?;
        if let Some(item) = table.range(prefix.as_slice()..first.as_slice())?.next_back() {
            let (key, value) = item?;
            let period: Period = db::unpack(value.value())?;
            if period.end_ms > start as i64 {
                overlaps.push((db::be_u64(key.value(), 8), period));
            }
        }
        for item in table.range(first.as_slice()..past_end.as_slice())? {
            let (key, value) = item?;
            let other_start = db::be_u64(key.value(), 8);
            let period: Period = db::unpack(value.value())?;
            // Two distinct observations can have the same timestamp. A following period that
            // continues beyond the saved interval can share its endpoint.
            if other_start == saved.end_ms as u64 && other_start != start && period.end_ms > saved.end_ms {
                continue;
            }
            overlaps.push((other_start, period));
        }
    }
    let reset_deltas: Vec<_> = overlaps
        .windows(2)
        .map(|pair| (pair[1].0, pair[0].1.end_used))
        .collect();
    let combined = overlaps.iter().map(|(_, period)| period.consumed).sum::<f64>();
    let old_consumed = combined - reset_deltas.iter().map(|(_, extra)| extra).sum::<f64>();
    // A split adds the previous reading's used points to consumption. Verify that undoing all
    // splits recovers the saved interval as well as its sample count and measured values.
    if let (Some((first_start, first)), Some((_, last))) = (overlaps.first(), overlaps.last())
        && overlaps.len() > 1
        && *first_start == start
        && last.end_ms == saved.end_ms
        && first.start_used == saved.start_used
        && last.end_used == saved.end_used
        && last.reset_at_ms == saved.reset_at_ms
        && overlaps.windows(2).all(|pair| pair[0].1.end_ms < pair[1].0 as i64)
        && overlaps.iter().all(|(_, period)| period.is_final)
        && overlaps.iter().map(|(_, period)| u64::from(period.rows)).sum::<u64>() == u64::from(saved.rows)
        && overlaps
            .iter()
            .map(|(_, period)| period.max_used)
            .fold(f64::NEG_INFINITY, f64::max)
            == saved.max_used
        && overlaps.iter().filter_map(|(_, period)| period.hit_limit_ms).min() == saved.hit_limit_ms
        && (old_consumed - saved.consumed).abs() <= 1e-9 * saved.consumed.abs().max(1.0)
    {
        for (start, mut period) in overlaps {
            period.emitted = true;
            write_period(txn, a, w, start, &period)?;
        }
        return Ok(reset_deltas);
    }
    // The snapshot owns this interval. Remove partial replay rows before restoring it so the
    // same sample never appears twice.
    if overlaps.iter().any(|(other, _)| *other != start) {
        if let Some(mut latest) = read_latest(txn, a, w)?
            && latest.period_start != start
            && overlaps.iter().any(|(other, _)| *other == latest.period_start)
        {
            latest.period_start = start;
            write_latest(txn, a, w, &latest)?;
        }
        let mut table = txn.open_table(db::PERIOD)?;
        for (other, _) in overlaps.into_iter().filter(|(other, _)| *other != start) {
            table.remove(prefix.clone().u64(other).as_slice())?;
        }
    }
    saved.is_final = true;
    saved.emitted = true;
    write_period(txn, a, w, start, &saved)?;
    Ok(Vec::new())
}

/// An open period rebuilt from the surviving readings can start later than its true start:
/// retention retired the readings its first deltas were measured from, and the close archive
/// proves the series was already active before the rebuilt start. Disclose the unavailable
/// head with the period's bounds — the gap rule `span_at` uses for a burn query's start (7.2) —
/// instead of letting the consumed total silently begin at the first surviving reading.
/// Mirrors `late_rows_unavailable`; the total itself stays as rebuilt, never invented.
///
/// One event can rebuild several periods, and the finding key is only log, kind and range: two
/// accounts whose periods start at different times would otherwise collapse into whichever
/// arrived first (and the persisted copy could be the other one). Every affected period is named
/// in one diagnostic, with its account, window and bounds.
fn open_period_heads(txn: &WriteTransaction, payload: &Json) -> Result<Vec<Finding>> {
    let readings = txn.open_table(db::READING_DAY)?;
    let mut affected: Vec<(String, String, u64, i64, u64)> = Vec::new();
    for series in payload["series"].as_array().into_iter().flatten() {
        let account: AccountObs = serde_json::from_value(series["account"].clone())?;
        let window: WindowObs = serde_json::from_value(series["window"].clone())?;
        let a = db::intern(txn, db::KIND_ACCOUNT, &account.identity)?;
        let w = db::intern(txn, db::KIND_WINDOW, &window.identity)?;
        let Some(latest) = read_latest(txn, a, w)? else {
            continue;
        };
        let start = latest.period_start;
        let Some(period) = read_period(txn, a, w, start)? else {
            continue;
        };
        // A final period keeps its archived total or a visible reset: its head is proven.
        if period.is_final {
            continue;
        }
        let Some(meta) = get(txn, db::SERIES, Key::new().u32(a).u32(w).as_slice())? else {
            continue;
        };
        let first_ms = db::unpack::<SeriesMeta>(&meta)?.first_ms.max(0) as u64;
        // The series began at or after the rebuilt start: no earlier reading to lose.
        if first_ms >= start {
            continue;
        }
        // A kept reading before the start proves the head (the reset that opened this period
        // is visible); only a gap discloses, as `span_at` does for a burn query's start.
        let open = open_spans_for(&txn.open_table(db::LATEST)?, [(a, w)])?;
        if span_at(&readings, &open, (a, w), start.saturating_sub(1))?.is_some() {
            continue;
        }
        affected.push((
            account.identity.clone(),
            window.identity.clone(),
            start,
            period.end_ms,
            first_ms,
        ));
    }
    if affected.is_empty() {
        return Ok(Vec::new());
    }
    let periods: Vec<String> = affected
        .iter()
        .map(|(account, window, start, end, first_ms)| {
            format!("{account} on {window}: period start {start} ms, end {end} ms, series history from {first_ms} ms")
        })
        .collect();
    let total = if affected.len() == 1 {
        "its consumed total starts at the first surviving reading"
    } else {
        "their consumed totals start at the first surviving readings"
    };
    Ok(vec![crate::engine::finding(
        "readings",
        "period_rows_unavailable",
        &format!(
            "Some early readings of an open period could not be reconstructed from the retained readings; {total} ({})",
            periods.join("; ")
        ),
    )])
}

fn project_day_closed(txn: &WriteTransaction, payload: &Json, replay: Option<ReplayReadings>) -> Result<bool> {
    let day = payload["day"].as_u64().unwrap_or(u64::MAX) as u32;
    if day == u32::MAX {
        fail!("corrupt", "day_closed without a day");
    }
    let (part, parts) = match (payload.get("part"), payload.get("parts")) {
        (None, None) => (0u32, 1u32),
        (Some(part), Some(parts)) => {
            let part = part.as_u64().and_then(|v| u32::try_from(v).ok());
            let parts = parts.as_u64().and_then(|v| u32::try_from(v).ok());
            match (part, parts) {
                (Some(part), Some(parts)) if parts > 0 && part < parts => (part, parts),
                _ => fail!("corrupt", "day_closed has invalid part bounds"),
            }
        }
        _ => fail!("corrupt", "day_closed has incomplete part bounds"),
    };
    let mut complete = true;
    let mut archived = Vec::new();
    for series in payload["series"].as_array().into_iter().flatten() {
        let account: AccountObs = serde_json::from_value(series["account"].clone())?;
        let window: WindowObs = serde_json::from_value(series["window"].clone())?;
        let day_rollup = rollup_from_json(&series["day_rollup"])?;
        // Compare the whole day so it cannot acquire hours from late readings on replay.
        let mut hours = Vec::new();
        for hour in series["hours"].as_array().into_iter().flatten() {
            let h = hour["hour"].as_u64().unwrap_or(u64::MAX);
            if h / 24 != day as u64 {
                fail!("corrupt", "day_closed hour outside its day");
            }
            hours.push(((h % 24) as u8, rollup_from_json(&hour["rollup"])?));
        }
        hours.sort_by_key(|(h, _)| *h);
        let mut periods = Vec::new();
        for period in series["periods"].as_array().into_iter().flatten() {
            let start = period["start_ms"].as_u64().unwrap_or(0);
            let value: Period = serde_json::from_value(period["period"].clone())?;
            if value.end_ms < 0 || (value.end_ms as u64) < start {
                fail!("corrupt", "day_closed period ends before it starts");
            }
            periods.push((start, value));
        }
        let bounds = archive_bounds(day, &hours, &periods);
        let a = db::intern(txn, db::KIND_ACCOUNT, &account.identity)?;
        let p = db::intern(txn, db::KIND_PROVIDER, &account.provider)?;
        let w = db::intern(txn, db::KIND_WINDOW, &window.identity)?;
        archived.push((a, w));
        upsert_account_from_close(txn, a, &account, bounds)?;
        upsert_window_from_close(txn, a, p, w, &window, bounds)?;
        let mut recovered_resets = Vec::new();
        for (start, value) in periods {
            recovered_resets.extend(restore_closed_period(txn, (a, w), start, value)?);
        }
        complete &= restore_closed_rollups(txn, (a, w), day, hours, day_rollup, &recovered_resets, replay)?;
    }
    if replay.is_some() {
        record_closed_replay_part(txn, day, part, parts, &archived)?;
    }
    put_index(txn, db::DAY_CLOSED, Key::new().u32(day).as_slice())?;
    let through: Option<u32> = db::get_meta(txn, "closed_through_day")?.and_then(|v| v.parse().ok());
    if through.map(|d| day > d).unwrap_or(true) {
        db::set_meta(txn, "closed_through_day", &day.to_string())?;
    }
    Ok(complete)
}

// ----------------------------------------------------------------------------- engine operations

/// What the store did with each observation.
#[derive(Serialize, Default)]
pub struct RecordResult {
    pub sampled: usize,
    pub seen: usize,
    pub skipped: usize,
    pub rejected: usize,
}

/// Decides and records observations, oldest first (docs/store.md 2.2, the JSON history's rules):
/// an unchanged account is `usage.seen` at most once per five-minute bucket; a change is
/// `usage.sampled`; an older or duplicate sample is skipped.
pub fn record(engine: &Engine, observations: Vec<Sampled>) -> Result<RecordResult> {
    let mut result = RecordResult::default();
    let mut pending: Vec<Sampled> = Vec::new();
    for obs in observations {
        if obs.validate().is_err() {
            result.rejected += 1;
        } else {
            pending.push(obs);
        }
    }
    pending.sort_by_key(|o| (o.sampled_at_ms, o.observed_at_ms));
    for chunk in pending.chunks(crate::engine::PROJECTOR_BATCH / 2) {
        let counts = engine.commit(LogId::Readings, |batch| {
            let mut counts = RecordResult::default();
            let mut sampled: Vec<Sampled> = Vec::new();
            let mut seen: Vec<Seen> = Vec::new();
            let mut waiting: std::collections::HashSet<String> = std::collections::HashSet::new();
            for obs in chunk {
                // An account already waiting in this tick's events is decided against its
                // projected state, so the waiting events go first.
                if waiting.contains(&obs.account.identity) || waiting.len() >= ACCOUNTS_PER_EVENT {
                    flush(batch, &mut sampled, &mut seen)?;
                    waiting.clear();
                }
                match decide(batch, obs)? {
                    Decision::Skip => counts.skipped += 1,
                    Decision::Seen => {
                        seen.push(Seen {
                            account_identity: obs.account.identity.clone(),
                            sampled_at_ms: obs.sampled_at_ms,
                            observed_at_ms: obs.observed_at_ms,
                            import_ref: obs.import_ref.clone(),
                        });
                        waiting.insert(obs.account.identity.clone());
                        counts.seen += 1;
                    }
                    Decision::Sampled => {
                        sampled.push(obs.clone());
                        waiting.insert(obs.account.identity.clone());
                        counts.sampled += 1;
                    }
                }
            }
            flush(batch, &mut sampled, &mut seen)?;
            Ok(counts)
        })?;
        result.sampled += counts.sampled;
        result.seen += counts.seen;
        result.skipped += counts.skipped;
    }
    Ok(result)
}

/// Appends one tick's waiting observations: one `usage.sampled`, then one `usage.seen`.
fn flush(batch: &mut Batch<'_>, sampled: &mut Vec<Sampled>, seen: &mut Vec<Seen>) -> Result<()> {
    if !sampled.is_empty() {
        let first = sampled.iter().map(|o| o.sampled_at_ms).min().unwrap_or(0);
        let payload = SampledBatch {
            observations: std::mem::take(sampled),
        };
        let mut event = Event::new(
            "usage.sampled",
            now_ms(),
            msgpack::from_json(&serde_json::to_value(&payload)?)?,
        );
        event.source_at_ms = Some(first.max(0) as u64);
        batch.push(event)?;
    }
    if !seen.is_empty() {
        let first = seen.iter().map(|o| o.sampled_at_ms).min().unwrap_or(0);
        let payload = SeenBatch {
            accounts: std::mem::take(seen),
        };
        let mut event = Event::new(
            "usage.seen",
            now_ms(),
            msgpack::from_json(&serde_json::to_value(&payload)?)?,
        );
        event.source_at_ms = Some(first.max(0) as u64);
        batch.push(event)?;
    }
    Ok(())
}

enum Decision {
    Skip,
    Seen,
    Sampled,
}

fn decide(batch: &Batch<'_>, obs: &Sampled) -> Result<Decision> {
    let txn = batch.txn;
    let a = db::lookup_id(&txn.open_table(db::DICT_REV)?, db::KIND_ACCOUNT, &obs.account.identity)?;
    let previous: Option<AccountLatest> = match a {
        Some(a) => match get(txn, db::ACCOUNT_LATEST, Key::new().u32(a).as_slice())? {
            Some(b) => Some(db::unpack(&b)?),
            None => None,
        },
        None => None,
    };
    let Some(prev) = previous else {
        // An initial unavailable row is not a measured zero.
        return Ok(if obs.windows.is_empty() {
            Decision::Skip
        } else {
            Decision::Sampled
        });
    };
    if obs.sampled_at_ms < prev.sampled_ms {
        return Ok(Decision::Skip);
    }
    let same = obs.digest()? == prev.digest;
    if same && obs.sampled_at_ms == prev.sampled_ms {
        return Ok(Decision::Skip);
    }
    if obs.windows.is_empty() && prev.window_ids.is_empty() && obs.account.status == prev.status {
        return Ok(Decision::Skip);
    }
    if same {
        let bucket = |t: i64| t.div_euclid(BUCKET_MS as i64);
        return Ok(if bucket(prev.sampled_ms) == bucket(obs.sampled_at_ms) {
            Decision::Skip
        } else {
            Decision::Seen
        });
    }
    Ok(Decision::Sampled)
}

/// Appends `usage.day_closed` for every finished UTC day not yet closed (2 hours after it ends).
pub fn close_days(engine: &Engine, now: u64) -> Result<Json> {
    let mut closed = Vec::new();
    loop {
        let day = engine.commit(LogId::Ledger, |batch| {
            let txn = batch.txn;
            let through: Option<u32> = db::get_meta(txn, "closed_through_day")?.and_then(|v| v.parse().ok());
            let next = match through {
                Some(d) => d + 1,
                None => {
                    let readings = txn.open_table(db::READING_DAY)?;
                    let latest = txn.open_table(db::LATEST)?;
                    match oldest_reading(&readings, &latest)? {
                        Some(t) => day_of(t),
                        None => return Ok(None),
                    }
                }
            };
            let day_end = (next as u64 + 1) * DAY_MS;
            if now < day_end + CLOSE_GRACE_MS {
                return Ok(None);
            }
            let series = day_series(txn, next)?;
            let chunks: Vec<Vec<Json>> = if series.is_empty() {
                vec![Vec::new()]
            } else {
                series.chunks(DAY_CLOSED_SERIES_PER_EVENT).map(|c| c.to_vec()).collect()
            };
            let parts = chunks.len();
            for (i, chunk) in chunks.into_iter().enumerate() {
                let payload = json!({ "day": next, "part": i, "parts": parts, "series": chunk });
                let mut event = Event::new("usage.day_closed", now_ms(), msgpack::from_json(&payload)?);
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

fn day_series(txn: &WriteTransaction, day: u32) -> Result<Vec<Json>> {
    let mut keys = Vec::new();
    {
        let table = txn.open_table(db::SERIES)?;
        for item in table.iter()? {
            let (k, _) = item?;
            keys.push((db::be_u32(k.value(), 0), db::be_u32(k.value(), 4)));
        }
    }
    let mut out = Vec::new();
    for (a, w) in keys {
        if let Some(entry) = series_close(txn, (a, w), day)? {
            out.push(entry);
        }
    }
    Ok(out)
}

/// One series' entry in a day's close: its metadata, hourly and day rollups, and its final reset
/// periods not yet emitted by a close. `None` when the series has no rollup that day.
fn series_close(txn: &WriteTransaction, (a, w): (u32, u32), day: u32) -> Result<Option<Json>> {
    let Some(day_rollup) = get(txn, db::ROLLUP_DAY, Key::new().u32(a).u32(w).u32(day).as_slice())? else {
        return Ok(None);
    };
    let Some(value) = get(txn, db::SERIES, Key::new().u32(a).u32(w).as_slice())? else {
        return Ok(None);
    };
    let series: SeriesMeta = db::unpack(&value)?;
    let account: AccountMeta = db::unpack(&get(txn, db::ACCOUNT, Key::new().u32(a).as_slice())?.unwrap_or_default())?;
    let window: WindowMeta = db::unpack(&get(txn, db::WINDOW, Key::new().u32(w).as_slice())?.unwrap_or_default())?;
    let mut hours = Vec::new();
    if let Some(b) = get(txn, db::ROLLUP_HOURS, Key::new().u32(a).u32(w).u32(day).as_slice())? {
        for (hour, rollup) in pack::decode_hours(&b)? {
            hours.push(json!({ "hour": day * 24 + hour as u32, "rollup": rollup_to_json(&rollup) }));
        }
    }
    let mut periods = Vec::new();
    {
        let table = txn.open_table(db::PERIOD)?;
        let prefix = Key::new().u32(a).u32(w);
        let end = db::prefix_end(prefix.as_slice());
        for item in table.range(prefix.as_slice()..end.as_slice())? {
            let (k, v) = item?;
            let period: Period = db::unpack(v.value())?;
            if period.is_final && !period.emitted {
                periods.push(json!({ "start_ms": db::be_u64(k.value(), 8), "period": period }));
            }
        }
    }
    Ok(Some(json!({
        "account": AccountObs {
            identity: account.identity, provider: account.provider, account_id: account.account_id,
            plan: account.plan, platform: account.platform, source: String::new(), status: String::new(), is_active: false,
        },
        "window": WindowObs {
            identity: window.identity, key: window.key, label: series.label, kind: window.kind, unit: window.unit,
            window_minutes: series.window_minutes, pool_id: window.pool_id, pool_id_source: series.pool_id_source,
            pool_label: series.pool_label, model_ids: series.model_ids, ..Default::default()
        },
        "hours": hours,
        "day_rollup": rollup_to_json(&Rollup::decode(&day_rollup)?),
        "periods": periods,
    })))
}

/// Deletes readings and account states older than the retention (docs/store.md 5). Rollups,
/// periods and each series' open span stay. Returns how many spans and states went.
pub fn prune(engine: &Engine, now: u64) -> Result<Json> {
    if engine.config.retention_days == 0 {
        return Ok(json!({ "removedRows": 0, "cutoffMs": null, "policy": "forever" }));
    }
    let cutoff = now.saturating_sub(engine.config.retention_days * DAY_MS);
    let mut removed = 0usize;
    loop {
        let _logs = engine.lock_logs();
        let n = engine.with_db(|db| {
            let txn = begin(db)?;
            // Day values that can hold an expired span: per series, every day through the
            // cutoff's. A span still seen after the cutoff stays, so a day value is rewritten or
            // left as it is unless all its spans have expired.
            let mut victims: Vec<(Vec<u8>, Option<Vec<u8>>)> = Vec::new();
            let mut deleted = 0;
            {
                let series = txn.open_table(db::SERIES)?;
                let readings = txn.open_table(db::READING_DAY)?;
                'scan: for item in series.iter()? {
                    let (k, _) = item?;
                    let base = Key::new().bytes(k.value());
                    let last = base.clone().u32(day_key(cutoff));
                    for item in readings.range(base.as_slice()..=last.as_slice())? {
                        let (key, value) = item?;
                        let day = db::be_u32(key.value(), 8);
                        let spans = pack::decode_spans(day, value.value())?;
                        let before = spans.len();
                        let kept: Vec<(u64, Row)> = spans.into_iter().filter(|(_, r)| r.last_seen >= cutoff).collect();
                        if kept.len() == before {
                            continue;
                        }
                        deleted += before - kept.len();
                        let rewritten = if kept.is_empty() {
                            None
                        } else {
                            Some(pack::encode_spans(day, &kept)?)
                        };
                        victims.push((key.value().to_vec(), rewritten));
                        if victims.len() >= PRUNE_BATCH {
                            break 'scan;
                        }
                    }
                }
            }
            {
                let mut readings = txn.open_table(db::READING_DAY)?;
                for (key, rewritten) in &victims {
                    match rewritten {
                        Some(value) => readings.insert(key.as_slice(), value.as_slice())?.is_some(),
                        None => readings.remove(key.as_slice())?.is_some(),
                    };
                }
            }
            // Account states: every row that ended before the cutoff, except the current one.
            let mut states = Vec::new();
            {
                let latest = txn.open_table(db::ACCOUNT_LATEST)?;
                let mut current = std::collections::HashSet::new();
                for item in latest.iter()? {
                    let (k, v) = item?;
                    let al: AccountLatest = db::unpack(v.value())?;
                    current.insert((db::be_u32(k.value(), 0), al.state_t as u64));
                }
                let table = txn.open_table(db::ACCOUNT_STATE)?;
                for item in table.iter()? {
                    let (k, v) = item?;
                    let (a, t) = (db::be_u32(k.value(), 0), db::be_u64(k.value(), 4));
                    let state = AccountState::decode(v.value(), &txn.open_table(db::DICT)?)?;
                    if (state.last_seen as u64) < cutoff && !current.contains(&(a, t)) {
                        states.push(k.value().to_vec());
                    }
                    if states.len() >= PRUNE_BATCH {
                        break;
                    }
                }
            }
            for key in &states {
                txn.open_table(db::ACCOUNT_STATE)?.remove(key.as_slice())?;
            }
            txn.commit()?;
            Ok((victims.len(), states.len(), deleted + states.len()))
        })?;
        removed += n.2;
        if n.0 < PRUNE_BATCH && n.1 < PRUNE_BATCH {
            break;
        }
    }
    Ok(json!({ "removedRows": removed, "cutoffMs": cutoff }))
}

/// Retires sealed readings segments past retention once every projector has consumed them, the
/// days they hold are closed in the ledger, and (when backups run) a backup holds them.
pub fn retire_segments(engine: &Engine, now: u64, backed_up_through: Option<u64>) -> Result<Json> {
    if engine.config.retention_days == 0 {
        return Ok(json!({ "retired": 0, "policy": "forever" }));
    }
    let cutoff = now.saturating_sub(engine.config.retention_days * DAY_MS);
    let (consumed, closed_through) = engine.with_db(|db| {
        let read = db.begin_read()?;
        let table = read.open_table(db::CHECKPOINT)?;
        // Every projector of the readings log must have consumed a segment before it goes.
        let mut cp = u64::MAX;
        for name in ["usage/readings", "activity/readings"] {
            let seq = db::read_checkpoint(&table, name)?
                .map(|c| c.last_sequence_id)
                .unwrap_or(0);
            cp = cp.min(seq);
        }
        let meta = read.open_table(db::META)?;
        let closed: Option<u64> = meta
            .get("closed_through_day")?
            .and_then(|v| String::from_utf8_lossy(v.value()).parse().ok());
        Ok((cp, closed))
    })?;
    // Analytics usage history: a segment may hold raw changes of a day not yet closed in the ledger.
    let activity_open = crate::activity::oldest_open_day(engine)?;
    let mut logs = engine.lock_logs();
    let log = logs.get(LogId::Readings);
    let mut through = None;
    for s in &log.manifest().segments {
        let ok = s.end_ms < cutoff
            && s.end_seq <= consumed
            && closed_through.map(|d| s.end_ms / DAY_MS <= d).unwrap_or(false)
            && activity_open.map(|d| s.end_ms / DAY_MS < d as u64).unwrap_or(true)
            && backed_up_through.map(|b| s.end_seq <= b).unwrap_or(true);
        if !ok {
            break;
        }
        through = Some(s.start_seq);
    }
    let gone = match through {
        Some(start) => log.retire_through(start)?,
        None => Vec::new(),
    };
    drop(logs);
    if !gone.is_empty() {
        let payload = json!({ "log": "readings", "segments": gone.iter().map(|s| json!({"start_seq": s.start_seq, "end_seq": s.end_seq})).collect::<Vec<_>>() });
        let event = Event::new("store.segment_retired", now_ms(), msgpack::from_json(&payload)?);
        engine.commit(LogId::Ledger, |batch| batch.push(event).map(|_| ()))?;
    }
    Ok(json!({ "retired": gone.len() }))
}

// ----------------------------------------------------------------------------- queries

pub fn iso(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let millis = ms.rem_euclid(1000);
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    let rem = secs.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{millis:03}Z",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

fn window_json(window: &WindowMeta, series: &SeriesMeta, row: &Row) -> Json {
    let v = &row.vals;
    let mut out = serde_json::Map::new();
    out.insert("key".into(), json!(window.key));
    out.insert("label".into(), json!(series.label));
    out.insert("usedPercent".into(), json!(v.used_pct));
    out.insert("remainingPercent".into(), json!(v.remaining_pct));
    out.insert("resetAt".into(), json!(v.reset_at.map(iso)));
    out.insert("windowMinutes".into(), json!(v.window_minutes));
    out.insert("used".into(), json!(v.used));
    out.insert("limit".into(), json!(v.limit));
    out.insert("unit".into(), json!(window.unit));
    if let Some(kind) = &window.kind {
        out.insert("kind".into(), json!(kind));
    }
    out.insert("remaining".into(), json!(v.remaining));
    out.insert("expiresAt".into(), json!(v.expires_at.map(iso)));
    if let Some(u) = v.unlimited {
        out.insert("unlimited".into(), json!(u));
    }
    if let Some(e) = v.enabled {
        out.insert("enabled".into(), json!(e));
    }
    if let Some(c) = v.cached_sampled_at {
        out.insert("status".into(), json!("cached"));
        out.insert("sampledAt".into(), json!(iso(c)));
    }
    if let Some(p) = &window.pool_id {
        out.insert("poolId".into(), json!(p));
    }
    if let Some(p) = &series.pool_id_source {
        out.insert("poolIdSource".into(), json!(p));
    }
    if let Some(p) = &series.pool_label {
        out.insert("poolLabel".into(), json!(p));
    }
    if let Some(m) = &series.model_ids {
        out.insert("modelIds".into(), json!(m));
    }
    Json::Object(out)
}

type OpenSpans = std::collections::HashMap<(u32, u32), (u64, Row)>;

/// Each series' open span, from `latest`. An open span is newer than every span of its series
/// in `reading_day`.
fn open_spans(read: &redb::ReadTransaction) -> Result<OpenSpans> {
    let mut out = OpenSpans::new();
    for item in read.open_table(db::LATEST)?.iter()? {
        let (k, v) = item?;
        let b = v.value();
        if b.len() >= 16 {
            out.insert(
                (db::be_u32(k.value(), 0), db::be_u32(k.value(), 4)),
                (db::be_u64(b, 0), Row::decode(&b[16..])?),
            );
        }
    }
    Ok(out)
}

/// The open spans of the given series only: one `latest` read each.
fn open_spans_for<T: ReadableTable<&'static [u8], &'static [u8]>>(
    latest: &T,
    series: impl IntoIterator<Item = (u32, u32)>,
) -> Result<OpenSpans> {
    let mut out = OpenSpans::new();
    for (a, w) in series {
        if let Some(v) = latest.get(Key::new().u32(a).u32(w).as_slice())? {
            let b = v.value();
            if b.len() >= 16 {
                out.insert((a, w), (db::be_u64(b, 0), Row::decode(&b[16..])?));
            }
        }
    }
    Ok(out)
}

/// The accounts a query names by identity, through `dict_rev`: no account row is read.
fn accounts_named(read: &redb::ReadTransaction, identities: &[String]) -> Result<Vec<u32>> {
    let rev = read.open_table(db::DICT_REV)?;
    let mut ids = Vec::new();
    for identity in identities {
        if let Some(a) = db::lookup_id(&rev, db::KIND_ACCOUNT, identity)? {
            ids.push(a);
        }
    }
    ids.sort_unstable();
    ids.dedup();
    Ok(ids)
}

/// The windows with this key: the window table is read (one small row per window), no series.
fn windows_keyed(read: &redb::ReadTransaction, key: &str) -> Result<Vec<u32>> {
    let mut ids = Vec::new();
    for item in read.open_table(db::WINDOW)?.iter()? {
        let (k, v) = item?;
        let meta: WindowMeta = db::unpack(v.value())?;
        if meta.key == key {
            ids.push(db::be_u32(k.value(), 0));
        }
    }
    Ok(ids)
}

/// The series a filtered query reads, in key order, with their `series` rows, chosen through the
/// indexes (docs/store.md 3.2): identities through `dict_rev` and an account prefix, a provider
/// through `series_by_provider`, a window key through the window table and then the keys of
/// `series_by_provider`. Only an `account_ids` filter reads account rows (accounts are few, and
/// `account_id` is not interned). Without filters, every series.
fn select_series(
    read: &redb::ReadTransaction,
    identities: Option<&[String]>,
    account_ids: Option<&[String]>,
    provider: Option<&str>,
    window_key: Option<&str>,
) -> Result<Vec<((u32, u32), Vec<u8>)>> {
    let series_table = read.open_table(db::SERIES)?;
    let windows: Option<Vec<u32>> = window_key.map(|k| windows_keyed(read, k)).transpose()?;
    let window_ok = |w: u32| windows.as_ref().is_none_or(|ids| ids.contains(&w));
    let mut accounts: Option<Vec<u32>> = identities.map(|ids| accounts_named(read, ids)).transpose()?;
    if let Some(wanted) = account_ids {
        let table = read.open_table(db::ACCOUNT)?;
        let mut matched = Vec::new();
        for item in table.iter()? {
            let (k, v) = item?;
            let a = db::be_u32(k.value(), 0);
            if accounts.as_ref().is_some_and(|ids| !ids.contains(&a)) {
                continue;
            }
            let meta: AccountMeta = db::unpack(v.value())?;
            if wanted.contains(&meta.account_id) {
                matched.push(a);
            }
        }
        accounts = Some(matched);
    }
    let mut keys: Vec<(u32, u32)> = Vec::new();
    if let Some(provider) = provider {
        let rev = read.open_table(db::DICT_REV)?;
        if let Some(p) = db::lookup_id(&rev, db::KIND_PROVIDER, provider)? {
            let index = read.open_table(db::SERIES_BY_PROVIDER)?;
            let prefix = Key::new().u32(p);
            let end = db::prefix_end(prefix.as_slice());
            for item in index.range(prefix.as_slice()..end.as_slice())? {
                let (k, _) = item?;
                let (a, w) = (db::be_u32(k.value(), 4), db::be_u32(k.value(), 8));
                if accounts.as_ref().is_none_or(|ids| ids.contains(&a)) && window_ok(w) {
                    keys.push((a, w));
                }
            }
        }
    } else if let Some(ids) = &accounts {
        for &a in ids {
            let prefix = Key::new().u32(a);
            let end = db::prefix_end(prefix.as_slice());
            for item in series_table.range(prefix.as_slice()..end.as_slice())? {
                let (k, _) = item?;
                let w = db::be_u32(k.value(), 4);
                if window_ok(w) {
                    keys.push((a, w));
                }
            }
        }
    } else if windows.is_some() {
        // Every series of these windows, from the provider index's keys alone.
        for item in read.open_table(db::SERIES_BY_PROVIDER)?.iter()? {
            let (k, _) = item?;
            let (a, w) = (db::be_u32(k.value(), 4), db::be_u32(k.value(), 8));
            if window_ok(w) {
                keys.push((a, w));
            }
        }
    } else {
        let mut out = Vec::new();
        for item in series_table.iter()? {
            let (k, v) = item?;
            out.push(((db::be_u32(k.value(), 0), db::be_u32(k.value(), 4)), v.value().to_vec()));
        }
        return Ok(out);
    }
    keys.sort_unstable();
    keys.dedup();
    let mut out = Vec::new();
    for (a, w) in keys {
        if let Some(v) = series_table.get(Key::new().u32(a).u32(w).as_slice())? {
            out.push(((a, w), v.value().to_vec()));
        }
    }
    Ok(out)
}

/// A time's UTC day as a key field; times past the last key day clamp to it.
fn day_key(t: u64) -> u32 {
    (t / DAY_MS).min(u32::MAX as u64) as u32
}

/// Visits a series' spans starting in `[from, to]`, oldest first, until `visit` says stop. Reads
/// one `reading_day` value per day in the range (a seek per day, then the whole day's value).
fn visit_spans<T: ReadableTable<&'static [u8], &'static [u8]>>(
    readings: &T,
    open: &OpenSpans,
    (a, w): (u32, u32),
    (from, to): (u64, u64),
    mut visit: impl FnMut(u64, Row) -> Result<bool>,
) -> Result<()> {
    let base = Key::new().u32(a).u32(w);
    let lo = base.clone().u32(day_key(from));
    let hi = base.clone().u32(day_key(to));
    for item in readings.range(lo.as_slice()..=hi.as_slice())? {
        let (k, v) = item?;
        for (t, row) in pack::decode_spans(db::be_u32(k.value(), 8), v.value())? {
            if t > to {
                return Ok(());
            }
            if t >= from && !visit(t, row)? {
                return Ok(());
            }
        }
    }
    if let Some((t, row)) = open.get(&(a, w))
        && *t >= from
        && *t <= to
    {
        visit(*t, row.clone())?;
    }
    Ok(())
}

/// The series' last span starting at or before `t`: a reverse seek by day.
fn span_at<T: ReadableTable<&'static [u8], &'static [u8]>>(
    readings: &T,
    open: &OpenSpans,
    (a, w): (u32, u32),
    t: u64,
) -> Result<Option<(u64, Row)>> {
    if let Some((first, row)) = open.get(&(a, w))
        && *first <= t
    {
        return Ok(Some((*first, row.clone())));
    }
    let base = Key::new().u32(a).u32(w);
    let hi = base.clone().u32(day_key(t));
    for item in readings.range(base.as_slice()..=hi.as_slice())?.rev() {
        let (k, v) = item?;
        let spans = pack::decode_spans(db::be_u32(k.value(), 8), v.value())?;
        if let Some(span) = spans.into_iter().rev().find(|(first, _)| *first <= t) {
            return Ok(Some(span));
        }
    }
    Ok(None)
}

/// The oldest reading's start time: one seek per series (every series has a `latest` row).
fn oldest_reading<R, L>(readings: &R, latest: &L) -> Result<Option<u64>>
where
    R: ReadableTable<&'static [u8], &'static [u8]>,
    L: ReadableTable<&'static [u8], &'static [u8]>,
{
    let mut oldest: Option<u64> = None;
    for item in latest.iter()? {
        let (k, v) = item?;
        let end = db::prefix_end(k.value());
        let first = match readings.range(k.value()..end.as_slice())?.next() {
            Some(item) => {
                let (key, value) = item?;
                pack::decode_spans(db::be_u32(key.value(), 8), value.value())?
                    .first()
                    .map(|(t, _)| *t)
            }
            None => None,
        };
        let open = (v.value().len() >= 8).then(|| db::be_u64(v.value(), 0));
        if let Some(t) = first.or(open) {
            oldest = Some(oldest.map_or(t, |o| o.min(t)));
        }
    }
    Ok(oldest)
}

/// Visits a series' hourly rollups for hours in `[from, to]` (hour indexes): one value per day.
fn visit_hours<T: ReadableTable<&'static [u8], &'static [u8]>>(
    hours: &T,
    (a, w): (u32, u32),
    (from, to): (u64, u64),
    mut visit: impl FnMut(u64, Rollup) -> Result<bool>,
) -> Result<()> {
    let base = Key::new().u32(a).u32(w);
    let lo = base.clone().u32((from / 24).min(u32::MAX as u64) as u32);
    let hi = base.clone().u32((to / 24).min(u32::MAX as u64) as u32);
    for item in hours.range(lo.as_slice()..=hi.as_slice())? {
        let (k, v) = item?;
        let day = db::be_u32(k.value(), 8) as u64;
        for (hour, rollup) in pack::decode_hours(v.value())? {
            let index = day * 24 + hour as u64;
            if index > to {
                return Ok(());
            }
            if index >= from && !visit(index, rollup)? {
                return Ok(());
            }
        }
    }
    Ok(())
}

/// How `history_records` thins: the last record per account and bucket, or the JSON history's
/// own rule (every record in the last hour, 5-minute buckets to a day, hourly beyond).
#[derive(Deserialize, Clone, Copy)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Thinning {
    Bucket {
        #[serde(rename = "bucketMs")]
        bucket_ms: u64,
    },
    History,
    None,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryQuery {
    pub from_ms: u64,
    pub to_ms: u64,
    pub now_ms: u64,
    pub thinning: Thinning,
    pub identities: Option<Vec<String>>,
}

/// Rebuilds the JSON history's account observations (`AccountAnalyticsObservation`) for a time
/// range from the spans: one full account record at every time any of its spans starts or ends.
pub fn history_records(engine: &Engine, query: &HistoryQuery) -> Result<Json> {
    read_history_records(engine, query, false)
}

/// The native Analytics reader can include the stored provider for each historical identity.
/// The binding's historyRecords keeps its existing response shape.
pub fn history_records_with_provider(engine: &Engine, query: &HistoryQuery) -> Result<Json> {
    read_history_records(engine, query, true)
}

fn read_history_records(engine: &Engine, query: &HistoryQuery, include_provider: bool) -> Result<Json> {
    let mut records: Vec<(i64, Json)> = Vec::new();
    visit_history_records(engine, query, |visit| {
        let wins: Vec<Json> = visit
            .readings
            .iter()
            .map(|(index, row)| {
                let (_, wmeta, smeta, _) = &visit.windows[*index];
                window_json(wmeta, smeta, row)
            })
            .collect();
        let state = visit.state;
        let mut record = json!({
            "identity": visit.account.identity,
            "accountId": visit.account.account_id,
            "sampledAt": iso(visit.at as i64),
            "observedAt": iso(visit.observed),
            "platform": state.platform,
            "source": state.source,
            "status": state.status,
            "isActive": state.is_active,
            "windows": wins,
        });
        if include_provider {
            record["provider"] = json!(visit.account.provider);
        }
        records.push((visit.at as i64, record));
    })?;
    records.sort_by_key(|(t, _)| *t);
    Ok(Json::Array(records.into_iter().map(|(_, r)| r).collect()))
}

/// One series of an account's history: its window id, window and series metadata, and its
/// readings (span start, row) over the queried range.
pub type HistoryWindowRows = (u32, WindowMeta, SeriesMeta, Vec<(u64, Row)>);

/// One rebuilt account record, as `historyRecords` would write it, before any JSON is made.
pub struct HistoryVisit<'a> {
    /// The account's position in the visit order: a new value starts a new account.
    pub account_index: usize,
    /// The account.
    pub account: &'a AccountMeta,
    /// The account's series, in the order a record writes its windows.
    pub windows: &'a [HistoryWindowRows],
    /// The record time (`sampledAt`), epoch milliseconds.
    pub at: u64,
    /// The account state the record falls in.
    pub state: &'a AccountState,
    /// The rebuilt observation time (`observedAt`), epoch milliseconds.
    pub observed: i64,
    /// Each series with a reading at `at`: its index in `windows` and the reading, in order.
    pub readings: &'a [(usize, &'a Row)],
}

/// Rebuilds the account records `history_records` returns and hands each one to `visit`, in
/// each account's bucket order (accounts in table order). `history_records` sorts them by time;
/// a typed reader can do the same without building a JSON tree for the whole range.
pub fn visit_history_records(
    engine: &Engine,
    query: &HistoryQuery,
    mut visit: impl FnMut(HistoryVisit<'_>),
) -> Result<()> {
    engine.with_db(|db| {
        let read = db.begin_read()?;
        let accounts = read.open_table(db::ACCOUNT)?;
        let windows = read.open_table(db::WINDOW)?;
        let series_table = read.open_table(db::SERIES)?;
        let readings = read.open_table(db::READING_DAY)?;
        let states = read.open_table(db::ACCOUNT_STATE)?;
        let dict = read.open_table(db::DICT)?;
        let latest_table = read.open_table(db::ACCOUNT_LATEST)?;
        let latest_rows = read.open_table(db::LATEST)?;
        let (from, to) = (query.from_ms, query.to_ms);
        // Named accounts through `dict_rev`; otherwise every account.
        let selected: Vec<(u32, AccountMeta)> = match &query.identities {
            Some(ids) => {
                let mut out = Vec::new();
                for a in accounts_named(&read, ids)? {
                    if let Some(v) = accounts.get(Key::new().u32(a).as_slice())? {
                        out.push((a, db::unpack(v.value())?));
                    }
                }
                out
            }
            None => {
                let mut out = Vec::new();
                for item in accounts.iter()? {
                    let (k, v) = item?;
                    out.push((db::be_u32(k.value(), 0), db::unpack(v.value())?));
                }
                out
            }
        };
        for (account_index, (a, meta)) in selected.into_iter().enumerate() {
            // Account state spans overlapping the range: the span open at `from` (one reverse
            // seek; spans do not overlap, so no earlier one reaches it), then those starting in it.
            let mut spans: Vec<(u64, AccountState)> = Vec::new();
            let prefix = Key::new().u32(a);
            let at_from = Key::new().u32(a).u64(from);
            if let Some(item) = states.range(prefix.as_slice()..=at_from.as_slice())?.next_back() {
                let (k, v) = item?;
                let state = AccountState::decode(v.value(), &dict)?;
                if state.last_seen as u64 >= from {
                    spans.push((db::be_u64(k.value(), 4), state));
                }
            }
            let after = Key::new().u32(a).u64(from.saturating_add(1));
            let end = Key::new().u32(a).u64(to.saturating_add(1));
            if from < u64::MAX && after.as_slice() < end.as_slice() {
                for item in states.range(after.as_slice()..end.as_slice())? {
                    let (k, v) = item?;
                    spans.push((db::be_u64(k.value(), 4), AccountState::decode(v.value(), &dict)?));
                }
            }
            if spans.is_empty() {
                continue;
            }
            // Window order: the latest observation's order first, then the rest by id.
            let mut order: Vec<u32> = match latest_table.get(Key::new().u32(a).as_slice())? {
                Some(v) => db::unpack::<AccountLatest>(v.value())?.window_ids,
                None => Vec::new(),
            };
            let sprefix = Key::new().u32(a);
            let send = db::prefix_end(sprefix.as_slice());
            let mut series_meta = Vec::new();
            for item in series_table.range(sprefix.as_slice()..send.as_slice())? {
                let (k, v) = item?;
                let w = db::be_u32(k.value(), 4);
                if !order.contains(&w) {
                    order.push(w);
                }
                series_meta.push((w, db::unpack::<SeriesMeta>(v.value())?));
            }
            let open = open_spans_for(&latest_rows, series_meta.iter().map(|(w, _)| (a, *w)))?;
            let mut window_rows: Vec<HistoryWindowRows> = Vec::new();
            for w in order {
                let Some((_, smeta)) = series_meta.iter().find(|(id, _)| *id == w) else {
                    continue;
                };
                let wmeta: WindowMeta = match windows.get(Key::new().u32(w).as_slice())? {
                    Some(v) => db::unpack(v.value())?,
                    None => continue,
                };
                let mut rows = Vec::new();
                if let Some(before) = from.checked_sub(1)
                    && let Some((t, row)) = span_at(&readings, &open, (a, w), before)?
                    && row.last_seen >= from
                {
                    rows.push((t, row));
                }
                visit_spans(&readings, &open, (a, w), (from, to), |t, row| {
                    rows.push((t, row));
                    Ok(true)
                })?;
                if !rows.is_empty() {
                    window_rows.push((w, wmeta, smeta.clone(), rows));
                }
            }
            let mut times: Vec<u64> = Vec::new();
            for (t, s) in &spans {
                times.push(*t);
                times.push(s.last_seen as u64);
            }
            for (_, _, _, rows) in &window_rows {
                for (t, r) in rows {
                    times.push(*t);
                    times.push(r.last_seen);
                }
            }
            // Inside each continuously observed span, readings on the thinning grid: the JSON
            // history kept an unchanged reading every five minutes (hourly beyond a day), and
            // burn rates need a reading near each horizon's start.
            for (t0, s) in &spans {
                let last = s.last_seen as u64;
                let mut tau = *t0;
                loop {
                    let grid = match query.thinning {
                        Thinning::None => break,
                        Thinning::Bucket { bucket_ms } => bucket_ms.max(60_000),
                        Thinning::History => {
                            // An unchanged account was recorded once per five-minute bucket.
                            let age = query.now_ms.saturating_sub(tau);
                            if age <= DAY_MS { BUCKET_MS } else { HOUR_MS }
                        }
                    };
                    tau = (tau / grid + 1) * grid;
                    if tau >= last || tau > to {
                        break;
                    }
                    if tau >= from {
                        times.push(tau);
                    }
                }
            }
            times.retain(|t| *t >= from && *t <= to);
            times.sort_unstable();
            times.dedup();
            // Pick the newest covered timestamp per bucket BEFORE constructing JSON. Span
            // starts are sorted and non-overlapping, so each lookup is a binary search.
            let mut buckets = std::collections::BTreeMap::new();
            let mut i = 0;
            for tau in times {
                let end = spans.partition_point(|(t, _)| *t <= tau);
                let Some(state_index) = end
                    .checked_sub(1)
                    .filter(|index| tau <= spans[*index].1.last_seen as u64)
                else {
                    continue;
                };
                let key = match query.thinning {
                    Thinning::None => (0, i as i64),
                    Thinning::Bucket { bucket_ms } => (bucket_ms, (tau as i64).div_euclid(bucket_ms.max(1) as i64)),
                    Thinning::History => {
                        let age = query.now_ms as i64 - tau as i64;
                        let interval: i64 = if age <= HOUR_MS as i64 {
                            0
                        } else if age <= DAY_MS as i64 {
                            BUCKET_MS as i64
                        } else {
                            HOUR_MS as i64
                        };
                        if interval == 0 {
                            (0, i as i64)
                        } else {
                            (interval as u64, (tau as i64).div_euclid(interval))
                        }
                    }
                };
                buckets.insert(key, (tau, state_index));
                i += 1;
            }
            for (tau, state_index) in buckets.into_values() {
                let (state_t, state) = &spans[state_index];
                // Inside a span only its first and last observation times are kept: a rebuilt
                // reading takes the span's first offset from its sample time, within the two.
                let observed = if *state_t == tau {
                    state.observed_ms
                } else if tau == state.last_seen as u64 {
                    state.last_observed
                } else {
                    let offset = state.observed_ms - *state_t as i64;
                    let (low, high) = (
                        state.observed_ms.min(state.last_observed),
                        state.observed_ms.max(state.last_observed),
                    );
                    (tau as i64 + offset).clamp(low, high)
                };
                let mut wins: Vec<(usize, &Row)> = Vec::new();
                for (index, (_, _, _, rows)) in window_rows.iter().enumerate() {
                    let end = rows.partition_point(|(t, _)| *t <= tau);
                    if let Some((_, row)) = end
                        .checked_sub(1)
                        .and_then(|i| rows.get(i))
                        .filter(|(_, r)| tau <= r.last_seen)
                    {
                        wins.push((index, row));
                    }
                }
                visit(HistoryVisit {
                    account_index,
                    account: &meta,
                    windows: &window_rows,
                    at: tau,
                    state,
                    observed,
                    readings: &wins,
                });
            }
        }
        Ok(())
    })
}

/// The oldest reading time, or null.
pub fn oldest(engine: &Engine) -> Result<Json> {
    engine.with_db(|db| {
        let read = db.begin_read()?;
        let readings = read.open_table(db::READING_DAY)?;
        let latest = read.open_table(db::LATEST)?;
        Ok(match oldest_reading(&readings, &latest)? {
            Some(t) => json!(t),
            None => Json::Null,
        })
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeriesRef {
    pub identity: String,
    pub window: String,
}

/// Consumed points, rate and coverage over each span ending `now`, from hourly rollups.
pub fn burn_long(engine: &Engine, series: &[SeriesRef], spans_ms: &[u64], now: u64) -> Result<Json> {
    engine.with_db(|db| {
        let read = db.begin_read()?;
        let rev = read.open_table(db::DICT_REV)?;
        let hours = read.open_table(db::ROLLUP_HOURS)?;
        let readings = read.open_table(db::READING_DAY)?;
        let latest = read.open_table(db::LATEST)?;
        let series_table = read.open_table(db::SERIES)?;
        let mut out = Vec::new();
        for s in series {
            let ids = (
                db::lookup_id(&rev, db::KIND_ACCOUNT, &s.identity)?,
                db::lookup_id(&rev, db::KIND_WINDOW, &s.window)?,
            );
            let mut spans = Vec::new();
            for &span in spans_ms {
                let (Some(a), Some(w)) = ids else {
                    spans.push(
                        json!({ "spanMs": span, "consumed": null, "rate": null, "coverage": 0.0, "state": "unknown" }),
                    );
                    continue;
                };
                let from = now.saturating_sub(span);
                let (mut consumed, mut covered) = (0.0, 0u64);
                let (mut observed, mut changed) = (false, false);
                let interior_start = from / HOUR_MS + 1;
                let interior_end = now.saturating_sub(1) / HOUR_MS;
                if interior_start < interior_end {
                    visit_hours(&hours, (a, w), (interior_start, interior_end - 1), |_, r| {
                        consumed += r.consumed;
                        covered += r.covered_ms;
                        observed |= r.first_used.is_some() || r.fresh_rows > 0;
                        changed |= r.has_movement();
                        Ok(true)
                    })?;
                }
                let open = open_spans_for(&latest, [(a, w)])?;
                // A delta after a gap can belong partly before the requested start,
                // even when its later reading falls in a complete interior bucket.
                let mut uncertain = match span_at(&readings, &open, (a, w), from)? {
                    Some((_, row)) => row.last_seen < from,
                    // No kept reading at or before `from`. Retention removes only spans that
                    // ended before its cutoff, which is never later than `from` for a span within
                    // retention, so the start fell in a gap: unknown, as it was before pruning,
                    // while the hourly rollups still hold the crossing delta (7.2). A series that
                    // began after `from` has no earlier reading to lose.
                    None => match series_table.get(Key::new().u32(a).u32(w).as_slice())? {
                        Some(v) => (db::unpack::<SeriesMeta>(v.value())?.first_ms.max(0) as u64) < from,
                        None => true,
                    },
                };
                let mut boundaries = vec![(from, now.min(interior_start * HOUR_MS))];
                if interior_start * HOUR_MS < now {
                    boundaries.push((interior_end * HOUR_MS, now));
                }
                // Only partial buckets use raw spans. Never scale a whole bucket's
                // consumption into an interval it did not measure.
                for (lo, hi) in boundaries {
                    if hi <= lo {
                        continue;
                    }
                    let last = if hi == now { hi } else { hi - 1 };
                    let mut rows = Vec::new();
                    if let Some(before) = lo.checked_sub(1)
                        && let Some(row) = span_at(&readings, &open, (a, w), before)?
                    {
                        rows.push(row);
                    }
                    visit_spans(
                        &readings,
                        &open,
                        (a, w),
                        (lo, now.min(hi.saturating_add(COVER_GAP_MS))),
                        |t, row| {
                            rows.push((t, row));
                            Ok(true)
                        },
                    )?;
                    let mut previous: Option<(u64, Row)> = None;
                    for (t, row) in rows {
                        let end = row.last_seen.min(hi);
                        if t <= last && !row.vals.cached && row.vals.used_pct.is_some() && end >= lo {
                            observed = true;
                            covered += end.saturating_sub(t.max(lo));
                        }
                        if let Some((_, prev)) = &previous {
                            let pt = prev.last_seen;
                            if t >= lo && t.saturating_sub(pt) <= COVER_GAP_MS {
                                covered += t.min(hi).saturating_sub(pt.max(lo));
                            }
                            if t > from
                                && t >= lo
                                && t <= now
                                && !prev.vals.cached
                                && !row.vals.cached
                                && let (Some(up), Some(u)) = (prev.vals.used_pct, row.vals.used_pct)
                            {
                                let reset = is_reset(pt as i64, &prev.vals, t as i64, &row.vals);
                                let added = if reset { u.max(0.0) } else { (u - up).max(0.0) };
                                let moved = reset || u != up;
                                if pt < from && moved {
                                    uncertain = true;
                                } else if t <= last {
                                    consumed += added;
                                    changed |= moved;
                                }
                            }
                        }
                        previous = Some((t, row));
                    }
                }
                let coverage = (covered as f64 / span.max(1) as f64).min(1.0);
                // A correction or reset can move the quota without adding any consumed points.
                // Classify the exact change before formatting the consumption and rate.
                let (consumed, rate, state) = if !uncertain && changed {
                    (
                        Some(measured_number(consumed)),
                        Some(measured_number(consumed / (span as f64 / HOUR_MS as f64))),
                        "measured",
                    )
                } else if !uncertain && observed {
                    (None, None, "watched")
                } else {
                    (None, None, "unknown")
                };
                spans.push(json!({
                    "spanMs": span,
                    "consumed": consumed,
                    "rate": rate,
                    "coverage": round2(coverage),
                    "state": state
                }));
            }
            out.push(json!({ "identity": s.identity, "window": s.window, "spans": spans }));
        }
        Ok(Json::Array(out))
    })
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// A measured number at display precision, except that a positive value too small for two
/// decimals keeps its own digits: a measured move is never reported as a zero (REVIEW-r15b M4).
fn measured_number(v: f64) -> f64 {
    let rounded = round2(v);
    if rounded == 0.0 && v > 0.0 { v } else { rounded }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeriesQuery {
    pub identities: Option<Vec<String>>,
    pub account_ids: Option<Vec<String>>,
    pub provider: Option<String>,
    pub window_key: Option<String>,
    pub from_ms: u64,
    pub to_ms: u64,
    /// `raw`, `hour` or `day`.
    pub resolution: String,
    pub limit: Option<usize>,
}

/// Points or rollups per series (the `/api/usage/history` route).
pub fn series_points(engine: &Engine, query: &SeriesQuery) -> Result<Json> {
    let limit = query.limit.unwrap_or(20_000).min(20_000);
    engine.with_db(|db| {
        let read = db.begin_read()?;
        let accounts = read.open_table(db::ACCOUNT)?;
        let windows = read.open_table(db::WINDOW)?;
        let readings = read.open_table(db::READING_DAY)?;
        let hours = read.open_table(db::ROLLUP_HOURS)?;
        let days = read.open_table(db::ROLLUP_DAY)?;
        let selected = select_series(
            &read,
            query.identities.as_deref(),
            query.account_ids.as_deref(),
            query.provider.as_deref(),
            query.window_key.as_deref(),
        )?;
        let open = open_spans_for(&read.open_table(db::LATEST)?, selected.iter().map(|(key, _)| *key))?;
        let mut out = Vec::new();
        let mut total = 0usize;
        let mut truncated = false;
        for ((a, w), value) in selected {
            let smeta: SeriesMeta = db::unpack(&value)?;
            let Some(av) = accounts.get(Key::new().u32(a).as_slice())? else { continue };
            let ameta: AccountMeta = db::unpack(av.value())?;
            let Some(wv) = windows.get(Key::new().u32(w).as_slice())? else { continue };
            let wmeta: WindowMeta = db::unpack(wv.value())?;
            if query.identities.as_ref().map(|ids| !ids.contains(&ameta.identity)).unwrap_or(false)
                || query.account_ids.as_ref().map(|ids| !ids.contains(&ameta.account_id)).unwrap_or(false)
                || query.provider.as_ref().map(|p| *p != ameta.provider).unwrap_or(false)
                || query.window_key.as_ref().map(|k| *k != wmeta.key).unwrap_or(false)
            {
                continue;
            }
            let mut points = Vec::new();
            let rollup_point = |start: u64, r: &Rollup| {
                let state = rollup_state(r);
                let consumed = if state == "measured" {
                    json!(measured_number(r.consumed))
                } else {
                    Json::Null
                };
                json!([start, consumed, r.last_used, r.max_used, r.covered_ms / 60_000, r.rows, r.resets, measured_number(r.credits_spent), measured_number(r.credits_added), state])
            };
            match query.resolution.as_str() {
                "raw" => {
                    visit_spans(&readings, &open, (a, w), (query.from_ms, query.to_ms), |t, r| {
                        if total >= limit {
                            truncated = true;
                            return Ok(false);
                        }
                        points.push(json!([t, r.last_seen, r.vals.used_pct, r.vals.remaining_pct, r.vals.used, r.vals.limit, r.vals.remaining, r.vals.reset_at, r.vals.cached]));
                        total += 1;
                        Ok(true)
                    })?;
                }
                "day" => {
                    let base = Key::new().u32(a).u32(w);
                    let lo = base.clone().u32((query.from_ms / DAY_MS) as u32);
                    let hi = base.clone().u32((query.to_ms / DAY_MS) as u32 + 1);
                    for item in days.range(lo.as_slice()..hi.as_slice())? {
                        if total >= limit {
                            truncated = true;
                            break;
                        }
                        let (k, v) = item?;
                        points.push(rollup_point(db::be_u32(k.value(), 8) as u64 * DAY_MS, &Rollup::decode(v.value())?));
                        total += 1;
                    }
                }
                _ => {
                    visit_hours(&hours, (a, w), (query.from_ms / HOUR_MS, query.to_ms / HOUR_MS), |h, r| {
                        if total >= limit {
                            truncated = true;
                            return Ok(false);
                        }
                        points.push(rollup_point(h * HOUR_MS, &r));
                        total += 1;
                        Ok(true)
                    })?;
                }
            }
            if points.is_empty() {
                continue;
            }
            out.push(json!({
                "identity": ameta.identity, "accountId": ameta.account_id, "provider": ameta.provider, "plan": ameta.plan,
                "window": { "identity": wmeta.identity, "key": wmeta.key, "label": smeta.label, "kind": wmeta.kind, "unit": wmeta.unit, "poolId": wmeta.pool_id, "poolLabel": smeta.pool_label },
                "points": points,
            }));
        }
        let columns = if query.resolution == "raw" {
            json!(["from", "lastSeen", "usedPercent", "remainingPercent", "used", "limit", "remaining", "resetAt", "cached"])
        } else {
            json!(["start", "consumed", "lastUsed", "maxUsed", "coveredMinutes", "readings", "resets", "creditsSpent", "creditsAdded", "state"])
        };
        Ok(json!({ "resolution": query.resolution, "columns": columns, "series": out, "truncated": truncated }))
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeriesListQuery {
    pub identities: Option<Vec<String>>,
    pub account_ids: Option<Vec<String>>,
    pub provider: Option<String>,
    pub window_key: Option<String>,
    pub from_ms: u64,
    pub to_ms: u64,
}

/// The series seen between two times, from series metadata alone: no point limit applies.
pub fn series_list(engine: &Engine, query: &SeriesListQuery) -> Result<Json> {
    engine.with_db(|db| {
        let read = db.begin_read()?;
        let accounts = read.open_table(db::ACCOUNT)?;
        let windows = read.open_table(db::WINDOW)?;
        let mut out = Vec::new();
        let selected = select_series(
            &read,
            query.identities.as_deref(),
            query.account_ids.as_deref(),
            query.provider.as_deref(),
            query.window_key.as_deref(),
        )?;
        for ((a, w), value) in selected {
            let smeta: SeriesMeta = db::unpack(&value)?;
            if (smeta.last_ms as u64) < query.from_ms || (smeta.first_ms.max(0) as u64) > query.to_ms {
                continue;
            }
            let Some(av) = accounts.get(Key::new().u32(a).as_slice())? else { continue };
            let ameta: AccountMeta = db::unpack(av.value())?;
            let Some(wv) = windows.get(Key::new().u32(w).as_slice())? else { continue };
            let wmeta: WindowMeta = db::unpack(wv.value())?;
            if query.identities.as_ref().map(|ids| !ids.contains(&ameta.identity)).unwrap_or(false)
                || query.account_ids.as_ref().map(|ids| !ids.contains(&ameta.account_id)).unwrap_or(false)
                || query.provider.as_ref().map(|p| *p != ameta.provider).unwrap_or(false)
                || query.window_key.as_ref().map(|k| *k != wmeta.key).unwrap_or(false)
            {
                continue;
            }
            out.push(json!({
                "identity": ameta.identity, "accountId": ameta.account_id, "provider": ameta.provider, "plan": ameta.plan,
                "window": { "identity": wmeta.identity, "key": wmeta.key, "label": smeta.label, "kind": wmeta.kind, "unit": wmeta.unit, "poolId": wmeta.pool_id, "poolLabel": smeta.pool_label },
            }));
        }
        Ok(Json::Array(out))
    })
}

/// Every series' reading at time `t` (a reading stays valid 10 minutes past its last sighting).
pub fn usage_at(engine: &Engine, t: u64) -> Result<Json> {
    engine.with_db(|db| {
        let read = db.begin_read()?;
        let accounts = read.open_table(db::ACCOUNT)?;
        let windows = read.open_table(db::WINDOW)?;
        let series_table = read.open_table(db::SERIES)?;
        let readings = read.open_table(db::READING_DAY)?;
        let open = open_spans(&read)?;
        let mut out = Vec::new();
        for item in series_table.iter()? {
            let (k, v) = item?;
            let (a, w) = (db::be_u32(k.value(), 0), db::be_u32(k.value(), 4));
            let smeta: SeriesMeta = db::unpack(v.value())?;
            let Some(av) = accounts.get(Key::new().u32(a).as_slice())? else { continue };
            let ameta: AccountMeta = db::unpack(av.value())?;
            let Some(wv) = windows.get(Key::new().u32(w).as_slice())? else { continue };
            let wmeta: WindowMeta = db::unpack(wv.value())?;
            let reading = span_at(&readings, &open, (a, w), t)?.filter(|(_, r)| t <= r.last_seen + COVER_GAP_MS);
            out.push(json!({
                "identity": ameta.identity, "accountId": ameta.account_id, "provider": ameta.provider,
                "window": { "key": wmeta.key, "label": smeta.label, "kind": wmeta.kind, "unit": wmeta.unit, "poolId": wmeta.pool_id },
                "reading": reading.map(|(from, r)| json!({
                    "from": from, "lastSeen": r.last_seen, "usedPercent": r.vals.used_pct, "remainingPercent": r.vals.remaining_pct,
                    "used": r.vals.used, "limit": r.vals.limit, "remaining": r.vals.remaining, "resetAt": r.vals.reset_at, "cached": r.vals.cached,
                })),
            }));
        }
        Ok(json!({ "at": t, "series": out }))
    })
}

/// Reset periods of the series in a time range (newest last).
pub fn periods(engine: &Engine, series: &[SeriesRef], from: u64, to: u64) -> Result<Json> {
    engine.with_db(|db| {
        let read = db.begin_read()?;
        let rev = read.open_table(db::DICT_REV)?;
        let table = read.open_table(db::PERIOD)?;
        let mut out = Vec::new();
        for s in series {
            let (Some(a), Some(w)) = (db::lookup_id(&rev, db::KIND_ACCOUNT, &s.identity)?, db::lookup_id(&rev, db::KIND_WINDOW, &s.window)?) else {
                out.push(json!({ "identity": s.identity, "window": s.window, "periods": [] }));
                continue;
            };
            let base = Key::new().u32(a).u32(w);
            let hi = base.clone().u64(to.saturating_add(1));
            let mut list = Vec::new();
            for item in table.range(base.as_slice()..hi.as_slice())? {
                let (k, v) = item?;
                let p: Period = db::unpack(v.value())?;
                if (p.end_ms as u64) >= from {
                    list.push(json!({ "start": db::be_u64(k.value(), 8), "end": p.end_ms, "resetAt": p.reset_at_ms, "startUsed": p.start_used, "endUsed": p.end_used, "maxUsed": p.max_used, "consumed": measured_number(p.consumed), "hitLimitAt": p.hit_limit_ms, "final": p.is_final }));
                }
            }
            out.push(json!({ "identity": s.identity, "window": s.window, "periods": list }));
        }
        Ok(Json::Array(out))
    })
}

/// Size figures for budgets: rows per table.
pub fn counts(engine: &Engine) -> Result<Json> {
    engine.with_db(|db| {
        let read = db.begin_read()?;
        let mut out = serde_json::Map::new();
        for (name, def) in [
            ("account_state", db::ACCOUNT_STATE),
            ("period", db::PERIOD),
            ("rollup_day", db::ROLLUP_DAY),
            ("series", db::SERIES),
        ] {
            out.insert(name.into(), json!(read.open_table(def)?.len()?));
        }
        // Spans and hourly rollups are counted inside their day values; every open span is one
        // reading too.
        let days = read.open_table(db::READING_DAY)?;
        let mut spans = read.open_table(db::LATEST)?.len()?;
        for item in days.iter()? {
            spans += pack::span_count(item?.1.value())?;
        }
        out.insert("reading".into(), json!(spans));
        out.insert("reading_days".into(), json!(days.len()?));
        let hours = read.open_table(db::ROLLUP_HOURS)?;
        let mut hour_rows = 0u64;
        for item in hours.iter()? {
            hour_rows += pack::hour_count(item?.1.value())? as u64;
        }
        out.insert("rollup_hour".into(), json!(hour_rows));
        out.insert("rollup_hour_days".into(), json!(hours.len()?));
        // Where the file's bytes go: stored row bytes, B-tree metadata, unused space in pages.
        let mut tables = serde_json::Map::new();
        for (name, def) in [
            ("reading_day", db::READING_DAY),
            ("latest", db::LATEST),
            ("account_state", db::ACCOUNT_STATE),
            ("period", db::PERIOD),
            ("rollup_hours", db::ROLLUP_HOURS),
            ("rollup_day", db::ROLLUP_DAY),
        ] {
            let stats = read.open_table(def)?.stats()?;
            tables.insert(
                name.into(),
                json!([
                    stats.stored_bytes(),
                    stats.metadata_bytes(),
                    stats.fragmented_bytes(),
                    stats.leaf_pages()
                ]),
            );
        }
        out.insert("tableBytes".into(), Json::Object(tables));
        Ok(Json::Object(out))
    })
}

#[cfg(test)]
mod rollup_compat_tests {
    use super::*;

    /// A day closed before `fresh_rows` wrote 12 elements. It must still read (fresh_rows 0, so the hour says
    /// unknown rather than claiming a watch), and the new 13-element form must round-trip.
    #[test]
    fn an_old_twelve_element_rollup_reads_fresh_rows_as_zero() {
        let old = json!([0.0, 0.0, 0.0, null, null, null, null, 3_600_000u64, 2, 0, 0, null]);
        let r = rollup_from_json(&old).expect("old rollup decodes");
        assert_eq!(r.fresh_rows, 0);
        assert_eq!(rollup_state(&r), "unknown");
        let new = rollup_to_json(&r);
        assert_eq!(new.as_array().map(Vec::len), Some(13));
        assert_eq!(rollup_from_json(&new).expect("new rollup decodes"), r);
    }

    #[test]
    fn movement_round_trips_in_the_existing_rollup_shape() {
        let rollup = Rollup {
            changed: true,
            fresh_rows: 2,
            ..Rollup::default()
        };
        assert_eq!(Rollup::decode(&rollup.encode()).expect("packed rollup"), rollup);
        let json = rollup_to_json(&rollup);
        assert_eq!(json.as_array().map(Vec::len), Some(13));
        assert!(json[12].as_u64().is_some_and(|n| u32::try_from(n).is_ok()));
        assert_eq!(rollup_from_json(&json).expect("archived rollup"), rollup);
    }
}
