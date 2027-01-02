use super::scan_answer::Answer;
use super::scan_ledger::{self, Ledger};
use super::scan_print::{self, Fingerprints, Identities, Print, Prints};
use crate::agent_transport::ArgsText;
use aac_store::scan_row::{Interner, ScanRow, with_interner};
use aac_store::{
    analytics_cache,
    contract::{MAX_MESSAGES, Message},
    engine::Engine,
    error::Result,
};
use serde::{Deserialize, Serialize, Serializer, ser::SerializeMap};
use serde_json::value::RawValue;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};

pub(super) const REQUEST_BYTES: usize = 8 * 1024 * 1024;
const CACHE_BYTES: usize = 64 * 1024 * 1024;
const CACHE_ROWS: usize = 100_000;
const SETTLED_BYTES: usize = 64 * 1024 * 1024;
const CACHE_PRINTS: usize = 120_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Limits {
    rows: usize,
    bytes: usize,
    prints: usize,
    settled_bytes: usize,
}

const LIMITS: Limits = Limits {
    rows: CACHE_ROWS,
    bytes: CACHE_BYTES,
    prints: CACHE_PRINTS,
    settled_bytes: SETTLED_BYTES,
};

impl Limits {
    fn check(&self, rows: usize, srows: usize, prints: usize) -> Result<()> {
        if rows > self.rows || srows > self.rows || prints > self.prints {
            return Err(limit("Analytics scanner row limit"));
        }
        Ok(())
    }

    fn check_bytes(&self, bytes: usize, settled_bytes: usize) -> Result<()> {
        if bytes > self.bytes || settled_bytes > self.settled_bytes {
            return Err(limit("Analytics scanner state size limit"));
        }
        Ok(())
    }
}
const BUCKETS: u32 = 64;
const GROK_DIRECT_JSON_ROWS: usize = 4_096;
pub(super) const REMOTE_ARCHIVE: &str = "legacy/cache/analytics-remote-v1/";

pub(super) struct LegacyCache {
    version: Option<u64>,
    pub scan: Cache,
    pub last_scan_at: Option<String>,
}

impl LegacyCache {
    /// A legacy cache version rebuilds a tool's rows up to the version the tool table names
    /// (`legacyRebuildThrough`); v7 and v8 wrote the current per-file cells.
    pub fn rebuilds(&self, tool: &str) -> bool {
        match self.version {
            Some(version @ 3..=6) => aac_providers::legacy_rebuild_through(tool)
                .is_some_and(|through| version <= u64::from(through)),
            Some(7..=8) => false,
            _ => true,
        }
    }

    pub fn read(bytes: &[u8]) -> Result<Self> {
        let stored = Stored::read(bytes, Interner::default())?;
        Ok(LegacyCache {
            version: stored.version,
            last_scan_at: stored.last_scan_at.clone(),
            scan: stored.into_cache(),
        })
    }
}

#[derive(Deserialize)]
struct Stored {
    #[serde(rename = "_nativeRevision")]
    revision: Option<u8>,
    version: Option<u64>,
    #[serde(rename = "lastScanAt")]
    last_scan_at: Option<String>,
    fingerprints: Fingerprints,
    rows: Vec<ScanRow>,
    #[serde(default)]
    srows: Vec<ScanRow>,
    #[serde(default)]
    states: Map<String, Value>,
    #[serde(skip)]
    strings: Interner,
}

impl Stored {
    fn read(bytes: &[u8], strings: Interner) -> Result<Self> {
        let (stored, strings) = with_interner(strings, || serde_json::from_slice::<Stored>(bytes));
        let mut stored = stored?;
        stored.strings = strings;
        Ok(stored)
    }

    fn into_cache(self) -> Cache {
        let mut cache = Cache {
            fingerprints: self.fingerprints,
            rows: self.rows,
            srows: self.srows,
            states: self.states,
            strings: self.strings,
            ..Cache::default()
        };
        cache.order_rows();
        cache
    }
}

#[derive(Serialize, Deserialize)]
struct Header {
    #[serde(rename = "_nativeRevision")]
    revision: u8,
    #[serde(default)]
    kinds: Vec<String>,
    parts: Vec<(String, u32)>,
    states: Map<String, Value>,
    #[serde(rename = "migratedFrom")]
    migrated_from: Option<String>,
    #[serde(
        default,
        rename = "settledBefore",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    settled_before: BTreeMap<String, u64>,
}

#[derive(Deserialize)]
struct Part {
    #[serde(default)]
    fingerprints: Prints,
    #[serde(default, rename = "settledPacked")]
    settled_packed: Option<String>,
    #[serde(default)]
    rows: Vec<ScanRow>,
    #[serde(default)]
    srows: Vec<ScanRow>,
    #[serde(default, rename = "costBasisKept")]
    cost_basis_kept: bool,
}

const CHECKPOINT_REVISION: u8 = 2;

#[derive(Deserialize)]
struct PackedCheckpoint {
    #[serde(default)]
    parts: BTreeMap<String, Part>,
    #[serde(default, rename = "settledBefore")]
    settled_before: BTreeMap<String, u64>,
    #[serde(default)]
    states: Map<String, Value>,
}

#[derive(Serialize)]
struct PackedBody<'a> {
    #[serde(rename = "_nativeRevision")]
    revision: u8,
    parts: PartsOut,
    #[serde(rename = "settledBefore", skip_serializing_if = "BTreeMap::is_empty")]
    settled_before: &'a BTreeMap<String, u64>,
    states: &'a Map<String, Value>,
}

struct PartsOut(Vec<(String, Box<RawValue>)>);

impl Serialize for PartsOut {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (key, part) in &self.0 {
            map.serialize_entry(key, part)?;
        }
        map.end()
    }
}

fn checkpoint_revision(bytes: &[u8]) -> Result<u8> {
    #[derive(Deserialize)]
    struct Marker {
        #[serde(rename = "_nativeRevision")]
        revision: Option<u8>,
    }
    Ok(serde_json::from_slice::<Marker>(bytes)?
        .revision
        .unwrap_or(1))
}

#[derive(Serialize)]
struct PartRef<'a> {
    fingerprints: PrintRefs<'a>,
    #[serde(rename = "settledPacked", skip_serializing_if = "Option::is_none")]
    settled_packed: Option<&'a str>,
    rows: &'a [&'a ScanRow],
    srows: &'a [&'a ScanRow],
    #[serde(rename = "costBasisKept", skip_serializing_if = "std::ops::Not::not")]
    cost_basis_kept: bool,
}

const COST_BASIS_KIND: &str = "grok";

struct PrintRefs<'a>(Vec<(&'a Arc<str>, &'a Print)>);

impl Serialize for PrintRefs<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (key, print) in &self.0 {
            map.serialize_entry(&***key, print)?;
        }
        map.end()
    }
}

#[derive(Debug, Default, PartialEq)]
pub(super) struct Written {
    pub keys: usize,
    pub bytes: usize,
}

#[derive(Default)]
struct Saved {
    header: Option<[u8; 32]>,
    parts: HashMap<String, [u8; 32]>,
    listed: Vec<(String, u32)>,
    migrated_from: Option<String>,
}

fn legacy_key(host: &str) -> String {
    format!("live/scanner/{host}")
}

fn header_key(host: &str) -> String {
    format!("live/scanner2/{host}")
}

fn part_key(host: &str, kind: &str, bucket: u32) -> String {
    format!("live/scanner2/{host}/{kind}/{bucket:02x}")
}

const MESSAGES_LOW_WATER: usize = MAX_MESSAGES / 2;

pub(super) fn messages_key(host: &str, tool: &str) -> String {
    format!("live/scanner-messages/{host}/{tool}")
}

fn messages_paused_key(host: &str, tool: &str) -> String {
    format!("live/scanner-messages-paused/{host}/{tool}")
}

fn json_array_len(bytes: &[u8]) -> serde_json::Result<usize> {
    struct SeqLen;
    impl<'de> serde::de::Visitor<'de> for SeqLen {
        type Value = usize;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a JSON array")
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(
            self,
            mut seq: A,
        ) -> std::result::Result<usize, A::Error> {
            let mut count = 0usize;
            while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {
                count += 1;
            }
            Ok(count)
        }
    }
    let mut de = serde_json::Deserializer::from_slice(bytes);
    let len = serde::Deserializer::deserialize_seq(&mut de, SeqLen)?;
    de.end()?;
    Ok(len)
}

pub(super) fn messages_backpressured(store: &Engine, host: &str, tool: &str) -> Result<bool> {
    let paused_key = messages_paused_key(host, tool);
    let outbox_key = messages_key(host, tool);
    let keys = [paused_key.clone(), outbox_key.clone()];
    let mut paused = false;
    let mut count = 0usize;
    analytics_cache::read_each(store, &keys, |key, bytes| {
        if key == paused_key {
            paused = true;
        } else if key == outbox_key {
            count = json_array_len(bytes)?;
        }
        Ok(())
    })?;
    Ok(count >= MAX_MESSAGES || (paused && count >= MESSAGES_LOW_WATER))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct StagedMessage {
    #[serde(flatten)]
    pub message: Message,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "_claudeMirror"
    )]
    pub claude_mirror: Option<String>,
}

#[derive(Serialize)]
struct StagedMessageRef<'m> {
    #[serde(flatten)]
    message: &'m Message,
    #[serde(skip_serializing_if = "Option::is_none", rename = "_claudeMirror")]
    claude_mirror: Option<&'m str>,
}

struct OrderedMessages<'m>(Vec<(Option<u64>, usize, StagedMessageRef<'m>)>);

impl<'m> OrderedMessages<'m> {
    fn merge(pending: &'m [StagedMessage], incoming: &'m [StagedMessage]) -> Self {
        let mut order: Vec<_> = pending
            .iter()
            .chain(incoming)
            .enumerate()
            .map(|(index, entry)| {
                let hour = aac_store::contract::parse_iso(&entry.message.at)
                    .map(|at| at / aac_store::contract::HOUR_MS);
                (
                    hour,
                    index,
                    StagedMessageRef {
                        message: &entry.message,
                        claude_mirror: entry.claude_mirror.as_deref(),
                    },
                )
            })
            .collect();
        order.sort_unstable_by(|a, b| (&a.2.message.key, a.1).cmp(&(&b.2.message.key, b.1)));
        order.dedup_by(|new, old| {
            if new.2.message.key != old.2.message.key {
                return false;
            }
            let keep_primary = old.2.claude_mirror.is_none();
            std::mem::swap(new, old);
            if keep_primary {
                old.2.claude_mirror = None;
            }
            true
        });
        order.sort_unstable_by(|a, b| (a.0, &a.2.message.key).cmp(&(b.0, &b.2.message.key)));
        Self(order)
    }

    fn len(&self) -> usize {
        self.0.len()
    }
}

impl Serialize for OrderedMessages<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().map(|(_, _, entry)| entry))
    }
}

struct CompactMessages<'a, 'm> {
    ordered: &'a OrderedMessages<'m>,
}

impl Serialize for CompactMessages<'_, '_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.collect_seq(
            self.ordered
                .0
                .iter()
                .map(|(_, _, entry)| CompactMessage(entry)),
        )
    }
}

struct CompactMessage<'a, 'm>(&'a StagedMessageRef<'m>);

impl Serialize for CompactMessage<'_, '_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let Message {
            at,
            key,
            session_key,
            thread,
            route,
            model_raw,
            effort,
            effort_source,
            account_key,
            account_source,
            input_tokens,
            output_tokens,
            cache_creation_tokens,
            cache_read_tokens,
            reasoning_output_tokens,
            logged_cost_usd,
            cost_usd,
            fallback_cost_usd,
        } = self.0.message;
        let mut out = serializer.serialize_map(None)?;
        for (name, value) in [
            ("at", Some(at.as_str())),
            ("key", Some(key.as_str())),
            ("sessionKey", session_key.as_deref()),
            ("thread", thread.as_deref()),
            ("route", Some(route.as_str())),
            ("modelRaw", Some(model_raw.as_str())),
            ("effort", effort.as_deref()),
            ("effortSource", effort_source.as_deref()),
            ("accountKey", account_key.as_deref()),
            ("accountSource", account_source.as_deref()),
            ("_claudeMirror", self.0.claude_mirror),
        ] {
            if let Some(value) = value {
                out.serialize_entry(name, value)?;
            }
        }
        for (name, value) in [
            ("inputTokens", Some(*input_tokens)),
            ("outputTokens", Some(*output_tokens)),
            ("cacheCreationTokens", Some(*cache_creation_tokens)),
            ("cacheReadTokens", Some(*cache_read_tokens)),
            ("reasoningOutputTokens", *reasoning_output_tokens),
        ] {
            if let Some(value) = value {
                out.serialize_entry(name, &value)?;
            }
        }
        for (name, value) in [
            ("loggedCostUsd", *logged_cost_usd),
            ("costUsd", *cost_usd),
            ("fallbackCostUsd", *fallback_cost_usd),
        ] {
            if let Some(value) = value {
                out.serialize_entry(name, &value)?;
            }
        }
        out.end()
    }
}

#[derive(Clone, Copy)]
pub(super) struct MessageReceipt {
    len: usize,
    digest: [u8; 32],
}

pub(super) struct Outbox {
    key: String,
    entries: Vec<std::ops::Range<usize>>,
    pub receipt: MessageReceipt,
}

#[derive(Deserialize)]
struct MessagePlace<'b> {
    #[serde(borrow)]
    key: Cow<'b, str>,
    #[serde(borrow)]
    at: Cow<'b, str>,
}

pub(super) fn read_outbox(
    store: &Engine,
    host: &str,
    tool: &str,
    mut place: impl FnMut(&str, &str) -> Result<()>,
) -> Result<Option<Outbox>> {
    let key = messages_key(host, tool);
    let mut found = None;
    analytics_cache::read_each(store, std::slice::from_ref(&key), |_, bytes| {
        let mut entries = Vec::new();
        for entry in serde_json::from_slice::<Vec<&RawValue>>(bytes)? {
            let entry = entry.get();
            let message: MessagePlace<'_> = serde_json::from_str(entry)?;
            place(&message.key, &message.at)?;
            let start = entry.as_ptr().addr() - bytes.as_ptr().addr();
            entries.push(start..start + entry.len());
        }
        let receipt = MessageReceipt {
            len: entries.len(),
            digest: digest(bytes),
        };
        found = Some((entries, receipt));
        Ok(())
    })?;
    Ok(found.map(|(entries, receipt)| Outbox {
        key,
        entries,
        receipt,
    }))
}

impl Outbox {
    pub(super) fn messages(
        &self,
        store: &Engine,
        window: std::ops::Range<usize>,
    ) -> Result<Vec<Message>> {
        let mut messages = None;
        analytics_cache::read_each(store, std::slice::from_ref(&self.key), |_, bytes| {
            if digest(bytes) == self.receipt.digest {
                messages = Some(
                    self.entries[window.clone()]
                        .iter()
                        .map(|entry| serde_json::from_slice(&bytes[entry.clone()]))
                        .collect::<std::result::Result<_, _>>()?,
                );
            }
            Ok(())
        })?;
        messages.ok_or_else(|| {
            aac_store::error::Error::new(
                "outbox_changed",
                "the pending messages changed while they were being saved",
            )
        })
    }
}

#[cfg(test)]
pub(super) fn pending_messages(store: &Engine, host: &str, tool: &str) -> Result<Vec<Message>> {
    analytics_cache::get(store, &messages_key(host, tool))?.map_or_else(
        || Ok(Vec::new()),
        |bytes| serde_json::from_slice(&bytes).map_err(Into::into),
    )
}

pub(super) fn prune_claude_mirror_messages(
    store: &Engine,
    host: &str,
    keeps: impl Fn(&str) -> bool,
) -> Result<()> {
    let key = messages_key(host, "claude");
    let Some(bytes) = analytics_cache::get(store, &key)? else {
        return Ok(());
    };
    let pending: Vec<StagedMessage> = serde_json::from_slice(&bytes)?;
    if !pending.iter().any(|entry| {
        entry
            .claude_mirror
            .as_deref()
            .is_some_and(|name| !keeps(name))
    }) {
        return Ok(());
    }
    let (_, saved) = analytics_cache::rewrite(store, |txn| {
        let Some(messages) = txn.read(&key, |bytes| {
            serde_json::from_slice::<Vec<StagedMessage>>(bytes)
        })?
        else {
            return Ok(());
        };
        let remaining: Vec<StagedMessage> = messages?
            .into_iter()
            .filter(|entry| entry.claude_mirror.as_deref().is_none_or(&keeps))
            .collect();
        if remaining.is_empty() {
            txn.remove(&key)?;
        } else {
            txn.insert(&key, &serde_json::to_vec(&remaining)?)?;
        }
        if remaining.len() < MESSAGES_LOW_WATER {
            txn.remove(&messages_paused_key(host, "claude"))?;
        }
        txn.commit();
        Ok(())
    })?;
    saved
}

pub(super) fn acknowledge_messages(
    store: &Engine,
    host: &str,
    tool: &str,
    published: &[usize],
    receipt: MessageReceipt,
) -> Result<()> {
    if published.is_empty() {
        return Ok(());
    }
    let key = messages_key(host, tool);
    let (_, saved) = analytics_cache::rewrite(store, |txn| {
        if txn.read(&key, |bytes| digest(bytes) == receipt.digest)? != Some(true) {
            return Ok(());
        }
        if published.iter().copied().eq(0..receipt.len) {
            txn.remove(&key)?;
            txn.remove(&messages_paused_key(host, tool))?;
            txn.commit();
            return Ok(());
        }
        let Some(messages) = txn.read(&key, |bytes| {
            serde_json::from_slice::<Vec<StagedMessage>>(bytes)
        })?
        else {
            return Ok(());
        };
        let remaining: Vec<_> = messages?
            .into_iter()
            .enumerate()
            .filter_map(|(index, message)| {
                published.binary_search(&index).is_err().then_some(message)
            })
            .collect();
        if remaining.is_empty() {
            txn.remove(&key)?;
        } else {
            txn.insert(&key, &serde_json::to_vec(&remaining)?)?;
        }
        if remaining.len() < MESSAGES_LOW_WATER {
            txn.remove(&messages_paused_key(host, tool))?;
        }
        txn.commit();
        Ok(())
    })?;
    saved
}

fn is_tombstone(print: &Print) -> bool {
    print
        .fields()
        .head
        .and_then(|head| serde_json::from_str::<&str>(head.get()).ok())
        .is_some_and(|head| head.starts_with(aac_usage::TOMBSTONE_HEAD))
}

fn carries_tombstone(sends_tombstones: bool, presented: bool, print: &Print) -> bool {
    !sends_tombstones && !presented && is_tombstone(print)
}

fn has_live_unpresented<'a>(
    prints: impl IntoIterator<Item = (&'a Arc<str>, &'a Print)>,
    kept: impl Fn(&Arc<str>) -> bool,
) -> bool {
    prints
        .into_iter()
        .any(|(key, print)| !kept(key) && !is_tombstone(print))
}

fn is_unusable_read(kind: &str, state: &Value, truncated: &Value) -> bool {
    CursorSnapshot::of(kind, state, truncated) != CursorSnapshot::Whole
        && (matches!(
            state["state"].as_str(),
            Some("pending" | "error" | "unreadable")
        ) || kind == "antigravity" && state["unreadable"] == true)
}

fn with_settled_slot(saved: Print, print: &Print, edit: bool) -> Print {
    if edit {
        let slot = print
            .fields()
            .settled_checked_slot
            .unwrap_or(RawValue::NULL);
        saved.with("settledCheckedSlot", slot)
    } else {
        saved
    }
}

fn bucket(file: &str) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in file.bytes() {
        hash = (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193);
    }
    hash % BUCKETS
}

type Checked = HashMap<(String, String), [u8; 32]>;
static CHECKED: Mutex<Option<Checked>> = Mutex::new(None);

fn checked_lock() -> std::sync::MutexGuard<'static, Option<Checked>> {
    CHECKED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn checked(store: &Engine, host: &str, header: &[u8; 32]) -> bool {
    checked_lock()
        .as_ref()
        .and_then(|map| map.get(&(store.instance_id.clone(), host.to_owned())))
        == Some(header)
}

fn mark_checked(store: &Engine, host: &str, header: [u8; 32]) {
    checked_lock()
        .get_or_insert_with(HashMap::new)
        .insert((store.instance_id.clone(), host.to_owned()), header);
}

#[cfg(test)]
fn forget_checked() {
    *checked_lock() = None;
}

fn json_len<T: Serialize + ?Sized>(value: &T) -> usize {
    struct Count(usize);
    impl std::io::Write for Count {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 += bytes.len();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    let _ = serde_json::to_writer(&mut count, value);
    count.0
}

fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn measure_json(
    value: &(impl Serialize + ?Sized),
    hash: bool,
) -> Result<(usize, Option<[u8; 32]>)> {
    struct Measure {
        len: usize,
        hash: Option<Sha256>,
    }

    impl std::io::Write for Measure {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.len += bytes.len();
            if let Some(hash) = &mut self.hash {
                hash.update(bytes);
            }
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let mut output = Measure {
        len: 0,
        hash: hash.then(Sha256::new),
    };
    serde_json::to_writer(&mut output, value)?;
    Ok((output.len, output.hash.map(|hash| hash.finalize().into())))
}

fn hex(bytes: &[u8; 32]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(super) struct ScanArgs {
    pub text: Arc<ArgsText>,
    pub packed: HashSet<String>,
    pub ledger: HashSet<String>,
}

#[cfg(test)]
impl ScanArgs {
    pub fn value(&self) -> Value {
        serde_json::from_str(self.text.get()).unwrap_or(Value::Null)
    }
}

impl std::fmt::Debug for ScanArgs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ScanArgs")
    }
}

#[cfg(test)]
impl std::fmt::Display for ScanArgs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.text.get())
    }
}

enum PrintsArg<'a> {
    All(&'a Fingerprints, &'a Value),
    One(&'a Value, &'a str, Option<&'a [(&'a Arc<str>, &'a Print)]>),
}

impl Serialize for PrintsArg<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        match self {
            PrintsArg::All(fingerprints, store) => {
                for (kind, prints) in fingerprints.iter() {
                    map.serialize_entry(kind, prints)?;
                }
                map.serialize_entry("_store", store)?;
            }
            PrintsArg::One(store, kind, selected) => {
                map.serialize_entry("_store", store)?;
                if let Some(selected) = selected {
                    map.serialize_entry(*kind, &PrintRefs(selected.to_vec()))?;
                }
            }
        }
        map.end()
    }
}

struct Frame<'a> {
    args: &'a Map<String, Value>,
    prints: PrintsArg<'a>,
}

impl Serialize for Frame<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        for (key, value) in self.args {
            map.serialize_entry(key, value)?;
        }
        map.serialize_entry("fingerprints", &self.prints)?;
        map.end()
    }
}

fn frame_text(frame: &Frame<'_>) -> Option<Arc<ArgsText>> {
    let text = RawValue::from_string(serde_json::to_string(frame).ok()?).ok()?;
    Some(Arc::new(ArgsText::new(text)))
}

fn pack_settled(settled: &[(&Arc<str>, &Print)]) -> Option<String> {
    use base64::Engine as _;
    let prints = PrintRefs(settled.to_vec());
    let length = json_len(&prints);
    if length > aac_usage::prior::MAX_SETTLED_BYTES {
        return None;
    }
    let mut encoder = zstd::stream::write::Encoder::new(Vec::new(), 1).ok()?;
    encoder.set_pledged_src_size(Some(length as u64)).ok()?;
    encoder.include_contentsize(true).ok()?;
    serde_json::to_writer(&mut encoder, &prints).ok()?;
    let compressed = encoder.finish().ok()?;
    Some(base64::engine::general_purpose::STANDARD_NO_PAD.encode(compressed))
}

fn unpack_settled_bytes(text: &str) -> Result<Vec<u8>> {
    use base64::Engine as _;
    use std::io::Read;
    let compressed = base64::engine::general_purpose::STANDARD_NO_PAD.decode(text)?;
    let limit = aac_usage::prior::MAX_SETTLED_BYTES;
    let mut json = Vec::new();
    zstd::stream::read::Decoder::new(compressed.as_slice())?
        .take(limit as u64 + 1)
        .read_to_end(&mut json)?;
    if json.len() > limit {
        return Err(aac_store::error::Error::new(
            "io",
            "Analytics scanner state part holds too many settled prints",
        ));
    }
    Ok(json)
}

fn unpack_settled(text: &str) -> Result<Prints> {
    Ok(serde_json::from_slice(&unpack_settled_bytes(text)?)?)
}

fn check_raw_objects(raw: &[u8], missing_rows: &mut HashSet<&str>) -> Result<bool> {
    struct Check<'a, 'b> {
        missing: &'a mut HashSet<&'b str>,
    }
    impl<'de> serde::de::Visitor<'de> for Check<'_, '_> {
        type Value = bool;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a map of prints")
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut map: A,
        ) -> std::result::Result<bool, A::Error> {
            let mut all_objects = true;
            while let Some((key, val)) = map.next_entry::<Cow<'de, str>, &'de RawValue>()? {
                if !val.get().starts_with('{') {
                    all_objects = false;
                } else {
                    self.missing.remove(key.as_ref());
                }
            }
            Ok(all_objects)
        }
    }
    let mut de = serde_json::Deserializer::from_slice(raw);
    let ok = serde::Deserializer::deserialize_map(
        &mut de,
        Check {
            missing: missing_rows,
        },
    )?;
    de.end()?;
    Ok(ok)
}

fn has_newly_settled(raw: &[u8], cutoff: i64) -> bool {
    if raw == b"{}" {
        return false;
    }
    struct Check(i64);
    impl<'de> serde::de::Visitor<'de> for Check {
        type Value = bool;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a map of prints")
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut map: A,
        ) -> std::result::Result<bool, A::Error> {
            let mut found = false;
            while let Some((_, val)) = map.next_entry::<serde::de::IgnoredAny, &'de RawValue>()? {
                if !found && val.get().starts_with('{') {
                    let fields: scan_print::Fields<'_> =
                        serde_json::from_str(val.get()).unwrap_or_default();
                    if scan_print::settled(&fields, self.0) {
                        found = true;
                    }
                }
            }
            Ok(found)
        }
    }
    let mut de = serde_json::Deserializer::from_slice(raw);
    match serde::Deserializer::deserialize_map(&mut de, Check(cutoff)) {
        Ok(found) if de.end().is_ok() => found,
        _ => true,
    }
}

struct PartPrintRefs<'a> {
    full: Vec<(&'a Arc<str>, &'a Print)>,
    packed: Option<String>,
    settled: usize,
}

impl<'a> PartPrintRefs<'a> {
    fn split(mut prints: Vec<(&'a Arc<str>, &'a Print)>, settled_before: i64) -> Self {
        prints.sort_by(|left, right| left.0.cmp(right.0));
        let (settled, full): (Vec<_>, Vec<_>) = prints
            .iter()
            .copied()
            .partition(|(_, print)| scan_print::settled(&print.fields(), settled_before));
        if settled.is_empty() {
            return PartPrintRefs {
                full: prints,
                packed: None,
                settled: 0,
            };
        }
        match pack_settled(&settled) {
            Some(packed) => PartPrintRefs {
                full,
                settled: settled.len(),
                packed: Some(packed),
            },
            None => PartPrintRefs {
                full: prints,
                packed: None,
                settled: 0,
            },
        }
    }

    fn packed_len(&self) -> usize {
        self.packed
            .as_ref()
            .map_or(0, |packed| json_len(packed.as_str()))
    }
}

fn merge_settled(prints: &mut Prints, packed: Option<&str>) -> Result<()> {
    if let Some(packed) = packed {
        prints.extend(unpack_settled(packed)?.0);
        prints.sort_unstable_keys();
    }
    Ok(())
}

pub(super) struct Requests {
    args: Map<String, Value>,
    settings: Value,
    settled: HashMap<String, u64>,
    paused: HashSet<String>,
    pub batches: Vec<Vec<String>>,
    whole: bool,
}

impl Requests {
    fn frame(args: Value, settled: &HashMap<String, u64>, now: i64) -> (Map<String, Value>, Value) {
        let slot = now.max(0) as u64 / aac_usage::collector::SETTLED_CHECK_MS;
        let mut settings = json!({ "settledBefore": settled, "settledSlot": slot });
        if args["kinds"]
            .as_array()
            .is_some_and(|kinds| kinds.iter().any(|kind| kind == "cursor"))
        {
            settings["cursorIncremental"] = Value::Bool(true);
            settings["cursorTombstones"] = Value::Bool(true);
        }
        let mut args = match args {
            Value::Object(args) => args,
            _ => Map::new(),
        };
        args.shift_remove("fingerprints");
        (args, settings)
    }

    fn assemble(
        args: Map<String, Value>,
        settings: Value,
        settled: &HashMap<String, u64>,
        kinds: &[String],
        whole: bool,
        paused: HashSet<String>,
    ) -> Self {
        let whole = whole && paused.is_empty();
        let batches = if whole {
            vec![kinds.to_vec()]
        } else {
            kinds.iter().map(|kind| vec![kind.clone()]).collect()
        };
        Requests {
            args,
            settings,
            settled: settled.clone(),
            paused,
            batches,
            whole,
        }
    }

    #[cfg(test)]
    pub fn per_kind(mut self) -> Self {
        self.whole = false;
        self.batches = self
            .batches
            .concat()
            .into_iter()
            .map(|kind| vec![kind])
            .collect();
        self
    }

    /// The requests from every tool's prints at once (the historical scans; the tests' oracle
    /// for [`Checkpoint::requests`]).
    pub fn new(
        args: Value,
        kinds: &[String],
        fingerprints: &Fingerprints,
        settled: &HashMap<String, u64>,
        now: i64,
    ) -> Self {
        let (args, settings) = Self::frame(args, settled, now);
        let whole = json_len(&Frame {
            args: &args,
            prints: PrintsArg::All(fingerprints, &settings),
        }) <= REQUEST_BYTES;
        Self::assemble(args, settings, settled, kinds, whole, HashSet::new())
    }

    /// The arguments of the request for `batch` (one of [`Self::batches`]), or None when the
    /// tool's prints cannot be carried within the frame.
    pub fn args(
        &self,
        batch: &[String],
        fingerprints: &Fingerprints,
        ledger: Option<&Ledger>,
    ) -> Option<ScanArgs> {
        if self.whole {
            return frame_text(&Frame {
                args: &self.args,
                prints: PrintsArg::All(fingerprints, &self.settings),
            })
            .map(|text| ScanArgs {
                text,
                packed: HashSet::new(),
                ledger: HashSet::new(),
            });
        }
        let kind = batch.first()?;
        let mut one = self.args.clone();
        one.insert("kinds".into(), json!([kind]));
        if self.paused.contains(kind) {
            one.shift_remove("messages");
        }
        let Some(prints) = fingerprints.get(kind) else {
            return self.kind_args(kind, &one, &[], &[], false, None);
        };
        let cutoff = self.settled.get(kind).copied().unwrap_or(0) as i64;
        let mut settled = Vec::new();
        let mut files = Vec::new();
        let mut raw_files_bytes = 0usize;
        for (key, print) in prints.iter() {
            let fields = print.fields();
            if scan_print::settled(&fields, cutoff) {
                settled.push((key, print));
            } else {
                let unfinished = scan_print::text(fields.read_through).is_none();
                let mtime = scan_print::as_i64(fields.mtime_ms);
                raw_files_bytes =
                    raw_files_bytes.saturating_add(json_len(&**key) + print.text().len() + 2);
                files.push(((unfinished, std::cmp::Reverse(mtime)), key, print));
            }
        }
        files.sort_by_key(|(order, _, _)| *order);
        let files: Vec<(&Arc<str>, &Print)> = files
            .into_iter()
            .map(|(_, key, print)| (key, print))
            .collect();
        let overflow = raw_files_bytes > REQUEST_BYTES;
        let Some(ledger) = ledger else {
            return self.kind_args(kind, &one, &settled, &files, overflow, None);
        };
        let plan = scan_ledger::Plan::new(ledger, &settled, json_len);
        plan.forms().into_iter().find_map(|form| {
            let ask = plan.ask(form, pack_settled)?;
            self.kind_args(kind, &one, &settled, &files, overflow, Some((form, ask)))
        })
    }

    fn kind_args(
        &self,
        kind: &str,
        one: &Map<String, Value>,
        settled: &[(&Arc<str>, &Print)],
        files: &[(&Arc<str>, &Print)],
        mut overflow: bool,
        ledger: Option<(scan_ledger::Form, Value)>,
    ) -> Option<ScanArgs> {
        let mut store = self.settings.clone();
        let mut packed = HashSet::new();
        let mut held = HashSet::new();
        let mut selected = Vec::new();
        let by_ledger = match ledger {
            Some((form, ask)) => {
                store["settledLedger"][kind] = ask;
                let by_ledger = form != scan_ledger::Form::Full;
                if by_ledger {
                    packed.insert(kind.to_owned());
                    held.insert(kind.to_owned());
                }
                by_ledger
            }
            None => false,
        };
        if !overflow {
            if !by_ledger && !settled.is_empty() {
                store["settledPacked"][kind] = json!(pack_settled(settled)?);
                packed.insert(kind.to_owned());
            }
            let base = json_len(&Frame {
                args: one,
                prints: PrintsArg::One(&store, kind, None),
            });
            let mut remaining = REQUEST_BYTES.saturating_sub(base + kind.len() + 12);
            for (key, print) in files {
                let bytes = json_len(&***key) + print.text().len() + 2;
                if bytes <= remaining {
                    selected.push((*key, *print));
                    remaining -= bytes;
                } else {
                    overflow = true;
                    break;
                }
            }
        }
        if overflow {
            let mut all = if by_ledger {
                Vec::new()
            } else {
                settled.to_vec()
            };
            all.extend_from_slice(files);
            store["settledPacked"][kind] = json!(pack_settled(&all)?);
            packed.insert(kind.to_owned());
            selected.clear();
        }
        let frame = Frame {
            args: one,
            prints: PrintsArg::One(&store, kind, Some(&selected)),
        };
        if json_len(&frame) > REQUEST_BYTES {
            return None;
        }
        frame_text(&frame).map(|text| ScanArgs {
            text,
            packed,
            ledger: held,
        })
    }
}

pub(super) fn requests(
    args: Value,
    kinds: &[String],
    fingerprints: &Fingerprints,
    settled: &HashMap<String, u64>,
    now: i64,
) -> Vec<(Vec<String>, Option<ScanArgs>)> {
    let requests = Requests::new(args, kinds, fingerprints, settled, now);
    requests
        .batches
        .iter()
        .map(|batch| (batch.clone(), requests.args(batch, fingerprints, None)))
        .collect()
}

#[derive(Default)]
pub(super) struct Cache {
    pub fingerprints: Fingerprints,
    pub rows: Vec<ScanRow>,
    pub srows: Vec<ScanRow>,
    pub settled_before: BTreeMap<String, u64>,
    states: Map<String, Value>,
    pub strings: Interner,
    saved: Saved,
    windowed: bool,
}

enum Opened {
    Parts(Header, [u8; 32]),
    Whole(Cache),
}

fn open(store: &Engine, host: &str) -> Result<Opened> {
    let header = analytics_cache::get(store, &header_key(host))?
        .map(|bytes| -> Result<_> {
            Ok((serde_json::from_slice::<Header>(&bytes)?, digest(&bytes)))
        })
        .transpose()?;
    let legacy = match &header {
        Some((_, sum)) if checked(store, host, sum) => None,
        _ => analytics_cache::get(store, &legacy_key(host))?,
    };
    let legacy_digest = legacy.as_deref().map(|bytes| hex(&digest(bytes)));
    if let Some((header, sum)) = header {
        if legacy_digest.is_none() || legacy_digest == header.migrated_from {
            drop(legacy);
            mark_checked(store, host, sum);
            return Ok(Opened::Parts(header, sum));
        }
        let mut cache = Cache::read_legacy(store, host, legacy.as_deref())?;
        cache.saved.parts = header
            .parts
            .iter()
            .map(|(kind, bucket)| (part_key(host, kind, *bucket), [0; 32]))
            .collect();
        cache.saved.migrated_from = legacy_digest;
        return Ok(Opened::Whole(cache));
    }
    let mut cache = Cache::read_legacy(store, host, legacy.as_deref())?;
    cache.saved.migrated_from = legacy_digest;
    Ok(Opened::Whole(cache))
}

#[derive(Deserialize)]
struct PartPrints<'a> {
    #[serde(default)]
    fingerprints: Prints,
    #[serde(default, borrow, rename = "settledPacked")]
    settled_packed: Option<Cow<'a, str>>,
    #[serde(default, rename = "costBasisKept")]
    cost_basis_kept: bool,
}

impl PartPrints<'_> {
    fn read(kind: &str, bytes: &[u8]) -> Result<Prints> {
        let part = serde_json::from_slice::<PartPrints<'_>>(bytes)?;
        if kind == COST_BASIS_KIND && !part.cost_basis_kept {
            return Ok(Prints::default());
        }
        let mut prints = part.fingerprints;
        merge_settled(&mut prints, part.settled_packed.as_deref())?;
        Ok(prints)
    }

    fn check_objects(kind: &str, bytes: &[u8], missing_rows: &mut HashSet<&str>) -> Result<bool> {
        #[derive(Deserialize)]
        struct RawPart<'a> {
            #[serde(default, borrow)]
            fingerprints: Option<&'a RawValue>,
            #[serde(default, borrow, rename = "settledPacked")]
            settled_packed: Option<Cow<'a, str>>,
            #[serde(default, rename = "costBasisKept")]
            cost_basis_kept: bool,
        }
        let part = serde_json::from_slice::<RawPart<'_>>(bytes)?;
        if kind == COST_BASIS_KIND && !part.cost_basis_kept {
            return Ok(true);
        }
        if let Some(raw) = part.fingerprints
            && !check_raw_objects(raw.get().as_bytes(), missing_rows)?
        {
            return Ok(false);
        }
        if let Some(packed) = part.settled_packed.as_deref() {
            let json = unpack_settled_bytes(packed)?;
            if !check_raw_objects(&json, missing_rows)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

fn needs_legacy_hours(print: &Print) -> bool {
    let fields = print.fields();
    scan_print::text(fields.grok_turns).is_none()
        && fields.newest_usage_ms.is_some()
        && scan_print::text(fields.read_through).is_none()
        && !scan_print::is_true(fields.unread_usage)
}

fn prove_legacy_hours(prints: &mut Prints, rows: &[ScanRow]) -> Result<()> {
    use aac_usage::read::grok::{LEGACY_HOURS_PROOF, LegacyHours};

    let mut summaries: HashMap<_, _> = prints
        .iter()
        .filter(|(_, print)| needs_legacy_hours(print))
        .map(|(file, _)| (Arc::clone(file), LegacyHours::default()))
        .collect();
    for row in rows {
        if let Some(summary) = summaries.get_mut(&row.file)
            && let Some(hour) = row.hour.as_deref()
        {
            summary.push(
                hour,
                &row.model,
                row.tokens,
                row.events,
                row.cost,
                aac_store::collect::known_cost(row),
            );
        }
    }
    for (file, proof) in summaries {
        if let Some(print) = prints.get_mut(&file) {
            *print = print.with(
                LEGACY_HOURS_PROOF,
                &serde_json::value::to_raw_value(&proof.digest())?,
            );
        }
    }
    Ok(())
}

pub(super) fn clear_codex_tail_bytes(store: &Engine) -> Result<Vec<String>> {
    let mut legacy: HashMap<String, (String, String)> = HashMap::new();
    analytics_cache::rewrite_prefixed(
        store,
        &["live/scanner/", "live/scanner2/", "history/"],
        |key, bytes| {
            let Ok(text) = std::str::from_utf8(bytes) else {
                return Ok(None);
            };
            if let Some(host) = key.strip_prefix("live/scanner2/")
                && !host.contains('/')
            {
                let Some((old, new)) = legacy.get(host) else {
                    return Ok(None);
                };
                let Ok(mut header) = serde_json::from_str::<Value>(text) else {
                    return Ok(None);
                };
                if header.get("migratedFrom").and_then(Value::as_str) != Some(old.as_str()) {
                    return Ok(None);
                }
                header["migratedFrom"] = Value::String(new.clone());
                return Ok(Some(serde_json::to_vec(&header)?));
            }
            let Some(scrubbed) = scan_print::drop_tail_bytes_text(text) else {
                return Ok(None);
            };
            if let Some(host) = key.strip_prefix("live/scanner/") {
                legacy.insert(
                    host.to_owned(),
                    (hex(&digest(bytes)), hex(&digest(scrubbed.as_bytes()))),
                );
            }
            Ok(Some(scrubbed.into_bytes()))
        },
    )
}

fn changed() -> aac_store::error::Error {
    aac_store::error::Error::new("changed", "Analytics scanner state changed during a scan")
}

pub(super) struct Checkpoint {
    kinds: Vec<String>,
    limits: Limits,
    settled_before: BTreeMap<String, u64>,
    saved_settled_before: BTreeMap<String, u64>,
    states: Map<String, Value>,
    saved: Saved,
    whole: Option<Box<Cache>>,
    held: Option<Fingerprints>,
    seen: HashMap<String, [u8; 32]>,
    strings: Interner,
}

fn merge_settled_before(target: &mut BTreeMap<String, u64>, settled: &HashMap<String, u64>) {
    for (kind, cutoff) in settled {
        let held = target.entry(kind.clone()).or_default();
        *held = (*held).max(*cutoff);
    }
}

impl Checkpoint {
    #[cfg(test)]
    pub fn forget_ledger_acks(&mut self) {
        for state in self.states.values_mut() {
            if let Some(state) = state.as_object_mut() {
                state.shift_remove("settledLedger");
            }
        }
    }

    pub fn load(store: &Engine, host: &str) -> Result<Self> {
        Ok(match open(store, host)? {
            Opened::Parts(header, sum) => {
                let mut kinds = header.kinds;
                for (kind, _) in &header.parts {
                    if !kinds.contains(kind) {
                        kinds.push(kind.clone());
                    }
                }
                Checkpoint {
                    kinds,
                    limits: LIMITS,
                    settled_before: header.settled_before.clone(),
                    saved_settled_before: header.settled_before,
                    states: header.states,
                    saved: Saved {
                        header: Some(sum),
                        migrated_from: header.migrated_from,
                        listed: header.parts,
                        ..Saved::default()
                    },
                    whole: None,
                    held: None,
                    seen: HashMap::new(),
                    strings: Interner::default(),
                }
            }
            Opened::Whole(mut cache) => Checkpoint {
                kinds: cache.fingerprints.keys().cloned().collect(),
                limits: LIMITS,
                settled_before: BTreeMap::new(),
                saved_settled_before: BTreeMap::new(),
                states: std::mem::take(&mut cache.states),
                saved: std::mem::take(&mut cache.saved),
                whole: Some(Box::new(cache)),
                held: None,
                seen: HashMap::new(),
                strings: Interner::default(),
            },
        })
    }

    #[cfg(all(test, target_os = "linux"))]
    pub fn note_settled(&mut self, settled: &HashMap<String, u64>) {
        merge_settled_before(&mut self.settled_before, settled);
    }

    fn listed_keys(&self, host: &str, kind: &str) -> Vec<String> {
        self.saved
            .listed
            .iter()
            .filter(|(listed, _)| listed == kind)
            .map(|(_, bucket)| part_key(host, kind, *bucket))
            .collect()
    }

    fn note(seen: &mut HashMap<String, [u8; 32]>, key: &str, bytes: &[u8]) -> Result<[u8; 32]> {
        let sum = digest(bytes);
        match seen.get(key) {
            Some(held) if *held != sum => Err(changed()),
            Some(_) => Ok(sum),
            None => {
                seen.insert(key.to_owned(), sum);
                Ok(sum)
            }
        }
    }

    fn prints(&mut self, store: &Engine, host: &str, kind: &str) -> Result<Prints> {
        if let Some(whole) = &self.whole {
            return Ok(whole.fingerprints.get(kind).cloned().unwrap_or_default());
        }
        let keys = self.listed_keys(host, kind);
        let mut prints = Prints::default();
        let mut found = 0;
        let seen = &mut self.seen;
        let (result, _) = with_interner(Interner::default(), || {
            analytics_cache::read_each(store, &keys, |key, bytes| {
                Self::note(seen, key, bytes)?;
                found += 1;
                let mut part = PartPrints::read(kind, bytes)?;
                if kind == COST_BASIS_KIND && part.values().any(needs_legacy_hours) {
                    #[derive(Deserialize)]
                    struct Rows {
                        rows: Vec<ScanRow>,
                    }
                    if let Ok(rows) = serde_json::from_slice::<Rows>(bytes) {
                        prove_legacy_hours(&mut part, &rows.rows)?;
                    }
                }
                prints.extend(part.0);
                Ok(())
            })
        });
        result?;
        if found != keys.len() {
            return Err(aac_store::error::Error::new(
                "io",
                "Analytics scanner state part missing",
            ));
        }
        Ok(prints)
    }

    /// The pass's requests, sized one tool at a time: the whole frame is the frame without
    /// prints plus each tool's entry, so a busy computer's are known to need one request per
    /// tool once the tools read so far pass the limit. Every tool's prints are kept only when
    /// they fit one request (the request is built from them).
    pub fn requests(
        &mut self,
        store: &Engine,
        host: &str,
        args: Value,
        kinds: &[String],
        settled: &HashMap<String, u64>,
        now: i64,
    ) -> Result<Requests> {
        merge_settled_before(&mut self.settled_before, settled);
        let (args, settings) = Requests::frame(args, settled, now);
        let mut paused = HashSet::new();
        if args.get("messages") == Some(&Value::Bool(true)) {
            for kind in kinds {
                if messages_backpressured(store, host, kind)? {
                    paused.insert(kind.clone());
                }
            }
        }
        if let Some(whole) = &self.whole {
            self.held = if whole
                .fingerprints
                .get(COST_BASIS_KIND)
                .is_some_and(|prints| prints.values().any(needs_legacy_hours))
            {
                let mut fingerprints = whole.fingerprints.clone();
                if let Some(prints) = fingerprints.get_mut(COST_BASIS_KIND) {
                    prove_legacy_hours(prints, &whole.rows)?;
                }
                Some(fingerprints)
            } else {
                None
            };
            let whole = paused.is_empty()
                && json_len(&Frame {
                    args: &args,
                    prints: PrintsArg::All(
                        self.held.as_ref().unwrap_or(&whole.fingerprints),
                        &settings,
                    ),
                }) <= REQUEST_BYTES;
            return Ok(Requests::assemble(
                args, settings, settled, kinds, whole, paused,
            ));
        }
        let mut total = json_len(&Frame {
            args: &args,
            prints: PrintsArg::All(&Fingerprints::default(), &settings),
        });
        let mut held = Fingerprints::default();
        let mut whole = paused.is_empty();
        if whole {
            for kind in self.kinds.clone() {
                let prints = self.prints(store, host, &kind)?;
                total += json_len(kind.as_str()) + json_len(&prints) + 2;
                if total > REQUEST_BYTES {
                    whole = false;
                    break;
                }
                held.insert(kind, prints);
            }
        }
        self.held = whole.then_some(held);
        Ok(Requests::assemble(
            args, settings, settled, kinds, whole, paused,
        ))
    }

    /// The arguments of the request for `batch`, read from the prints as the pass found them;
    /// None when the tool's prints cannot be carried within the frame.
    pub fn args(
        &mut self,
        store: &Engine,
        host: &str,
        requests: &Requests,
        batch: &[String],
    ) -> Result<Option<ScanArgs>> {
        let ledger = batch
            .first()
            .map(|kind| Ledger::of(&store.instance_id, self.states.get(kind)));
        if let Some(whole) = &self.whole {
            return Ok(requests.args(
                batch,
                self.held.as_ref().unwrap_or(&whole.fingerprints),
                ledger.as_ref(),
            ));
        }
        if requests.whole {
            let held = self.held.take().unwrap_or_default();
            return Ok(requests.args(batch, &held, None));
        }
        let mut one = Fingerprints::default();
        if let Some(kind) = batch.first() {
            one.insert(kind.clone(), self.prints(store, host, kind)?);
        }
        Ok(requests.args(batch, &one, ledger.as_ref()))
    }

    /// Apply the pass's answers in one store transaction, one tool at a time ([`Change`]). `run`
    /// returns its result and whether the checkpoint is saved; a save that cannot be made
    /// (`source_limit`, a failed commit) changes nothing in the store. `keep`'s rows, session rows
    /// and identities are moved out as the save leaves them. An error (the checkpoint changed
    /// since it was read, a part that cannot be read) changes nothing and is returned.
    pub fn change<T>(
        &mut self,
        store: &Engine,
        host: &str,
        cutoff: i64,
        keep: Option<&str>,
        run: impl FnOnce(&mut Change<'_, '_, '_>) -> Result<(T, bool)>,
    ) -> Result<Changed<T>> {
        let (result, committed) = analytics_cache::rewrite(store, |txn| {
            if self.saved.header.is_some() {
                let header = txn.read(&header_key(host), digest)?;
                if header != self.saved.header {
                    return Err(changed());
                }
            }
            let mut change = Change::new(self, txn, host, cutoff, keep);
            let (out, save) = run(&mut change)?;
            let saved = save.then(|| change.finish());
            if let Some(Ok((written, _))) = &saved
                && written.keys > 0
            {
                change.txn.commit();
            }
            let kept_parts = match (&saved, keep.and_then(|kind| change.tools.get(kind))) {
                (Some(Ok(_)), Some(tool)) => Some(KeptParts {
                    parts: tool
                        .parts
                        .iter()
                        .map(|(bucket, sum)| {
                            (part_key(host, keep.unwrap_or_default(), *bucket), *sum)
                        })
                        .collect(),
                    rows: tool.rows,
                    srows: tool.srows,
                }),
                _ => None,
            };
            Ok(Changed {
                out,
                saved,
                kept: change.kept.take(),
                kept_parts,
            })
        })?;
        let mut changed = result;
        match (&mut changed.saved, committed) {
            (Some(Ok((_, Some(header)))), Ok(())) => {
                self.saved_settled_before = self.settled_before.clone();
                mark_checked(store, host, *header);
            }
            (Some(saved), Err(error)) => {
                *saved = Err(error);
                changed.kept_parts = None;
            }
            _ => {}
        }
        Ok(changed)
    }
}

pub(super) struct Changed<T> {
    pub out: T,
    pub saved: Option<Result<(Written, Option<[u8; 32]>)>>,
    pub kept: Option<(Vec<ScanRow>, Vec<ScanRow>, Identities)>,
    pub kept_parts: Option<KeptParts>,
}

pub(super) struct KeptParts {
    pub parts: Vec<(String, [u8; 32])>,
    pub rows: usize,
    pub srows: usize,
}

pub(super) fn read_kept(
    store: &Engine,
    kept: &KeptParts,
) -> Result<(Vec<ScanRow>, Vec<ScanRow>, Identities)> {
    let keys: Vec<String> = kept.parts.iter().map(|(key, _)| key.clone()).collect();
    let sums: HashMap<&str, &[u8; 32]> = kept
        .parts
        .iter()
        .map(|(key, sum)| (key.as_str(), sum))
        .collect();
    let mut rows = Vec::with_capacity(kept.rows);
    let mut srows = Vec::with_capacity(kept.srows);
    let mut identities = Identities::default();
    let mut names = HashMap::new();
    let mut found = 0;
    let (result, _) = with_interner(Interner::default(), || {
        analytics_cache::read_each(store, &keys, |key, bytes| {
            if sums.get(key).copied() != Some(&digest(bytes)) {
                return Err(changed());
            }
            found += 1;
            let part: PartKept<'_> = serde_json::from_slice(bytes)?;
            for (file, print) in part.fingerprints {
                identities.add_text(aac_store::scan_row::shared(&file), print, &mut names);
            }
            if let Some(packed) = part.settled_packed.as_deref() {
                identities.add(&unpack_settled(packed)?, &mut names);
            }
            rows.extend(part.rows);
            srows.extend(part.srows);
            Ok(())
        })
    });
    result?;
    if found != keys.len() {
        return Err(changed());
    }
    rows.shrink_to_fit();
    srows.shrink_to_fit();
    Ok((rows, srows, identities))
}

#[derive(Clone, Copy, Default)]
struct ToolSize {
    prints: usize,
    bytes: usize,
    settled: usize,
    settled_bytes: usize,
}

struct ToolParts {
    parts: Vec<(u32, [u8; 32])>,
    rows: usize,
    srows: usize,
    size: Option<ToolSize>,
}

#[derive(Deserialize)]
struct PartKept<'a> {
    #[serde(borrow, default)]
    fingerprints: HashMap<Cow<'a, str>, &'a RawValue>,
    #[serde(default, borrow, rename = "settledPacked")]
    settled_packed: Option<Cow<'a, str>>,
    #[serde(default)]
    rows: Vec<ScanRow>,
    #[serde(default)]
    srows: Vec<ScanRow>,
}

#[derive(Deserialize)]
struct PartRows<'a> {
    #[serde(default, borrow)]
    fingerprints: Option<&'a RawValue>,
    #[serde(default, borrow, rename = "settledPacked")]
    settled_packed: Option<Cow<'a, str>>,
    #[serde(default)]
    rows: Vec<ScanRow>,
    #[serde(default)]
    srows: Vec<ScanRow>,
    #[serde(default, rename = "costBasisKept")]
    cost_basis_kept: bool,
}

enum Outcome {
    Settled {
        edit: bool,
    },
    Unsaved,
    Rejected,
    Accepted {
        cursor: bool,
        changed: bool,
        whole: bool,
    },
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum CursorSnapshot {
    Legacy,
    Whole,
    Delta,
}

impl CursorSnapshot {
    fn of(kind: &str, meta: &Value, truncated: &Value) -> Self {
        let complete = if kind == "cursor" {
            meta["cursorComplete"]
                .as_bool()
                .unwrap_or(truncated != true)
        } else {
            truncated != true
        };
        let open = meta["state"] == "ok"
            && meta["searchLimit"].is_null()
            && complete
            && meta["readFailures"].as_u64().unwrap_or(0) == 0
            && meta["unreadableFolders"].as_u64().unwrap_or(0) == 0;
        match (kind, meta["cursorSnapshot"].as_str()) {
            ("cursor", Some("whole")) if open => Self::Whole,
            ("cursor", Some("delta")) => Self::Delta,
            _ => Self::Legacy,
        }
    }

    fn replaced_counts(self, kind: &str, meta: &Value) -> bool {
        self != Self::Legacy || kind != "cursor" || meta["cursorSnapshot"] != "whole"
    }

    fn save(self, print: Print) -> Print {
        let saved = if print.fields().read_from.is_some() {
            print.without("readFrom")
        } else {
            print
        };
        if self == Self::Delta {
            saved.without("readState")
        } else {
            saved
        }
    }
}

fn cursor_continues(old: &scan_print::Fields<'_>, fresh: &scan_print::Fields<'_>) -> bool {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Resume<'a> {
        #[serde(borrow)]
        cursor_prefix: &'a RawValue,
        #[serde(borrow)]
        cursor_min_date_ms: &'a RawValue,
    }

    let Some(from) = scan_print::as_u64(fresh.read_from) else {
        return false;
    };
    let base = scan_print::text(fresh.read_state)
        .and_then(|raw| serde_json::from_str::<Resume<'_>>(raw).ok());
    scan_print::is_string(old.file_identity)
        && scan_print::same(old.file_identity, fresh.file_identity)
        && scan_print::is_string(old.head)
        && scan_print::same(old.head, fresh.head)
        && scan_print::is_string(old.tail)
        && base.is_some_and(|base| {
            scan_print::same(old.tail, Some(base.cursor_prefix))
                && scan_print::same(old.sqlite_min_date_ms, Some(base.cursor_min_date_ms))
        })
        && scan_print::as_u64(old.read_through) == Some(from)
        && scan_print::is_string(fresh.tail)
        && scan_print::as_u64(fresh.read_through).is_some_and(|to| to >= from)
}

fn outcome(print: &Print, old: Option<&Print>, snapshot: CursorSnapshot) -> Outcome {
    let fields = print.fields();
    let snapshot = if is_tombstone(print) {
        CursorSnapshot::Legacy
    } else {
        snapshot
    };
    match snapshot {
        CursorSnapshot::Whole => {
            return Outcome::Accepted {
                cursor: false,
                changed: true,
                whole: true,
            };
        }
        CursorSnapshot::Delta => {
            return if old.is_some_and(|old| cursor_continues(&old.fields(), &fields)) {
                Outcome::Accepted {
                    cursor: true,
                    changed: false,
                    whole: false,
                }
            } else {
                Outcome::Rejected
            };
        }
        CursorSnapshot::Legacy => {}
    }
    if scan_print::is_true(fields.settled_confirmed) {
        return match old {
            Some(saved) if saved.is_object() => Outcome::Settled {
                edit: fields.settled_checked_slot.is_some_and(|slot| {
                    saved.fields().settled_checked_slot.map(RawValue::get) != Some(slot.get())
                }),
            },
            _ => Outcome::Unsaved,
        };
    }
    if let Some(from) = scan_print::as_u64(fields.read_from) {
        let matches = old.is_some_and(|old| {
            let old = old.fields();
            (scan_print::as_u64(old.read_through) == Some(from)
                && scan_print::same_file(&old, &fields))
                || (scan_print::text(old.read_through).is_none()
                    && old.append_state.is_some()
                    && scan_print::as_u64(old.size) == Some(from)
                    && scan_print::is_string(fields.file_identity)
                    && scan_print::same(old.file_identity, fields.file_identity))
        });
        if !matches {
            return Outcome::Rejected;
        }
        return Outcome::Accepted {
            cursor: true,
            changed: false,
            whole: false,
        };
    }
    Outcome::Accepted {
        cursor: false,
        changed: !old.is_some_and(|old| scan_print::same_file(&old.fields(), &fields)),
        whole: scan_print::text(fields.read_from).is_none(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Staged {
    pub accepted: bool,
    pub not_yet_due: BTreeMap<i64, u64>,
}

fn not_yet_due<'m>(messages: impl Iterator<Item = &'m Message>, now: i64) -> BTreeMap<i64, u64> {
    let due_until = aac_store::usage::iso(now + aac_store::collect::FUTURE_SLACK_MS);
    let mut by_hour = BTreeMap::new();
    for at in messages
        .filter(|message| message.at > due_until)
        .filter_map(|message| aac_store::contract::parse_iso(&message.at))
    {
        *by_hour
            .entry((at / aac_store::contract::HOUR_MS) as i64)
            .or_default() += 1;
    }
    by_hour
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MessageCursors {
    Accept,
    Backpressured,
    HoursOnlyRetry,
}

struct Plan {
    fresh: BTreeMap<u32, Vec<(Arc<str>, Print)>>,
    accepted: HashSet<Arc<str>>,
    replace: HashSet<Arc<str>>,
    rejected: HashSet<Arc<str>>,
    enumerated: bool,
    snapshot: CursorSnapshot,
    message_cursors: MessageCursors,
    dropped_prior: bool,
    carried: HashSet<Arc<str>>,
}

fn keep_devin_message_state(saved: Print, old: &scan_print::Fields<'_>, cutoff: i64) -> Print {
    use aac_usage::read::devin::PendingMessages;

    let saved = match old.devin_clock_ms {
        Some(clock) => saved.with("devinClockMs", clock),
        None => saved.without("devinClockMs"),
    };
    let saved = match old.devin_next_key {
        Some(key) => saved.with("devinNextKey", key),
        None => saved.without("devinNextKey"),
    }
    .without("devinNextRow");
    let saved = match old.devin_cut_overlap_ms {
        Some(overlap) => saved.with("devinCutOverlapMs", overlap),
        None => saved.without("devinCutOverlapMs"),
    };
    let saved = match old.devin_cut_replay {
        Some(replay) => saved.with("devinCutReplay", replay),
        None => saved.without("devinCutReplay"),
    };
    let saved = match old.devin_null_messages {
        Some(nulls) => saved.with("devinNullMessages", nulls),
        None => saved.without("devinNullMessages"),
    };
    let Some(old) = scan_print::text(old.devin_pending_messages) else {
        return saved;
    };
    let fields = saved.fields();
    let mut pending = scan_print::text(fields.devin_pending_messages)
        .map(PendingMessages::from_json)
        .unwrap_or_default();
    pending.merge(PendingMessages::from_json(old));
    pending.prune(cutoff);
    if pending.is_empty() {
        return saved.without("devinPendingMessages");
    }
    match serde_json::value::to_raw_value(&pending) {
        Ok(pending) => saved.with("devinPendingMessages", &pending),
        Err(_) => saved,
    }
}

fn keep_old_message_cursor(
    kind: &str,
    saved: Print,
    old: Option<&Print>,
    mode: MessageCursors,
    cutoff: i64,
) -> Print {
    let mut kept = keep_old_message_marks(kind, saved, old, mode, cutoff);
    let old_fields = old
        .filter(|print| print.is_object())
        .map(Print::fields)
        .unwrap_or_default();
    for (name, value) in [
        ("msgFutureAfter", old_fields.msg_future_after),
        ("msgCopies", old_fields.msg_copies),
        ("msgIds", old_fields.msg_ids),
    ] {
        kept = match value.filter(|v| v.get() != "null") {
            Some(value) => kept.with(name, value),
            None => kept.without(name),
        };
    }
    if let Some(old_min) = old_fields.sqlite_min_date_ms.filter(|v| v.get() != "null") {
        kept = kept.with("sqliteMinDateMs", old_min);
    }
    kept
}

fn place_to_check(proof: &RawValue, old: &scan_print::Fields<'_>) -> Option<Box<RawValue>> {
    if !scan_print::is_string(Some(proof)) {
        return Some(proof.to_owned());
    }
    let tail = old.tail.filter(|tail| scan_print::is_string(Some(tail)))?;
    let kept = json!({"place": proof, "size": old.size?, "tail": tail});
    serde_json::value::to_raw_value(&kept).ok()
}

fn keep_old_message_marks(
    kind: &str,
    saved: Print,
    old: Option<&Print>,
    mode: MessageCursors,
    cutoff: i64,
) -> Print {
    let zero = RawValue::from_string("0".into()).expect("zero");
    let Some(old) = old.filter(|print| print.is_object()) else {
        return saved
            .with("msgThrough", &zero)
            .without("msgHead")
            .without("zcodeMsgRowid")
            .without("devinNextKey")
            .without("devinCutOverlapMs")
            .without("devinCutReplay")
            .without("devinNextRow")
            .without("devinNullMessages");
    };
    let old_fields = old.fields();
    let saved = if kind == "devin" {
        keep_devin_message_state(saved, &old_fields, cutoff)
    } else {
        saved
    };
    let Some(old_through) = old_fields
        .msg_through
        .filter(|v| scan_print::as_u64(Some(v)).is_some())
    else {
        return if mode == MessageCursors::HoursOnlyRetry {
            saved
                .with("msgThrough", &zero)
                .without("msgHead")
                .without("zcodeMsgRowid")
        } else {
            saved
                .without("msgThrough")
                .without("msgHead")
                .without("zcodeMsgRowid")
        };
    };
    let saved_fields = saved.fields();
    if scan_print::as_i64(saved_fields.sqlite_min_date_ms)
        .zip(scan_print::as_i64(old_fields.sqlite_min_date_ms))
        .is_some_and(|(new_min, old_min)| new_min < old_min)
    {
        return saved
            .with("msgThrough", &zero)
            .without("msgHead")
            .without("zcodeMsgRowid")
            .without("devinNextKey")
            .without("devinCutOverlapMs")
            .without("devinCutReplay")
            .without("devinNextRow")
            .without("devinNullMessages");
    }
    if kind == "devin"
        && scan_print::is_true(old_fields.devin_clock_ms)
        && let Some(raw_replay) = scan_print::text(old_fields.devin_cut_replay)
        && let Some(mut replay) = aac_usage::read::devin::CutReplay::from_json(raw_replay)
    {
        if !scan_print::same_file(&old_fields, &saved_fields)
            || scan_print::is_true(old_fields.wal_unread)
        {
            replay.note_intervening_change();
        }
        let floor = RawValue::from_string(replay.r72_safe_floor_ms().to_string())
            .expect("Devin replay floor is a JSON number");
        let saved = match serde_json::value::to_raw_value(&replay) {
            Ok(encoded) => saved.with("devinCutReplay", &encoded),
            Err(_) => saved,
        };
        return saved
            .with("msgThrough", &floor)
            .without("msgHead")
            .without("devinNextKey")
            .without("devinCutOverlapMs");
    }
    if kind == "devin"
        && scan_print::is_true(old_fields.devin_clock_ms)
        && let Some(anchor) = scan_print::as_u64(old_fields.devin_cut_overlap_ms)
        && (!scan_print::same_file(&old_fields, &saved_fields)
            || scan_print::is_true(old_fields.wal_unread))
        && let Some(through) = scan_print::as_u64(Some(old_through))
    {
        let floor = aac_usage::read::devin::overlap_floor_ms(anchor);
        if floor <= through {
            let floor = RawValue::from_string(floor.to_string())
                .expect("Devin overlap floor is a JSON number");
            return saved
                .with("msgThrough", &floor)
                .without("msgHead")
                .without("devinNextKey");
        }
    }
    if mode == MessageCursors::HoursOnlyRetry
        && scan_print::same(saved_fields.msg_through, Some(old_through))
    {
        return saved;
    }
    let same = if kind == "cursor" {
        scan_print::same(old_fields.size, saved_fields.size)
            && scan_print::same(old_fields.mtime_ms, saved_fields.mtime_ms)
            && scan_print::same(old_fields.tail, saved_fields.tail)
            && scan_print::same(old_fields.wal_size, saved_fields.wal_size)
            && scan_print::same(old_fields.wal_mtime_ms, saved_fields.wal_mtime_ms)
            && (scan_print::text(old_fields.file_identity).is_none()
                || scan_print::same(old_fields.file_identity, saved_fields.file_identity))
            && scan_print::same(old_fields.read_through, saved_fields.read_through)
    } else {
        scan_print::same_file(&old_fields, &saved_fields)
    };
    let cursor_head_checked =
        kind == "cursor" && old_fields.msg_head.is_some_and(|v| v.get() != "null");
    if same || cursor_head_checked {
        let with_through = saved.with("msgThrough", old_through);
        return match old_fields.msg_head.filter(|v| v.get() != "null") {
            Some(old_head) => with_through
                .with("msgHead", old_head)
                .without("zcodeMsgRowid"),
            None => match old_fields.zcode_msg_rowid.filter(|v| v.get() != "null") {
                Some(rowid) => with_through.without("msgHead").with("zcodeMsgRowid", rowid),
                None => with_through.without("msgHead").without("zcodeMsgRowid"),
            },
        };
    }
    if aac_providers::WHOLE_STORE_MESSAGE_KINDS.contains(&kind) {
        let with_through = saved.with("msgThrough", old_through);
        return if old_fields.msg_head.is_some_and(|v| v.get() != "null") {
            let dirty = RawValue::from_string("\"dirty\"".into()).expect("dirty");
            with_through
                .with("msgHead", &dirty)
                .without("zcodeMsgRowid")
        } else {
            match old_fields.zcode_msg_rowid.filter(|v| v.get() != "null") {
                Some(rowid) => with_through.without("msgHead").with("zcodeMsgRowid", rowid),
                None => with_through.without("msgHead").without("zcodeMsgRowid"),
            }
        };
    }
    let old_proof = old_fields.msg_head.filter(|v| v.get() != "null");
    let grew_same_head = scan_print::as_u64(old_fields.size)
        .zip(scan_print::as_u64(saved_fields.size))
        .is_some_and(|(old_size, new_size)| old_size <= new_size)
        && scan_print::as_u64(Some(old_through))
            .zip(scan_print::as_u64(saved_fields.size))
            .is_some_and(|(through, new_size)| through <= new_size)
        && scan_print::is_string(old_fields.head)
        && scan_print::same(old_fields.head, saved_fields.head);
    match old_proof
        .filter(|_| grew_same_head)
        .and_then(|proof| place_to_check(proof, &old_fields))
    {
        Some(proof) => saved
            .with("msgThrough", old_through)
            .with("msgHead", &proof),
        None => saved.with("msgThrough", &zero).without("msgHead"),
    }
}

#[derive(Default)]
struct ActiveTool {
    rows_mutated: bool,
    repack_needed: bool,
    unlisted_only: bool,
}

pub(super) struct Change<'c, 'r, 't> {
    checkpoint: &'c mut Checkpoint,
    txn: &'r mut analytics_cache::Rewrite<'t>,
    host: &'c str,
    cutoff: i64,
    windowed: bool,
    done: Vec<(String, bool)>,
    tools: BTreeMap<String, ToolParts>,
    current: HashMap<String, [u8; 32]>,
    verified: HashSet<String>,
    written: Written,
    keep: Option<&'c str>,
    kept: Option<(Vec<ScanRow>, Vec<ScanRow>, Identities)>,
    loaded: bool,
    loose: Option<BTreeMap<u32, Prints>>,
    plan: Option<Plan>,
    active: ActiveTool,
}

impl Change<'_, '_, '_> {
    fn new<'c, 'r, 't>(
        checkpoint: &'c mut Checkpoint,
        txn: &'r mut analytics_cache::Rewrite<'t>,
        host: &'c str,
        cutoff: i64,
        keep: Option<&'c str>,
    ) -> Change<'c, 'r, 't> {
        let current = checkpoint.saved.parts.clone();
        Change {
            checkpoint,
            txn,
            host,
            cutoff,
            windowed: false,
            done: Vec::new(),
            tools: BTreeMap::new(),
            current,
            verified: HashSet::new(),
            written: Written::default(),
            keep,
            kept: None,
            loaded: false,
            loose: None,
            plan: None,
            active: ActiveTool::default(),
        }
    }

    pub fn strings(&mut self) -> &mut Interner {
        &mut self.checkpoint.strings
    }

    pub fn revised(&self) -> bool {
        self.plan
            .as_ref()
            .is_some_and(|plan| !plan.replace.is_empty())
    }

    /// Whether `file`'s rows were accepted by the most recent [`Self::apply`] call.
    pub fn accepted_file(&self, file: &str) -> bool {
        self.plan
            .as_ref()
            .is_some_and(|plan| plan.accepted.contains(file))
    }

    /// Commit one tool's messages with the prints that advanced their cursors, enforcing outbox
    /// back-pressure. Never drops an unacked message: when the outbox is full or paused above
    /// `MESSAGES_LOW_WATER`, refuses to stage more and marks the active plan to keep old message
    /// cursors so hours still commit while messages retry after the outbox drains.
    pub fn stage_tool_messages(
        &mut self,
        tool: &str,
        incoming: &[StagedMessage],
        now: i64,
    ) -> Result<Staged> {
        let key = messages_key(self.host, tool);
        let paused_key = messages_paused_key(self.host, tool);
        let pending: Vec<StagedMessage> = self
            .txn
            .read(&key, |bytes| {
                serde_json::from_slice::<Vec<StagedMessage>>(bytes)
            })?
            .transpose()?
            .unwrap_or_default();
        let held = Staged {
            accepted: false,
            not_yet_due: not_yet_due(pending.iter().map(|entry| &entry.message), now),
        };
        let was_paused = self.txn.read(&paused_key, |_| ())?.is_some();
        if was_paused {
            if pending.len() < MESSAGES_LOW_WATER {
                self.txn.remove(&paused_key)?;
                self.written.keys += 1;
            } else {
                if !incoming.is_empty() {
                    tracing::warn!(
                        host = self.host,
                        tool,
                        pending = pending.len(),
                        incoming = incoming.len(),
                        low_water = MESSAGES_LOW_WATER,
                        "Analytics message outbox paused above low-water mark; carrying on with hours only"
                    );
                }
                if let Some(plan) = &mut self.plan {
                    plan.message_cursors = MessageCursors::Backpressured;
                }
                return Ok(held);
            }
        }
        if pending.len() >= MAX_MESSAGES {
            self.txn.insert(&paused_key, b"1")?;
            self.written.keys += 1;
            self.written.bytes += 1;
            if !incoming.is_empty() {
                tracing::warn!(
                    host = self.host,
                    tool,
                    pending = pending.len(),
                    incoming = incoming.len(),
                    cap = MAX_MESSAGES,
                    "Analytics message outbox full; applying back-pressure and keeping old message cursors"
                );
            }
            if let Some(plan) = &mut self.plan {
                plan.message_cursors = MessageCursors::Backpressured;
            }
            return Ok(held);
        }
        if incoming.is_empty() {
            return Ok(Staged {
                accepted: true,
                ..held
            });
        }
        let messages = OrderedMessages::merge(&pending, incoming);
        if messages.len() > MAX_MESSAGES {
            self.txn.insert(&paused_key, b"1")?;
            self.written.keys += 1;
            self.written.bytes += 1;
            tracing::warn!(
                host = self.host,
                tool,
                pending = pending.len(),
                incoming = incoming.len(),
                merged = messages.len(),
                cap = MAX_MESSAGES,
                "Analytics message outbox would exceed cap; applying back-pressure and keeping old message cursors"
            );
            if let Some(plan) = &mut self.plan {
                plan.message_cursors = MessageCursors::Backpressured;
            }
            return Ok(held);
        }
        let size = if tool == "grok" && messages.len() >= GROK_DIRECT_JSON_ROWS {
            let messages = CompactMessages { ordered: &messages };
            let (size, _) = measure_json(&messages, false)?;
            self.txn.insert_json(&key, size, &messages)?;
            size
        } else {
            let bytes = serde_json::to_vec(&messages)?;
            self.txn.insert(&key, &bytes)?;
            bytes.len()
        };
        self.written.keys += 1;
        self.written.bytes += size;
        if messages.len() >= MAX_MESSAGES {
            self.txn.insert(&paused_key, b"1")?;
            self.written.keys += 1;
            self.written.bytes += 1;
        }
        Ok(Staged {
            accepted: true,
            not_yet_due: not_yet_due(messages.0.iter().map(|(_, _, entry)| entry.message), now),
        })
    }

    pub fn defer_retry_messages(&mut self) {
        if let Some(plan) = &mut self.plan {
            plan.message_cursors = MessageCursors::HoursOnlyRetry;
        }
    }

    /// The kept tool's rows, session rows and identities, once it is written back (again by the
    /// save when it windows that tool).
    pub fn take_kept(&mut self) -> Option<(Vec<ScanRow>, Vec<ScanRow>, Identities)> {
        self.kept.take()
    }

    fn buckets(&self, kind: &str) -> Vec<u32> {
        match self.tools.get(kind) {
            Some(tool) => tool.parts.iter().map(|(bucket, _)| *bucket).collect(),
            None => self
                .checkpoint
                .saved
                .listed
                .iter()
                .filter(|(listed, _)| listed == kind)
                .map(|(_, bucket)| *bucket)
                .collect(),
        }
    }

    fn part<T>(&mut self, key: &str, read: impl FnOnce(&[u8]) -> Result<T>) -> Result<T> {
        let first = !self.verified.contains(key);
        let seen = &mut self.checkpoint.seen;
        let out = self.txn.read(key, |bytes| -> Result<_> {
            let sum = if first {
                Some(Checkpoint::note(seen, key, bytes)?)
            } else {
                None
            };
            Ok((sum, read(bytes)?))
        })?;
        let Some(out) = out else {
            return Err(aac_store::error::Error::new(
                "io",
                "Analytics scanner state part missing",
            ));
        };
        let (sum, out) = out?;
        if let Some(sum) = sum {
            self.current.insert(key.to_owned(), sum);
            self.verified.insert(key.to_owned());
        }
        Ok(out)
    }

    fn prior(&mut self, kind: &str, bucket: u32, held: bool) -> Result<Prints> {
        if let Some(loose) = &mut self.loose {
            return Ok(loose.get(&bucket).cloned().unwrap_or_default());
        }
        if !held {
            return Ok(Prints::default());
        }
        let key = part_key(self.host, kind, bucket);
        let (prints, _) = with_interner(Interner::default(), || {
            self.part(&key, |bytes| PartPrints::read(kind, bytes))
        });
        prints
    }

    pub fn tool(&mut self, kind: &str) -> Result<Cache> {
        let mut rows = Vec::new();
        let mut srows = Vec::new();
        self.loose = None;
        self.plan = None;
        self.active = ActiveTool::default();
        if !self.tools.contains_key(kind)
            && let Some(whole) = self.checkpoint.whole.as_mut()
        {
            let prints = whole
                .fingerprints
                .get_mut(kind)
                .map(std::mem::take)
                .unwrap_or_default();
            let mut loose: BTreeMap<u32, Prints> = BTreeMap::new();
            for (key, print) in prints.0 {
                loose.entry(bucket(&key)).or_default().insert(key, print);
            }
            self.loose = Some(loose);
            let split = |rows: &mut Vec<ScanRow>| {
                let (taken, kept): (Vec<_>, Vec<_>) = std::mem::take(rows)
                    .into_iter()
                    .partition(|row| &*row.kind == kind);
                *rows = kept;
                taken
            };
            rows = split(&mut whole.rows);
            srows = split(&mut whole.srows);
        } else {
            let saved_cutoff = self.checkpoint.saved_settled_before.get(kind).copied();
            let old_cutoff = saved_cutoff.unwrap_or(0);
            let new_cutoff = self
                .checkpoint
                .settled_before
                .get(kind)
                .copied()
                .unwrap_or(0);
            if new_cutoff < old_cutoff {
                self.active.repack_needed = true;
            }
            let mut strings = std::mem::take(&mut self.checkpoint.strings);
            let mut result = Ok(());
            for bucket in self.buckets(kind) {
                let key = part_key(self.host, kind, bucket);
                let (part, held) = with_interner(std::mem::take(&mut strings), || {
                    self.part(&key, |bytes| {
                        let part = serde_json::from_slice::<PartRows<'_>>(bytes)?;
                        let needs_repack = (kind == COST_BASIS_KIND && !part.cost_basis_kept)
                            || (saved_cutoff.is_none() && part.settled_packed.is_some())
                            || (new_cutoff > old_cutoff
                                && part.fingerprints.is_some_and(|raw| {
                                    has_newly_settled(raw.get().as_bytes(), new_cutoff as i64)
                                }));
                        Ok((part.rows, part.srows, needs_repack))
                    })
                });
                strings = held;
                match part {
                    Ok((part_rows, part_srows, needs_repack)) => {
                        if needs_repack {
                            self.active.repack_needed = true;
                        }
                        rows.extend(part_rows);
                        srows.extend(part_srows);
                    }
                    Err(error) => {
                        result = Err(error);
                        break;
                    }
                }
            }
            self.checkpoint.strings = strings;
            result?;
        }
        rows.shrink_to_fit();
        srows.shrink_to_fit();
        let mut cache = Cache {
            rows,
            srows,
            states: std::mem::take(&mut self.checkpoint.states),
            strings: std::mem::take(&mut self.checkpoint.strings),
            ..Cache::default()
        };
        self.loaded = self.windowed;
        if self.windowed {
            let before = (cache.rows.len(), cache.srows.len());
            cache.window(self.cutoff);
            if (cache.rows.len(), cache.srows.len()) != before {
                self.active.rows_mutated = true;
            }
        }
        Ok(cache)
    }

    pub fn expand_unlisted(&mut self, kind: &str, answer: &mut Answer) -> Result<()> {
        if self.loose.is_none() && self.keep != Some(kind) && self.checkpoint.saved.header.is_some()
        {
            let no_fresh = answer
                .kinds
                .as_ref()
                .and_then(|kinds| kinds.get(kind))
                .is_some_and(|read| {
                    read.meta.get("confirmedUnlisted") == Some(&Value::Bool(true))
                        && read
                            .meta
                            .get("gone")
                            .is_none_or(|value| value.as_array().is_some_and(Vec::is_empty))
                        && read
                            .fingerprints
                            .as_ref()
                            .is_none_or(|prints| prints.is_empty())
                        && read.replaced.is_empty()
                });
            if no_fresh && scan_ledger::take_unlisted(answer, kind).is_some() {
                if let Some(read) = answer.kinds.as_mut().and_then(|kinds| kinds.get_mut(kind)) {
                    read.fingerprints.get_or_insert_with(Prints::default);
                }
                self.active.unlisted_only = true;
                return Ok(());
            }
        }
        let mut buckets: Vec<u32> = self.buckets(kind);
        if let Some(loose) = &self.loose {
            buckets.extend(loose.keys().copied());
        }
        buckets.sort_unstable();
        buckets.dedup();
        scan_ledger::expand_unlisted(answer, kind, |visit| {
            for bucket in &buckets {
                for (key, print) in self.prior(kind, *bucket, true)?.iter() {
                    visit(key, print);
                }
            }
            Ok(())
        })
    }

    fn all_held_objects_cover_rows(
        &mut self,
        kind: &str,
        cache: &Cache,
        sorted_held: &[u32],
    ) -> Result<bool> {
        let mut missing_rows: HashSet<&str> = cache
            .rows
            .iter()
            .chain(&cache.srows)
            .filter(|row| &*row.kind == kind)
            .map(|row| &*row.file)
            .collect();
        for &bucket in sorted_held {
            let key = part_key(self.host, kind, bucket);
            if !self.part(&key, |bytes| {
                PartPrints::check_objects(kind, bytes, &mut missing_rows)
            })? {
                return Ok(false);
            }
        }
        Ok(missing_rows.is_empty())
    }

    fn expand_held_into_buckets(
        &mut self,
        kind: &str,
        sorted_held: &[u32],
        by_bucket: &mut BTreeMap<u32, Vec<(Arc<str>, Print)>>,
    ) -> Result<()> {
        for &bucket in sorted_held {
            let prior = self.prior(kind, bucket, true)?;
            let expanded: Vec<(Arc<str>, Print)> = prior
                .iter()
                .filter(|(_, print)| print.is_object())
                .map(|(key, _)| (Arc::clone(key), Print::settled_confirmed()))
                .collect();
            if !expanded.is_empty() {
                by_bucket.entry(bucket).or_default().extend(expanded);
            }
        }
        Ok(())
    }

    fn window_and_fold(
        &mut self,
        cache: &mut Cache,
        retain: impl Fn(&ScanRow) -> bool,
        rows: Vec<ScanRow>,
        srows: Vec<ScanRow>,
    ) {
        let added = !rows.is_empty() || !srows.is_empty();
        let mut window = Window::new(self.cutoff);
        cache.windowed = true;
        let (kept_rows, kept_srows, dropped) = window.filter(
            std::mem::take(&mut cache.rows),
            std::mem::take(&mut cache.srows),
            rows,
            srows,
            &retain,
        );
        cache.rows = kept_rows;
        cache.srows = kept_srows;
        if added || dropped {
            self.active.rows_mutated = true;
            fold(&mut cache.rows, false);
            fold(&mut cache.srows, true);
            cache.order_rows();
        }
    }

    fn measure_tool_parts(&mut self, kind: &str, buckets: &[u32]) -> Result<ToolSize> {
        #[derive(Deserialize)]
        struct PartLimits {
            #[serde(default, rename = "settledPacked")]
            settled_packed: Option<String>,
        }
        let mut size = ToolSize::default();
        for &bucket in buckets {
            let key = part_key(self.host, kind, bucket);
            let (count, part_bytes, part_settled) = with_interner(Interner::default(), || {
                self.part(&key, |raw| {
                    let count = PartPrints::read(kind, raw)?.len();
                    let packed_len = serde_json::from_slice::<PartLimits>(raw)?
                        .settled_packed
                        .as_deref()
                        .map_or(0, json_len);
                    Ok((count, raw.len().saturating_sub(packed_len), packed_len))
                })
            })
            .0?;
            size.prints += count;
            size.bytes += part_bytes;
            size.settled_bytes += part_settled;
        }
        Ok(size)
    }

    pub fn apply(
        &mut self,
        kind: &str,
        cache: &mut Cache,
        answer: &mut Answer,
        mut complete: bool,
    ) -> Result<bool> {
        let unlisted_only = std::mem::take(&mut self.active.unlisted_only);
        let sends_tombstones = answer.reader["tombstones"] == true;
        let state = answer.read(kind);
        let truncated = answer.truncated.clone();
        if is_unusable_read(kind, state, &truncated) {
            return Ok(false);
        }
        let Some(read) = answer.kinds.as_mut().and_then(|kinds| kinds.get_mut(kind)) else {
            return Ok(false);
        };
        let Some(fresh) = read.fingerprints.take() else {
            return Ok(false);
        };
        let metadata = read.meta.clone();
        let state = &metadata;
        let message_only = state["messagePageOnly"] == true;
        if message_only {
            complete = false;
        }
        let snapshot = CursorSnapshot::of(kind, state, &truncated);
        let mut replace: HashSet<Arc<str>> = read
            .replaced
            .iter()
            .filter(|_| snapshot.replaced_counts(kind, state))
            .map(|file| Arc::from(file.as_str()))
            .collect();
        let mut by_bucket: BTreeMap<u32, Vec<(Arc<str>, Print)>> = BTreeMap::new();
        for (key, print) in fresh.0 {
            by_bucket
                .entry(bucket(&key))
                .or_default()
                .push((key, print));
        }
        let mut held: HashSet<u32> = self.buckets(kind).into_iter().collect();
        if let Some(loose) = &self.loose {
            held.extend(loose.keys().copied());
        }
        if unlisted_only {
            let mut sorted_held: Vec<u32> = held.iter().copied().collect();
            sorted_held.sort_unstable();
            if !message_only
                && snapshot == CursorSnapshot::Legacy
                && self.all_held_objects_cover_rows(kind, cache, &sorted_held)?
            {
                let _ = answer.take_rows(kind, |_| false);
                self.window_and_fold(cache, |_| true, Vec::new(), Vec::new());
                cache.strings.prune();
                cache.states.insert(kind.to_owned(), metadata);
                self.plan = Some(Plan {
                    fresh: BTreeMap::new(),
                    accepted: HashSet::new(),
                    replace: HashSet::new(),
                    rejected: HashSet::new(),
                    enumerated: false,
                    snapshot,
                    message_cursors: MessageCursors::Accept,
                    dropped_prior: false,
                    carried: HashSet::new(),
                });
                return Ok(complete);
            }
            self.expand_held_into_buckets(kind, &sorted_held, &mut by_bucket)?;
        }
        if snapshot == CursorSnapshot::Delta {
            for bucket in held.iter().filter(|bucket| !by_bucket.contains_key(bucket)) {
                let prior = self.prior(kind, *bucket, true)?;
                if has_live_unpresented(prior.iter(), |_| false) {
                    return Ok(false);
                }
            }
        }
        let mut unpresented = false;
        let mut accepted: HashSet<Arc<str>> = HashSet::new();
        let mut rejected: HashSet<Arc<str>> = HashSet::new();
        let mut whole: HashSet<Arc<str>> = HashSet::new();
        let mut kept: HashSet<Arc<str>> = HashSet::new();
        let mut carried: HashSet<Arc<str>> = HashSet::new();
        if !sends_tombstones {
            for bucket in &held {
                let fresh: HashSet<&Arc<str>> = by_bucket
                    .get(bucket)
                    .map(|entries| entries.iter().map(|(key, _)| key).collect())
                    .unwrap_or_default();
                for (key, print) in self.prior(kind, *bucket, true)?.0 {
                    if carries_tombstone(sends_tombstones, fresh.contains(&key), &print) {
                        carried.insert(key);
                    }
                }
            }
        }
        let mut dropped_prior = false;
        for (bucket, entries) in &by_bucket {
            let prior = self.prior(kind, *bucket, held.contains(bucket))?;
            for (key, print) in entries {
                match outcome(print, prior.get(key), snapshot) {
                    Outcome::Settled { .. } => {
                        kept.insert(Arc::clone(key));
                    }
                    Outcome::Unsaved => complete = false,
                    Outcome::Rejected => {
                        replace.remove(key);
                        rejected.insert(Arc::clone(key));
                        complete = false;
                    }
                    Outcome::Accepted {
                        cursor,
                        changed,
                        whole: read_whole,
                    } => {
                        if cursor {
                            replace.remove(key);
                        }
                        if changed {
                            replace.insert(Arc::clone(key));
                        }
                        if read_whole {
                            whole.insert(Arc::clone(key));
                        }
                        accepted.insert(Arc::clone(key));
                        kept.insert(Arc::clone(key));
                    }
                }
            }
            if kind == "cursor"
                && prior
                    .keys()
                    .any(|key| !kept.contains(key) && !carried.contains(key))
            {
                dropped_prior = true;
            }
            unpresented |= has_live_unpresented(prior.iter(), |key| kept.contains(key));
        }
        if snapshot == CursorSnapshot::Delta && (!rejected.is_empty() || unpresented) {
            return Ok(false);
        }
        let enumerated = snapshot != CursorSnapshot::Legacy || complete;
        if kind == "cursor" && enumerated && !dropped_prior {
            for bucket in &held {
                if !by_bucket.contains_key(bucket)
                    && self
                        .prior(kind, *bucket, true)?
                        .keys()
                        .any(|key| !carried.contains(key))
                {
                    dropped_prior = true;
                    break;
                }
            }
        }
        let dropped_prior = enumerated && dropped_prior;
        if !enumerated {
            carried.clear();
        }
        kept.extend(carried.iter().cloned());
        let (rows, srows) = answer.take_rows(kind, |file| accepted.contains(file));
        let mut replace_rows = replace.clone();
        for row in rows.iter().chain(&srows) {
            if whole.contains(&row.file) {
                replace_rows.insert(Arc::clone(&row.file));
            }
        }
        let retain = |row: &ScanRow| {
            message_only
                || &*row.kind != kind
                || !replace_rows.contains(&row.file) && (!enumerated || kept.contains(&row.file))
        };
        self.window_and_fold(cache, retain, rows, srows);
        cache.strings.prune();
        cache.states.insert(kind.to_owned(), metadata);
        self.plan = Some(Plan {
            fresh: by_bucket,
            accepted,
            replace,
            rejected,
            enumerated,
            snapshot,
            message_cursors: MessageCursors::Accept,
            dropped_prior,
            carried,
        });
        Ok(complete)
    }

    pub fn put(&mut self, kind: &str, mut cache: Cache) -> Result<()> {
        let windowed = cache.windowed || self.loaded;
        if cache.windowed {
            self.windowed = true;
            if !self.checkpoint.kinds.iter().any(|held| held == kind) {
                self.checkpoint.kinds.push(kind.to_owned());
            }
        }
        self.checkpoint.states = std::mem::take(&mut cache.states);
        self.checkpoint.strings = std::mem::take(&mut cache.strings);
        let mut plan = self.plan.take();
        let held: Vec<u32> = match &self.loose {
            Some(loose) => loose.keys().copied().collect(),
            None => self.buckets(kind),
        };
        let keep = self.keep == Some(kind);
        let prints_unchanged = self.loose.is_none()
            && !keep
            && !self.active.repack_needed
            && self.checkpoint.saved.header.is_some()
            && match &plan {
                None => true,
                Some(plan) => {
                    plan.fresh.is_empty()
                        && !plan.enumerated
                        && plan.replace.is_empty()
                        && plan.rejected.is_empty()
                }
            };
        if prints_unchanged
            && !self.active.rows_mutated
            && !held.is_empty()
            && held.iter().all(|bucket| {
                self.current
                    .contains_key(&part_key(self.host, kind, *bucket))
            })
        {
            let mut parts: Vec<(u32, [u8; 32])> = held
                .iter()
                .map(|&bucket| (bucket, self.current[&part_key(self.host, kind, bucket)]))
                .collect();
            parts.sort_by_key(|(bucket, _)| *bucket);
            let prior_size = self.tools.get(kind).and_then(|tool| tool.size);
            self.tools.insert(
                kind.to_owned(),
                ToolParts {
                    parts,
                    rows: cache.rows.len(),
                    srows: cache.srows.len(),
                    size: prior_size,
                },
            );
            self.active = ActiveTool::default();
            match self.done.iter_mut().find(|(done, _)| done == kind) {
                Some(done) => done.1 |= windowed,
                None => self.done.push((kind.to_owned(), windowed)),
            }
            drop(cache);
            self.checkpoint.strings.prune();
            return Ok(());
        }
        let mut rows: BTreeMap<u32, (Vec<&ScanRow>, Vec<&ScanRow>)> = BTreeMap::new();
        for row in &cache.rows {
            rows.entry(bucket(&row.file)).or_default().0.push(row);
        }
        for row in &cache.srows {
            rows.entry(bucket(&row.file)).or_default().1.push(row);
        }
        let mut buckets: std::collections::BTreeSet<u32> = held.iter().copied().collect();
        buckets.extend(rows.keys());
        if let Some(plan) = &plan {
            buckets.extend(plan.fresh.keys());
        }
        let held: HashSet<u32> = held.into_iter().collect();
        let mut identities = Identities::default();
        let mut names = HashMap::new();
        let mut tool_size = ToolSize::default();
        let mut tool_parts = Vec::new();
        let settled_before = self
            .checkpoint
            .settled_before
            .get(kind)
            .copied()
            .unwrap_or(0) as i64;
        for bucket in buckets {
            let mut prior = match self.loose.as_mut() {
                Some(loose) => loose.remove(&bucket).unwrap_or_default(),
                None => self.prior(kind, bucket, held.contains(&bucket))?,
            };
            let prints = match plan.as_mut() {
                None => prior,
                Some(plan) => {
                    let mut prints = Prints::default();
                    for (key, print) in plan.fresh.remove(&bucket).unwrap_or_default() {
                        let saved = match outcome(&print, prior.get(&key), plan.snapshot) {
                            Outcome::Settled { edit } => prior
                                .swap_remove(&key)
                                .map(|saved| with_settled_slot(saved, &print, edit)),
                            Outcome::Unsaved | Outcome::Rejected => None,
                            Outcome::Accepted { .. } => {
                                let saved = plan.snapshot.save(print);
                                let saved = if plan.message_cursors != MessageCursors::Accept {
                                    let mut kept = keep_old_message_cursor(
                                        kind,
                                        saved,
                                        prior.get(&key),
                                        plan.message_cursors,
                                        self.cutoff,
                                    );
                                    let rewind_cursor = kind == "cursor" && plan.dropped_prior && {
                                        let fields = kept.fields();
                                        scan_print::is_true(fields.msg_copies)
                                            && scan_print::text(fields.msg_through).is_some()
                                    };
                                    if rewind_cursor {
                                        let zero = RawValue::from_string("0".into()).expect("zero");
                                        kept = kept.with("msgThrough", &zero).without("msgHead");
                                    }
                                    kept
                                } else {
                                    saved
                                };
                                Some(saved.without_tail_bytes())
                            }
                        };
                        if let Some(saved) = saved {
                            prints.insert(key, saved);
                        }
                    }
                    for (key, old) in prior.0 {
                        if (!plan.enumerated || plan.carried.contains(&key))
                            && !plan.replace.contains(&key)
                            && !plan.rejected.contains(&key)
                        {
                            prints.entry(key).or_insert(old);
                        }
                    }
                    prints
                }
            };
            let (bucket_rows, bucket_srows) = rows.remove(&bucket).unwrap_or_default();
            if prints.is_empty() && bucket_rows.is_empty() && bucket_srows.is_empty() {
                continue;
            }
            if keep {
                identities.add(&prints, &mut names);
            }
            let refs = PartPrintRefs::split(prints.iter().collect(), settled_before);
            tool_size.prints += refs.full.len();
            tool_size.settled += refs.settled;
            let settled_bytes = refs.packed_len();
            tool_size.settled_bytes += settled_bytes;
            let part = PartRef {
                fingerprints: PrintRefs(refs.full),
                settled_packed: refs.packed.as_deref(),
                rows: &bucket_rows,
                srows: &bucket_srows,
                cost_basis_kept: kind == COST_BASIS_KIND,
            };
            let key = part_key(self.host, kind, bucket);
            let direct =
                kind == "grok" && bucket_rows.len() + bucket_srows.len() >= GROK_DIRECT_JSON_ROWS;
            let (size, sum, bytes) = if direct {
                let (size, sum) = measure_json(&part, true)?;
                (size, sum.expect("requested a part digest"), None)
            } else {
                let bytes = serde_json::to_vec(&part)?;
                (bytes.len(), digest(&bytes), Some(bytes))
            };
            tool_size.bytes += size - settled_bytes;
            if self.current.get(&key) != Some(&sum) {
                if let Some(bytes) = bytes {
                    self.txn.insert(&key, &bytes)?;
                } else {
                    self.txn.insert_json(&key, size, &part)?;
                }
                self.written.keys += 1;
                self.written.bytes += size;
                self.current.insert(key, sum);
            }
            tool_parts.push((bucket, sum));
        }
        drop(rows);
        self.loose = None;
        self.active = ActiveTool::default();
        self.tools.insert(
            kind.to_owned(),
            ToolParts {
                parts: tool_parts,
                rows: cache.rows.len(),
                srows: cache.srows.len(),
                size: Some(tool_size),
            },
        );
        match self.done.iter_mut().find(|(done, _)| done == kind) {
            Some(done) => done.1 |= windowed,
            None => self.done.push((kind.to_owned(), windowed)),
        }
        if keep {
            self.kept = Some((
                std::mem::take(&mut cache.rows),
                std::mem::take(&mut cache.srows),
                identities,
            ));
        }
        drop(cache);
        self.checkpoint.strings.prune();
        Ok(())
    }

    fn finish(&mut self) -> Result<(Written, Option<[u8; 32]>)> {
        if self.windowed {
            let behind: Vec<String> = self
                .done
                .iter()
                .filter(|(_, windowed)| !windowed)
                .map(|(kind, _)| kind.clone())
                .collect();
            for kind in behind {
                let cache = self.tool(&kind)?;
                self.put(&kind, cache)?;
            }
        }
        let mut rest: Vec<String> = self.checkpoint.kinds.clone();
        if let Some(whole) = &self.checkpoint.whole {
            for row in whole.rows.iter().chain(&whole.srows) {
                if !rest.iter().any(|kind| **kind == *row.kind) {
                    rest.push(row.kind.to_string());
                }
            }
        }
        rest.retain(|kind| !self.tools.contains_key(kind));
        for kind in rest {
            let cache = self.tool(&kind)?;
            self.put(&kind, cache)?;
        }
        let check_limits = self.checkpoint.whole.is_some()
            || self.checkpoint.limits != LIMITS
            || self.tools.values().any(|tool| tool.size.is_some());
        if check_limits {
            let unmeasured: Vec<(String, Vec<u32>)> = self
                .tools
                .iter()
                .filter(|(_, tool)| tool.size.is_none())
                .map(|(kind, tool)| {
                    (
                        kind.clone(),
                        tool.parts.iter().map(|(bucket, _)| *bucket).collect(),
                    )
                })
                .collect();
            for (kind, buckets) in unmeasured {
                let measured = self.measure_tool_parts(&kind, &buckets)?;
                if let Some(tool) = self.tools.get_mut(&kind) {
                    tool.size = Some(measured);
                }
            }
            let total =
                |count: fn(&ToolParts) -> usize| self.tools.values().map(count).sum::<usize>();
            let limits = self.checkpoint.limits;
            limits.check(
                total(|tool| tool.rows),
                total(|tool| tool.srows),
                total(|tool| tool.size.map_or(0, |s| s.prints + s.settled)),
            )?;
            limits.check_bytes(
                total(|tool| tool.size.map_or(0, |s| s.bytes)),
                total(|tool| tool.size.map_or(0, |s| s.settled_bytes)),
            )?;
        }
        let mut listed = Vec::new();
        let mut parts = HashMap::new();
        for (kind, tool) in &self.tools {
            for (bucket, sum) in &tool.parts {
                listed.push((kind.clone(), *bucket));
                parts.insert(part_key(self.host, kind, *bucket), *sum);
            }
        }
        let mut removed: Vec<&String> = self
            .current
            .keys()
            .filter(|key| !parts.contains_key(*key))
            .collect();
        removed.sort();
        for key in &removed {
            self.txn.remove(key)?;
        }
        self.written.keys += removed.len();
        let header = serde_json::to_vec(&Header {
            revision: 2,
            kinds: self.checkpoint.kinds.clone(),
            parts: listed,
            states: self.checkpoint.states.clone(),
            migrated_from: self.checkpoint.saved.migrated_from.clone(),
            settled_before: self.checkpoint.settled_before.clone(),
        })?;
        let header_sum = digest(&header);
        let mut wrote = None;
        if self.checkpoint.saved.header != Some(header_sum) {
            self.txn.insert(&header_key(self.host), &header)?;
            self.written.keys += 1;
            self.written.bytes += header.len();
            wrote = Some(header_sum);
        }
        if self.written.keys > 0 && wrote.is_none() {
            wrote = self.checkpoint.saved.header;
        }
        Ok((std::mem::take(&mut self.written), wrote))
    }
}

pub(super) fn of_kind<'a>(rows: &'a [ScanRow], kind: &str) -> Vec<&'a ScanRow> {
    rows.iter().filter(|row| &*row.kind == kind).collect()
}

fn limit(what: &str) -> aac_store::error::Error {
    aac_store::error::Error::new("source_limit", what)
}

impl Cache {
    pub fn note_settled(&mut self, settled: &HashMap<String, u64>) {
        merge_settled_before(&mut self.settled_before, settled);
    }

    #[cfg(test)]
    pub fn kind_state(&self, kind: &str) -> Value {
        self.states.get(kind).cloned().unwrap_or_default()
    }

    #[cfg(test)]
    pub fn load(store: &Engine, host: &str) -> Result<Self> {
        match open(store, host)? {
            Opened::Parts(header, sum) => Self::load_parts(store, host, header, sum),
            Opened::Whole(cache) => Ok(cache),
        }
    }

    #[cfg(test)]
    fn load_parts(store: &Engine, host: &str, header: Header, sum: [u8; 32]) -> Result<Self> {
        let mut cache = Cache {
            fingerprints: Fingerprints(
                header
                    .kinds
                    .into_iter()
                    .map(|kind| (kind, Prints::default()))
                    .collect(),
            ),
            states: header.states,
            settled_before: header.settled_before,
            saved: Saved {
                header: Some(sum),
                migrated_from: header.migrated_from,
                listed: header.parts.clone(),
                ..Saved::default()
            },
            ..Cache::default()
        };
        let keys: Vec<String> = header
            .parts
            .iter()
            .map(|(kind, bucket)| part_key(host, kind, *bucket))
            .collect();
        let kinds: HashMap<&str, &str> = keys
            .iter()
            .zip(&header.parts)
            .map(|(key, (kind, _))| (key.as_str(), kind.as_str()))
            .collect();
        let mut strings = std::mem::take(&mut cache.strings);
        analytics_cache::read_each(store, &keys, |key, bytes| {
            let (part, held) = with_interner(std::mem::take(&mut strings), || {
                serde_json::from_slice::<Part>(bytes)
            });
            strings = held;
            let mut part = part?;
            let kind = kinds.get(key).copied().unwrap_or_default();
            merge_settled(&mut part.fingerprints, part.settled_packed.as_deref())?;
            cache
                .fingerprints
                .entry(kind.to_owned())
                .or_default()
                .extend(part.fingerprints.0);
            cache.rows.extend(part.rows);
            cache.srows.extend(part.srows);
            cache.saved.parts.insert(key.to_owned(), digest(bytes));
            Ok(())
        })?;
        cache.strings = strings;
        if cache.saved.parts.len() != keys.len() {
            return Err(aac_store::error::Error::new(
                "io",
                "Analytics scanner state part missing",
            ));
        }
        Ok(cache)
    }

    fn read_legacy(store: &Engine, host: &str, bytes: Option<&[u8]>) -> Result<Self> {
        let saved = bytes
            .map(|bytes| Stored::read(bytes, Interner::default()))
            .transpose()?;
        let mut cache = match saved {
            Some(stored) if stored.revision == Some(1) => return Ok(stored.into_cache()),
            Some(stored) => Some(stored.into_cache()),
            None => None,
        };
        if let Some(legacy) =
            analytics_cache::archived(store, &format!("{REMOTE_ARCHIVE}{host}.json"))?
                .and_then(|bytes| LegacyCache::read(&bytes).ok())
        {
            let rebuilt: HashSet<_> = aac_providers::scanner_kinds()
                .filter(|tool| legacy.rebuilds(tool))
                .collect();
            let scan = cache.get_or_insert(legacy.scan);
            scan.rows.retain(|row| !rebuilt.contains(&*row.kind));
            scan.srows.retain(|row| !rebuilt.contains(&*row.kind));
            for tool in rebuilt {
                scan.fingerprints.shift_remove(tool);
                scan.states.shift_remove(tool);
            }
        }
        Ok(cache.unwrap_or_default())
    }

    /// A checkpoint's bytes as a cache: this version's packed parts, or the raw body an older
    /// version wrote (any revision; a legacy form's version is not checked).
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        if checkpoint_revision(bytes)? == CHECKPOINT_REVISION {
            return Self::decode_packed(bytes);
        }
        Ok(Stored::read(bytes, Interner::default())?.into_cache())
    }

    fn decode_packed(bytes: &[u8]) -> Result<Self> {
        let (body, strings) = with_interner(Interner::default(), || {
            serde_json::from_slice::<PackedCheckpoint>(bytes)
        });
        let mut body = body?;
        let mut cache = Cache {
            settled_before: std::mem::take(&mut body.settled_before),
            states: std::mem::take(&mut body.states),
            strings,
            ..Cache::default()
        };
        for (key, mut part) in body.parts {
            let kind = key.rsplit_once('/').map_or(key.as_str(), |(kind, _)| kind);
            if kind == COST_BASIS_KIND && !part.cost_basis_kept {
                continue;
            }
            merge_settled(&mut part.fingerprints, part.settled_packed.as_deref())?;
            cache
                .fingerprints
                .entry(kind.to_owned())
                .or_default()
                .extend(part.fingerprints.0);
            cache.rows.extend(part.rows);
            cache.srows.extend(part.srows);
        }
        cache.order_rows();
        Ok(cache)
    }

    fn check_rows(&self) -> Result<()> {
        LIMITS.check(self.rows.len(), self.srows.len(), self.fingerprints.count())
    }

    /// The checkpoint as the live scan's parts, all in one body: a part holds one tool's folder
    /// bucket of prints and the rows below it, and a print the settle line has passed is kept
    /// packed. `decode` still reads the raw body an older version wrote.
    pub fn encode(&self) -> Result<Vec<u8>> {
        self.check_rows()?;
        type Group<'a> = (
            Vec<(&'a Arc<str>, &'a Print)>,
            Vec<&'a ScanRow>,
            Vec<&'a ScanRow>,
        );
        let mut groups: BTreeMap<(&str, u32), Group<'_>> = BTreeMap::new();
        for (kind, prints) in self.fingerprints.iter() {
            for (key, print) in prints.iter() {
                groups
                    .entry((kind, bucket(key)))
                    .or_default()
                    .0
                    .push((key, print));
            }
        }
        for row in &self.rows {
            groups
                .entry((&row.kind, bucket(&row.file)))
                .or_default()
                .1
                .push(row);
        }
        for row in &self.srows {
            groups
                .entry((&row.kind, bucket(&row.file)))
                .or_default()
                .2
                .push(row);
        }
        let mut parts = Vec::with_capacity(groups.len());
        let mut settled_bytes = 0;
        for ((kind, slot), (prints, rows, srows)) in groups {
            let cutoff = self.settled_before.get(kind).copied().unwrap_or(0) as i64;
            let PartPrintRefs { full, packed, .. } = PartPrintRefs::split(prints, cutoff);
            settled_bytes += packed.as_ref().map_or(0, |text| json_len(text.as_str()));
            let bytes = serde_json::to_vec(&PartRef {
                fingerprints: PrintRefs(full),
                settled_packed: packed.as_deref(),
                rows: &rows,
                srows: &srows,
                cost_basis_kept: kind == COST_BASIS_KIND,
            })?;
            let text = String::from_utf8(bytes)
                .map_err(|_| aac_store::error::Error::new("io", "Analytics checkpoint text"))?;
            parts.push((format!("{kind}/{slot:02x}"), RawValue::from_string(text)?));
        }
        let bytes = serde_json::to_vec(&PackedBody {
            revision: CHECKPOINT_REVISION,
            parts: PartsOut(parts),
            settled_before: &self.settled_before,
            states: &self.states,
        })?;
        LIMITS.check_bytes(bytes.len().saturating_sub(settled_bytes), settled_bytes)?;
        Ok(bytes)
    }

    /// The body an older version wrote: every print in full, one key. Nothing reads it but the
    /// cases that start an import, a migration or a rollback from such a checkpoint.
    #[cfg(test)]
    pub fn encode_raw(&self) -> Result<Vec<u8>> {
        self.check_rows()?;
        #[derive(Serialize)]
        struct Checkpoint<'a> {
            #[serde(rename = "_nativeRevision")]
            revision: u8,
            fingerprints: &'a Fingerprints,
            rows: &'a [ScanRow],
            srows: &'a [ScanRow],
            states: &'a Map<String, Value>,
        }
        let bytes = serde_json::to_vec(&Checkpoint {
            revision: 1,
            fingerprints: &self.fingerprints,
            rows: &self.rows,
            srows: &self.srows,
            states: &self.states,
        })?;
        LIMITS.check_bytes(bytes.len(), 0)?;
        Ok(bytes)
    }

    #[cfg(test)]
    pub fn save(&mut self, store: &Engine, host: &str) -> Result<Written> {
        LIMITS.check(self.rows.len(), self.srows.len(), 0)?;
        type Group<'a> = (
            Vec<(&'a Arc<str>, &'a Print)>,
            Vec<&'a ScanRow>,
            Vec<&'a ScanRow>,
        );
        let mut groups: BTreeMap<(&str, u32), Group<'_>> = BTreeMap::new();
        for (kind, prints) in self.fingerprints.iter() {
            for (key, print) in prints.iter() {
                groups
                    .entry((kind, bucket(key)))
                    .or_default()
                    .0
                    .push((key, print));
            }
        }
        for row in &self.rows {
            groups
                .entry((&row.kind, bucket(&row.file)))
                .or_default()
                .1
                .push(row);
        }
        for row in &self.srows {
            groups
                .entry((&row.kind, bucket(&row.file)))
                .or_default()
                .2
                .push(row);
        }
        let (mut total, mut full, mut settled, mut settled_total) = (0, 0, 0, 0);
        let mut writes = Vec::new();
        let mut parts = HashMap::new();
        let mut listed = Vec::new();
        for ((kind, bucket), (prints, rows, srows)) in groups {
            let cutoff = self.settled_before.get(kind).copied().unwrap_or(0) as i64;
            let refs = PartPrintRefs::split(prints, cutoff);
            full += refs.full.len();
            settled += refs.settled;
            let settled_bytes = refs.packed_len();
            let bytes = serde_json::to_vec(&PartRef {
                fingerprints: PrintRefs(refs.full),
                settled_packed: refs.packed.as_deref(),
                rows: &rows,
                srows: &srows,
                cost_basis_kept: kind == COST_BASIS_KIND,
            })?;
            total += bytes.len() - settled_bytes;
            settled_total += settled_bytes;
            LIMITS.check(0, 0, full + settled)?;
            LIMITS.check_bytes(total, settled_total)?;
            let key = part_key(host, kind, bucket);
            let sum = digest(&bytes);
            if self.saved.parts.get(&key) != Some(&sum) {
                writes.push((key.clone(), bytes));
            }
            parts.insert(key, sum);
            listed.push((kind.to_owned(), bucket));
        }
        let removed: Vec<String> = self
            .saved
            .parts
            .keys()
            .filter(|key| !parts.contains_key(*key))
            .cloned()
            .collect();
        let header = serde_json::to_vec(&Header {
            revision: 2,
            kinds: self.fingerprints.keys().cloned().collect(),
            parts: listed.clone(),
            states: self.states.clone(),
            migrated_from: self.saved.migrated_from.clone(),
            settled_before: self.settled_before.clone(),
        })?;
        let header_sum = digest(&header);
        if self.saved.header != Some(header_sum) {
            writes.push((header_key(host), header));
        }
        if writes.is_empty() && removed.is_empty() {
            self.saved.listed = listed;
            return Ok(Written::default());
        }
        let written = Written {
            keys: writes.len() + removed.len(),
            bytes: writes.iter().map(|(_, bytes)| bytes.len()).sum(),
        };
        analytics_cache::replace_many(store, &writes, &removed)?;
        self.saved.header = Some(header_sum);
        self.saved.parts = parts;
        self.saved.listed = listed;
        mark_checked(store, host, header_sum);
        Ok(written)
    }

    /// Move one tool's rows out, with the Claude identities of its prints, for a reader that
    /// outlives this cache.
    #[cfg(test)]
    pub fn take_kind(&mut self, kind: &str) -> (Vec<ScanRow>, Vec<ScanRow>, Identities) {
        let split = |rows: &mut Vec<ScanRow>| {
            let (taken, kept) = std::mem::take(rows)
                .into_iter()
                .partition(|row| &*row.kind == kind);
            *rows = kept;
            taken
        };
        let rows = split(&mut self.rows);
        let srows = split(&mut self.srows);
        let prints = self.fingerprints.shift_remove(kind).unwrap_or_default();
        (rows, srows, Identities::of(&prints))
    }

    fn order_rows(&mut self) {
        for rows in [&mut self.rows, &mut self.srows] {
            rows.sort_by_cached_key(|row| (Arc::clone(&row.kind), bucket(&row.file)));
        }
    }

    fn window(&mut self, cutoff: i64) {
        let mut window = Window::new(cutoff);
        let (rows, srows, _) = window.filter(
            std::mem::take(&mut self.rows),
            std::mem::take(&mut self.srows),
            Vec::new(),
            Vec::new(),
            |_| true,
        );
        self.rows = rows;
        self.srows = srows;
        fold(&mut self.rows, false);
        fold(&mut self.srows, true);
        self.order_rows();
    }

    #[cfg(test)]
    pub fn expand_unlisted(&self, kind: &str, answer: &mut Answer) {
        let held = self.fingerprints.get(kind);
        let Ok(()) =
            scan_ledger::expand_unlisted::<std::convert::Infallible>(answer, kind, |visit| {
                for (key, print) in held.into_iter().flat_map(|prints| prints.iter()) {
                    visit(key, print);
                }
                Ok(())
            });
    }

    pub fn apply(
        &mut self,
        kind: &str,
        answer: &mut Answer,
        mut complete: bool,
        cutoff: i64,
    ) -> bool {
        let sends_tombstones = answer.reader["tombstones"] == true;
        let state = answer.read(kind);
        let truncated = answer.truncated.clone();
        if is_unusable_read(kind, state, &truncated) {
            return false;
        }
        let Some(read) = answer.kinds.as_mut().and_then(|kinds| kinds.get_mut(kind)) else {
            return false;
        };
        let Some(fresh) = read.fingerprints.take() else {
            return false;
        };
        let metadata = read.meta.clone();
        let state = &metadata;
        let message_only = state["messagePageOnly"] == true;
        if message_only {
            complete = false;
        }
        let snapshot = CursorSnapshot::of(kind, state, &truncated);
        let mut prior = self
            .fingerprints
            .get_mut(kind)
            .map(std::mem::take)
            .unwrap_or_default();
        let mut replace: HashSet<Arc<str>> = read
            .replaced
            .iter()
            .filter(|_| snapshot.replaced_counts(kind, state))
            .map(|file| Arc::from(file.as_str()))
            .collect();
        let mut accepted: HashSet<Arc<str>> = HashSet::new();
        let mut rejected: HashSet<Arc<str>> = HashSet::new();
        let mut whole: HashSet<Arc<str>> = HashSet::new();
        let mut prints = Prints::default();
        let mut presented: HashSet<Arc<str>> = HashSet::new();
        for (key, print) in fresh.0 {
            if !sends_tombstones {
                presented.insert(Arc::clone(&key));
            }
            match outcome(&print, prior.get(&key), snapshot) {
                Outcome::Settled { edit } => {
                    if let Some(saved) = prior.swap_remove(&key) {
                        prints.insert(key, with_settled_slot(saved, &print, edit));
                    }
                }
                Outcome::Unsaved => complete = false,
                Outcome::Rejected => {
                    replace.remove(&key);
                    rejected.insert(Arc::clone(&key));
                    complete = false;
                }
                Outcome::Accepted {
                    cursor,
                    changed,
                    whole: read_whole,
                } => {
                    if cursor {
                        replace.remove(&key);
                    }
                    if changed {
                        replace.insert(Arc::clone(&key));
                    }
                    if read_whole {
                        whole.insert(Arc::clone(&key));
                    }
                    accepted.insert(Arc::clone(&key));
                    prints.insert(key, snapshot.save(print).without_tail_bytes());
                }
            }
        }
        if snapshot == CursorSnapshot::Delta
            && (!rejected.is_empty()
                || has_live_unpresented(prior.iter(), |key| prints.contains_key(key)))
        {
            self.fingerprints.insert(kind.to_owned(), prior);
            return false;
        }
        let enumerated = snapshot != CursorSnapshot::Legacy || complete;
        for (key, old) in prior.0 {
            let carried = carries_tombstone(sends_tombstones, presented.contains(&key), &old);
            if (!enumerated || carried) && !replace.contains(&key) && !rejected.contains(&key) {
                prints.entry(key).or_insert(old);
            }
        }
        let (rows, srows) = answer.take_rows(kind, |file| accepted.contains(file));
        for row in rows.iter().chain(&srows) {
            if whole.contains(&row.file) {
                replace.insert(Arc::clone(&row.file));
            }
        }
        let retain = |row: &ScanRow| {
            message_only
                || &*row.kind != kind
                || !replace.contains(&row.file) && (!enumerated || prints.contains_key(&row.file))
        };
        let mut window = Window::new(cutoff);
        self.windowed = true;
        let (kept_rows, kept_srows, _) = window.filter(
            std::mem::take(&mut self.rows),
            std::mem::take(&mut self.srows),
            rows,
            srows,
            retain,
        );
        self.rows = kept_rows;
        self.srows = kept_srows;
        fold(&mut self.rows, false);
        fold(&mut self.srows, true);
        self.order_rows();
        self.fingerprints.insert(kind.to_owned(), prints);
        self.strings.prune();
        self.states.insert(kind.to_owned(), metadata);
        complete
    }
}

#[cfg(test)]
impl Cache {
    /// [`Cache::apply`] of an answer given as a value.
    pub fn apply_value(&mut self, kind: &str, answer: &Value, complete: bool, cutoff: i64) -> bool {
        self.apply(kind, &mut Answer::from_value(answer), complete, cutoff)
    }
}

/// The rows the window keeps: the sessions first (the held ones and the new ones together), then the hours, which
/// stay while they are inside the window or belong to a session that stays.
struct Window {
    cutoff: i64,
    hours: HashMap<Arc<str>, bool>,
}

impl Window {
    fn new(cutoff: i64) -> Self {
        Window {
            cutoff,
            hours: HashMap::new(),
        }
    }

    /// A session stays while its last moment is inside the window.
    fn session(&self, row: &ScanRow) -> bool {
        row.last.is_some_and(|end| end >= self.cutoff)
    }

    /// Whether the hour itself is inside the window.
    fn inside(&mut self, row: &ScanRow) -> bool {
        let Some(hour) = &row.hour else {
            return false;
        };
        if let Some(keep) = self.hours.get(hour) {
            return *keep;
        }
        let keep = aac_views::js::parse_date(&format!("{}:00Z", hour.replace(' ', "T")))
            .ok()
            .flatten()
            .is_some_and(|at| at >= self.cutoff.div_euclid(3_600_000) * 3_600_000);
        self.hours.insert(Arc::clone(hour), keep);
        keep
    }

    /// The rows that stay, and whether any row that was held has left.
    fn filter(
        &mut self,
        rows: Vec<ScanRow>,
        srows: Vec<ScanRow>,
        incoming_rows: Vec<ScanRow>,
        incoming_srows: Vec<ScanRow>,
        retain: impl Fn(&ScanRow) -> bool,
    ) -> (Vec<ScanRow>, Vec<ScanRow>, bool) {
        let held = (rows.len(), srows.len());
        let mut srows: Vec<ScanRow> = srows
            .into_iter()
            .filter(|row| retain(row) && self.session(row))
            .collect();
        let kept_sessions = srows.len();
        srows.extend(incoming_srows.into_iter().filter(|row| self.session(row)));
        let mut staying: HashMap<Arc<str>, HashSet<Arc<str>>> = HashMap::new();
        for row in &srows {
            if let Some(session) = row.session.as_deref().filter(|session| !session.is_empty()) {
                staying
                    .entry(Arc::clone(&row.kind))
                    .or_default()
                    .insert(Arc::from(session));
            }
        }
        let only = aac_store::scan_row::only_session_of_file(srows.iter());
        let keeps = |window: &mut Window, row: &ScanRow| {
            window.inside(row)
                || aac_store::scan_row::session_of_hour(row, &only).is_some_and(|session| {
                    staying
                        .get(&row.kind)
                        .is_some_and(|held| held.contains(session))
                })
        };
        let mut rows: Vec<ScanRow> = rows
            .into_iter()
            .filter(|row| retain(row) && keeps(self, row))
            .collect();
        let kept_hours = rows.len();
        rows.extend(incoming_rows.into_iter().filter(|row| keeps(self, row)));
        let dropped = kept_sessions != held.1 || kept_hours != held.0;
        (rows, srows, dropped)
    }
}

fn fold(rows: &mut Vec<ScanRow>, session: bool) {
    let none: Arc<str> = Arc::from("");
    let mut positions: HashMap<_, usize> = HashMap::new();
    let mut write = 0;
    for read in 0..rows.len() {
        let row = &rows[read];
        let hour = if session { None } else { row.hour.clone() };
        let key = (
            Arc::clone(&row.kind),
            Arc::clone(&row.file),
            Arc::clone(&row.model),
            row.provider.clone().unwrap_or_else(|| Arc::clone(&none)),
            hour,
            row.session.clone(),
            row.cost > 0.0,
            row.cost_basis.clone(),
        );
        match positions.get(&key) {
            Some(&position) => {
                let (kept, rest) = rows.split_at_mut(read);
                let (previous, row) = (&mut kept[position], &rest[0]);
                for (left, right) in previous.tokens.iter_mut().zip(row.tokens) {
                    *left = left.saturating_add(right);
                }
                previous.events = previous.events.saturating_add(row.events);
                previous.cost += row.cost;
                if session {
                    if let (Some(left), Some(right)) = (previous.first, row.first) {
                        previous.first = Some(left.min(right));
                    }
                    if let (Some(left), Some(right)) = (previous.last, row.last) {
                        previous.last = Some(left.max(right));
                    }
                }
            }
            None => {
                positions.insert(key, write);
                rows.swap(write, read);
                write += 1;
            }
        }
    }
    rows.truncate(write);
}

#[cfg(test)]
#[path = "scan_state_oracle.rs"]
mod oracle;

#[cfg(test)]
#[path = "scan_state_cap_tests.rs"]
mod cap_tests;

#[cfg(test)]
#[path = "scan_ledger_tests.rs"]
mod ledger_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_grok_outbox_keeps_present_fields_and_defaults() {
        let entries = [
            StagedMessage {
                message: Message {
                    at: "2026-12-01T10:00:00.000Z".into(),
                    key: "0000000000000001".into(),
                    route: "grok".into(),
                    model_raw: "grok-build".into(),
                    input_tokens: 31,
                    ..Message::default()
                },
                claude_mirror: None,
            },
            StagedMessage {
                message: Message {
                    at: "2026-12-01T11:00:00.000Z".into(),
                    key: "0000000000000002".into(),
                    session_key: Some("0000000000000003".into()),
                    thread: Some("thread".into()),
                    route: "grok".into(),
                    model_raw: "grok-build".into(),
                    effort: Some("high".into()),
                    effort_source: Some("fixture".into()),
                    account_key: Some("account".into()),
                    account_source: Some("fixture".into()),
                    input_tokens: 1,
                    output_tokens: 2,
                    cache_creation_tokens: 3,
                    cache_read_tokens: 4,
                    reasoning_output_tokens: Some(5),
                    logged_cost_usd: Some(0.02),
                    cost_usd: Some(0.03),
                    fallback_cost_usd: Some(0.01),
                },
                claude_mirror: Some("fixture".into()),
            },
        ];
        let ordered = OrderedMessages::merge(&[], &entries);
        let full = serde_json::to_vec(&ordered).expect("encode the existing outbox format");
        let compact = serde_json::to_vec(&CompactMessages { ordered: &ordered })
            .expect("encode the compact Grok outbox");
        assert!(compact.len() < full.len());
        let restored: Vec<StagedMessage> =
            serde_json::from_slice(&compact).expect("restore all staged fields");
        let pending: Vec<Message> =
            serde_json::from_slice(&compact).expect("read the messages without mirror tags");
        assert_eq!(restored.len(), entries.len());
        assert_eq!(pending.len(), entries.len());
        for ((restored, pending), original) in restored.iter().zip(pending).zip(entries) {
            assert_eq!(restored.message, original.message);
            assert_eq!(pending, original.message);
            assert_eq!(restored.claude_mirror, original.claude_mirror);
        }
    }

    #[test]
    fn a_changed_outbox_stops_the_round_before_any_window_and_loses_nothing() {
        let home = tempfile::tempdir().expect("outbox change fixture home");
        let store = fixture_store(home.path());
        for tool in ["grok", "codex"] {
            let key = messages_key("ubuntu", tool);
            let staged = dummy_staged_messages(5);
            let save = |messages: &[StagedMessage]| {
                let bytes = serde_json::to_vec(messages).expect("encode the outbox");
                analytics_cache::put(&store, &key, &bytes).expect("save the outbox");
            };
            save(&staged);
            let mut places = Vec::new();
            let outbox = read_outbox(&store, "ubuntu", tool, |key, at| {
                places.push((key.to_owned(), at.to_owned()));
                Ok(())
            })
            .expect("read the outbox")
            .expect("the outbox exists");
            let whole: Vec<_> = staged.iter().map(|staged| staged.message.clone()).collect();
            let expected: Vec<_> = whole
                .iter()
                .map(|message| (message.key.clone(), message.at.clone()))
                .collect();
            assert_eq!(places, expected);
            for size in 1..=5 {
                let joined: Vec<_> = (0..5)
                    .step_by(size)
                    .flat_map(|start| {
                        outbox
                            .messages(&store, start..(start + size).min(5))
                            .expect("read a window")
                    })
                    .collect();
                assert_eq!(joined, whole);
            }

            let mut changed = staged;
            changed.insert(0, dummy_staged_messages(9).remove(8));
            save(&changed);
            for window in [0..2, 2..5] {
                let refused = outbox.messages(&store, window);
                assert!(refused.is_err_and(|error| error.code == "outbox_changed"));
            }
            acknowledge_messages(&store, "ubuntu", tool, &[0, 1, 2, 3, 4], outbox.receipt)
                .expect("a stale acknowledgment is dropped");
            let left = pending_messages(&store, "ubuntu", tool).expect("read what is left");
            assert_eq!(left.len(), 6);
        }
    }

    #[test]
    fn a_complete_grok_acknowledgment_only_clears_the_observed_outbox() {
        let home = tempfile::tempdir().expect("outbox receipt fixture home");
        let store = fixture_store(home.path());
        let key = messages_key("ubuntu", "grok");
        let previous = b"[]";
        let replacement = br#"[{"key":"1111111111111111"}]"#;
        analytics_cache::put(&store, &key, previous).expect("seed the original outbox");
        let stale = MessageReceipt {
            len: 1,
            digest: digest(previous),
        };
        analytics_cache::put(&store, &key, replacement).expect("save a replacement outbox");
        acknowledge_messages(&store, "ubuntu", "grok", &[0], stale)
            .expect("apply a stale acknowledgment without clearing the replacement");
        assert_eq!(
            analytics_cache::get(&store, &key)
                .expect("read the replacement outbox")
                .as_deref(),
            Some(replacement.as_slice())
        );
        let live = MessageReceipt {
            len: 1,
            digest: digest(replacement),
        };
        acknowledge_messages(&store, "ubuntu", "grok", &[0], live)
            .expect("acknowledge the observed outbox");
        assert!(
            analytics_cache::get(&store, &key)
                .expect("read after clearing the outbox")
                .is_none()
        );
    }

    #[test]
    fn ordered_message_merge_keeps_cache_bytes_and_primary_attribution() {
        let message = |at: &str, tokens, mirror: Option<&str>| StagedMessage {
            message: Message {
                at: at.into(),
                key: "1111111111111111".into(),
                model_raw: "grok-4.6".into(),
                input_tokens: tokens,
                ..Default::default()
            },
            claude_mirror: mirror.map(str::to_owned),
        };
        let morning = "2026-12-06T06:00:00.000Z";
        let later = "2026-12-06T06:01:00.000Z";
        let noon = "2026-12-06T12:00:00.000Z";
        let mut other = message(noon, 9, Some("mirror"));
        other.message.key = "2222222222222222".into();
        let pending = [other.clone(), message(morning, 10, None)];
        let incoming = [
            message(later, 20, Some("mirror")),
            message(later, 30, Some("next")),
        ];
        let ordered = OrderedMessages::merge(&pending, &incoming);
        let expected = serde_json::to_vec(&[message(later, 30, None), other])
            .expect("encode the expected ordered messages");
        assert_eq!(
            serde_json::to_vec(&ordered).expect("encode the merged message order"),
            expected
        );
        assert_eq!(
            measure_json(&ordered, true).expect("measure the encoded messages"),
            (expected.len(), Some(digest(&expected)))
        );
    }
    use serde_json::json;
    use std::io::Write;

    #[test]
    fn a_new_reading_takes_the_place_of_every_waiting_one_with_its_id_in_any_hour() {
        let message = |at: &str, tokens| StagedMessage {
            message: Message {
                at: at.into(),
                key: "1111111111111111".into(),
                input_tokens: tokens,
                ..Default::default()
            },
            claude_mirror: None,
        };
        let (morning, noon, evening) = (
            "2026-12-06T06:00:00.000Z",
            "2026-12-06T12:00:00.000Z",
            "2026-12-06T18:00:00.000Z",
        );
        for read_again in [morning, noon, evening] {
            let pending = [message(evening, 7), message(noon, 8), message(morning, 6)];
            let incoming = [message(read_again, 9)];
            let left: Vec<_> = OrderedMessages::merge(&pending, &incoming)
                .0
                .iter()
                .map(|(_, _, entry)| (entry.message.at.clone(), entry.message.input_tokens))
                .collect();
            assert_eq!(left, [(read_again.to_owned(), 9)]);
        }
    }

    #[test]
    fn zcode_checkpoint_keeps_hourly_sessions_distinct() {
        let answer = json!({
            "kinds": {"zcode": {"state": "ok", "fingerprints": {"file": {"size": 100, "sqliteMinDateMs": 0}}}},
            "rows": [
                {"k": "zcode", "f": "file", "h": "2026-11-10 12:00", "s": "aaaaaaaaaaaaaaaa", "m": "fixture", "i": 100, "n": 1},
                {"k": "zcode", "f": "file", "h": "2026-11-10 12:00", "s": "bbbbbbbbbbbbbbbb", "m": "fixture", "i": 200, "n": 1},
                {"k": "zcode", "f": "file", "h": "2026-11-10 12:00", "s": "", "m": "fixture", "i": 50, "n": 1},
                {"k": "zcode", "f": "file", "h": "2026-11-10 12:00", "s": "aaaaaaaaaaaaaaaa", "m": "fixture", "i": 25, "n": 1}
            ]
        });
        let legacy = json!({
            "kinds": {"zcode": {"state": "ok", "fingerprints": {"file": {"size": 100}}}},
            "rows": [{"k": "zcode", "f": "file", "h": "2026-11-10 12:00", "m": "fixture", "i": 375, "n": 4}]
        });
        let mut cache = Cache::default();
        assert!(cache.apply_value("zcode", &legacy, true, 0));
        assert!(cache.apply_value("zcode", &answer, true, 0));
        let saved = cache.encode().expect("checkpoint");
        let reopened = Cache::decode(&saved).expect("reload checkpoint");
        let rows = reopened
            .rows
            .iter()
            .map(|row| (row.session.as_deref(), row.tokens[0], row.events))
            .collect::<Vec<_>>();
        assert_eq!(
            rows,
            [
                (Some("aaaaaaaaaaaaaaaa"), 125, 2),
                (Some("bbbbbbbbbbbbbbbb"), 200, 1),
                (Some(""), 50, 1),
            ]
        );
    }

    #[test]
    fn the_checkpoint_keeps_an_unstamped_and_a_stamped_zero_of_one_hour_apart() {
        let answer = json!({
            "kinds": {"grok": {"state": "ok", "fingerprints": {"file": {"size": 100}}}},
            "rows": [
                {"k": "grok", "f": "file", "h": "2026-12-04 18:00", "m": "grok-4.6", "i": 5, "c": 0.0, "n": 1},
                {"k": "grok", "f": "file", "h": "2026-12-04 18:00", "m": "grok-4.6", "i": 7, "c": 0.0, "n": 1,
                    "costBasis": "reported"}
            ]
        });
        let mut cache = Cache::default();
        assert!(cache.apply_value("grok", &answer, true, 0));
        let saved = cache.encode().expect("checkpoint");
        let reopened = Cache::decode(&saved).expect("reload checkpoint");
        let rows = reopened
            .rows
            .iter()
            .map(|row| (row.cost_basis.as_deref(), row.tokens[0], row.events))
            .collect::<Vec<_>>();
        assert_eq!(rows, [(None, 5, 1), (Some("reported"), 7, 1)]);
    }

    #[test]
    fn the_checkpoint_keeps_the_scanners_unstamped_and_stamped_zero_rows_of_one_hour_apart() {
        let home = tempfile::tempdir().expect("fixture home");
        let now = aac_store::engine::now_ms() as i64;
        let at = aac_num::ecma::to_iso_string(now - 2 * 3_600_000).expect("turn time");
        let turn = |id: &str, input: u64, ticks: Option<u64>| {
            let mut row = json!({"turnId": id, "endedAt": at, "primaryModelId": "grok-4.6",
                "inputTokens": input, "outputTokens": 0, "totalTokens": input});
            if let Some(ticks) = ticks {
                row["costUsdTicks"] = json!(ticks);
            }
            row
        };
        let folder = home
            .path()
            .join(".grok/agent-host/sessions/78eef469-7f05-41ae-a0c8-8289db557342");
        std::fs::create_dir_all(&folder).expect("session folder");
        std::fs::write(
            folder.join("usage.json"),
            json!({"turns": [turn("t-1", 5, None), turn("t-2", 7, Some(0))]}).to_string(),
        )
        .expect("session usage");
        let env = aac_usage::discover::Env::from([
            (
                "HOME".to_owned(),
                home.path().to_string_lossy().into_owned(),
            ),
            ("PATH".to_owned(), String::new()),
        ]);
        let request =
            json!({"kinds": ["grok"], "minDateMs": now - 31 * 86_400_000, "deadlineMs": 60_000});
        let request =
            aac_usage::protocol::parse_request(request.to_string().as_bytes()).expect("request");
        let answer = aac_usage::protocol::scan(&request, home.path(), &env);
        let mut cache = Cache::default();
        assert!(
            cache.apply_value("grok", &answer, true, 0),
            "{}",
            answer["kinds"]
        );
        let saved = cache.encode().expect("checkpoint");
        let reopened = Cache::decode(&saved).expect("reload checkpoint");
        let classes = |rows: &[ScanRow]| {
            let mut classes = rows
                .iter()
                .map(|row| {
                    (
                        row.cost_basis.as_deref().map(str::to_owned),
                        row.tokens[0],
                        row.events,
                    )
                })
                .collect::<Vec<_>>();
            classes.sort();
            classes
        };
        let expected = [(None, 5, 1), (Some("stamped".to_owned()), 7, 1)];
        assert_eq!(classes(&reopened.rows), expected, "hourly rows");
        assert_eq!(classes(&reopened.srows), expected, "session rows");
    }

    #[test]
    fn analytics_deep_cursor_move_keeps_one_readable_contribution() {
        use aac_store::{collect, report};

        let home = tempfile::tempdir().expect("fixture home");
        let projects = home.path().join(".cursor/projects");
        let db = projects.join("original/sdk-agent-store/a/index.db");
        std::fs::create_dir_all(db.parent().expect("store parent")).expect("store directory");
        let now = aac_store::engine::now_ms() as i64;
        let at = aac_num::ecma::to_iso_string(now - 3_600_000).expect("run time");
        let conn = rusqlite::Connection::open(&db).expect("Cursor database");
        conn.execute_batch(
            "CREATE TABLE runs (run_id TEXT, agent_id TEXT, model TEXT,
            started_at TEXT, finished_at TEXT, usage_json TEXT);",
        )
        .expect("Cursor schema");
        for (id, usage) in [
            (
                "readable",
                r#"{"inputTokens":100,"outputTokens":10,"cacheReadTokens":0,"cacheWriteTokens":0,"totalTokens":110}"#,
            ),
            ("bad", r#"{"outputTokens":7}"#),
        ] {
            conn.execute(
                "INSERT INTO runs VALUES (?, 'fixture-agent', 'grok-4.7', ?, ?, ?)",
                rusqlite::params![id, at, at, usage],
            )
            .expect("fixture run");
        }
        conn.close().expect("close fixture database");

        let mut cache = Cache::default();
        let store = aac_store::ops::open_engine(
            home.path()
                .join("store")
                .to_str()
                .expect("fixture store path"),
            None,
            None,
        )
        .expect("activity store");
        let pricing = super::super::ResolverPricing::new(home.path());
        let env = aac_usage::discover::Env::new();
        for moved in [false, true] {
            if moved {
                std::fs::rename(projects.join("original"), projects.join("moved"))
                    .expect("move project");
            }
            let wire = json!({"kinds":["cursor"],"minDateMs":0,"fingerprints":cache.fingerprints});
            let request = aac_usage::protocol::parse_request(wire.to_string().as_bytes())
                .expect("scan request");
            let answer = aac_usage::protocol::scan(&request, home.path(), &env);
            assert!(!cache.apply_value("cursor", &answer, false, 0));
            assert_eq!(cache.states["cursor"]["unreadableRecords"], 1);
            let worker = collect::worker_from_rows(
                &of_kind(&cache.rows, "cursor"),
                &of_kind(&cache.srows, "cursor"),
                "ubuntu",
                now,
                &pricing,
            );
            super::super::history::commit_report(
                &store,
                report::rows_report(&report::RowsReportArgs {
                    computer: "ubuntu",
                    tool: "cursor",
                    data: &[worker],
                    kind: "backfill",
                    read_at: now,
                    complete: false,
                    unreadable_records: Some(1),
                    cause: None,
                    now,
                }),
            )
            .expect("commit scan report");
            let range = aac_store::ops::call(
                &store,
                "activityRange",
                &json!({"fromMs": now - 7_200_000, "toMs": now}).to_string(),
            )
            .expect("stored usage");
            let input: u64 = range["rows"]
                .as_array()
                .expect("hourly rows")
                .iter()
                .filter_map(|row| row[5].as_u64())
                .sum();
            assert_eq!(input, 100, "one run after moved={moved}: {range}");
        }
        let key = cache.rows[0].file.to_string();
        let inaccessible = json!({
            "truncated": false,
            "kinds":{"cursor":{"state":"ok","partial":true,"unreadableRecords":1,
                "unreadableFolders":1,"fingerprints":{}}},
        });
        assert!(!cache.apply_value("cursor", &inaccessible, false, 0));
        assert!(cache.rows.iter().any(|row| *row.file == *key));
    }

    #[test]
    fn cursor_store_set_applies_deltas_and_replacements_through_both_caches() {
        use rusqlite::{Connection, params};
        use std::fs;

        const USAGE: &str = r#"{"inputTokens":10,"outputTokens":5,"cacheReadTokens":0,
            "cacheWriteTokens":0,"totalTokens":15}"#;
        let home = tempfile::tempdir().expect("fixture home");
        let projects = home.path().join(".cursor/projects");
        let db = |name: &str| {
            let path = projects.join(name).join("sdk-agent-store/a/index.db");
            fs::create_dir_all(path.parent().expect("store parent")).expect("create store");
            path
        };
        let a = db("a");
        let b = db("b");
        let at = aac_num::ecma::to_iso_string(aac_store::engine::now_ms() as i64 - 3_600_000)
            .expect("run time");
        let open = |path: &std::path::Path| Connection::open(path).expect("run store");
        let schema = |conn: &Connection| {
            conn.execute_batch(
                "CREATE TABLE runs (run_id TEXT PRIMARY KEY, agent_id TEXT, model TEXT,
                started_at TEXT, finished_at TEXT, usage_json TEXT);",
            )
            .expect("runs schema");
        };
        let insert = |conn: &Connection, id: usize, model: &str, usage: &str| {
            conn.execute(
                "INSERT INTO runs VALUES (?, 'fixture-agent', ?, ?, ?, ?)",
                params![format!("run-{id}"), model, at, at, usage],
            )
            .expect("run insert");
        };
        let mut writer = open(&a);
        schema(&writer);
        let tx = writer.transaction().expect("fixture transaction");
        for n in 0..4_100 {
            insert(&tx, n, "fixture-original", USAGE);
        }
        tx.commit().expect("fixture commit");
        drop(writer);
        fs::copy(&a, &b).expect("copy database");

        let whole_home = tempfile::tempdir().expect("whole folder");
        let parts_home = tempfile::tempdir().expect("parts folder");
        let whole = fixture_store(whole_home.path());
        let parts = fixture_store(parts_home.path());
        let scan = || {
            let prior = Cache::load(&whole, "fixture").expect("whole cache");
            let request = json!({"kinds":["cursor"],"minDateMs":0,"fingerprints":{
                "_store":{"cursorIncremental":true},
                "cursor":prior.fingerprints.get("cursor"),
            }});
            let request = aac_usage::protocol::parse_request(request.to_string().as_bytes())
                .expect("scanner request");
            aac_usage::protocol::scan(&request, home.path(), &aac_usage::discover::Env::new())
        };
        let events = |answer: &Value| {
            answer["rows"]
                .as_array()
                .expect("rows")
                .iter()
                .map(|row| row["n"].as_u64().expect("events"))
                .sum::<u64>()
        };
        let apply = |answer: &Value, complete: bool, expected: u64, model: &str| {
            let mut cache = Cache::load(&whole, "fixture").expect("whole cache");
            let applied = cache.apply_value("cursor", answer, complete, 0);
            assert_eq!(
                cache.rows.iter().map(|row| row.events).sum::<u64>(),
                expected
            );
            assert!(cache.rows.iter().all(|row| row.model.as_ref() == model));
            cache.save(&whole, "fixture").expect("save whole cache");
            let mut checkpoint = Checkpoint::load(&parts, "fixture").expect("parts checkpoint");
            let changed = checkpoint
                .change(&parts, "fixture", 0, None, |change| {
                    let mut cache = change.tool("cursor")?;
                    let accepted = change.apply(
                        "cursor",
                        &mut cache,
                        &mut Answer::from_value(answer),
                        complete,
                    )?;
                    assert_eq!(accepted, applied);
                    assert_eq!(
                        cache.rows.iter().map(|row| row.events).sum::<u64>(),
                        expected
                    );
                    assert!(cache.rows.iter().all(|row| row.model.as_ref() == model));
                    change.put("cursor", cache)?;
                    Ok(((), true))
                })
                .expect("update checkpoint");
            changed
                .saved
                .expect("checkpoint saved")
                .expect("checkpoint write");
            same_store(&stored(&parts), &stored(&whole));
        };

        let original = scan();
        assert_eq!(events(&original), 4_100);
        apply(&original, true, 4_100, "fixture-original");
        insert(&open(&a), 4_100, "fixture-original", USAGE);
        insert(&open(&b), 4_100, "fixture-original", USAGE);
        insert(&open(&b), 4_101, "fixture-original", USAGE);
        let delta = scan();
        assert_eq!(events(&delta), 2);
        apply(&delta, true, 4_102, "fixture-original");
        apply(&delta, true, 4_102, "fixture-original");
        insert(&open(&a), 4_102, "fixture-original", USAGE);
        let next = scan();
        assert_eq!(events(&next), 1);
        apply(&next, true, 4_103, "fixture-original");
        let quiet = scan();
        assert_eq!(events(&quiet), 0);
        apply(&quiet, true, 4_103, "fixture-original");

        fs::remove_file(&a).expect("remove first copy");
        let remaining = scan();
        assert_eq!(events(&remaining), 4_102);
        apply(&remaining, true, 4_102, "fixture-original");

        fs::copy(&b, &a).expect("restore first copy");
        let copied_again = scan();
        apply(&copied_again, true, 4_102, "fixture-original");
        fs::remove_file(&a).expect("remove cached copy before a partial read");

        let stage = home.path().join("replacement.db");
        let writer = open(&stage);
        schema(&writer);
        insert(&writer, 0, "fixture-replacement", USAGE);
        writer
            .execute_batch("PRAGMA journal_mode=WAL")
            .expect("enable WAL");
        insert(&writer, 1, "fixture-replacement", USAGE);
        let replacement = b.with_extension("replacement");
        fs::copy(&stage, &replacement).expect("copy checkpoint");
        fs::rename(&replacement, &b).expect("replace original store");
        let wal = b.with_file_name("index.db-wal");
        let shm = b.with_file_name("index.db-shm");
        fs::copy(home.path().join("replacement.db-wal"), &wal).expect("copy unread WAL");
        fs::create_dir(&shm).expect("block shared-memory path");
        let blind = scan();
        assert_eq!(blind["kinds"]["cursor"]["walUnread"], true);
        assert_eq!(blind["kinds"]["cursor"]["partial"], true);
        assert_eq!(events(&blind), 1);
        apply(&blind, false, 1, "fixture-replacement");

        fs::remove_dir(&shm).expect("restore shared-memory path");
        fs::copy(home.path().join("replacement.db-shm"), &shm).expect("copy shared memory");
        let recovered = scan();
        assert_eq!(events(&recovered), 2);
        apply(&recovered, true, 2, "fixture-replacement");

        let neighbor = db("c");
        let neighbor_writer = open(&neighbor);
        schema(&neighbor_writer);
        insert(&neighbor_writer, 9, "fixture-neighbor", USAGE);
        drop(neighbor_writer);
        fs::remove_file(&wal).expect("remove fixture WAL");
        fs::remove_file(&shm).expect("remove fixture shared memory");
        fs::write(&b, b"not a Cursor database").expect("damage only the fixture");
        let mixed = scan();
        assert_eq!(mixed["kinds"]["cursor"]["readFailures"], 1);
        assert_eq!(events(&mixed), 1);
        let expect_kept = |cache: &Cache| {
            assert_eq!(cache.rows.iter().map(|row| row.events).sum::<u64>(), 3);
            let mut models: Vec<&str> = cache.rows.iter().map(|row| row.model.as_ref()).collect();
            models.sort_unstable();
            models.dedup();
            assert_eq!(models, ["fixture-neighbor", "fixture-replacement"]);
        };
        let mut cache = Cache::load(&whole, "fixture").expect("whole cache");
        let applied = cache.apply_value("cursor", &mixed, false, 0);
        expect_kept(&cache);
        cache.save(&whole, "fixture").expect("save whole cache");
        let mut checkpoint = Checkpoint::load(&parts, "fixture").expect("parts checkpoint");
        let changed = checkpoint
            .change(&parts, "fixture", 0, None, |change| {
                let mut cache = change.tool("cursor")?;
                let accepted =
                    change.apply("cursor", &mut cache, &mut Answer::from_value(&mixed), false)?;
                assert_eq!(accepted, applied);
                expect_kept(&cache);
                change.put("cursor", cache)?;
                Ok(((), true))
            })
            .expect("update checkpoint");
        changed
            .saved
            .expect("checkpoint saved")
            .expect("checkpoint write");
        same_store(&stored(&parts), &stored(&whole));
    }

    #[test]
    fn scanner_cache_keeps_rows_on_restart_and_adds_or_replaces_per_file() {
        let home = tempfile::tempdir().expect("fixture home");
        let path = home.path().join("store");
        let open = || {
            aac_store::ops::open_engine(&path.to_string_lossy(), None, None)
                .expect("open fixture store")
        };
        let first = json!({"size":100,"mtimeMs":1,"fileIdentity":"9:1","appendState":{}});
        let second =
            json!({"size":150,"mtimeMs":2,"fileIdentity":"9:1","appendState":{},"readFrom":100});
        let replaced = json!({"size":80,"mtimeMs":3,"fileIdentity":"9:2","appendState":{}});
        let answer = |fingerprints: Value, rows: Vec<Value>| {
            json!({
                "kinds":{"codex":{"state":"ok","fingerprints":fingerprints}},"rows":rows,
            })
        };
        let row = |tokens| json!({"k":"codex","f":"file","m":"model","h":"2026-11-03 03:00","i":tokens,"n":1,"c":0});
        let store = open();
        let mut cache = Cache::default();
        assert!(cache.apply_value(
            "codex",
            &answer(json!({"file":first}), vec![row(100)]),
            true,
            0
        ));
        cache.save(&store, "fixture").expect("save scan cache");
        store.close().expect("close fixture store");
        drop(store);
        let store = open();
        cache = Cache::load(&store, "fixture").expect("load scan cache");
        assert!(cache.apply_value(
            "codex",
            &answer(json!({"file":second}), vec![row(50)]),
            true,
            0
        ));
        assert_eq!(cache.rows[0].tokens[0], 150);
        assert_eq!(cache.rows[0].events, 2);
        let prints = cache.fingerprints["codex"].to_value();
        assert!(cache.apply_value("codex", &answer(prints, vec![]), true, 0));
        assert_eq!(cache.rows[0].tokens[0], 150);
        assert!(!cache.apply_value("codex", &answer(json!({}), vec![]), false, 0));
        assert_eq!(cache.rows[0].tokens[0], 150);
        assert!(cache.apply_value(
            "codex",
            &answer(json!({"file":replaced}), vec![row(20)]),
            true,
            0
        ));
        assert_eq!(cache.rows[0].tokens[0], 20);
    }

    fn fixture_store(home: &std::path::Path) -> Engine {
        aac_store::ops::open_engine(&home.join("store").to_string_lossy(), None, None)
            .expect("open fixture store")
    }

    fn files(first: u64, second: Option<u64>) -> Value {
        let (one, two) = two_buckets();
        let mut prints = Map::new();
        let mut rows = Vec::new();
        for (key, size) in [(one, Some(first)), (two, second)] {
            let Some(size) = size else { continue };
            prints.insert(
                key.clone(),
                json!({"size":size,"mtimeMs":size,"fileIdentity":key,"appendState":{}}),
            );
            rows.push(
                json!({"k":"codex","f":key,"m":"model","h":"2026-11-03 03","i":size,"n":1,"c":0}),
            );
        }
        json!({"kinds":{"codex":{"state":"ok","fingerprints":prints}},"rows":rows})
    }

    fn two_files(first: u64, second: u64) -> Value {
        files(first, Some(second))
    }

    fn content(cache: &Cache) -> Value {
        json!({
            "fingerprints": cache.fingerprints.to_value(),
            "rows": cache.rows.iter().map(ScanRow::to_value).collect::<Vec<_>>(),
            "srows": cache.srows.iter().map(ScanRow::to_value).collect::<Vec<_>>(),
            "states": cache.states,
        })
    }

    fn two_buckets() -> (String, String) {
        let one = "file-0".to_owned();
        let two = (1..)
            .map(|n| format!("file-{n}"))
            .find(|key| bucket(key) != bucket(&one))
            .expect("a second bucket");
        (one, two)
    }

    #[test]
    fn an_unchanged_checkpoint_is_not_written_again() {
        let home = tempfile::tempdir().expect("fixture home");
        let store = fixture_store(home.path());
        let mut cache = Cache::default();
        assert!(cache.apply_value("codex", &two_files(5, 7), true, 0));
        assert_eq!(cache.save(&store, "fixture").expect("first save").keys, 3);
        assert_eq!(cache.save(&store, "fixture").expect("same bytes").keys, 0);
        let mut loaded = Cache::load(&store, "fixture").expect("load");
        assert_eq!(content(&loaded), content(&cache));
        assert!(loaded.apply_value("codex", &two_files(5, 7), true, 0));
        assert_eq!(loaded.save(&store, "fixture").expect("unchanged").keys, 0);
        let mut stored = Cache::load(&store, "fixture").expect("reload");
        assert!(stored.apply_value("codex", &two_files(5, 9), true, 0));
        assert_eq!(stored.save(&store, "fixture").expect("changed").keys, 1);
        let reloaded = Cache::load(&store, "fixture").expect("load change");
        let mut tokens: Vec<u64> = reloaded.rows.iter().map(|row| row.tokens[0]).collect();
        tokens.sort_unstable();
        assert_eq!(tokens, [5, 9]);
        assert_eq!(content(&reloaded), content(&stored));
        let (one, _) = two_buckets();
        let mut fewer = Cache::load(&store, "fixture").expect("reload");
        assert!(fewer.apply_value("codex", &files(5, None), true, 0));
        assert_eq!(fewer.save(&store, "fixture").expect("removed").keys, 2);
        let left = Cache::load(&store, "fixture").expect("load fewer");
        let keys: Vec<String> = left.fingerprints["codex"]
            .keys()
            .map(|k| k.to_string())
            .collect();
        assert_eq!(keys, [one]);
        assert_eq!(left.rows.len(), 1);
    }

    #[test]
    fn a_single_document_checkpoint_migrates_to_parts_and_stays_for_a_rollback() {
        let home = tempfile::tempdir().expect("fixture home");
        let store = fixture_store(home.path());
        let mut old = Cache::default();
        assert!(old.apply_value("codex", &two_files(5, 7), true, 0));
        let document = old.encode_raw().expect("revision 1 document");
        analytics_cache::put(&store, &legacy_key("fixture"), &document).expect("old build save");

        forget_checked();
        let mut migrated = Cache::load(&store, "fixture").expect("migrate");
        assert_eq!(migrated.encode_raw().expect("encode"), document);
        assert_eq!(migrated.save(&store, "fixture").expect("parts").keys, 3);
        assert_eq!(
            analytics_cache::get(&store, &legacy_key("fixture")).expect("kept"),
            Some(document.clone())
        );
        let header: Header = serde_json::from_slice(
            &analytics_cache::get(&store, &header_key("fixture"))
                .expect("header")
                .expect("saved header"),
        )
        .expect("header json");
        assert_eq!(header.revision, 2);
        assert_eq!(header.migrated_from, Some(hex(&digest(&document))));

        let mut newer = Cache::load(&store, "fixture").expect("parts");
        assert!(newer.apply_value("codex", &two_files(5, 9), true, 0));
        assert_eq!(newer.save(&store, "fixture").expect("one part").keys, 1);
        forget_checked();
        let restarted = Cache::load(&store, "fixture").expect("restart");
        assert_eq!(content(&restarted), content(&newer));

        let mut rolled_back = Cache::decode(&document).expect("old build load");
        assert!(rolled_back.apply_value("codex", &two_files(6, 11), true, 0));
        let rolled_document = rolled_back.encode_raw().expect("old build encode");
        analytics_cache::put(&store, &legacy_key("fixture"), &rolled_document)
            .expect("old build save");

        forget_checked();
        let mut forward = Cache::load(&store, "fixture").expect("roll forward");
        assert_eq!(forward.encode_raw().expect("encode"), rolled_document);
        assert_eq!(forward.save(&store, "fixture").expect("rewrite").keys, 3);
        forget_checked();
        let again = Cache::load(&store, "fixture").expect("after roll forward");
        assert_eq!(content(&again), content(&rolled_back));
    }

    #[test]
    fn rows_keep_one_order_across_save_and_load() {
        let home = tempfile::tempdir().expect("fixture home");
        let store = fixture_store(home.path());
        let mut cache = Cache::default();
        let prints: Map<String, Value> = (0..40)
            .map(|n| (format!("f{n}"), json!({"size":n,"mtimeMs":n})))
            .collect();
        let rows: Vec<Value> = (0..40)
            .flat_map(|n| {
                ["omp", "codex"].map(|kind| {
                    json!({"k":kind,"f":format!("f{n}"),"m":"m",
                    "h":"2026-11-03 03","i":n,"n":1,"c":0.1})
                })
            })
            .collect();
        for kind in ["omp", "codex"] {
            let answer = json!({"kinds":{(kind):{"state":"ok","fingerprints":prints}},
                "rows":rows});
            assert!(cache.apply_value(kind, &answer, true, 0));
        }
        cache.save(&store, "fixture").expect("save");
        let loaded = Cache::load(&store, "fixture").expect("load");
        assert_eq!(loaded.rows, cache.rows);
    }

    #[test]
    fn analytics_split_request_keeps_settled_fingerprints_and_cached_usage() {
        let kinds = ["codex".to_owned(), "claude".to_owned()];
        let print = json!({
            "pathKey":"settled-path", "size":100, "mtimeMs":1, "newestUsageMs":1,
            "fileIdentity":"9:1", "head":"first", "tail":"last", "appendState":{"model":"fixture"},
        });
        let fingerprints = Fingerprints::from_value(&json!({
            "codex":{"settled":print,"too-large-active":{"extra":"a".repeat(REQUEST_BYTES)}},
        }));
        let args = super::super::scan_request(&kinds, 0, json!({}), false, None, false);
        let batches = requests(
            args,
            &kinds,
            &fingerprints,
            &[("codex".into(), 2)].into_iter().collect(),
            600_000,
        );
        assert_eq!(batches.len(), 2);
        let args = batches[0].1.as_ref().expect("codex arguments").value();
        assert_eq!(args["fingerprints"]["codex"], json!({}));
        let request = aac_usage::protocol::parse_request(args.to_string().as_bytes())
            .expect("decode the split scanner frame");
        assert!(request.fingerprints.is_empty());
        assert_eq!(
            request.prior_print_json("codex", "settled").as_ref(),
            Some(&print)
        );

        let mut cache = Cache {
            fingerprints,
            rows: vec![
                serde_json::from_value(
                    json!({"k":"codex","f":"settled","m":"fixture","h":"2026-11-03 03:00","i":100}),
                )
                .expect("fixture row"),
            ],
            ..Cache::default()
        };
        let confirmed = json!({"kinds":{"codex":{"state":"ok","settledPacked":true,
            "fingerprints":{"settled":{"settledConfirmed":true,"settledCheckedSlot":1}}
        }}});
        assert!(cache.apply_value("codex", &confirmed, true, 0));
        assert_eq!(cache.rows[0].tokens[0], 100);
        let saved = cache.fingerprints["codex"]["settled"].to_value();
        assert_eq!(saved["appendState"], print["appendState"]);
        assert_eq!(saved["settledCheckedSlot"], 1);
    }

    #[test]
    fn analytics_deadline_slices_reach_rollout_tail_with_full_read_totals() {
        let home = tempfile::tempdir().expect("fixture home");
        let store_dir = home.path().join("store");
        let store = aac_store::ops::open_engine(&store_dir.to_string_lossy(), None, None)
            .expect("open fixture store");
        let path = home.path().join(".codex/sessions/2026/11/15/rollout-2026-11-15T13-00-00-4a16b43d-60b9-4aab-bbf0-2908136b7bde.jsonl");
        std::fs::create_dir_all(path.parent().expect("fixture parent"))
            .expect("create fixture directory");
        let mut file = std::fs::File::create(path).expect("create fixture rollout");
        writeln!(file, "{}", json!({"type":"session_meta","payload":{"id":"long-fixture","originator":"codex_cli_rs","cli_version":"1"}})).expect("write fixture record");
        writeln!(
            file,
            "{}",
            json!({"type":"turn_context","payload":{"model":"gpt-6.1-sol"}})
        )
        .expect("write fixture record");
        let filler = "a".repeat(4096);
        let n = 600;
        for index in 1..=n {
            writeln!(
                file,
                "{}",
                json!({"type":"response_item","payload":{"type":"message","content":filler}})
            )
            .expect("write fixture record");
            let at = if index == n {
                "2026-11-15T14:00:00Z"
            } else {
                "2026-11-15T13:00:00Z"
            };
            writeln!(file, "{}", json!({"timestamp":at,"type":"event_msg","payload":{
                "type":"token_count","info":{"total_token_usage":{"input_tokens":100*index,"output_tokens":index}}
            }})).expect("write fixture record");
        }
        drop(file);
        let kinds = ["codex".to_owned()];
        let scan = |cache: &Cache, line_budget: Option<u64>| {
            let args = super::super::scan_request(&kinds, 0, json!({}), false, None, false);
            let [(batch, request)] =
                requests(args, &kinds, &cache.fingerprints, &HashMap::new(), 0)
                    .try_into()
                    .expect("one scanner request");
            let mut request = aac_usage::protocol::parse_request(
                request.expect("writer arguments").to_string().as_bytes(),
            )
            .expect("parse writer request");
            request.line_budget = line_budget;
            let answer = aac_usage::protocol::scan(
                &request,
                home.path(),
                &aac_usage::discover::Env::default(),
            );
            assert!(super::super::valid_scan_answer(
                &Answer::from_value(&answer),
                &batch
            ));
            answer
        };
        let mut full = Cache::default();
        let full_scan = scan(&full, None);
        assert!(full.apply_value("codex", &full_scan, true, 0));
        assert_eq!(full.rows.len(), 2);

        let mut last_cursor = 0;
        for pass in 1..30 {
            let mut sliced = Cache::load(&store, "fixture").expect("load scan cache");
            let answer = scan(&sliced, Some(79));
            let print = answer["kinds"]["codex"]["fingerprints"]
                .as_object()
                .expect("scanner fingerprints")
                .values()
                .next()
                .expect("rollout fingerprint");
            if let Some(cursor) = print["readThrough"].as_u64() {
                assert!(cursor > last_cursor, "pass {pass} returned an old cursor");
                last_cursor = cursor;
            }
            let readable =
                super::super::has_readable_records(&Answer::from_value(&answer), &sliced, "codex");
            let complete =
                super::super::scan_state(&Answer::from_value(&answer), "codex", readable).0 == "ok";
            assert_eq!(sliced.apply_value("codex", &answer, complete, 0), complete);
            sliced.save(&store, "fixture").expect("save sliced cache");
            if complete {
                assert!(pass > 10);
                assert_eq!(sliced.rows, full.rows);
                assert_eq!(sliced.srows, full.srows);
                assert_eq!(sliced.srows[0].events, n);
                return;
            }
        }
        panic!("the writer never reached the tail of the rollout");
    }

    #[test]
    fn analytics_settled_scan_reports_current_complete_coverage() {
        use crate::analytics_writers::{ResolverPricing, report, scan_source_state, source_state};
        use std::time::{Duration, UNIX_EPOCH};
        const DAY: i64 = 86_400_000;
        let now: i64 = 1_795_212_000_000;
        let used: i64 = 1_794_657_600_000;
        let home = tempfile::tempdir().expect("fixture home");
        let path = home.path().join(
            ".codex/sessions/2026/11/14/rollout-2026-11-14T12-00-00-3e43c7f5-744b-4790-9d0b-06042ecf0a20.jsonl",
        );
        std::fs::create_dir_all(path.parent().expect("fixture parent")).expect("fixture folder");
        let mut file = std::fs::File::create(&path).expect("fixture rollout");
        for line in [
            json!({"type":"session_meta","payload":{"id":"quiet","model_provider":"openai"}}),
            json!({"type":"turn_context","payload":{"model":"gpt-6.1-sol"}}),
            json!({"timestamp":"2026-11-14T12:00:00Z","type":"event_msg","payload":{
                "type":"token_count","info":{"total_token_usage":{"input_tokens":100,"output_tokens":1}}}}),
        ] {
            writeln!(file, "{line}").expect("fixture record");
        }
        file.set_modified(UNIX_EPOCH + Duration::from_millis((now - 5 * DAY) as u64))
            .expect("fixture time");
        drop(file);
        let kinds = ["codex".to_owned()];
        let settled_before: HashMap<String, u64> = [("codex".to_owned(), (now - 3 * DAY) as u64)]
            .into_iter()
            .collect();
        let cutoff = now - 31 * DAY;
        let pass = |cache: &mut Cache| {
            let args = super::super::scan_request(&kinds, cutoff, json!({}), false, None, false);
            let [(batch, request)] =
                requests(args, &kinds, &cache.fingerprints, &settled_before, now)
                    .try_into()
                    .expect("one scanner request");
            let request = aac_usage::protocol::parse_request(
                request.expect("writer arguments").to_string().as_bytes(),
            )
            .expect("parse writer request");
            let answer = aac_usage::protocol::scan(
                &request,
                home.path(),
                &aac_usage::discover::Env::default(),
            );
            assert!(super::super::valid_scan_answer(
                &Answer::from_value(&answer),
                &batch
            ));
            let readable =
                super::super::has_readable_records(&Answer::from_value(&answer), cache, "codex");
            let (state, cause) =
                source_state(&Answer::from_value(&answer), "codex", readable, cutoff);
            assert!(cache.apply_value("codex", &answer, state == "ok", cutoff));
            let source = scan_source_state(
                &Answer::from_value(&answer),
                "codex",
                "mac",
                now,
                state,
                cause,
            );
            let worker = aac_store::collect::worker_from_rows(
                &of_kind(&cache.rows, "codex"),
                &of_kind(&cache.srows, "codex"),
                "mac",
                now,
                &ResolverPricing::new(home.path()),
            );
            let reports = report::build_activity_reports(&report::ReportArgs {
                local: &HashMap::new(),
                remote: &[json!({"tool":"codex","host":"mac","data":worker})],
                states: &[source],
                window_from_ms: cutoff,
                now,
                local_complete: &HashSet::new(),
                scanner_owned: &HashSet::new(),
            });
            (answer, reports.into_iter().next().expect("codex report"))
        };
        let mut cache = Cache::default();
        let (full, full_report) = pass(&mut cache);
        assert_eq!(full_report["state"], "ok");
        let disclosed = RawValue::from_string("true".into()).expect("true");
        for print in cache.fingerprints["codex"].values_mut() {
            *print = print.with("estimatedClock", &disclosed);
        }
        let (settled, report) = pass(&mut cache);
        let print = settled["kinds"]["codex"]["fingerprints"]
            .as_object()
            .expect("settled prints")
            .values()
            .next()
            .expect("settled print");
        assert!(print["settledCheckedSlot"].is_u64(), "the rollout settled");
        let discovered = &settled["discovery"]["kinds"]["codex"];
        let before = &full["discovery"]["kinds"]["codex"];
        assert_eq!(discovered["freshness"]["state"], "current");
        assert_eq!(discovered["freshness"]["newestDataMs"], used);
        assert_eq!(
            discovered["counts"]["filesFound"],
            before["counts"]["filesFound"]
        );
        assert_eq!(
            discovered["counts"]["filesRead"],
            before["counts"]["filesRead"]
        );
        assert_eq!(discovered["counts"]["filesRead"], 1);
        assert_eq!(report["state"], "ok");
        assert_eq!(report["complete"], true);
        assert_eq!(report["cause"], Value::Null);
        assert!(report["coverFrom"].is_string());
        assert_eq!(report["counts"]["freshness"]["state"], "current");
        assert_eq!(report["counts"]["freshness"]["newestDataMs"], used);
        assert_eq!(report["counts"]["estimatedClock"], true);
        assert_eq!(report["cells"], full_report["cells"]);
    }

    fn tool_read(kind: &str, files: usize, generation: u64) -> Value {
        let mut prints = Map::new();
        let mut rows = Vec::new();
        let mut srows = Vec::new();
        for n in 0..files {
            let key = format!("{kind}:/fixture/{n:03}.jsonl");
            let size = 1000 + n as u64 + generation * 10;
            prints.insert(
                key.clone(),
                json!({"size":size,"mtimeMs":size,"fileIdentity":format!("9:{n}"),
                    "head":"h","tail":format!("t{generation}"),
                    "appendState":{"model":"fixture","seen":[n, generation],"pending":""},
                    "claudeName":format!("conversation-{}", n % 7),"claudeMirror":n % 5 == 0}),
            );
            for hour in ["2026-11-03 03", "2026-11-03 04"] {
                rows.push(
                    json!({"k":kind,"f":key,"m":format!("model-{}", n % 3),"h":hour,
                    "i":size,"o":n,"cr":7,"cw":1,"n":1,"c":0.1 * n as f64 + 0.03}),
                );
            }
            srows.push(
                json!({"k":kind,"f":key,"s":format!("session-{n}"),"m":"model-0",
                "a":1_000 + n as i64,"z":2_000 + n as i64 + generation as i64,"i":size,"n":1,
                "c":0.07}),
            );
        }
        json!({"kinds":{(kind):{"state":"ok","fingerprints":prints,"files":files}},
            "rows":rows,"srows":srows})
    }

    const PARK_KINDS: [&str; 3] = ["codex", "omp", "claude"];

    fn seed_parts(stores: &[&Engine]) {
        for store in stores {
            let mut cache = Cache::default();
            for (index, kind) in PARK_KINDS.iter().enumerate() {
                assert!(cache.apply_value(kind, &tool_read(kind, 90 + index * 10, 1), true, 0));
            }
            cache.save(store, "fixture").expect("seed save");
        }
    }

    fn stored(store: &Engine) -> Vec<(String, Vec<u8>)> {
        let header = analytics_cache::get(store, &header_key("fixture"))
            .expect("header")
            .expect("saved header");
        let parsed: Header = serde_json::from_slice(&header).expect("header json");
        let mut out = vec![(header_key("fixture"), header)];
        for (kind, bucket) in parsed.parts {
            let key = part_key("fixture", &kind, bucket);
            let bytes = analytics_cache::get(store, &key)
                .expect("part")
                .expect("part bytes");
            out.push((key, bytes));
        }
        out
    }

    fn kept_value(kept: &(Vec<ScanRow>, Vec<ScanRow>, Identities)) -> Value {
        let mut identities: Vec<(String, String, bool)> = kept
            .2
            .entries()
            .map(|(file, name, mirror)| (file.to_owned(), name.to_owned(), mirror))
            .collect();
        identities.sort();
        json!({
            "rows": kept.0.iter().map(ScanRow::to_value).collect::<Vec<_>>(),
            "srows": kept.1.iter().map(ScanRow::to_value).collect::<Vec<_>>(),
            "identities": identities,
        })
    }

    fn both_ways(whole: &Engine, parts: &Engine, reads: &[(&str, Value)], cutoff: i64) {
        let mut cache = Cache::load(whole, "fixture").expect("whole load");
        let mut expected = Vec::new();
        for (kind, read) in reads {
            let before = content(&cache)["rows"]
                .as_array()
                .expect("rows")
                .iter()
                .filter(|row| row["k"] == *kind)
                .count();
            expected.push((before, cache.apply_value(kind, read, true, cutoff)));
        }
        cache.save(whole, "fixture").expect("whole save");
        let whole_kept = cache.take_kind("claude");
        let mut checkpoint = Checkpoint::load(parts, "fixture").expect("checkpoint load");
        let changed = checkpoint
            .change(parts, "fixture", cutoff, Some("claude"), |change| {
                let mut seen = Vec::new();
                for (kind, read) in reads {
                    let mut cache = change.tool(kind)?;
                    let before = cache.rows.len();
                    let mut answer = Answer::from_value(read);
                    seen.push((before, change.apply(kind, &mut cache, &mut answer, true)?));
                    change.put(kind, cache)?;
                }
                Ok((seen, true))
            })
            .expect("change");
        assert_eq!(changed.out, expected);
        changed.saved.expect("saved").expect("save");
        same_store(&stored(parts), &stored(whole));
        assert_eq!(
            kept_value(&changed.kept.expect("kept")),
            kept_value(&whole_kept)
        );
        let read = read_kept(parts, &changed.kept_parts.expect("kept parts")).expect("read back");
        assert_eq!(kept_value(&read), kept_value(&whole_kept));
    }

    fn same_store(left: &[(String, Vec<u8>)], right: &[(String, Vec<u8>)]) {
        let keys = |held: &[(String, Vec<u8>)]| {
            held.iter().map(|(key, _)| key.clone()).collect::<Vec<_>>()
        };
        for ((key, left), (_, right)) in left.iter().zip(right) {
            if left != right {
                let at = left.iter().zip(right).take_while(|(l, r)| l == r).count();
                let show = |bytes: &[u8]| {
                    String::from_utf8_lossy(
                        &bytes[at.saturating_sub(200)..(at + 300).min(bytes.len())],
                    )
                    .into_owned()
                };
                panic!(
                    "{key} differs at {at}:\n  one tool at a time: {}\n  whole cache:        {}",
                    show(left),
                    show(right)
                );
            }
        }
        assert_eq!(keys(left), keys(right));
    }

    #[test]
    fn spike8_one_tool_at_a_time_saves_what_the_whole_cache_saves() {
        let (one, two) = (
            tempfile::tempdir().expect("one"),
            tempfile::tempdir().expect("two"),
        );
        let (whole, parts) = (fixture_store(one.path()), fixture_store(two.path()));
        seed_parts(&[&whole, &parts]);
        let all: Vec<(&str, Value)> = PARK_KINDS
            .iter()
            .enumerate()
            .map(|(index, kind)| (*kind, tool_read(kind, 95 + index * 10, 2)))
            .collect();
        both_ways(&whole, &parts, &all, 0);
        both_ways(&whole, &parts, &all, 0);
        let mut pending = tool_read("codex", 95, 3);
        pending["kinds"]["codex"]["state"] = json!("pending");
        let cutoff = aac_views::js::parse_date("2026-11-03T04:00:00Z")
            .expect("date")
            .expect("cutoff");
        both_ways(
            &whole,
            &parts,
            &[("codex", pending), ("omp", tool_read("omp", 80, 3))],
            cutoff,
        );
        both_ways(
            &whole,
            &parts,
            &[
                ("cursor", tool_read("cursor", 12, 1)),
                ("claude", tool_read("claude", 60, 4)),
            ],
            cutoff,
        );
    }

    fn graves_of(read: &Value, kind: &str) -> Vec<String> {
        read["kinds"][kind]["fingerprints"]
            .as_object()
            .expect("prints")
            .iter()
            .filter(|(_, print)| {
                print["head"]
                    .as_str()
                    .is_some_and(|head| head.starts_with(aac_usage::TOMBSTONE_HEAD))
            })
            .map(|(key, _)| key.clone())
            .collect()
    }

    fn without_files(mut read: Value, kind: &str, files: &[String]) -> Value {
        let prints = read["kinds"][kind]["fingerprints"]
            .as_object_mut()
            .expect("prints");
        for file in files {
            prints.remove(file);
        }
        for list in ["rows", "srows"] {
            read[list]
                .as_array_mut()
                .expect("rows")
                .retain(|row| !files.iter().any(|file| row["f"] == *file));
        }
        read
    }

    fn rows_of(store: &Engine, file: &str) -> (usize, Option<Value>) {
        let cache = Cache::load(store, "fixture").expect("load");
        let held = content(&cache);
        let rows = held["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .filter(|row| row["f"] == file)
            .count();
        (rows, held["fingerprints"]["omp"].get(file).cloned())
    }

    #[test]
    fn only_an_agent_that_sends_tombstones_releases_one_in_either_apply_path() {
        let (one, two) = (
            tempfile::tempdir().expect("one"),
            tempfile::tempdir().expect("two"),
        );
        let (whole, parts) = (fixture_store(one.path()), fixture_store(two.path()));
        let mut graved = tool_read("omp", 40, 1);
        for (_, print) in graved["kinds"]["omp"]["fingerprints"]
            .as_object_mut()
            .expect("prints")
            .iter_mut()
            .step_by(4)
        {
            print["head"] = json!(format!("{}fixture", aac_usage::TOMBSTONE_HEAD));
        }
        graved["reader"] = json!({"tombstones": true});
        let graves = graves_of(&graved, "omp");
        assert_eq!(graves.len(), 10);
        for store in [&whole, &parts] {
            let mut cache = Cache::default();
            assert!(cache.apply_value("claude", &tool_read("claude", 5, 1), true, 0));
            assert!(cache.apply_value("omp", &graved, true, 0));
            cache.save(store, "fixture").expect("seed save");
        }
        let live = "omp:/fixture/001.jsonl".to_owned();
        let mut absent = graves.clone();
        absent.push(live.clone());
        let mut old = without_files(graved.clone(), "omp", &absent);
        old.as_object_mut().expect("answer").remove("reader");
        both_ways(&whole, &parts, &[("omp", old.clone())], 0);
        for store in [&whole, &parts] {
            for grave in &graves {
                let (rows, print) = rows_of(store, grave);
                assert_eq!(rows, 2, "{grave}: an old agent's answer keeps its rows");
                assert!(print.is_some(), "{grave}: and its print");
            }
            assert_eq!(
                rows_of(store, &live),
                (0, None),
                "an absent live file drops"
            );
        }
        both_ways(&whole, &parts, &[("omp", old)], 0);
        let restored = graves[0].clone();
        let mut back = without_files(tool_read("omp", 40, 2), "omp", &graves[1..]);
        back.as_object_mut().expect("answer").remove("reader");
        both_ways(&whole, &parts, &[("omp", back)], 0);
        for store in [&whole, &parts] {
            let (rows, print) = rows_of(store, &restored);
            assert_eq!(
                rows, 2,
                "a restored file replaces its tombstone's rows once"
            );
            assert_eq!(print.expect("print")["head"], "h");
            assert_eq!(rows_of(store, &graves[1]).0, 2);
        }
        let mut new = without_files(tool_read("omp", 40, 2), "omp", &graves[1..]);
        new["reader"] = json!({"tombstones": true});
        both_ways(&whole, &parts, &[("omp", new)], 0);
        for store in [&whole, &parts] {
            for grave in &graves[1..] {
                assert_eq!(
                    rows_of(store, grave),
                    (0, None),
                    "{grave}: a new agent releases it"
                );
            }
            assert_eq!(rows_of(store, &restored).0, 2);
        }
    }

    fn cursor_fixture_store(home: &std::path::Path, project: &str) -> std::path::PathBuf {
        let db = home.join(format!(
            ".cursor/projects/{project}/sdk-agent-store/store/index.db"
        ));
        std::fs::create_dir_all(db.parent().expect("parent")).expect("cursor dir");
        rusqlite::Connection::open(&db)
            .expect("cursor db")
            .execute_batch(
                "CREATE TABLE runs (run_id TEXT, agent_id TEXT, model TEXT, started_at TEXT,
                  finished_at TEXT, usage_json TEXT);",
            )
            .expect("schema");
        db
    }

    fn cursor_fixture_run(db: &std::path::Path, id: &str, at: i64, input: u64) {
        let usage = json!({"inputTokens": input, "outputTokens": 20, "cacheReadTokens": 0,
            "cacheWriteTokens": 0, "totalTokens": input + 20});
        rusqlite::Connection::open(db)
            .expect("cursor db")
            .execute(
                "INSERT INTO runs VALUES (?1, 'agent-one', 'fixture-model', ?2, ?2, ?3)",
                rusqlite::params![
                    id,
                    aac_num::ecma::to_iso_string(at).expect("iso"),
                    usage.to_string()
                ],
            )
            .expect("run");
    }

    fn cursor_fixture_answer(home: &std::path::Path, whole: &Engine, cutoff: i64) -> Value {
        let cache = Cache::load(whole, "fixture").expect("whole load");
        let prints = cache.fingerprints.to_value()["cursor"].clone();
        let request = json!({"kinds": ["cursor"], "minDateMs": cutoff, "deadlineMs": 80_000,
            "presence": false, "messages": false,
            "fingerprints": {"_store": {"cursorIncremental": true, "cursorTombstones": true},
                "cursor": prints}});
        let request =
            aac_usage::protocol::parse_request(request.to_string().as_bytes()).expect("request");
        let bytes = aac_usage::protocol::scan_persistent_owned_bytes(
            request,
            home,
            &aac_usage::discover::Env::default(),
        );
        serde_json::from_slice(&bytes).expect("answer")
    }

    #[test]
    fn a_cursor_tombstone_beside_delta_answers_applies_alike_in_either_path() {
        let (one, two, home) = (
            tempfile::tempdir().expect("one"),
            tempfile::tempdir().expect("two"),
            tempfile::tempdir().expect("home"),
        );
        let (whole, parts) = (fixture_store(one.path()), fixture_store(two.path()));
        for store in [&whole, &parts] {
            let mut cache = Cache::default();
            assert!(cache.apply_value("claude", &tool_read("claude", 5, 1), true, 0));
            cache.save(store, "fixture").expect("seed save");
        }
        let hour = 3_600_000;
        let at = (aac_store::engine::now_ms() as i64 / hour - 5) * hour;
        let cutoff = at - 2 * hour;
        let a = cursor_fixture_store(home.path(), "a-project");
        let b = cursor_fixture_store(home.path(), "b-project");
        cursor_fixture_run(&a, "run-a", at, 100);
        cursor_fixture_run(&b, "run-b", at + hour, 7);
        let cursor_input = |store: &Engine| -> u64 {
            content(&Cache::load(store, "fixture").expect("load"))["rows"]
                .as_array()
                .expect("rows")
                .iter()
                .filter(|row| row["k"] == "cursor")
                .map(|row| row["i"].as_u64().expect("input"))
                .sum()
        };
        let mut snapshots = Vec::new();
        let mut step = |label: &str, input: u64| {
            let answer = cursor_fixture_answer(home.path(), &whole, cutoff);
            snapshots.push(answer["kinds"]["cursor"]["cursorSnapshot"].clone());
            both_ways(&whole, &parts, &[("cursor", answer.clone())], cutoff);
            assert_eq!(cursor_input(&whole), input, "{label}: {snapshots:?}");
            answer
        };
        step("first", 107);
        std::fs::remove_dir_all(b.ancestors().nth(3).expect("project")).expect("delete");
        let gone = step("deleted", 107);
        assert!(
            gone["kinds"]["cursor"]["fingerprints"]
                .as_object()
                .expect("prints")
                .values()
                .any(|print| print["head"]
                    .as_str()
                    .is_some_and(|head| head.starts_with(aac_usage::TOMBSTONE_HEAD))),
            "{gone}"
        );
        step("quiet", 107);
        step("quiet again", 107);
        cursor_fixture_run(&a, "run-a-new", at + 2 * hour, 1000);
        step("delta", 1107);
        cursor_fixture_run(&a, "run-b", at + hour, 7);
        let released = step("released in a delta", 1107);
        let held = content(&Cache::load(&whole, "fixture").expect("load"));
        assert!(
            held["fingerprints"]["cursor"]
                .as_object()
                .expect("prints")
                .values()
                .all(|print| !print["head"]
                    .as_str()
                    .is_some_and(|head| head.starts_with(aac_usage::TOMBSTONE_HEAD))),
            "the tombstone leaves once its run is found: {released}"
        );
        assert_eq!(
            snapshots[4..],
            [json!("delta"), json!("delta")],
            "{snapshots:?}"
        );
    }

    #[test]
    fn spike8_a_document_checkpoint_migrates_one_tool_at_a_time() {
        let (one, two) = (
            tempfile::tempdir().expect("one"),
            tempfile::tempdir().expect("two"),
        );
        let (whole, parts) = (fixture_store(one.path()), fixture_store(two.path()));
        let mut old = Cache::default();
        for (index, kind) in PARK_KINDS.iter().enumerate() {
            assert!(old.apply_value(kind, &tool_read(kind, 30 + index, 1), true, 0));
        }
        let document = old.encode_raw().expect("revision 1 document");
        for store in [&whole, &parts] {
            analytics_cache::put(store, &legacy_key("fixture"), &document).expect("old save");
        }
        forget_checked();
        both_ways(&whole, &parts, &[("omp", tool_read("omp", 33, 2))], 0);
        assert_eq!(
            analytics_cache::get(&parts, &legacy_key("fixture")).expect("kept"),
            Some(document)
        );
        both_ways(&whole, &parts, &[("codex", tool_read("codex", 31, 2))], 0);
    }

    #[test]
    fn spike8_requests_sized_one_tool_at_a_time_match_the_whole_frame() {
        let home = tempfile::tempdir().expect("fixture home");
        let store = fixture_store(home.path());
        seed_parts(&[&store]);
        let kinds: Vec<String> = PARK_KINDS.iter().map(|kind| (*kind).to_owned()).collect();
        let settled = HashMap::from([("codex".to_owned(), 1_000u64)]);
        let cache = Cache::load(&store, "fixture").expect("load");
        let args = super::super::scan_request(&kinds, 0, json!({}), false, None, false);
        let whole = Requests::new(args.clone(), &kinds, &cache.fingerprints, &settled, 600_000);
        let mut checkpoint = Checkpoint::load(&store, "fixture").expect("checkpoint");
        let sized = checkpoint
            .requests(&store, "fixture", args.clone(), &kinds, &settled, 600_000)
            .expect("sized");
        assert!(whole.whole && sized.whole);
        assert_eq!(sized.batches, whole.batches);
        let text = |args: Option<ScanArgs>| args.expect("fits").text.get().to_owned();
        assert_eq!(
            text(
                checkpoint
                    .args(&store, "fixture", &sized, &kinds)
                    .expect("args")
            ),
            text(whole.args(&kinds, &cache.fingerprints, None))
        );
        let (frame, settings) = Requests::frame(args, &settled, 600_000);
        let mut total = json_len(&Frame {
            args: &frame,
            prints: PrintsArg::All(&Fingerprints::default(), &settings),
        });
        for (kind, prints) in cache.fingerprints.iter() {
            total += json_len(kind.as_str()) + json_len(prints) + 2;
        }
        assert_eq!(
            total,
            json_len(&Frame {
                args: &frame,
                prints: PrintsArg::All(&cache.fingerprints, &settings),
            })
        );
        let split = Requests::assemble(frame, settings, &settled, &kinds, false, HashSet::new());
        for kind in &kinds {
            let batch = [kind.clone()];
            assert_eq!(
                text(
                    checkpoint
                        .args(&store, "fixture", &split, &batch)
                        .expect("args")
                ),
                text(split.args(
                    &batch,
                    &cache.fingerprints,
                    Some(&Ledger::of(&store.instance_id, cache.states.get(kind)))
                ))
            );
        }
    }

    #[test]
    fn spike8_a_checkpoint_changed_during_the_calls_is_refused() {
        let home = tempfile::tempdir().expect("fixture home");
        let store = fixture_store(home.path());
        seed_parts(&[&store]);
        let kinds: Vec<String> = PARK_KINDS.iter().map(|kind| (*kind).to_owned()).collect();
        let request = |checkpoint: &mut Checkpoint| {
            let args = super::super::scan_request(&kinds, 0, json!({}), false, None, false);
            let requests = checkpoint
                .requests(&store, "fixture", args, &kinds, &HashMap::new(), 600_000)
                .expect("requests");
            checkpoint
                .args(&store, "fixture", &requests, &kinds)
                .expect("args");
        };
        let unchanged = |change: &mut Change<'_, '_, '_>| -> Result<((), bool)> {
            for kind in PARK_KINDS {
                let cache = change.tool(kind)?;
                change.put(kind, cache)?;
            }
            Ok(((), true))
        };
        let mut checkpoint = Checkpoint::load(&store, "fixture").expect("load");
        request(&mut checkpoint);
        let mut other = Cache::load(&store, "fixture").expect("load");
        assert!(other.apply_value("codex", &tool_read("codex", 90, 3), true, 0));
        other.save(&store, "fixture").expect("other save");
        let before = stored(&store);
        let refused = checkpoint
            .change(&store, "fixture", 0, None, unchanged)
            .err()
            .expect("refused");
        assert_eq!(refused.code, "changed");
        assert_eq!(stored(&store), before);
        let mut checkpoint = Checkpoint::load(&store, "fixture").expect("load");
        let changed = checkpoint
            .change(&store, "fixture", 0, None, unchanged)
            .expect("unchanged");
        assert_eq!(
            changed.saved.expect("saved").expect("save").0,
            Written::default()
        );
        assert_eq!(stored(&store), before);
        let mut checkpoint = Checkpoint::load(&store, "fixture").expect("load");
        request(&mut checkpoint);
        let header: Header = serde_json::from_slice(
            &analytics_cache::get(&store, &header_key("fixture"))
                .expect("header")
                .expect("header bytes"),
        )
        .expect("header json");
        let (kind, bucket) = &header.parts[0];
        analytics_cache::put(
            &store,
            &part_key("fixture", kind, *bucket),
            br#"{"fingerprints":{},"rows":[],"srows":[]}"#,
        )
        .expect("replace a part");
        let before = stored(&store);
        let refused = checkpoint
            .change(&store, "fixture", 0, None, unchanged)
            .err()
            .expect("refused");
        assert_eq!(refused.code, "changed");
        assert_eq!(stored(&store), before);
    }

    #[test]
    fn r71_message_only_page_keeps_saved_hours_and_advances_the_cursor() {
        let home = tempfile::tempdir().expect("fixture home");
        let store = fixture_store(home.path());
        let mut cache = Cache::default();
        let first = json!({
            "kinds":{"devin":{"state":"ok","fingerprints":{"file":{"size":100,"mtimeMs":1}}}},
            "rows":[{"k":"devin","f":"file","m":"fixture","h":"2026-11-03 03:00","i":123}],
        });
        assert!(cache.apply_value("devin", &first, true, 0));
        cache.save(&store, "fixture").expect("save hours");
        let page = json!({
            "kinds":{"devin":{"state":"ok","partial":true,"messagePageOnly":true,
                "fingerprints":{"file":{"size":200,"mtimeMs":2,"msgThrough":50,"devinNextKey":"0123456789abcdef"}}}},
        });
        let mut checkpoint = Checkpoint::load(&store, "fixture").expect("load checkpoint");
        checkpoint
            .change(&store, "fixture", 0, None, |change| {
                let mut cache = change.tool("devin")?;
                change.apply("devin", &mut cache, &mut Answer::from_value(&page), false)?;
                assert!(change.accepted_file("file"));
                change.put("devin", cache)?;
                Ok(((), true))
            })
            .expect("apply message-only page")
            .saved
            .expect("saved")
            .expect("write checkpoint");
        let cache = Cache::load(&store, "fixture").expect("read saved checkpoint");
        assert_eq!(cache.rows.len(), 1);
        assert_eq!(cache.rows[0].tokens[0], 123);
        assert_eq!(
            cache.fingerprints["devin"]["file"].to_value()["msgThrough"],
            50
        );
    }

    #[test]
    fn r71_message_only_page_keeps_prior_resume_cursor_without_losing_or_double_counting_usage() {
        let home = tempfile::tempdir().expect("fixture home");
        let store = fixture_store(home.path());
        let dir = home.path().join(".codex/sessions/2026/11/03");
        std::fs::create_dir_all(&dir).expect("codex dir");
        let path = dir.join("rollout-2026-11-03T03-38-31-fixture.jsonl");
        let mut body = String::from(
            "{\"timestamp\":\"2026-11-03T03:38:31Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"sess-fixture\",\"cwd\":\"/tmp\"}}\n\
             {\"timestamp\":\"2026-11-03T03:38:31Z\",\"type\":\"turn_context\",\"payload\":{\"model\":\"gpt-5.3-codex\"}}\n",
        );
        for turn in 1..=6u64 {
            let line = json!({
                "timestamp": format!("2026-11-03T03:00:{turn:02}Z"),
                "type": "event_msg",
                "payload": {
                    "type": "token_count",
                    "info": {"total_token_usage": {"input_tokens": turn * 100, "output_tokens": turn}}
                }
            });
            body.push_str(&format!("{line}\n"));
        }
        std::fs::write(&path, body).expect("write rollout");

        let env = aac_usage::discover::Env::from([
            ("HOME".into(), home.path().to_string_lossy().into_owned()),
            (
                "CCS_HOME".into(),
                home.path().join("ccs").to_string_lossy().into_owned(),
            ),
            ("PATH".into(), String::new()),
        ]);
        let kinds = ["codex".to_owned()];
        let apply_page = |store: &Engine, page: &Value| -> bool {
            let mut checkpoint = Checkpoint::load(store, "fixture").expect("load checkpoint");
            let changed = checkpoint
                .change(store, "fixture", 0, None, |change| {
                    let mut cache = change.tool("codex")?;
                    let mut answer = Answer::from_value(page);
                    let readable = super::super::has_readable_records(&answer, &cache, "codex");
                    let complete = super::super::scan_state(&answer, "codex", readable).0 == "ok"
                        && page["kinds"]["codex"].get("partial").is_none()
                        && page["messagesCut"] != true;
                    let applied = change.apply("codex", &mut cache, &mut answer, complete)?;
                    change.put("codex", cache)?;
                    Ok((applied && complete, true))
                })
                .expect("change");
            changed.saved.expect("saved").expect("write checkpoint");
            changed.out
        };
        let scan_from_store = |store: &Engine, lines: Option<u64>, cap: usize| -> Value {
            let mut checkpoint = Checkpoint::load(store, "fixture").expect("load checkpoint");
            let args = super::super::scan_request(&kinds, 0, json!({}), false, None, true);
            let requests = checkpoint
                .requests(store, "fixture", args, &kinds, &HashMap::new(), 0)
                .expect("requests");
            let batch = requests.batches[0].clone();
            let scan_args = checkpoint
                .args(store, "fixture", &requests, &batch)
                .expect("read prints")
                .expect("request fits");
            let mut request = aac_usage::protocol::parse_request(scan_args.text.get().as_bytes())
                .expect("parse request");
            request.line_budget = lines;
            let bytes =
                aac_usage::protocol::scan_persistent_bounded_bytes(request, home.path(), &env, cap);
            assert!(bytes.len() <= cap, "{} > {cap}", bytes.len());
            serde_json::from_slice(&bytes).expect("page json")
        };

        let big_cap = 8 * 1024 * 1024 + 1024;
        let delivered = scan_from_store(&store, None, big_cap);
        assert!(apply_page(&store, &delivered));
        let delivered_msgs: Vec<String> = delivered["messages"]
            .as_array()
            .expect("delivered messages")
            .iter()
            .map(|m| m["key"].as_str().expect("key").to_owned())
            .collect();
        assert_eq!(delivered_msgs.len(), 6);

        let quiet_req = aac_usage::protocol::parse_request(
            json!({
                "kinds": ["codex"],
                "minDateMs": 0,
                "messages": false,
                "cwd": false,
                "fingerprints": {"_store": {"settledBefore": {"codex": 0}, "settledSlot": 1}}
            })
            .to_string()
            .as_bytes(),
        )
        .expect("quiet request");
        let quiet = aac_usage::protocol::scan_owned_bytes(quiet_req, home.path(), &env);
        let msg_bytes = serde_json::to_vec(&delivered["messages"][0])
            .expect("msg bytes")
            .len();
        let cap = quiet.len() + msg_bytes + 400;

        let mut cache = Cache::load(&store, "fixture").expect("load cache");
        let key = cache.fingerprints["codex"]
            .keys()
            .next()
            .expect("codex key")
            .clone();
        let mut legacy_print = cache.fingerprints["codex"][&key].to_value();
        let obj = legacy_print.as_object_mut().expect("print obj");
        obj.shift_remove("changeStamp");
        obj.shift_remove("codexOversizedChecked");
        obj.insert("usageSkipped".to_owned(), json!(true));
        cache
            .fingerprints
            .get_mut("codex")
            .expect("codex prints")
            .insert(Arc::clone(&key), Print::from_value(&legacy_print));
        cache.save(&store, "fixture").expect("save legacy print");

        let first = scan_from_store(&store, Some(4), cap);
        apply_page(&store, &first);
        let mut sent: Vec<String> = first["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|m| m["key"].as_str().expect("key").to_owned())
            .collect();
        std::thread::sleep(std::time::Duration::from_millis(75));

        let mut saw_message_only = false;
        let mut finished_pass = None;
        for pass in 1..=12 {
            let before = Cache::load(&store, "fixture").expect("before pass");
            let before_print = before.fingerprints["codex"][&key].to_value();
            let before_rows = before.rows.len();
            let page = scan_from_store(&store, Some(4), cap);
            let page_print = &page["kinds"]["codex"]["fingerprints"][&*key];
            let message_only = page["kinds"]["codex"]["messagePageOnly"] == true;
            if message_only {
                saw_message_only = true;
                assert_eq!(page["kinds"]["codex"]["partial"], true, "{page}");
                assert!(page["rows"].as_array().expect("rows").is_empty(), "{page}");
                assert!(
                    page["srows"].as_array().expect("srows").is_empty(),
                    "{page}"
                );
                assert!(page_print.get("readFrom").is_none(), "{page}");
                assert_eq!(
                    page_print.get("readThrough"),
                    before_print.get("readThrough"),
                    "pass {pass} dropped prior readThrough: {page}"
                );
                assert_eq!(
                    page_print.get("readState"),
                    before_print.get("readState"),
                    "pass {pass} dropped prior readState: {page}"
                );
            }
            sent.extend(
                page["messages"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|m| m["key"].as_str().expect("key").to_owned()),
            );
            let complete = apply_page(&store, &page);
            let after = Cache::load(&store, "fixture").expect("after pass");
            if message_only {
                let after_print = after.fingerprints["codex"][&key].to_value();
                assert_eq!(after.rows.len(), before_rows, "pass {pass} altered rows");
                assert_eq!(
                    after_print.get("readThrough"),
                    before_print.get("readThrough"),
                    "pass {pass} central dropped readThrough"
                );
                assert_eq!(
                    after_print.get("readState"),
                    before_print.get("readState"),
                    "pass {pass} central dropped readState"
                );
            }
            if complete && page_print.get("readThrough").is_none() {
                finished_pass = Some(pass);
                break;
            }
        }
        assert!(
            saw_message_only,
            "expected at least one messagePageOnly pass"
        );
        assert!(
            finished_pass.is_some(),
            "cut legacy reread did not finish within 12 passes"
        );
        let unique: HashSet<&String> = sent.iter().collect();
        assert_eq!(unique.len(), sent.len(), "duplicate messages: {sent:?}");
        assert!(sent.iter().all(|k| delivered_msgs.contains(k)));
        let final_cache = Cache::load(&store, "fixture").expect("final cache");
        let total_input: u64 = final_cache.rows.iter().map(|r| r.tokens[0]).sum();
        let total_output: u64 = final_cache.rows.iter().map(|r| r.tokens[1]).sum();
        assert_eq!(total_input, 600, "usage lost or double counted");
        assert_eq!(total_output, 6, "output tokens lost or double counted");
    }

    #[test]
    fn r71_paged_aggregate_continuation_merges_rows_and_finishes_cleanly() {
        let home = tempfile::tempdir().expect("fixture home");
        let store = fixture_store(home.path());
        let db = home.path().join(".local/share/devin/cli/sessions.db");
        std::fs::create_dir_all(db.parent().expect("db parent")).expect("db dir");
        let timestamp = 1_789_771_815i64;
        let model = format!("fixture-model-{}", "x".repeat(120));
        let mut conn = rusqlite::Connection::open(&db).expect("devin db");
        let tx = conn.transaction().expect("tx");
        tx.execute_batch(
            "PRAGMA journal_mode=DELETE;
             CREATE TABLE sessions (id TEXT PRIMARY KEY, working_directory TEXT, model TEXT);
             CREATE TABLE message_nodes (row_id INTEGER PRIMARY KEY, session_id TEXT, chat_message TEXT, created_at INTEGER);",
        )
        .expect("schema");
        for i in 0..300i64 {
            let session = format!("bulk-{i}");
            tx.execute(
                "INSERT INTO sessions VALUES (?1, '/home/u/proj', ?2)",
                rusqlite::params![&session, &model],
            )
            .expect("session");
            let reply = json!({"message_id":"aggregate","role":"assistant",
                "metadata":{"metrics":{"input_tokens":5,"output_tokens":2}}});
            tx.execute(
                "INSERT INTO message_nodes VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![i + 1, &session, reply.to_string(), timestamp],
            )
            .expect("node");
        }
        tx.commit().expect("commit");
        drop(conn);

        let ccs = home.path().join("ccs");
        std::fs::create_dir_all(&ccs).expect("ccs");
        let env = aac_usage::discover::Env::from([
            ("HOME".into(), home.path().to_string_lossy().into_owned()),
            ("CCS_HOME".into(), ccs.to_string_lossy().into_owned()),
            ("PATH".into(), String::new()),
        ]);
        let cutoff = (timestamp - 86_400) * 1000;
        let base_req = json!({"kinds":["devin"],"minDateMs":cutoff,"messages":false,"cwd":false});
        let uncapped = aac_usage::protocol::scan_persistent_owned_bytes(
            aac_usage::protocol::parse_request(base_req.to_string().as_bytes()).expect("parse"),
            home.path(),
            &env,
        );
        let cap = uncapped.len() / 2;

        let mut pages = 0usize;
        let mut finished = false;
        for _ in 0..8 {
            let mut checkpoint = Checkpoint::load(&store, "fixture").expect("load cp");
            let prior = Cache::load(&store, "fixture").expect("load cache");
            let mut req_val = base_req.clone();
            if let Some(prints) = prior.fingerprints.get("devin") {
                req_val["fingerprints"]["devin"] = prints.to_value();
            }
            let req = aac_usage::protocol::parse_request(req_val.to_string().as_bytes())
                .expect("parse page req");
            let bytes =
                aac_usage::protocol::scan_persistent_bounded_bytes(req, home.path(), &env, cap);
            assert!(
                bytes.len() <= cap,
                "page {pages} exceeded cap: {} > {cap}",
                bytes.len()
            );
            let mut answer = Answer::parse(&bytes, &mut Interner::default()).expect("parse answer");
            let complete = answer.read("devin")["partial"] != true && answer.truncated != true;
            checkpoint
                .change(&store, "fixture", 0, None, |change| {
                    let mut cache = change.tool("devin")?;
                    change.apply("devin", &mut cache, &mut answer, complete)?;
                    change.put("devin", cache)?;
                    Ok(((), true))
                })
                .expect("apply page")
                .saved
                .expect("saved")
                .expect("write");
            pages += 1;
            if complete {
                finished = true;
                break;
            }
        }
        assert!(finished, "aggregate pages did not converge");
        assert!(pages >= 2, "expected multiple aggregate pages");
        let saved = Cache::load(&store, "fixture").expect("final cache");
        assert_eq!(saved.srows.len(), 300);
        let total_input: u64 = saved.rows.iter().map(|r| r.tokens[0]).sum();
        assert_eq!(total_input, 1500);
        let print = saved.fingerprints["devin"]
            .values()
            .next()
            .expect("devin print")
            .to_value();
        assert!(print.get("readThrough").is_none());
        assert!(print.get("readFrom").is_none());
        assert!(print.get("newestUsageMs").is_some());
    }

    #[test]
    fn devin_pending_messages_survive_when_the_writer_only_saves_hours() {
        let old = Print::from_value(&json!({
            "size": 100, "mtimeMs": 10, "msgThrough": 1789771714, "devinNextKey": "aaaaaaaaaaaaaaaa",
            "devinPendingMessages": ["0123456789abcdef", "1111111111111111"]
        }));
        let fresh = Print::from_value(&json!({
            "size": 100, "mtimeMs": 20, "msgThrough": 1789771715, "msgHead": "store", "devinNextKey": "bbbbbbbbbbbbbbbb",
            "devinPendingMessages": ["1111111111111111", "2222222222222222"]
        }));
        for mode in [
            MessageCursors::Backpressured,
            MessageCursors::HoursOnlyRetry,
        ] {
            let saved =
                keep_old_message_cursor("devin", fresh.clone(), Some(&old), mode, 1).to_value();
            assert_eq!(saved["msgThrough"], 1789771714);
            assert!(saved["msgHead"].is_null());
            assert_eq!(saved["devinNextKey"], "aaaaaaaaaaaaaaaa");
            assert_eq!(
                saved["devinPendingMessages"]["keys"],
                json!({"0123456789abcdef": null, "1111111111111111": null, "2222222222222222": null})
            );
        }
    }

    #[test]
    fn devin_byte_cut_overlap_survives_a_writer_that_only_saves_hours() {
        let anchor = 1_796_300_100_000u64;
        let omitted = anchor + 3_600_000;
        let next_key = format!("{:016x}", 1);
        for mode in [
            MessageCursors::Backpressured,
            MessageCursors::HoursOnlyRetry,
        ] {
            for (mtime, wal_unread) in [(20, false), (10, false), (10, true)] {
                let old = Print::from_value(&json!({
                    "size": 100, "mtimeMs": 10, "msgThrough": omitted, "devinClockMs": true,
                    "devinNextKey": next_key, "devinCutOverlapMs": anchor, "walUnread": wal_unread
                }));
                let fresh = Print::from_value(&json!({
                    "size": 100, "mtimeMs": mtime, "msgThrough": omitted + 1, "msgHead": "store"
                }));
                let saved = keep_old_message_cursor("devin", fresh, Some(&old), mode, 1).to_value();
                if mtime == 10 && !wal_unread {
                    assert_eq!(saved["msgThrough"], omitted);
                    assert!(saved["devinNextKey"] == next_key);
                } else {
                    assert_eq!(saved["msgThrough"], anchor - 1_800_000);
                    assert!(saved.get("devinNextKey").is_none());
                }
                assert_eq!(saved["devinCutOverlapMs"], anchor);
                assert_eq!(saved["mtimeMs"], mtime);
                assert!(saved.get("msgHead").is_none());
            }
        }
    }

    #[test]
    fn devin_cut_replay_survives_a_writer_that_only_saves_hours() {
        let anchor = 1_796_300_100_000u64;
        let omitted = anchor + 3_600_000;
        let next_key = format!("{:016x}", 1);
        for mode in [
            MessageCursors::Backpressured,
            MessageCursors::HoursOnlyRetry,
        ] {
            for (mtime, wal_unread) in [(20, false), (10, false), (10, true)] {
                let old = Print::from_value(&json!({
                    "size": 100, "mtimeMs": 10, "msgThrough": anchor - 1_800_000,
                    "devinClockMs": true, "walUnread": wal_unread,
                    "devinCutReplay": {
                        "forwardMs": omitted,
                        "forwardKey": next_key,
                        "highMs": anchor
                    }
                }));
                let fresh = Print::from_value(&json!({
                    "size": 100, "mtimeMs": mtime, "msgThrough": omitted + 1, "msgHead": "store"
                }));
                let saved = keep_old_message_cursor("devin", fresh, Some(&old), mode, 1).to_value();
                assert_eq!(saved["msgThrough"], anchor - 1_800_000);
                assert!(saved.get("msgHead").is_none());
                assert!(saved.get("devinNextKey").is_none());
                assert_eq!(saved["devinCutReplay"]["forwardMs"], omitted);
                assert_eq!(saved["devinCutReplay"]["forwardKey"], next_key);
                if mtime == 10 && !wal_unread {
                    assert!(saved["devinCutReplay"].get("fromMs").is_none());
                } else {
                    assert_eq!(saved["devinCutReplay"]["fromMs"], anchor - 1_800_000);
                    assert_eq!(saved["devinCutReplay"]["untilMs"], omitted);
                }
                assert_eq!(saved["mtimeMs"], mtime);
            }
        }
    }

    #[test]
    fn keep_old_message_cursor_marks_new_and_rewritten_files_unsent_and_preserves_pre_r66() {
        let make_print = |value: Value| Print::from_value(&value);
        let cutoff = 100i64;
        let saved = make_print(json!({
            "pathKey": "pk-1",
            "size": 500,
            "mtimeMs": 50,
            "newestUsageMs": 50,
            "head": "head-a",
            "tail": "tail-a",
            "msgThrough": 500,
            "msgHead": "mh-a"
        }));

        let new_file = keep_old_message_cursor(
            "codex",
            saved.clone(),
            None,
            MessageCursors::Backpressured,
            cutoff,
        );
        let new_val = new_file.to_value();
        assert_eq!(
            new_val["msgThrough"],
            json!(0),
            "brand-new back-pressured file must carry msgThrough=0: {new_val}"
        );
        assert!(
            new_val.get("msgHead").is_none(),
            "brand-new back-pressured file must stay headless: {new_val}"
        );
        assert!(
            !scan_print::settled(&new_file.fields(), cutoff),
            "brand-new back-pressured file must not settle before messages send: {new_val}"
        );

        let saved_grown = make_print(json!({
            "pathKey": "pk-1",
            "size": 700,
            "mtimeMs": 60,
            "newestUsageMs": 60,
            "head": "head-a",
            "tail": "tail-b"
        }));
        let grown_new = keep_old_message_cursor(
            "codex",
            saved_grown,
            Some(&new_file),
            MessageCursors::Backpressured,
            cutoff,
        );
        let grown_val = grown_new.to_value();
        assert_eq!(
            grown_val["msgThrough"],
            json!(0),
            "growing an unsent back-pressured file must keep msgThrough=0: {grown_val}"
        );
        assert!(grown_val.get("msgHead").is_none());
        assert!(!scan_print::settled(&grown_new.fields(), cutoff));

        let old_sealed = make_print(json!({
            "pathKey": "pk-1",
            "size": 500,
            "mtimeMs": 40,
            "newestUsageMs": 40,
            "head": "head-old",
            "tail": "tail-old",
            "msgThrough": 500,
            "msgHead": "mh-old"
        }));
        let rewritten = keep_old_message_cursor(
            "codex",
            saved.clone(),
            Some(&old_sealed),
            MessageCursors::Backpressured,
            cutoff,
        );
        let rewritten_val = rewritten.to_value();
        assert_eq!(
            rewritten_val["msgThrough"],
            json!(0),
            "rewritten tracked file under back-pressure must keep msgThrough=0: {rewritten_val}"
        );
        assert!(rewritten_val.get("msgHead").is_none());
        assert!(!scan_print::settled(&rewritten.fields(), cutoff));

        let old_pre66 = make_print(json!({
            "pathKey": "pk-1",
            "size": 500,
            "mtimeMs": 50,
            "newestUsageMs": 50,
            "head": "head-a",
            "tail": "tail-a"
        }));
        let kept_pre66 = keep_old_message_cursor(
            "codex",
            saved,
            Some(&old_pre66),
            MessageCursors::Backpressured,
            cutoff,
        );
        let pre66_val = kept_pre66.to_value();
        assert!(
            pre66_val.get("msgThrough").is_none() && pre66_val.get("msgHead").is_none(),
            "real pre-66 print must keep no cursor keys: {pre66_val}"
        );
        assert!(
            scan_print::settled(&kept_pre66.fields(), cutoff),
            "real pre-66 print must remain eligible to settle: {pre66_val}"
        );
    }

    #[test]
    fn refused_cursor_revision_keeps_a_cursor_only_with_a_head_the_reader_checks() {
        let make_print = |value: Value| Print::from_value(&value);
        let revised = make_print(json!({
            "size": 4096,
            "mtimeMs": 90,
            "head": "schema",
            "tail": "tail-revised",
            "readThrough": 3,
            "msgThrough": 4,
            "msgHead": "tail-revised",
            "msgFutureAfter": 900
        }));
        let old_headed = make_print(json!({
            "size": 4096,
            "mtimeMs": 80,
            "head": "schema",
            "tail": "tail-sent",
            "readThrough": 3,
            "msgThrough": 4,
            "msgHead": "tail-sent",
            "msgFutureAfter": 500
        }));
        let headed = keep_old_message_cursor(
            "cursor",
            revised.clone(),
            Some(&old_headed),
            MessageCursors::Backpressured,
            0,
        )
        .to_value();
        assert_eq!(headed["msgThrough"], json!(4), "{headed}");
        assert_eq!(headed["msgHead"], json!("tail-sent"), "{headed}");
        assert_eq!(
            headed["msgFutureAfter"],
            json!(500),
            "runs that matured in the refused pass are sent again: {headed}"
        );

        let old_headless = make_print(json!({
            "size": 4096,
            "mtimeMs": 80,
            "head": "schema",
            "tail": "tail-sent",
            "readThrough": 3,
            "msgThrough": 3
        }));
        let headless = keep_old_message_cursor(
            "cursor",
            revised,
            Some(&old_headless),
            MessageCursors::Backpressured,
            0,
        )
        .to_value();
        assert_eq!(
            headless["msgThrough"],
            json!(0),
            "a revised store with an unchecked cursor is sent again: {headless}"
        );
        assert!(headless.get("msgHead").is_none(), "{headless}");
    }

    #[test]
    fn refused_write_carries_the_old_message_state_whole() {
        let make_print = |value: Value| Print::from_value(&value);
        let cursor_saved = make_print(json!({
            "size": 4096,
            "mtimeMs": 80,
            "head": "schema",
            "tail": "tail-sent",
            "readThrough": 2,
            "msgThrough": 3,
            "msgHead": "tail-sent"
        }));
        let cursor_old = make_print(json!({
            "size": 4096,
            "mtimeMs": 80,
            "head": "schema",
            "tail": "tail-sent",
            "readThrough": 2,
            "msgThrough": 3,
            "msgHead": "tail-sent",
            "msgCopies": true
        }));
        let kept = keep_old_message_cursor(
            "cursor",
            cursor_saved.clone(),
            Some(&cursor_old),
            MessageCursors::Backpressured,
            0,
        )
        .to_value();
        assert_eq!(
            kept["msgCopies"],
            json!(true),
            "a copy store stays exposed: {kept}"
        );

        let cursor_old_headless = make_print(json!({
            "size": 4096,
            "mtimeMs": 80,
            "head": "schema",
            "tail": "tail-sent",
            "readThrough": 2,
            "msgThrough": 2,
            "msgCopies": true
        }));
        let kept = keep_old_message_cursor(
            "cursor",
            cursor_saved,
            Some(&cursor_old_headless),
            MessageCursors::Backpressured,
            0,
        )
        .to_value();
        assert_eq!(kept["msgThrough"], json!(2), "{kept}");
        assert_eq!(kept["msgCopies"], json!(true), "{kept}");

        let ledger_old = make_print(json!({
            "size": 10,
            "mtimeMs": 1,
            "head": "h",
            "tail": "t",
            "msgThrough": 1000,
            "msgHead": "store",
            "msgIds": {"sent": {"aaaa": 1000}, "pinned": {}}
        }));
        let ledger_saved = make_print(json!({
            "size": 20,
            "mtimeMs": 2,
            "head": "h",
            "tail": "t2",
            "msgThrough": 5000,
            "msgHead": "store",
            "msgIds": {"sent": {"bbbb": 5000}, "pinned": {}},
            "msgFutureAfter": 9
        }));
        let kept = keep_old_message_cursor(
            "antigravity",
            ledger_saved,
            Some(&ledger_old),
            MessageCursors::Backpressured,
            0,
        )
        .to_value();
        assert_eq!(kept["msgThrough"], json!(1000), "{kept}");
        assert_eq!(
            kept["msgIds"],
            json!({"sent": {"aaaa": 1000}, "pinned": {}}),
            "the rewound pass keeps the ledger it rewinds to: {kept}"
        );
        assert!(kept.get("msgFutureAfter").is_none(), "{kept}");

        let zcode_old = make_print(json!({
            "size": 10,
            "mtimeMs": 1,
            "walSize": 0,
            "walMtimeMs": 0,
            "msgThrough": 1000,
            "zcodeMsgRowid": 42,
            "sqliteMinDateMs": 500
        }));
        let zcode_saved = make_print(json!({
            "size": 20,
            "mtimeMs": 2,
            "walSize": 0,
            "walMtimeMs": 0,
            "msgThrough": 2000,
            "msgHead": "store",
            "sqliteMinDateMs": 500
        }));
        let kept = keep_old_message_cursor(
            "zcode",
            zcode_saved.clone(),
            Some(&zcode_old),
            MessageCursors::Backpressured,
            0,
        )
        .to_value();
        assert_eq!(kept["msgThrough"], json!(1000), "{kept}");
        assert_eq!(kept["zcodeMsgRowid"], json!(42), "{kept}");
        assert!(kept.get("msgHead").is_none(), "{kept}");

        let zcode_widened = make_print(json!({
            "size": 20,
            "mtimeMs": 2,
            "walSize": 0,
            "walMtimeMs": 0,
            "msgThrough": 2000,
            "msgHead": "store",
            "sqliteMinDateMs": 100
        }));
        let widened = keep_old_message_cursor(
            "zcode",
            zcode_widened,
            Some(&zcode_old),
            MessageCursors::Backpressured,
            0,
        )
        .to_value();
        assert_eq!(widened["msgThrough"], json!(0), "{widened}");
        assert!(widened.get("zcodeMsgRowid").is_none(), "{widened}");
    }

    #[test]
    fn json_array_len_and_messages_backpressured_count_without_decoding_elements() {
        assert_eq!(json_array_len(b"[]").expect("empty"), 0);
        assert_eq!(
            json_array_len(br#"[{"a":1},{"b":[2,3]},{"c":"x"}]"#).expect("3"),
            3
        );
        assert!(json_array_len(b"{}").is_err());
        assert!(json_array_len(b"[] trailing").is_err());

        let home = tempfile::tempdir().expect("fixture home");
        let store = fixture_store(home.path());
        assert!(!messages_backpressured(&store, "fixture", "codex").expect("absent"));

        let make_array = |n: usize| {
            let mut out = String::with_capacity(n * 2 + 2);
            out.push('[');
            for i in 0..n {
                if i > 0 {
                    out.push(',');
                }
                out.push('0');
            }
            out.push(']');
            out.into_bytes()
        };
        analytics_cache::put(
            &store,
            &messages_key("fixture", "codex"),
            &make_array(MESSAGES_LOW_WATER),
        )
        .expect("put low-water");
        assert!(
            !messages_backpressured(&store, "fixture", "codex").expect("unpaused at low-water")
        );
        analytics_cache::put(&store, &messages_paused_key("fixture", "codex"), b"1")
            .expect("set paused");
        assert!(messages_backpressured(&store, "fixture", "codex").expect("paused at low-water"));

        analytics_cache::put(
            &store,
            &messages_key("fixture", "codex"),
            &make_array(MESSAGES_LOW_WATER - 1),
        )
        .expect("put below low-water");
        assert!(
            !messages_backpressured(&store, "fixture", "codex").expect("paused below low-water")
        );

        analytics_cache::put(
            &store,
            &messages_key("fixture", "codex"),
            &make_array(MAX_MESSAGES),
        )
        .expect("put at cap");
        assert!(messages_backpressured(&store, "fixture", "codex").expect("at cap"));
    }

    fn r67_state() -> String {
        use base64::Engine as _;
        let mut raw = vec![7u8; 72];
        raw.push(22);
        raw.extend_from_slice(b"R67-SERVER-TAIL-MARKER");
        base64::engine::general_purpose::STANDARD_NO_PAD.encode(raw)
    }

    fn midstate() -> String {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD_NO_PAD.encode([9u8; 72])
    }

    fn cut_codex_print(state: &str, size: u64) -> Value {
        json!({"size":size,"mtimeMs":size,"fileIdentity":"9:1","readThrough":size / 2,
            "readState":{"model":"fixture","provider":"openai","prefixHash":"a".repeat(64),
                "prefixState":state,"archiveBind":"b".repeat(64)},
            "appendState":{"head":"h","tail":"t","parser":{"model":"fixture","prefixState":state}}})
    }

    fn cut_answer(prints: Value) -> Value {
        json!({"kinds":{"codex":{"state":"ok","fingerprints":prints}},
            "rows":[json!({"k":"codex","f":"leaky","m":"model","h":"2026-11-03 03:00","i":5,"n":1,"c":0})]})
    }

    fn scanner_values(store: &Engine) -> Vec<(String, Vec<u8>)> {
        let mut out = Vec::new();
        analytics_cache::rewrite_prefixed(
            store,
            &["live/scanner/", "live/scanner2/", "history/"],
            |key, bytes| {
                out.push((key.to_owned(), bytes.to_vec()));
                Ok(None)
            },
        )
        .expect("list scanner values");
        out
    }

    fn holds(bytes: &[u8], text: &str) -> bool {
        bytes
            .windows(text.len())
            .any(|window| window == text.as_bytes())
    }

    #[test]
    fn r67_a_release_67_prefix_state_is_never_kept_and_a_midstate_is() {
        let old = r67_state();
        let new = midstate();
        assert!(!scan_print::is_midstate_text(&old));
        assert!(scan_print::is_midstate_text(&new));
        let answer = cut_answer(
            json!({"leaky":cut_codex_print(&old, 100),"clean":cut_codex_print(&new, 200)}),
        );

        let mut cache = Cache::default();
        assert!(cache.apply_value("codex", &answer, true, 0));
        let leaky = cache.fingerprints["codex"]["leaky"].to_value();
        assert!(!holds(
            cache.fingerprints["codex"]["leaky"].text().as_bytes(),
            &old
        ));
        assert_eq!(leaky["readState"].get("prefixState"), None);
        assert_eq!(leaky["readState"].get("archiveBind"), None);
        assert_eq!(leaky["readState"]["prefixHash"], json!("a".repeat(64)));
        assert_eq!(leaky["readState"]["model"], json!("fixture"));
        assert_eq!(leaky["appendState"]["parser"].get("prefixState"), None);
        assert_eq!(leaky["readThrough"], json!(50));
        let clean = cache.fingerprints["codex"]["clean"].to_value();
        assert_eq!(
            clean,
            cut_codex_print(&new, 200),
            "a midstate print is kept as written"
        );
        assert!(!holds(&cache.encode().expect("document"), &old));

        let home = tempfile::tempdir().expect("fixture home");
        let store = fixture_store(home.path());
        let mut checkpoint = Checkpoint::load(&store, "fixture").expect("checkpoint");
        checkpoint
            .change(&store, "fixture", 0, None, |change| {
                let mut cache = change.tool("codex")?;
                change.apply("codex", &mut cache, &mut Answer::from_value(&answer), true)?;
                change.put("codex", cache)?;
                Ok(((), true))
            })
            .expect("live change")
            .saved
            .expect("saved")
            .expect("written");
        let values = scanner_values(&store);
        assert!(
            values.iter().any(|(_, bytes)| holds(bytes, &new)),
            "the midstate is stored"
        );
        assert!(
            values.iter().all(|(_, bytes)| !holds(bytes, &old)),
            "no release 67 tail is stored"
        );
        let loaded = Cache::load(&store, "fixture").expect("load");
        assert_eq!(loaded.fingerprints["codex"]["leaky"].to_value(), leaky);
    }

    #[test]
    fn r67_stored_release_67_tail_bytes_are_cleared_everywhere_and_old_builds_still_load() {
        let old = r67_state();
        let new = midstate();
        let home = tempfile::tempdir().expect("fixture home");
        let store = fixture_store(home.path());
        let mut cache = Cache::default();
        cache
            .fingerprints
            .entry("codex".to_owned())
            .or_default()
            .extend(
                Prints::from_value(
                    &json!({"leaky":cut_codex_print(&old, 100),"clean":cut_codex_print(&new, 200)}),
                )
                .0,
            );
        let document = cache.encode_raw().expect("revision 1 document");
        analytics_cache::put(&store, &legacy_key("fixture"), &document).expect("old build save");
        forget_checked();
        let mut migrated = Cache::load(&store, "fixture").expect("migrate");
        migrated.save(&store, "fixture").expect("parts");
        analytics_cache::put(&store, "history/7/fixture/codex", &document).expect("history save");
        analytics_cache::put(
            &store,
            "history/7/fixture/claude",
            br#"{"fingerprints":{},"rows":[]}"#,
        )
        .expect("other history save");
        let leaky_part = part_key("fixture", "codex", bucket("leaky"));
        let before = scanner_values(&store);
        let holding: Vec<&str> = before
            .iter()
            .filter(|(_, bytes)| holds(bytes, &old))
            .map(|(key, _)| key.as_str())
            .collect();
        assert_eq!(
            holding,
            [
                legacy_key("fixture").as_str(),
                leaky_part.as_str(),
                "history/7/fixture/codex"
            ]
        );

        let cleared = clear_codex_tail_bytes(&store).expect("clear");
        assert_eq!(
            cleared,
            [
                legacy_key("fixture"),
                header_key("fixture"),
                leaky_part.clone(),
                "history/7/fixture/codex".to_owned()
            ]
        );
        let after = scanner_values(&store);
        assert!(
            after.iter().all(|(_, bytes)| !holds(bytes, &old)),
            "no tail bytes are left"
        );
        for (key, bytes) in &before {
            let now = &after.iter().find(|(k, _)| k == key).expect("kept key").1;
            if !cleared.contains(key) {
                assert_eq!(now, bytes, "{key} is untouched");
            }
        }
        let expected = cut_codex_print(&old, 100);
        let mut scrubbed = expected.clone();
        scan_print::drop_tail_bytes(&mut scrubbed);
        assert_ne!(scrubbed, expected);

        forget_checked();
        let loaded = Cache::load(&store, "fixture").expect("load parts");
        assert!(
            loaded.saved.parts.values().all(|sum| *sum != [0; 32]),
            "loaded from parts"
        );
        assert_eq!(loaded.fingerprints["codex"]["leaky"].to_value(), scrubbed);
        assert_eq!(
            loaded.fingerprints["codex"]["clean"].to_value(),
            cut_codex_print(&new, 200)
        );
        let legacy = analytics_cache::get(&store, &legacy_key("fixture"))
            .expect("get")
            .expect("document");
        let rolled_back = Cache::decode(&legacy).expect("old build load");
        assert_eq!(
            rolled_back.fingerprints["codex"]["leaky"].to_value(),
            scrubbed
        );
        let history = analytics_cache::get(&store, "history/7/fixture/codex")
            .expect("get")
            .expect("history");
        assert_eq!(
            Cache::decode(&history).expect("history load").fingerprints["codex"]["leaky"]
                .to_value(),
            scrubbed
        );
        let header: Header = serde_json::from_slice(
            &analytics_cache::get(&store, &header_key("fixture"))
                .expect("header")
                .expect("header bytes"),
        )
        .expect("header json");
        assert_eq!(header.migrated_from, Some(hex(&digest(&legacy))));
        Checkpoint::load(&store, "fixture").expect("live load");
        assert!(clear_codex_tail_bytes(&store).expect("again").is_empty());
        assert_eq!(scanner_values(&store), after);
    }

    fn dummy_staged_messages(count: usize) -> Vec<StagedMessage> {
        (0..count)
            .map(|i| StagedMessage {
                message: Message {
                    at: "2026-12-01T00:00:00.000Z".to_string(),
                    key: format!("dummy-{i:010}"),
                    model_raw: "fixture-model".to_string(),
                    input_tokens: 1,
                    output_tokens: 1,
                    ..Message::default()
                },
                claude_mirror: None,
            })
            .collect()
    }

    fn now_ms() -> i64 {
        aac_store::engine::now_ms() as i64
    }

    fn cursor_answer_staged(answer: &Value) -> Vec<StagedMessage> {
        answer["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|m| {
                let at_ms = m["at"].as_i64().unwrap_or(0);
                StagedMessage {
                    message: Message {
                        at: aac_num::ecma::to_iso_string(at_ms)
                            .unwrap_or_else(|| "2026-12-01T00:00:00.000Z".to_string()),
                        key: m["key"].as_str().unwrap_or("").to_string(),
                        model_raw: m["m"].as_str().unwrap_or("").to_string(),
                        input_tokens: m["i"].as_u64().unwrap_or(0),
                        output_tokens: m["o"].as_u64().unwrap_or(0),
                        cache_read_tokens: m["cr"].as_u64().unwrap_or(0),
                        cache_creation_tokens: m["cw"].as_u64().unwrap_or(0),
                        ..Message::default()
                    },
                    claude_mirror: None,
                }
            })
            .collect()
    }

    fn drain_tool_outbox(store: &Engine, host: &str, tool: &str) {
        let (_, saved) = analytics_cache::rewrite(store, |txn| {
            txn.remove(&messages_key(host, tool))?;
            txn.remove(&messages_paused_key(host, tool))?;
            txn.commit();
            Ok(())
        })
        .expect("drain outbox");
        saved.expect("drain commit");
    }

    fn write_cursor_fixture_db(path: &std::path::Path, runs: &[(&str, i64, u64)]) {
        use rusqlite::{Connection, params};
        std::fs::create_dir_all(path.parent().expect("store parent")).expect("store dir");
        let conn = Connection::open(path).expect("cursor db");
        conn.execute_batch(
            "CREATE TABLE runs (run_id TEXT PRIMARY KEY, agent_id TEXT, model TEXT,
             started_at TEXT, finished_at TEXT, usage_json TEXT);",
        )
        .expect("cursor schema");
        for (id, at_ms, input) in runs {
            let iso = aac_num::ecma::to_iso_string(*at_ms).expect("iso");
            let usage = json!({
                "inputTokens": input,
                "outputTokens": 5,
                "cacheReadTokens": 0,
                "cacheWriteTokens": 0,
                "totalTokens": input + 5
            })
            .to_string();
            conn.execute(
                "INSERT INTO runs VALUES (?1, 'fixture-agent', 'fixture-model', ?2, ?3, ?4)",
                params![id, iso, iso, usage],
            )
            .expect("insert run");
        }
    }

    fn checkpoint_prints(store: &Engine, host: &str, kind: &str) -> Value {
        let mut checkpoint = Checkpoint::load(store, host).expect("load checkpoint");
        checkpoint
            .prints(store, host, kind)
            .expect("prints")
            .to_value()
    }

    fn apply_writer_pass(
        store: &Engine,
        host: &str,
        kind: &str,
        answer: &Value,
        cutoff: i64,
    ) -> bool {
        let staged = cursor_answer_staged(answer);
        let mut checkpoint = Checkpoint::load(store, host).expect("load checkpoint");
        let changed = checkpoint
            .change(store, host, cutoff, None, |change| {
                let mut cache = change.tool(kind)?;
                change.apply(kind, &mut cache, &mut Answer::from_value(answer), true)?;
                let accepted = change
                    .stage_tool_messages(kind, &staged, now_ms())?
                    .accepted;
                change.put(kind, cache)?;
                Ok((accepted, true))
            })
            .expect("change checkpoint");
        changed
            .saved
            .expect("checkpoint saved")
            .expect("checkpoint write");
        changed.out
    }

    struct ClaudeLog {
        home: tempfile::TempDir,
        _store_dir: tempfile::TempDir,
        store: Engine,
        writes: u64,
    }

    impl ClaudeLog {
        fn new() -> Self {
            let store_dir = tempfile::tempdir().expect("store dir");
            let store = fixture_store(store_dir.path());
            Self {
                home: tempfile::tempdir().expect("fixture home"),
                _store_dir: store_dir,
                store,
                writes: 0,
            }
        }

        fn write(&mut self, requests: &[u64]) {
            let path = self
                .home
                .path()
                .join(".claude/projects/-home-u-work/s-1.jsonl");
            std::fs::create_dir_all(path.parent().expect("folder")).expect("log folder");
            let text: String = requests
                .iter()
                .map(|request| {
                    let line = json!({
                        "type": "assistant", "timestamp": format!("2026-12-01T10:{:02}:00.000Z", request - 100),
                        "sessionId": "s-1", "requestId": format!("r-{request}"),
                        "message": {"id": format!("m-{request}"), "model": "claude-opus-5-5",
                            "usage": {"input_tokens": request, "output_tokens": 20}}
                    });
                    format!("{line}\n")
                })
                .collect();
            std::fs::write(&path, text).expect("write log");
            self.writes += 1;
            std::fs::File::options()
                .write(true)
                .open(&path)
                .expect("open log")
                .set_modified(
                    std::time::UNIX_EPOCH
                        + std::time::Duration::from_secs(1_796_200_000 + self.writes),
                )
                .expect("write time");
        }

        fn pass(&self, messages: bool) -> (Vec<u64>, bool) {
            let mut prints = json!({"_store": {"settledBefore": {}, "settledSlot": 1}});
            prints["claude"] = checkpoint_prints(&self.store, "fixture", "claude");
            let request = aac_usage::protocol::parse_request(
                json!({"kinds": ["claude"], "minDateMs": 0, "messages": messages, "cwd": false, "fingerprints": prints})
                    .to_string()
                    .as_bytes(),
            )
            .expect("request");
            let home = self.home.path();
            let env = aac_usage::discover::Env::from([
                ("HOME".into(), home.to_string_lossy().into_owned()),
                (
                    "CCS_HOME".into(),
                    home.join("ccs").to_string_lossy().into_owned(),
                ),
                ("PATH".into(), String::new()),
            ]);
            let answer = aac_usage::protocol::scan(&request, home, &env);
            let sent = answer["messages"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|message| message["i"].as_u64().expect("input tokens"))
                .collect();
            let accepted = apply_writer_pass(&self.store, "fixture", "claude", &answer, 0);
            (sent, accepted)
        }

        fn outbox(&self, messages: usize) {
            let messages = serde_json::to_vec(&dummy_staged_messages(messages)).expect("outbox");
            analytics_cache::put(&self.store, &messages_key("fixture", "claude"), &messages)
                .expect("fill outbox");
        }

        fn after_a_busy_pass(before: &[u64], after: &[u64], messages: bool) -> Vec<u64> {
            let mut log = Self::new();
            log.write(before);
            assert_eq!(log.pass(true), (before.to_vec(), true));
            log.outbox(MAX_MESSAGES);
            log.write(after);
            assert!(!log.pass(messages).1, "the outbox is full");
            log.outbox(0);
            let (sent, accepted) = log.pass(true);
            assert!(accepted, "the outbox is empty");
            assert_eq!(log.pass(true), (Vec::new(), true), "everything was sent");
            sent
        }
    }

    #[test]
    fn a_request_that_moved_up_in_a_pass_with_a_full_outbox_is_sent_afterwards() {
        for messages in [true, false] {
            assert_eq!(
                ClaudeLog::after_a_busy_pass(
                    &[100, 101, 102, 103],
                    &[100, 101, 102, 104, 105],
                    messages
                ),
                [100, 101, 102, 104, 105],
                "messages asked for in the busy pass: {messages}"
            );
        }
    }

    #[test]
    fn a_log_that_only_grew_in_a_pass_with_a_full_outbox_sends_only_what_is_new() {
        for messages in [true, false] {
            assert_eq!(
                ClaudeLog::after_a_busy_pass(
                    &[100, 101, 102, 103],
                    &[100, 101, 102, 103, 104, 105],
                    messages
                ),
                [104, 105],
                "messages asked for in the busy pass: {messages}"
            );
        }
    }

    #[test]
    fn a_kept_place_and_its_proof_stay_together_until_the_place_goes() {
        let print = |size: u64, at: u64, start: &str| {
            json!({
                "pathKey": "pk-1", "size": size, "mtimeMs": at, "newestUsageMs": at,
                "head": start, "tail": format!("tail-{at}"),
                "msgThrough": size, "msgHead": format!("proof-{at}")
            })
        };
        let keep = |fresh: Value, old: &Print| {
            keep_old_message_cursor(
                "claude",
                Print::from_value(&fresh),
                Some(old),
                MessageCursors::Backpressured,
                0,
            )
        };
        let sent = Print::from_value(&print(500, 50, "start"));
        let untouched = keep(print(500, 50, "start"), &sent).to_value();
        assert_eq!(untouched["msgHead"], json!("proof-50"), "{untouched}");
        let grown = keep(print(700, 60, "start"), &sent);
        let still_busy = keep(print(700, 60, "start"), &grown);
        let grown_again = keep(print(900, 70, "start"), &still_busy);
        for kept in [&grown, &still_busy, &grown_again] {
            let value = kept.to_value();
            assert_eq!(value["msgThrough"], json!(500), "{value}");
            assert_eq!(
                value["msgHead"],
                json!({"place": "proof-50", "size": 500, "tail": "tail-50"}),
                "{value}"
            );
            assert!(!scan_print::settled(&kept.fields(), 100), "{value}");
        }
        for fresh in [print(400, 80, "start"), print(900, 80, "another start")] {
            let value = keep(fresh, &grown_again).to_value();
            assert_eq!(value["msgThrough"], json!(0), "{value}");
            assert!(value.get("msgHead").is_none(), "{value}");
        }
    }

    #[test]
    fn deleted_cursor_store_during_refused_write_exposes_surviving_copy() {
        let home = tempfile::tempdir().expect("fixture home");
        let store_dir = tempfile::tempdir().expect("store dir");
        let store = fixture_store(store_dir.path());
        let now = aac_store::engine::now_ms() as i64;
        let t0 = now - 2 * 3_600_000;
        let orig = home
            .path()
            .join(".cursor/projects/a-original/sdk-agent-store/s1/index.db");
        let copy = home
            .path()
            .join(".cursor/projects/b-copy/sdk-agent-store/s2/index.db");
        write_cursor_fixture_db(
            &orig,
            &[("shared-run", t0, 100), ("keeper-run", t0 + 1000, 50)],
        );
        write_cursor_fixture_db(&copy, &[("shared-run", t0, 160)]);
        let env = aac_usage::discover::Env::from([
            ("HOME".into(), home.path().to_string_lossy().into_owned()),
            ("PATH".into(), String::new()),
        ]);
        let scan_cursor = |messages: bool| {
            let prior = checkpoint_prints(&store, "fixture", "cursor");
            let wire = json!({
                "kinds": ["cursor"],
                "minDateMs": 0,
                "messages": messages,
                "fingerprints": {
                    "_store": {"cursorIncremental": true},
                    "cursor": prior,
                }
            });
            let req =
                aac_usage::protocol::parse_request(wire.to_string().as_bytes()).expect("parse req");
            aac_usage::protocol::scan(&req, home.path(), &env)
        };

        let pass1 = scan_cursor(true);
        assert_eq!(pass1["messages"].as_array().expect("p1 msgs").len(), 2);
        assert!(apply_writer_pass(&store, "fixture", "cursor", &pass1, 0));

        std::fs::remove_dir_all(home.path().join(".cursor/projects/a-original"))
            .expect("delete original store");
        let full_outbox = serde_json::to_vec(&dummy_staged_messages(MAX_MESSAGES)).expect("full");
        analytics_cache::put(&store, &messages_key("fixture", "cursor"), &full_outbox)
            .expect("fill outbox");

        let pass2 = scan_cursor(true);
        assert_eq!(pass2["kinds"]["cursor"]["cursorSnapshot"], "whole");
        assert!(!apply_writer_pass(&store, "fixture", "cursor", &pass2, 0));

        drain_tool_outbox(&store, "fixture", "cursor");
        let pass3 = scan_cursor(true);
        let shared = aac_usage::util::sha256_hex(b"aac-msg-v1:cursor:shared-run")[..16].to_string();
        assert!(
            pass3["messages"]
                .as_array()
                .expect("p3 msgs")
                .iter()
                .any(|m| m["key"] == shared.as_str() && m["i"].as_u64() == Some(160)),
            "{pass3}"
        );
        assert!(apply_writer_pass(&store, "fixture", "cursor", &pass3, 0));

        let pass4 = scan_cursor(true);
        assert!(
            pass4["messages"].as_array().expect("p4 msgs").is_empty(),
            "{pass4}"
        );
    }

    #[test]
    fn deleted_cursor_store_during_paused_pass_exposes_surviving_copy() {
        let home = tempfile::tempdir().expect("fixture home");
        let store_dir = tempfile::tempdir().expect("store dir");
        let store = fixture_store(store_dir.path());
        let now = aac_store::engine::now_ms() as i64;
        let t0 = now - 2 * 3_600_000;
        let orig = home
            .path()
            .join(".cursor/projects/a-original/sdk-agent-store/s1/index.db");
        let copy = home
            .path()
            .join(".cursor/projects/b-copy/sdk-agent-store/s2/index.db");
        write_cursor_fixture_db(
            &orig,
            &[("shared-run", t0, 100), ("keeper-run", t0 + 1000, 50)],
        );
        write_cursor_fixture_db(&copy, &[("shared-run", t0, 160)]);
        let env = aac_usage::discover::Env::from([
            ("HOME".into(), home.path().to_string_lossy().into_owned()),
            ("PATH".into(), String::new()),
        ]);
        let scan_cursor = |messages: bool| {
            let prior = checkpoint_prints(&store, "fixture", "cursor");
            let wire = json!({
                "kinds": ["cursor"],
                "minDateMs": 0,
                "messages": messages,
                "fingerprints": {
                    "_store": {"cursorIncremental": true},
                    "cursor": prior,
                }
            });
            let req =
                aac_usage::protocol::parse_request(wire.to_string().as_bytes()).expect("parse req");
            aac_usage::protocol::scan(&req, home.path(), &env)
        };

        let pass1 = scan_cursor(true);
        assert_eq!(pass1["messages"].as_array().expect("p1 msgs").len(), 2);
        assert!(apply_writer_pass(&store, "fixture", "cursor", &pass1, 0));

        std::fs::remove_dir_all(home.path().join(".cursor/projects/a-original"))
            .expect("delete original store");
        let low_water =
            serde_json::to_vec(&dummy_staged_messages(MESSAGES_LOW_WATER)).expect("low water");
        analytics_cache::put(&store, &messages_key("fixture", "cursor"), &low_water)
            .expect("fill low water");
        analytics_cache::put(&store, &messages_paused_key("fixture", "cursor"), b"1")
            .expect("pause outbox");

        let pass2 = scan_cursor(false);
        assert!(!apply_writer_pass(&store, "fixture", "cursor", &pass2, 0));

        drain_tool_outbox(&store, "fixture", "cursor");
        let pass3 = scan_cursor(true);
        let shared = aac_usage::util::sha256_hex(b"aac-msg-v1:cursor:shared-run")[..16].to_string();
        assert!(
            pass3["messages"]
                .as_array()
                .expect("p3 msgs")
                .iter()
                .any(|m| m["key"] == shared.as_str() && m["i"].as_u64() == Some(160)),
            "{pass3}"
        );
        assert!(apply_writer_pass(&store, "fixture", "cursor", &pass3, 0));

        let pass4 = scan_cursor(true);
        assert!(
            pass4["messages"].as_array().expect("p4 msgs").is_empty(),
            "{pass4}"
        );
    }

    #[test]
    fn widened_sqlite_window_during_refused_write_rewinds_message_cursor() {
        use rusqlite::{Connection, params};
        let home = tempfile::tempdir().expect("fixture home");
        let store_dir = tempfile::tempdir().expect("store dir");
        let store = fixture_store(store_dir.path());
        let db = home.path().join(".local/share/devin/cli/sessions.db");
        std::fs::create_dir_all(db.parent().expect("devin parent")).expect("devin dir");
        let now = aac_store::engine::now_ms() as i64;
        let t_old = (now - 10 * 3_600_000) / 1000;
        let t_new = (now - 2 * 3_600_000) / 1000;
        let narrow = now - 5 * 3_600_000;
        let conn = Connection::open(&db).expect("devin db");
        conn.execute_batch(
            "CREATE TABLE sessions (id TEXT PRIMARY KEY, working_directory TEXT, model TEXT);
             CREATE TABLE message_nodes (row_id INTEGER PRIMARY KEY, session_id TEXT,
               chat_message TEXT, created_at INTEGER);
             INSERT INTO sessions VALUES ('devin-s1', '/home/u/proj', 'swe-2-max');",
        )
        .expect("devin schema");
        let insert_reply = |row_id: i64, msg_id: &str, secs: i64, input: u64| {
            let iso = aac_num::ecma::to_iso_string(secs * 1000).expect("iso");
            let msg = json!({
                "message_id": msg_id,
                "role": "assistant",
                "metadata": {
                    "created_at": iso,
                    "generation_model": "swe-2-max",
                    "request_id": format!("req-{msg_id}"),
                    "metrics": {
                        "input_tokens": input,
                        "output_tokens": 10,
                        "cache_read_tokens": 0,
                        "cache_creation_tokens": 0
                    }
                }
            })
            .to_string();
            conn.execute(
                "INSERT INTO message_nodes VALUES (?1, 'devin-s1', ?2, ?3)",
                params![row_id, msg, secs],
            )
            .expect("insert reply");
        };
        insert_reply(1, "m0", t_old, 100);
        insert_reply(2, "m1", t_new, 200);
        drop(conn);

        let env = aac_usage::discover::Env::from([
            ("HOME".into(), home.path().to_string_lossy().into_owned()),
            ("PATH".into(), String::new()),
        ]);
        let scan_devin = |min_date_ms: i64| {
            let prior = checkpoint_prints(&store, "fixture", "devin");
            let wire = json!({
                "kinds": ["devin"],
                "minDateMs": min_date_ms,
                "messages": true,
                "fingerprints": {"devin": prior}
            });
            let req =
                aac_usage::protocol::parse_request(wire.to_string().as_bytes()).expect("parse req");
            aac_usage::protocol::scan(&req, home.path(), &env)
        };

        let pass1 = scan_devin(narrow);
        assert_eq!(pass1["messages"].as_array().expect("p1 msgs").len(), 1);
        assert!(apply_writer_pass(
            &store, "fixture", "devin", &pass1, narrow
        ));

        let full_outbox = serde_json::to_vec(&dummy_staged_messages(MAX_MESSAGES)).expect("full");
        analytics_cache::put(&store, &messages_key("fixture", "devin"), &full_outbox)
            .expect("fill outbox");
        let pass2 = scan_devin(0);
        assert_eq!(pass2["messages"].as_array().expect("p2 msgs").len(), 2);
        assert!(!apply_writer_pass(&store, "fixture", "devin", &pass2, 0));

        drain_tool_outbox(&store, "fixture", "devin");
        let pass3 = scan_devin(0);
        let m0 = aac_usage::util::sha256_hex(b"aac-msg-v1:devin:devin-s1:m0")[..16].to_string();
        assert!(
            pass3["messages"]
                .as_array()
                .expect("p3 msgs")
                .iter()
                .any(|m| m["key"] == m0.as_str()),
            "{pass3}"
        );
    }

    #[test]
    fn paused_cursor_pass_preserves_headless_msg_through_across_head_flip() {
        let home = tempfile::tempdir().expect("fixture home");
        let store_dir = tempfile::tempdir().expect("store dir");
        let store = fixture_store(store_dir.path());
        let now = aac_store::engine::now_ms() as i64;
        let t0 = now - 2 * 3_600_000;
        let db = home
            .path()
            .join(".cursor/projects/a-project/sdk-agent-store/s1/index.db");
        write_cursor_fixture_db(
            &db,
            &[
                ("run-1", t0, 100),
                ("run-2", t0 + 1000, 110),
                ("run-3", t0 + 2000, 120),
            ],
        );
        let env = aac_usage::discover::Env::from([
            ("HOME".into(), home.path().to_string_lossy().into_owned()),
            ("PATH".into(), String::new()),
        ]);
        let req_for = |messages: bool, prior: Value| {
            let wire = json!({
                "kinds": ["cursor"],
                "minDateMs": 0,
                "messages": messages,
                "fingerprints": {
                    "_store": {"cursorIncremental": true},
                    "cursor": prior,
                }
            });
            aac_usage::protocol::parse_request(wire.to_string().as_bytes()).expect("parse req")
        };
        let full =
            aac_usage::protocol::scan_owned_bytes(req_for(true, json!({})), home.path(), &env);
        let hours =
            aac_usage::protocol::scan_owned_bytes(req_for(false, json!({})), home.path(), &env);
        let mut lo = hours.len();
        let mut hi = full.len();
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let bytes = aac_usage::protocol::scan_persistent_bounded_bytes(
                req_for(true, json!({})),
                home.path(),
                &env,
                mid,
            );
            let parsed: Value = serde_json::from_slice(&bytes).expect("parse bounded");
            let got = parsed["messages"].as_array().map_or(0, Vec::len);
            if got < 1 {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let pass1_bytes = aac_usage::protocol::scan_persistent_bounded_bytes(
            req_for(true, json!({})),
            home.path(),
            &env,
            lo,
        );
        let pass1: Value = serde_json::from_slice(&pass1_bytes).expect("parse pass1");
        assert_eq!(pass1["messagesCut"], true, "{pass1}");
        assert_eq!(pass1["messages"].as_array().expect("p1 msgs").len(), 1);
        assert!(apply_writer_pass(&store, "fixture", "cursor", &pass1, 0));

        let saved1 = checkpoint_prints(&store, "fixture", "cursor");
        let fp1 = saved1
            .as_object()
            .expect("prints")
            .values()
            .next()
            .expect("print");
        assert_eq!(fp1["msgThrough"].as_u64(), Some(2), "{fp1}");
        assert!(fp1.get("msgHead").is_none(), "{fp1}");

        let low_water =
            serde_json::to_vec(&dummy_staged_messages(MESSAGES_LOW_WATER)).expect("low water");
        analytics_cache::put(&store, &messages_key("fixture", "cursor"), &low_water)
            .expect("fill low water");
        analytics_cache::put(&store, &messages_paused_key("fixture", "cursor"), b"1")
            .expect("pause outbox");

        let pass2 = aac_usage::protocol::scan(
            &req_for(false, checkpoint_prints(&store, "fixture", "cursor")),
            home.path(),
            &env,
        );
        assert!(!apply_writer_pass(&store, "fixture", "cursor", &pass2, 0));

        let saved2 = checkpoint_prints(&store, "fixture", "cursor");
        let fp2 = saved2
            .as_object()
            .expect("prints2")
            .values()
            .next()
            .expect("print2");
        assert_eq!(fp2["msgThrough"].as_u64(), Some(2), "{fp2}");
        assert!(fp2.get("msgHead").is_none(), "{fp2}");
    }

    #[test]
    fn aged_out_cursor_copy_during_refused_write_exposes_surviving_copy() {
        let home = tempfile::tempdir().expect("fixture home");
        let store_dir = tempfile::tempdir().expect("store dir");
        let store = fixture_store(store_dir.path());
        let now = aac_store::engine::now_ms() as i64;
        let orig = home
            .path()
            .join(".cursor/projects/a-original/sdk-agent-store/s1/index.db");
        let copy = home
            .path()
            .join(".cursor/projects/b-copy/sdk-agent-store/s2/index.db");
        write_cursor_fixture_db(
            &orig,
            &[
                ("shared-run", now - 10 * 3_600_000, 100),
                ("keeper-run", now - 2 * 3_600_000, 50),
            ],
        );
        write_cursor_fixture_db(&copy, &[("shared-run", now - 3 * 3_600_000, 160)]);
        let env = aac_usage::discover::Env::from([
            ("HOME".into(), home.path().to_string_lossy().into_owned()),
            ("PATH".into(), String::new()),
        ]);
        let scan_cursor = |min_date_ms: i64| {
            let prior = checkpoint_prints(&store, "fixture", "cursor");
            let wire = json!({
                "kinds": ["cursor"],
                "minDateMs": min_date_ms,
                "messages": true,
                "fingerprints": {
                    "_store": {"cursorIncremental": true},
                    "cursor": prior,
                }
            });
            let req =
                aac_usage::protocol::parse_request(wire.to_string().as_bytes()).expect("parse req");
            aac_usage::protocol::scan(&req, home.path(), &env)
        };

        let wide = now - 24 * 3_600_000;
        let narrow = now - 5 * 3_600_000;
        let pass1 = scan_cursor(wide);
        assert_eq!(pass1["messages"].as_array().expect("p1 msgs").len(), 2);
        assert!(apply_writer_pass(&store, "fixture", "cursor", &pass1, wide));

        let full_outbox = serde_json::to_vec(&dummy_staged_messages(MAX_MESSAGES)).expect("full");
        analytics_cache::put(&store, &messages_key("fixture", "cursor"), &full_outbox)
            .expect("fill outbox");
        let pass2 = scan_cursor(narrow);
        assert!(!apply_writer_pass(
            &store, "fixture", "cursor", &pass2, narrow
        ));

        drain_tool_outbox(&store, "fixture", "cursor");
        let pass3 = scan_cursor(narrow);
        let shared = aac_usage::util::sha256_hex(b"aac-msg-v1:cursor:shared-run")[..16].to_string();
        assert!(
            pass3["messages"]
                .as_array()
                .expect("p3 msgs")
                .iter()
                .any(|m| m["key"] == shared.as_str() && m["i"].as_u64() == Some(160)),
            "{pass3}"
        );
    }

    #[test]
    fn refused_write_drops_r67_tail_bytes_while_keeping_message_cursor() {
        let old = r67_state();
        let store_dir = tempfile::tempdir().expect("store dir");
        let store = fixture_store(store_dir.path());
        let seed_codex = json!({
            "kinds": {"codex": {"state": "ok", "fingerprints": {
                "leaky": {
                    "size": 100,
                    "mtimeMs": 100,
                    "head": "h",
                    "tail": "t",
                    "fileIdentity": "9:1",
                    "msgThrough": 42,
                    "msgHead": "prior-head"
                }
            }}},
            "rows": []
        });
        assert!(apply_writer_pass(
            &store,
            "fixture",
            "codex",
            &seed_codex,
            0
        ));

        let full_outbox = serde_json::to_vec(&dummy_staged_messages(MAX_MESSAGES)).expect("full");
        analytics_cache::put(&store, &messages_key("fixture", "codex"), &full_outbox)
            .expect("fill codex outbox");

        let mut leaky = cut_codex_print(&old, 100);
        leaky["head"] = json!("h");
        leaky["tail"] = json!("t");
        leaky["msgThrough"] = json!(100);
        leaky["msgHead"] = json!("new-head");
        let refused_codex = cut_answer(json!({"leaky": leaky}));
        assert!(!apply_writer_pass(
            &store,
            "fixture",
            "codex",
            &refused_codex,
            0
        ));

        let saved_codex = checkpoint_prints(&store, "fixture", "codex");
        assert_eq!(
            saved_codex["leaky"]["msgThrough"],
            json!(42),
            "{saved_codex}"
        );
        assert_eq!(
            saved_codex["leaky"]["msgHead"],
            json!("prior-head"),
            "{saved_codex}"
        );
        assert_eq!(saved_codex["leaky"]["readState"].get("prefixState"), None);
        assert_eq!(saved_codex["leaky"]["readState"].get("archiveBind"), None);
        assert_eq!(
            saved_codex["leaky"]["appendState"]["parser"].get("prefixState"),
            None
        );
        assert!(
            scanner_values(&store)
                .iter()
                .all(|(_, bytes)| !holds(bytes, &old)),
            "no release 67 tail bytes stored on refused codex write"
        );

        let seed_cursor = json!({
            "kinds": {"cursor": {"state": "ok", "cursorSnapshot": "whole", "fingerprints": {
                "a-orig": {
                    "size": 4096,
                    "mtimeMs": 10,
                    "head": "schema",
                    "tail": "t1",
                    "fileIdentity": "1:1",
                    "readThrough": 2,
                    "msgThrough": 3,
                    "msgHead": "t1"
                },
                "b-copy": {
                    "size": 4096,
                    "mtimeMs": 10,
                    "head": "schema",
                    "tail": "t2",
                    "fileIdentity": "1:2",
                    "readThrough": 2,
                    "msgThrough": 3,
                    "msgHead": "t2",
                    "msgCopies": true
                }
            }}},
            "rows": []
        });
        assert!(apply_writer_pass(
            &store,
            "fixture",
            "cursor",
            &seed_cursor,
            0
        ));
        analytics_cache::put(&store, &messages_key("fixture", "cursor"), &full_outbox)
            .expect("fill cursor outbox");

        let refused_cursor = json!({
            "kinds": {"cursor": {"state": "ok", "cursorSnapshot": "whole", "fingerprints": {
                "b-copy": {
                    "size": 4096,
                    "mtimeMs": 10,
                    "head": "schema",
                    "tail": "t2",
                    "fileIdentity": "1:2",
                    "readThrough": 2,
                    "msgThrough": 5,
                    "msgHead": "t2",
                    "msgCopies": true,
                    "readState": {
                        "prefixState": old,
                        "archiveBind": "b".repeat(64)
                    }
                }
            }}},
            "rows": []
        });
        assert!(!apply_writer_pass(
            &store,
            "fixture",
            "cursor",
            &refused_cursor,
            0
        ));

        let saved_cursor = checkpoint_prints(&store, "fixture", "cursor");
        assert_eq!(
            saved_cursor["b-copy"]["msgThrough"],
            json!(0),
            "{saved_cursor}"
        );
        assert!(
            saved_cursor["b-copy"].get("msgHead").is_none(),
            "{saved_cursor}"
        );
        assert_eq!(
            saved_cursor["b-copy"]["readState"].get("prefixState"),
            None,
            "{saved_cursor}"
        );
        assert_eq!(
            saved_cursor["b-copy"]["readState"].get("archiveBind"),
            None,
            "{saved_cursor}"
        );
        assert!(
            scanner_values(&store)
                .iter()
                .all(|(_, bytes)| !holds(bytes, &old)),
            "no release 67 tail bytes stored on refused cursor rewind"
        );
    }

    #[test]
    fn refused_write_on_unchanged_cursor_copy_store_and_unrelated_store_keeps_cursors() {
        let home = tempfile::tempdir().expect("fixture home");
        let store_dir = tempfile::tempdir().expect("store dir");
        let store = fixture_store(store_dir.path());
        let now = aac_store::engine::now_ms() as i64;
        let t0 = now - 2 * 3_600_000;
        let orig = home
            .path()
            .join(".cursor/projects/a-original/sdk-agent-store/s1/index.db");
        let copy = home
            .path()
            .join(".cursor/projects/b-copy/sdk-agent-store/s2/index.db");
        let indep = home
            .path()
            .join(".cursor/projects/c-indep/sdk-agent-store/s3/index.db");
        write_cursor_fixture_db(&orig, &[("shared-run", t0, 100)]);
        write_cursor_fixture_db(&copy, &[("shared-run", t0, 160)]);
        write_cursor_fixture_db(&indep, &[("solo-run", t0, 75)]);
        let env = aac_usage::discover::Env::from([
            ("HOME".into(), home.path().to_string_lossy().into_owned()),
            ("PATH".into(), String::new()),
        ]);
        let scan_cursor = || {
            let prior = checkpoint_prints(&store, "fixture", "cursor");
            let wire = json!({
                "kinds": ["cursor"],
                "minDateMs": 0,
                "messages": true,
                "fingerprints": {
                    "_store": {"cursorIncremental": true},
                    "cursor": prior,
                }
            });
            let req =
                aac_usage::protocol::parse_request(wire.to_string().as_bytes()).expect("parse req");
            aac_usage::protocol::scan(&req, home.path(), &env)
        };

        let pass1 = scan_cursor();
        assert_eq!(pass1["messages"].as_array().expect("p1 msgs").len(), 2);
        assert!(apply_writer_pass(&store, "fixture", "cursor", &pass1, 0));

        let conn = rusqlite::Connection::open(&orig).expect("open orig");
        let iso = aac_num::ecma::to_iso_string(t0 + 5_000).expect("iso");
        let usage = json!({
            "inputTokens": 40,
            "outputTokens": 5,
            "cacheReadTokens": 0,
            "cacheWriteTokens": 0,
            "totalTokens": 45
        })
        .to_string();
        conn.execute(
            "INSERT INTO runs VALUES ('extra-run', 'fixture-agent', 'fixture-model', ?1, ?1, ?2)",
            rusqlite::params![iso, usage],
        )
        .expect("append run");
        drop(conn);

        let full_outbox = serde_json::to_vec(&dummy_staged_messages(MAX_MESSAGES)).expect("full");
        analytics_cache::put(&store, &messages_key("fixture", "cursor"), &full_outbox)
            .expect("fill outbox");
        let pass2 = scan_cursor();
        assert!(!apply_writer_pass(&store, "fixture", "cursor", &pass2, 0));

        drain_tool_outbox(&store, "fixture", "cursor");
        let pass3 = scan_cursor();
        let extra_key =
            aac_usage::util::sha256_hex(b"aac-msg-v1:cursor:extra-run")[..16].to_string();
        let p3_msgs = pass3["messages"].as_array().expect("p3 msgs");
        assert_eq!(p3_msgs.len(), 1, "{pass3}");
        assert_eq!(p3_msgs[0]["key"], extra_key.as_str(), "{pass3}");
        assert!(apply_writer_pass(&store, "fixture", "cursor", &pass3, 0));

        std::fs::remove_dir_all(home.path().join(".cursor/projects/a-original"))
            .expect("delete orig");
        analytics_cache::put(&store, &messages_key("fixture", "cursor"), &full_outbox)
            .expect("fill outbox 2");
        let pass4 = scan_cursor();
        assert!(!apply_writer_pass(&store, "fixture", "cursor", &pass4, 0));

        let saved4 = checkpoint_prints(&store, "fixture", "cursor");
        let copy_key = aac_usage::util::filekey("cursor", &copy);
        let indep_key = aac_usage::util::filekey("cursor", &indep);
        assert_eq!(
            saved4[&copy_key]["msgThrough"].as_u64(),
            Some(0),
            "{saved4}"
        );
        assert!(
            saved4[&indep_key]["msgThrough"]
                .as_u64()
                .is_some_and(|n| n > 0),
            "{saved4}"
        );

        drain_tool_outbox(&store, "fixture", "cursor");
        let pass5 = scan_cursor();
        let shared_key =
            aac_usage::util::sha256_hex(b"aac-msg-v1:cursor:shared-run")[..16].to_string();
        let p5_msgs = pass5["messages"].as_array().expect("p5 msgs");
        assert_eq!(p5_msgs.len(), 1, "{pass5}");
        assert_eq!(p5_msgs[0]["key"], shared_key.as_str(), "{pass5}");
        assert_eq!(p5_msgs[0]["i"].as_u64(), Some(160), "{pass5}");
    }

    #[test]
    fn r74_wincodex_request_packs_ten_thousand_unsettled_prints_and_preserves_appends() {
        let home = tempfile::tempdir().expect("fixture home");
        let dir = home.path().join(".codex/sessions/2026/11/15");
        std::fs::create_dir_all(&dir).expect("create dir");
        let real_id = "11111111-1111-4111-8111-111111111111";
        let real_path = dir.join(format!("rollout-2026-11-15T13-00-00-{real_id}.jsonl"));
        {
            let mut file = std::fs::File::create(&real_path).expect("create rollout");
            writeln!(
                file,
                "{}",
                json!({"type":"session_meta","payload":{"id":real_id,"originator":"codex_cli_rs","cli_version":"1"}})
            )
            .expect("meta");
            writeln!(
                file,
                "{}",
                json!({"type":"turn_context","payload":{"model":"gpt-6.1-sol"}})
            )
            .expect("turn");
            writeln!(
                file,
                "{}",
                json!({"timestamp":"2026-11-15T13:00:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":100,"output_tokens":10}}}})
            )
            .expect("usage");
        }
        let env = aac_usage::discover::Env::from([
            ("HOME".into(), home.path().to_string_lossy().into_owned()),
            ("PATH".into(), String::new()),
        ]);
        let initial_req = aac_usage::protocol::parse_request(
            json!({
                "kinds": ["codex"],
                "minDateMs": 0,
                "messages": true,
                "cwd": false,
                "fingerprints": {"_store": {"settledBefore": {"codex": 1_000_000}, "settledSlot": 1}}
            })
            .to_string()
            .as_bytes(),
        )
        .expect("parse initial");
        let pass1 = aac_usage::protocol::scan(&initial_req, home.path(), &env);
        let pass1_prints = pass1["kinds"]["codex"]["fingerprints"]
            .as_object()
            .expect("pass1 prints");
        let (real_key, real_print) = pass1_prints
            .iter()
            .next()
            .map(|(k, v)| (k.clone(), v.clone()))
            .expect("real print");

        let mut raw_codex = Map::new();
        raw_codex.insert(real_key.clone(), real_print);
        let mut expected_keys = vec![real_key.clone()];
        let pad_head = "a".repeat(64);
        let pad_tail = "b".repeat(64);
        let v2_head = format!(
            "codex-message-prefix-v2:2048:{}:{}:bind:{}",
            "c".repeat(32),
            "d".repeat(128),
            "e".repeat(32)
        );
        let resume_key = aac_usage::util::sha256_hex(b"wincodex-resume-file");
        for i in 0..10_000u64 {
            let key = if i == 0 {
                resume_key.clone()
            } else {
                aac_usage::util::sha256_hex(format!("wincodex-unsettled-{i}").as_bytes())
            };
            let mut entry = json!({
                "newestUsageMs": 2_000_000 + i,
                "size": 2048 + i,
                "mtimeMs": 2_000_000 + i,
                "head": pad_head,
                "tail": pad_tail,
                "pathKey": aac_usage::util::sha256_hex(format!("path-{i}").as_bytes()),
                "fileIdentity": format!("fd00:{i:x}"),
                "msgThrough": 2048,
                "msgHead": v2_head,
                "appendState": {
                    "head": pad_head,
                    "tail": pad_tail,
                    "parser": {
                        "model": "gpt-6.1-sol",
                        "provider": "openai",
                        "previous": [100.0, 10.0, 0.0, 0.0],
                        "sessionDigest": format!("{i:016x}")
                    }
                }
            });
            if i == 0 {
                entry["readThrough"] = json!(512);
                entry["readState"] = json!({"model": "gpt-6.1-sol"});
            }
            raw_codex.insert(key.clone(), entry);
            expected_keys.push(key);
        }
        for i in 0..50u64 {
            let key = aac_usage::util::sha256_hex(format!("wincodex-settled-{i}").as_bytes());
            raw_codex.insert(
                key.clone(),
                json!({
                    "newestUsageMs": 100 + i,
                    "size": 1024,
                    "mtimeMs": 100 + i,
                    "head": pad_head,
                    "tail": pad_tail,
                    "pathKey": aac_usage::util::sha256_hex(format!("settled-path-{i}").as_bytes()),
                    "fileIdentity": format!("fd01:{i:x}"),
                    "msgThrough": 1024,
                    "msgHead": v2_head,
                    "appendState": {"head": pad_head, "tail": pad_tail}
                }),
            );
            expected_keys.push(key);
        }

        let raw_size = json_len(&raw_codex);
        assert!(
            raw_size > REQUEST_BYTES,
            "fixture must exceed 8 MiB: {raw_size}"
        );
        let fingerprints = Fingerprints::from_value(&json!({"codex": Value::Object(raw_codex)}));
        let kinds = ["codex".to_owned()];
        let args = super::super::scan_request(&kinds, 0, json!({}), false, None, true);
        let settled_before = [("codex".to_owned(), 1_000_000u64)].into_iter().collect();
        let batches = requests(args, &kinds, &fingerprints, &settled_before, 600_000);
        assert_eq!(batches.len(), 1);
        let scan_args = batches[0]
            .1
            .as_ref()
            .expect("packed codex request must fit");
        assert!(scan_args.text.get().len() <= REQUEST_BYTES);
        assert!(scan_args.packed.contains("codex"));
        let parsed = aac_usage::protocol::parse_request(scan_args.text.get().as_bytes())
            .expect("agent parses packed overflow request");
        for key in &expected_keys {
            assert!(
                parsed.prior.get("codex", key).is_some(),
                "saved print dropped before reaching agent: {key}"
            );
        }
        assert_eq!(
            parsed
                .prior
                .get("codex", &resume_key)
                .and_then(|p| p.read_through()),
            Some(512)
        );

        {
            let mut file = std::fs::OpenOptions::new()
                .append(true)
                .open(&real_path)
                .expect("append rollout");
            writeln!(
                file,
                "{}",
                json!({"timestamp":"2026-11-15T14:00:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":175,"output_tokens":25}}}})
            )
            .expect("append usage");
        }
        let pass2 = aac_usage::protocol::scan(&parsed, home.path(), &env);
        assert_eq!(pass2["kinds"]["codex"]["settledPacked"], true);
        let added_input: i64 = pass2["rows"]
            .as_array()
            .expect("pass2 rows")
            .iter()
            .filter_map(|r| r["i"].as_i64())
            .sum();
        assert_eq!(
            added_input, 75,
            "packed unsettled file must still detect appends: {pass2}"
        );
        assert_eq!(
            pass2["messages"].as_array().expect("pass2 msgs").len(),
            1,
            "packed unsettled file must emit appended message: {pass2}"
        );
    }

    #[test]
    fn r74_wincodex_partial_answer_omitting_unchanged_prints_keeps_all_saved_files_and_rows() {
        let home = tempfile::tempdir().expect("fixture home");
        let store_dir = tempfile::tempdir().expect("store dir");
        let store = fixture_store(store_dir.path());
        let dir = home.path().join(".codex/sessions/2026/11/15");
        std::fs::create_dir_all(&dir).expect("create dir");
        let mut appended_path = std::path::PathBuf::new();
        for i in 0..40usize {
            let id = format!("22222222-2222-4222-8222-{i:012}");
            let path = dir.join(format!("rollout-2026-11-15T13-00-00-{id}.jsonl"));
            let mut file = std::fs::File::create(&path).expect("create rollout");
            writeln!(
                file,
                "{}",
                json!({"type":"session_meta","payload":{"id":id,"originator":"codex_cli_rs","cli_version":"1"}})
            )
            .expect("meta");
            writeln!(
                file,
                "{}",
                json!({"type":"turn_context","payload":{"model":"gpt-6.1-sol"}})
            )
            .expect("turn");
            writeln!(
                file,
                "{}",
                json!({"timestamp":"2026-11-15T13:00:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":100,"output_tokens":10}}}})
            )
            .expect("usage");
            if i == 0 {
                appended_path = path;
            }
        }
        let env = aac_usage::discover::Env::from([
            ("HOME".into(), home.path().to_string_lossy().into_owned()),
            ("PATH".into(), String::new()),
        ]);
        let build_req = |store: &Engine| {
            let prior = checkpoint_prints(store, "fixture", "codex");
            let wire = json!({
                "kinds": ["codex"],
                "minDateMs": 0,
                "messages": true,
                "cwd": false,
                "fingerprints": {
                    "_store": {"settledBefore": {"codex": 0}, "settledSlot": 1},
                    "codex": prior,
                }
            });
            aac_usage::protocol::parse_request(wire.to_string().as_bytes()).expect("parse req")
        };
        let apply_codex = |store: &Engine, answer: &Value| {
            let mut checkpoint = Checkpoint::load(store, "fixture").expect("load cp");
            let complete = answer["kinds"]["codex"]["partial"] != true
                && answer["kinds"]["codex"]["state"] == "ok";
            let changed = checkpoint
                .change(store, "fixture", 0, None, |change| {
                    let mut cache = change.tool("codex")?;
                    let applied = change.apply(
                        "codex",
                        &mut cache,
                        &mut Answer::from_value(answer),
                        complete,
                    )?;
                    change.put("codex", cache)?;
                    Ok((applied, true))
                })
                .expect("change");
            changed.saved.expect("saved").expect("write");
            changed.out
        };

        let pass1 = aac_usage::protocol::scan(&build_req(&store), home.path(), &env);
        assert!(apply_codex(&store, &pass1));
        let indexed = aac_usage::protocol::scan_persistent(&build_req(&store), home.path(), &env);
        assert_eq!(indexed["kinds"]["codex"]["state"], "ok", "{indexed}");
        assert!(apply_codex(&store, &indexed));
        let saved1 = checkpoint_prints(&store, "fixture", "codex");
        assert_eq!(saved1.as_object().expect("saved1").len(), 40);

        {
            let mut file = std::fs::OpenOptions::new()
                .append(true)
                .open(&appended_path)
                .expect("append");
            writeln!(
                file,
                "{}",
                json!({"timestamp":"2026-11-15T14:00:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":150,"output_tokens":15}}}})
            )
            .expect("append usage");
        }

        let cap = 16 * 1024;
        let bytes2 = aac_usage::protocol::scan_persistent_bounded_bytes(
            build_req(&store),
            home.path(),
            &env,
            cap,
        );
        assert!(bytes2.len() <= cap, "pass2 {} > {cap}", bytes2.len());
        let pass2: Value = serde_json::from_slice(&bytes2).expect("pass2 json");
        assert_ne!(
            pass2["kinds"]["codex"]["messagePageOnly"], true,
            "pass2 fell into message_only_page: {pass2}"
        );
        assert_eq!(pass2["kinds"]["codex"]["partial"], true);
        assert_eq!(pass2["messages"].as_array().expect("pass2 msgs").len(), 1);
        assert!(
            pass2["kinds"]["codex"]["fingerprints"]
                .as_object()
                .expect("pass2 prints")
                .len()
                < 40
        );

        assert!(!apply_codex(&store, &pass2));
        let saved2 = checkpoint_prints(&store, "fixture", "codex");
        assert_eq!(
            saved2.as_object().expect("saved2").len(),
            40,
            "dashboard must retain all 39 omitted unchanged prints"
        );
        for (key, before) in saved1.as_object().expect("saved1") {
            let after = &saved2[key];
            assert!(after.is_object(), "omitted print lost: {key}");
            if pass2["kinds"]["codex"]["fingerprints"].get(key).is_none() {
                assert_eq!(after, before, "omitted unchanged print mutated: {key}");
            }
        }
        let loaded2 = Cache::load(&store, "fixture").expect("load cache 2");
        let total_in2: u64 = loaded2.rows.iter().map(|r| r.tokens[0]).sum();
        assert_eq!(
            total_in2, 4_050,
            "all 40 files' usage must remain intact plus +50 append"
        );

        let pass3 = aac_usage::protocol::scan(&build_req(&store), home.path(), &env);
        assert!(pass3["rows"].as_array().expect("pass3 rows").is_empty());
        assert!(pass3["messages"].as_array().expect("pass3 msgs").is_empty());
        assert!(apply_codex(&store, &pass3));
        let loaded3 = Cache::load(&store, "fixture").expect("load cache 3");
        let total_in3: u64 = loaded3.rows.iter().map(|r| r.tokens[0]).sum();
        assert_eq!(total_in3, 4_050);
    }

    #[test]
    fn r74_wincodex_partial_answer_when_recorded_mark_was_lost_recovers_backfill_and_appended_message()
     {
        let home = tempfile::tempdir().expect("fixture home");
        let store_dir = tempfile::tempdir().expect("store dir");
        let store = fixture_store(store_dir.path());
        let dir = home.path().join(".codex/sessions/2026/11/15");
        std::fs::create_dir_all(&dir).expect("create dir");
        let mut appended_path = std::path::PathBuf::new();
        for i in 0..40usize {
            let id = format!("22222222-2222-4222-8222-{i:012}");
            let path = dir.join(format!("rollout-2026-11-15T13-00-00-{id}.jsonl"));
            let mut file = std::fs::File::create(&path).expect("create rollout");
            writeln!(
                file,
                "{}",
                json!({"type":"session_meta","payload":{"id":id,"originator":"codex_cli_rs","cli_version":"1"}})
            )
            .expect("meta");
            writeln!(
                file,
                "{}",
                json!({"type":"turn_context","payload":{"model":"gpt-6.1-sol"}})
            )
            .expect("turn");
            writeln!(
                file,
                "{}",
                json!({"timestamp":"2026-11-15T13:00:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":100,"output_tokens":10}}}})
            )
            .expect("usage");
            if i == 0 {
                appended_path = path;
            }
        }
        let env = aac_usage::discover::Env::from([
            ("HOME".into(), home.path().to_string_lossy().into_owned()),
            ("PATH".into(), String::new()),
        ]);
        let build_req = |store: &Engine| {
            let prior = checkpoint_prints(store, "fixture", "codex");
            let wire = json!({
                "kinds": ["codex"],
                "minDateMs": 0,
                "messages": true,
                "cwd": false,
                "fingerprints": {
                    "_store": {"settledBefore": {"codex": 0}, "settledSlot": 1},
                    "codex": prior,
                }
            });
            aac_usage::protocol::parse_request(wire.to_string().as_bytes()).expect("parse req")
        };
        let apply_codex = |store: &Engine, answer: &Value| {
            let mut checkpoint = Checkpoint::load(store, "fixture").expect("load cp");
            let complete = answer["kinds"]["codex"]["partial"] != true
                && answer["kinds"]["codex"]["state"] == "ok";
            let changed = checkpoint
                .change(store, "fixture", 0, None, |change| {
                    let mut cache = change.tool("codex")?;
                    let applied = change.apply(
                        "codex",
                        &mut cache,
                        &mut Answer::from_value(answer),
                        complete,
                    )?;
                    change.put("codex", cache)?;
                    Ok((applied, true))
                })
                .expect("change");
            changed.saved.expect("saved").expect("write");
            changed.out
        };

        let pass1 = aac_usage::protocol::scan(&build_req(&store), home.path(), &env);
        assert!(apply_codex(&store, &pass1));
        let indexed = aac_usage::protocol::scan_persistent(&build_req(&store), home.path(), &env);
        assert_eq!(indexed["kinds"]["codex"]["state"], "ok", "{indexed}");

        {
            let mut file = std::fs::OpenOptions::new()
                .append(true)
                .open(&appended_path)
                .expect("append");
            writeln!(
                file,
                "{}",
                json!({"timestamp":"2026-11-15T14:00:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":150,"output_tokens":15}}}})
            )
            .expect("append usage");
        }

        let cap = 16 * 1024;
        let mut saw_message = false;
        let mut prev_recorded = 0usize;
        for _ in 0..8 {
            let bytes = aac_usage::protocol::scan_persistent_bounded_bytes(
                build_req(&store),
                home.path(),
                &env,
                cap,
            );
            assert!(bytes.len() <= cap, "pass {} > {cap}", bytes.len());
            let pass: Value = serde_json::from_slice(&bytes).expect("pass json");
            if pass["messages"].as_array().is_some_and(|m| !m.is_empty()) {
                saw_message = true;
            }
            let _ = apply_codex(&store, &pass);
            let saved = checkpoint_prints(&store, "fixture", "codex");
            let saved_map = saved.as_object().expect("saved");
            assert_eq!(saved_map.len(), 40);
            let recorded = saved_map
                .values()
                .filter(|p| p.get("recorded") == Some(&json!(true)))
                .count();
            assert!(recorded >= prev_recorded);
            prev_recorded = recorded;
            if recorded == 40 && saw_message && pass["kinds"]["codex"]["partial"] != true {
                break;
            }
        }
        assert_eq!(
            prev_recorded, 40,
            "every lost recorded mark recovers under 16 KB cap"
        );
        assert!(saw_message, "appended message must be delivered");
        let loaded = Cache::load(&store, "fixture").expect("load cache");
        let total_in: u64 = loaded.rows.iter().map(|r| r.tokens[0]).sum();
        assert_eq!(total_in, 4_050);
    }

    #[test]
    fn r76_lows_a_marked_complete_cursor_answer_replaces_on_a_truncated_page() {
        let row = |file: &str, tokens: u64| json!({"k":"cursor","f":file,"m":"fixture-model","h":"2026-11-03 03:00","i":tokens,"n":1,"c":0});
        let prints = json!({
            "a-orig": {
                "size": 4096, "mtimeMs": 10, "head": "schema", "tail": "t1", "fileIdentity": "1:1",
                "readThrough": 2, "msgThrough": 3, "msgHead": "t1"
            },
            "b-copy": {
                "size": 4096, "mtimeMs": 11, "head": "schema", "tail": "t2", "fileIdentity": "1:2",
                "readThrough": 2, "msgThrough": 3, "msgHead": "t2"
            }
        });
        let seeded = || {
            let mut cache = Cache::default();
            assert!(cache.apply_value(
                "cursor",
                &json!({
                    "kinds": {"cursor": {"state": "ok", "fingerprints": prints}},
                    "rows": [row("a-orig", 100), row("b-copy", 100)],
                }),
                true,
                0
            ));
            cache
        };
        let tokens = |cache: &Cache| -> u64 { cache.rows.iter().map(|r| r.tokens[0]).sum() };
        let saved = |cache: &Cache| cache.fingerprints["cursor"].to_value();
        let mut grown = json!({});
        grown["a-orig"] = prints["a-orig"].clone();
        grown["a-orig"]["msgThrough"] = json!(9);
        let page = |meta: Value| {
            json!({
                "truncated": true,
                "kinds": {"cursor": meta},
                "rows": [row("a-orig", 150)],
            })
        };
        for (meta, kept) in [
            (
                json!({
                    "state": "ok", "cursorSnapshot": "whole", "cursorComplete": true,
                    "replacedFiles": ["a-orig", "b-copy"], "fingerprints": grown}),
                (150, 1),
            ),
            (
                json!({
                    "state": "ok", "cursorSnapshot": "whole",
                    "replacedFiles": ["a-orig", "b-copy"], "fingerprints": grown}),
                (250, 2),
            ),
        ] {
            let mut cache = seeded();
            assert_eq!(tokens(&cache), 200);
            cache.apply_value("cursor", &page(meta.clone()), false, 0);
            assert_eq!(
                (
                    tokens(&cache),
                    saved(&cache).as_object().expect("prints").len() as u64
                ),
                kept,
                "{meta}"
            );
        }
    }

    #[test]
    fn r75_whole_flag_on_a_partial_or_failed_cursor_answer_keeps_cached_rows_and_prints() {
        let row = |file: &str, tokens: u64| json!({"k":"cursor","f":file,"m":"fixture-model","h":"2026-11-03 03:00","i":tokens,"n":1,"c":0});
        let prints = json!({
            "a-orig": {
                "size": 4096, "mtimeMs": 10, "head": "schema", "tail": "t1", "fileIdentity": "1:1",
                "readThrough": 2, "msgThrough": 3, "msgHead": "t1"
            },
            "b-copy": {
                "size": 4096, "mtimeMs": 11, "head": "schema", "tail": "t2", "fileIdentity": "1:2",
                "readThrough": 2, "msgThrough": 3, "msgHead": "t2"
            }
        });
        let seeded = || {
            let mut cache = Cache::default();
            assert!(cache.apply_value(
                "cursor",
                &json!({
                    "kinds": {"cursor": {"state": "ok", "fingerprints": prints}},
                    "rows": [row("a-orig", 100), row("b-copy", 100)],
                }),
                true,
                0
            ));
            cache
        };
        let tokens = |cache: &Cache| -> u64 { cache.rows.iter().map(|r| r.tokens[0]).sum() };
        let saved = |cache: &Cache| cache.fingerprints["cursor"].to_value();
        let kept = seeded();
        assert_eq!(tokens(&kept), 200);
        assert_eq!(saved(&kept).as_object().expect("seeded prints").len(), 2);

        for meta in [
            json!({"state": "ok", "partial": true, "cursorSnapshot": "whole",
                   "replacedFiles": ["a-orig", "b-copy"], "fingerprints": {}}),
            json!({"state": "ok", "searchLimit": {"read": 5, "found": null}, "cursorSnapshot": "whole",
                   "replacedFiles": ["a-orig", "b-copy"], "fingerprints": {}}),
            json!({"state": "error", "cursorSnapshot": "whole",
                   "replacedFiles": ["a-orig", "b-copy"], "fingerprints": {}}),
        ] {
            let mut cache = seeded();
            cache.apply_value(
                "cursor",
                &json!({"truncated": true, "kinds": {"cursor": meta}, "rows": []}),
                false,
                0,
            );
            assert_eq!(tokens(&cache), 200, "{meta}");
            assert_eq!(saved(&cache), saved(&kept), "{meta}");
        }

        let mut grown = json!({});
        grown["a-orig"] = prints["a-orig"].clone();
        grown["a-orig"]["msgThrough"] = json!(9);
        for (page, kept) in [
            (
                json!({"truncated": true, "kinds": {"cursor": {
                    "state": "ok", "partial": true, "cursorSnapshot": "whole",
                    "replacedFiles": ["a-orig", "b-copy"], "fingerprints": grown}}}),
                (250, 2),
            ),
            (
                json!({"kinds": {"cursor": {
                    "state": "ok", "partial": true, "walUnread": true, "cursorSnapshot": "whole",
                    "replacedFiles": ["a-orig", "b-copy"], "fingerprints": grown}}}),
                (150, 1),
            ),
            (
                json!({"kinds": {"cursor": {
                    "state": "ok", "cursorSnapshot": "whole",
                    "replacedFiles": ["a-orig", "b-copy"], "fingerprints": grown}}}),
                (150, 1),
            ),
        ] {
            let mut page = page;
            page["rows"] = json!([row("a-orig", 150)]);
            let mut cache = seeded();
            cache.apply_value("cursor", &page, false, 0);
            assert_eq!(
                (
                    tokens(&cache),
                    saved(&cache).as_object().expect("prints").len() as u64
                ),
                kept,
                "{page}"
            );
        }
    }

    #[test]
    fn r76_truncated_whole_cursor_answer_without_partial_flag_keeps_cached_rows_and_prints() {
        let row = |file: &str, tokens: u64| json!({"k":"cursor","f":file,"m":"fixture-model","h":"2026-11-03 03:00","i":tokens,"n":1,"c":0});
        let prints = json!({
            "a-orig": {
                "size": 4096, "mtimeMs": 10, "head": "schema", "tail": "t1", "fileIdentity": "1:1",
                "readThrough": 2, "msgThrough": 3, "msgHead": "t1"
            },
            "b-copy": {
                "size": 4096, "mtimeMs": 11, "head": "schema", "tail": "t2", "fileIdentity": "1:2",
                "readThrough": 2, "msgThrough": 3, "msgHead": "t2"
            }
        });
        let mut cache = Cache::default();
        assert!(cache.apply_value(
            "cursor",
            &json!({
                "kinds": {"cursor": {"state": "ok", "fingerprints": prints}},
                "rows": [row("a-orig", 100), row("b-copy", 100)],
            }),
            true,
            0
        ));
        let tokens = |cache: &Cache| -> u64 { cache.rows.iter().map(|r| r.tokens[0]).sum() };
        assert_eq!(tokens(&cache), 200);

        let mut grown = json!({});
        grown["a-orig"] = prints["a-orig"].clone();
        grown["a-orig"]["msgThrough"] = json!(9);
        cache.apply_value(
            "cursor",
            &json!({
                "truncated": true,
                "kinds": {"cursor": {
                    "state": "ok", "cursorSnapshot": "whole",
                    "replacedFiles": ["a-orig", "b-copy"], "fingerprints": grown}},
                "rows": [row("a-orig", 150)],
            }),
            false,
            0,
        );
        assert_eq!(tokens(&cache), 250);
        assert_eq!(
            cache.fingerprints["cursor"]
                .to_value()
                .as_object()
                .expect("prints")
                .len(),
            2
        );
    }

    #[test]
    fn r75_cut_cursor_scan_keeps_every_cached_row_and_print() {
        let home = tempfile::tempdir().expect("fixture home");
        let store_dir = tempfile::tempdir().expect("store dir");
        let store = fixture_store(store_dir.path());
        let now = aac_store::engine::now_ms() as i64;
        let t0 = now - 2 * 3_600_000;
        let store_of = |i: u32| {
            home.path().join(format!(
                ".cursor/projects/p{i}/sdk-agent-store/s{i}/index.db"
            ))
        };
        for i in 0..5 {
            write_cursor_fixture_db(&store_of(i), &[(format!("run-{i}").as_str(), t0, 100)]);
        }
        let env = aac_usage::discover::Env::from([
            ("HOME".into(), home.path().to_string_lossy().into_owned()),
            ("PATH".into(), String::new()),
        ]);
        let scan_cursor = |line_budget: Option<u64>| {
            let prior = checkpoint_prints(&store, "fixture", "cursor");
            let wire = json!({
                "kinds": ["cursor"],
                "minDateMs": 0,
                "messages": false,
                "fingerprints": {"cursor": prior},
            });
            let mut request =
                aac_usage::protocol::parse_request(wire.to_string().as_bytes()).expect("parse req");
            request.line_budget = line_budget;
            aac_usage::protocol::scan(&request, home.path(), &env)
        };
        let cached_tokens = || -> u64 {
            Cache::load(&store, "fixture")
                .expect("load cache")
                .rows
                .iter()
                .map(|r| r.tokens[0])
                .sum()
        };
        let apply_cursor = |answer: &Value| {
            let staged = cursor_answer_staged(answer);
            let read = &answer["kinds"]["cursor"];
            let complete = read["partial"] != true && read["state"] == "ok";
            let mut checkpoint = Checkpoint::load(&store, "fixture").expect("load checkpoint");
            let changed = checkpoint
                .change(&store, "fixture", 0, None, |change| {
                    let mut cache = change.tool("cursor")?;
                    change.apply(
                        "cursor",
                        &mut cache,
                        &mut Answer::from_value(answer),
                        complete,
                    )?;
                    let accepted = change
                        .stage_tool_messages("cursor", &staged, now_ms())?
                        .accepted;
                    change.put("cursor", cache)?;
                    Ok((accepted, true))
                })
                .expect("change checkpoint");
            changed
                .saved
                .expect("checkpoint saved")
                .expect("checkpoint write");
            changed.out
        };

        let pass1 = scan_cursor(None);
        assert_eq!(pass1["kinds"]["cursor"]["cursorSnapshot"], "whole");
        assert!(apply_cursor(&pass1));
        assert_eq!(cached_tokens(), 500);
        let before = checkpoint_prints(&store, "fixture", "cursor");
        assert_eq!(before.as_object().expect("saved prints").len(), 5);

        write_cursor_fixture_db(&store_of(5), &[("run-5", t0, 100)]);
        let cut = scan_cursor(Some(0));
        let read = &cut["kinds"]["cursor"];
        assert_eq!(read["state"], "ok");
        assert_eq!(read["partial"], true);
        assert_eq!(read["fingerprints"], json!({}));
        assert!(
            read.get("cursorSnapshot").is_none(),
            "a discarded set still claims a snapshot: {cut}"
        );
        assert!(
            read.get("replacedFiles").is_none(),
            "a discarded set still names the files it would replace: {cut}"
        );
        apply_cursor(&cut);
        assert_eq!(cached_tokens(), 500);
        assert_eq!(checkpoint_prints(&store, "fixture", "cursor"), before);
    }

    #[test]
    fn r75c_unreadable_cursor_store_keeps_cached_rows_while_a_deleted_store_goes() {
        let home = tempfile::tempdir().expect("fixture home");
        let store_dir = tempfile::tempdir().expect("store dir");
        let store = fixture_store(store_dir.path());
        let now = aac_store::engine::now_ms() as i64;
        let t0 = now - 2 * 3_600_000;
        let store_of = |i: u32| {
            home.path().join(format!(
                ".cursor/projects/p{i}/sdk-agent-store/s{i}/index.db"
            ))
        };
        write_cursor_fixture_db(&store_of(0), &[("run-0", t0, 100)]);
        write_cursor_fixture_db(&store_of(1), &[("run-1", t0, 500)]);
        let env = aac_usage::discover::Env::from([
            ("HOME".into(), home.path().to_string_lossy().into_owned()),
            ("PATH".into(), String::new()),
        ]);
        let scan_cursor = || {
            let prior = checkpoint_prints(&store, "fixture", "cursor");
            let wire = json!({
                "kinds": ["cursor"],
                "minDateMs": 0,
                "messages": false,
                "fingerprints": {"cursor": prior},
            });
            let request =
                aac_usage::protocol::parse_request(wire.to_string().as_bytes()).expect("parse req");
            aac_usage::protocol::scan(&request, home.path(), &env)
        };
        let cached_tokens = || -> u64 {
            Cache::load(&store, "fixture")
                .expect("load cache")
                .rows
                .iter()
                .map(|r| r.tokens[0])
                .sum()
        };
        let saved_prints = || -> usize {
            checkpoint_prints(&store, "fixture", "cursor")
                .as_object()
                .expect("prints")
                .len()
        };
        let apply_cursor = |answer: &Value| {
            let staged = cursor_answer_staged(answer);
            let read = &answer["kinds"]["cursor"];
            let complete = read["partial"] != true && read["state"] == "ok";
            let mut checkpoint = Checkpoint::load(&store, "fixture").expect("load checkpoint");
            let changed = checkpoint
                .change(&store, "fixture", 0, None, |change| {
                    let mut cache = change.tool("cursor")?;
                    change.apply(
                        "cursor",
                        &mut cache,
                        &mut Answer::from_value(answer),
                        complete,
                    )?;
                    let accepted = change
                        .stage_tool_messages("cursor", &staged, now_ms())?
                        .accepted;
                    change.put("cursor", cache)?;
                    Ok((accepted, true))
                })
                .expect("change checkpoint");
            changed
                .saved
                .expect("checkpoint saved")
                .expect("checkpoint write");
        };

        let pass1 = scan_cursor();
        assert_eq!(pass1["kinds"]["cursor"]["cursorSnapshot"], "whole");
        apply_cursor(&pass1);
        assert_eq!(cached_tokens(), 600);
        assert_eq!(saved_prints(), 2);

        std::fs::remove_dir_all(home.path().join(".cursor/projects/p1")).expect("drop p1");
        let gone = scan_cursor();
        assert_eq!(gone["kinds"]["cursor"]["cursorSnapshot"], "whole");
        apply_cursor(&gone);
        assert_eq!(
            cached_tokens(),
            100,
            "a deleted store's rows must go: {gone}"
        );
        assert_eq!(saved_prints(), 1);

        write_cursor_fixture_db(&store_of(1), &[("run-1", t0, 500)]);
        let back = scan_cursor();
        apply_cursor(&back);
        assert_eq!(cached_tokens(), 600);
        assert_eq!(saved_prints(), 2);

        std::fs::write(store_of(1), b"not a Cursor database").expect("damage p1");
        let partial = scan_cursor();
        let read = &partial["kinds"]["cursor"];
        assert_eq!(read["state"], "ok");
        assert_eq!(read["readFailures"], 1);
        assert!(
            read.get("cursorSnapshot").is_none(),
            "a scan that could not read one store still claims a whole snapshot: {partial}"
        );
        apply_cursor(&partial);
        assert_eq!(
            cached_tokens(),
            600,
            "an unread store's cached rows were wiped: {partial}"
        );
        assert_eq!(saved_prints(), 2);
    }

    #[test]
    fn r75_page_that_dropped_discovery_is_scanning_not_settled() {
        let home = tempfile::tempdir().expect("fixture home");
        let env = aac_usage::discover::Env::from([
            ("HOME".into(), home.path().to_string_lossy().into_owned()),
            ("PATH".into(), String::new()),
        ]);
        let wire = json!({"kinds": ["omp"], "minDateMs": 0, "presence": true});
        let request =
            aac_usage::protocol::parse_request(wire.to_string().as_bytes()).expect("parse req");
        let full =
            aac_usage::protocol::scan_persistent_owned_bytes(request.clone(), home.path(), &env);
        let mut stripped: Value = serde_json::from_slice(&full).expect("full answer");
        assert!(
            stripped["discovery"].get("tools").is_some(),
            "fixture needs presence to lose: {stripped}"
        );
        stripped["discovery"] = json!({"kinds": {}});
        let floor = serde_json::to_vec(&stripped).expect("stripped bytes").len();
        assert!(full.len() > floor, "discovery carries nothing to drop");
        let cap = floor + (full.len() - floor) / 2;
        let page: Value = serde_json::from_slice(
            &aac_usage::protocol::scan_persistent_bounded_bytes(request, home.path(), &env, cap),
        )
        .expect("bounded page");
        assert!(page["discovery"].get("tools").is_none(), "{page}");
        assert_eq!(page["truncated"], true);
        let mut cache = Cache::default();
        let source = super::super::scanned_kind(
            &mut Answer::from_value(&page),
            "omp",
            "fixture",
            (aac_store::engine::now_ms() as i64, 0),
            (false, false, false),
            &mut cache,
        );
        assert_eq!(
            source["state"], "scanning",
            "a page without discovery published {} from {page}",
            source["state"]
        );
    }

    #[test]
    fn r76_wincodex_a_shorter_copy_never_lowers_its_saved_session_on_a_cut_pass() {
        let home = tempfile::tempdir().expect("fixture home");
        let id = "00000000-0000-4000-8000-000000000000";
        let key = aac_usage::read::codex::file_key_for(id);
        let rollout = |path: &std::path::Path, turns: u64| {
            std::fs::create_dir_all(path.parent().expect("rollout parent"))
                .expect("rollout folder");
            let mut file = std::fs::File::create(path).expect("rollout file");
            writeln!(
                file,
                "{}",
                json!({"type":"session_meta","payload":{"id":id,"model_provider":"openai"}})
            )
            .expect("rollout header");
            writeln!(
                file,
                "{}",
                json!({"type":"turn_context","payload":{"model":"gpt-6.1-sol"}})
            )
            .expect("rollout model");
            for turn in 1..=turns {
                writeln!(file, "{}", json!({"timestamp":"2026-11-20T20:00:00Z","type":"event_msg","payload":{
                    "type":"token_count","info":{"total_token_usage":{"input_tokens":100*turn,"output_tokens":turn}}
                }}))
                .expect("rollout usage");
            }
        };
        let codex = home.path().join(".codex");
        rollout(
            &codex.join(format!(
                "archived_sessions/rollout-2026-11-14T12-00-00-{id}.jsonl"
            )),
            3,
        );
        let kinds = ["codex".to_owned()];
        let scan = |cache: &Cache, budget: Option<f64>| {
            let args = super::super::scan_request(&kinds, 0, json!({}), false, None, false);
            let [(batch, request)] =
                requests(args, &kinds, &cache.fingerprints, &HashMap::new(), 0)
                    .try_into()
                    .expect("one scanner request");
            let mut request = aac_usage::protocol::parse_request(
                request.expect("writer arguments").to_string().as_bytes(),
            )
            .expect("parse writer request");
            if let Some(budget) = budget {
                request.budget = budget;
            }
            let answer = aac_usage::protocol::scan(
                &request,
                home.path(),
                &aac_usage::discover::Env::default(),
            );
            assert!(super::super::valid_scan_answer(
                &Answer::from_value(&answer),
                &batch
            ));
            answer
        };
        let tokens = |cache: &Cache| -> u64 {
            of_kind(&cache.rows, "codex")
                .into_iter()
                .filter(|row| *row.file == *key)
                .map(|row| row.tokens[0])
                .sum()
        };
        let mut cache = Cache::default();
        let saved = scan(&cache, None);
        assert!(cache.apply_value("codex", &saved, true, 0));
        assert_eq!(tokens(&cache), 300);

        rollout(
            &codex.join(format!(
                "sessions/2026/11/20/rollout-2026-11-20T12-00-00-{id}.jsonl"
            )),
            1,
        );
        let slow_header =
            zstd::bulk::compress(&vec![b'a'; 8 * 1024 * 1024], 3).expect("filler archive");
        let fillers = codex.join("sessions/2026/11/19");
        std::fs::create_dir_all(&fillers).expect("filler folder");
        for index in 0..150 {
            std::fs::write(
                fillers.join(format!(
                    "rollout-2026-11-19T12-00-{index:03}-00000000-0000-4000-9000-{index:012}.jsonl.zst"
                )),
                &slow_header,
            )
            .expect("filler rollout");
        }
        let cut = scan(&cache, Some(0.2));
        assert_eq!(
            cut["truncated"], true,
            "the fixture must expire before the saved copy"
        );
        let readable =
            super::super::has_readable_records(&Answer::from_value(&cut), &cache, "codex");
        let complete =
            super::super::scan_state(&Answer::from_value(&cut), "codex", readable).0 == "ok";
        assert!(!complete);
        cache.apply_value("codex", &cut, complete, 0);
        assert_eq!(
            tokens(&cache),
            300,
            "a cut pass must not replace a saved session with a shorter copy"
        );
    }

    fn r77_write_rollout(path: &std::path::Path, id: &str) {
        std::fs::create_dir_all(path.parent().expect("rollout parent")).expect("rollout folder");
        let body = [
            json!({"type":"session_meta","payload":{"id":id,"model_provider":"openai"}}),
            json!({"type":"turn_context","payload":{"model":"gpt-6.1-sol"}}),
            json!({"timestamp":"2026-11-20T20:00:00Z","type":"event_msg","payload":{
                "type":"token_count","info":{"total_token_usage":{"input_tokens":100,"output_tokens":1}}
            }}),
        ]
        .iter()
        .map(|line| format!("{line}\n"))
        .collect::<String>();
        std::fs::write(path, body).expect("write rollout");
    }

    fn r77_merge(store: &Engine, answer: &Value, complete: bool) {
        let mut checkpoint = Checkpoint::load(store, "fixture").expect("load checkpoint");
        checkpoint
            .change(store, "fixture", 0, None, |change| {
                let mut cache = change.tool("codex")?;
                change.apply(
                    "codex",
                    &mut cache,
                    &mut Answer::from_value(answer),
                    complete,
                )?;
                change.put("codex", cache)?;
                Ok(((), true))
            })
            .expect("merge scan answer")
            .saved
            .expect("checkpoint saved")
            .expect("checkpoint write");
    }

    fn r77_scan(home: &std::path::Path, prints: Value, cap: usize) -> (Vec<u8>, Value) {
        let ccs = home.join("ccs");
        std::fs::create_dir_all(&ccs).expect("ccs home");
        let env = aac_usage::discover::Env::from([
            ("HOME".into(), home.to_string_lossy().into_owned()),
            ("CCS_HOME".into(), ccs.to_string_lossy().into_owned()),
            ("PATH".into(), String::new()),
        ]);
        let wire = json!({
            "kinds":["codex"],"minDateMs":0,"messages":false,"cwd":false,
            "fingerprints":{"_store":{"settledSlot":1,"settledBefore":{"codex":0}},"codex":prints}
        });
        let request =
            aac_usage::protocol::parse_request(wire.to_string().as_bytes()).expect("scan request");
        let bytes = aac_usage::protocol::scan_persistent_bounded_bytes(request, home, &env, cap);
        let answer = serde_json::from_slice(&bytes).expect("scan answer");
        (bytes, answer)
    }

    fn r77_write_hourly_rollout(path: &std::path::Path, id: &str, hours: u64) {
        std::fs::create_dir_all(path.parent().expect("rollout parent")).expect("rollout folder");
        let mut body = format!(
            "{}\n{}\n",
            json!({"type":"session_meta","payload":{"id":id,"model_provider":"openai"}}),
            json!({"type":"turn_context","payload":{"model":"gpt-6.1-sol"}})
        );
        for hour in 0..hours {
            body.push_str(&format!(
                "{}\n",
                json!({"timestamp":format!("2026-11-20T{hour:02}:00:00Z"),"type":"event_msg","payload":{
                    "type":"token_count","info":{"total_token_usage":{"input_tokens":100*(hour+1),"output_tokens":1}}
                }})
            ));
        }
        std::fs::write(path, body).expect("write hourly rollout");
    }

    fn r77_put_hourly_rollout(path: &std::path::Path, id: &str, mtime: std::time::SystemTime) {
        r77_write_hourly_rollout(path, id, 20);
        std::fs::File::options()
            .write(true)
            .open(path)
            .expect("open hourly rollout")
            .set_modified(mtime)
            .expect("mtime");
    }

    #[test]
    fn r77_mismatch_never_acknowledges_an_unread_aggregate_continuation() {
        let home = tempfile::tempdir().expect("fixture home");
        let store_dir = tempfile::tempdir().expect("store dir");
        let store = fixture_store(store_dir.path());
        let id = "00000000-0000-4000-8000-000000000003";
        let replacement_id = "00000000-0000-4000-8000-000000000004";
        let key = aac_usage::read::codex::file_key_for(id);
        let path = home.path().join(format!(
            ".codex/sessions/2026/11/20/rollout-2026-11-20T12-00-00-{id}.jsonl"
        ));
        let mtime = std::time::UNIX_EPOCH + std::time::Duration::from_millis(1_794_747_600_000);
        r77_put_hourly_rollout(&path, id, mtime);
        let original = std::fs::read(&path).expect("original bytes");
        std::thread::sleep(std::time::Duration::from_millis(60));

        let full = r77_scan(home.path(), json!({}), usize::MAX).0.len();
        let first = r77_scan(home.path(), json!({}), full / 2).1;
        let print = &first["kinds"]["codex"]["fingerprints"][&key];
        assert!(
            print["readThrough"].is_u64(),
            "fixture must page aggregate rows: {first}"
        );
        assert_eq!(print["readState"]["aggregatePage"], true, "{first}");
        assert!(
            print["changeStamp"].is_string(),
            "the capped page saves a stamped print: {first}"
        );
        r77_merge(&store, &first, false);
        let continued = checkpoint_prints(&store, "fixture", "codex");
        assert!(continued[&key]["readThrough"].is_u64(), "{continued}");

        let replaced = path.clone();
        aac_usage::read::codex::seam::after_next_peek(&path, move || {
            r77_put_hourly_rollout(&replaced, replacement_id, mtime);
        });
        let mismatch = r77_scan(home.path(), continued, usize::MAX).1;
        assert_eq!(
            mismatch["truncated"], true,
            "the re-peek mismatch cuts the pass: {mismatch}"
        );
        r77_merge(&store, &mismatch, false);
        let after_mismatch = checkpoint_prints(&store, "fixture", "codex");
        let continuation_kept = after_mismatch[&key]["readThrough"].is_u64();

        std::fs::write(&path, &original).expect("restore original");
        std::fs::File::options()
            .write(true)
            .open(&path)
            .expect("open restored")
            .set_modified(mtime)
            .expect("mtime");
        std::thread::sleep(std::time::Duration::from_millis(60));
        let mut prints = after_mismatch.clone();
        for pass in 1..=4 {
            let answer = r77_scan(home.path(), prints, usize::MAX).1;
            let finished = answer["truncated"] == false;
            r77_merge(&store, &answer, finished);
            prints = checkpoint_prints(&store, "fixture", "codex");
            if finished {
                break;
            }
            assert!(pass < 4, "no complete pass after the restore: {answer}");
        }
        let cache = Cache::load(&store, "fixture").expect("final cache");
        let total: u64 = cache.rows.iter().map(|row| row.tokens[0]).sum();
        assert_eq!(
            total,
            20 * 100,
            "the restored rollout must still read the rows the capped page left"
        );
        assert!(
            continuation_kept,
            "a mismatch must not acknowledge the unread continuation: {after_mismatch}"
        );
    }

    #[test]
    fn r77_aggregate_paging_keeps_the_stamp_invalidation() {
        let home = tempfile::tempdir().expect("fixture home");
        let store_dir = tempfile::tempdir().expect("store dir");
        let store = fixture_store(store_dir.path());
        let quiet_id = "00000000-0000-4000-8000-000000000007";
        let old_id = "00000000-0000-4000-8000-000000000001";
        let new_id = "00000000-0000-4000-8000-000000000002";
        let quiet_key = aac_usage::read::codex::file_key_for(quiet_id);
        let old_key = aac_usage::read::codex::file_key_for(old_id);
        assert!(quiet_key < old_key, "the fixture needs the quiet key first");
        let codex = home.path().join(".codex/sessions/2026/11/20");
        let quiet = codex.join(format!("rollout-2026-11-20T12-00-00-{quiet_id}.jsonl"));
        let restored = codex.join(format!("rollout-2026-11-20T12-00-01-{old_id}.jsonl"));
        r77_write_rollout(&quiet, quiet_id);
        r77_write_rollout(&restored, old_id);
        let older = std::time::UNIX_EPOCH + std::time::Duration::from_millis(1_794_747_600_000);
        std::fs::File::options()
            .write(true)
            .open(&restored)
            .expect("open restored")
            .set_modified(older)
            .expect("mtime");
        std::fs::File::options()
            .write(true)
            .open(&quiet)
            .expect("open quiet")
            .set_modified(older + std::time::Duration::from_secs(2))
            .expect("mtime");
        std::thread::sleep(std::time::Duration::from_millis(60));

        let first = r77_scan(home.path(), json!({}), usize::MAX).1;
        assert_eq!(first["truncated"], false, "{first}");
        r77_merge(&store, &first, true);
        let mut cache = Cache::load(&store, "fixture").expect("load cache");
        r77_write_rollout(&restored, new_id);
        std::fs::File::options()
            .write(true)
            .open(&restored)
            .expect("open restored")
            .set_modified(older)
            .expect("mtime");
        let stamp = aac_usage::fsx::identity_and_change_stamp(
            &restored,
            &std::fs::metadata(&restored).expect("restored metadata"),
        )
        .expect("change stamp")
        .1;
        let raw = serde_json::value::RawValue::from_string(json!(stamp.to_string()).to_string())
            .expect("raw stamp");
        let print = cache
            .fingerprints
            .0
            .get_mut("codex")
            .expect("codex prints")
            .0
            .get_mut(old_key.as_str())
            .expect("old print");
        *print = print.with("changeStamp", &raw);
        cache.save(&store, "fixture").expect("save coarse stamp");
        let coarse = checkpoint_prints(&store, "fixture", "codex");

        let full = r77_scan(home.path(), coarse.clone(), usize::MAX);
        assert_eq!(
            full.1["truncated"], true,
            "the mismatch must cut the scan: {}",
            full.1
        );
        assert_eq!(
            full.1["kinds"]["codex"]["fingerprints"]
                .as_object()
                .map_or(0, Map::len),
            2,
            "the uncapped page carries both prints: {}",
            full.1
        );
        let cap = full.0.len() - 1;
        let capped = r77_scan(home.path(), coarse, cap).1;
        let prints = capped["kinds"]["codex"]["fingerprints"]
            .as_object()
            .expect("capped prints");
        assert_eq!(
            prints.len(),
            1,
            "the cap must fit exactly one print: {capped}"
        );
        assert!(
            prints.contains_key(&old_key),
            "the stamp removal lost to the quiet print at cap {cap}: {capped}"
        );
        assert!(prints[&old_key].get("changeStamp").is_none(), "{capped}");
        r77_merge(&store, &capped, false);
        let merged = checkpoint_prints(&store, "fixture", "codex");
        assert!(
            merged[&old_key].get("changeStamp").is_none(),
            "the dashboard kept the stamped print: {merged}"
        );

        let recovered = r77_scan(home.path(), merged, usize::MAX).1;
        assert_eq!(
            recovered["truncated"], false,
            "the next scan must finish: {recovered}"
        );
        r77_merge(&store, &recovered, true);
        let new_key = aac_usage::read::codex::file_key_for(new_id);
        let finished = checkpoint_prints(&store, "fixture", "codex");
        assert!(
            finished.get(&new_key).is_some(),
            "the restored rollout is saved under its own session: {finished}"
        );
    }

    #[test]
    fn cache_note_settled_matches_checkpoint_packed_storage() {
        let whole_dir = tempfile::tempdir().expect("whole dir");
        let stream_dir = tempfile::tempdir().expect("stream dir");
        let whole_store = fixture_store(whole_dir.path());
        let stream_store = fixture_store(stream_dir.path());
        let key = format!("{:064x}", 0x1234u64);
        let answer = json!({
            "kinds": {
                "codex": {
                    "state": "ok",
                    "fingerprints": {
                        key.clone(): {
                            "newestUsageMs": 1_000,
                            "size": 128,
                            "mtimeMs": 1_000,
                            "head": format!("{:064x}", 1u64),
                            "tail": format!("{:064x}", 2u64),
                            "pathKey": format!("{:064x}", 3u64),
                        }
                    }
                }
            },
            "rows": [],
            "srows": []
        });
        let settled = HashMap::from([("codex".to_owned(), 2_000u64)]);
        let kinds = ["codex".to_owned()];

        let mut cache = Cache::load(&whole_store, "fixture").expect("load whole");
        cache.note_settled(&settled);
        assert!(cache.apply_value("codex", &answer, true, 0));
        cache.save(&whole_store, "fixture").expect("save whole");

        let mut checkpoint = Checkpoint::load(&stream_store, "fixture").expect("load stream");
        let args = super::super::scan_request(&kinds, 0, json!({}), false, None, false);
        let _ = checkpoint
            .requests(&stream_store, "fixture", args, &kinds, &settled, 3_000)
            .expect("requests");
        checkpoint
            .change(&stream_store, "fixture", 0, None, |change| {
                let mut tool = change.tool("codex")?;
                change.apply("codex", &mut tool, &mut Answer::from_value(&answer), true)?;
                change.put("codex", tool)?;
                Ok(((), true))
            })
            .expect("apply stream")
            .saved
            .expect("saved")
            .expect("write stream");

        let read_all = |store: &Engine| -> Vec<(String, Vec<u8>)> {
            let mut header = None;
            analytics_cache::read_each(store, &[header_key("fixture")], |_, bytes| {
                header = Some(bytes.to_vec());
                Ok(())
            })
            .expect("read header");
            let header = header.expect("header present");
            let parsed: Header = serde_json::from_slice(&header).expect("parse header");
            assert_eq!(
                parsed.settled_before,
                BTreeMap::from([("codex".to_owned(), 2_000u64)])
            );
            let mut keys = vec![header_key("fixture")];
            for (kind, bucket) in &parsed.parts {
                keys.push(part_key("fixture", kind, *bucket));
            }
            let mut out = Vec::new();
            analytics_cache::read_each(store, &keys, |k, bytes| {
                out.push((k.to_owned(), bytes.to_vec()));
                Ok(())
            })
            .expect("read parts");
            out.sort_by(|a, b| a.0.cmp(&b.0));
            out
        };
        assert_eq!(read_all(&whole_store), read_all(&stream_store));
    }

    #[test]
    fn unchanged_noop_and_confirmed_unlisted_match_full_repack() {
        let whole_dir = tempfile::tempdir().expect("whole dir");
        let stream_dir = tempfile::tempdir().expect("stream dir");
        let whole_store = fixture_store(whole_dir.path());
        let stream_store = fixture_store(stream_dir.path());
        let key_settled = format!("{:064x}", 0x1001u64);
        let key_active = format!("{:064x}", 0x1002u64);
        let seed_answer = json!({
            "kinds": {
                "omp": {
                    "state": "ok",
                    "fingerprints": {
                        key_settled.clone(): {
                            "newestUsageMs": 1_000,
                            "size": 128,
                            "mtimeMs": 1_000,
                            "head": format!("{:064x}", 1u64),
                            "tail": format!("{:064x}", 2u64),
                            "pathKey": format!("{:064x}", 3u64),
                        },
                        key_active.clone(): {
                            "newestUsageMs": 5_000,
                            "size": 128,
                            "mtimeMs": 5_000,
                            "head": format!("{:064x}", 4u64),
                            "tail": format!("{:064x}", 5u64),
                            "pathKey": format!("{:064x}", 6u64),
                        }
                    }
                }
            },
            "rows": [
                {"k": "omp", "f": key_settled.clone(), "m": "m", "h": "2026-12-01 00:00", "i": 10, "n": 1, "c": 0},
                {"k": "omp", "f": key_active.clone(), "m": "m", "h": "2026-12-01 00:00", "i": 20, "n": 1, "c": 0}
            ],
            "srows": []
        });
        let kinds = ["omp".to_owned()];

        let read_all = |store: &Engine| -> Vec<(String, Vec<u8>)> {
            let mut header = None;
            analytics_cache::read_each(store, &[header_key("fixture")], |_, bytes| {
                header = Some(bytes.to_vec());
                Ok(())
            })
            .expect("read header");
            let header = header.expect("header present");
            let parsed: Header = serde_json::from_slice(&header).expect("parse header");
            let mut keys = vec![header_key("fixture")];
            for (kind, bucket) in &parsed.parts {
                keys.push(part_key("fixture", kind, *bucket));
            }
            let mut out = Vec::new();
            analytics_cache::read_each(store, &keys, |k, bytes| {
                out.push((k.to_owned(), bytes.to_vec()));
                Ok(())
            })
            .expect("read parts");
            out.sort_by(|a, b| a.0.cmp(&b.0));
            out
        };

        let apply_both =
            |answer: &Value, complete: bool, settled_cutoff: u64, now: i64| -> Written {
                let settled = HashMap::from([("omp".to_owned(), settled_cutoff)]);

                let mut cache = Cache::load(&whole_store, "fixture").expect("load whole");
                cache.note_settled(&settled);
                let mut whole_ans = Answer::from_value(answer);
                cache.expand_unlisted("omp", &mut whole_ans);
                cache.apply("omp", &mut whole_ans, complete, 0);
                cache.save(&whole_store, "fixture").expect("save whole");

                let mut checkpoint =
                    Checkpoint::load(&stream_store, "fixture").expect("load stream");
                let args = super::super::scan_request(&kinds, 0, json!({}), false, None, false);
                let _ = checkpoint
                    .requests(&stream_store, "fixture", args, &kinds, &settled, now)
                    .expect("requests");
                let written = checkpoint
                    .change(&stream_store, "fixture", 0, None, |change| {
                        let mut tool = change.tool("omp")?;
                        let mut ans = Answer::from_value(answer);
                        change.expand_unlisted("omp", &mut ans)?;
                        change.apply("omp", &mut tool, &mut ans, complete)?;
                        change.put("omp", tool)?;
                        Ok(((), true))
                    })
                    .expect("apply stream")
                    .saved
                    .expect("saved")
                    .expect("write stream")
                    .0;
                assert_eq!(read_all(&whole_store), read_all(&stream_store));
                written
            };

        apply_both(&seed_answer, true, 2_000, 3_000);

        let noop_partial = json!({
            "kinds": {"omp": {"state": "ok", "partial": true, "fingerprints": {}}},
            "rows": [],
            "srows": []
        });
        let w_noop = apply_both(&noop_partial, false, 3_000, 4_000);
        assert_eq!(w_noop.keys, 1);

        let noop_unlisted = json!({
            "kinds": {"omp": {"state": "ok", "confirmedUnlisted": true, "gone": [], "fingerprints": {}}},
            "rows": [],
            "srows": []
        });
        let w_unlisted = apply_both(&noop_unlisted, true, 4_000, 5_000);
        assert_eq!(w_unlisted.keys, 1);

        let w_repack = apply_both(&noop_unlisted, true, 6_000, 7_000);
        assert!(w_repack.keys >= 2);
    }

    #[test]
    fn mutating_one_kind_repacks_that_kind_and_enforces_limits_across_unchanged_kind() {
        let whole_dir = tempfile::tempdir().expect("whole dir");
        let stream_dir = tempfile::tempdir().expect("stream dir");
        let whole_store = fixture_store(whole_dir.path());
        let stream_store = fixture_store(stream_dir.path());
        let make_print = |n: u64| {
            json!({
                "newestUsageMs": 1_000,
                "size": 128,
                "mtimeMs": 1_000,
                "head": format!("{:064x}", n),
                "tail": format!("{:064x}", n + 100),
                "pathKey": format!("{:064x}", n + 200),
            })
        };
        let omp_k1 = format!("{:064x}", 0x2001u64);
        let omp_k2 = format!("{:064x}", 0x2002u64);
        let codex_k1 = format!("{:064x}", 0x3001u64);
        let codex_k2 = format!("{:064x}", 0x3002u64);
        let seed_omp = json!({
            "kinds": {"omp": {"state": "ok", "fingerprints": {
                omp_k1.clone(): make_print(1),
                omp_k2.clone(): make_print(2),
            }}},
            "rows": [
                {"k": "omp", "f": omp_k1.clone(), "m": "m", "h": "2026-12-01 00:00", "i": 10, "n": 1, "c": 0},
                {"k": "omp", "f": omp_k2.clone(), "m": "m", "h": "2026-12-01 00:00", "i": 10, "n": 1, "c": 0},
            ],
            "srows": []
        });
        let seed_codex = json!({
            "kinds": {"codex": {"state": "ok", "fingerprints": {
                codex_k1.clone(): make_print(3),
            }}},
            "rows": [
                {"k": "codex", "f": codex_k1.clone(), "m": "m", "h": "2026-12-01 00:00", "i": 15, "n": 1, "c": 0},
            ],
            "srows": []
        });
        let settled = HashMap::from([("omp".to_owned(), 2_000u64), ("codex".to_owned(), 2_000u64)]);
        let kinds = ["omp".to_owned(), "codex".to_owned()];

        let mut cache = Cache::load(&whole_store, "fixture").expect("load whole");
        cache.note_settled(&settled);
        cache.apply_value("omp", &seed_omp, true, 0);
        cache.apply_value("codex", &seed_codex, true, 0);
        cache.save(&whole_store, "fixture").expect("save whole");

        let mut cp = Checkpoint::load(&stream_store, "fixture").expect("load stream");
        let args = super::super::scan_request(&kinds, 0, json!({}), false, None, false);
        let _ = cp
            .requests(&stream_store, "fixture", args, &kinds, &settled, 3_000)
            .expect("requests");
        cp.change(&stream_store, "fixture", 0, None, |change| {
            for (kind, ans) in [("omp", &seed_omp), ("codex", &seed_codex)] {
                let mut tool = change.tool(kind)?;
                change.apply(kind, &mut tool, &mut Answer::from_value(ans), true)?;
                change.put(kind, tool)?;
            }
            Ok(((), true))
        })
        .expect("seed stream")
        .saved
        .expect("saved")
        .expect("write seed");

        let mutate_codex = json!({
            "kinds": {"codex": {"state": "ok", "fingerprints": {
                codex_k1.clone(): make_print(3),
                codex_k2.clone(): make_print(4),
            }}},
            "rows": [
                {"k": "codex", "f": codex_k2.clone(), "m": "m", "h": "2026-12-01 00:00", "i": 25, "n": 1, "c": 0},
            ],
            "srows": []
        });
        let noop_omp = json!({
            "kinds": {"omp": {"state": "ok", "confirmedUnlisted": true, "gone": [], "fingerprints": {}}},
            "rows": [],
            "srows": []
        });

        let mut limited = Checkpoint::load(&stream_store, "fixture").expect("load limited");
        limited.limits.prints = 3;
        let err = limited
            .change(&stream_store, "fixture", 0, None, |change| {
                let mut omp = change.tool("omp")?;
                let mut omp_ans = Answer::from_value(&noop_omp);
                change.expand_unlisted("omp", &mut omp_ans)?;
                change.apply("omp", &mut omp, &mut omp_ans, true)?;
                change.put("omp", omp)?;
                let mut codex = change.tool("codex")?;
                change.apply(
                    "codex",
                    &mut codex,
                    &mut Answer::from_value(&mutate_codex),
                    true,
                )?;
                change.put("codex", codex)?;
                Ok(((), true))
            })
            .expect("change limited")
            .saved
            .expect("saved")
            .expect_err("2 unchanged omp + 2 mutated codex prints must exceed prints limit 3");
        assert_eq!(err.code, "source_limit");

        let mut cache2 = Cache::load(&whole_store, "fixture").expect("load whole 2");
        cache2.note_settled(&settled);
        let mut whole_omp = Answer::from_value(&noop_omp);
        cache2.expand_unlisted("omp", &mut whole_omp);
        cache2.apply("omp", &mut whole_omp, true, 0);
        cache2.apply_value("codex", &mutate_codex, true, 0);
        cache2.save(&whole_store, "fixture").expect("save whole 2");

        let mut cp2 = Checkpoint::load(&stream_store, "fixture").expect("load stream 2");
        let args2 = super::super::scan_request(&kinds, 0, json!({}), false, None, false);
        let _ = cp2
            .requests(&stream_store, "fixture", args2, &kinds, &settled, 4_000)
            .expect("requests 2");
        let w = cp2
            .change(&stream_store, "fixture", 0, None, |change| {
                let mut omp = change.tool("omp")?;
                let mut omp_ans = Answer::from_value(&noop_omp);
                change.expand_unlisted("omp", &mut omp_ans)?;
                change.apply("omp", &mut omp, &mut omp_ans, true)?;
                change.put("omp", omp)?;
                let mut codex = change.tool("codex")?;
                change.apply(
                    "codex",
                    &mut codex,
                    &mut Answer::from_value(&mutate_codex),
                    true,
                )?;
                change.put("codex", codex)?;
                Ok(((), true))
            })
            .expect("change stream 2")
            .saved
            .expect("saved 2")
            .expect("write stream 2")
            .0;
        assert_eq!(w.keys, 2);

        let read_all = |store: &Engine| -> Vec<(String, Vec<u8>)> {
            let mut header = None;
            analytics_cache::read_each(store, &[header_key("fixture")], |_, bytes| {
                header = Some(bytes.to_vec());
                Ok(())
            })
            .expect("read header");
            let parsed: Header =
                serde_json::from_slice(header.as_deref().expect("header")).expect("parse");
            let mut keys = vec![header_key("fixture")];
            for (kind, bucket) in &parsed.parts {
                keys.push(part_key("fixture", kind, *bucket));
            }
            let mut out = Vec::new();
            analytics_cache::read_each(store, &keys, |k, bytes| {
                out.push((k.to_owned(), bytes.to_vec()));
                Ok(())
            })
            .expect("read parts");
            out.sort_by(|a, b| a.0.cmp(&b.0));
            out
        };
        assert_eq!(read_all(&whole_store), read_all(&stream_store));
    }
}
