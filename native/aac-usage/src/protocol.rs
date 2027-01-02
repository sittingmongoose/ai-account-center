use crate::collector::{Collector, DevinCursor, Message, Row, ScanCut, SessionRow};
use crate::discover::{self, Env};
use crate::prior::{CompactHash, PriorPrint, PriorState, RawFingerprints, SettledConfirmed, unpack_settled_into};
use crate::read;
use crate::util::{self, Print, ReadProgress};
use base64::{Engine as _, engine::general_purpose::STANDARD_NO_PAD};
use serde::de::{self, DeserializeSeed, Deserializer, MapAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const VERSION: u64 = 2;
pub const PROTOCOL: u64 = 3;
pub const NAME: &str = "aac-usage-scan";
pub const KINDS: [&str; 10] = [
    "claude",
    "codex",
    "omp",
    "muse",
    "zcode",
    "antigravity",
    "vibe",
    "devin",
    "cursor",
    "grok",
];
const MAX_REQUEST_BYTES: usize = 8 * 1024 * 1024;
const MAX_SETTLED_BYTES: usize = crate::prior::MAX_SETTLED_BYTES;
const EXTRA_ROOTS_MAX: usize = 16;
const EXTRA_ZCODE_DBS_MAX: usize = 2048;
const EXPERIMENT_ROOTS_MAX: usize = 256;
const MAX_GROK_ATOMIC_BYTES: usize = 64 * 1024 * 1024;

fn grok_frame(encoded: &str) -> Option<(Vec<u8>, usize)> {
    let compressed = STANDARD_NO_PAD.decode(encoded).ok()?;
    let size = zstd::zstd_safe::get_frame_content_size(&compressed).ok()??;
    let size = usize::try_from(size)
        .ok()
        .filter(|size| *size <= MAX_GROK_ATOMIC_BYTES)?;
    let frame = zstd::zstd_safe::find_frame_compressed_size(&compressed).ok()?;
    (frame == compressed.len()).then_some((compressed, size))
}

pub fn unpack_grok_atomic(encoded: &str) -> Option<Vec<u8>> {
    let (compressed, size) = grok_frame(encoded)?;
    let data = zstd::bulk::decompress(&compressed, size).ok()?;
    (data.len() == size).then_some(data)
}

pub fn read_grok_atomic<T: serde::de::DeserializeOwned>(encoded: &str) -> Option<T> {
    use std::io::Read;

    let (compressed, size) = grok_frame(encoded)?;
    let mut decoder = zstd::stream::read::Decoder::with_buffer(compressed.as_slice()).ok()?;
    decoder.window_log_max(MAX_GROK_ATOMIC_BYTES.ilog2()).ok()?;
    let mut bytes = std::io::BufReader::new(decoder).take(size as u64 + 1);
    let value = serde_json::from_reader(&mut bytes).ok()?;
    (bytes.limit() == 1).then_some(value)
}

fn pack_grok_atomic(data: &[u8], cap: usize) -> Option<Vec<u8>> {
    if data.len() > MAX_GROK_ATOMIC_BYTES {
        return None;
    }
    let packed = zstd::bulk::compress(data, 1).ok()?;
    let encoded_len = base64::encoded_len(packed.len(), false)?;
    let prefix = format!(
        r#"{{"version":{VERSION},"truncated":true,"kinds":{{"grok":{{"state":"pending","fingerprints":{{}}}}}},"rows":[],"srows":[],"grokAtomic":""#
    );
    const SUFFIX: &[u8] = br#""}"#;
    let total = prefix.len().checked_add(encoded_len)?.checked_add(SUFFIX.len())?;
    if total > cap {
        return None;
    }
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(prefix.as_bytes());
    let start = out.len();
    out.resize(start + encoded_len, 0);
    let written = STANDARD_NO_PAD.encode_slice(&packed, &mut out[start..]).ok()?;
    out.truncate(start + written);
    out.extend_from_slice(SUFFIX);
    Some(out)
}

#[derive(Clone)]
pub struct Request {
    pub kinds: Vec<String>,
    pub min_date_ms: i64,
    pub messages_before_ms: Option<i64>,
    pub immutable: bool,
    pub fingerprints: Map<String, Value>,
    pub prior: PriorState,
    pub extra_roots: Map<String, Value>,
    pub experiment_roots: Map<String, Value>,
    pub budget: f64,
    pub presence: bool,
    pub messages: bool,
    pub cwd: bool,
    pub line_budget: Option<u64>,
}

impl Request {
    pub fn prior_print_json(&self, kind: &str, key: &str) -> Option<Value> {
        if let Some(val) = self.fingerprints.get(kind).and_then(|m| m.get(key)) {
            return Some(val.clone());
        }
        self.prior
            .kinds
            .get(kind)
            .and_then(|m| m.get_str(key).map(|p| m.print_to_json(p)))
    }
}

pub fn pack_settled(prints: &Map<String, Value>) -> Option<String> {
    let bytes = serde_json::to_vec(prints).ok()?;
    if bytes.len() > MAX_SETTLED_BYTES {
        return None;
    }
    Some(STANDARD_NO_PAD.encode(zstd::bulk::compress(&bytes, 1).ok()?))
}

pub fn pack_settled_from_reader(mut reader: impl std::io::Read) -> Option<String> {
    let mut compressed = Vec::new();
    let mut encoder = zstd::stream::write::Encoder::new(&mut compressed, 1).ok()?;
    let copied = std::io::copy(&mut reader, &mut encoder).ok()? as usize;
    if copied > MAX_SETTLED_BYTES {
        return None;
    }
    encoder.finish().ok()?;
    Some(STANDARD_NO_PAD.encode(&compressed))
}

fn valid_extra_root(value: &Value) -> bool {
    let Some(text) = value.as_str() else {
        return false;
    };
    if text.is_empty() || text.chars().count() > 1024 || text.contains('\0') {
        return false;
    }
    if text.replace('\\', "/").split('/').any(|part| part == "..") {
        return false;
    }
    crate::fsx::absolute_text(text)
}

#[derive(Default)]
struct RawRequestFields<'de> {
    kinds: Option<Value>,
    min_date_ms: Option<Value>,
    messages_before_ms: Option<Value>,
    immutable_sqlite: Option<Value>,
    zcode_records: Option<Value>,
    presence: Option<Value>,
    messages: Option<Value>,
    cwd: Option<Value>,
    deadline_ms: Option<Value>,
    fingerprints_present: bool,
    fingerprints_valid: bool,
    fingerprints: RawFingerprints<'de>,
    extra_roots: Option<Value>,
    experiment_roots: Option<Value>,
    fixture: Option<Value>,
    unknown_field: bool,
}

struct RawRequestSeed {
    allow_fixture: bool,
}

impl<'de> de::DeserializeSeed<'de> for RawRequestSeed {
    type Value = Result<RawRequestFields<'de>, &'static str>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        struct V {
            allow_fixture: bool,
        }
        impl<'de> Visitor<'de> for V {
            type Value = Result<RawRequestFields<'de>, &'static str>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a scan request JSON object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut fields = RawRequestFields {
                    fingerprints_valid: true,
                    ..RawRequestFields::default()
                };
                while let Some(key) = map.next_key::<std::borrow::Cow<'de, str>>()? {
                    match key.as_ref() {
                        "kinds" => fields.kinds = Some(map.next_value()?),
                        "minDateMs" => fields.min_date_ms = Some(map.next_value()?),
                        "messagesBeforeMs" => fields.messages_before_ms = Some(map.next_value()?),
                        "immutableSqlite" => fields.immutable_sqlite = Some(map.next_value()?),
                        "zcodeRecords" => fields.zcode_records = Some(map.next_value()?),
                        "presence" => fields.presence = Some(map.next_value()?),
                        "messages" => fields.messages = Some(map.next_value()?),
                        "cwd" => fields.cwd = Some(map.next_value()?),
                        "deadlineMs" => fields.deadline_ms = Some(map.next_value()?),
                        "extraRoots" => fields.extra_roots = Some(map.next_value()?),
                        "experimentRoots" => fields.experiment_roots = Some(map.next_value()?),
                        "fingerprints" => {
                            fields.fingerprints_present = true;
                            let parsed: FingerprintsOrInvalid<'de> = map.next_value()?;
                            match parsed {
                                FingerprintsOrInvalid::Valid(fp) => {
                                    fields.fingerprints = *fp;
                                    fields.fingerprints_valid = true;
                                }
                                FingerprintsOrInvalid::Invalid => {
                                    fields.fingerprints = RawFingerprints::default();
                                    fields.fingerprints_valid = false;
                                }
                            }
                        }
                        "_scanFixture" if self.allow_fixture => {
                            fields.fixture = Some(map.next_value()?);
                        }
                        _ => {
                            let _: de::IgnoredAny = map.next_value()?;
                            fields.unknown_field = true;
                        }
                    }
                }
                Ok(Ok(fields))
            }

            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(Err("request must be an object"))
            }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(Err("request must be an object"))
            }
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(Err("request must be an object"))
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(Err("request must be an object"))
            }
            fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(Err("request must be an object"))
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(Err("request must be an object"))
            }
            fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<de::IgnoredAny>()?.is_some() {}
                Ok(Err("request must be an object"))
            }
        }
        deserializer.deserialize_any(V {
            allow_fixture: self.allow_fixture,
        })
    }
}

enum FingerprintsOrInvalid<'de> {
    Valid(Box<RawFingerprints<'de>>),
    Invalid,
}

impl<'de> Deserialize<'de> for FingerprintsOrInvalid<'de> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = FingerprintsOrInvalid<'de>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a fingerprints object")
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                let fp = RawFingerprints::deserialize(de::value::MapAccessDeserializer::new(map))?;
                Ok(FingerprintsOrInvalid::Valid(Box::new(fp)))
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(FingerprintsOrInvalid::Invalid)
            }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(FingerprintsOrInvalid::Invalid)
            }
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(FingerprintsOrInvalid::Invalid)
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(FingerprintsOrInvalid::Invalid)
            }
            fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(FingerprintsOrInvalid::Invalid)
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(FingerprintsOrInvalid::Invalid)
            }
            fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<de::IgnoredAny>()?.is_some() {}
                Ok(FingerprintsOrInvalid::Invalid)
            }
        }
        deserializer.deserialize_any(V)
    }
}

fn parse_request_inner(raw: &[u8], allow_fixture: bool) -> Result<(Request, Option<Value>), String> {
    if raw.is_empty() || raw.len() > MAX_REQUEST_BYTES {
        return Err("request is missing or too large".into());
    }
    let mut de = serde_json::Deserializer::from_slice(raw);
    let fields = de::DeserializeSeed::deserialize(RawRequestSeed { allow_fixture }, &mut de)
        .map_err(|_| "request is not valid JSON".to_string())?;
    de.end().map_err(|_| "request is not valid JSON".to_string())?;
    let mut fields = fields.map_err(str::to_string)?;
    if fields.unknown_field {
        return Err("request has unknown fields".into());
    }
    let kinds = fields
        .kinds
        .as_ref()
        .and_then(Value::as_array)
        .ok_or("request.kinds must list kinds")?;
    if kinds.is_empty() || kinds.iter().any(|k| !k.as_str().is_some_and(|k| KINDS.contains(&k))) {
        return Err("request.kinds must list claude, codex, omp, muse, zcode and/or antigravity".into());
    }
    let mut ordered: Vec<String> = Vec::new();
    for kind in kinds.iter().filter_map(Value::as_str) {
        if !ordered.iter().any(|k| k == kind) {
            ordered.push(kind.to_string());
        }
    }
    let min_date = match fields.min_date_ms.as_ref() {
        Some(Value::Number(n)) if n.as_f64().is_some_and(|v| v >= 0.0) => n.as_f64().unwrap_or(0.0) as i64,
        _ => return Err("request.minDateMs must be a non-negative number".into()),
    };
    let messages_before_ms = fields
        .messages_before_ms
        .as_ref()
        .map(|value| {
            value
                .as_i64()
                .filter(|&end| end > min_date)
                .ok_or("request.messagesBeforeMs must be an integer after minDateMs")
        })
        .transpose()?;
    let flag = |val: Option<&Value>, name: &str, default: bool| -> Result<bool, String> {
        match val {
            None => Ok(default),
            Some(Value::Bool(value)) => Ok(*value),
            _ => Err(format!("request.{name} must be a boolean")),
        }
    };
    let immutable = flag(fields.immutable_sqlite.as_ref(), "immutableSqlite", true)?;
    if flag(fields.zcode_records.as_ref(), "zcodeRecords", false)? {
        return Err("request.zcodeRecords is not supported by this reader".into());
    }
    if messages_before_ms.is_some() && fields.fingerprints_present {
        return Err("request.fingerprints must be omitted when messagesBeforeMs is set".into());
    }
    if fields.fingerprints_present && !fields.fingerprints_valid {
        return Err("request.fingerprints must be an object".into());
    }
    let mut prior = fields.fingerprints.state;
    let non_object_kinds = fields.fingerprints.non_object_kinds;
    let mut packed_raw = fields.fingerprints.settled_packed_raw;
    for kind in &ordered {
        if let Some(encoded) = packed_raw.remove(kind) {
            if non_object_kinds.contains(kind) {
                return Err("invalid fingerprints for packed kind".into());
            }
            let entry = prior.kinds.entry(kind.clone()).or_default();
            unpack_settled_into(&encoded, entry).ok_or("invalid packed settled fingerprints")?;
            drop(encoded);
            prior.settled_packed_kinds.insert(kind.clone());
        }
    }
    drop(packed_raw);
    let extra_roots = match fields.extra_roots.take() {
        None => Map::new(),
        Some(Value::Object(map)) => map,
        _ => return Err("request.extraRoots must map kinds to absolute paths".into()),
    };
    for (kind, paths) in &extra_roots {
        let max = if kind == "zcode" {
            EXTRA_ZCODE_DBS_MAX
        } else {
            EXTRA_ROOTS_MAX
        };
        let ok = ["claude", "codex", "omp", "muse", "zcode"].contains(&kind.as_str())
            && paths
                .as_array()
                .is_some_and(|list| list.len() <= max && list.iter().all(valid_extra_root));
        if !ok {
            return Err("request.extraRoots must map kinds to absolute paths".into());
        }
    }
    let experiment_roots = match fields.experiment_roots.take() {
        None => Map::new(),
        Some(Value::Object(map)) => map,
        _ => return Err("request.experimentRoots must map kinds to absolute paths".into()),
    };
    for (kind, paths) in &experiment_roots {
        let ok = ["claude", "codex", "omp", "muse"].contains(&kind.as_str())
            && paths
                .as_array()
                .is_some_and(|list| list.len() <= EXPERIMENT_ROOTS_MAX && list.iter().all(valid_extra_root));
        if !ok {
            return Err("request.experimentRoots must map kinds to absolute paths".into());
        }
    }
    let budget = match fields.deadline_ms.as_ref() {
        None => 20.0,
        Some(Value::Number(n)) => match n.as_f64() {
            Some(v) if (1000.0..=120_000.0).contains(&v) => v / 1000.0,
            _ => return Err("request.deadlineMs must be within 1s and 120s".into()),
        },
        _ => return Err("request.deadlineMs must be within 1s and 120s".into()),
    };
    let request = Request {
        kinds: ordered,
        min_date_ms: min_date,
        messages_before_ms,
        immutable,
        fingerprints: Map::new(),
        prior,
        extra_roots,
        experiment_roots,
        budget,
        presence: flag(fields.presence.as_ref(), "presence", false)?,
        messages: flag(fields.messages.as_ref(), "messages", false)?,
        cwd: flag(fields.cwd.as_ref(), "cwd", true)?,
        line_budget: None,
    };
    Ok((request, fields.fixture))
}

pub fn parse_request(raw: &[u8]) -> Result<Request, String> {
    parse_request_inner(raw, false).map(|(request, _)| request)
}

pub fn parse_request_with_fixture(raw: &[u8]) -> Result<(Request, Option<Value>), String> {
    parse_request_inner(raw, true)
}

fn extras(request: &Request, kind: &str) -> Vec<PathBuf> {
    paths_of(&request.extra_roots, kind)
}

type ExperimentDirs = (Vec<PathBuf>, Option<(usize, Option<usize>)>, Vec<PathBuf>);

fn experiment_dirs(
    found: &mut Option<discover::ExperimentRoots>,
    request: &Request,
    home: &Path,
    kind: &str,
    index: Option<&Path>,
) -> ExperimentDirs {
    let discovered = found.get_or_insert_with(|| match index {
        Some(cache) => {
            discover::experiment_roots_indexed(home, cache, Duration::from_secs(2), discover::EXPERIMENT_MAX_ENTRIES)
        }
        None => discover::experiment_roots(home, Duration::from_secs(2)),
    });
    let mut list = paths_of(&request.experiment_roots, kind);
    for path in discovered.found.get(kind).cloned().unwrap_or_default() {
        if !list.contains(&path) {
            list.push(path);
        }
    }
    (
        list,
        discovered.limits.get(kind).copied(),
        discovered.failed.get(kind).cloned().unwrap_or_default(),
    )
}

fn paths_of(map: &Map<String, Value>, kind: &str) -> Vec<PathBuf> {
    map.get(kind)
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(Value::as_str).map(PathBuf::from).collect())
        .unwrap_or_default()
}

struct RowWire<'a>(&'a Row);

impl Serialize for RowWire<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let row = self.0;
        let len =
            10 + usize::from(row.provider.is_some()) + usize::from(row.session.is_some()) + usize::from(row.stamped);
        let mut map = serializer.serialize_map(Some(len))?;
        map.serialize_entry("k", &row.kind)?;
        map.serialize_entry("f", &row.filekey)?;
        map.serialize_entry("m", &row.model)?;
        if let Some(provider) = &row.provider {
            map.serialize_entry("p", provider)?;
        }
        map.serialize_entry("h", &row.hour)?;
        if let Some(session) = &row.session {
            map.serialize_entry("s", session)?;
        }
        map.serialize_entry("i", &row.tokens[0])?;
        map.serialize_entry("o", &row.tokens[1])?;
        map.serialize_entry("cr", &row.tokens[2])?;
        map.serialize_entry("cw", &row.tokens[3])?;
        map.serialize_entry("c", &row.cost)?;
        map.serialize_entry("n", &row.events)?;
        if row.stamped {
            map.serialize_entry("costBasis", "stamped")?;
        }
        map.end()
    }
}

struct SessionRowWire<'a>(&'a SessionRow);

impl Serialize for SessionRowWire<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let row = self.0;
        let len = 12 + usize::from(row.provider.is_some()) + usize::from(row.stamped);
        let mut map = serializer.serialize_map(Some(len))?;
        map.serialize_entry("k", &row.kind)?;
        map.serialize_entry("f", &row.filekey)?;
        map.serialize_entry("s", &row.session)?;
        map.serialize_entry("m", &row.model)?;
        if let Some(provider) = &row.provider {
            map.serialize_entry("p", provider)?;
        }
        map.serialize_entry("a", &row.first)?;
        map.serialize_entry("z", &row.last)?;
        map.serialize_entry("i", &row.tokens[0])?;
        map.serialize_entry("o", &row.tokens[1])?;
        map.serialize_entry("cr", &row.tokens[2])?;
        map.serialize_entry("cw", &row.tokens[3])?;
        map.serialize_entry("c", &row.cost)?;
        map.serialize_entry("n", &row.events)?;
        if row.stamped {
            map.serialize_entry("costBasis", "stamped")?;
        }
        map.end()
    }
}

struct MessageWire<'a>(&'a Message);

impl Serialize for MessageWire<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let m = self.0;
        let mut map = serializer.serialize_map(Some(12))?;
        map.serialize_entry("k", &m.kind)?;
        map.serialize_entry("f", &m.filekey)?;
        map.serialize_entry("key", &m.key)?;
        map.serialize_entry("at", &m.at)?;
        map.serialize_entry("s", &m.session)?;
        map.serialize_entry("m", &m.model)?;
        map.serialize_entry("p", &m.provider)?;
        map.serialize_entry("i", &m.tokens[0])?;
        map.serialize_entry("o", &m.tokens[1])?;
        map.serialize_entry("cr", &m.tokens[2])?;
        map.serialize_entry("cw", &m.tokens[3])?;
        map.serialize_entry("c", &m.cost)?;
        map.end()
    }
}

enum SettledWire {
    Packed(Vec<(CompactHash, u64)>),
    Full(Vec<(CompactHash, u64, Value)>),
}

impl SettledWire {
    fn len(&self) -> usize {
        match self {
            Self::Packed(entries) => entries.len(),
            Self::Full(entries) => entries.len(),
        }
    }

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn sorted_keys(&self) -> Vec<&CompactHash> {
        let mut keys: Vec<&CompactHash> = match self {
            Self::Packed(entries) => entries.iter().map(|(key, _)| key).collect(),
            Self::Full(entries) => entries.iter().map(|(key, _, _)| key).collect(),
        };
        keys.sort_unstable();
        keys
    }

    fn hex_keys(&self) -> HashSet<String> {
        match self {
            Self::Packed(entries) => entries.iter().map(|(key, _)| key.to_hex_string()).collect(),
            Self::Full(entries) => entries.iter().map(|(key, _, _)| key.to_hex_string()).collect(),
        }
    }

    fn pack(&mut self) -> bool {
        let Self::Full(entries) = self else {
            return false;
        };
        if entries.is_empty() {
            return false;
        }
        let packed = std::mem::take(entries)
            .into_iter()
            .map(|(key, slot, _)| (key, slot))
            .collect();
        *self = Self::Packed(packed);
        true
    }
}

struct KindFingerprintsWire {
    settled: SettledWire,
    quiet: Vec<String>,
    fresh: BTreeMap<String, Print>,
    omit_confirmations: bool,
}

struct QuietConfirmed;

impl Serialize for QuietConfirmed {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(1))?;
        map.serialize_entry("settledConfirmed", &true)?;
        map.end()
    }
}

impl Serialize for KindFingerprintsWire {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        if self.omit_confirmations {
            for (key, print) in &self.fresh {
                map.serialize_entry(key, print)?;
            }
            return map.end();
        }
        match &self.settled {
            SettledWire::Packed(entries) => {
                for (key, slot) in entries {
                    if !self.fresh.is_empty() && self.fresh.contains_key(&key.to_hex_string()) {
                        continue;
                    }
                    map.serialize_entry(key, &SettledConfirmed(*slot))?;
                }
            }
            SettledWire::Full(entries) => {
                for (key, _, val) in entries {
                    if !self.fresh.is_empty() && self.fresh.contains_key(&key.to_hex_string()) {
                        continue;
                    }
                    map.serialize_entry(key, val)?;
                }
            }
        }
        for key in &self.quiet {
            map.serialize_entry(key, &QuietConfirmed)?;
        }
        for (key, print) in &self.fresh {
            map.serialize_entry(key, print)?;
        }
        map.end()
    }
}

#[derive(Clone, Default, PartialEq)]
struct MsgState {
    msg_through: Option<u64>,
    msg_head: Option<String>,
    codex_message_prefix: Option<crate::util::CodexMessagePrefix>,
    msg_future_after: Option<i64>,
    msg_copies: Option<bool>,
    msg_ids: Option<Value>,
    zcode_msg_rowid: Option<i64>,
    sqlite_min_date_ms: Option<i64>,
    devin_pending_messages: Option<Box<crate::read::devin::PendingMessages>>,
    devin_next_key: Option<String>,
    devin_cut_overlap_ms: Option<u64>,
    devin_cut_replay: Option<Box<crate::read::devin::CutReplay>>,
    devin_null_messages: Option<Box<crate::read::devin::NullMessages>>,
    devin_clock_ms: bool,
}

impl MsgState {
    fn from_print(print: &Print) -> Self {
        Self {
            msg_through: print.msg_through,
            msg_head: print.msg_head.clone(),
            codex_message_prefix: print.codex_message_prefix.clone(),
            msg_future_after: print.msg_future_after,
            msg_copies: print.msg_copies,
            msg_ids: print.msg_ids.clone(),
            zcode_msg_rowid: print.zcode_msg_rowid,
            sqlite_min_date_ms: print.sqlite_min_date_ms,
            devin_pending_messages: print.devin_pending_messages.clone(),
            devin_next_key: print.devin_next_key.clone(),
            devin_cut_overlap_ms: print.devin_cut_overlap_ms,
            devin_cut_replay: print.devin_cut_replay.clone(),
            devin_null_messages: print.devin_null_messages.clone(),
            devin_clock_ms: print.devin_clock_ms,
        }
    }

    fn from_prior(prior: &PriorPrint) -> Self {
        let pending = prior.devin_pending_messages();
        let nulls = prior.devin_null_messages();
        Self {
            msg_through: prior.msg_through(),
            msg_head: prior.msg_head().map(|head| head.to_hex_string()),
            codex_message_prefix: prior.codex_message_prefix().cloned(),
            msg_future_after: prior.msg_future_after(),
            msg_copies: prior.msg_copies().then_some(true),
            msg_ids: prior
                .extra("msgIds")
                .and_then(|raw| serde_json::from_str(raw.get()).ok()),
            zcode_msg_rowid: prior.zcode_msg_rowid(),
            sqlite_min_date_ms: prior.sqlite_min_date_ms(),
            devin_pending_messages: (!pending.is_empty()).then(|| Box::new(pending)),
            devin_next_key: prior.devin_next_key(),
            devin_cut_overlap_ms: prior.devin_cut_overlap_ms(),
            devin_cut_replay: prior.devin_cut_replay().map(Box::new),
            devin_null_messages: (!nulls.is_empty()).then(|| Box::new(nulls)),
            devin_clock_ms: prior.devin_clock_ms(),
        }
    }

    fn is_codex_head_upgrade(through: u64, prior: &str, current: &str) -> bool {
        let Some(next) = crate::util::CodexMessagePrefix::from_complete(through, current) else {
            return false;
        };
        if next.midstate.is_none() {
            return false;
        }
        match crate::util::CodexMessagePrefix::from_complete(through, prior) {
            Some(prev) => {
                prev.midstate.is_none()
                    || (prev.digest == next.digest && prev.midstate == next.midstate && prev.tail == next.tail)
            }
            None => prior.len() == 64 && prior.bytes().all(|byte| byte.is_ascii_hexdigit()),
        }
    }

    fn same_saved_progress(&self, other: &Self) -> bool {
        let same_head = self.msg_head == other.msg_head
            || (self.codex_message_prefix.is_none()
                && other.codex_message_prefix.is_none()
                && self
                    .msg_through
                    .zip(self.msg_head.as_deref())
                    .zip(other.msg_head.as_deref())
                    .is_some_and(|((through, prior), current)| Self::is_codex_head_upgrade(through, prior, current)));
        self.msg_through == other.msg_through
            && same_head
            && self.codex_message_prefix == other.codex_message_prefix
            && self.msg_future_after == other.msg_future_after
            && self.msg_copies == other.msg_copies
            && self.msg_ids == other.msg_ids
            && self.zcode_msg_rowid == other.zcode_msg_rowid
            && self.sqlite_min_date_ms == other.sqlite_min_date_ms
            && self.devin_pending_messages == other.devin_pending_messages
            && self.devin_next_key == other.devin_next_key
            && self.devin_cut_overlap_ms == other.devin_cut_overlap_ms
            && self.devin_cut_replay == other.devin_cut_replay
            && self.devin_null_messages == other.devin_null_messages
            && self.devin_clock_ms == other.devin_clock_ms
    }

    fn apply_to(&self, print: &mut Print) {
        print.msg_through = self.msg_through;
        print.msg_head = self.msg_head.clone();
        print.codex_message_prefix = self.codex_message_prefix.clone();
        print.msg_future_after = self.msg_future_after;
        print.msg_copies = self.msg_copies;
        print.msg_ids = self.msg_ids.clone();
        print.zcode_msg_rowid = self.zcode_msg_rowid;
        print.devin_pending_messages = self.devin_pending_messages.clone();
        print.devin_next_key = self.devin_next_key.clone();
        print.devin_cut_overlap_ms = self.devin_cut_overlap_ms;
        print.devin_cut_replay = self.devin_cut_replay.clone();
        print.devin_null_messages = self.devin_null_messages.clone();
        print.devin_clock_ms = self.devin_clock_ms;
    }
}

fn is_whole_store(kind: &str) -> bool {
    matches!(kind, "zcode" | "antigravity" | "devin")
}

fn whole_store_drain_start(kind: &str, prior: Option<&crate::prior::PriorPrint>, widened: bool) -> Option<i64> {
    if widened {
        return None;
    }
    if let Some(start) = prior.and_then(crate::prior::PriorPrint::msg_future_after) {
        return Some(start);
    }
    prior
        .filter(|state| state.msg_head().is_some_and(|head| head.eq_str("store")))
        .and_then(crate::prior::PriorPrint::msg_through)
        .map(|mark| {
            i64::try_from(whole_store_mark_time(kind, mark))
                .unwrap_or(i64::MAX)
                .saturating_sub(Collector::STORE_RESUME_LOOKBACK_MS)
                .max(0)
        })
}

fn whole_store_mark_time(kind: &str, mark: u64) -> u64 {
    if kind == "zcode" {
        let started = mark >> 22;
        if started >= 1_000_000_000 {
            return started;
        }
    }
    mark
}

struct KindAnswer {
    verified_grok_ownership: bool,
    state: &'static str,
    cursor_snapshot: Option<&'static str>,
    cursor_complete: bool,
    fingerprints: KindFingerprintsWire,
    prior_msg_state: HashMap<String, MsgState>,
    prior_unchanged: HashSet<String>,
    prior_quiet: HashSet<String>,
    prior_resume: HashMap<String, ReadProgress>,
    saved_prior: Option<crate::prior::PriorKindMap>,
    settled_packed: bool,
    partial: bool,
    message_recovery_deferred: bool,
    read_failures: Option<usize>,
    replaced_files: Option<Vec<String>>,
    compressed_unread: Option<usize>,
    unfinished: Option<(Vec<Value>, usize)>,
    wal_unread: bool,
    unread_usage: bool,
    estimated_clock: bool,
    unreadable_records: Option<usize>,
    unreadable_folders: Option<usize>,
    optional_search_limited: bool,
    unconfirmed_files: Option<usize>,
    gone_without_note: Vec<String>,
    tombstones_without_note: Vec<String>,
    search_limit: Option<(usize, Option<usize>)>,
    unreadable: bool,
    ledger: Option<LedgerWire>,
}

struct LedgerWire {
    id: String,
    digests: String,
    held: String,
    sent: Option<String>,
    next: Option<usize>,
    by_exception: bool,
    unconfirmed: Vec<CompactHash>,
}

struct LedgerAck<'a>(&'a LedgerWire);

impl Serialize for LedgerAck<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("id", &self.0.id)?;
        map.serialize_entry("digests", &self.0.digests)?;
        map.serialize_entry("held", &self.0.held)?;
        if let Some(sent) = &self.0.sent {
            map.serialize_entry("sent", sent)?;
        }
        if let Some(next) = self.0.next {
            map.serialize_entry("next", &next)?;
        }
        map.end()
    }
}

impl KindAnswer {
    fn gone(&self, ledger: &LedgerWire) -> Vec<String> {
        let quiet: HashSet<&str> = self.fingerprints.quiet.iter().map(String::as_str).collect();
        ledger
            .unconfirmed
            .iter()
            .map(CompactHash::to_hex_string)
            .filter(|key| !self.fingerprints.fresh.contains_key(key) && !quiet.contains(key.as_str()))
            .collect()
    }

    fn attach_ledger(
        &mut self,
        kind: &str,
        ledger: crate::ledger::KindLedger,
        prior_keys: Vec<CompactHash>,
        slot: u64,
        ran: bool,
    ) -> crate::ledger::CheckedCommit {
        let by_exception = ran && ledger.by_exception() && self.cursor_snapshot.is_none();
        let unconfirmed = if by_exception {
            let settled = self.fingerprints.settled.sorted_keys();
            prior_keys
                .into_iter()
                .filter(|key| settled.binary_search(&key).is_err())
                .collect()
        } else {
            Vec::new()
        };
        self.fingerprints.omit_confirmations = by_exception;
        self.ledger = Some(LedgerWire {
            id: ledger.id.clone(),
            digests: ledger.digests.to_wire(),
            held: ledger.held.to_wire(),
            sent: ledger.sent.map(|sent| sent.to_wire()),
            next: ledger.next,
            by_exception,
            unconfirmed,
        });
        let changed = self
            .fingerprints
            .fresh
            .iter()
            .filter(|(key, _)| !self.prior_quiet.contains(*key))
            .map(|(key, print)| (key.clone(), crate::ledger::entry_bucket(key, print.path_key.as_deref())))
            .collect();
        crate::ledger::CheckedCommit::new(kind, ledger, slot, ran && !self.partial, changed)
    }
}

impl Serialize for KindAnswer {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("state", self.state)?;
        if self.verified_grok_ownership
            && self.state == "ok"
            && !self.fingerprints.fresh.values().any(|print| {
                print
                    .progress
                    .as_ref()
                    .is_some_and(|progress| progress.through.is_some())
            })
        {
            map.serialize_entry("verifiedGrokOwnership", &true)?;
        }
        if let Some(snapshot) = self.cursor_snapshot {
            map.serialize_entry("cursorSnapshot", snapshot)?;
        }
        if self.cursor_complete {
            map.serialize_entry("cursorComplete", &true)?;
        }
        map.serialize_entry("fingerprints", &self.fingerprints)?;
        if self.settled_packed {
            map.serialize_entry("settledPacked", &true)?;
        }
        if self.partial {
            map.serialize_entry("partial", &true)?;
        }
        if let Some(ledger) = &self.ledger {
            map.serialize_entry("settledLedger", &LedgerAck(ledger))?;
            if ledger.by_exception && !self.partial {
                map.serialize_entry("confirmedUnlisted", &true)?;
                let gone = self.gone(ledger);
                if !gone.is_empty() {
                    map.serialize_entry("gone", &gone)?;
                }
            }
        }
        if self.message_recovery_deferred {
            map.serialize_entry("messageRecoveryDeferred", &true)?;
        }
        if let Some(count) = self.read_failures {
            map.serialize_entry("readFailures", &count)?;
        }
        if let Some(files) = &self.replaced_files {
            map.serialize_entry("replacedFiles", files)?;
        }
        if let Some(count) = self.compressed_unread {
            map.serialize_entry("compressedUnread", &count)?;
        }
        if let Some((unfinished, count)) = &self.unfinished {
            map.serialize_entry("unfinished", unfinished)?;
            map.serialize_entry("unfinishedCount", count)?;
        }
        if self.wal_unread {
            map.serialize_entry("walUnread", &true)?;
        }
        if self.unread_usage {
            map.serialize_entry("unreadUsage", &true)?;
        }
        if self.estimated_clock {
            map.serialize_entry("estimatedClock", &true)?;
        }
        if let Some(count) = self.unreadable_records {
            map.serialize_entry("unreadableRecords", &count)?;
        }
        if let Some(count) = self.unreadable_folders {
            map.serialize_entry("unreadableFolders", &count)?;
        }
        if self.optional_search_limited {
            map.serialize_entry("optionalSearchLimited", &true)?;
        }
        if let Some(count) = self.unconfirmed_files {
            map.serialize_entry("unconfirmedFiles", &count)?;
        }
        if !self.gone_without_note.is_empty() {
            map.serialize_entry("goneWithoutNote", &self.gone_without_note)?;
        }
        if !self.tombstones_without_note.is_empty() {
            map.serialize_entry("tombstonesWithoutNote", &self.tombstones_without_note)?;
        }
        if let Some((read, seen)) = self.search_limit {
            map.serialize_entry("searchLimit", &json!({"read": read, "found": seen}))?;
        }
        if self.unreadable {
            map.serialize_entry("unreadable", &true)?;
        }
        map.end()
    }
}

struct RowsSlice<'a>(&'a [Row]);

impl Serialize for RowsSlice<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        let mut seq = serializer.serialize_seq(Some(self.0.len()))?;
        for row in self.0 {
            seq.serialize_element(&RowWire(row))?;
        }
        seq.end()
    }
}

struct SessionRowsSlice<'a>(&'a [SessionRow]);

impl Serialize for SessionRowsSlice<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        let mut seq = serializer.serialize_seq(Some(self.0.len()))?;
        for row in self.0 {
            seq.serialize_element(&SessionRowWire(row))?;
        }
        seq.end()
    }
}

struct MessagesSlice<'a>(&'a [Message]);

impl Serialize for MessagesSlice<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        let mut seq = serializer.serialize_seq(Some(self.0.len()))?;
        for m in self.0 {
            seq.serialize_element(&MessageWire(m))?;
        }
        seq.end()
    }
}

#[derive(Deserialize, Default)]
struct Delivered<'a> {
    #[serde(borrow, default)]
    kinds: HashMap<std::borrow::Cow<'a, str>, DeliveredKind<'a>>,
}

#[derive(Deserialize)]
struct DeliveredKind<'a> {
    #[serde(borrow, default)]
    fingerprints: HashMap<std::borrow::Cow<'a, str>, de::IgnoredAny>,
    #[serde(default, rename = "messagePageOnly")]
    message_page_only: bool,
}

#[derive(Deserialize)]
struct AtomicWrapper<'a> {
    #[serde(borrow, rename = "grokAtomic")]
    grok_atomic: Option<std::borrow::Cow<'a, str>>,
}

enum Applied {
    Plain,
    Packed(Vec<u8>),
    CorruptPacked,
}

impl<'a> Delivered<'a> {
    fn of(bytes: &'a [u8]) -> Self {
        serde_json::from_slice(bytes).unwrap_or_default()
    }

    fn applied_state(bytes: &[u8]) -> Applied {
        const KEY: &[u8] = b"\"grokAtomic\"";
        if !bytes.windows(KEY.len()).any(|window| window == KEY) {
            return Applied::Plain;
        }
        let Ok(wrapper) = serde_json::from_slice::<AtomicWrapper<'_>>(bytes) else {
            return Applied::CorruptPacked;
        };
        let Some(encoded) = wrapper.grok_atomic else {
            return Applied::Plain;
        };
        match unpack_grok_atomic(&encoded) {
            Some(inner) => Applied::Packed(inner),
            None => Applied::CorruptPacked,
        }
    }

    fn applied(bytes: &[u8]) -> Option<Vec<u8>> {
        match Self::applied_state(bytes) {
            Applied::Packed(inner) => Some(inner),
            Applied::Plain | Applied::CorruptPacked => None,
        }
    }

    fn carries(&self, kind: &str, key: &str) -> bool {
        self.kinds
            .get(kind)
            .is_some_and(|data| data.fingerprints.contains_key(key))
    }

    fn carries_rows(&self, kind: &str) -> bool {
        self.kinds.get(kind).is_some_and(|data| !data.message_page_only)
    }
}

struct ScanAnswer {
    truncated: bool,
    discovery_truncated: bool,
    cuts: BTreeMap<String, ScanCut>,
    kinds: Vec<(String, KindAnswer)>,
    rows: Vec<Row>,
    srows: Vec<SessionRow>,
    discovery: Value,
    sessions: Map<String, Value>,
    unanswered_mounts: usize,
    messages_wanted: bool,
    messages: Vec<Message>,
    messages_limit: Option<usize>,
    messages_cut: bool,
    agy_ledger: Option<read::antigravity::AgyLedgerPlan>,
    devin_cut_plan: Option<read::devin::DevinCutPlan>,
    grok_moves: Vec<read::grok::OwnershipMove>,
    ledger_commits: Vec<crate::ledger::CheckedCommit>,
    tombstones: bool,
}

impl Serialize for ScanAnswer {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("version", &VERSION)?;
        map.serialize_entry("truncated", &self.truncated)?;
        map.serialize_entry("discoveryTruncated", &self.discovery_truncated)?;
        if !self.cuts.is_empty() {
            map.serialize_entry("cuts", &self.cuts)?;
        }
        map.serialize_entry("kinds", &OrderedKindsWireRef(&self.kinds))?;
        map.serialize_entry("rows", &RowsSlice(&self.rows))?;
        map.serialize_entry("srows", &SessionRowsSlice(&self.srows))?;
        map.serialize_entry("discovery", &self.discovery)?;
        let mut reader = version_json();
        if self.tombstones {
            reader["tombstones"] = Value::Bool(true);
        }
        map.serialize_entry("reader", &reader)?;
        map.serialize_entry("sessions", &self.sessions)?;
        if self.unanswered_mounts > 0 {
            map.serialize_entry("unansweredMounts", &self.unanswered_mounts)?;
        }
        if self.messages_wanted {
            let limit = self
                .messages_limit
                .unwrap_or(self.messages.len())
                .min(self.messages.len());
            map.serialize_entry("messages", &MessagesSlice(&self.messages[..limit]))?;
            if self.messages_cut {
                map.serialize_entry("messagesCut", &true)?;
            }
        }
        map.end()
    }
}

fn restore_whole_store_prior(kind: &str, print: &mut Print, prior: Option<&MsgState>, partial: &mut bool) {
    let widened = print
        .sqlite_min_date_ms
        .zip(prior.and_then(|state| state.sqlite_min_date_ms))
        .is_some_and(|(new_min, old_min)| new_min < old_min);
    if !widened
        && let Some(prior) = prior
        && prior.msg_through.is_some()
    {
        print.msg_through = prior.msg_through;
        print.msg_head = prior.msg_head.as_ref().map(|_| "dirty".to_string());
    } else {
        print.msg_through = Some(0);
        print.msg_head = None;
    }
    print.codex_message_prefix = None;
    if kind == "zcode" || kind == "antigravity" {
        print.msg_future_after = if widened {
            None
        } else if let Some(start) = prior.and_then(|state| state.msg_future_after) {
            Some(start)
        } else if prior.is_some_and(|state| state.msg_head.as_deref() == Some("store")) {
            prior.and_then(|state| state.msg_through).map(|mark| {
                i64::try_from(whole_store_mark_time(kind, mark))
                    .unwrap_or(i64::MAX)
                    .saturating_sub(Collector::STORE_RESUME_LOOKBACK_MS)
                    .max(0)
            })
        } else {
            None
        };
    }
    if kind == "antigravity" {
        print.msg_ids = prior.and_then(|state| state.msg_ids.clone());
    }
    if kind == "zcode" {
        print.zcode_msg_rowid = if !widened
            && let Some(prior) = prior
            && prior.msg_through.is_some()
            && prior.msg_head.is_none()
        {
            prior.zcode_msg_rowid
        } else {
            None
        };
    }
    if kind == "devin" {
        if widened {
            print.devin_next_key = None;
            print.devin_cut_overlap_ms = None;
            print.devin_cut_replay = None;
            print.devin_null_messages = None;
        } else if let Some(prior) = prior {
            print.devin_clock_ms = prior.devin_clock_ms;
            print.devin_next_key = prior.devin_next_key.clone();
            print.devin_cut_overlap_ms = prior.devin_cut_overlap_ms;
            print.devin_cut_replay = prior.devin_cut_replay.clone();
            print.devin_null_messages = prior.devin_null_messages.clone();
        } else {
            print.devin_next_key = None;
            print.devin_cut_overlap_ms = None;
            print.devin_cut_replay = None;
            print.devin_null_messages = None;
        }
        if let Some(prior_pending) = prior.and_then(|state| state.devin_pending_messages.as_ref()) {
            let mut merged = print.devin_pending_messages.take().map(|p| *p).unwrap_or_default();
            merged.merge((**prior_pending).clone());
            *partial |= merged.overflowed();
            if !merged.is_empty() {
                print.devin_pending_messages = Some(Box::new(merged));
            }
        }
    }
}

fn preserve_cursor_state(print: &mut Print, prior: Option<&MsgState>) {
    if let Some(prior) = prior {
        if prior.msg_copies == Some(true) {
            print.msg_copies = Some(true);
        }
        if prior.msg_future_after.is_some() {
            print.msg_future_after = prior.msg_future_after;
        }
    }
}

fn first_devin_forward(messages: &[Message]) -> HashMap<&str, (u64, &str)> {
    let mut first = HashMap::new();
    for message in messages {
        if let Some(DevinCursor::Forward(ms, key)) = &message.devin_cursor {
            first.entry(message.filekey.as_str()).or_insert((*ms, key.as_str()));
        }
    }
    first
}

fn first_devin_overlap(messages: &[Message]) -> HashMap<&str, (u64, &str)> {
    let mut first = HashMap::new();
    for message in messages {
        if let Some(DevinCursor::OverlapReplay(ms, key)) = &message.devin_cursor {
            first.entry(message.filekey.as_str()).or_insert((*ms, key.as_str()));
        }
    }
    first
}

fn apply_devin_cut_replay(print: &mut Print, replay: read::devin::CutReplay) {
    print.msg_through = Some(replay.r72_safe_floor_ms());
    print.msg_head = None;
    print.devin_next_key = None;
    print.devin_cut_overlap_ms = None;
    print.devin_cut_replay = Some(Box::new(replay));
    print.devin_clock_ms = true;
}

fn preserve_devin_cut_on_unkept(
    print: &mut Print,
    prior: Option<&MsgState>,
    plan: Option<&read::devin::DevinCutPlan>,
    changed: bool,
) {
    if plan.is_some_and(|p| p.widened) {
        return;
    }
    let db_changed = plan.map_or(changed, |p| p.changed);
    if let Some(mut replay) = print.devin_cut_replay.take().map(|r| *r) {
        if db_changed {
            replay.note_intervening_change();
        }
        apply_devin_cut_replay(print, replay);
        return;
    }
    if let Some(anchor) = print.devin_cut_overlap_ms.take() {
        let next_ms = prior.and_then(|s| s.msg_through).unwrap_or(0);
        let next_key = prior.and_then(|s| s.devin_next_key.clone());
        let mut replay = read::devin::CutReplay::from_r73_cut(anchor, next_ms, next_key);
        if db_changed {
            replay.note_intervening_change();
        }
        apply_devin_cut_replay(print, replay);
    }
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "t", rename_all = "camelCase")]
pub(crate) enum AggregateKey {
    Row {
        h: String,
        p: String,
        m: String,
        s: String,
        c: bool,
    },
    Session {
        z: i64,
        s: String,
        m: String,
        p: String,
        c: bool,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AggregateCursor {
    pub(crate) aggregate_page: bool,
    pub(crate) after: AggregateKey,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) by_reader: bool,
}

pub(crate) fn paged_by_reader(print: &Print) -> bool {
    print
        .progress
        .as_ref()
        .and_then(|progress| progress.state.as_ref())
        .is_some_and(|state| {
            state.get("aggregatePage") == Some(&Value::Bool(true)) && state.get("byReader") == Some(&Value::Bool(true))
        })
}

fn row_aggregate_key(row: &Row) -> AggregateKey {
    AggregateKey::Row {
        h: row.hour.clone(),
        p: row.provider.clone().unwrap_or_default(),
        m: row.model.clone(),
        s: row.session.clone().unwrap_or_default(),
        c: row.cost > 0.0,
    }
}

fn srow_aggregate_key(row: &SessionRow) -> AggregateKey {
    AggregateKey::Session {
        z: row.last,
        s: row.session.clone(),
        m: row.model.clone(),
        p: row.provider.clone().unwrap_or_default(),
        c: row.cost > 0.0,
    }
}

pub(crate) fn same_aggregate_file(prior: &PriorPrint, print: &Print) -> bool {
    let heads_match = (print.head.is_empty() && print.wal_size.is_some())
        || (prior.head_eq(&print.head) && prior.tail_eq(&print.tail));
    let identity_match = !prior.has_file_identity()
        || print
            .file_identity
            .as_deref()
            .is_some_and(|id| prior.file_identity_eq_str(id));
    prior.size() == Some(print.size)
        && prior.mtime_ms() == Some(print.mtime_ms)
        && prior.wal_size() == print.wal_size
        && prior.wal_mtime_ms() == print.wal_mtime_ms
        && (print.wal_size.is_none() || prior.change_stamp() == print.change_stamp)
        && heads_match
        && identity_match
}

fn same_saved_aggregate(prior: &PriorPrint, print: &Print) -> bool {
    prior.read_state_json().get("aggregatePage") != Some(&Value::Bool(true))
        && prior.has_newest_usage_key()
        && same_aggregate_file(prior, print)
        && prior.read_through() == print.progress.as_ref().and_then(|progress| progress.through)
        && prior.sqlite_min_date_ms() == print.sqlite_min_date_ms
        && prior.wal_unread() == print.wal_unread.unwrap_or(false)
}

fn drops_saved_change_stamp(prior: &PriorPrint, print: &Print) -> bool {
    prior.change_stamp().is_some() && print.change_stamp.is_none()
}

fn same_unchanged_aggregate(prior: &PriorPrint, print: &Print) -> bool {
    same_saved_aggregate(prior, print) && !drops_saved_change_stamp(prior, print)
}

fn same_saved_print(prior_map: &crate::prior::PriorKindMap, prior: &PriorPrint, print: &Print) -> bool {
    same_saved_aggregate(prior, print)
        && print.progress.is_none()
        && !prior.has_read_through_key()
        && prior.read_state_json().is_null()
        && print
            .path_key
            .as_deref()
            .map_or(!prior.has_path_key(), |k| prior.path_key_eq(k))
        && print
            .file_identity
            .as_deref()
            .map_or(!prior.has_file_identity(), |id| prior.file_identity_eq_str(id))
        && print.claude_name.as_deref().map_or(prior.claude_name().is_none(), |n| {
            prior.claude_name().is_some_and(|p| p.eq_str(n))
        })
        && prior.claude_mirror() == print.claude_mirror
        && print
            .claude_group
            .as_deref()
            .map_or(prior.claude_group().is_none(), |g| {
                prior.claude_group().is_some_and(|p| p.eq_str(g))
            })
        && print.unreadable_records == prior.unreadable_records()
        && print.oldest_unreadable_ms.is_none()
        && prior.oldest_unreadable_ms_entry().is_none()
        && print.usage_clock
        && prior.newest_usage_ms() == print.newest_usage_ms
        && prior.usage_skipped() == (print.usage_skipped == Some(true))
        && prior.unread_usage() == (print.unread_usage == Some(true))
        && prior.estimated_clock() == (print.estimated_clock == Some(true))
        && prior.optional_root() == (print.optional_root == Some(true))
        && prior.session_rebound() == print.session_rebound
        && prior.omp_oversized_checked() == print.omp_oversized_checked
        && prior.codex_oversized_checked() == print.codex_oversized_checked
        && !drops_saved_change_stamp(prior, print)
        && prior_map.has_append_state(prior) == print.append_state.is_some()
        && prior.grok_turns() == print.grok_turns.as_ref()
        && print.same_grok_time_proof(prior)
        && prior.grok_recheck() == print.grok_recheck
        && prior.grok_messages_left() == print.grok_messages_left
        && prior.recorded() == print.recorded
        && MsgState::from_prior(prior).same_saved_progress(&MsgState::from_print(print))
}

fn same_saved_prints(prior_map: &crate::prior::PriorKindMap, fresh: &BTreeMap<String, Print>) -> HashSet<String> {
    fresh
        .iter()
        .filter(|(_, print)| print.progress.is_none())
        .filter(|(key, print)| {
            prior_map.get_str(key).is_some_and(|prior| {
                util::same_prior_print(Some(prior), print)
                    && serde_json::to_value(print).is_ok_and(|sent| sent == prior_map.saved_print_json(prior))
            })
        })
        .map(|(key, _)| key.clone())
        .collect()
}

fn prune_cursor_replaced(data: &mut KindAnswer) {
    data.cursor_snapshot = None;
    data.cursor_complete = false;
    let complete_inventory = data.read_failures.is_none()
        && data.search_limit.is_none()
        && data.unreadable_folders.is_none()
        && !data.wal_unread;
    if complete_inventory {
        let settled = data.fingerprints.settled.hex_keys();
        if let Some(files) = &mut data.replaced_files {
            files.retain(|file| !data.fingerprints.fresh.contains_key(file) && !settled.contains(file));
            if files.is_empty() {
                data.replaced_files = None;
            }
        }
    } else {
        data.replaced_files = None;
    }
}

impl KindAnswer {
    fn keep_prints(&mut self, kept: &HashSet<&str>) {
        if let Some(files) = &mut self.replaced_files {
            let prints = &self.fingerprints.fresh;
            files.retain(|file| kept.contains(file.as_str()) || !prints.contains_key(file));
            if files.is_empty() {
                self.replaced_files = None;
            }
        }
        self.fingerprints.fresh.retain(|file, _| kept.contains(file.as_str()));
    }
}

impl KindAnswer {
    fn pending() -> Self {
        Self {
            verified_grok_ownership: false,
            state: "pending",
            cursor_snapshot: None,
            cursor_complete: false,
            fingerprints: KindFingerprintsWire {
                settled: SettledWire::Full(Vec::new()),
                quiet: Vec::new(),
                fresh: BTreeMap::new(),
                omit_confirmations: false,
            },
            prior_msg_state: HashMap::new(),
            prior_unchanged: HashSet::new(),
            prior_quiet: HashSet::new(),
            prior_resume: HashMap::new(),
            saved_prior: None,
            settled_packed: false,
            partial: false,
            message_recovery_deferred: false,
            read_failures: None,
            replaced_files: None,
            compressed_unread: None,
            unfinished: None,
            wal_unread: false,
            unread_usage: false,
            estimated_clock: false,
            unreadable_records: None,
            unreadable_folders: None,
            optional_search_limited: false,
            unconfirmed_files: None,
            gone_without_note: Vec::new(),
            tombstones_without_note: Vec::new(),
            search_limit: None,
            unreadable: false,
            ledger: None,
        }
    }
}

struct FilePage {
    ordered: Vec<String>,
    keep: usize,
}

struct StashedQuiet {
    prev_truncated: bool,
    kinds: Vec<StashedKindQuiet>,
}

struct StashedKindQuiet {
    idx: usize,
    prev_partial: bool,
    prev_cursor_snapshot: Option<&'static str>,
    prev_cursor_complete: bool,
    prev_replaced_files: Option<Vec<String>>,
    removed: Vec<(String, Print)>,
    compact: Vec<String>,
}

impl ScanAnswer {
    fn restore_fresh(&mut self, saved_fresh: &[HashMap<String, MsgState>], saved_partial: &[bool]) {
        for (((_, data), saved), &partial) in self.kinds.iter_mut().zip(saved_fresh.iter()).zip(saved_partial.iter()) {
            data.partial = partial;
            for (file, print) in &mut data.fingerprints.fresh {
                if let Some(state) = saved.get(file) {
                    state.apply_to(print);
                }
            }
        }
    }

    fn apply_partial_cut(&mut self, saved_fresh: &[HashMap<String, MsgState>], saved_partial: &[bool], keep: usize) {
        self.restore_fresh(saved_fresh, saved_partial);
        let first_devin_omitted_forward = first_devin_forward(&self.messages[keep..]);
        let first_devin_omitted_overlap = first_devin_overlap(&self.messages[keep..]);
        let mut last_sent: HashMap<(&str, &str), Option<u64>> = HashMap::new();
        let mut last_zcode_rowid: HashMap<&str, Option<i64>> = HashMap::new();
        let mut kept_count: HashMap<(&str, &str), usize> = HashMap::new();
        let mut last_devin_forward_ms: HashMap<&str, u64> = HashMap::new();
        let mut kept_devin_overlap: HashSet<&str> = HashSet::new();
        for message in &self.messages[..keep] {
            let key = (message.kind.as_str(), message.filekey.as_str());
            last_sent.insert(key, message.offset);
            *kept_count.entry(key).or_insert(0) += 1;
            if message.kind == "zcode" {
                last_zcode_rowid.insert(message.filekey.as_str(), message.zcode_rowid);
            }
            if message.kind == "devin" {
                match &message.devin_cursor {
                    Some(DevinCursor::Forward(node_ms, _)) => {
                        last_devin_forward_ms
                            .entry(message.filekey.as_str())
                            .and_modify(|ms| *ms = (*ms).max(*node_ms))
                            .or_insert(*node_ms);
                    }
                    Some(DevinCursor::OverlapReplay(_, _)) => {
                        kept_devin_overlap.insert(message.filekey.as_str());
                    }
                    _ => {}
                }
            }
        }
        let mut omitted: HashMap<(&str, &str), Option<u64>> = HashMap::new();
        for message in &self.messages[keep..] {
            omitted
                .entry((message.kind.as_str(), message.filekey.as_str()))
                .or_insert(message.offset);
        }
        let agy_ledger = self.agy_ledger.as_ref();
        let devin_cut_plan = self.devin_cut_plan.as_ref();
        for (kind, data) in &mut self.kinds {
            for (file, print) in &mut data.fingerprints.fresh {
                let lookup = (kind.as_str(), file.as_str());
                let Some(first_omitted) = omitted.get(&lookup) else {
                    continue;
                };
                let prior = data.prior_msg_state.get(file);
                if kind == "devin" {
                    let plan = devin_cut_plan.filter(|plan| plan.filekey == *file);
                    let kept_for_file = kept_count.contains_key(&lookup);
                    if !kept_for_file {
                        restore_whole_store_prior(kind, print, prior, &mut data.partial);
                        preserve_devin_cut_on_unkept(print, prior, plan, !data.prior_unchanged.contains(file));
                    } else {
                        let saved_cut = print.devin_cut_replay.clone();
                        let prior_high = plan.map_or(0, |p| p.prior_high_ms);
                        let new_high = prior_high.max(last_devin_forward_ms.get(file.as_str()).copied().unwrap_or(0));
                        let new_forward = first_devin_omitted_forward
                            .get(file.as_str())
                            .map(|&(ms, key)| (ms, key.to_owned()))
                            .or_else(|| {
                                saved_cut.as_ref().and_then(|r| {
                                    r.forward_ms.map(|ms| (ms, r.forward_key.clone().unwrap_or_default()))
                                })
                            });
                        let omitted_overlap = first_devin_omitted_overlap
                            .get(file.as_str())
                            .map(|&(ms, key)| (ms, key.to_owned()))
                            .or_else(|| {
                                saved_cut
                                    .as_ref()
                                    .and_then(|r| r.at_ms.map(|ms| (ms, r.at_key.clone().unwrap_or_default())))
                            });
                        let kept_overlap = kept_devin_overlap.contains(file.as_str());
                        let overlap_was_in_progress = plan.is_some_and(|p| p.overlap_was_in_progress);
                        let overlap_rescan_after = plan.is_some_and(|p| p.overlap_rescan_after);
                        let overlap_rescan_from = plan.and_then(|p| p.overlap_rescan_from_ms);
                        let (from_ms, until_ms, until_key, at_ms, at_key, rescan, rescan_from_ms) =
                            if let Some((o_ms, o_key)) = omitted_overlap {
                                let from_ms = plan
                                    .and_then(|p| p.overlap_from_ms)
                                    .or_else(|| saved_cut.as_ref().and_then(|r| r.from_ms));
                                let until_ms = plan
                                    .and_then(|p| p.overlap_until_ms)
                                    .or_else(|| saved_cut.as_ref().and_then(|r| r.until_ms))
                                    .unwrap_or_else(|| new_high.saturating_add(1));
                                let until_key = plan
                                    .and_then(|p| p.overlap_until_key.clone())
                                    .or_else(|| saved_cut.as_ref().and_then(|r| r.until_key.clone()));
                                if kept_overlap || overlap_was_in_progress {
                                    (
                                        from_ms,
                                        Some(until_ms),
                                        until_key,
                                        Some(o_ms),
                                        (!o_key.is_empty()).then_some(o_key),
                                        overlap_rescan_after,
                                        overlap_rescan_from,
                                    )
                                } else {
                                    (from_ms, Some(until_ms), until_key, None, None, false, None)
                                }
                            } else if overlap_rescan_after {
                                let from = overlap_rescan_from
                                    .unwrap_or_else(|| read::devin::overlap_floor_ms(new_high))
                                    .min(read::devin::overlap_floor_ms(new_high));
                                let (until_ms, until_key) = match &new_forward {
                                    Some((ms, key)) => (*ms, (!key.is_empty()).then(|| key.clone())),
                                    None => (new_high.saturating_add(1), None),
                                };
                                (Some(from), Some(until_ms), until_key, None, None, false, None)
                            } else if let Some(saved) = saved_cut.as_ref().filter(|r| r.from_ms.is_some()) {
                                (
                                    saved.from_ms,
                                    saved.until_ms,
                                    saved.until_key.clone(),
                                    saved.at_ms,
                                    saved.at_key.clone(),
                                    saved.rescan,
                                    saved.rescan_from_ms,
                                )
                            } else {
                                (None, None, None, None, None, false, None)
                            };
                        if new_forward.is_some() || from_ms.is_some() {
                            let (forward_ms, forward_key) = match new_forward {
                                Some((ms, key)) => (Some(ms), (!key.is_empty()).then_some(key)),
                                None => (None, None),
                            };
                            apply_devin_cut_replay(
                                print,
                                read::devin::CutReplay {
                                    forward_ms,
                                    forward_key,
                                    high_ms: Some(new_high),
                                    from_ms,
                                    until_ms,
                                    until_key,
                                    at_ms,
                                    at_key,
                                    rescan,
                                    rescan_from_ms,
                                },
                            );
                        } else {
                            print.devin_cut_replay = None;
                            print.devin_cut_overlap_ms = None;
                            print.devin_next_key = None;
                            print.devin_clock_ms = true;
                            print.msg_through = Some(new_high);
                            print.msg_head = Some("store".to_string());
                        }
                    }
                } else if is_whole_store(kind) {
                    if let Some(last) = last_sent.get(&lookup) {
                        let mark = last.unwrap_or(0);
                        let widened = print
                            .sqlite_min_date_ms
                            .zip(prior.and_then(|state| state.sqlite_min_date_ms))
                            .is_some_and(|(new_min, old_min)| new_min < old_min);
                        let prior_mark = if widened {
                            0
                        } else {
                            prior.and_then(|state| state.msg_through).unwrap_or(0)
                        };
                        let prior_was_cut = !widened
                            && prior.is_some_and(|state| state.msg_through.is_some() && state.msg_head.is_none());
                        let prior_time = whole_store_mark_time(kind, prior_mark);
                        let advanced = mark > prior_time;
                        let strictly_after_mark = first_omitted.is_some_and(|omitted| omitted > mark);
                        let drain_start = if widened {
                            None
                        } else if prior.is_some_and(|state| {
                            state.msg_head.as_deref() == Some("store") && state.msg_through.is_some()
                        }) {
                            Some(
                                i64::try_from(prior_time)
                                    .unwrap_or(i64::MAX)
                                    .saturating_sub(Collector::STORE_RESUME_LOOKBACK_MS)
                                    .max(0),
                            )
                        } else {
                            prior.and_then(|state| state.msg_future_after)
                        };
                        if kind == "zcode" {
                            if *first_omitted == Some(mark) {
                                print.msg_through = Some(mark);
                                print.msg_head = None;
                                print.zcode_msg_rowid = last_zcode_rowid.get(file.as_str()).copied().flatten();
                            } else if advanced && !prior_was_cut {
                                print.msg_through = Some(mark);
                                print.msg_head = Some("dirty".to_string());
                                print.zcode_msg_rowid = None;
                            } else {
                                let rowid = last_zcode_rowid.get(file.as_str()).copied().flatten();
                                if rowid.is_some() || !strictly_after_mark {
                                    print.msg_through = Some(mark);
                                    print.zcode_msg_rowid = rowid;
                                } else {
                                    print.msg_through = Some(mark.saturating_add(1));
                                    print.zcode_msg_rowid = None;
                                }
                                print.msg_head = None;
                            }
                            print.codex_message_prefix = None;
                        } else {
                            let (next_mark, next_head) = if *first_omitted == Some(mark) {
                                (mark, None)
                            } else if advanced && !prior_was_cut {
                                (mark, Some("dirty".to_string()))
                            } else {
                                let next = if strictly_after_mark {
                                    mark.saturating_add(1)
                                } else {
                                    mark
                                };
                                (next, None)
                            };
                            print.msg_through = Some(next_mark);
                            print.msg_head = next_head;
                            print.codex_message_prefix = None;
                            if kind == "antigravity"
                                && let Some(plan) = agy_ledger.filter(|plan| plan.storekey == *file)
                            {
                                let count = kept_count.get(&lookup).copied().unwrap_or(0);
                                print.msg_ids = plan.build(count, next_mark as i64);
                            }
                        }
                        print.msg_future_after = drain_start;
                    } else {
                        restore_whole_store_prior(kind, print, prior, &mut data.partial);
                    }
                } else {
                    print.defer_messages_to(first_omitted.unwrap_or(0));
                    if kind == "cursor" {
                        preserve_cursor_state(print, prior);
                    }
                    if kind == read::grok::KIND {
                        data.partial = true;
                    }
                }
            }
        }
        for message in &self.messages[keep..] {
            if message.kind != "devin"
                || matches!(
                    message.devin_cursor,
                    Some(DevinCursor::Forward(_, _) | DevinCursor::OverlapReplay(_, _))
                )
            {
                continue;
            }
            let Some((_, data)) = self.kinds.iter_mut().find(|(kind, _)| kind == "devin") else {
                continue;
            };
            let Some(print) = data.fingerprints.fresh.get_mut(&message.filekey) else {
                continue;
            };
            if !kept_count.contains_key(&("devin", message.filekey.as_str())) {
                let widened = print
                    .sqlite_min_date_ms
                    .zip(
                        data.prior_msg_state
                            .get(&message.filekey)
                            .and_then(|s| s.sqlite_min_date_ms),
                    )
                    .is_some_and(|(new_min, old_min)| new_min < old_min);
                if widened
                    || !matches!(
                        message.devin_cursor,
                        Some(DevinCursor::OverflowReplay(_, _) | DevinCursor::NullNode(_))
                    )
                {
                    continue;
                }
            }
            Self::rewind_message(print, message, &mut data.partial);
        }
    }

    fn apply_hours_only_fallback(&mut self, saved_fresh: &[HashMap<String, MsgState>], saved_partial: &[bool]) {
        self.restore_fresh(saved_fresh, saved_partial);
        let mut first_dropped: HashMap<(&str, &str), Option<u64>> = HashMap::new();
        for message in &self.messages {
            first_dropped
                .entry((message.kind.as_str(), message.filekey.as_str()))
                .or_insert(message.offset);
        }
        let devin_cut_plan = self.devin_cut_plan.as_ref();
        for (kind, data) in &mut self.kinds {
            for (file, print) in &mut data.fingerprints.fresh {
                let prior = data.prior_msg_state.get(file);
                if let Some(first_offset) = first_dropped.get(&(kind.as_str(), file.as_str())) {
                    if is_whole_store(kind) {
                        restore_whole_store_prior(kind, print, prior, &mut data.partial);
                        if kind == "devin" {
                            let plan = devin_cut_plan.filter(|plan| plan.filekey == *file);
                            preserve_devin_cut_on_unkept(print, prior, plan, !data.prior_unchanged.contains(file));
                        }
                    } else {
                        if prior.is_some_and(|state| state.msg_through.is_some()) {
                            print.defer_messages_to(first_offset.unwrap_or(0));
                        } else {
                            print.msg_through = Some(first_offset.unwrap_or(0));
                            print.msg_head = None;
                            print.codex_message_prefix = None;
                        }
                        if kind == "cursor" {
                            preserve_cursor_state(print, prior);
                        }
                        if kind == read::grok::KIND {
                            data.partial = true;
                        }
                    }
                } else if print.msg_through.is_none() {
                    print.msg_through = Some(0);
                    print.msg_head = None;
                    print.codex_message_prefix = None;
                }
            }
        }
        for message in &self.messages {
            if message.kind != "devin"
                || !matches!(
                    message.devin_cursor,
                    Some(DevinCursor::OverflowReplay(_, _) | DevinCursor::NullNode(_))
                )
            {
                continue;
            }
            if let Some((_, data)) = self.kinds.iter_mut().find(|(kind, _)| kind == "devin")
                && let Some(print) = data.fingerprints.fresh.get_mut(&message.filekey)
            {
                let widened = print
                    .sqlite_min_date_ms
                    .zip(
                        data.prior_msg_state
                            .get(&message.filekey)
                            .and_then(|s| s.sqlite_min_date_ms),
                    )
                    .is_some_and(|(new_min, old_min)| new_min < old_min);
                if !widened {
                    Self::rewind_message(print, message, &mut data.partial);
                }
            }
        }
    }

    fn retain_referenced_sessions(&mut self) {
        if self.sessions.is_empty() {
            return;
        }
        let named: HashSet<&str> = self.srows.iter().map(|r| r.session.as_str()).collect();
        self.sessions.retain(|key, _| named.contains(key.as_str()));
    }

    fn snapshot_fresh(&self) -> (Vec<HashMap<String, MsgState>>, Vec<bool>) {
        let saved_fresh = self
            .kinds
            .iter()
            .map(|(_, data)| {
                data.fingerprints
                    .fresh
                    .iter()
                    .map(|(file, print)| (file.clone(), MsgState::from_print(print)))
                    .collect()
            })
            .collect();
        let saved_partial = self.kinds.iter().map(|(_, data)| data.partial).collect();
        (saved_fresh, saved_partial)
    }

    fn active_file_keys(&self) -> HashMap<String, HashSet<String>> {
        let mut active: HashMap<String, HashSet<String>> = HashMap::new();
        for row in &self.rows {
            active.entry(row.kind.clone()).or_default().insert(row.filekey.clone());
        }
        for row in &self.srows {
            active.entry(row.kind.clone()).or_default().insert(row.filekey.clone());
        }
        for message in &self.messages {
            active
                .entry(message.kind.clone())
                .or_default()
                .insert(message.filekey.clone());
        }
        active
    }

    fn has_droppable_prior_quiet(&self) -> bool {
        let active = self.active_file_keys();
        self.kinds.iter().any(|(kind, data)| {
            if data.fingerprints.omit_confirmations {
                return false;
            }
            if !data.fingerprints.quiet.is_empty() {
                return true;
            }
            if data.prior_quiet.is_empty() {
                return false;
            }
            let active_files = active.get(kind);
            data.fingerprints.fresh.keys().any(|file| {
                data.prior_quiet.contains(file)
                    && !active_files.is_some_and(|files| files.contains(file))
                    && !data
                        .replaced_files
                        .as_ref()
                        .is_some_and(|files| files.iter().any(|replaced| replaced == file))
            })
        })
    }

    fn drop_prior_quiet(&mut self) -> Option<StashedQuiet> {
        let active = self.active_file_keys();
        let prev_truncated = self.truncated;
        let mut stashed = Vec::new();
        for (idx, (kind, data)) in self.kinds.iter_mut().enumerate() {
            if data.fingerprints.omit_confirmations || data.prior_quiet.is_empty() && data.fingerprints.quiet.is_empty()
            {
                continue;
            }
            let active_files = active.get(kind);
            let mut kept = BTreeMap::new();
            let mut removed = Vec::new();
            for (file, print) in std::mem::take(&mut data.fingerprints.fresh) {
                let drop_file = data.prior_quiet.contains(&file)
                    && !active_files.is_some_and(|files| files.contains(&file))
                    && !data
                        .replaced_files
                        .as_ref()
                        .is_some_and(|files| files.iter().any(|replaced| replaced == &file));
                if drop_file {
                    removed.push((file, print));
                } else {
                    kept.insert(file, print);
                }
            }
            data.fingerprints.fresh = kept;
            let compact = std::mem::take(&mut data.fingerprints.quiet);
            if !removed.is_empty() || !compact.is_empty() {
                let prev_partial = data.partial;
                let prev_cursor_snapshot = data.cursor_snapshot;
                let prev_cursor_complete = data.cursor_complete;
                let prev_replaced_files = data.replaced_files.clone();
                data.partial = true;
                if kind == "cursor" {
                    prune_cursor_replaced(data);
                }
                stashed.push(StashedKindQuiet {
                    idx,
                    prev_partial,
                    prev_cursor_snapshot,
                    prev_cursor_complete,
                    prev_replaced_files,
                    removed,
                    compact,
                });
            }
        }
        if stashed.is_empty() {
            return None;
        }
        self.truncated = true;
        Some(StashedQuiet {
            prev_truncated,
            kinds: stashed,
        })
    }

    fn restore_prior_quiet(&mut self, stashed: StashedQuiet) {
        self.truncated = stashed.prev_truncated;
        for entry in stashed.kinds {
            let data = &mut self.kinds[entry.idx].1;
            data.partial = entry.prev_partial;
            data.cursor_snapshot = entry.prev_cursor_snapshot;
            data.cursor_complete = entry.prev_cursor_complete;
            data.replaced_files = entry.prev_replaced_files;
            data.fingerprints.quiet.extend(entry.compact);
            for (file, print) in entry.removed {
                data.fingerprints.fresh.insert(file, print);
            }
        }
    }

    fn omit_quiet_by_exception(&mut self) {
        if !self.kinds.iter().any(|(_, data)| data.fingerprints.omit_confirmations) {
            return;
        }
        let active = self.active_file_keys();
        for (kind, data) in &mut self.kinds {
            if !data.fingerprints.omit_confirmations || data.prior_quiet.is_empty() {
                continue;
            }
            let active_files = active.get(kind.as_str());
            let replaced = data.replaced_files.as_deref().unwrap_or_default();
            let quiet: Vec<String> = data
                .fingerprints
                .fresh
                .iter()
                .filter(|(file, print)| {
                    data.prior_quiet.contains(*file)
                        && print.progress.is_none()
                        && !active_files.is_some_and(|files| files.contains(*file))
                        && !replaced.contains(*file)
                })
                .map(|(file, _)| file.clone())
                .collect();
            for file in quiet {
                data.fingerprints.fresh.remove(&file);
                data.fingerprints.quiet.push(file);
            }
        }
    }

    fn confirm_unchanged_compactly(&mut self) -> bool {
        let active = self.active_file_keys();
        let mut moved = false;
        for (kind, data) in &mut self.kinds {
            moved |= data.fingerprints.settled.pack();
            let prior_same = match kind.as_str() {
                read::grok::KIND | "omp" => std::borrow::Cow::Borrowed(&data.prior_quiet),
                "codex" if data.settled_packed && data.cursor_snapshot.is_none() => {
                    let Some(saved_prior) = data.saved_prior.take() else {
                        continue;
                    };
                    std::borrow::Cow::Owned(same_saved_prints(&saved_prior, &data.fingerprints.fresh))
                }
                _ => continue,
            };
            if prior_same.is_empty() {
                continue;
            }
            let settled = data.fingerprints.settled.hex_keys();
            let active_files = active.get(kind.as_str());
            let replaced = data.replaced_files.as_deref().unwrap_or_default();
            let quiet: Vec<String> = data
                .fingerprints
                .fresh
                .iter()
                .filter(|(file, print)| {
                    prior_same.contains(*file)
                        && print.progress.is_none()
                        && !active_files.is_some_and(|files| files.contains(*file))
                        && !replaced.contains(*file)
                        && !settled.contains(*file)
                })
                .map(|(file, _)| file.clone())
                .collect();
            for file in quiet {
                data.fingerprints.fresh.remove(&file);
                data.fingerprints.quiet.push(file);
                moved = true;
            }
        }
        moved
    }

    fn omit_compact_confirmations(&mut self, kind_index: usize) -> bool {
        if self.kinds[kind_index].1.fingerprints.omit_confirmations {
            return false;
        }
        let quiet = &mut self.kinds[kind_index].1.fingerprints.quiet;
        let omitted = !quiet.is_empty();
        quiet.clear();
        omitted
    }

    fn uncapped(mut self) -> Self {
        for (_, data) in &mut self.kinds {
            data.saved_prior = None;
        }
        self
    }

    fn grok_page(&self, unit: &read::grok::OwnershipMove) -> Option<Self> {
        let kind = read::grok::KIND;
        let source = &self.kinds.iter().find(|(key, _)| key == kind)?.1;
        let selected: HashSet<_> = unit.fresh.iter().map(String::as_str).collect();
        let mut data = KindAnswer::pending();
        data.state = source.state;
        data.verified_grok_ownership = source.verified_grok_ownership;
        data.partial = true;
        data.settled_packed = source.settled_packed;
        data.replaced_files = (!unit.retired.is_empty()).then(|| unit.retired.clone());
        for key in &unit.fresh {
            data.fingerprints
                .fresh
                .insert(key.clone(), source.fingerprints.fresh.get(key)?.clone());
            if let Some(prior) = source.prior_msg_state.get(key) {
                data.prior_msg_state.insert(key.clone(), prior.clone());
            }
        }
        let mut page = Self {
            truncated: true,
            discovery_truncated: self.discovery_truncated,
            cuts: self.cuts.clone(),
            kinds: self
                .kinds
                .iter()
                .map(|(key, _)| {
                    let answer = if key == kind {
                        std::mem::replace(&mut data, KindAnswer::pending())
                    } else {
                        KindAnswer::pending()
                    };
                    (key.clone(), answer)
                })
                .collect(),
            rows: self
                .rows
                .iter()
                .filter(|row| row.kind == kind && selected.contains(row.filekey.as_str()))
                .cloned()
                .collect(),
            srows: self
                .srows
                .iter()
                .filter(|row| row.kind == kind && selected.contains(row.filekey.as_str()))
                .cloned()
                .collect(),
            discovery: json!({"kinds": {}}),
            sessions: self.sessions.clone(),
            unanswered_mounts: self.unanswered_mounts,
            messages_wanted: self.messages_wanted,
            messages: self
                .messages
                .iter()
                .filter(|row| row.kind == kind && selected.contains(row.filekey.as_str()))
                .cloned()
                .collect(),
            messages_limit: None,
            messages_cut: self.messages_cut,
            agy_ledger: None,
            devin_cut_plan: None,
            grok_moves: Vec::new(),
            ledger_commits: Vec::new(),
            tombstones: self.tombstones,
        };
        page.retain_referenced_sessions();
        Some(page)
    }

    fn bounded_grok(&self, full: &[u8], cap: usize) -> Option<Vec<u8>> {
        if self.kinds.len() == 1
            && let Some(packed) = pack_grok_atomic(full, cap)
        {
            return Some(packed);
        }
        for unit in &self.grok_moves {
            let Some(mut page) = self.grok_page(unit) else { continue };
            let fits = |page: &Self| {
                let bytes = serde_json::to_vec(page).ok()?;
                if bytes.len() <= cap {
                    Some(bytes)
                } else {
                    pack_grok_atomic(&bytes, cap)
                }
            };
            if let Some(bytes) = fits(&page) {
                return Some(bytes);
            }
            if !page.messages.is_empty() {
                let (saved, partial) = page.snapshot_fresh();
                page.apply_hours_only_fallback(&saved, &partial);
                page.messages_wanted = false;
                page.messages.clear();
                if let Some(bytes) = fits(&page) {
                    return Some(bytes);
                }
            }
        }
        None
    }

    fn defer_grok_moves(&mut self) {
        let kind = read::grok::KIND;
        let fresh: HashSet<_> = self
            .grok_moves
            .iter()
            .flat_map(|unit| unit.fresh.iter().map(String::as_str))
            .collect();
        let retired: HashSet<_> = self
            .grok_moves
            .iter()
            .flat_map(|unit| unit.retired.iter().map(String::as_str))
            .collect();
        if let Some((_, data)) = self.kinds.iter_mut().find(|(key, _)| key == kind) {
            data.partial = true;
            data.fingerprints.fresh.retain(|key, _| !fresh.contains(key.as_str()));
            if let Some(files) = &mut data.replaced_files {
                files.retain(|key| !retired.contains(key.as_str()));
                if files.is_empty() {
                    data.replaced_files = None;
                }
            }
        }
        self.rows
            .retain(|row| row.kind != kind || !fresh.contains(row.filekey.as_str()));
        self.srows
            .retain(|row| row.kind != kind || !fresh.contains(row.filekey.as_str()));
        self.messages
            .retain(|row| row.kind != kind || !fresh.contains(row.filekey.as_str()));
        self.retain_referenced_sessions();
        self.grok_moves.clear();
    }

    fn omitted_quiet_confirmations(&mut self) -> HashMap<String, HashSet<String>> {
        self.kinds
            .iter_mut()
            .filter(|(_, data)| data.fingerprints.omit_confirmations && !data.fingerprints.quiet.is_empty())
            .map(|(kind, data)| {
                (
                    kind.clone(),
                    std::mem::take(&mut data.fingerprints.quiet).into_iter().collect(),
                )
            })
            .collect()
    }

    fn bounded_bytes(mut self, cap: usize, evidence: Option<crate::evidence::Plan>) -> Vec<u8> {
        let kinds: Vec<String> = self.kinds.iter().map(|(kind, _)| kind.clone()).collect();
        let commits = std::mem::take(&mut self.ledger_commits);
        let mut bytes = self.page_bytes(cap);
        let omitted = self.omitted_quiet_confirmations();
        drop(self);
        commit_delivered(&mut bytes, &kinds, commits, evidence, &omitted, Some(cap));
        bytes
    }

    fn page_bytes(&mut self, cap: usize) -> Vec<u8> {
        if let Some(bytes) = self.fit_whole_or_compact(cap) {
            return bytes;
        }
        if self.messages_wanted
            && !self.messages.is_empty()
            && let Some(bytes) = self.fit_with_messages(cap)
        {
            return bytes;
        }
        self.page_aggregate(cap)
    }

    fn fit_whole_or_compact(&mut self, cap: usize) -> Option<Vec<u8>> {
        if json_size(self) <= cap {
            return Some(encoded(self));
        }
        if !self.grok_moves.is_empty() {
            if let Some(page) = self.bounded_grok(&encoded(self), cap) {
                return Some(page);
            }
            self.defer_grok_moves();
            if json_size(self) <= cap {
                return Some(encoded(self));
            }
        }
        if self.confirm_unchanged_compactly() && json_size(self) <= cap {
            return Some(encoded(self));
        }
        if self.kinds.len() == 1
            && self.kinds[0].0 == read::grok::KIND
            && self.rows.is_empty()
            && self.srows.is_empty()
            && self.messages.is_empty()
            && let Some(packed) = pack_grok_atomic(&encoded(self), cap)
        {
            return Some(packed);
        }
        None
    }

    fn fit_with_messages(&mut self, cap: usize) -> Option<Vec<u8>> {
        if self.kinds.len() == 1 && self.kinds[0].0 == read::grok::KIND && self.rows.is_empty() && self.srows.is_empty()
        {
            self.truncated = true;
            self.withhold_discovery();
            let messages = encoded(self);
            if messages.len() <= cap {
                return Some(messages);
            }
        }
        let collector_messages_cut = self.messages_cut;
        self.messages.sort_by(|a, b| {
            (&a.kind, &a.filekey, &a.devin_cursor, a.offset, a.zcode_rowid).cmp(&(
                &b.kind,
                &b.filekey,
                &b.devin_cursor,
                b.offset,
                b.zcode_rowid,
            ))
        });
        let reserve = b",\"messages\":[],\"messagesCut\":true".len();
        self.messages_wanted = false;
        self.messages_cut = true;
        let mut base = json_size(self);
        let first_msg = json_size(&MessageWire(&self.messages[0]));
        let mut stashed_quiet: Option<StashedQuiet> = None;
        if base + reserve + first_msg > cap
            && let Some(stashed) = self.drop_prior_quiet()
        {
            stashed_quiet = Some(stashed);
            self.messages_wanted = true;
            self.messages_cut = collector_messages_cut;
            let trimmed = encoded(self);
            if trimmed.len() <= cap {
                return Some(trimmed);
            }
            drop(trimmed);
            self.messages_wanted = false;
            self.messages_cut = true;
            base = json_size(self);
        }
        let mut narrowed = false;
        let mut file_page: Option<FilePage> = None;
        while base + reserve + json_size(&MessageWire(&self.messages[0])) > cap {
            let Some(active_idx) = self.active_kind_index() else {
                break;
            };
            if self.kinds.len() > 1 && !narrowed {
                self.narrow_to_kind(active_idx);
                narrowed = true;
            } else if let Some(page) = file_page.as_mut() {
                if page.keep <= 1 {
                    break;
                }
                page.keep = (page.keep / 2).max(1);
                self.retain_files(active_idx, &page.ordered[..page.keep]);
            } else {
                self.messages_wanted = true;
                file_page = self.page_files(active_idx, cap.saturating_sub(reserve));
                self.messages_wanted = false;
                if file_page.is_none() {
                    break;
                }
            }
            stashed_quiet = None;
            if self.messages.is_empty() {
                self.messages_wanted = true;
                return Some(self.page_aggregate(cap));
            }
            self.messages_wanted = true;
            let trimmed = encoded(self);
            if trimmed.len() <= cap {
                return Some(trimmed);
            }
            drop(trimmed);
            self.messages_wanted = false;
            base = json_size(self);
        }
        let (mut saved_fresh, mut saved_partial) = self.snapshot_fresh();
        let initial_keep = |messages: &[Message], base_len: usize| -> usize {
            let mut left = cap.saturating_sub(base_len + reserve);
            let mut keep = 0usize;
            for message in messages {
                let bytes = json_size(&MessageWire(message)) + usize::from(keep > 0);
                if bytes > left {
                    break;
                }
                left -= bytes;
                keep += 1;
            }
            let max_keep = messages.len().saturating_sub(1).max(1);
            keep.saturating_add(1).min(max_keep).max(1)
        };
        let mut keep = initial_keep(&self.messages, base);
        self.messages_wanted = true;
        loop {
            self.apply_partial_cut(&saved_fresh, &saved_partial, keep);
            self.messages_limit = Some(keep);
            let bounded = encoded(self);
            if bounded.len() <= cap {
                return Some(bounded);
            }
            if keep == 1 {
                if stashed_quiet.is_none() && self.has_droppable_prior_quiet() {
                    self.restore_fresh(&saved_fresh, &saved_partial);
                    if let Some(stashed) = self.drop_prior_quiet() {
                        stashed_quiet = Some(stashed);
                        self.messages_limit = None;
                        self.messages_wanted = true;
                        self.messages_cut = collector_messages_cut;
                        let trimmed = encoded(self);
                        if trimmed.len() <= cap {
                            return Some(trimmed);
                        }
                        drop(trimmed);
                        self.messages_wanted = false;
                        self.messages_cut = true;
                        base = json_size(self);
                        (saved_fresh, saved_partial) = self.snapshot_fresh();
                        keep = initial_keep(&self.messages, base);
                        self.messages_wanted = true;
                        continue;
                    }
                }
                let grok_rows_waiting = self.messages[0].kind == read::grok::KIND
                    && (self.rows.iter().any(|row| row.kind == read::grok::KIND)
                        || self.srows.iter().any(|row| row.kind == read::grok::KIND));
                if !grok_rows_waiting && let Some(one) = self.message_only_page(&self.messages[0], true) {
                    if one.len() <= cap {
                        return Some(one);
                    }
                    if let Some(slim) = self.message_only_page(&self.messages[0], false)
                        && slim.len() <= cap
                    {
                        return Some(slim);
                    }
                    if self.messages[0].kind == read::grok::KIND
                        && let Some(packed) = pack_grok_atomic(&one, cap)
                    {
                        return Some(packed);
                    }
                }
                break;
            }
            let excess = bounded.len() - cap;
            let mut dropped = 0usize;
            while keep > 1 && dropped < excess {
                keep -= 1;
                dropped += json_size(&MessageWire(&self.messages[keep])) + 1;
            }
            if dropped == 0 {
                keep -= 1;
            }
        }
        if let Some(stashed) = stashed_quiet.take() {
            self.restore_fresh(&saved_fresh, &saved_partial);
            self.restore_prior_quiet(stashed);
            (saved_fresh, saved_partial) = self.snapshot_fresh();
        }
        self.messages_wanted = false;
        self.messages_limit = Some(0);
        self.messages_cut = false;
        self.apply_hours_only_fallback(&saved_fresh, &saved_partial);
        let page = encoded(self);
        (page.len() <= cap).then_some(page)
    }

    fn capped_pending_page(&mut self, cap: usize, fallback: Vec<u8>) -> Vec<u8> {
        if self.kinds.len() == 1
            && self.kinds[0].0 == read::grok::KIND
            && let Some(packed) = pack_grok_atomic(&fallback, cap)
        {
            return packed;
        }
        let kinds: Vec<String> = self.kinds.iter().map(|(kind, _)| kind.clone()).collect();
        let page = encoded(&pending_scan_answer(&kinds, self.tombstones));
        if page.len() <= cap { page } else { fallback }
    }

    fn withhold_discovery(&mut self) {
        for (kind, data) in &mut self.kinds {
            if data.state == "pending" {
                continue;
            }
            data.partial = true;
            if kind == "cursor" {
                prune_cursor_replaced(data);
            }
        }
        self.discovery = json!({"kinds": {}});
    }

    fn bound_empty_aggregate(&mut self, cap: usize, current: Vec<u8>) -> Vec<u8> {
        let encode = |answer: &Self| encoded(answer);
        self.truncated = true;
        let active_idx = self
            .kinds
            .iter()
            .position(|(_, data)| !data.fingerprints.settled.is_empty() || data.replaced_files.is_some());
        if let Some(active_idx) = active_idx {
            let active_kind = self.kinds[active_idx].0.clone();
            if self.kinds.len() > 1 {
                for (idx, (_, data)) in self.kinds.iter_mut().enumerate() {
                    if idx != active_idx {
                        *data = KindAnswer::pending();
                    }
                }
                if let Some(kinds_obj) = self.discovery.get_mut("kinds").and_then(Value::as_object_mut) {
                    kinds_obj.retain(|k, _| k == &active_kind);
                }
                let page = encode(self);
                if page.len() <= cap {
                    return page;
                }
            }
            self.withhold_discovery();
            let page = encode(self);
            if page.len() <= cap {
                return page;
            }
            let data = &mut self.kinds[active_idx].1;
            data.partial = true;
            if active_kind == "cursor" {
                prune_cursor_replaced(data);
            }
            let total_settled = data.fingerprints.settled.len();
            if total_settled > 0 {
                let full_settled = std::mem::replace(&mut data.fingerprints.settled, SettledWire::Full(Vec::new()));
                let empty_page = encode(self);
                if empty_page.len() <= cap {
                    let mut lo = 0usize;
                    let mut hi = total_settled;
                    let mut best = empty_page;
                    while lo < hi {
                        let mid = lo + (hi - lo).div_ceil(2);
                        let candidate = match &full_settled {
                            SettledWire::Packed(entries) => SettledWire::Packed(entries[..mid].to_vec()),
                            SettledWire::Full(entries) => SettledWire::Full(entries[..mid].to_vec()),
                        };
                        self.kinds[active_idx].1.fingerprints.settled = candidate;
                        let page = encode(self);
                        if page.len() <= cap {
                            best = page;
                            lo = mid;
                        } else {
                            hi = mid - 1;
                        }
                    }
                    return best;
                }
                self.kinds[active_idx].1.fingerprints.settled = SettledWire::Full(Vec::new());
            }
            self.kinds[active_idx].1.replaced_files = None;
            let page = encode(self);
            if page.len() <= cap {
                return page;
            }
        } else {
            self.withhold_discovery();
            let page = encode(self);
            if page.len() <= cap {
                return page;
            }
        }
        self.capped_pending_page(cap, current)
    }

    fn active_kind_index(&self) -> Option<usize> {
        self.kinds
            .iter()
            .position(|(_, data)| {
                data.fingerprints
                    .fresh
                    .values()
                    .any(|p| p.progress.as_ref().is_some_and(|prog| prog.from.is_some()))
            })
            .or_else(|| {
                self.kinds.iter().position(|(kind, data)| {
                    data.fingerprints
                        .fresh
                        .keys()
                        .any(|key| !data.prior_unchanged.contains(key))
                        || self.rows.iter().any(|r| &r.kind == kind)
                        || self.srows.iter().any(|r| &r.kind == kind)
                })
            })
            .or_else(|| {
                self.kinds
                    .iter()
                    .position(|(_, data)| !data.fingerprints.fresh.is_empty())
            })
    }

    fn narrow_to_kind(&mut self, active_idx: usize) {
        let active_kind = self.kinds[active_idx].0.clone();
        self.truncated = true;
        for (idx, (_, data)) in self.kinds.iter_mut().enumerate() {
            if idx != active_idx {
                *data = KindAnswer::pending();
            }
        }
        if let Some(kinds_obj) = self.discovery.get_mut("kinds").and_then(Value::as_object_mut) {
            kinds_obj.retain(|k, _| k == &active_kind);
        }
        self.rows.retain(|r| r.kind == active_kind);
        self.srows.retain(|r| r.kind == active_kind);
        self.messages.retain(|m| m.kind == active_kind);
        self.retain_referenced_sessions();
    }

    fn page_files(&mut self, active_idx: usize, cap: usize) -> Option<FilePage> {
        let (active_kind, data) = &self.kinds[active_idx];
        if data.fingerprints.fresh.len() <= 1 {
            return None;
        }
        let fresh_replacements = matches!(active_kind.as_str(), "codex" | "claude");
        let mut ordered: Vec<String> = data.fingerprints.fresh.keys().cloned().collect();
        ordered.sort_by_key(|key| {
            let resuming = data
                .fingerprints
                .fresh
                .get(key)
                .is_some_and(|p| p.progress.as_ref().is_some_and(|prog| prog.from.is_some()));
            let unchanged = data.prior_unchanged.contains(key);
            let withdrawal = !unchanged
                && data
                    .fingerprints
                    .fresh
                    .get(key)
                    .is_some_and(crate::evidence::is_fresh_tombstone);
            (!withdrawal, !resuming, unchanged, key.clone())
        });
        let mut per_file: HashMap<&str, usize> = HashMap::new();
        for (key, print) in &data.fingerprints.fresh {
            *per_file.entry(key.as_str()).or_default() += key.len() + 4 + json_size(print);
        }
        if fresh_replacements {
            for key in data.replaced_files.iter().flatten() {
                if let Some(cost) = per_file.get_mut(key.as_str()) {
                    *cost += json_size(key) + 1;
                }
            }
        }
        for row in &self.rows {
            *per_file.entry(row.filekey.as_str()).or_default() += json_size(&RowWire(row)) + 1;
        }
        for srow in &self.srows {
            *per_file.entry(srow.filekey.as_str()).or_default() += json_size(&SessionRowWire(srow)) + 1;
        }
        if self.messages_wanted {
            for message in self.messages.iter().filter(|m| &m.kind == active_kind) {
                *per_file.entry(message.filekey.as_str()).or_default() += json_size(&MessageWire(message)) + 1;
            }
        }
        let total_files: usize = per_file.values().sum();
        let costs: Vec<usize> = ordered
            .iter()
            .map(|key| per_file.get(key.as_str()).copied().unwrap_or(0))
            .collect();
        drop(per_file);
        let mut full_len = json_size(self);
        if full_len.saturating_sub(total_files).saturating_add(costs[0]) > cap && self.shed_confirmations(active_idx) {
            full_len = json_size(self);
        }
        let mut used = full_len.saturating_sub(total_files);
        let mut keep = 0usize;
        for cost in costs {
            if keep > 0 && used + cost > cap {
                break;
            }
            used += cost;
            keep += 1;
        }
        let keep = keep.max(1).min(ordered.len().saturating_sub(1));
        self.truncated = true;
        let data = &mut self.kinds[active_idx].1;
        data.partial = true;
        if self.kinds[active_idx].0 == "cursor" {
            prune_cursor_replaced(&mut self.kinds[active_idx].1);
        }
        self.retain_files(active_idx, &ordered[..keep]);
        Some(FilePage { ordered, keep })
    }

    fn shed_confirmations(&mut self, active_idx: usize) -> bool {
        let data = &mut self.kinds[active_idx].1;
        if data.cursor_snapshot.is_some() {
            return false;
        }
        let shed = !data.fingerprints.settled.is_empty();
        data.fingerprints.settled = SettledWire::Full(Vec::new());
        let omitted = self.omit_compact_confirmations(active_idx);
        shed || omitted
    }

    fn retain_files(&mut self, active_idx: usize, kept: &[String]) {
        let kept: HashSet<&str> = kept.iter().map(String::as_str).collect();
        let (active_kind, data) = &mut self.kinds[active_idx];
        if matches!(active_kind.as_str(), "codex" | "claude") {
            data.keep_prints(&kept);
        } else {
            data.fingerprints.fresh.retain(|k, _| kept.contains(k.as_str()));
        }
        let active_kind = active_kind.as_str();
        self.rows.retain(|r| kept.contains(r.filekey.as_str()));
        self.srows.retain(|r| kept.contains(r.filekey.as_str()));
        self.messages
            .retain(|m| m.kind == active_kind && kept.contains(m.filekey.as_str()));
        self.retain_referenced_sessions();
    }

    fn page_aggregate(&mut self, cap: usize) -> Vec<u8> {
        let encode = |answer: &Self| encoded(answer);
        let current = encode(self);
        if current.len() <= cap {
            return current;
        }

        let Some(active_idx) = self.active_kind_index() else {
            return self.bound_empty_aggregate(cap, current);
        };
        let active_kind = self.kinds[active_idx].0.clone();
        let fresh_replacements = matches!(active_kind.as_str(), "codex" | "claude");

        if self.kinds.len() > 1 {
            self.narrow_to_kind(active_idx);
            let page = encode(self);
            if page.len() <= cap {
                return page;
            }
        }

        let mut cursor_pruned = false;
        if let Some(FilePage { ordered, mut keep }) = self.page_files(active_idx, cap) {
            cursor_pruned = active_kind == "cursor";
            let mut page = encode(self);
            if page.len() <= cap {
                return page;
            }
            while keep > 1 && page.len() > cap {
                keep = (keep / 2).max(1);
                self.retain_files(active_idx, &ordered[..keep]);
                page = encode(self);
                if page.len() <= cap {
                    return page;
                }
            }
        }

        if fresh_replacements {
            self.kinds[active_idx].1.partial = true;
            self.truncated = true;
            let page = encode(self);
            if page.len() <= cap {
                return page;
            }
            self.kinds[active_idx].1.fingerprints.settled = SettledWire::Full(Vec::new());
            self.omit_compact_confirmations(active_idx);
            self.discovery = json!({"kinds": {}});
            let page = encode(self);
            if page.len() <= cap {
                return page;
            }
        }
        let all_rows = std::mem::take(&mut self.rows);
        let all_srows = std::mem::take(&mut self.srows);
        let all_sessions = std::mem::take(&mut self.sessions);
        let total_rows = all_rows.len();
        let total_srows = all_srows.len();
        if total_rows == 0 && total_srows == 0 {
            self.truncated = true;
            self.kinds[active_idx].1.partial = true;
            if active_kind == "cursor" {
                prune_cursor_replaced(&mut self.kinds[active_idx].1);
            }
            self.kinds[active_idx].1.fingerprints.settled = SettledWire::Full(Vec::new());
            let page = encode(self);
            if page.len() <= cap {
                return page;
            }
            self.discovery = json!({"kinds": {}});
            let page = encode(self);
            if page.len() <= cap {
                return page;
            }
            if self.omit_compact_confirmations(active_idx) {
                let page = encode(self);
                if page.len() <= cap {
                    return page;
                }
            }
            return self.capped_pending_page(cap, current);
        }

        self.truncated = true;
        self.kinds[active_idx].1.partial = true;
        if active_kind == "cursor" && !cursor_pruned {
            prune_cursor_replaced(&mut self.kinds[active_idx].1);
        }
        let target_file = self.kinds[active_idx].1.fingerprints.fresh.keys().next().cloned();
        let Some(target_file) = target_file else {
            return self.capped_pending_page(cap, current.clone());
        };
        let reader_progress = self.kinds[active_idx]
            .1
            .fingerprints
            .fresh
            .get(&target_file)
            .filter(|print| paged_by_reader(print))
            .and_then(|print| print.progress.clone());
        let (prev_from, original_through) = self.kinds[active_idx]
            .1
            .fingerprints
            .fresh
            .get(&target_file)
            .and_then(|p| p.progress.as_ref())
            .map_or((None, None), |progress| {
                (
                    progress.from,
                    (active_kind == "cursor").then_some(progress.through).flatten(),
                )
            });
        let max_row_key = all_rows
            .iter()
            .max_by_key(|row| {
                row.hour.len()
                    + row.model.len()
                    + row.provider.as_ref().map_or(0, String::len)
                    + row.session.as_ref().map_or(0, String::len)
            })
            .map(row_aggregate_key);
        let max_srow_key = all_srows
            .iter()
            .max_by_key(|row| row.session.len() + row.model.len() + row.provider.as_ref().map_or(0, String::len))
            .map(srow_aggregate_key);
        let max_placeholder_key = match (max_row_key, max_srow_key) {
            (Some(r), Some(s)) => {
                if json_size(&r) >= json_size(&s) {
                    Some(r)
                } else {
                    Some(s)
                }
            }
            (r, s) => r.or(s),
        };
        let max_through = prev_from
            .unwrap_or(0)
            .saturating_add(total_rows as u64)
            .saturating_add(total_srows as u64);
        if let Some(print) = self.kinds[active_idx].1.fingerprints.fresh.get_mut(&target_file) {
            print.usage_clock = false;
            print.progress = max_placeholder_key.map(|after| ReadProgress {
                from: prev_from,
                through: Some(max_through),
                state: Some(
                    serde_json::to_value(AggregateCursor {
                        aggregate_page: true,
                        after,
                        by_reader: false,
                    })
                    .unwrap_or(Value::Null),
                ),
                name: None,
                decoded: None,
            });
        }

        let mut base = json_size(self);
        let mut stripped_meta = false;
        if base > cap {
            self.kinds[active_idx].1.fingerprints.settled = SettledWire::Full(Vec::new());
            base = json_size(self);
        }
        if base > cap {
            self.discovery = json!({"kinds": {}});
            stripped_meta = true;
            base = json_size(self);
        }
        if base > cap && self.omit_compact_confirmations(active_idx) {
            base = json_size(self);
        }
        if base > cap {
            return self.capped_pending_page(cap, current.clone());
        }

        let pack = |base_len: usize| {
            let mut used = base_len;
            let mut kept_rows: Vec<Row> = Vec::new();
            let mut kept_srows: Vec<SessionRow> = Vec::new();
            let mut kept_sessions: Map<String, Value> = Map::new();
            let mut last_key: Option<AggregateKey> = None;
            let mut rows_done = true;
            for row in &all_rows {
                let item_len = json_size(&RowWire(row)) + usize::from(!kept_rows.is_empty());
                if used + item_len > cap {
                    rows_done = false;
                    let cut = row_aggregate_key(row);
                    while kept_rows.last().is_some_and(|kept| row_aggregate_key(kept) == cut) {
                        kept_rows.pop();
                    }
                    last_key = kept_rows.last().map(row_aggregate_key);
                    break;
                }
                used += item_len;
                last_key = Some(row_aggregate_key(row));
                kept_rows.push(row.clone());
            }
            if rows_done {
                for srow in &all_srows {
                    let mut item_len = json_size(&SessionRowWire(srow)) + usize::from(!kept_srows.is_empty());
                    let new_session = (!kept_sessions.contains_key(&srow.session))
                        .then(|| all_sessions.get(&srow.session))
                        .flatten();
                    if let Some(sess_val) = new_session {
                        item_len +=
                            json_size(&srow.session) + 1 + json_size(sess_val) + usize::from(!kept_sessions.is_empty());
                    }
                    if used + item_len > cap {
                        let cut = srow_aggregate_key(srow);
                        while kept_srows.last().is_some_and(|kept| srow_aggregate_key(kept) == cut) {
                            kept_srows.pop();
                        }
                        let named: HashSet<&str> = kept_srows.iter().map(|kept| kept.session.as_str()).collect();
                        kept_sessions.retain(|session, _| named.contains(session.as_str()));
                        last_key = kept_srows
                            .last()
                            .map(srow_aggregate_key)
                            .or_else(|| kept_rows.last().map(row_aggregate_key));
                        break;
                    }
                    used += item_len;
                    if let Some(sess_val) = new_session {
                        kept_sessions.insert(srow.session.clone(), sess_val.clone());
                    }
                    last_key = Some(srow_aggregate_key(srow));
                    kept_srows.push(srow.clone());
                }
            }
            (kept_rows, kept_srows, kept_sessions, last_key)
        };

        let (mut kept_rows, mut kept_srows, mut kept_sessions, mut last_key) = pack(base);
        if kept_rows.is_empty() && kept_srows.is_empty() && !stripped_meta {
            self.kinds[active_idx].1.fingerprints.settled = SettledWire::Full(Vec::new());
            self.discovery = json!({"kinds": {}});
            stripped_meta = true;
            base = json_size(self);
            if base <= cap {
                let repacked = pack(base);
                kept_rows = repacked.0;
                kept_srows = repacked.1;
                kept_sessions = repacked.2;
                last_key = repacked.3;
            }
        }
        if kept_rows.is_empty() && kept_srows.is_empty() && self.omit_compact_confirmations(active_idx) {
            (kept_rows, kept_srows, kept_sessions, last_key) = pack(json_size(self));
        }

        if kept_rows.is_empty() && kept_srows.is_empty() {
            return self.capped_pending_page(cap, current.clone());
        }

        self.rows = kept_rows;
        self.srows = kept_srows;
        self.sessions = kept_sessions;

        let apply_cursor = |answer: &mut Self, key: Option<AggregateKey>| {
            let kept = answer.rows.len() + answer.srows.len();
            let complete = answer.rows.len() == total_rows && answer.srows.len() == total_srows;
            if let Some(print) = answer.kinds[active_idx].1.fingerprints.fresh.get_mut(&target_file) {
                if complete && reader_progress.is_some() {
                    print.usage_clock = true;
                    print.progress = reader_progress.clone();
                } else if complete {
                    print.usage_clock = true;
                    print.progress = (prev_from.is_some() || original_through.is_some()).then(|| ReadProgress {
                        from: prev_from,
                        through: original_through,
                        state: None,
                        name: None,
                        decoded: None,
                    });
                } else {
                    print.usage_clock = false;
                    print.progress = key.map(|after| ReadProgress {
                        from: prev_from,
                        through: Some(prev_from.unwrap_or(0).saturating_add(kept as u64)),
                        state: Some(
                            serde_json::to_value(AggregateCursor {
                                aggregate_page: true,
                                after,
                                by_reader: false,
                            })
                            .unwrap_or(Value::Null),
                        ),
                        name: None,
                        decoded: None,
                    });
                }
            }
        };

        apply_cursor(self, last_key);
        let mut page = encode(self);
        if page.len() > cap && !stripped_meta {
            self.kinds[active_idx].1.fingerprints.settled = SettledWire::Full(Vec::new());
            self.discovery = json!({"kinds": {}});
            page = encode(self);
        }
        while page.len() > cap {
            if self.rows.len() + self.srows.len() <= 1 {
                return self.capped_pending_page(cap, current);
            }
            let cut = match self.srows.pop() {
                Some(srow) => srow_aggregate_key(&srow),
                None => match self.rows.pop() {
                    Some(row) => row_aggregate_key(&row),
                    None => return self.capped_pending_page(cap, current),
                },
            };
            while self.srows.last().is_some_and(|kept| srow_aggregate_key(kept) == cut) {
                self.srows.pop();
            }
            while self.srows.is_empty() && self.rows.last().is_some_and(|kept| row_aggregate_key(kept) == cut) {
                self.rows.pop();
            }
            if self.rows.is_empty() && self.srows.is_empty() {
                return self.capped_pending_page(cap, current);
            }
            self.retain_referenced_sessions();
            let updated_key = self
                .srows
                .last()
                .map(srow_aggregate_key)
                .or_else(|| self.rows.last().map(row_aggregate_key));
            apply_cursor(self, updated_key);
            page = encode(self);
        }
        page
    }

    fn rewind_message(print: &mut Print, message: &Message, partial: &mut bool) {
        if message.kind != "devin" {
            print.msg_head = None;
            print.msg_through = Some(message.offset.unwrap_or(0));
            return;
        }
        match &message.devin_cursor {
            Some(DevinCursor::Forward(_, _) | DevinCursor::OverlapReplay(_, _)) => {}
            Some(DevinCursor::OverflowReplay(node_ms, key)) => {
                let keys = print.devin_pending_messages.get_or_insert_with(Default::default);
                keys.rewind_overflow(*node_ms, key.clone());
                *partial |= keys.overflowed();
            }
            Some(DevinCursor::NullNode(key)) => {
                let nulls = print.devin_null_messages.get_or_insert_with(Default::default);
                nulls.rewind(key.clone());
            }
            Some(DevinCursor::Pending(node_ms)) => {
                print.msg_head = None;
                let keys = print.devin_pending_messages.get_or_insert_with(Default::default);
                if !keys.retain_unsent(&message.key, message.at, *node_ms) && node_ms.is_none() {
                    let nulls = print.devin_null_messages.get_or_insert_with(Default::default);
                    nulls.note_rescan();
                }
                *partial |= keys.overflowed();
            }
            None => {
                print.msg_head = None;
                if let Some(offset) = message.offset {
                    print.msg_through = Some(offset);
                } else {
                    let keys = print.devin_pending_messages.get_or_insert_with(Default::default);
                    keys.retain_unsent(&message.key, message.at, None);
                    *partial |= keys.overflowed();
                }
            }
        }
    }

    fn message_only_page(&self, message: &Message, keep_resume: bool) -> Option<Vec<u8>> {
        let source = self.kinds.iter().find(|(kind, _)| kind == &message.kind)?;
        let fresh = &source.1.fingerprints.fresh;
        let first = fresh.get(&message.filekey)?;
        let prepare_print = |file: &str, print: &Print| {
            let mut print = print.clone();
            if message.kind != read::grok::KIND {
                print.usage_clock = false;
            }
            if message.kind == "cursor" {
                if let Some(progress) = &mut print.progress {
                    progress.from = None;
                }
            } else {
                let resumed = keep_resume
                    .then(|| source.1.prior_resume.get(file))
                    .flatten()
                    .filter(|prior| prior.through.is_some())
                    .cloned();
                print.progress = resumed;
                print.append_state = None;
            }
            print
        };
        let prints = if message.kind == "cursor" {
            fresh
                .iter()
                .map(|(file, print)| (file, prepare_print(file, print)))
                .collect::<BTreeMap<_, _>>()
        } else {
            BTreeMap::from([(&message.filekey, prepare_print(&message.filekey, first))])
        };
        let mut kinds = Map::new();
        for (kind, _) in &self.kinds {
            kinds.insert(kind.clone(), json!({"state":"pending","fingerprints":{}}));
        }
        let mut page = json!({
            "state":"ok", "partial":true, "messagePageOnly":true,
            "fingerprints":prints,
        });
        if let Some(ledger) = &source.1.ledger {
            page["settledLedger"] = serde_json::to_value(LedgerAck(ledger)).ok()?;
        }
        kinds.insert(message.kind.clone(), page);
        serde_json::to_vec(&json!({
            "version":VERSION, "reader":version_json(), "kinds":kinds,
            "truncated":true, "discoveryTruncated":false, "rows":[], "srows":[],
            "discovery":{}, "sessions":{}, "messagesCut":true, "messages":[MessageWire(message)],
        }))
        .ok()
    }
}

fn encoded(value: &impl Serialize) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(json_size(value));
    match serde_json::to_writer(&mut bytes, value) {
        Ok(()) => bytes,
        Err(_) => b"{}".to_vec(),
    }
}

fn json_size(value: &impl Serialize) -> usize {
    #[derive(Default)]
    struct Counter(usize);

    impl std::io::Write for Counter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 += bytes.len();
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let mut len = Counter::default();
    serde_json::to_writer(&mut len, value).map_or(0, |()| len.0)
}

struct OrderedKindsWireRef<'a>(&'a [(String, KindAnswer)]);

impl Serialize for OrderedKindsWireRef<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (kind, entry) in self.0 {
            map.serialize_entry(kind, entry)?;
        }
        map.end()
    }
}

pub fn version_json() -> Value {
    json!({
        "name": NAME,
        "version": env!("CARGO_PKG_VERSION"),
        "protocol": PROTOCOL,
        "target": target(),
    })
}

pub fn target() -> &'static str {
    if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        "x86_64-unknown-linux-gnu"
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "aarch64-apple-darwin"
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        "x86_64-apple-darwin"
    } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        "x86_64-pc-windows-msvc"
    } else {
        "unknown"
    }
}

static ANSWERED: std::sync::Mutex<bool> = std::sync::Mutex::new(false);

pub fn answer(response: &Value) {
    let mut answered = ANSWERED.lock().unwrap_or_else(|e| e.into_inner());
    if *answered {
        return;
    }
    let mut out = std::io::stdout().lock();
    if serde_json::to_writer(&mut out, response).is_err() || std::io::Write::flush(&mut out).is_err() {
        std::process::exit(1);
    }
    *answered = true;
}

pub fn answer_bytes(response: &[u8]) {
    let mut answered = ANSWERED.lock().unwrap_or_else(|e| e.into_inner());
    if *answered {
        return;
    }
    let mut out = std::io::stdout().lock();
    if std::io::Write::write_all(&mut out, response).is_err() || std::io::Write::flush(&mut out).is_err() {
        std::process::exit(1);
    }
    *answered = true;
}

pub fn stalled_answer(request: &Request) -> Value {
    let kinds: Map<String, Value> = request
        .kinds
        .iter()
        .map(|kind| (kind.clone(), json!({"state": "pending", "fingerprints": {}})))
        .collect();
    json!({
        "version": VERSION,
        "truncated": true,
        "discoveryTruncated": false,
        "kinds": kinds,
        "rows": [],
        "srows": [],
        "discovery": {"kinds": {}},
        "reader": version_json(),
        "sessions": {},
        "stalled": true,
    })
}

pub fn watchdog(request: &Request) {
    let grace = (request.budget * 0.2).clamp(1.0, 4.0);
    let wait = Duration::from_secs_f64(request.budget + grace);
    let fallback = stalled_answer(request);
    std::thread::spawn(move || {
        std::thread::sleep(wait);
        let mut answered = ANSWERED.lock().unwrap_or_else(|e| e.into_inner());
        if !*answered {
            let mut out = std::io::stdout().lock();
            let _ = serde_json::to_writer(&mut out, &fallback);
            let _ = std::io::Write::flush(&mut out);
            *answered = true;
            std::process::exit(0);
        }
    });
}

fn finalize_kind_clocks(collector: &mut Collector, kind: &str) {
    let mut data_clocks: HashMap<String, i64> = HashMap::new();
    for ((k, filekey), at) in &collector.verified_clocks {
        if k == kind {
            data_clocks
                .entry(filekey.clone())
                .and_modify(|seen| *seen = (*seen).max(*at))
                .or_insert(*at);
        }
    }
    let Some(mut fresh) = collector.fresh.remove(kind) else {
        return;
    };
    for (key, print) in &mut fresh {
        let newest = data_clocks.get(key).copied();
        let prior = collector.prior_print(kind, key);
        let unchanged = if kind == "cursor" {
            matches!(collector.cursor_snapshot, Some("delta" | "same"))
        } else if print.wal_size.is_some() {
            read::sqlite::same(prior, print)
                && prior.is_some_and(PriorPrint::wal_unread) == print.wal_unread.unwrap_or(false)
        } else {
            util::same_prior_print(prior, print)
        };
        let retained = (unchanged || kind != "cursor" && print.progress.is_some())
            .then(|| prior.and_then(PriorPrint::newest_usage_ms))
            .flatten();
        print.newest_usage_ms = newest.into_iter().chain(retained).max();
        print.usage_clock = true;
    }
    collector.fresh.insert(kind.to_string(), fresh);
}

struct KindListing {
    whole: bool,
    partial: bool,
    read_failures: Option<usize>,
    cursor_snapshot: Option<&'static str>,
    replaced_files: Option<Vec<String>>,
    compressed_unread: Option<usize>,
    unfinished: Option<(Vec<Value>, usize)>,
    wal_unread: bool,
    unread_usage: bool,
    estimated_clock: bool,
    unreadable_records: Option<usize>,
    unreadable_folders: Option<usize>,
    optional_search_limited: bool,
    unconfirmed_files: Option<usize>,
    search_limit: Option<(usize, Option<usize>)>,
    unreadable: bool,
}

fn list_kind(
    collector: &Collector,
    kind: &str,
    state: &str,
    ran: bool,
    partial_from_run: bool,
    optional_limited: bool,
) -> KindListing {
    let withheld = collector.withheld(kind);
    let mut partial = partial_from_run || withheld;
    let read_failures = collector.read_failures.get(kind).filter(|f| !f.is_empty()).map(|f| {
        partial = true;
        f.len()
    });
    let cursor_snapshot = (kind == "cursor" && ran).then_some(collector.cursor_snapshot).flatten();
    let replaced_files = if withheld {
        None
    } else if cursor_snapshot == Some("whole") {
        collector
            .prior_kind(kind)
            .map(|prior| prior.keys().map(|key| key.to_hex_string()).collect())
    } else {
        let replaced = collector.replaced_files_for(kind);
        (!replaced.is_empty()).then_some(replaced)
    };
    let compressed_unread = (kind == "codex" && !collector.codex_compressed_unread.is_empty()).then(|| {
        partial = true;
        collector.codex_compressed_unread.len()
    });
    let unfinished = if crate::collector::resumable(kind) {
        let (list, count) = unfinished_logs(collector, kind);
        if count > 0 {
            partial = true;
            Some((list, count))
        } else {
            None
        }
    } else {
        None
    };
    let wal_unread = (kind == "zcode" && collector.wal_unread) || collector.kind_wal_unread.contains(kind);
    let unread_usage = collector
        .fresh
        .get(kind)
        .is_some_and(|prints| prints.values().any(|p| p.unread_usage == Some(true)))
        || discover::settled_flag(collector, kind, "unreadUsage");
    if unread_usage || kind == "cursor" && wal_unread {
        partial = true;
    }
    let estimated_clock = collector.estimated_clocks.contains(kind)
        || collector
            .fresh
            .get(kind)
            .is_some_and(|prints| prints.values().any(|p| p.estimated_clock == Some(true)))
        || discover::settled_flag(collector, kind, "estimatedClock");
    let unreadable_records = collector.unreadable_records.get(kind).copied().filter(|n| *n > 0);
    if unreadable_records.is_some() {
        partial = true;
    }
    let unreadable_folders = collector
        .unreadable_folders
        .get(kind)
        .filter(|f| !f.is_empty())
        .map(|f| {
            partial = true;
            f.len()
        });
    let optional_search_limited = ["claude", "codex", "omp", "muse"].contains(&kind)
        && ran
        && (optional_limited || collector.optional_search_limited.contains(kind));
    let unconfirmed_files = if optional_search_limited {
        let settled = collector.settled.get(kind);
        let fresh = collector.fresh.get(kind);
        let count = collector.prior_kind(kind).map_or(0, |prior| {
            prior
                .iter()
                .filter(|(_, print)| print.optional_root() && !print.session_rebound())
                .filter(|(key, _)| {
                    if settled.is_some_and(|s| s.contains_key(key)) {
                        return false;
                    }
                    let text = key.to_hex_string();
                    !fresh.is_some_and(|f| f.contains_key(&text))
                        && !(kind == "claude" && collector.is_replaced("claude", &text))
                })
                .count()
        });
        if count > 0 {
            partial = true;
            Some(count)
        } else {
            None
        }
    } else {
        None
    };
    let search_limit = collector.search_limits.get(kind).copied();
    if search_limit.is_some() {
        partial = true;
    }
    let unreadable = kind == "antigravity" && collector.agy_unreadable > 0;
    KindListing {
        whole: ran
            && !partial
            && matches!(state, "ok" | "no_usage" | "not_installed")
            && !collector.truncated
            && !collector.row_cap
            && !collector.expired(),
        partial,
        read_failures,
        cursor_snapshot,
        replaced_files,
        compressed_unread,
        unfinished,
        wal_unread,
        unread_usage,
        estimated_clock,
        unreadable_records,
        unreadable_folders,
        optional_search_limited,
        unconfirmed_files,
        search_limit,
        unreadable,
    }
}

#[allow(clippy::too_many_arguments)]
fn finalize_kind(
    collector: &mut Collector,
    kind: &str,
    mut state: &'static str,
    ran: bool,
    partial_from_run: bool,
    packed: bool,
    optional_limited: bool,
    home: &Path,
    env: &Env,
    instances: &[discover::T3Instance],
) -> (KindAnswer, Option<Value>) {
    if ran {
        if collector.truncated || collector.row_cap {
            collector.keep_confirmed_kind(kind);
        }
        finalize_kind_clocks(collector, kind);
    }
    let revision = read::reader_revision(kind);
    for print in collector.fresh.get_mut(kind).into_iter().flat_map(BTreeMap::values_mut) {
        print.reader_revision = revision;
    }

    let list = |collector: &Collector| list_kind(collector, kind, state, ran, partial_from_run, optional_limited);
    if ran {
        crate::evidence::Evidence::wait_for_absent_holders(collector, kind, |collector| list(collector).whole);
    }
    let KindListing {
        whole: enumerated,
        mut partial,
        read_failures,
        cursor_snapshot,
        mut replaced_files,
        compressed_unread,
        unfinished,
        wal_unread,
        unread_usage,
        estimated_clock,
        unreadable_records,
        unreadable_folders,
        optional_search_limited,
        unconfirmed_files,
        search_limit,
        unreadable,
    } = list(collector);

    let discovery = if ran {
        let mut discovered = discover::discovery_kind(collector, home, env, kind, instances);
        if partial && kind != "cursor" {
            let fresh = collector.fresh.get(kind);
            let retained = collector
                .prior_kind(kind)
                .into_iter()
                .flat_map(|p| p.iter())
                .filter(|(key, _)| !fresh.is_some_and(|f| f.contains_key(&key.to_hex_string())))
                .filter_map(|(_, p)| p.newest_usage_ms())
                .max();
            let data = discovered["freshness"]["newestDataMs"]
                .as_i64()
                .into_iter()
                .chain(retained)
                .max();
            let activity = discovered["freshness"]["newestActivityMs"].as_i64();
            if retained.is_some() {
                let complete = discovered["freshness"]["activityComplete"] == true;
                discovered["freshness"] = discover::freshness(data, data.or(activity), collector.min_date_ms, complete);
            }
        }
        Some(discovered)
    } else {
        None
    };

    let burial = if ran {
        crate::evidence::Evidence::tombstones(collector, kind, enumerated)
    } else {
        crate::evidence::Burial::default()
    };
    partial |= burial.incomplete;
    if state == "not_installed"
        && collector
            .fresh
            .get(kind)
            .is_some_and(|prints| prints.values().any(crate::evidence::is_fresh_tombstone))
    {
        state = "ok";
    }
    if let Some(files) = replaced_files.as_mut() {
        let fresh = collector.fresh.get(kind);
        let listed = files.len();
        files.retain(|key| {
            !fresh
                .and_then(|prints| prints.get(key))
                .is_some_and(crate::evidence::is_fresh_tombstone)
        });
        if files.is_empty() && listed > 0 {
            replaced_files = None;
        }
    }
    let settled_entries = collector.settled.remove(kind).unwrap_or_default();
    let settled = if packed {
        SettledWire::Packed(settled_entries.into_iter().collect())
    } else {
        let mut full = Vec::with_capacity(settled_entries.len());
        if let Some(prior_map) = collector.prior_kind(kind) {
            for (key, slot) in settled_entries {
                if let Some(prior) = prior_map.get_hash(&key) {
                    full.push((key, slot, prior_map.print_to_settled_json(prior, slot)));
                }
            }
        }
        SettledWire::Full(full)
    };
    if matches!(kind, "zcode" | "antigravity") && collector.messages_wanted && collector.messages_before_ms.is_none() {
        let starts: Vec<(String, i64)> = collector
            .fresh
            .get(kind)
            .map(|fresh| {
                fresh
                    .keys()
                    .filter(|key| !collector.window_widened(kind, key))
                    .filter_map(|key| {
                        collector
                            .prior_print(kind, key)
                            .and_then(|prior| prior.msg_future_after())
                            .map(|start| (key.clone(), start))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let carried: Vec<(String, i64)> = collector
            .fresh
            .get(kind)
            .map(|fresh| {
                fresh
                    .iter()
                    .filter(|(key, print)| {
                        print.msg_future_after.is_none()
                            && print.msg_head.as_deref() != Some("store")
                            && !collector.window_widened(kind, key)
                    })
                    .filter_map(|(key, _)| {
                        let prior = collector.prior_print(kind, key);
                        whole_store_drain_start(kind, prior, false).map(|start| (key.clone(), start))
                    })
                    .collect()
            })
            .unwrap_or_default();
        if let Some(fresh) = collector.fresh.get_mut(kind) {
            for (key, start) in carried {
                if let Some(print) = fresh.get_mut(&key) {
                    print.msg_future_after = Some(start);
                }
            }
        }
        if let Some(fresh) = collector.fresh.get_mut(kind) {
            for (key, start) in starts {
                let Some(print) = fresh.get_mut(&key) else {
                    continue;
                };
                let Some(through) = u64::try_from(start.saturating_add(Collector::STORE_RESUME_LOOKBACK_MS))
                    .ok()
                    .filter(|_| print.msg_head.as_deref() == Some("store"))
                    .filter(|&through| {
                        print
                            .msg_through
                            .is_some_and(|mark| whole_store_mark_time(kind, mark) > through)
                    })
                else {
                    continue;
                };
                print.msg_through = Some(through);
                print.msg_head = Some("dirty".to_string());
                print.zcode_msg_rowid = None;
                print.msg_future_after = None;
            }
        }
    }
    let mut prior_msg_state = HashMap::new();
    let mut prior_unchanged = HashSet::new();
    let mut prior_quiet = HashSet::new();
    let mut prior_resume = HashMap::new();
    let fresh = if collector.messages_before_ms.is_some() {
        collector.fresh.remove(kind);
        BTreeMap::new()
    } else {
        if let Some(fresh_map) = collector.fresh.get(kind) {
            for key in fresh_map.keys() {
                if let Some((through, state)) = collector.committed_resume.get(&(kind.to_string(), key.clone())) {
                    prior_resume.insert(
                        key.clone(),
                        ReadProgress {
                            through: Some(*through),
                            from: None,
                            state: (!state.is_null()).then(|| state.clone()),
                            name: None,
                            decoded: None,
                        },
                    );
                }
            }
        }
        if let Some(fresh_map) = collector.fresh.get(kind)
            && let Some(prior_map) = collector.prior_kind(kind)
        {
            let msg_files: HashSet<&str> = if collector.messages_wanted {
                collector
                    .messages
                    .iter()
                    .filter(|message| message.kind == kind)
                    .map(|message| message.filekey.as_str())
                    .collect()
            } else {
                HashSet::new()
            };
            for (key, print) in fresh_map {
                if let Some(prior) = prior_map.get_str(key) {
                    if !msg_files.is_empty() && msg_files.contains(key.as_str()) {
                        prior_msg_state.insert(key.clone(), MsgState::from_prior(prior));
                    }
                    let replaces_prior = collector.is_replaced(kind, key);
                    if !replaces_prior
                        && !collector.evidence_backfill(kind, key)
                        && same_unchanged_aggregate(prior, print)
                    {
                        prior_unchanged.insert(key.clone());
                    }
                    if !replaces_prior
                        && !collector.evidence_backfill(kind, key)
                        && same_saved_print(prior_map, prior, print)
                    {
                        prior_quiet.insert(key.clone());
                    }
                }
            }
        }
        collector.fresh.remove(kind).unwrap_or_default()
    };
    let saved_prior = (packed && kind == "codex")
        .then(|| collector.take_prior_kind(kind))
        .flatten();

    let answer = KindAnswer {
        verified_grok_ownership: kind == read::grok::KIND
            && ran
            && state == "ok"
            && !collector.grok_uncertain_inventory
            && !collector
                .prior_kind(kind)
                .is_some_and(|prints| prints.iter().any(|(_, prior)| prior.read_through().is_some())),
        state,
        cursor_snapshot,
        cursor_complete: cursor_snapshot == Some("whole"),
        fingerprints: KindFingerprintsWire {
            settled,
            quiet: Vec::new(),
            fresh,
            omit_confirmations: false,
        },
        prior_msg_state,
        prior_unchanged,
        prior_quiet,
        prior_resume,
        saved_prior,
        settled_packed: packed,
        partial,
        message_recovery_deferred: collector.message_recovery_deferred.remove(kind),
        read_failures,
        replaced_files,
        compressed_unread,
        unfinished,
        wal_unread,
        unread_usage,
        estimated_clock,
        unreadable_records,
        unreadable_folders,
        optional_search_limited,
        unconfirmed_files,
        gone_without_note: burial.without_note,
        tombstones_without_note: burial.tombstones_without_note,
        search_limit,
        unreadable,
        ledger: None,
    };

    collector.drop_kind(kind);

    (answer, discovery)
}

fn scan_inner(request: Request, home: &Path, env: &Env, index: Option<&Path>) -> ScanAnswer {
    scan_with_evidence(request, home, env, index, None).0
}

fn scan_with_evidence(
    mut request: Request,
    home: &Path,
    env: &Env,
    index: Option<&Path>,
    output_cap: Option<usize>,
) -> (ScanAnswer, Option<crate::evidence::Plan>) {
    if request.messages_before_ms.is_some() {
        request.prior = PriorState::default();
    } else if !request.fingerprints.is_empty() {
        request.prior.overlay_map(&request.fingerprints);
    }
    request.fingerprints.clear();
    let mut ledgers = crate::ledger::prepare(index, &mut request.prior, &request.kinds);
    let mut ledger_commits = Vec::with_capacity(ledgers.len());
    let packed_kinds: HashSet<String> = request.prior.settled_packed_kinds.clone();
    let mut prior = std::mem::take(&mut request.prior);
    let opened = match index.filter(|_| request.messages_before_ms.is_none()) {
        Some(index) => crate::evidence::Evidence::open(index, home, &request.kinds, &mut prior, request.min_date_ms),
        None => Err(crate::evidence::Closed::Unavailable),
    };
    let index_busy = matches!(opened, Err(crate::evidence::Closed::Busy));
    let evidence = opened.ok();
    let mut collector = Collector::with_message_prior(request.min_date_ms, request.budget, prior, request.messages);
    collector.evidence = evidence;
    for (kind, ledger) in &ledgers {
        collector.use_ledger(kind, ledger.missing, ledger.checked.clone());
    }
    collector.capture_cwd = request.cwd;
    collector.messages_wanted = request.messages;
    collector.messages_before_ms = request.messages_before_ms;
    collector.lines_left = request.line_budget;
    collector.set_output_cap(output_cap);
    if let Some(index) = index {
        collector.open_seals(&crate::seal::store_path(index));
        collector.decoded = Some(read::decoded::Cache::beside(index));
        collector.agy_cache_dir = Some(index.with_file_name("antigravity-dbs-v1"));
        collector.homes_index = Some(index.to_path_buf());
    }
    collector.unanswered_mounts = crate::fsx::guard_mounts(Duration::from_secs(2));
    if let Some(cache) = &collector.decoded {
        cache.prune(collector.deadline());
    }
    let mounts_under_home = crate::fsx::avoided_under(home) > 0;
    let instances = discover::t3_instances(home);
    let mut found: Option<discover::ExperimentRoots> = None;
    let mut kind_answers: Vec<(String, KindAnswer)> = Vec::with_capacity(request.kinds.len());
    let mut discovery_kinds = Map::new();
    let mut ran_kinds: HashSet<String> = HashSet::with_capacity(request.kinds.len());
    let mut aggregate_resumes: HashMap<(String, String), (u64, AggregateKey)> = HashMap::new();

    for kind in &request.kinds {
        if index_busy && crate::evidence::Evidence::waits_for_index(kind) {
            continue;
        }
        collector.fresh.entry(kind.clone()).or_default();
        let cut_before = collector.truncated;
        let experiment_list = if ["claude", "codex", "omp", "muse"].contains(&kind.as_str()) {
            let (list, limit, failed) = experiment_dirs(&mut found, &request, home, kind, index);
            let requested = paths_of(&request.experiment_roots, kind);
            collector.optional_roots.insert(
                kind.clone(),
                list.iter()
                    .filter(|path| !requested.contains(path))
                    .map(|path| (path.clone(), crate::util::realpath(path)))
                    .collect(),
            );
            if let Some((read, seen)) = limit {
                collector.search_limit(kind, read, seen);
            }
            for folder in &failed {
                collector.note_root(kind, folder, "experiment");
                let cause = if crate::fsx::avoided(folder) {
                    "did_not_answer"
                } else {
                    crate::fsx::list_dir(folder)
                        .err()
                        .as_ref()
                        .map(crate::fsx::error_cause)
                        .unwrap_or("io_error")
                };
                collector.root_failure(kind, folder, "unreadable", cause);
            }
            if mounts_under_home {
                collector.usage_partial.insert(kind.clone());
            }
            list
        } else {
            Vec::new()
        };
        let state = match kind.as_str() {
            "claude" => read::claude::collect(
                &mut collector,
                home,
                env,
                &extras(&request, "claude"),
                &experiment_list,
                &instances,
            ),
            "codex" => read::codex::collect(
                &mut collector,
                home,
                env,
                &extras(&request, "codex"),
                &experiment_list,
                &instances,
            ),
            "omp" => read::omp::collect(
                &mut collector,
                home,
                env,
                &extras(&request, "omp"),
                &experiment_list,
                &instances,
            ),
            "muse" => read::muse::collect(&mut collector, home, env, &extras(&request, "muse"), &experiment_list),
            "zcode" => read::zcode::collect(&mut collector, home, env, request.immutable, &extras(&request, "zcode")),
            "cursor" => read::cursor::collect(&mut collector, home, &extras(&request, "cursor")),
            "devin" => read::devin::collect(&mut collector, home, env),
            "grok" => read::grok::collect(&mut collector, home, env),
            "vibe" => read::vibe::collect(&mut collector, home, env),
            "antigravity" => read::antigravity::collect(&mut collector, home, env),
            _ => "not_installed",
        };
        ran_kinds.insert(kind.clone());
        let expired = collector.expired();
        let cut = expired || (collector.truncated && !cut_before) || collector.row_cap;
        if collector.truncated || collector.row_cap {
            collector.keep_confirmed_kind(kind);
        }
        collector.finalize_replaced_files(kind);
        crate::evidence::Evidence::decide(&mut collector, kind, cut);
        let partial_from_run = collector.usage_partial.contains(kind)
            || (collector.truncated && !cut_before)
            || collector.row_cap
            || expired
            || ledgers.get(kind).is_some_and(|ledger| !ledger.missing.is_empty());
        if expired {
            collector.truncated = true;
            collector.note_cut_out_of_time(kind);
        }
        let optional_limited = found.as_ref().is_some_and(|f| f.optional_limited);
        if let Some(fresh) = collector.fresh.get(kind) {
            let atomically_replaced: HashSet<_> = if kind == read::grok::KIND {
                collector
                    .grok_moves
                    .iter()
                    .flat_map(|unit| unit.fresh.iter().map(String::as_str))
                    .collect()
            } else {
                HashSet::new()
            };
            for (filekey, print) in fresh {
                if !print.session_rebound
                    && !atomically_replaced.contains(filekey.as_str())
                    && let Some(prior) = collector.prior_print(kind, filekey)
                    && let Some(from) = prior.read_through()
                    && same_aggregate_file(prior, print)
                    && let Ok(cursor) = serde_json::from_value::<AggregateCursor>(prior.read_state_json())
                    && cursor.aggregate_page
                {
                    aggregate_resumes.insert((kind.clone(), filekey.clone()), (from, cursor.after));
                }
            }
        }
        let prior_keys = ledger_prior_keys(&collector, ledgers.get(kind), kind);
        let (mut kind_answer, discovered) = finalize_kind(
            &mut collector,
            kind,
            state,
            true,
            partial_from_run,
            packed_kinds.contains(kind),
            optional_limited,
            home,
            env,
            &instances,
        );
        aggregate_resumes.extend(collector.grave_resumes.drain());
        let mut cursor_resumed = false;
        for (filekey, print) in &mut kind_answer.fingerprints.fresh {
            if paged_by_reader(print) {
                continue;
            }
            if let Some((from, _)) = aggregate_resumes.get(&(kind.clone(), filekey.clone())) {
                let cursor_through = (kind == "cursor")
                    .then(|| print.progress.as_ref().and_then(|progress| progress.through))
                    .flatten();
                print.progress = Some(ReadProgress {
                    from: Some(*from),
                    through: cursor_through,
                    state: None,
                    name: None,
                    decoded: None,
                });
                if kind == "cursor" {
                    cursor_resumed = true;
                }
            }
        }
        if cursor_resumed {
            prune_cursor_replaced(&mut kind_answer);
        }
        if let Some(ledger) = ledgers.remove(kind) {
            ledger_commits.push(kind_answer.attach_ledger(kind, ledger, prior_keys, collector.settled_slot(), true));
        }
        kind_answers.push((kind.clone(), kind_answer));
        if let Some(discovered) = discovered {
            discovery_kinds.insert(kind.clone(), discovered);
        }
        if expired || collector.output_full(kind) {
            break;
        }
    }

    for kind in &request.kinds {
        if ran_kinds.contains(kind) {
            continue;
        }
        let (mut kind_answer, _) = finalize_kind(
            &mut collector,
            kind,
            "pending",
            false,
            false,
            packed_kinds.contains(kind),
            false,
            home,
            env,
            &instances,
        );
        if let Some(ledger) = ledgers.remove(kind) {
            ledger_commits.push(kind_answer.attach_ledger(kind, ledger, Vec::new(), collector.settled_slot(), false));
        }
        kind_answers.push((kind.clone(), kind_answer));
    }

    let mut discovery = json!({"kinds": discovery_kinds});
    if request.presence && !collector.expired() {
        let mut tools = discover::presence(home, env, &instances, Duration::from_secs(3));
        if request.kinds.iter().any(|k| k == "cursor") && collector.run_stores > 0 {
            tools.remove("cursor");
        }
        discovery["tools"] = Value::Object(tools);
    }
    collector.save_seals();

    let mut rows = std::mem::take(&mut collector.row_list);
    rows.shrink_to_fit();
    rows.sort_by(|a, b| {
        (
            &a.hour,
            &a.kind,
            a.provider.as_deref().unwrap_or(""),
            &a.model,
            a.session.as_deref().unwrap_or(""),
            a.cost > 0.0,
            &a.filekey,
        )
            .cmp(&(
                &b.hour,
                &b.kind,
                b.provider.as_deref().unwrap_or(""),
                &b.model,
                b.session.as_deref().unwrap_or(""),
                b.cost > 0.0,
                &b.filekey,
            ))
    });
    let mut srows = std::mem::take(&mut collector.srow_list);
    srows.shrink_to_fit();
    srows.sort_by(|a, b| {
        (
            a.last,
            &a.kind,
            &a.session,
            &a.model,
            a.provider.as_deref().unwrap_or(""),
            a.cost > 0.0,
            &a.filekey,
        )
            .cmp(&(
                b.last,
                &b.kind,
                &b.session,
                &b.model,
                b.provider.as_deref().unwrap_or(""),
                b.cost > 0.0,
                &b.filekey,
            ))
    });
    if !aggregate_resumes.is_empty() {
        rows.retain(|row| {
            aggregate_resumes
                .get(&(row.kind.clone(), row.filekey.clone()))
                .is_none_or(|(_, after)| row_aggregate_key(row) > *after)
        });
        srows.retain(|row| {
            aggregate_resumes
                .get(&(row.kind.clone(), row.filekey.clone()))
                .is_none_or(|(_, after)| srow_aggregate_key(row) > *after)
        });
    }

    let named: HashSet<&str> = srows.iter().map(|r| r.session.as_str()).collect();
    let sessions: Map<String, Value> = collector
        .sessions
        .iter()
        .filter(|(key, _)| named.contains(key.as_str()))
        .map(|(key, evidence)| {
            let cwd = evidence.cwd.as_ref().map(|cwd| {
                let path = discover::tilde(Path::new(cwd), home);
                json!({
                    "key": util::sha256_hex(format!("aac-cwd-v1:{path}").as_bytes())[..16].to_string(),
                    "path": path,
                    "identitySource": "inferred_cwd",
                    "confidence": "inferred",
                })
            });
            let t3 = evidence.t3.as_ref().map(|(thread, instance)| {
                json!({
                    "threadId": thread,
                    "providerInstanceId": instance,
                    "identitySource": "t3_native_ref",
                    "confidence": "explicit",
                })
            });
            let mut item = json!({"hash": evidence.hash, "cwd": cwd});
            if let Some(t3) = t3 {
                item["t3"] = t3;
            }
            (key.clone(), item)
        })
        .collect();

    let messages = if request.messages {
        std::mem::take(&mut collector.messages)
    } else {
        Vec::new()
    };

    let evidence = crate::evidence::Plan::of(&mut collector);
    let mut answer = ScanAnswer {
        truncated: collector.truncated,
        discovery_truncated: collector.discovery_truncated,
        cuts: collector.cuts.clone(),
        kinds: kind_answers,
        rows,
        srows,
        discovery,
        sessions,
        unanswered_mounts: collector.unanswered_mounts,
        messages_wanted: request.messages,
        messages,
        messages_limit: None,
        messages_cut: collector.messages_cut,
        agy_ledger: collector.agy_ledger.take(),
        devin_cut_plan: collector.devin_cut_plan.take(),
        grok_moves: std::mem::take(&mut collector.grok_moves),
        ledger_commits,
        tombstones: evidence.is_some(),
    };
    answer.omit_quiet_by_exception();
    (answer, evidence)
}

fn ledger_prior_keys(
    collector: &Collector,
    ledger: Option<&crate::ledger::KindLedger>,
    kind: &str,
) -> Vec<CompactHash> {
    match (ledger, collector.prior_kind(kind)) {
        (Some(ledger), Some(prior)) if ledger.by_exception() => prior.keys().collect(),
        _ => Vec::new(),
    }
}

pub fn scan(request: &Request, home: &Path, env: &Env) -> Value {
    let answer = scan_inner(request.clone(), home, env, None).uncapped();
    serde_json::to_value(&answer).unwrap_or(Value::Null)
}

pub fn scan_owned_bytes(request: Request, home: &Path, env: &Env) -> Vec<u8> {
    let answer = scan_inner(request, home, env, None).uncapped();
    serde_json::to_vec(&answer).unwrap_or_else(|_| b"{}".to_vec())
}

fn persistent_index(home: &Path, env: &Env) -> PathBuf {
    env.get("CCS_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".ccs"))
        .join("analytics-scan-index-v1")
}

pub fn scan_persistent(request: &Request, home: &Path, env: &Env) -> Value {
    serde_json::from_slice(&scan_persistent_owned_bytes(request.clone(), home, env)).unwrap_or(Value::Null)
}

#[derive(Deserialize)]
struct RawKindsRoot<'a> {
    #[serde(borrow)]
    kinds: &'a serde_json::value::RawValue,
}

#[derive(Deserialize)]
struct RawFingerprintsKind<'a> {
    #[serde(borrow, default)]
    fingerprints: Option<&'a serde_json::value::RawValue>,
}

struct OrderedRawFields<'a>(Vec<(std::borrow::Cow<'a, str>, &'a serde_json::value::RawValue)>);

impl<'de: 'a, 'a> Deserialize<'de> for OrderedRawFields<'a> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct FieldsVisitor;
        impl<'de> Visitor<'de> for FieldsVisitor {
            type Value = OrderedRawFields<'de>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON object")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                let mut fields = Vec::new();
                while let Some((key, val)) =
                    map.next_entry::<std::borrow::Cow<'de, str>, &'de serde_json::value::RawValue>()?
                {
                    fields.push((key, val));
                }
                Ok(OrderedRawFields(fields))
            }
        }
        deserializer.deserialize_map(FieldsVisitor)
    }
}

struct FingerprintsRemovalSeed<'a, 'b> {
    bytes_base: usize,
    bytes_len: usize,
    keys: &'b HashSet<&'b str>,
    removals: &'b mut Vec<(usize, usize)>,
    _marker: std::marker::PhantomData<&'a ()>,
}

impl<'de: 'a, 'a, 'b> de::DeserializeSeed<'de> for FingerprintsRemovalSeed<'a, 'b> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        struct FingerprintsVisitor<'a, 'b> {
            bytes_base: usize,
            bytes_len: usize,
            keys: &'b HashSet<&'b str>,
            removals: &'b mut Vec<(usize, usize)>,
            _marker: std::marker::PhantomData<&'a ()>,
        }
        impl<'de: 'a, 'a, 'b> Visitor<'de> for FingerprintsVisitor<'a, 'b> {
            type Value = ();
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a fingerprints map")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                while let Some(filekey) = map.next_key::<std::borrow::Cow<'de, str>>()? {
                    if self.keys.contains(filekey.as_ref()) {
                        let print_raw: &'de serde_json::value::RawValue = map.next_value()?;
                        collect_print_recorded_removals(
                            self.bytes_base,
                            self.bytes_len,
                            print_raw.get(),
                            self.removals,
                        )
                        .map_err(|()| de::Error::custom("invalid print"))?;
                    } else {
                        let _: de::IgnoredAny = map.next_value()?;
                    }
                }
                Ok(())
            }
        }
        deserializer.deserialize_map(FingerprintsVisitor {
            bytes_base: self.bytes_base,
            bytes_len: self.bytes_len,
            keys: self.keys,
            removals: self.removals,
            _marker: self._marker,
        })
    }
}

fn collect_print_recorded_removals(
    bytes_base: usize,
    bytes_len: usize,
    print_text: &str,
    removals: &mut Vec<(usize, usize)>,
) -> Result<(), ()> {
    if !print_text.starts_with('{') {
        return Ok(());
    }
    let print_ptr = print_text.as_ptr() as usize;
    let print_base = print_ptr.checked_sub(bytes_base).ok_or(())?;
    let print_bytes = print_text.as_bytes();
    if print_base
        .checked_add(print_bytes.len())
        .is_none_or(|end| end > bytes_len)
    {
        return Err(());
    }
    let OrderedRawFields(fields) = serde_json::from_str(print_text).map_err(|_| ())?;
    let mut kept_before = false;
    let mut prev_end = 0usize;
    let mut prev_after_comma = 1usize;
    for (idx, (key, val)) in fields.iter().enumerate() {
        let val_start = (val.get().as_ptr() as usize).checked_sub(print_ptr).ok_or(())?;
        let val_end = val_start.checked_add(val.get().len()).ok_or(())?;
        if val_end > print_bytes.len() {
            return Err(());
        }
        if key == "recorded" {
            if kept_before {
                removals.push((print_base + prev_end, print_base + val_end));
            } else if idx + 1 < fields.len() {
                let comma_rel = print_bytes[val_end..].iter().position(|&b| b == b',').ok_or(())?;
                let after_comma = val_end + comma_rel + 1;
                removals.push((print_base + prev_after_comma, print_base + after_comma));
                prev_after_comma = after_comma;
            } else {
                let close_rel = print_bytes[val_end..].iter().position(|&b| b == b'}').ok_or(())?;
                removals.push((print_base + prev_after_comma, print_base + val_end + close_rel));
            }
        } else {
            kept_before = true;
        }
        prev_end = val_end;
    }
    Ok(())
}

fn strip_recorded_in_place(bytes: &mut Vec<u8>, failed: &HashMap<&str, HashSet<&str>>) -> Result<bool, ()> {
    let mut removals: Vec<(usize, usize)> = Vec::new();
    {
        let bytes_base = bytes.as_ptr() as usize;
        let bytes_len = bytes.len();
        let root: RawKindsRoot<'_> = serde_json::from_slice(bytes).map_err(|_| ())?;
        let kinds_map: HashMap<std::borrow::Cow<'_, str>, &serde_json::value::RawValue> =
            serde_json::from_str(root.kinds.get()).map_err(|_| ())?;
        for (kind, keys) in failed {
            let Some(kind_raw) = kinds_map.get(*kind) else {
                continue;
            };
            let kind_obj: RawFingerprintsKind<'_> = serde_json::from_str(kind_raw.get()).map_err(|_| ())?;
            let Some(fp_raw) = kind_obj.fingerprints else {
                continue;
            };
            let mut de = serde_json::Deserializer::from_str(fp_raw.get());
            FingerprintsRemovalSeed {
                bytes_base,
                bytes_len,
                keys,
                removals: &mut removals,
                _marker: std::marker::PhantomData,
            }
            .deserialize(&mut de)
            .map_err(|_| ())?;
            de.end().map_err(|_| ())?;
        }
    }
    if removals.is_empty() {
        return Ok(false);
    }
    removals.sort_unstable_by_key(|&(start, _)| start);
    let mut write = 0usize;
    let mut read = 0usize;
    for (start, end) in removals {
        if start < read || end < start || end > bytes.len() {
            return Err(());
        }
        if write != read {
            bytes.copy_within(read..start, write);
        }
        write += start - read;
        read = end;
    }
    let len = bytes.len();
    if write != read {
        bytes.copy_within(read..len, write);
    }
    write += len - read;
    bytes.truncate(write);
    Ok(true)
}

fn pending_scan_answer(kinds: &[String], tombstones: bool) -> ScanAnswer {
    ScanAnswer {
        truncated: true,
        discovery_truncated: false,
        cuts: BTreeMap::new(),
        kinds: kinds.iter().map(|kind| (kind.clone(), KindAnswer::pending())).collect(),
        rows: Vec::new(),
        srows: Vec::new(),
        discovery: json!({"kinds": {}}),
        sessions: Map::new(),
        unanswered_mounts: 0,
        messages_wanted: false,
        messages: Vec::new(),
        messages_limit: None,
        messages_cut: false,
        agy_ledger: None,
        devin_cut_plan: None,
        grok_moves: Vec::new(),
        ledger_commits: Vec::new(),
        tombstones,
    }
}

fn pending_answer(kinds: &[String], failed: &[(String, String)]) -> Vec<u8> {
    let mut owned: Vec<String> = Vec::new();
    let list: &[String] = if !kinds.is_empty() {
        kinds
    } else {
        let mut seen = HashSet::new();
        for (kind, _) in failed {
            if seen.insert(kind.as_str()) {
                owned.push(kind.clone());
            }
        }
        &owned
    };
    encoded(&pending_scan_answer(list, true))
}

fn strip_failed_recorded_with(
    bytes: &mut Vec<u8>,
    atomic: Applied,
    kinds: &[String],
    failed: &[(String, String)],
    cap: Option<usize>,
) -> bool {
    if failed.is_empty() {
        return true;
    }
    let mut failed_by_kind: HashMap<&str, HashSet<&str>> = HashMap::new();
    for (kind, filekey) in failed {
        failed_by_kind
            .entry(kind.as_str())
            .or_default()
            .insert(filekey.as_str());
    }
    match atomic {
        Applied::Plain => match strip_recorded_in_place(bytes, &failed_by_kind) {
            Ok(_) if cap.is_none_or(|limit| bytes.len() <= limit) => true,
            _ => {
                *bytes = pending_answer(kinds, failed);
                false
            }
        },
        Applied::Packed(mut inner) => match strip_recorded_in_place(&mut inner, &failed_by_kind) {
            Ok(false) if cap.is_none_or(|limit| bytes.len() <= limit) => true,
            Ok(true) => {
                *bytes = Vec::new();
                let limit = cap.unwrap_or(usize::MAX);
                if let Some(wrapped) = pack_grok_atomic(&inner, limit) {
                    *bytes = wrapped;
                    true
                } else if cap.is_none_or(|limit| inner.len() <= limit) {
                    *bytes = inner;
                    true
                } else {
                    drop(inner);
                    *bytes = pending_answer(kinds, failed);
                    false
                }
            }
            _ => {
                drop(inner);
                *bytes = pending_answer(kinds, failed);
                false
            }
        },
        Applied::CorruptPacked => {
            *bytes = pending_answer(kinds, failed);
            false
        }
    }
}

#[cfg(test)]
fn strip_failed_recorded(bytes: &mut Vec<u8>, failed: &[(String, String)], cap: Option<usize>) {
    if failed.is_empty() {
        return;
    }
    let atomic = Delivered::applied_state(bytes);
    let _ = strip_failed_recorded_with(bytes, atomic, &[], failed, cap);
}

fn commit_delivered(
    bytes: &mut Vec<u8>,
    kinds: &[String],
    commits: Vec<crate::ledger::CheckedCommit>,
    evidence: Option<crate::evidence::Plan>,
    omitted: &HashMap<String, HashSet<String>>,
    cap: Option<usize>,
) {
    if commits.is_empty() && evidence.is_none() {
        return;
    }
    let atomic = Delivered::applied_state(bytes);
    let inner = match &atomic {
        Applied::Packed(data) => Some(data.as_slice()),
        Applied::Plain | Applied::CorruptPacked => None,
    };
    let delivered = Delivered::of(inner.unwrap_or(bytes));
    let failed = match evidence {
        Some(evidence) => {
            evidence
                .commit(|kind, key| {
                    delivered.carries_rows(kind)
                        && (delivered.carries(kind, key) || omitted.get(kind).is_some_and(|keys| keys.contains(key)))
                })
                .failed
        }
        None => Vec::new(),
    };
    if failed.is_empty() {
        for commit in commits {
            commit.commit(|kind, key| delivered.carries(kind, key));
        }
        return;
    }
    drop(delivered);
    let kept = strip_failed_recorded_with(bytes, atomic, kinds, &failed, cap);
    if kept && !commits.is_empty() {
        let atomic = Delivered::applied(bytes);
        let delivered = Delivered::of(atomic.as_deref().unwrap_or(bytes));
        for commit in commits {
            commit.commit(|kind, key| delivered.carries(kind, key));
        }
    }
}

pub fn scan_persistent_owned_bytes(request: Request, home: &Path, env: &Env) -> Vec<u8> {
    let index = persistent_index(home, env);
    let (mut answer, evidence) = scan_with_evidence(request, home, env, Some(&index), None);
    let kinds: Vec<String> = answer.kinds.iter().map(|(kind, _)| kind.clone()).collect();
    let commits = std::mem::take(&mut answer.ledger_commits);
    let mut answer = answer.uncapped();
    let mut bytes = encoded(&answer);
    let omitted = answer.omitted_quiet_confirmations();
    drop(answer);
    commit_delivered(&mut bytes, &kinds, commits, evidence, &omitted, None);
    bytes
}

fn min_bounded_frame_bytes(kinds: &[String]) -> usize {
    json_size(&pending_scan_answer(kinds, true))
}

pub fn scan_persistent_bounded_bytes(request: Request, home: &Path, env: &Env, cap: usize) -> Vec<u8> {
    let index = persistent_index(home, env);
    let output_cap = (cap >= min_bounded_frame_bytes(&request.kinds)).then_some(cap);
    let (answer, evidence) = scan_with_evidence(request, home, env, Some(&index), output_cap);
    answer.bounded_bytes(cap, evidence)
}

pub fn unfinished_logs(collector: &Collector, kind: &str) -> (Vec<Value>, usize) {
    let mut found: Vec<(u8, u64, Value)> = Vec::new();
    let fresh = collector.fresh.get(kind);
    if let Some(prints) = fresh {
        for print in prints.values() {
            if let Some(progress) = &print.progress
                && let Some(through) = progress.through
            {
                found.push((
                    0,
                    print.size,
                    json!({"name": progress.name, "sizeBytes": print.size, "readThroughBytes": through,
                           "decodedBytes": progress.decoded, "reason": "deadline"}),
                ));
            }
        }
    }
    if collector.truncated
        && let Some(prior) = collector.prior_kind(kind)
    {
        for (key, print) in prior.iter() {
            if fresh.is_some_and(|m| m.contains_key(&key.to_hex_string())) {
                continue;
            }
            let Some(through) = print.read_through() else {
                continue;
            };
            let size = print.size().unwrap_or(0);
            let name = print.read_name().map(|n| util::prefix_chars(n, 120));
            found.push((
                0,
                size,
                json!({"name": name, "sizeBytes": size, "readThroughBytes": through,
                       "decodedBytes": print.decoded_size(), "reason": "deadline"}),
            ));
        }
    }
    let mut seen = HashSet::new();
    for (path, size) in &collector.unreadable_logs {
        if seen.insert(path.clone()) {
            found.push((
                1,
                *size,
                json!({"name": util::display_name(path), "sizeBytes": size, "readThroughBytes": null,
                       "decodedBytes": null, "reason": "unreadable"}),
            ));
        }
    }
    let mut headerless = HashSet::new();
    for (path, size) in &collector.no_session_logs {
        if headerless.insert(path.clone()) {
            found.push((
                1,
                *size,
                json!({"name": util::display_name(path), "sizeBytes": size, "readThroughBytes": null,
                       "decodedBytes": null, "reason": "no_session_id"}),
            ));
        }
    }
    let count = found.len();
    found.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    (found.into_iter().take(20).map(|(_, _, v)| v).collect(), count)
}

#[cfg(test)]
#[test]
fn r70_devin_byte_pages_advance_at_a_shared_timestamp() {
    let home = tempfile::tempdir().unwrap();
    let env = Env::default();
    let db = crate::read::devin::database(home.path(), &env);
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    let connection = rusqlite::Connection::open(db).unwrap();
    connection.execute_batch(
        "CREATE TABLE sessions (id TEXT PRIMARY KEY, working_directory TEXT, model TEXT);
         INSERT INTO sessions VALUES ('session', NULL, 'fixture');
         CREATE TABLE message_nodes (row_id INTEGER PRIMARY KEY, session_id TEXT, chat_message TEXT, created_at INTEGER);"
    ).unwrap();
    for id in ["first", "second"] {
        let reply = json!({"message_id":id, "role":"assistant",
            "metadata":{"metrics":{"input_tokens":1,"output_tokens":1}}});
        connection
            .execute(
                "INSERT INTO message_nodes (session_id, chat_message, created_at)
            VALUES ('session', ?1, 1_789_771_815)",
                [reply.to_string()],
            )
            .unwrap();
    }
    drop(connection);
    let cap = 16 * 1024 * 1024;
    let mut input = json!({"kinds":["devin"], "minDateMs":0, "messages":true, "cwd":false});
    let mut delivered = HashSet::new();
    for _ in 0..2 {
        let request = parse_request(input.to_string().as_bytes()).unwrap();
        let mut answer = scan_inner(request, home.path(), &env, None);
        answer.messages_wanted = false;
        answer.discovery["fixturePad"] = json!("");
        let overhead = serde_json::to_vec(&answer).unwrap().len();
        answer.discovery["fixturePad"] = json!("a".repeat(cap - overhead - 330));
        answer.messages_wanted = true;
        let bytes = answer.bounded_bytes(cap, None);
        assert!(bytes.len() <= cap);
        let page: Value = serde_json::from_slice(&bytes).unwrap();
        let sent = page["messages"].as_array().unwrap();
        assert_eq!(sent.len(), 1);
        assert!(
            delivered.insert(sent[0]["key"].as_str().unwrap().to_owned()),
            "repeated the page boundary"
        );
        input["fingerprints"]["devin"] = page["kinds"]["devin"]["fingerprints"].clone();
    }
    assert_eq!(delivered.len(), 2);
}

#[cfg(test)]
#[test]
fn r71_devin_progresses_when_only_the_exact_checkpoint_fits() {
    let home = tempfile::tempdir().unwrap();
    let env = Env::default();
    let db = crate::read::devin::database(home.path(), &env);
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    let connection = rusqlite::Connection::open(db).unwrap();
    connection.execute_batch(
        "CREATE TABLE sessions (id TEXT PRIMARY KEY, working_directory TEXT, model TEXT);
         INSERT INTO sessions VALUES ('session', NULL, 'fixture');
         CREATE TABLE message_nodes (row_id INTEGER PRIMARY KEY, session_id TEXT, chat_message TEXT, created_at INTEGER);"
    ).unwrap();
    for id in ["first", "second", "third"] {
        let reply = json!({"message_id":id,"role":"assistant",
            "metadata":{"metrics":{"input_tokens":1,"output_tokens":1}}});
        connection
            .execute(
                "INSERT INTO message_nodes (session_id, chat_message, created_at)
            VALUES ('session', ?1, ?2)",
                rusqlite::params![reply.to_string(), 1_789_771_815i64],
            )
            .unwrap();
    }
    drop(connection);
    let cap = 16 * 1024 * 1024;
    let mut request = json!({"kinds":["devin"], "minDateMs":0, "messages":true, "cwd":false});
    let mut keys = HashSet::new();
    for _ in 0..3 {
        let mut answer = scan_inner(
            parse_request(request.to_string().as_bytes()).unwrap(),
            home.path(),
            &env,
            None,
        );
        pad_for_one_devin_message(&mut answer, cap);
        let bytes = answer.bounded_bytes(cap, None);
        assert!(bytes.len() <= cap);
        let page: Value = serde_json::from_slice(&bytes).unwrap();
        let messages = page["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 1, "a complete record fit at the exact cap");
        assert!(keys.insert(messages[0]["key"].as_str().unwrap().to_owned()));
        request["fingerprints"]["devin"] = page["kinds"]["devin"]["fingerprints"].clone();
    }
    assert_eq!(keys.len(), 3);
}

#[cfg(test)]
fn pad_for_one_devin_message(answer: &mut ScanAnswer, cap: usize) {
    answer.discovery["fixturePad"] = json!("");
    let mut one = serde_json::to_value(&*answer).unwrap();
    one["messages"].as_array_mut().unwrap().truncate(1);
    if answer.messages.len() > 1 {
        one["messagesCut"] = json!(true);
        let file = &answer.messages[0].filekey;
        let print = one["kinds"]["devin"]["fingerprints"][file].as_object_mut().unwrap();
        print.remove("msgHead");
        let mut pending = Map::new();
        for message in &answer.messages[1..] {
            if message.offset.is_none() {
                pending.insert(message.key.clone(), json!(message.at));
            }
        }
        if !pending.is_empty() {
            print.insert("devinPendingMessages".into(), json!({"keys":pending}));
        }
        if let Some((offset, next_key)) = answer.messages[1..].iter().find_map(|message| {
            if let Some(DevinCursor::Forward(ms, key)) = &message.devin_cursor {
                Some((*ms, key))
            } else {
                None
            }
        }) {
            print.insert("msgThrough".into(), json!(offset));
            print.insert("devinNextKey".into(), json!(next_key));
        }
    }
    let measured = serde_json::to_vec(&one).unwrap().len();
    answer.discovery["fixturePad"] = json!("a".repeat(cap - measured));
}

#[cfg(test)]
#[test]
fn r71_finalized_pending_devin_replies_progress_across_exact_frames() {
    let home = tempfile::tempdir().unwrap();
    let env = Env::default();
    let db = crate::read::devin::database(home.path(), &env);
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    let connection = rusqlite::Connection::open(db).unwrap();
    connection.execute_batch(
        "CREATE TABLE sessions (id TEXT PRIMARY KEY, working_directory TEXT, model TEXT);
         INSERT INTO sessions VALUES ('session', NULL, 'fixture');
         CREATE TABLE message_nodes (row_id INTEGER PRIMARY KEY, session_id TEXT, chat_message TEXT, created_at INTEGER);"
    ).unwrap();
    for id in ["pending-1", "pending-2", "pending-3"] {
        let reply = json!({"message_id":id,"role":"assistant"});
        connection
            .execute(
                "INSERT INTO message_nodes (session_id, chat_message, created_at)
            VALUES ('session', ?1, 1789771815)",
                [reply.to_string()],
            )
            .unwrap();
    }
    let anchor = json!({"message_id":"anchor","role":"assistant",
        "metadata":{"metrics":{"input_tokens":10,"output_tokens":1}}});
    connection
        .execute(
            "INSERT INTO message_nodes (session_id, chat_message, created_at)
        VALUES ('session', ?1, 1789779015)",
            [anchor.to_string()],
        )
        .unwrap();
    let mut request = json!({"kinds":["devin"], "minDateMs":0, "messages":true, "cwd":false});
    let scan = |input: &Value| {
        scan_inner(
            parse_request(input.to_string().as_bytes()).unwrap(),
            home.path(),
            &env,
            None,
        )
    };
    let initial = serde_json::to_value(scan(&request)).unwrap();
    assert_eq!(initial["messages"].as_array().unwrap().len(), 1);
    request["fingerprints"]["devin"] = initial["kinds"]["devin"]["fingerprints"].clone();
    connection
        .execute(
            "UPDATE message_nodes SET chat_message = json_set(chat_message, '$.metadata.metrics.input_tokens', 99,
         '$.metadata.metrics.output_tokens', 1) WHERE created_at = 1789771815",
            [],
        )
        .unwrap();
    drop(connection);

    let cap = 16 * 1024 * 1024;
    let mut keys = HashSet::new();
    for page_number in 0..4 {
        let mut answer = scan(&request);
        pad_for_one_devin_message(&mut answer, cap);
        let bytes = answer.bounded_bytes(cap, None);
        assert!(bytes.len() <= cap);
        let page: Value = serde_json::from_slice(&bytes).unwrap();
        let messages = page["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 1, "page {page_number} stalled despite exact room");
        assert!(keys.insert(messages[0]["key"].as_str().unwrap().to_owned()));
        request["fingerprints"]["devin"] = page["kinds"]["devin"]["fingerprints"].clone();
    }
    assert_eq!(keys.len(), 4);
}

#[cfg(test)]
#[test]
fn r71_devin_sends_one_message_when_the_aggregate_frame_is_full() {
    let home = tempfile::tempdir().unwrap();
    let env = Env::default();
    let db = crate::read::devin::database(home.path(), &env);
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    let connection = rusqlite::Connection::open(db).unwrap();
    connection.execute_batch(
        "CREATE TABLE sessions (id TEXT PRIMARY KEY, working_directory TEXT, model TEXT);
         INSERT INTO sessions VALUES ('session', NULL, 'fixture');
         CREATE TABLE message_nodes (row_id INTEGER PRIMARY KEY, session_id TEXT, chat_message TEXT, created_at INTEGER);"
    ).unwrap();
    for id in ["one", "two"] {
        let reply = json!({"message_id":id,"role":"assistant",
            "metadata":{"metrics":{"input_tokens":1,"output_tokens":1}}});
        connection
            .execute(
                "INSERT INTO message_nodes (session_id, chat_message, created_at)
            VALUES ('session', ?1, 1789771815)",
                [reply.to_string()],
            )
            .unwrap();
    }
    drop(connection);
    let cap = 16 * 1024 * 1024;
    let mut request = json!({"kinds":["devin"], "minDateMs":0, "messages":true, "cwd":false});
    let scan = |input: &Value| {
        scan_inner(
            parse_request(input.to_string().as_bytes()).unwrap(),
            home.path(),
            &env,
            None,
        )
    };
    let mut answer = scan(&request);
    answer.discovery["fixturePad"] = json!("a".repeat(cap));
    let bytes = answer.bounded_bytes(cap, None);
    assert!(bytes.len() <= cap);
    let page: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(page["kinds"]["devin"]["messagePageOnly"], true);
    assert_eq!(page["rows"], json!([]));
    assert_eq!(page["messages"].as_array().unwrap().len(), 1);
    request["fingerprints"]["devin"] = page["kinds"]["devin"]["fingerprints"].clone();
    let next = serde_json::to_value(scan(&request)).unwrap();
    assert_eq!(next["messages"].as_array().unwrap().len(), 1);
    assert_ne!(next["messages"][0]["key"], page["messages"][0]["key"]);
    assert_eq!(next["rows"][0]["i"], 2);
}

#[cfg(test)]
#[test]
fn r74_page_aggregate_bounds_oversized_answer_with_no_active_kind() {
    let packed_entries: Vec<(CompactHash, u64)> = (0..120u64)
        .map(|i| {
            (
                CompactHash::from_text(&util::sha256_hex(format!("claude-settled-{i}").as_bytes())),
                42,
            )
        })
        .collect();
    let full_entries: Vec<(CompactHash, u64, Value)> = (0..120u64)
        .map(|i| {
            (
                CompactHash::from_text(&util::sha256_hex(format!("codex-settled-{i}").as_bytes())),
                42,
                json!({"size": 100, "mtimeMs": 1000, "head": "h", "tail": "t", "settledCheckedSlot": 42}),
            )
        })
        .collect();
    let make_kind = |settled: SettledWire, packed: bool| KindAnswer {
        verified_grok_ownership: false,
        state: "ok",
        cursor_snapshot: None,
        cursor_complete: false,
        fingerprints: KindFingerprintsWire {
            settled,
            quiet: Vec::new(),
            fresh: BTreeMap::new(),
            omit_confirmations: false,
        },
        prior_msg_state: HashMap::new(),
        prior_unchanged: HashSet::new(),
        prior_quiet: HashSet::new(),
        prior_resume: HashMap::new(),
        saved_prior: None,
        settled_packed: packed,
        partial: false,
        message_recovery_deferred: false,
        read_failures: None,
        replaced_files: None,
        compressed_unread: None,
        unfinished: None,
        wal_unread: false,
        unread_usage: false,
        estimated_clock: false,
        unreadable_records: None,
        unreadable_folders: None,
        optional_search_limited: false,
        unconfirmed_files: None,
        gone_without_note: Vec::new(),
        tombstones_without_note: Vec::new(),
        search_limit: None,
        unreadable: false,
        ledger: None,
    };
    let cap = 4096;

    let multi = ScanAnswer {
        truncated: false,
        discovery_truncated: false,
        cuts: BTreeMap::new(),
        kinds: vec![
            (
                "claude".to_string(),
                make_kind(SettledWire::Packed(packed_entries), true),
            ),
            (
                "codex".to_string(),
                make_kind(SettledWire::Full(full_entries.clone()), false),
            ),
        ],
        rows: Vec::new(),
        srows: Vec::new(),
        discovery: json!({"kinds": {"claude": {"pad": "a".repeat(2500)}, "codex": {"pad": "b".repeat(2500)}}}),
        sessions: Map::new(),
        unanswered_mounts: 0,
        messages_wanted: false,
        messages: Vec::new(),
        messages_limit: None,
        messages_cut: false,
        agy_ledger: None,
        devin_cut_plan: None,
        grok_moves: Vec::new(),
        ledger_commits: Vec::new(),
        tombstones: false,
    };
    let bytes = multi.bounded_bytes(cap, None);
    assert!(
        bytes.len() <= cap,
        "multi-kind empty-fresh answer was {} > {cap}",
        bytes.len()
    );
    let parsed: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(parsed["truncated"], true);

    let single = ScanAnswer {
        truncated: false,
        discovery_truncated: false,
        cuts: BTreeMap::new(),
        kinds: vec![("codex".to_string(), make_kind(SettledWire::Full(full_entries), false))],
        rows: Vec::new(),
        srows: Vec::new(),
        discovery: json!({"kinds": {"codex": {"pad": "c".repeat(3000)}}}),
        sessions: Map::new(),
        unanswered_mounts: 0,
        messages_wanted: false,
        messages: Vec::new(),
        messages_limit: None,
        messages_cut: false,
        agy_ledger: None,
        devin_cut_plan: None,
        grok_moves: Vec::new(),
        ledger_commits: Vec::new(),
        tombstones: false,
    };
    let bytes = single.bounded_bytes(cap, None);
    assert!(
        bytes.len() <= cap,
        "single-kind empty-fresh answer was {} > {cap}",
        bytes.len()
    );
    let parsed: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(parsed["truncated"], true);
}

#[cfg(test)]
#[test]
fn r74_page_aggregate_cursor_over_estimate_strips_meta_without_empty_livelock() {
    let filekey = util::sha256_hex(b"devin-cursor-over-estimate");
    let mut print = Print::plain(100, 1000, "h".to_string(), "t".to_string());
    print.usage_clock = true;
    print.newest_usage_ms = Some(1_789_771_815_000);
    let long_model = format!("m-{}", "x".repeat(150));
    let row0 = Row {
        kind: "devin".to_string(),
        filekey: filekey.clone(),
        model: long_model,
        provider: None,
        hour: "2026-11-11 10:00".to_string(),
        session: None,
        tokens: [10, 5, 0, 0],
        cost: 0.0,
        events: 1,
        stamped: false,
    };
    let mut rows = vec![row0.clone()];
    for i in 1..=10 {
        rows.push(Row {
            kind: "devin".to_string(),
            filekey: filekey.clone(),
            model: format!("m-{i:02}-{}", "y".repeat(90)),
            provider: None,
            hour: format!("2026-11-11 {:02}:00", 10 + i),
            session: None,
            tokens: [10, 5, 0, 0],
            cost: 0.0,
            events: 1,
            stamped: false,
        });
    }
    let srow0 = SessionRow {
        kind: "devin".to_string(),
        filekey: filekey.clone(),
        session: "s".to_string(),
        model: "x".to_string(),
        provider: None,
        first: 1_789_771_815_000,
        last: 1_789_771_815_000,
        tokens: [20, 10, 0, 0],
        cost: 0.0,
        events: 2,
        stamped: false,
    };
    let build = |include_items: bool, placeholder: Option<AggregateKey>| {
        let mut p = print.clone();
        if let Some(after) = placeholder {
            p.usage_clock = false;
            p.progress = Some(ReadProgress {
                from: None,
                through: Some((rows.len() + 1) as u64),
                state: Some(
                    serde_json::to_value(AggregateCursor {
                        aggregate_page: true,
                        after,
                        by_reader: false,
                    })
                    .unwrap(),
                ),
                name: None,
                decoded: None,
            });
        }
        let mut fresh = BTreeMap::new();
        fresh.insert(filekey.clone(), p);
        ScanAnswer {
            truncated: !include_items,
            discovery_truncated: false,
            cuts: BTreeMap::new(),
            kinds: vec![(
                "devin".to_string(),
                KindAnswer {
                    verified_grok_ownership: false,
                    state: "ok",
                    cursor_snapshot: None,
                    cursor_complete: false,
                    fingerprints: KindFingerprintsWire {
                        settled: SettledWire::Full(Vec::new()),
                        quiet: Vec::new(),
                        fresh,
                        omit_confirmations: false,
                    },
                    prior_msg_state: HashMap::new(),
                    prior_unchanged: HashSet::new(),
                    prior_quiet: HashSet::new(),
                    prior_resume: HashMap::new(),
                    saved_prior: None,
                    settled_packed: false,
                    partial: !include_items,
                    message_recovery_deferred: false,
                    read_failures: None,
                    replaced_files: None,
                    compressed_unread: None,
                    unfinished: None,
                    wal_unread: false,
                    unread_usage: false,
                    estimated_clock: false,
                    unreadable_records: None,
                    unreadable_folders: None,
                    optional_search_limited: false,
                    unconfirmed_files: None,
                    gone_without_note: Vec::new(),
                    tombstones_without_note: Vec::new(),
                    search_limit: None,
                    unreadable: false,
                    ledger: None,
                },
            )],
            rows: if include_items { rows.clone() } else { Vec::new() },
            srows: if include_items { vec![srow0.clone()] } else { Vec::new() },
            discovery: json!({"kinds": {"devin": {"pad": "p".repeat(600)}}}),
            sessions: Map::new(),
            unanswered_mounts: 0,
            messages_wanted: false,
            messages: Vec::new(),
            messages_limit: None,
            messages_cut: false,
            agy_ledger: None,
            devin_cut_plan: None,
            grok_moves: Vec::new(),
            ledger_commits: Vec::new(),
            tombstones: false,
        }
    };
    let base_with_small_placeholder = serde_json::to_vec(&build(false, Some(srow_aggregate_key(&srow0))))
        .unwrap()
        .len();
    let row0_len = json_size(&RowWire(&row0));
    let cap = base_with_small_placeholder + row0_len + 10;

    let bytes = build(true, None).bounded_bytes(cap, None);
    assert!(bytes.len() <= cap, "answer exceeded cap: {} > {cap}", bytes.len());
    let parsed: Value = serde_json::from_slice(&bytes).unwrap();
    let kept = parsed["rows"].as_array().unwrap().len() + parsed["srows"].as_array().unwrap().len();
    assert!(
        kept >= 1 && kept < rows.len() + 1,
        "expected partial forward progress, got {kept}: {parsed}"
    );
    let fp = &parsed["kinds"]["devin"]["fingerprints"][&filekey];
    assert_eq!(fp["readState"]["aggregatePage"], true, "missing aggregate cursor: {fp}");
}

#[cfg(test)]
#[test]
fn r74_bounded_bytes_encoded_growth_past_estimate_rewinds_all_dropped_messages() {
    let home = tempfile::tempdir().unwrap();
    let env = Env::default();
    let db = crate::read::devin::database(home.path(), &env);
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    let connection = rusqlite::Connection::open(db).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE sessions (id TEXT PRIMARY KEY, working_directory TEXT, model TEXT);
             INSERT INTO sessions VALUES ('session', NULL, 'fixture');
             CREATE TABLE message_nodes (row_id INTEGER PRIMARY KEY, session_id TEXT, chat_message TEXT, created_at INTEGER);",
        )
        .unwrap();
    for i in 0..8 {
        let reply = json!({"message_id": format!("pend-{i}"), "role": "assistant"});
        connection
            .execute(
                "INSERT INTO message_nodes (session_id, chat_message, created_at) VALUES ('session', ?1, 1789771815)",
                [reply.to_string()],
            )
            .unwrap();
    }
    let anchor = json!({"message_id": "anchor", "role": "assistant",
        "metadata": {"metrics": {"input_tokens": 10, "output_tokens": 1}}});
    connection
        .execute(
            "INSERT INTO message_nodes (session_id, chat_message, created_at) VALUES ('session', ?1, 1789779015)",
            [anchor.to_string()],
        )
        .unwrap();
    let scan = |input: &Value| {
        scan_inner(
            parse_request(input.to_string().as_bytes()).unwrap(),
            home.path(),
            &env,
            None,
        )
    };
    let mut request = json!({"kinds": ["devin"], "minDateMs": 0, "messages": true, "cwd": false});
    let initial = serde_json::to_value(scan(&request)).unwrap();
    assert_eq!(initial["messages"].as_array().unwrap().len(), 1);
    request["fingerprints"]["devin"] = initial["kinds"]["devin"]["fingerprints"].clone();

    connection
        .execute(
            "UPDATE message_nodes SET chat_message = json_set(chat_message, '$.metadata.metrics.input_tokens', 20,
             '$.metadata.metrics.output_tokens', 2) WHERE created_at = 1789771815",
            [],
        )
        .unwrap();
    for i in 0..4 {
        let reply = json!({"message_id": format!("fwd-{i}"), "role": "assistant",
            "metadata": {"metrics": {"input_tokens": 5, "output_tokens": 1}}});
        connection
            .execute(
                "INSERT INTO message_nodes (session_id, chat_message, created_at) VALUES ('session', ?1, 1789782615)",
                [reply.to_string()],
            )
            .unwrap();
    }
    for i in 0..2 {
        let reply = json!({"message_id": format!("null-{i}"), "role": "assistant",
            "metadata": {"created_at": "2026-09-18T22:48:24Z", "metrics": {"input_tokens": 3, "output_tokens": 1}}});
        connection
            .execute(
                "INSERT INTO message_nodes (session_id, chat_message, created_at) VALUES ('session', ?1, NULL)",
                [reply.to_string()],
            )
            .unwrap();
    }
    drop(connection);

    let full_answer = scan(&request);
    assert_eq!(full_answer.messages.len(), 15);
    let mut hours_only = scan(&request);
    hours_only.messages_wanted = false;
    let base_len = serde_json::to_vec(&hours_only).unwrap().len();
    let msg_len = json_size(&MessageWire(&full_answer.messages[0]));
    let cap = base_len + b",\"messages\":[],\"messagesCut\":true".len() + msg_len * 3 + 40;

    let mut delivered = HashSet::new();
    let mut settled = false;
    for _ in 0..20 {
        let bytes = scan(&request).bounded_bytes(cap, None);
        assert!(bytes.len() <= cap, "page exceeded cap: {} > {cap}", bytes.len());
        let page: Value = serde_json::from_slice(&bytes).unwrap();
        for m in page["messages"].as_array().unwrap() {
            delivered.insert(m["key"].as_str().unwrap().to_owned());
        }
        request["fingerprints"]["devin"] = page["kinds"]["devin"]["fingerprints"].clone();
        if page["messagesCut"] != true {
            settled = true;
            break;
        }
    }
    assert!(settled, "devin pages did not converge under encoded growth");
    assert_eq!(delivered.len(), 15);
    let quiet = serde_json::to_value(scan(&request)).unwrap();
    assert!(quiet["messages"].as_array().unwrap().is_empty());
}

#[cfg(test)]
mod r74_wincodex_bounded_bytes {
    use super::*;

    #[test]
    fn r74_wincodex_bounded_bytes_commits_appended_file_over_thousands_of_unchanged_files() {
        use std::io::Write as _;

        let _clock = crate::clock::VirtualClock::install();
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".codex/sessions/2026/11/15");
        std::fs::create_dir_all(&dir).unwrap();
        let mut appended_path = PathBuf::new();
        for i in 0..2_000usize {
            let id = format!("00000000-0000-4000-8000-{i:012}");
            let path = dir.join(format!("rollout-2026-11-15T13-00-00-{id}.jsonl"));
            let mut file = std::fs::File::create(&path).unwrap();
            writeln!(
                file,
                "{}",
                json!({"type":"session_meta","payload":{"id":id,"originator":"codex_cli_rs","cli_version":"1"}})
            )
            .unwrap();
            writeln!(
                file,
                "{}",
                json!({"type":"turn_context","payload":{"model":"gpt-6.1-sol"}})
            )
            .unwrap();
            writeln!(
                file,
                "{}",
                json!({"timestamp":"2026-11-15T13:00:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":100,"output_tokens":10}}}})
            )
            .unwrap();
            if i == 0 {
                appended_path = path;
            }
        }

        let env = Env::default();
        let scan = |input: &Value| {
            scan_inner(
                parse_request(input.to_string().as_bytes()).unwrap(),
                home.path(),
                &env,
                None,
            )
        };
        let mut request = json!({
            "kinds": ["codex"],
            "minDateMs": 0,
            "messages": true,
            "cwd": false,
            "fingerprints": {"_store": {"settledBefore": {"codex": 0}, "settledSlot": 1}}
        });
        let pass1 = serde_json::to_value(scan(&request)).unwrap();
        let prints = pass1["kinds"]["codex"]["fingerprints"].as_object().unwrap();
        assert_eq!(prints.len(), 2_000);
        let appended_key = crate::read::codex::file_key_for("00000000-0000-4000-8000-000000000000");
        assert!(prints.contains_key(&appended_key));

        {
            let mut file = std::fs::OpenOptions::new().append(true).open(&appended_path).unwrap();
            for step in 1..=3u64 {
                let at = format!("2026-11-15T14:0{step}:00Z");
                writeln!(
                    file,
                    "{}",
                    json!({"timestamp":at,"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":100 + step * 50,"output_tokens":10 + step * 5}}}})
                )
                .unwrap();
            }
        }

        request["fingerprints"]["codex"] = pass1["kinds"]["codex"]["fingerprints"].clone();
        let cap = 512 * 1024;
        let answer = scan(&request);
        assert!(serde_json::to_vec(&answer).unwrap().len() > cap);
        let bytes = answer.bounded_bytes(cap, None);
        assert!(bytes.len() <= cap, "bounded answer {} > {cap}", bytes.len());
        let page: Value = serde_json::from_slice(&bytes).unwrap();
        assert_ne!(
            page["kinds"]["codex"]["messagePageOnly"], true,
            "answer fell into message_only_page instead of stripping unchanged prints"
        );
        assert_eq!(page["truncated"], true);
        assert_eq!(page["kinds"]["codex"]["partial"], true);
        assert_eq!(page["messages"].as_array().unwrap().len(), 3);
        assert!(!page["rows"].as_array().unwrap().is_empty());
        assert!(page["discovery"]["kinds"]["codex"].is_object());
        let out_prints = page["kinds"]["codex"]["fingerprints"].as_object().unwrap();
        assert!(out_prints.contains_key(&appended_key));
        assert!(out_prints.len() < 2_000);
    }
}

#[cfg(test)]
fn r75_bounded_page(kinds: Vec<(String, KindAnswer)>, discovery: Value, cap: usize) -> Value {
    let answer = ScanAnswer {
        truncated: false,
        discovery_truncated: false,
        cuts: BTreeMap::new(),
        kinds,
        rows: Vec::new(),
        srows: Vec::new(),
        discovery,
        sessions: Map::new(),
        unanswered_mounts: 0,
        messages_wanted: false,
        messages: Vec::new(),
        messages_limit: None,
        messages_cut: false,
        agy_ledger: None,
        devin_cut_plan: None,
        grok_moves: Vec::new(),
        ledger_commits: Vec::new(),
        tombstones: false,
    };
    let full = serde_json::to_vec(&answer).unwrap().len();
    assert!(full > cap, "fixture {full} fits {cap}; nothing is truncated");
    serde_json::from_slice(&answer.bounded_bytes(cap, None)).unwrap()
}

#[cfg(test)]
#[test]
fn the_answer_names_the_limit_that_ended_the_search_and_how_far_it_got() {
    let mut cut = pending_scan_answer(&["omp".to_owned()], false);
    cut.cuts.insert(
        "omp".to_owned(),
        ScanCut {
            limit: crate::collector::ScanLimit::Entries,
            of: 100_000,
            reached: 100_000,
            used_seconds: None,
        },
    );
    let text = serde_json::to_string(&cut).expect("serialize a cut answer");
    let parsed: Value = serde_json::from_str(&text).expect("parse a cut answer");
    assert_eq!(
        parsed["cuts"]["omp"],
        json!({"limit": "entries", "of": 100_000, "reached": 100_000}),
        "{parsed}"
    );

    let whole = pending_scan_answer(&["omp".to_owned()], false);
    let text = serde_json::to_string(&whole).expect("serialize a whole answer");
    let parsed: Value = serde_json::from_str(&text).expect("parse a whole answer");
    assert!(
        parsed.get("cuts").is_none(),
        "an answer that never hit a limit named one: {parsed}"
    );
}

#[cfg(test)]
fn r75_open_kind(kind: &str, snapshot: Option<&'static str>) -> (String, KindAnswer) {
    let mut data = KindAnswer::pending();
    data.state = "ok";
    data.cursor_snapshot = snapshot;
    (kind.to_string(), data)
}

#[cfg(test)]
#[test]
fn r75_truncated_cursor_pages_never_claim_a_whole_snapshot() {
    let key = util::sha256_hex(b"r75-cursor-page-one");
    let pad = json!({"kinds": {"cursor": {"pad": "p".repeat(6_000)}}});

    let mut one_print = r75_open_kind("cursor", Some("whole"));
    one_print.1.replaced_files = Some(vec![key.clone()]);
    one_print
        .1
        .fingerprints
        .fresh
        .insert(key.clone(), Print::plain(100, 1000, "h".to_string(), "t".to_string()));
    let page = r75_bounded_page(vec![one_print], pad.clone(), 2_048);
    assert_eq!(page["truncated"], true);
    assert_eq!(page["discovery"], json!({"kinds": {}}));
    assert_eq!(page["kinds"]["cursor"]["state"], "ok");
    assert_eq!(page["kinds"]["cursor"]["partial"], true);
    assert_eq!(
        page["kinds"]["cursor"]["fingerprints"]
            .as_object()
            .expect("the one kept print")
            .len(),
        1
    );
    assert!(
        page["kinds"]["cursor"].get("cursorSnapshot").is_none(),
        "a truncated page claims a whole set: {page}"
    );
    assert!(
        page["kinds"]["cursor"].get("replacedFiles").is_none(),
        "a truncated page names the files it would replace: {page}"
    );

    let mut many_replaced = r75_open_kind("cursor", Some("whole"));
    many_replaced.1.replaced_files = Some(
        (0..300usize)
            .map(|i| util::sha256_hex(format!("r75-cursor-replaced-{i}").as_bytes()))
            .collect(),
    );
    let page = r75_bounded_page(
        vec![many_replaced],
        json!({"kinds": {"cursor": {"pad": "q".repeat(3_000)}}}),
        2_048,
    );
    assert_eq!(page["truncated"], true);
    assert_eq!(page["kinds"]["cursor"]["partial"], true);
    assert!(
        page["kinds"]["cursor"].get("cursorSnapshot").is_none(),
        "a page that dropped its replaced files claims a whole set: {page}"
    );
    assert!(
        page["kinds"]["cursor"].get("replacedFiles").is_none(),
        "a page that dropped its replaced files still names them: {page}"
    );

    let mut nothing_to_replace = r75_open_kind("cursor", Some("whole"));
    nothing_to_replace.1.replaced_files = Some(Vec::new());
    let page = r75_bounded_page(vec![nothing_to_replace], pad, 2_048);
    assert_eq!(page["discovery"], json!({"kinds": {}}));
    assert!(
        page["kinds"]["cursor"].get("cursorSnapshot").is_none(),
        "a page that dropped discovery claims a whole set: {page}"
    );
}

#[cfg(test)]
#[test]
fn r75_dropped_discovery_marks_every_open_kind_partial() {
    let mut with_settled = r75_open_kind("claude", None);
    with_settled.1.fingerprints.settled = SettledWire::Full(
        (0..5u64)
            .map(|i| {
                (
                    CompactHash::from_text(&util::sha256_hex(format!("r75-settled-{i}").as_bytes())),
                    1,
                    json!({"size": 100, "mtimeMs": 1000, "head": "h", "tail": "t", "settledCheckedSlot": 1}),
                )
            })
            .collect(),
    );
    let page = r75_bounded_page(
        vec![with_settled, r75_open_kind("codex", None)],
        json!({"kinds": {"claude": {"pad": "a".repeat(6_000)}, "codex": {"pad": "b".repeat(6_000)}}}),
        2_048,
    );
    assert_eq!(page["truncated"], true);
    assert_eq!(page["discovery"], json!({"kinds": {}}));
    assert_eq!(page["kinds"]["codex"]["state"], "pending");
    assert_eq!(page["kinds"]["claude"]["state"], "ok");
    assert_eq!(
        page["kinds"]["claude"]["partial"], true,
        "an open kind lost its counts and presence and still reads complete: {page}"
    );

    let page = r75_bounded_page(
        vec![r75_open_kind("claude", None)],
        json!({"kinds": {"claude": {"pad": "c".repeat(6_000)}}}),
        2_048,
    );
    assert_eq!(page["discovery"], json!({"kinds": {}}));
    assert_eq!(
        page["kinds"]["claude"]["partial"], true,
        "an open kind lost its counts and presence and still reads complete: {page}"
    );
}

#[cfg(test)]
#[test]
fn r74_wincodex_same_saved_print_rejects_r74_field_changes() {
    let base_json = json!({
        "newestUsageMs": 1_794_747_600_000i64,
        "size": 500,
        "mtimeMs": 1_794_747_600_000i64,
        "head": "a".repeat(64),
        "tail": "b".repeat(64),
        "msgThrough": 500,
        "msgHead": "h".repeat(64),
    });
    let prior_map = crate::prior::PriorKindMap::default();
    let prior = PriorPrint::from_value(&base_json).expect("prior");
    let mut print = Print::plain(500, 1_794_747_600_000, "a".repeat(64), "b".repeat(64));
    print.usage_clock = true;
    print.newest_usage_ms = Some(1_794_747_600_000);
    print.msg_through = Some(500);
    print.msg_head = Some("h".repeat(64));
    assert!(same_saved_print(&prior_map, &prior, &print));

    let mut stamped_json = base_json.clone();
    stamped_json["changeStamp"] = json!("42");
    let stamped_prior = PriorPrint::from_value(&stamped_json).expect("stamped prior");
    assert!(!same_saved_print(&prior_map, &stamped_prior, &print));
    let mut stamped_print = print.clone();
    stamped_print.change_stamp = Some(42);
    assert!(same_saved_print(&prior_map, &stamped_prior, &stamped_print));
    stamped_print.change_stamp = None;
    assert!(!same_saved_print(&prior_map, &stamped_prior, &stamped_print));
    assert!(same_saved_aggregate(&stamped_prior, &stamped_print));
    assert!(
        !same_unchanged_aggregate(&stamped_prior, &stamped_print),
        "a removed stamp is not an unchanged aggregate print"
    );
    stamped_print.change_stamp = Some(42);
    assert!(same_unchanged_aggregate(&stamped_prior, &stamped_print));
    assert!(
        same_saved_print(&prior_map, &prior, &stamped_print) && same_unchanged_aggregate(&prior, &stamped_print),
        "a stamp that settles after the save stays a quiet print"
    );
    stamped_print.change_stamp = Some(43);
    assert!(
        same_saved_print(&prior_map, &stamped_prior, &stamped_print)
            && same_unchanged_aggregate(&stamped_prior, &stamped_print),
        "a moved stamp only costs a header peek on the next pass"
    );

    let mut with_zcode = print.clone();
    with_zcode.zcode_msg_rowid = Some(42);
    assert!(!same_saved_print(&prior_map, &prior, &with_zcode));

    let mut with_devin_replay = print.clone();
    with_devin_replay.devin_cut_replay = Some(Box::new(crate::read::devin::CutReplay {
        forward_ms: Some(1_000),
        ..crate::read::devin::CutReplay::default()
    }));
    assert!(!same_saved_print(&prior_map, &prior, &with_devin_replay));

    let mut with_omp_checked = print.clone();
    with_omp_checked.omp_oversized_checked = true;
    assert!(!same_saved_print(&prior_map, &prior, &with_omp_checked));

    let mut omp_repair_json = base_json.clone();
    omp_repair_json["readState"] = json!({"ompLegacyRepair": true});
    let omp_repair_prior = PriorPrint::from_value(&omp_repair_json).expect("omp repair prior");
    assert!(!same_saved_print(&prior_map, &omp_repair_prior, &print));
    let _ = prior_map.len();
}

#[cfg(test)]
mod r75_paging_tests {
    use super::*;

    fn empty_kind(fresh: BTreeMap<String, Print>) -> KindAnswer {
        KindAnswer {
            verified_grok_ownership: false,
            state: "ok",
            cursor_snapshot: None,
            cursor_complete: false,
            fingerprints: KindFingerprintsWire {
                settled: SettledWire::Full(Vec::new()),
                quiet: Vec::new(),
                fresh,
                omit_confirmations: false,
            },
            prior_msg_state: HashMap::new(),
            prior_unchanged: HashSet::new(),
            prior_quiet: HashSet::new(),
            prior_resume: HashMap::new(),
            saved_prior: None,
            settled_packed: false,
            partial: false,
            message_recovery_deferred: false,
            read_failures: None,
            replaced_files: None,
            compressed_unread: None,
            unfinished: None,
            wal_unread: false,
            unread_usage: false,
            estimated_clock: false,
            unreadable_records: None,
            unreadable_folders: None,
            optional_search_limited: false,
            unconfirmed_files: None,
            gone_without_note: Vec::new(),
            tombstones_without_note: Vec::new(),
            search_limit: None,
            unreadable: false,
            ledger: None,
        }
    }

    #[test]
    fn a_whole_cursor_snapshot_keeps_its_quiet_confirmations_under_a_held_ledger() {
        let ask = serde_json::json!({
            "id": "0".repeat(32),
            "digests": crate::ledger::Digests::default().to_wire(),
            "sent": crate::ledger::Buckets::default().to_wire(),
        });
        let quiet_key = "a".repeat(64);
        for (snapshot, listed) in [(None, false), (Some("whole"), true)] {
            let mut prior = PriorState::default();
            prior.ledger.insert(
                "cursor".into(),
                crate::ledger::LedgerAsk::from_value(&ask).expect("ask"),
            );
            let mut ledgers = crate::ledger::prepare(None, &mut prior, &["cursor".to_string()]);
            let mut answer = empty_kind(BTreeMap::new());
            answer.fingerprints.quiet.push(quiet_key.clone());
            answer.cursor_snapshot = snapshot;
            let _ = answer.attach_ledger("cursor", ledgers.remove("cursor").expect("ledger"), Vec::new(), 0, true);
            let wire = serde_json::to_value(&answer).expect("answer");
            assert_eq!(
                wire["fingerprints"].get(&quiet_key).is_some(),
                listed,
                "{snapshot:?}: {wire}"
            );
            assert_eq!(wire.get("confirmedUnlisted").is_none(), listed, "{snapshot:?}: {wire}");
        }
    }

    fn sample_message(kind: &str, filekey: &str, key: &str, at: i64, offset: Option<u64>) -> Message {
        Message {
            kind: kind.to_string(),
            filekey: filekey.to_string(),
            key: key.to_string(),
            at,
            session: Some("aac-session-v1:fixture".to_string()),
            model: "fixture-model".to_string(),
            provider: None,
            tokens: [10, 5, 0, 0],
            cost: 0.0,
            offset,
            devin_cursor: None,
            zcode_rowid: None,
        }
    }

    fn make_answer(
        kinds: Vec<(String, KindAnswer)>,
        messages: Vec<Message>,
        messages_cut: bool,
        discovery: Value,
    ) -> ScanAnswer {
        ScanAnswer {
            truncated: false,
            discovery_truncated: false,
            cuts: BTreeMap::new(),
            kinds,
            rows: Vec::new(),
            srows: Vec::new(),
            discovery,
            sessions: Map::new(),
            unanswered_mounts: 0,
            messages_wanted: true,
            messages,
            messages_limit: None,
            messages_cut,
            agy_ledger: None,
            devin_cut_plan: None,
            grok_moves: Vec::new(),
            ledger_commits: Vec::new(),
            tombstones: false,
        }
    }

    const R82_QUIET: usize = 120;
    const R82_MESSAGES: usize = 8;

    fn r82_quiet_set_beside_waiting_messages(kind: &str) -> (ScanAnswer, String, Vec<String>) {
        let active = util::sha256_hex(format!("r82-{kind}-active").as_bytes());
        let quiet: Vec<String> = (0..R82_QUIET)
            .map(|i| util::sha256_hex(format!("r82-{kind}-quiet-{i}").as_bytes()))
            .collect();
        let print = Print::plain(4096, 1_794_747_600_000, "h".repeat(64), "t".repeat(64));
        let mut data = empty_kind(BTreeMap::from([(active.clone(), print)]));
        data.fingerprints.quiet = quiet.clone();
        data.prior_quiet = quiet.iter().cloned().collect();
        let messages = (0..R82_MESSAGES)
            .map(|i| {
                sample_message(
                    kind,
                    &active,
                    &format!("r82-{kind}-message-{i}"),
                    1_794_747_600_000 + i as i64,
                    Some(i as u64 * 100),
                )
            })
            .collect();
        let mut answer = make_answer(vec![(kind.to_owned(), data)], messages, false, json!({"kinds": {}}));
        answer.rows = vec![Row {
            kind: kind.to_owned(),
            filekey: active.clone(),
            model: "fixture-model".to_owned(),
            provider: None,
            hour: "2026-11-14 12:00".to_owned(),
            session: Some("aac-session-v1:fixture".to_owned()),
            tokens: [80, 40, 0, 0],
            cost: 0.0,
            events: R82_MESSAGES as u64,
            stamped: false,
        }];
        (answer, active, quiet)
    }

    #[test]
    fn r82_every_kinds_compact_quiet_set_gives_way_to_waiting_messages() {
        let mut one_message_pages = Vec::new();
        for kind in [crate::read::grok::KIND, "omp", "codex"] {
            let (mut without_quiet, _, _) = r82_quiet_set_beside_waiting_messages(kind);
            without_quiet.kinds[0].1.fingerprints.quiet.clear();
            let room = serde_json::to_vec(&without_quiet).unwrap().len() + 256;
            let (answer, active, quiet) = r82_quiet_set_beside_waiting_messages(kind);
            assert!(
                serde_json::to_vec(&answer).unwrap().len() > room,
                "{kind}: the quiet set overflows"
            );
            let bytes = answer.bounded_bytes(room, None);
            assert!(bytes.len() <= room, "{kind}: {} > {room}", bytes.len());
            let page: Value = serde_json::from_slice(&bytes).unwrap();
            if page["kinds"][kind]["messagePageOnly"] == true {
                one_message_pages.push((kind, page["messages"].as_array().map(Vec::len), page["rows"].clone()));
                continue;
            }
            assert_eq!(
                page["messages"].as_array().map(Vec::len),
                Some(R82_MESSAGES),
                "{kind}: {page}"
            );
            assert_eq!(page["rows"].as_array().map(Vec::len), Some(1), "{kind}");
            assert_eq!(page["kinds"][kind]["partial"], true, "{kind}");
            let prints = page["kinds"][kind]["fingerprints"].as_object().unwrap();
            assert!(prints.contains_key(&active), "{kind}");
            assert!(quiet.iter().all(|key| !prints.contains_key(key)), "{kind}");
        }
        assert!(
            one_message_pages.is_empty(),
            "kinds whose droppable quiet set held the frame, sending one message and no rows: {one_message_pages:?}"
        );
    }

    const R83_FILES: usize = 200;
    const R83_TURNS: usize = 2;

    fn r83_burst(kind: &str) -> ScanAnswer {
        let mut fresh = BTreeMap::new();
        let mut messages = Vec::new();
        let mut rows = Vec::new();
        for file in 0..R83_FILES {
            let key = util::sha256_hex(format!("r83-{kind}-burst-{file}").as_bytes());
            let mut print = Print::plain(4096, 1_794_747_600_000, "h".repeat(64), "t".repeat(64));
            print.usage_clock = true;
            print.msg_through = Some(R83_TURNS as u64 * 100);
            print.msg_head = Some("h".repeat(64));
            fresh.insert(key.clone(), print);
            for turn in 0..R83_TURNS {
                messages.push(sample_message(
                    kind,
                    &key,
                    &format!("r83-{kind}-{file}-{turn}"),
                    1_794_747_600_000 + turn as i64,
                    Some(turn as u64 * 100),
                ));
            }
            rows.push(Row {
                kind: kind.to_owned(),
                filekey: key,
                model: "fixture-model".to_owned(),
                provider: None,
                hour: "2026-11-14 12:00".to_owned(),
                session: Some(format!("aac-session-v1:r83-{file}")),
                tokens: [20, 10, 0, 0],
                cost: 0.0,
                events: R83_TURNS as u64,
                stamped: false,
            });
        }
        let mut answer = make_answer(
            vec![(kind.to_owned(), empty_kind(fresh))],
            messages,
            false,
            json!({"kinds": {}}),
        );
        answer.rows = rows;
        answer
    }

    fn r1_burst_beside_settled(settled: usize) -> ScanAnswer {
        let mut answer = r83_burst("codex");
        let data = &mut answer.kinds[0].1;
        data.fingerprints.settled = SettledWire::Packed(
            (0..settled)
                .map(|index| {
                    let key = CompactHash::from_text(&util::sha256_hex(format!("r1-settled-{index}").as_bytes()));
                    (key, 7)
                })
                .collect(),
        );
        data.settled_packed = true;
        answer
    }

    #[test]
    fn a_burst_beside_many_settled_confirmations_pages_rows_and_messages() {
        let full = serde_json::to_vec(&r1_burst_beside_settled(4_000)).unwrap().len();
        let cap = full / 6;
        let bytes = r1_burst_beside_settled(4_000).bounded_bytes(cap, None);
        assert!(bytes.len() <= cap, "{} > {cap}", bytes.len());
        let page: Value = serde_json::from_slice(&bytes).unwrap();
        let codex = &page["kinds"]["codex"];
        let prints = codex["fingerprints"].as_object().unwrap();
        let rows = page["rows"].as_array().unwrap();
        let messages = page["messages"].as_array().unwrap();
        println!(
            "burst beside 4000 confirmations: full {full} cap {cap} page {} prints {} rows {} messages {}",
            bytes.len(),
            prints.len(),
            rows.len(),
            messages.len()
        );
        assert_ne!(codex["messagePageOnly"], true, "one message and no rows: {page}");
        assert!(
            rows.len() > 1 && messages.len() > 1,
            "{} rows, {} messages",
            rows.len(),
            messages.len()
        );
        assert_eq!(codex["partial"], true);
        for row in rows {
            assert!(prints.contains_key(row["f"].as_str().unwrap()), "{row}");
        }
        for message in messages {
            assert!(prints.contains_key(message["f"].as_str().unwrap()), "{message}");
        }
    }

    #[test]
    fn confirmations_are_shed_for_a_page_but_never_from_a_whole_cursor_snapshot() {
        for (snapshot, shed) in [(None, true), (Some("whole"), false)] {
            let mut answer = r1_burst_beside_settled(40);
            answer.kinds[0].1.cursor_snapshot = snapshot;
            answer.kinds[0].1.fingerprints.quiet.push("q".repeat(64));
            assert_eq!(answer.shed_confirmations(0), shed, "{snapshot:?}");
            let data = &answer.kinds[0].1;
            assert_eq!(data.fingerprints.settled.is_empty(), shed, "{snapshot:?}");
            assert_eq!(data.fingerprints.quiet.is_empty(), shed, "{snapshot:?}");
        }
    }

    #[test]
    fn r83_a_burst_past_the_frame_pages_rows_and_messages_together() {
        for kind in ["codex", "omp"] {
            let mut rows_only = r83_burst(kind);
            rows_only.messages.clear();
            let rows_only = serde_json::to_vec(&rows_only).unwrap().len();
            let cap = rows_only / 4;
            let bytes = r83_burst(kind).bounded_bytes(cap, None);
            assert!(bytes.len() <= cap, "{kind}: {} > {cap}", bytes.len());
            let page: Value = serde_json::from_slice(&bytes).unwrap();
            assert_ne!(
                page["kinds"][kind]["messagePageOnly"], true,
                "{kind}: one message and no rows: {page}"
            );
            let prints = page["kinds"][kind]["fingerprints"].as_object().unwrap();
            let rows = page["rows"].as_array().unwrap();
            let messages = page["messages"].as_array().unwrap();
            assert!(prints.len() > 1, "{kind}: {} prints", prints.len());
            assert!(prints.len() < R83_FILES, "{kind}: the page holds every file");
            assert_eq!(rows.len(), prints.len(), "{kind}: one row per kept file");
            assert_eq!(page["kinds"][kind]["partial"], true, "{kind}");
            assert_eq!(page["truncated"], true, "{kind}");
            for row in rows {
                assert!(prints.contains_key(row["f"].as_str().unwrap()), "{kind}: {row}");
            }
            for message in messages {
                assert!(prints.contains_key(message["f"].as_str().unwrap()), "{kind}: {message}");
            }
            let mut delivered: HashMap<&str, usize> = HashMap::new();
            for message in messages {
                *delivered.entry(message["f"].as_str().unwrap()).or_default() += 1;
            }
            for (key, print) in prints {
                let sent = delivered.get(key.as_str()).copied().unwrap_or(0);
                let through = print["msgThrough"].as_u64();
                if sent == R83_TURNS {
                    assert_eq!(through, Some(R83_TURNS as u64 * 100), "{kind}: {key} {print}");
                } else {
                    assert_eq!(
                        through,
                        Some(sent as u64 * 100),
                        "{kind}: {key} rewound to its last sent turn: {print}"
                    );
                }
            }
            assert!(
                messages.len() >= prints.len(),
                "{kind}: {} messages for {} files",
                messages.len(),
                prints.len()
            );
        }
    }

    #[test]
    fn r83_a_burst_that_fits_the_frame_goes_out_whole() {
        for kind in ["codex", "omp"] {
            let whole = serde_json::to_vec(&r83_burst(kind)).unwrap();
            let bytes = r83_burst(kind).bounded_bytes(whole.len(), None);
            assert_eq!(bytes, whole, "{kind}");
            let page: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(page["rows"].as_array().unwrap().len(), R83_FILES, "{kind}");
            assert_eq!(
                page["messages"].as_array().unwrap().len(),
                R83_FILES * R83_TURNS,
                "{kind}"
            );
        }
    }

    #[test]
    fn r82_a_quiet_set_that_fits_beside_the_messages_stays_for_every_kind() {
        for kind in [crate::read::grok::KIND, "omp", "codex"] {
            let (answer, active, quiet) = r82_quiet_set_beside_waiting_messages(kind);
            let whole = serde_json::to_vec(&answer).unwrap();
            let bytes = answer.bounded_bytes(whole.len(), None);
            assert_eq!(bytes, whole, "{kind}");
            let page: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(page["messages"].as_array().map(Vec::len), Some(R82_MESSAGES), "{kind}");
            assert_ne!(page["kinds"][kind]["partial"], true, "{kind}");
            let prints = page["kinds"][kind]["fingerprints"].as_object().unwrap();
            assert!(prints.contains_key(&active), "{kind}");
            assert!(
                quiet.iter().all(|key| prints[key] == json!({"settledConfirmed": true})),
                "{kind}"
            );
        }
    }

    #[test]
    fn r75_h1_antigravity_lookback_cut_does_not_jump_to_prior_mark() {
        let storekey = util::sha256_hex(b"r75-agy-lookback-cut");
        let prior_mark = 1_794_747_600_000u64;
        let t1 = prior_mark - 1_200_000;
        let t2 = prior_mark - 600_000;

        let mut print = Print::plain(512, prior_mark as i64, "h".repeat(64), "t".repeat(64));
        print.usage_clock = true;
        print.newest_usage_ms = Some(prior_mark as i64);
        print.msg_through = Some(prior_mark);
        print.msg_head = Some("store".to_string());

        let mut kind = empty_kind(BTreeMap::from([(storekey.clone(), print)]));
        kind.prior_msg_state.insert(
            storekey.clone(),
            MsgState {
                msg_through: Some(prior_mark),
                msg_head: Some("store".to_string()),
                ..MsgState::default()
            },
        );

        let m1 = sample_message("antigravity", &storekey, "agy-late-1", t1 as i64, Some(t1));
        let m2 = sample_message("antigravity", &storekey, "agy-late-2", t2 as i64, Some(t2));
        let mut measure = make_answer(
            vec![("antigravity".to_string(), kind)],
            vec![m1.clone(), m2.clone()],
            false,
            json!({"kinds": {}}),
        );
        measure.messages_wanted = false;
        let base_len = serde_json::to_vec(&measure).unwrap().len();
        measure.messages_wanted = true;
        let msg_len = json_size(&MessageWire(&m1));
        let cap = base_len + b",\"messages\":[],\"messagesCut\":true".len() + msg_len + 16;

        let bytes = measure.bounded_bytes(cap, None);
        assert!(bytes.len() <= cap, "{} > {cap}", bytes.len());
        let page: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(page["messagesCut"], true, "{page}");
        assert_eq!(page["messages"].as_array().unwrap().len(), 1, "{page}");
        let fp = &page["kinds"]["antigravity"]["fingerprints"][&storekey];
        let next_mark = fp["msgThrough"].as_u64().expect("msgThrough");
        assert!(
            next_mark > t1 && next_mark <= t2 && next_mark < prior_mark,
            "expected t1 < next_mark <= t2 < prior_mark, got {next_mark} (t1={t1}, t2={t2}, prior={prior_mark}): {fp}"
        );
        assert!(fp.get("msgHead").is_none(), "expected null msgHead: {fp}");
    }

    #[test]
    fn r75_h1_antigravity_same_ms_lookback_cut_keeps_mark_without_skipping() {
        let storekey = util::sha256_hex(b"r75-agy-same-ms-lookback-cut");
        let prior_mark = 1_794_747_600_000u64;
        let t1 = prior_mark - 1_200_000;

        let mut print = Print::plain(512, prior_mark as i64, "h".repeat(64), "t".repeat(64));
        print.usage_clock = true;
        print.newest_usage_ms = Some(prior_mark as i64);
        print.msg_through = Some(prior_mark);
        print.msg_head = Some("store".to_string());

        let mut kind = empty_kind(BTreeMap::from([(storekey.clone(), print)]));
        kind.prior_msg_state.insert(
            storekey.clone(),
            MsgState {
                msg_through: Some(prior_mark),
                msg_head: Some("store".to_string()),
                ..MsgState::default()
            },
        );

        let m1 = sample_message("antigravity", &storekey, "agy-same-1", t1 as i64, Some(t1));
        let m2 = sample_message("antigravity", &storekey, "agy-same-2", t1 as i64, Some(t1));
        let mut measure = make_answer(
            vec![("antigravity".to_string(), kind)],
            vec![m1.clone(), m2],
            false,
            json!({"kinds": {}}),
        );
        measure.messages_wanted = false;
        let base_len = serde_json::to_vec(&measure).unwrap().len();
        measure.messages_wanted = true;
        let cap = base_len + b",\"messages\":[],\"messagesCut\":true".len() + json_size(&MessageWire(&m1)) + 16;

        let bytes = measure.bounded_bytes(cap, None);
        let page: Value = serde_json::from_slice(&bytes).unwrap();
        let fp = &page["kinds"]["antigravity"]["fingerprints"][&storekey];
        assert_eq!(fp["msgThrough"].as_u64(), Some(t1), "{fp}");
        assert!(fp.get("msgHead").is_none(), "{fp}");
    }

    #[test]
    fn r75_m3_bounded_bytes_quiet_strip_preserves_collector_messages_cut() {
        let active_key = util::sha256_hex(b"r75-m3-active");
        let build = |messages_cut: bool| {
            let mut fresh = BTreeMap::new();
            let mut quiet = HashSet::new();
            for i in 0..8usize {
                let key = util::sha256_hex(format!("r75-m3-quiet-{i}").as_bytes());
                let mut print = Print::plain(500, 1_794_747_600_000, "a".repeat(64), "b".repeat(64));
                print.usage_clock = true;
                print.newest_usage_ms = Some(1_794_747_600_000);
                print.msg_through = Some(500);
                print.msg_head = Some("c".repeat(64));
                fresh.insert(key.clone(), print);
                quiet.insert(key);
            }
            let mut active = Print::plain(600, 1_794_747_600_000, "d".repeat(64), "e".repeat(64));
            active.usage_clock = true;
            active.newest_usage_ms = Some(1_794_747_600_000);
            active.msg_through = Some(600);
            active.msg_head = None;
            fresh.insert(active_key.clone(), active);

            let mut kind = empty_kind(fresh);
            kind.prior_quiet = quiet;
            let msg = sample_message("claude", &active_key, "msg-1", 1_794_747_600_000, Some(100));
            make_answer(
                vec![("claude".to_string(), kind)],
                vec![msg],
                messages_cut,
                json!({"kinds": {}}),
            )
        };

        let mut base_measure = build(true);
        base_measure.messages_wanted = false;
        let base_len = serde_json::to_vec(&base_measure).unwrap().len();
        let cap = base_len - 10;

        let cut_bytes = build(true).bounded_bytes(cap, None);
        assert!(cut_bytes.len() <= cap, "{} > {cap}", cut_bytes.len());
        let cut_page: Value = serde_json::from_slice(&cut_bytes).unwrap();
        assert_eq!(cut_page["messages"].as_array().unwrap().len(), 1, "{cut_page}");
        assert_eq!(
            cut_page["messagesCut"], true,
            "collector messagesCut must survive quiet-print stripping (first branch): {cut_page}"
        );

        let uncut_bytes = build(false).bounded_bytes(cap, None);
        assert!(uncut_bytes.len() <= cap, "{} > {cap}", uncut_bytes.len());
        let uncut_page: Value = serde_json::from_slice(&uncut_bytes).unwrap();
        assert_eq!(uncut_page["messages"].as_array().unwrap().len(), 1, "{uncut_page}");
        assert!(
            uncut_page.get("messagesCut").is_none(),
            "uncut answer should not set messagesCut after quiet-print stripping: {uncut_page}"
        );
    }

    #[test]
    fn r75_m3_bounded_bytes_keep_one_quiet_strip_preserves_collector_messages_cut() {
        let active_key = util::sha256_hex(b"r75-m3-keep1-active");
        let t_base = 1_794_747_600_000u64;
        let build = |messages_cut: bool| {
            let mut fresh = BTreeMap::new();
            let mut quiet = HashSet::new();
            for i in 0..8usize {
                let key = util::sha256_hex(format!("r75-m3-keep1-quiet-{i}").as_bytes());
                let mut print = Print::plain(500, t_base as i64, "a".repeat(64), "b".repeat(64));
                print.usage_clock = true;
                print.newest_usage_ms = Some(t_base as i64);
                print.msg_through = Some(500);
                print.msg_head = Some("c".repeat(64));
                fresh.insert(key.clone(), print);
                quiet.insert(key);
            }
            let mut active = Print::plain(600, t_base as i64, String::new(), String::new());
            active.usage_clock = true;
            active.newest_usage_ms = Some(t_base as i64);
            active.msg_through = Some(t_base);
            active.msg_head = None;
            fresh.insert(active_key.clone(), active);

            let mut kind = empty_kind(fresh);
            kind.prior_quiet = quiet;
            kind.prior_msg_state.insert(
                active_key.clone(),
                MsgState {
                    msg_through: Some(t_base),
                    msg_head: Some("store".to_string()),
                    ..MsgState::default()
                },
            );
            let mut m1 = sample_message(
                "zcode",
                &active_key,
                "msg-1",
                (t_base - 60_000) as i64,
                Some(t_base - 60_000),
            );
            m1.zcode_rowid = Some(9_000_000_000_000_001);
            let mut m2 = sample_message(
                "zcode",
                &active_key,
                "msg-2",
                (t_base - 60_000) as i64,
                Some(t_base - 60_000),
            );
            m2.zcode_rowid = Some(9_000_000_000_000_002);
            make_answer(
                vec![("zcode".to_string(), kind)],
                vec![m1, m2],
                messages_cut,
                json!({"kinds": {}}),
            )
        };

        let mut base_measure = build(true);
        let first_msg = json_size(&MessageWire(&base_measure.messages[0]));
        base_measure.messages_wanted = false;
        let base_len = serde_json::to_vec(&base_measure).unwrap().len();
        let reserve = b",\"messages\":[],\"messagesCut\":true".len();
        let cap = base_len + reserve + first_msg;

        let cut_bytes = build(true).bounded_bytes(cap, None);
        assert!(cut_bytes.len() <= cap, "{} > {cap}", cut_bytes.len());
        let cut_page: Value = serde_json::from_slice(&cut_bytes).unwrap();
        assert_eq!(cut_page["messages"].as_array().unwrap().len(), 2, "{cut_page}");
        assert_eq!(
            cut_page["messagesCut"], true,
            "collector messagesCut must survive keep==1 quiet-print stripping: {cut_page}"
        );

        let uncut_bytes = build(false).bounded_bytes(cap, None);
        assert!(uncut_bytes.len() <= cap, "{} > {cap}", uncut_bytes.len());
        let uncut_page: Value = serde_json::from_slice(&uncut_bytes).unwrap();
        assert_eq!(uncut_page["messages"].as_array().unwrap().len(), 2, "{uncut_page}");
        assert!(
            uncut_page.get("messagesCut").is_none(),
            "uncut answer should not set messagesCut on keep==1 quiet-print stripping: {uncut_page}"
        );
    }

    #[test]
    fn r75_l1_same_saved_progress_rejects_dirty_to_store_and_keeps_codex_upgrade() {
        let dirty = MsgState {
            msg_through: Some(1_794_747_600_000),
            msg_head: Some("dirty".to_string()),
            ..MsgState::default()
        };
        let store = MsgState {
            msg_through: Some(1_794_747_600_000),
            msg_head: Some("store".to_string()),
            ..MsgState::default()
        };
        assert!(!dirty.same_saved_progress(&store));
        assert!(!store.same_saved_progress(&dirty));
        assert!(store.same_saved_progress(&store));

        let sha_a = MsgState {
            msg_through: Some(500),
            msg_head: Some("a".repeat(64)),
            ..MsgState::default()
        };
        let sha_b = MsgState {
            msg_through: Some(500),
            msg_head: Some("b".repeat(64)),
            ..MsgState::default()
        };
        assert!(!sha_a.same_saved_progress(&sha_b));

        let midstate = crate::read::fast_hash::DualXxh64::new().encode_midstate();
        let unbound_codex = MsgState {
            msg_through: Some(500),
            msg_head: Some(
                crate::util::CodexMessagePrefix::v2(500, "a".repeat(64), midstate.clone(), None, None).complete_head(),
            ),
            ..MsgState::default()
        };
        let bound_codex = MsgState {
            msg_through: Some(500),
            msg_head: Some(
                crate::util::CodexMessagePrefix::v2(500, "a".repeat(64), midstate, Some("f".repeat(64)), None)
                    .complete_head(),
            ),
            ..MsgState::default()
        };
        assert!(unbound_codex.same_saved_progress(&bound_codex));

        let prior_map = crate::prior::PriorKindMap::default();
        let prior_json = json!({
            "newestUsageMs": 1_794_747_600_000i64,
            "size": 500,
            "mtimeMs": 1_794_747_600_000i64,
            "walSize": 0,
            "walMtimeMs": 0,
            "sqliteMinDateMs": 0,
            "msgThrough": 1_794_747_600_000u64,
            "msgHead": "dirty",
        });
        let prior = PriorPrint::from_value(&prior_json).expect("prior");
        let mut clean_print = Print::plain(500, 1_794_747_600_000, String::new(), String::new());
        clean_print.wal_size = Some(0);
        clean_print.wal_mtime_ms = Some(0);
        clean_print.sqlite_min_date_ms = Some(0);
        clean_print.usage_clock = true;
        clean_print.newest_usage_ms = Some(1_794_747_600_000);
        clean_print.msg_through = Some(1_794_747_600_000);
        clean_print.msg_head = Some("store".to_string());
        assert!(
            !same_saved_print(&prior_map, &prior, &clean_print),
            "dirty-to-store msgHead clean must not be classified as prior_quiet"
        );
        let _ = prior_map.len();
    }
}

#[cfg(test)]
mod r76_scanner_tests {
    use super::*;

    fn cursor_kind(fresh: BTreeMap<String, Print>, replaced: Vec<String>) -> KindAnswer {
        KindAnswer {
            verified_grok_ownership: false,
            state: "ok",
            cursor_snapshot: Some("whole"),
            cursor_complete: true,
            fingerprints: KindFingerprintsWire {
                settled: SettledWire::Full(Vec::new()),
                quiet: Vec::new(),
                fresh,
                omit_confirmations: false,
            },
            prior_msg_state: HashMap::new(),
            prior_unchanged: HashSet::new(),
            prior_quiet: HashSet::new(),
            prior_resume: HashMap::new(),
            saved_prior: None,
            settled_packed: false,
            partial: false,
            message_recovery_deferred: false,
            read_failures: None,
            replaced_files: Some(replaced),
            compressed_unread: None,
            unfinished: None,
            wal_unread: false,
            unread_usage: false,
            estimated_clock: false,
            unreadable_records: None,
            unreadable_folders: None,
            optional_search_limited: false,
            unconfirmed_files: None,
            gone_without_note: Vec::new(),
            tombstones_without_note: Vec::new(),
            search_limit: None,
            unreadable: false,
            ledger: None,
        }
    }

    fn plain_print() -> Print {
        let mut print = Print::plain(4096, 1_794_747_600_000, "h".repeat(64), "t".repeat(64));
        print.usage_clock = true;
        print.newest_usage_ms = Some(1_794_747_600_000);
        print
    }

    fn hour_rows(filekey: &str, count: usize) -> Vec<Row> {
        (0..count)
            .map(|i| Row {
                kind: "cursor".to_string(),
                filekey: filekey.to_string(),
                model: format!("fixture-model-{i}"),
                provider: None,
                hour: format!("2026-11-03 {:02}:00", i % 24),
                session: None,
                tokens: [10, 5, 0, 0],
                cost: 0.0,
                events: 1,
                stamped: false,
            })
            .collect()
    }

    fn answer(kind: KindAnswer, rows: Vec<Row>) -> ScanAnswer {
        ScanAnswer {
            truncated: false,
            discovery_truncated: false,
            cuts: BTreeMap::new(),
            kinds: vec![("cursor".to_string(), kind)],
            rows,
            srows: Vec::new(),
            discovery: json!({"kinds": {}}),
            sessions: Map::new(),
            unanswered_mounts: 0,
            messages_wanted: false,
            messages: Vec::new(),
            messages_limit: None,
            messages_cut: false,
            agy_ledger: None,
            devin_cut_plan: None,
            grok_moves: Vec::new(),
            ledger_commits: Vec::new(),
            tombstones: false,
        }
    }

    fn replaced_names(page: &Value) -> Vec<String> {
        page["kinds"]["cursor"]["replacedFiles"]
            .as_array()
            .map(|files| {
                files
                    .iter()
                    .filter_map(|file| file.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    }

    #[test]
    fn r76_fresh_page_keeps_fell_out_cursor_file_out_of_replaced_files() {
        let first = util::sha256_hex(b"r76-seen1-first");
        let second = util::sha256_hex(b"r76-seen1-second");
        let fresh = BTreeMap::from([(first.clone(), plain_print()), (second.clone(), plain_print())]);
        let kind = cursor_kind(fresh, vec![first.clone(), second.clone()]);
        let mut rows = hour_rows(&first, 40);
        rows.extend(hour_rows(&second, 40));
        let cap = 4_096usize;
        let bytes = answer(kind, rows).bounded_bytes(cap, None);
        assert!(bytes.len() <= cap, "{} > {cap}", bytes.len());
        let page: Value = serde_json::from_slice(&bytes).unwrap();
        let fingerprints = page["kinds"]["cursor"]["fingerprints"]
            .as_object()
            .expect("fingerprints");
        assert_eq!(fingerprints.len(), 1, "{page}");
        let kept = fingerprints.keys().next().expect("kept file").clone();
        let fell_out = if kept == first { &second } else { &first };
        assert!(
            !replaced_names(&page).contains(fell_out),
            "fell-out file {fell_out} named for replacement: {page}"
        );
        assert!(
            page["kinds"]["cursor"].get("cursorSnapshot").is_none(),
            "truncated page claims a whole set: {page}"
        );
    }

    #[test]
    fn r79_claude_aggregate_page_only_replaces_the_print_it_delivers() {
        let first = util::sha256_hex(b"claude-page-first");
        let second = util::sha256_hex(b"claude-page-second");
        let retired = util::sha256_hex(b"claude-page-retired");
        let fresh = BTreeMap::from([(first.clone(), plain_print()), (second.clone(), plain_print())]);
        let mut kind = cursor_kind(fresh, vec![first.clone(), second.clone(), retired.clone()]);
        kind.cursor_snapshot = None;
        kind.cursor_complete = false;
        let mut rows = hour_rows(&first, 40);
        rows.extend(hour_rows(&second, 40));
        for row in &mut rows {
            row.kind = "claude".to_owned();
        }
        let mut full = answer(kind, rows);
        full.kinds[0].0 = "claude".to_owned();
        let cap = 2_048;
        let bytes = full.bounded_bytes(cap, None);
        assert!(bytes.len() <= cap);
        let page: Value = serde_json::from_slice(&bytes).expect("page");
        let kind = &page["kinds"]["claude"];
        let prints = kind["fingerprints"].as_object().expect("prints");
        assert_eq!(prints.len(), 1);
        let kept = prints.keys().next().expect("kept file");
        assert_eq!(
            kind["replacedFiles"],
            json!([kept, retired]),
            "the delivered print and the file that has no print of its own"
        );
        assert!(!page["rows"].as_array().expect("rows").is_empty());
    }

    #[test]
    fn r76_settled_cursor_file_that_falls_out_of_a_page_stays_out_of_replaced_files() {
        let active = util::sha256_hex(b"r76-seen1-active");
        let settled_keys: Vec<String> = (0..64)
            .map(|i| util::sha256_hex(format!("r76-seen1-settled-{i}").as_bytes()))
            .collect();
        let fresh = BTreeMap::from([(active.clone(), plain_print())]);
        let replaced = std::iter::once(active.clone())
            .chain(settled_keys.iter().cloned())
            .collect();
        let mut kind = cursor_kind(fresh, replaced);
        kind.fingerprints.settled = SettledWire::Full(
            settled_keys
                .iter()
                .map(|key| {
                    (
                        CompactHash::from_text(key),
                        1,
                        json!({
                            "size": 4096,
                            "mtimeMs": 1_794_747_600_000i64,
                            "head": "h".repeat(64),
                            "tail": "t".repeat(64),
                            "settledCheckedSlot": 1,
                            "pad": "x".repeat(4_000),
                        }),
                    )
                })
                .collect(),
        );
        let cap = 4_096usize;
        let bytes = answer(kind, hour_rows(&active, 40)).bounded_bytes(cap, None);
        assert!(bytes.len() <= cap, "{} > {cap}", bytes.len());
        let page: Value = serde_json::from_slice(&bytes).unwrap();
        let fingerprints = &page["kinds"]["cursor"]["fingerprints"];
        let fell_out: Vec<&String> = settled_keys
            .iter()
            .filter(|key| fingerprints.get(key.as_str()).is_none())
            .collect();
        assert!(!fell_out.is_empty(), "every settled file fit the page: {page}");
        let replaced = replaced_names(&page);
        assert!(
            fell_out.iter().all(|key| !replaced.contains(key)),
            "settled file fell out of the page and is still named for replacement: {page}"
        );
    }

    #[test]
    fn r76_empty_rows_page_stays_within_cap_when_prints_alone_exceed_it() {
        let only = util::sha256_hex(b"r76-seen2-only");
        let mut print = Print::plain(4096, 1_794_747_600_000, "h".repeat(6_000), "t".repeat(64));
        print.usage_clock = true;
        print.newest_usage_ms = Some(1_794_747_600_000);
        let kind = cursor_kind(BTreeMap::from([(only.clone(), print)]), vec![only]);
        let cap = 2_048usize;
        let bytes = answer(kind, Vec::new()).bounded_bytes(cap, None);
        assert!(bytes.len() <= cap, "{} > {cap}", bytes.len());
        let page: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(page["truncated"], true, "{page}");
        assert!(
            page["kinds"]["cursor"].get("cursorSnapshot").is_none(),
            "capped fallback claims a whole set: {page}"
        );
    }

    #[test]
    fn r76_lows2_a_rolled_back_quiet_drop_brings_the_cursor_mark_back() {
        let quiet = util::sha256_hex(b"r76-lows2-quiet");
        let active = util::sha256_hex(b"r76-lows2-active");
        let kind = cursor_kind(
            BTreeMap::from([(quiet.clone(), plain_print()), (active.clone(), plain_print())]),
            vec![active.clone()],
        );
        let mut page = answer(kind, hour_rows(&active, 3));
        page.kinds[0].1.prior_quiet = HashSet::from([quiet.clone()]);
        assert!(page.kinds[0].1.cursor_complete);
        let stashed = page.drop_prior_quiet().expect("the quiet print drops out of the page");
        assert!(
            !page.kinds[0].1.cursor_complete,
            "a dropped quiet set is not the whole set"
        );
        page.restore_prior_quiet(stashed);
        assert_eq!(page.kinds[0].1.cursor_snapshot, Some("whole"));
        assert!(
            page.kinds[0].1.cursor_complete,
            "the rollback must bring the mark back with the snapshot"
        );
    }

    #[test]
    fn r76_forward_drain_still_delivers_a_late_message_behind_the_floor() {
        use std::collections::BTreeSet;
        use std::time::{SystemTime, UNIX_EPOCH};

        let home = tempfile::tempdir().unwrap();
        let env = Env::from([
            ("HOME".into(), home.path().to_string_lossy().into_owned()),
            (
                "CCS_HOME".into(),
                home.path().join(".ccs").to_string_lossy().into_owned(),
            ),
            ("PATH".into(), String::new()),
        ]);
        let db = home.path().join(".zcode/cli/db/db.sqlite");
        std::fs::create_dir_all(db.parent().unwrap()).unwrap();
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE model_usage (session_id TEXT, model_id TEXT, provider_id TEXT,
              started_at INTEGER, input_tokens INTEGER, output_tokens INTEGER,
              cache_read_input_tokens INTEGER, cache_creation_input_tokens INTEGER);",
        )
        .unwrap();
        let insert = |session: &str, started_at: i64| {
            conn.execute(
                "INSERT INTO model_usage VALUES (?1, 'fixture-model', 'fixture-provider', ?2, 10, 1, 0, 0)",
                rusqlite::params![session, started_at],
            )
            .unwrap();
        };
        let key_of = |session: &str, ms: i64| {
            util::sha256_hex(
                format!("aac-msg-v1:zcode:z:{session}|{ms}|fixture-model|fixture-provider|[10, 1, 0, 0]|0").as_bytes(),
            )[..16]
                .to_string()
        };
        let scan = |prior: Option<&Value>, messages: bool| {
            let mut fingerprints = Map::new();
            if let Some(answer) = prior {
                fingerprints.insert("zcode".to_string(), answer["kinds"]["zcode"]["fingerprints"].clone());
            }
            let body = json!({
                "kinds": ["zcode"], "minDateMs": 0, "deadlineMs": 60000,
                "presence": false, "messages": messages, "fingerprints": fingerprints,
            });
            let ask = parse_request(body.to_string().as_bytes()).unwrap();
            scan_persistent(&ask, home.path(), &env)
        };
        let bounded = |prior: &Value, cap: usize| -> Value {
            let mut fingerprints = Map::new();
            fingerprints.insert("zcode".to_string(), prior["kinds"]["zcode"]["fingerprints"].clone());
            let body = json!({
                "kinds": ["zcode"], "minDateMs": 0, "deadlineMs": 60000,
                "presence": false, "messages": true, "fingerprints": fingerprints,
            });
            let ask = parse_request(body.to_string().as_bytes()).unwrap();
            serde_json::from_slice(&scan_persistent_bounded_bytes(ask, home.path(), &env, cap)).unwrap()
        };

        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64;
        let t_prior = (now / 3_600_000 - 4) * 3_600_000 + 30 * 60_000;
        insert("s-prior", t_prior);
        let initial = scan(None, true);
        assert_eq!(initial["messages"].as_array().map_or(0, Vec::len), 1, "{initial}");

        let backlog = [
            ("s-back-1", t_prior + 10 * 60_000),
            ("s-back-2", t_prior + 40 * 60_000),
            ("s-back-3", t_prior + 70 * 60_000),
            ("s-back-4", t_prior + 100 * 60_000),
        ];
        for (session, at) in backlog {
            insert(session, at);
        }
        let t_late = t_prior + 5 * 60_000;

        let full = scan(Some(&initial), true);
        let hours = scan(Some(&initial), false);
        let mut lo = serde_json::to_vec(&hours).unwrap().len();
        let mut hi = serde_json::to_vec(&full).unwrap().len();
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let got = bounded(&initial, mid)["messages"].as_array().map_or(0, Vec::len);
            if got < 1 {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let cap = lo;

        let mut prior = initial;
        let mut delivered: BTreeSet<String> = BTreeSet::new();
        let mut settled = false;
        for pass in 0..40 {
            let page = bounded(&prior, cap);
            let page_messages = page["messages"].as_array().cloned().unwrap_or_default();
            delivered.extend(
                page_messages
                    .iter()
                    .filter_map(|m| m["key"].as_str().map(str::to_owned)),
            );
            let cut = page["messagesCut"] == true;
            let empty = page_messages.is_empty();
            prior = page;
            if pass == 1 {
                insert("s-late", t_late);
            }
            if !cut && empty {
                settled = true;
                break;
            }
        }
        assert!(settled, "forward drain did not settle: {prior}");
        for (session, at) in backlog {
            assert!(
                delivered.contains(&key_of(session, at)),
                "missing {session}: {delivered:?}"
            );
        }
        assert!(
            delivered.contains(&key_of("s-late", t_late)),
            "late message behind the drain floor was never delivered: {delivered:?}"
        );
    }

    fn zcode_drain_fixture(home: &Path) -> rusqlite::Connection {
        let db = home.join(".zcode/cli/db/db.sqlite");
        std::fs::create_dir_all(db.parent().unwrap()).unwrap();
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE model_usage (session_id TEXT, model_id TEXT, provider_id TEXT,
              started_at INTEGER, input_tokens INTEGER, output_tokens INTEGER,
              cache_read_input_tokens INTEGER, cache_creation_input_tokens INTEGER);",
        )
        .unwrap();
        conn
    }

    fn zcode_drain_env(home: &Path) -> Env {
        Env::from([
            ("HOME".into(), home.to_string_lossy().into_owned()),
            ("CCS_HOME".into(), home.join(".ccs").to_string_lossy().into_owned()),
            ("PATH".into(), String::new()),
        ])
    }

    fn zcode_drain_key(session: &str, ms: i64) -> String {
        util::sha256_hex(
            format!("aac-msg-v1:zcode:z:{session}|{ms}|fixture-model|fixture-provider|[10, 1, 0, 0]|0").as_bytes(),
        )[..16]
            .to_string()
    }

    fn zcode_drain_page(home: &Path, env: &Env, prior: Option<&Value>, deadline_ms: u64, cap: Option<usize>) -> Value {
        let mut fingerprints = Map::new();
        if let Some(answer) = prior {
            fingerprints.insert("zcode".to_string(), answer["kinds"]["zcode"]["fingerprints"].clone());
        }
        let body = json!({
            "kinds": ["zcode"], "minDateMs": 0, "deadlineMs": deadline_ms,
            "presence": false, "messages": true, "fingerprints": fingerprints,
        });
        let ask = parse_request(body.to_string().as_bytes()).unwrap();
        match cap {
            Some(cap) => serde_json::from_slice(&scan_persistent_bounded_bytes(ask, home, env, cap)).unwrap(),
            None => scan_persistent(&ask, home, env),
        }
    }

    fn zcode_drain_print(page: &Value) -> &Value {
        page["kinds"]["zcode"]["fingerprints"]
            .as_object()
            .and_then(|prints| prints.values().next())
            .expect("one zcode print in the page")
    }

    fn zcode_drain_keys(page: &Value) -> Vec<String> {
        page["messages"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|message| message["key"].as_str().map(str::to_owned))
            .collect()
    }

    fn zcode_backlog_inserts(conn: &rusqlite::Connection, t_prior: i64, count: i64) {
        let batch = conn.unchecked_transaction().unwrap();
        for index in 1..=count {
            batch
                .execute(
                    "INSERT INTO model_usage VALUES (?1, 'fixture-model', 'fixture-provider', ?2, 10, 1, 0, 0)",
                    rusqlite::params!["s-back", t_prior + 10_000 * index],
                )
                .unwrap();
        }
        batch.commit().unwrap();
    }

    fn zcode_drain_to_late_key(
        home: &Path,
        env: &Env,
        first: Value,
        t_late: i64,
        cap: Option<usize>,
        conn: &rusqlite::Connection,
    ) -> (bool, usize, Option<usize>) {
        let mut delivered: HashSet<String> = zcode_drain_keys(&first).into_iter().collect();
        let mut prior = first;
        let mut pages = 1usize;
        let mut late_at = None;
        conn.execute(
            "INSERT INTO model_usage VALUES (?1, 'fixture-model', 'fixture-provider', ?2, 10, 1, 0, 0)",
            rusqlite::params!["s-late", t_late],
        )
        .unwrap();
        for _ in 0..12 {
            let page = zcode_drain_page(home, env, Some(&prior), 60_000, cap);
            pages += 1;
            let keys = zcode_drain_keys(&page);
            delivered.extend(keys.clone());
            let cut = page["messagesCut"] == true;
            let empty = keys.is_empty();
            if delivered.contains(&zcode_drain_key("s-late", t_late)) {
                late_at = Some(pages);
            }
            prior = page;
            if !cut && empty {
                break;
            }
        }
        (late_at.is_some(), pages, late_at)
    }

    #[test]
    fn r76_middle_count_cut_drain_delivers_a_late_message_behind_the_floor() {
        use std::time::{SystemTime, UNIX_EPOCH};

        const BACKLOG: i64 = 20_005;
        const CAP: usize = 8 * 1024 * 1024;
        let home = tempfile::tempdir().unwrap();
        let env = zcode_drain_env(home.path());
        let conn = zcode_drain_fixture(home.path());
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64;
        let t_prior = (now / 3_600_000 - 60) * 3_600_000;
        conn.execute(
            "INSERT INTO model_usage VALUES ('s-prior', 'fixture-model', 'fixture-provider', ?1, 10, 1, 0, 0)",
            rusqlite::params![t_prior],
        )
        .unwrap();
        let initial = zcode_drain_page(home.path(), &env, None, 60_000, None);
        assert_eq!(zcode_drain_keys(&initial).len(), 1, "{initial}");
        zcode_backlog_inserts(&conn, t_prior, BACKLOG);
        let first = zcode_drain_page(home.path(), &env, Some(&initial), 60_000, Some(CAP));
        let first_keys = zcode_drain_keys(&first);
        assert_eq!(
            first["messagesCut"],
            true,
            "the backlog did not cut: {}",
            first_keys.len()
        );
        assert_eq!(
            first_keys.len(),
            crate::collector::MAX_MESSAGES,
            "the count cap holds the page at 20,000"
        );
        assert_ne!(
            zcode_drain_print(&first)["msgHead"],
            "store",
            "a cut drain must not claim the store mark: {first}"
        );
        let floor = zcode_drain_print(&first)["msgThrough"]
            .as_i64()
            .expect("the floor advanced");
        let t_late = floor - 600_000;
        let (delivered, pages, late_at) = zcode_drain_to_late_key(home.path(), &env, first, t_late, Some(CAP), &conn);
        assert!(
            delivered,
            "late message behind the count-cut floor was never delivered after {pages} pages"
        );
        assert!(late_at.is_some(), "{late_at:?}");
    }

    #[test]
    fn r76_middle_deadline_drain_delivers_a_late_message_behind_the_floor() {
        use std::time::{SystemTime, UNIX_EPOCH};

        const BACKLOG: i64 = 2_048;
        const DEADLINE: Duration = Duration::from_millis(1);
        let _clock = crate::clock::VirtualClock::install();
        let home = tempfile::tempdir().unwrap();
        let env = zcode_drain_env(home.path());
        let conn = zcode_drain_fixture(home.path());
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64;
        let t_prior = (now / 3_600_000 - 60) * 3_600_000;
        conn.execute(
            "INSERT INTO model_usage VALUES ('s-prior', 'fixture-model', 'fixture-provider', ?1, 10, 1, 0, 0)",
            rusqlite::params![t_prior],
        )
        .unwrap();
        let initial = zcode_drain_page(home.path(), &env, None, 60_000, None);
        assert_eq!(zcode_drain_keys(&initial).len(), 1, "{initial}");
        zcode_backlog_inserts(&conn, t_prior, BACKLOG);
        let ask = json!({
            "kinds": ["zcode"], "minDateMs": 0, "messages": true,
            "fingerprints": {"zcode": initial["kinds"]["zcode"]["fingerprints"]},
        });
        let mut ask = parse_request(ask.to_string().as_bytes()).unwrap();
        ask.budget = DEADLINE.as_secs_f64();
        let first = scan_persistent(&ask, home.path(), &env);
        assert_eq!(first["truncated"], true);
        let sent = zcode_drain_keys(&first).len();
        assert!((1..BACKLOG as usize).contains(&sent), "deadline cut at {sent}");
        assert_ne!(
            zcode_drain_print(&first)["msgHead"],
            "store",
            "an expired scan must not claim the store mark: {first}"
        );
        let floor = zcode_drain_print(&first)["msgThrough"]
            .as_i64()
            .expect("the floor stayed");
        assert!(
            floor > t_prior + 600_000,
            "the expired pass sent nothing, so no floor moved: {first}"
        );
        let t_late = floor - 600_000;
        let (delivered, pages, _) = zcode_drain_to_late_key(home.path(), &env, first, t_late, None, &conn);
        assert!(
            delivered,
            "late message behind the deadline floor was never delivered after {pages} pages"
        );
    }

    #[test]
    fn r76_single_oversized_row_page_stays_within_cap() {
        let only = util::sha256_hex(b"r76-l2-only");
        let kind = cursor_kind(BTreeMap::from([(only.clone(), plain_print())]), vec![only.clone()]);
        let rows = vec![Row {
            kind: "cursor".to_string(),
            filekey: only,
            model: "m".repeat(6_000),
            provider: None,
            hour: "2026-11-03 03:00".to_string(),
            session: None,
            tokens: [10, 5, 0, 0],
            cost: 0.0,
            events: 1,
            stamped: false,
        }];
        let cap = 2_048usize;
        let bytes = answer(kind, rows).bounded_bytes(cap, None);
        assert!(bytes.len() <= cap, "{} > {cap}", bytes.len());
        let page: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(page["truncated"], true, "{page}");
    }
}

#[cfg(test)]
mod r77_wincodex_tests {
    use super::*;

    const AGENT_REPLY_CAP: usize = 8_389_532;
    const SLOT: u64 = 2_991_000;
    const SETTLED_BEFORE_MS: i64 = 1_795_000_000_000;

    fn hex(tag: &str, i: usize) -> String {
        util::sha256_hex(format!("r77-wincodex-{tag}-{i}").as_bytes())
    }

    fn quiet_print(i: usize) -> Print {
        let head = hex("head", i);
        let tail = hex("tail", i);
        let at = 1_796_000_000_000 + i as i64;
        let mut print = Print::plain(40_000 + i as u64, at, head.clone(), tail.clone());
        print.usage_clock = true;
        print.newest_usage_ms = Some(at);
        print.path_key = Some(hex("path", i));
        print.file_identity = Some(format!("{:x}:{:x}", 0x9a3f_u64, 0x10_000 + i));
        print.change_stamp = Some(134_000_000_000_000_000 + i as i128);
        print.msg_through = Some(40_000 + i as u64);
        print.msg_head = Some(hex("msg", i));
        print.append_state = Some(json!({
            "head": head,
            "tail": tail,
            "parser": {
                "model": "gpt-6.1-sol",
                "provider": "openai",
                "previous": [123_456.0, 7_890.0, 98_765.0, 0.0],
                "sessionDigest": &hex("session", i)[..16],
                "turnDigest": hex("turn", i),
                "cwdDigest": hex("cwd", i),
                "modelDigest": hex("model", i),
            },
        }));
        print
    }

    struct Inventory {
        prior: Map<String, Value>,
        fresh: Vec<(String, Print)>,
        settled: Vec<String>,
        rows: Vec<Row>,
    }

    impl Inventory {
        fn quiet(quiet: usize, settled: usize) -> Self {
            let mut prior = Map::new();
            let mut fresh = Vec::with_capacity(quiet);
            for i in 0..quiet {
                let key = hex("file", i);
                let print = quiet_print(i);
                prior.insert(key.clone(), serde_json::to_value(&print).expect("print json"));
                fresh.push((key, print));
            }
            let mut keys = Vec::with_capacity(settled);
            for j in 0..settled {
                let key = hex("settled", j);
                let mut print = quiet_print(1_000_000 + j);
                print.mtime_ms = SETTLED_BEFORE_MS - 1 - j as i64;
                print.newest_usage_ms = Some(print.mtime_ms);
                let mut saved = serde_json::to_value(&print).expect("settled json");
                saved["settledCheckedSlot"] = json!(SLOT - 1);
                prior.insert(key.clone(), saved);
                keys.push(key);
            }
            Self {
                prior,
                fresh,
                settled: keys,
                rows: Vec::new(),
            }
        }

        fn fresh_mut(&mut self, key: &str) -> &mut Print {
            &mut self.fresh.iter_mut().find(|(k, _)| k == key).expect("fresh key").1
        }

        fn answer(&self, packed: bool) -> ScanAnswer {
            let store = json!({"settledBefore": {"codex": SETTLED_BEFORE_MS}, "settledSlot": SLOT});
            let fingerprints = if packed {
                let mut store = store;
                store["settledPacked"] = json!({"codex": pack_settled(&self.prior).expect("pack prints")});
                json!({"_store": store})
            } else {
                json!({"_store": store, "codex": Value::Object(self.prior.clone())})
            };
            let wire = json!({
                "kinds": ["codex"],
                "minDateMs": 0,
                "messages": true,
                "cwd": false,
                "fingerprints": fingerprints,
            });
            let mut request = parse_request(wire.to_string().as_bytes()).expect("request");
            assert_eq!(request.prior.settled_packed_kinds.contains("codex"), packed);
            if !request.fingerprints.is_empty() {
                request.prior.overlay_map(&request.fingerprints);
            }
            let mut collector = Collector::with_message_prior(0, 90.0, std::mem::take(&mut request.prior), true);
            collector.messages_wanted = true;
            collector.fresh.entry("codex".to_owned()).or_default();
            for (key, print) in &self.fresh {
                collector
                    .pending
                    .entry("codex".to_owned())
                    .or_default()
                    .insert(key.clone(), print.clone());
                collector.confirm_file("codex", key);
            }
            for key in &self.settled {
                collector
                    .settled
                    .entry("codex".to_owned())
                    .or_default()
                    .insert(CompactHash::from_text(key), SLOT);
            }
            let home = tempfile::tempdir().expect("home");
            let (kind, discovered) = finalize_kind(
                &mut collector,
                "codex",
                "ok",
                true,
                false,
                packed,
                false,
                home.path(),
                &Env::new(),
                &[],
            );
            ScanAnswer {
                truncated: collector.truncated,
                discovery_truncated: collector.discovery_truncated,
                cuts: collector.cuts.clone(),
                kinds: vec![("codex".to_owned(), kind)],
                rows: self.rows.clone(),
                srows: Vec::new(),
                discovery: json!({"kinds": {"codex": discovered}}),
                sessions: Map::new(),
                unanswered_mounts: 0,
                messages_wanted: true,
                messages: Vec::new(),
                messages_limit: None,
                messages_cut: false,
                agy_ledger: None,
                devin_cut_plan: None,
                grok_moves: Vec::new(),
                ledger_commits: Vec::new(),
                tombstones: false,
            }
        }
    }

    fn compact_confirm() -> Value {
        json!({"settledConfirmed": true})
    }

    fn settled_confirm() -> Value {
        json!({"settledCheckedSlot": SLOT, "settledConfirmed": true})
    }

    #[test]
    fn r77_wincodex_quiet_inventory_over_the_reply_cap_completes() {
        let inventory = Inventory::quiet(10_054, 3_213);
        let uncapped = serde_json::to_vec(&inventory.answer(true)).expect("uncapped");
        assert!(
            uncapped.len() > AGENT_REPLY_CAP,
            "the quiet inventory must overflow the reply cap: {}",
            uncapped.len()
        );
        let first = inventory.answer(true).bounded_bytes(AGENT_REPLY_CAP, None);
        let second = inventory.answer(true).bounded_bytes(AGENT_REPLY_CAP, None);
        assert!(first.len() <= AGENT_REPLY_CAP, "{} > {AGENT_REPLY_CAP}", first.len());
        let page: Value = serde_json::from_slice(&first).expect("page");
        let codex = &page["kinds"]["codex"];
        let prints = codex["fingerprints"].as_object().expect("prints");
        assert_ne!(
            codex["partial"],
            true,
            "the quiet inventory came back partial with {} of {} prints",
            prints.len(),
            10_054 + 3_213
        );
        assert_eq!(page["truncated"], false);
        assert_eq!(codex["state"], "ok");
        assert_eq!(codex["settledPacked"], true);
        assert!(page["discovery"]["kinds"]["codex"].is_object(), "discovery kept");
        assert_eq!(page["rows"], json!([]));
        assert_eq!(page["messages"], json!([]));
        assert_eq!(prints.len(), 10_054 + 3_213);
        for (key, _) in &inventory.fresh {
            assert_eq!(prints[key], compact_confirm(), "quiet {key}");
        }
        for key in &inventory.settled {
            assert_eq!(prints[key], settled_confirm(), "settled {key}");
        }
        assert_eq!(first, second, "the next quiet pass answers the same way");
    }

    #[test]
    fn r77_wincodex_changed_files_keep_their_full_prints_beside_compact_confirms() {
        let mut inventory = Inventory::quiet(300, 20);
        let key = |i: usize| hex("file", i);
        inventory.fresh_mut(&key(0)).size += 100;
        inventory.fresh_mut(&key(0)).mtime_ms += 1;
        inventory.fresh_mut(&key(1)).change_stamp = None;
        *inventory.fresh_mut(&key(2)).change_stamp.as_mut().expect("stamp") += 1;
        inventory.fresh_mut(&key(3)).append_state.as_mut().expect("append")["parser"]["previous"][0] = json!(123_999.0);
        *inventory.fresh_mut(&key(4)).msg_through.as_mut().expect("cursor") += 50;
        inventory.fresh_mut(&key(5)).msg_head = Some(hex("upgraded-msg", 5));
        inventory.rows.push(Row {
            kind: "codex".to_owned(),
            filekey: key(6),
            model: "gpt-6.1-sol".to_owned(),
            provider: Some("openai".to_owned()),
            hour: "2026-12-01 10:00".to_owned(),
            session: None,
            tokens: [1, 0, 0, 0],
            cost: 0.0,
            events: 1,
            stamped: false,
        });
        let through = ReadProgress {
            through: Some(40_007),
            ..ReadProgress::default()
        };
        inventory.fresh_mut(&key(7)).progress = Some(through);
        let resumed = serde_json::to_value(inventory.fresh_mut(&key(7)).clone()).expect("resumed");
        inventory.prior.insert(key(7), resumed);
        inventory.prior[&key(8)]["settledCheckedSlot"] = json!(SLOT - 5);
        inventory.fresh_mut(&key(9)).estimated_clock = Some(true);
        let changed: Vec<String> = (0..10).map(key).collect();

        let uncapped = serde_json::to_vec(&inventory.answer(true)).expect("uncapped");
        let cap = uncapped.len() - 1;
        let bytes = inventory.answer(true).bounded_bytes(cap, None);
        assert!(bytes.len() <= cap, "{} > {cap}", bytes.len());
        let page: Value = serde_json::from_slice(&bytes).expect("page");
        let whole: Value = serde_json::from_slice(&uncapped).expect("uncapped page");
        let codex = &page["kinds"]["codex"];
        assert_eq!(codex["partial"], whole["kinds"]["codex"]["partial"]);
        assert_eq!(codex["unfinishedCount"], 1, "only the resumed file is unfinished");
        assert_eq!(page["truncated"], false);
        let prints = codex["fingerprints"].as_object().expect("prints");
        assert_eq!(prints.len(), 320);
        let whole_prints = &whole["kinds"]["codex"]["fingerprints"];
        for (key, _) in &inventory.fresh {
            if changed.contains(key) {
                assert!(
                    prints[key]["size"].is_u64(),
                    "a changed or active file keeps its full print: {key}"
                );
                assert_eq!(prints[key], whole_prints[key], "{key}");
            } else {
                assert_eq!(prints[key], compact_confirm(), "quiet {key}");
            }
        }
        for key in &inventory.settled {
            assert_eq!(prints[key], settled_confirm());
        }
        assert_eq!(page["rows"].as_array().map(Vec::len), Some(1));
    }

    #[test]
    fn r77_wincodex_an_unpacked_request_keeps_the_full_print_wire() {
        let inventory = Inventory::quiet(300, 0);
        let uncapped = serde_json::to_vec(&inventory.answer(false)).expect("uncapped");
        let bytes = inventory.answer(false).bounded_bytes(uncapped.len() - 1, None);
        let page: Value = serde_json::from_slice(&bytes).expect("page");
        let prints = page["kinds"]["codex"]["fingerprints"].as_object().expect("prints");
        assert!(!prints.is_empty());
        for (key, print) in &inventory.fresh {
            if let Some(sent) = prints.get(key) {
                assert_eq!(sent, &serde_json::to_value(print).expect("full"), "{key}");
            }
        }
    }

    const UNDER_CAP_REPLY_SHA256: &str = "dafa1d33ed1559e8b598f52dbefd600412401e323416fcb8352ffbe745d28d2b";
    const OVER_CAP_REPLY_SHA256: &str = "d3c8b6fee04c57ee86497b1195f5ec3529f458c46e0f4b946b53ed00317b08c6";

    fn reply_sha256(bytes: &[u8]) -> String {
        let text = std::str::from_utf8(bytes).expect("reply text");
        let reader = format!("\"reader\":{}", version_json());
        assert_eq!(text.matches(&reader).count(), 1, "the reply names its reader once");
        util::sha256_hex(text.replace(&reader, "\"reader\":{}").as_bytes())
    }

    #[test]
    fn r77_codexscan_a_packed_reply_rebuilds_saved_prints_only_over_the_cap() {
        let inventory = Inventory::quiet(50, 5);
        let uncapped = serde_json::to_vec(&inventory.answer(true)).expect("uncapped");

        let before = crate::prior::saved_print_rebuilds();
        let under = inventory.answer(true).bounded_bytes(uncapped.len(), None);
        let under_rebuilds = crate::prior::saved_print_rebuilds() - before;

        let before = crate::prior::saved_print_rebuilds();
        let over = inventory.answer(true).bounded_bytes(uncapped.len() - 1, None);
        let over_rebuilds = crate::prior::saved_print_rebuilds() - before;

        assert_eq!(under, uncapped, "a reply under the cap is the uncapped reply");
        assert!(over.len() < uncapped.len());
        assert_eq!(
            [reply_sha256(&under).as_str(), reply_sha256(&over).as_str()],
            [UNDER_CAP_REPLY_SHA256, OVER_CAP_REPLY_SHA256],
            "the under-cap and over-cap replies keep the bytes release 77 stack 10 sent"
        );
        assert_eq!(
            over_rebuilds, 50,
            "an over-cap reply rebuilds each confirmed print once"
        );
        assert_eq!(under_rebuilds, 0, "a reply under the cap rebuilds no saved print");
    }

    #[test]
    fn r77_codexscan_a_kept_session_print_confirms_compactly_once_saved() {
        let mut inventory = Inventory::quiet(60, 0);
        let key = hex("file", 0);
        let live = serde_json::to_value(inventory.fresh_mut(&key).clone()).expect("live print");
        let kept = inventory.fresh_mut(&key);
        kept.path_key = None;
        kept.change_stamp = None;
        kept.append_state = None;
        kept.session_rebound = true;
        let marked = serde_json::to_value(kept.clone()).expect("kept print");
        assert_eq!(marked["sessionRebound"], true);
        for binding in ["pathKey", "changeStamp", "appendState"] {
            assert!(
                live.get(binding).is_some() && marked.get(binding).is_none(),
                "{binding}"
            );
        }

        let first = serde_json::to_vec(&inventory.answer(true)).expect("uncapped");
        let over = inventory.answer(true).bounded_bytes(first.len() - 1, None);
        let page: Value = serde_json::from_slice(&over).expect("page");
        assert_eq!(
            page["kinds"]["codex"]["fingerprints"][&key], marked,
            "the pass that first keeps a session sends its print in full"
        );

        inventory.prior.insert(key.clone(), marked.clone());
        let saved = serde_json::to_vec(&inventory.answer(true)).expect("uncapped");
        let whole: Value = serde_json::from_slice(&saved).expect("whole");
        assert_eq!(whole["kinds"]["codex"]["fingerprints"][&key], marked);
        let over = inventory.answer(true).bounded_bytes(saved.len() - 1, None);
        let page: Value = serde_json::from_slice(&over).expect("page");
        assert_eq!(
            page["kinds"]["codex"]["fingerprints"][&key],
            compact_confirm(),
            "a kept session that is already saved confirms compactly over the cap"
        );
    }

    #[test]
    fn r77_wincodex_a_reply_under_the_cap_keeps_every_full_print() {
        let inventory = Inventory::quiet(50, 5);
        let uncapped = serde_json::to_vec(&inventory.answer(true)).expect("uncapped");
        let bytes = inventory.answer(true).bounded_bytes(uncapped.len(), None);
        assert_eq!(bytes, uncapped);
        let page: Value = serde_json::from_slice(&bytes).expect("page");
        let prints = page["kinds"]["codex"]["fingerprints"].as_object().expect("prints");
        for (key, print) in &inventory.fresh {
            assert_eq!(prints[key], serde_json::to_value(print).expect("full"), "{key}");
        }
    }
}

#[cfg(test)]
mod grok_atomic_tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn streamed_grok_atomic_has_one_complete_size_bounded_frame() {
        let content = br#"{"rows":[17]}"#;
        let packed = pack_grok_atomic(content, 1_000).expect("pack the test reply");
        let reply: Value = serde_json::from_slice(&packed).expect("packed reply object");
        let encoded = reply["grokAtomic"].as_str().expect("packed Grok frame");
        assert_eq!(read_grok_atomic::<Value>(encoded), Some(json!({"rows": [17]})));

        let compressed = STANDARD_NO_PAD.decode(encoded).unwrap();
        let mut concatenated = compressed.clone();
        concatenated.extend_from_slice(&compressed);
        assert!(read_grok_atomic::<Value>(&STANDARD_NO_PAD.encode(concatenated)).is_none());
        assert!(read_grok_atomic::<Value>(&STANDARD_NO_PAD.encode(&compressed[..compressed.len() - 1])).is_none());

        let size = MAX_GROK_ATOMIC_BYTES as u64 + 1;
        let mut encoder = zstd::stream::write::Encoder::new(Vec::new(), 1).unwrap();
        encoder.set_pledged_src_size(Some(size)).unwrap();
        std::io::copy(&mut std::io::repeat(b' ').take(size), &mut encoder).unwrap();
        assert!(read_grok_atomic::<Value>(&STANDARD_NO_PAD.encode(encoder.finish().unwrap())).is_none());
    }
}

#[cfg(test)]
mod g2_invariant_and_picker_tests {
    use super::*;
    use crate::collector::ReplaceReason;

    #[test]
    fn print_internal_flags_never_serialize_to_json_or_wire() {
        let mut print = Print::plain(128, 1_790_000_000_000, "h".into(), "t".into());
        print.evidence_only = true;
        print.saw_in_window_evidence = true;
        print.read_evidence = true;
        for encoded in [
            print.to_json().to_string(),
            serde_json::to_value(&print).unwrap().to_string(),
            serde_json::to_string(&print).unwrap(),
        ] {
            for forbidden in [
                "evidence_only",
                "evidenceOnly",
                "saw_in_window_evidence",
                "sawInWindowEvidence",
                "read_evidence",
                "readEvidence",
            ] {
                assert!(!encoded.contains(forbidden), "leaked {forbidden} in {encoded}");
            }
        }

        let home = tempfile::tempdir().unwrap();
        let env = Env::from([
            ("HOME".into(), home.path().to_string_lossy().into_owned()),
            (
                "CCS_HOME".into(),
                home.path().join(".ccs").to_string_lossy().into_owned(),
            ),
            ("PATH".into(), String::new()),
        ]);
        let sessions = home.path().join(".omp/agent/sessions/p");
        std::fs::create_dir_all(&sessions).unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        let at = ((now - 3_600_000) / 3_600_000) * 3_600_000;
        let line = json!({
            "type": "message",
            "id": "m-1",
            "timestamp": at,
            "message": {
                "role": "assistant",
                "model": "fixture-model",
                "usage": {"input": 50, "output": 5, "cacheRead": 0, "cacheWrite": 0}
            }
        })
        .to_string()
            + "\n";
        std::fs::write(sessions.join("2026-12-20T10-00-00_a.jsonl"), line).unwrap();
        let req_462 = parse_request(
            json!({"kinds":["omp"], "minDateMs": now - 31 * 86_400_000, "messages": false, "cwd": false})
                .to_string()
                .as_bytes(),
        )
        .unwrap();
        let first: Value = serde_json::from_slice(&scan_owned_bytes(req_462, home.path(), &env)).unwrap();
        let req_bf = parse_request(
            json!({
                "kinds": ["omp"],
                "minDateMs": now - 31 * 86_400_000,
                "messages": false,
                "cwd": false,
                "fingerprints": {"omp": first["kinds"]["omp"]["fingerprints"]}
            })
            .to_string()
            .as_bytes(),
        )
        .unwrap();
        let raw = String::from_utf8(scan_persistent_owned_bytes(req_bf, home.path(), &env)).unwrap();
        for forbidden in [
            "evidence_only",
            "evidenceOnly",
            "saw_in_window_evidence",
            "read_evidence",
        ] {
            assert!(!raw.contains(forbidden), "leaked {forbidden} in scan answer");
        }
    }

    #[test]
    fn a_withheld_tool_is_listed_as_partial_and_names_no_replaced_files() {
        for (kind, snapshot) in [("claude", None), ("grok", None), ("cursor", Some("whole"))] {
            let mut collector = Collector::new(1_000, 60.0, Map::new());
            collector.cursor_snapshot = snapshot;
            collector.force_replaced_for_test(kind, &"a".repeat(64), ReplaceReason::Moved);
            let list = |collector: &Collector| list_kind(collector, kind, "ok", true, false, false);
            let whole = list(&collector);
            assert!(whole.whole && !whole.partial, "{kind}");
            assert_eq!(whole.cursor_snapshot, snapshot, "{kind}");
            assert_eq!(whole.replaced_files.is_some(), snapshot.is_none(), "{kind}");
            collector.withhold_kind(kind);
            let withheld = list(&collector);
            assert!(!withheld.whole && withheld.partial, "{kind}");
            assert_eq!(withheld.cursor_snapshot, None, "{kind}");
            assert_eq!(withheld.replaced_files, None, "{kind}");
        }
    }

    #[test]
    fn broken_reader_replaced_without_content_is_disclosed_as_read_failure() {
        let home = tempfile::tempdir().unwrap();
        let env = Env::default();
        let key_empty_content = "a".repeat(64);
        let key_false_empty = "b".repeat(64);
        let key_evidence_only = "c".repeat(64);

        let mut collector = Collector::new(1_000, 60.0, Map::new());
        let mut p1 = Print::plain(100, 2_000, "h1".into(), "t1".into());
        p1.usage_clock = true;
        collector
            .fresh
            .entry("codex".into())
            .or_default()
            .insert(key_empty_content.clone(), p1);
        collector.mark_replaced("codex", &key_empty_content, ReplaceReason::Content);

        let mut p2 = Print::plain(100, 2_000, "h2".into(), "t2".into());
        p2.usage_clock = true;
        p2.saw_in_window_evidence = true;
        collector
            .fresh
            .entry("codex".into())
            .or_default()
            .insert(key_false_empty.clone(), p2);
        collector.mark_replaced("codex", &key_false_empty, ReplaceReason::Empty);

        let mut p3 = Print::plain(100, 2_000, "h3".into(), "t3".into());
        p3.evidence_only = true;
        collector
            .fresh
            .entry("codex".into())
            .or_default()
            .insert(key_evidence_only.clone(), p3);
        collector.force_replaced_for_test("codex", &key_evidence_only, ReplaceReason::Moved);

        collector.finalize_replaced_files("codex");
        let (answer, _) = finalize_kind(
            &mut collector,
            "codex",
            "ok",
            true,
            false,
            false,
            false,
            home.path(),
            &env,
            &[],
        );
        assert!(answer.partial, "broken replaced entry must mark answer partial");
        assert_eq!(answer.read_failures, Some(3));
        assert!(answer.replaced_files.is_none());
        assert!(answer.fingerprints.fresh.is_empty());
    }

    #[test]
    fn normal_pass_never_triggers_replaced_invariant_failure() {
        let home = tempfile::tempdir().unwrap();
        let env = Env::default();
        let key_content = "1".repeat(64);
        let key_empty = "2".repeat(64);
        let key_moved = "3".repeat(64);

        let mut collector = Collector::new(1_000, 60.0, Map::new());
        let p1 = Print::plain(100, 2_000, "h1".into(), "t1".into());
        let p2 = Print::plain(50, 2_000, "h2".into(), "t2".into());
        let p3 = Print::plain(50, 2_000, "h3".into(), "t3".into());
        collector
            .fresh
            .entry("codex".into())
            .or_default()
            .insert(key_content.clone(), p1);
        collector
            .fresh
            .entry("codex".into())
            .or_default()
            .insert(key_empty.clone(), p2);
        collector
            .fresh
            .entry("codex".into())
            .or_default()
            .insert(key_moved.clone(), p3);
        collector.add(
            "codex",
            &key_content,
            "gpt-6.1-sol",
            None,
            "2026-12-20 10:00",
            [10, 1, 0, 0],
            0.0,
        );
        collector.mark_replaced("codex", &key_content, ReplaceReason::Content);
        collector.mark_replaced("codex", &key_empty, ReplaceReason::Empty);
        collector.mark_replaced("codex", &key_moved, ReplaceReason::Moved);

        collector.finalize_replaced_files("codex");
        let (answer, _) = finalize_kind(
            &mut collector,
            "codex",
            "ok",
            true,
            false,
            false,
            false,
            home.path(),
            &env,
            &[],
        );
        assert!(!answer.partial);
        assert_eq!(answer.read_failures, None);
        assert_eq!(answer.replaced_files, Some(vec![key_content, key_empty, key_moved]));
    }

    #[test]
    fn cut_during_backfill_never_leaks_evidence_only_to_later_kind() {
        let home = tempfile::tempdir().unwrap();
        let env = Env::from([
            ("HOME".into(), home.path().to_string_lossy().into_owned()),
            (
                "CCS_HOME".into(),
                home.path().join(".ccs").to_string_lossy().into_owned(),
            ),
            ("PATH".into(), String::new()),
        ]);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        let at = ((now - 3_600_000) / 3_600_000) * 3_600_000;
        let omp_dir = home.path().join(".omp/agent/sessions/p");
        std::fs::create_dir_all(&omp_dir).unwrap();
        let mut omp_body = String::new();
        for i in 0..8 {
            omp_body.push_str(
                &json!({
                    "type": "message",
                    "id": format!("o-{i}"),
                    "timestamp": at + i * 1000,
                    "message": {
                        "role": "assistant",
                        "model": "fixture-model",
                        "usage": {"input": 10, "output": 1, "cacheRead": 0, "cacheWrite": 0}
                    }
                })
                .to_string(),
            );
            omp_body.push('\n');
        }
        std::fs::write(omp_dir.join("2026-12-20T10-00-00_a.jsonl"), omp_body).unwrap();

        let claude_dir = home.path().join(".claude/projects/-work");
        std::fs::create_dir_all(&claude_dir).unwrap();
        let mut claude_body = String::new();
        for i in 0..8 {
            claude_body.push_str(
                &json!({
                    "type": "assistant",
                    "timestamp": util::iso_from_ms(at + i * 1000),
                    "sessionId": "s-claude",
                    "requestId": format!("r-{i}"),
                    "message": {
                        "id": format!("c-{i}"),
                        "model": "claude-opus-5-5",
                        "usage": {"input_tokens": 10, "output_tokens": 1}
                    }
                })
                .to_string(),
            );
            claude_body.push('\n');
        }
        std::fs::write(claude_dir.join("s-claude.jsonl"), claude_body).unwrap();

        let db = crate::read::devin::database(home.path(), &env);
        std::fs::create_dir_all(db.parent().unwrap()).unwrap();
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE sessions (id TEXT PRIMARY KEY, working_directory TEXT, model TEXT);
             INSERT INTO sessions VALUES ('dev-s', NULL, 'fixture');
             CREATE TABLE message_nodes (row_id INTEGER PRIMARY KEY, session_id TEXT, chat_message TEXT, created_at INTEGER);",
        )
        .unwrap();
        let reply = json!({
            "message_id": "d-1",
            "role": "assistant",
            "metadata": {"metrics": {"input_tokens": 77, "output_tokens": 7}}
        });
        conn.execute(
            "INSERT INTO message_nodes (session_id, chat_message, created_at) VALUES ('dev-s', ?1, ?2)",
            rusqlite::params![reply.to_string(), at / 1000],
        )
        .unwrap();
        drop(conn);

        let seed_req = parse_request(
            json!({"kinds":["omp","claude"], "minDateMs": now - 31 * 86_400_000, "messages": false, "cwd": false})
                .to_string()
                .as_bytes(),
        )
        .unwrap();
        let seed: Value = serde_json::from_slice(&scan_owned_bytes(seed_req, home.path(), &env)).unwrap();

        for first_kind in ["omp", "claude"] {
            let mut prior_map = Map::new();
            prior_map.insert(first_kind.into(), seed["kinds"][first_kind]["fingerprints"].clone());
            let mut prior_state = PriorState::from_map(&prior_map);
            let index = home.path().join(".ccs/analytics-scan-index-v1");
            let ev = crate::evidence::Evidence::open(
                &index,
                home.path(),
                &[first_kind.to_string(), "devin".to_string()],
                &mut prior_state,
                now - 31 * 86_400_000,
            )
            .ok();
            let mut collector = Collector::with_message_prior(now - 31 * 86_400_000, 60.0, prior_state, false);
            collector.evidence = ev;
            collector.lines_left = Some(3);
            if first_kind == "omp" {
                read::omp::collect(&mut collector, home.path(), &env, &[], &[], &[]);
            } else {
                read::claude::collect(&mut collector, home.path(), &env, &[], &[], &[]);
            }
            collector.lines_left = None;
            read::devin::collect(&mut collector, home.path(), &env);
            let direct_devin: u64 = collector
                .row_list
                .iter()
                .filter(|r| r.kind == "devin")
                .map(|r| r.tokens[0])
                .sum();
            assert_eq!(
                direct_devin, 77,
                "direct collector reuse after {first_kind} cut must not leak evidence_only to devin"
            );
        }
    }

    #[test]
    fn backfill_makes_strict_progress_under_small_answer_cap_across_tools() {
        let home = tempfile::tempdir().unwrap();
        let env = Env::from([
            ("HOME".into(), home.path().to_string_lossy().into_owned()),
            (
                "CCS_HOME".into(),
                home.path().join(".ccs").to_string_lossy().into_owned(),
            ),
            ("PATH".into(), String::new()),
        ]);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        let at = ((now - 3_600_000) / 3_600_000) * 3_600_000;
        let claude_dir = home.path().join(".claude/projects/-work");
        let omp_dir = home.path().join(".omp/agent/sessions/p");
        std::fs::create_dir_all(&claude_dir).unwrap();
        std::fs::create_dir_all(&omp_dir).unwrap();
        let claude_count = 160usize;
        let omp_count = 60usize;
        for i in 0..claude_count {
            let line = json!({
                "type": "assistant",
                "timestamp": util::iso_from_ms(at),
                "sessionId": format!("cs-{i:04}"),
                "requestId": format!("cr-{i:04}"),
                "message": {
                    "id": format!("cm-{i:04}"),
                    "model": "claude-opus-5-5",
                    "usage": {"input_tokens": 10, "output_tokens": 1}
                }
            })
            .to_string()
                + "\n";
            std::fs::write(claude_dir.join(format!("c{i:04}.jsonl")), line).unwrap();
        }
        for i in 0..omp_count {
            let line = json!({
                "type": "message",
                "id": format!("om-{i:04}"),
                "timestamp": at,
                "message": {
                    "role": "assistant",
                    "model": "fixture-model",
                    "usage": {"input": 10, "output": 1, "cacheRead": 0, "cacheWrite": 0}
                }
            })
            .to_string()
                + "\n";
            std::fs::write(omp_dir.join(format!("2026-12-20T10-00-00_o{i:04}.jsonl")), line).unwrap();
        }
        let seed_req = parse_request(
            json!({"kinds":["claude","omp"], "minDateMs": now - 31 * 86_400_000, "messages": false, "cwd": false})
                .to_string()
                .as_bytes(),
        )
        .unwrap();
        let seed: Value = serde_json::from_slice(&scan_owned_bytes(seed_req, home.path(), &env)).unwrap();
        let mut prints = json!({
            "claude": seed["kinds"]["claude"]["fingerprints"],
            "omp": seed["kinds"]["omp"]["fingerprints"],
        });
        let rec_count = |kind: &str| {
            let dir = home
                .path()
                .join(".ccs/analytics-records-v1")
                .join(crate::evidence::kind_folder(kind));
            std::fs::read_dir(dir)
                .into_iter()
                .flatten()
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().ends_with(".rec"))
                .count()
        };
        let cap = 28_000usize;
        let mut prev_total = 0usize;
        let mut passes = 0usize;
        while prev_total < claude_count + omp_count {
            passes += 1;
            assert!(
                passes <= 25,
                "backfill stalled at {prev_total}/{}",
                claude_count + omp_count
            );
            let req = parse_request(
                json!({
                    "kinds": ["claude", "omp"],
                    "minDateMs": now - 31 * 86_400_000,
                    "messages": false,
                    "cwd": false,
                    "fingerprints": prints,
                })
                .to_string()
                .as_bytes(),
            )
            .unwrap();
            let bytes = scan_persistent_bounded_bytes(req, home.path(), &env, cap);
            assert!(bytes.len() <= cap, "frame {} > cap {cap}", bytes.len());
            let page: Value = serde_json::from_slice(&bytes).unwrap();
            for kind in ["claude", "omp"] {
                if let Some(fresh) = page["kinds"][kind]["fingerprints"].as_object() {
                    let target = prints[kind].as_object_mut().unwrap();
                    for (k, v) in fresh {
                        target.insert(k.clone(), v.clone());
                    }
                }
            }
            let total = rec_count("claude") + rec_count("omp");
            assert!(
                total > prev_total,
                "pass {passes} made no progress under cap {cap}: stayed at {total} (claude {}, omp {})",
                rec_count("claude"),
                rec_count("omp")
            );
            prev_total = total;
        }
        assert_eq!(rec_count("claude"), claude_count);
        assert_eq!(rec_count("omp"), omp_count);
    }

    #[test]
    fn strip_failed_recorded_edits_byte_exact_and_keeps_healthy_unchanged() {
        let base = json!({
            "version": VERSION,
            "truncated": false,
            "discoveryTruncated": false,
            "kinds": {
                "claude": {
                    "state": "ok",
                    "fingerprints": {
                        "k1": {"size": 10, "mtimeMs": 100, "head": "h1", "tail": "t1", "recorded": true},
                        "k2": {"size": 20, "mtimeMs": 200, "head": "h2", "tail": "t2", "recorded": true},
                        "k3": {"recorded": true, "size": 30},
                        "k4": {"recorded": true}
                    }
                },
                "omp": {
                    "state": "ok",
                    "fingerprints": {
                        "o1": {"size": 40, "recorded": true, "mtimeMs": 400}
                    }
                }
            },
            "rows": [{"h": "2026-12-22 00:00", "k": "claude", "f": "k1", "m": "m", "i": 10, "o": 1, "cr": 0, "cw": 0, "c": 0.0, "e": 1}],
            "srows": [],
            "discovery": {"kinds": {}},
            "reader": version_json(),
            "sessions": {}
        });
        let original = serde_json::to_vec(&base).unwrap();

        let mut healthy = original.clone();
        strip_failed_recorded(&mut healthy, &[], Some(original.len()));
        assert_eq!(healthy, original, "healthy answer must stay unchanged to the byte");

        let mut stripped = original.clone();
        let failed = vec![
            ("claude".to_string(), "k1".to_string()),
            ("claude".to_string(), "k3".to_string()),
            ("claude".to_string(), "k4".to_string()),
            ("omp".to_string(), "o1".to_string()),
        ];
        strip_failed_recorded(&mut stripped, &failed, Some(original.len()));
        let expected = serde_json::to_vec(&json!({
            "version": VERSION,
            "truncated": false,
            "discoveryTruncated": false,
            "kinds": {
                "claude": {
                    "state": "ok",
                    "fingerprints": {
                        "k1": {"size": 10, "mtimeMs": 100, "head": "h1", "tail": "t1"},
                        "k2": {"size": 20, "mtimeMs": 200, "head": "h2", "tail": "t2", "recorded": true},
                        "k3": {"size": 30},
                        "k4": {}
                    }
                },
                "omp": {
                    "state": "ok",
                    "fingerprints": {
                        "o1": {"size": 40, "mtimeMs": 400}
                    }
                }
            },
            "rows": [{"h": "2026-12-22 00:00", "k": "claude", "f": "k1", "m": "m", "i": 10, "o": 1, "cr": 0, "cw": 0, "c": 0.0, "e": 1}],
            "srows": [],
            "discovery": {"kinds": {}},
            "reader": version_json(),
            "sessions": {}
        }))
        .unwrap();
        assert_eq!(
            stripped, expected,
            "stripped answer must equal healthy answer minus failed marks byte for byte"
        );
    }

    #[test]
    fn strip_failed_recorded_never_leaves_false_mark_on_corrupt_json_or_tight_packed_grok() {
        let mut inner_prints = Map::new();
        for i in 0..80 {
            inner_prints.insert(
                format!("{i:064x}"),
                json!({
                    "size": 100 + i,
                    "mtimeMs": 1_795_000_000_000i64 + i,
                    "head": format!("{i:064x}"),
                    "tail": format!("{:064x}", i + 1000),
                    "recorded": true
                }),
            );
        }
        let inner_json = json!({
            "version": VERSION,
            "truncated": false,
            "discoveryTruncated": false,
            "kinds": {"grok": {"state": "ok", "fingerprints": inner_prints}},
            "rows": [],
            "srows": [],
            "discovery": {"kinds": {}},
            "reader": version_json(),
            "sessions": {}
        });
        let inner_bytes = serde_json::to_vec(&inner_json).unwrap();
        let failed = vec![("grok".to_string(), format!("{:064x}", 17))];

        let mut packed = pack_grok_atomic(&inner_bytes, usize::MAX).expect("pack grok");
        let generous_cap = packed.len() + 1024;
        strip_failed_recorded(&mut packed, &failed, Some(generous_cap));
        assert!(packed.len() <= generous_cap);
        let unpacked = Delivered::applied(&packed).expect("repacked grokAtomic");
        let mut expected_inner = inner_json.clone();
        expected_inner["kinds"]["grok"]["fingerprints"][&failed[0].1]
            .as_object_mut()
            .unwrap()
            .shift_remove("recorded");
        assert_eq!(
            unpacked,
            serde_json::to_vec(&expected_inner).unwrap(),
            "packed grok inner must equal healthy inner minus failed mark byte for byte"
        );

        let mut tight_packed = pack_grok_atomic(&inner_bytes, usize::MAX).expect("pack grok");
        let tight_cap = min_bounded_frame_bytes(&["grok".to_string()]);
        assert!(tight_packed.len() > tight_cap);
        strip_failed_recorded(&mut tight_packed, &failed, Some(tight_cap));
        assert!(
            tight_packed.len() <= tight_cap,
            "tight packed fallback must respect cap ({} > {tight_cap})",
            tight_packed.len()
        );
        assert!(
            !String::from_utf8_lossy(&tight_packed).contains("\"recorded\""),
            "tight packed fallback must not leave any recorded mark"
        );
        assert!(
            Delivered::applied(&tight_packed).is_none(),
            "tight packed fallback must not leave stale grokAtomic carrying false recorded mark"
        );
        let fallback_val: Value = serde_json::from_slice(&tight_packed).expect("valid pending fallback json");
        assert_eq!(fallback_val["truncated"], true);
        assert_eq!(fallback_val["kinds"]["grok"]["state"], "pending");

        let mut corrupt = br#"{"kinds":{"omp":{"fingerprints":{"k1":{"recorded":true"#.to_vec();
        strip_failed_recorded(&mut corrupt, &[("omp".to_string(), "k1".to_string())], Some(4096));
        assert!(
            !String::from_utf8_lossy(&corrupt).contains("\"recorded\""),
            "corrupt JSON must never be delivered with a recorded mark"
        );
        let parsed: Value = serde_json::from_slice(&corrupt).expect("corrupt fallback must be valid pending JSON");
        assert_eq!(parsed["truncated"], true);
        assert_eq!(parsed["kinds"]["omp"]["state"], "pending");
    }
}
