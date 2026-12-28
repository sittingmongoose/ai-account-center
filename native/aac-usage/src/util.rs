use base64::{Engine, engine::general_purpose::STANDARD_NO_PAD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime};

pub const MODEL_MAX_LEN: usize = 160;
pub const PROVIDER_MAX_LEN: usize = 64;
pub const SESSION_MAX_LEN: usize = 160;
pub const SESSION_KEY_PREFIX: &str = "aac-session-v1:";

pub fn sha256_hex(bytes: &[u8]) -> String {
    digest_hex(&Sha256::digest(bytes))
}

pub(crate) fn digest_hex(digest: &[u8]) -> String {
    let mut text = String::with_capacity(2 * digest.len());
    for byte in digest {
        text.push_str(&format!("{byte:02x}"));
    }
    text
}

pub fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

pub fn normpath(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                let root = out.parent().is_none() || out.as_os_str().is_empty();
                if !root {
                    out.pop();
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

pub fn abspath(path: &Path) -> PathBuf {
    if path.is_absolute() {
        normpath(path)
    } else {
        normpath(&std::env::current_dir().unwrap_or_default().join(path))
    }
}

pub fn realpath(path: &Path) -> PathBuf {
    if crate::fsx::avoided(path) {
        return abspath(path);
    }
    match fs::canonicalize(path) {
        Ok(real) => strip_verbatim(real),
        Err(_) => {
            let mut existing = path.to_path_buf();
            let mut rest = Vec::new();
            while !existing.as_os_str().is_empty() {
                if let Ok(real) = fs::canonicalize(&existing) {
                    let mut out = strip_verbatim(real);
                    for piece in rest.iter().rev() {
                        out.push(piece);
                    }
                    return normpath(&out);
                }
                match (existing.file_name().map(|name| name.to_os_string()), existing.parent()) {
                    (Some(name), Some(parent)) => {
                        rest.push(name);
                        existing = parent.to_path_buf();
                    }
                    _ => break,
                }
            }
            abspath(path)
        }
    }
}

fn strip_verbatim(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        return PathBuf::from(rest);
    }
    path
}

pub fn filekey(kind: &str, path: &Path) -> String {
    digest_hex(&filekey_digest(kind, path))
}

pub(crate) fn filekey_digest(kind: &str, path: &Path) -> [u8; 32] {
    let absolute = path_text(&abspath(path));
    let owner = if kind == "codex" && absolute.ends_with(".jsonl.zst") {
        &absolute[..absolute.len() - 4]
    } else {
        absolute.as_str()
    };
    let mut digest = Sha256::new();
    digest.update(kind.as_bytes());
    digest.update([0u8]);
    digest.update(owner.as_bytes());
    digest.finalize().into()
}

pub fn filekey_text(kind: &str, text: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(kind.as_bytes());
    digest.update([0u8]);
    digest.update(text.as_bytes());
    let mut out = String::with_capacity(64);
    for byte in digest.finalize().iter() {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

pub fn mtime_ms(meta: &fs::Metadata) -> i64 {
    (mtime_seconds(meta) * 1000.0) as i64
}

pub fn mtime_seconds(meta: &fs::Metadata) -> f64 {
    match meta.modified() {
        Ok(time) => match time.duration_since(std::time::UNIX_EPOCH) {
            Ok(duration) => duration.as_secs() as f64 + duration.subsec_nanos() as f64 * 1e-9,
            Err(error) => {
                let duration = error.duration();
                -(duration.as_secs() as f64 + duration.subsec_nanos() as f64 * 1e-9)
            }
        },
        Err(_) => 0.0,
    }
}

pub(crate) const WRITE_TIME_MARGIN: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum WriteTime {
    Settled,
    Future,
    Recent,
}

impl WriteTime {
    pub(crate) fn at(meta: &fs::Metadata, observed: SystemTime) -> Self {
        Self::at_with_change_time(meta, observed, None)
    }

    pub(crate) fn at_with_change_time(meta: &fs::Metadata, observed: SystemTime, changed: Option<SystemTime>) -> Self {
        let Ok(written) = meta.modified() else {
            return Self::Recent;
        };
        Self::at_stamps(written, observed, changed)
    }

    pub(crate) fn at_stamps(written: SystemTime, observed: SystemTime, changed: Option<SystemTime>) -> Self {
        match observed.duration_since(changed.map_or(written, |time| written.max(time))) {
            Ok(age) if age > WRITE_TIME_MARGIN => Self::Settled,
            Err(ahead) if ahead.duration() > WRITE_TIME_MARGIN => Self::Future,
            _ => Self::Recent,
        }
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct WriteTimeProof {
    fingerprint: String,
    since: SystemTime,
}

impl WriteTimeProof {
    pub(crate) fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    pub(crate) fn observe(fingerprint: String, observed: SystemTime, prior: Option<Self>) -> Self {
        prior
            .filter(|prior| prior.fingerprint == fingerprint && prior.since <= observed)
            .unwrap_or_else(|| Self {
                fingerprint,
                since: observed.max(SystemTime::UNIX_EPOCH),
            })
    }

    pub(crate) fn settled(&self, observed: SystemTime) -> bool {
        observed
            .duration_since(self.since)
            .is_ok_and(|age| age > WRITE_TIME_MARGIN)
    }

    pub(crate) fn from_prior(prior: Option<&crate::prior::PriorPrint>) -> Option<Self> {
        serde_json::from_str(prior?.extra("writeTimeProof")?.get()).ok()
    }

    pub(crate) fn from_grok_prior(prior: Option<&crate::prior::PriorPrint>, observed: SystemTime) -> Option<Self> {
        let prior = prior?;
        let raw = prior.extra("writeTimeProof")?.get();
        let Ok(short) = serde_json::from_str::<&str>(raw) else {
            return Self::from_prior(Some(prior));
        };
        let (phase, encoded) = short.split_at_checked(1)?;
        let phase = match phase {
            "r" => "grok-recent",
            "s" => "grok-settled",
            _ => return None,
        };
        let digest = if encoded.is_empty() {
            prior.tail_string()?
        } else {
            let digest: [u8; 32] = STANDARD_NO_PAD.decode(encoded).ok()?.try_into().ok()?;
            crate::prior::CompactHash::Sha256(digest).to_hex_string()
        };
        Some(Self::observe(format!("{phase}:{digest}"), observed, None))
    }

    fn grok_wire(&self, tail: &str) -> Option<String> {
        let (phase, digest) = self.fingerprint.split_once(':')?;
        let mut wire = match phase {
            "grok-recent" => String::from("r"),
            "grok-settled" => String::from("s"),
            _ => return None,
        };
        if digest != tail {
            STANDARD_NO_PAD.encode_string(crate::prior::decode_sha256_hex(digest)?, &mut wire);
        }
        Some(wire)
    }
}

pub fn mtime_ns(meta: &fs::Metadata) -> i128 {
    match meta.modified() {
        Ok(time) => match time.duration_since(std::time::UNIX_EPOCH) {
            Ok(duration) => duration.as_nanos() as i128,
            Err(error) => -(error.duration().as_nanos() as i128),
        },
        Err(_) => 0,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct UnterminatedTail {
    pub len: u64,
    pub digest: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CodexMessagePrefix {
    pub end: u64,
    pub digest: String,
    pub midstate: Option<String>,
    pub bind: Option<String>,
    pub tail: Option<UnterminatedTail>,
}

fn is_hex64(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

impl CodexMessagePrefix {
    const SHA256_TAG: &str = "codex-message-prefix-sha256-v1:";
    const V2_TAG: &str = "codex-message-prefix-v2:";
    const TAIL_TAG: &str = ":unterminated:";

    pub fn v2(
        end: u64,
        digest: String,
        midstate: String,
        bind: Option<String>,
        tail: Option<UnterminatedTail>,
    ) -> Self {
        Self {
            end,
            digest,
            midstate: Some(midstate),
            bind,
            tail,
        }
    }

    pub fn from_complete(through: u64, head: &str) -> Option<Self> {
        let (base, tail) = match head.split_once(Self::TAIL_TAG) {
            None => (head, None),
            Some((base, tail_str)) => {
                let (len, tail_digest) = tail_str.split_once(':')?;
                if !is_hex64(tail_digest) {
                    return None;
                }
                let tail = UnterminatedTail {
                    len: len.parse().ok()?,
                    digest: tail_digest.to_owned(),
                };
                (base, Some(tail))
            }
        };
        if let Some(rest) = base.strip_prefix(Self::V2_TAG) {
            let mut parts = rest.split(':');
            let digest = parts.next().filter(|text| is_hex64(text))?;
            let midstate = parts
                .next()
                .filter(|text| crate::read::fast_hash::DualXxh64::is_midstate(text))?;
            let bind = match parts.next() {
                None => None,
                Some(text) if is_hex64(text) && parts.next().is_none() => Some(text.to_owned()),
                Some(_) => return None,
            };
            return Some(Self {
                end: through,
                digest: digest.to_owned(),
                midstate: Some(midstate.to_owned()),
                bind,
                tail,
            });
        }
        let digest = base.strip_prefix(Self::SHA256_TAG).filter(|text| is_hex64(text))?;
        Some(Self {
            end: through,
            digest: digest.to_owned(),
            midstate: None,
            bind: None,
            tail,
        })
    }

    pub fn complete_head(&self) -> String {
        let base = match (&self.midstate, &self.bind) {
            (Some(midstate), Some(bind)) => format!("{}{}:{midstate}:{bind}", Self::V2_TAG, self.digest),
            (Some(midstate), None) => format!("{}{}:{midstate}", Self::V2_TAG, self.digest),
            (None, _) => format!("{}{}", Self::SHA256_TAG, self.digest),
        };
        match &self.tail {
            None => base,
            Some(tail) => format!("{base}{}{}:{}", Self::TAIL_TAG, tail.len, tail.digest),
        }
    }

    pub fn tail_len(&self) -> u64 {
        self.tail.as_ref().map_or(0, |tail| tail.len)
    }
}

impl serde::Serialize for CodexMessagePrefix {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        match (&self.midstate, &self.bind) {
            (Some(midstate), Some(bind)) => {
                let mut seq = serializer.serialize_seq(Some(4))?;
                seq.serialize_element(&self.end)?;
                seq.serialize_element(&self.digest)?;
                seq.serialize_element(midstate)?;
                seq.serialize_element(bind)?;
                seq.end()
            }
            (Some(midstate), None) => {
                let mut seq = serializer.serialize_seq(Some(3))?;
                seq.serialize_element(&self.end)?;
                seq.serialize_element(&self.digest)?;
                seq.serialize_element(midstate)?;
                seq.end()
            }
            (None, _) => {
                let mut seq = serializer.serialize_seq(Some(2))?;
                seq.serialize_element(&self.end)?;
                seq.serialize_element(&self.digest)?;
                seq.end()
            }
        }
    }
}

impl<'de> serde::Deserialize<'de> for CodexMessagePrefix {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::{Error, SeqAccess, Visitor};
        struct PrefixVisitor;
        impl<'de> Visitor<'de> for PrefixVisitor {
            type Value = CodexMessagePrefix;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a Codex message prefix array")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let end: u64 = seq.next_element()?.ok_or_else(|| Error::invalid_length(0, &self))?;
                let digest: String = seq.next_element()?.ok_or_else(|| Error::invalid_length(1, &self))?;
                if !is_hex64(&digest) {
                    return Err(Error::custom("invalid prefix digest"));
                }
                let midstate: Option<String> = seq.next_element()?;
                if let Some(state) = midstate.as_deref()
                    && !crate::read::fast_hash::DualXxh64::is_midstate(state)
                {
                    return Err(Error::custom("invalid prefix midstate"));
                }
                let bind: Option<String> = if midstate.is_some() { seq.next_element()? } else { None };
                if let Some(tag) = bind.as_deref()
                    && !is_hex64(tag)
                {
                    return Err(Error::custom("invalid prefix bind"));
                }
                if seq.next_element::<serde::de::IgnoredAny>()?.is_some() {
                    return Err(Error::custom("unexpected trailing prefix element"));
                }
                Ok(CodexMessagePrefix {
                    end,
                    digest,
                    midstate,
                    bind,
                    tail: None,
                })
            }
        }
        deserializer.deserialize_seq(PrefixVisitor)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Print {
    pub size: u64,
    pub mtime_ms: i64,
    pub head: String,
    pub tail: String,
    pub(crate) tail_names_copies: bool,
    pub claude_name: Option<String>,
    pub claude_mirror: Option<bool>,
    pub claude_group: Option<String>,
    pub usage_skipped: Option<bool>,
    pub omp_oversized_checked: bool,
    pub codex_oversized_checked: bool,
    pub wal_size: Option<u64>,
    pub wal_mtime_ms: Option<i64>,
    pub msg_through: Option<u64>,
    pub msg_head: Option<String>,
    pub(crate) codex_message_prefix: Option<CodexMessagePrefix>,
    pub devin_pending_messages: Option<Box<crate::read::devin::PendingMessages>>,
    pub devin_next_key: Option<String>,
    pub devin_cut_overlap_ms: Option<u64>,
    pub devin_cut_replay: Option<Box<crate::read::devin::CutReplay>>,
    pub devin_null_messages: Option<Box<crate::read::devin::NullMessages>>,
    pub devin_clock_ms: bool,
    pub progress: Option<ReadProgress>,
    pub unreadable_records: Option<u64>,
    pub oldest_unreadable_ms: Option<i64>,
    pub sqlite_min_date_ms: Option<i64>,
    pub wal_unread: Option<bool>,
    pub unread_usage: Option<bool>,
    pub estimated_clock: Option<bool>,
    pub newest_usage_ms: Option<i64>,
    pub usage_clock: bool,
    pub path_key: Option<String>,
    pub file_identity: Option<String>,
    pub change_stamp: Option<i128>,
    pub(crate) write_time_proof: Option<WriteTimeProof>,
    pub settled_checked_slot: Option<u64>,
    pub append_state: Option<Value>,
    pub optional_root: Option<bool>,
    pub session_rebound: bool,
    pub recorded: bool,
    pub msg_ids: Option<Value>,
    pub msg_copies: Option<bool>,
    pub msg_future_after: Option<i64>,
    pub zcode_msg_rowid: Option<i64>,
    pub(crate) grok_turns: Option<std::sync::Arc<str>>,
    pub grok_recheck: bool,
    pub grok_messages_left: bool,
    pub reader_revision: u16,
    pub(crate) evidence_only: bool,
    pub(crate) saw_in_window_evidence: bool,
    pub(crate) read_evidence: bool,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct ReadProgress {
    pub through: Option<u64>,
    pub from: Option<u64>,
    pub state: Option<Value>,
    pub name: Option<String>,
    pub decoded: Option<u64>,
}

pub fn record_tuple(session: Option<&str>, epoch_ms: i64, model: &str, tokens: &crate::collector::Tokens) -> String {
    format!("t:{}|{}|{}|{:?}", session.unwrap_or(""), epoch_ms, model, tokens)
}

pub fn display_name(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let extension = [".jsonl.zst", ".jsonl", ".json", ".db", ".sqlite"]
        .iter()
        .find(|e| name.ends_with(*e))
        .copied()
        .unwrap_or("");
    let time = name
        .strip_prefix("rollout-")
        .and_then(|rest| rest.get(..19))
        .filter(|stamp| {
            stamp.bytes().enumerate().all(|(i, b)| match i {
                4 | 7 | 13 | 16 => b == b'-',
                10 => b == b'T',
                _ => b.is_ascii_digit(),
            })
        });
    if let (Some(time), Some(id)) = (time, crate::read::codex::conversation_id(&name))
        && let Some(key) = session_key("codex", Some(&id))
    {
        return format!("rollout-{time}-{key}{extension}");
    }
    format!(
        "log-{}{extension}",
        &sha256_hex(format!("aac-log-name-v1:{name}").as_bytes())[..12]
    )
}

impl Print {
    fn grok_time_wire(&self) -> Option<String> {
        self.grok_turns.as_ref()?;
        self.write_time_proof.as_ref()?.grok_wire(&self.tail)
    }

    pub(crate) fn same_grok_time_proof(&self, prior: &crate::prior::PriorPrint) -> bool {
        if self.grok_turns.is_none() {
            return true;
        }
        match (self.grok_time_wire(), prior.extra("writeTimeProof")) {
            (None, None) => true,
            (Some(wire), Some(raw)) => serde_json::from_str::<&str>(raw.get()).is_ok_and(|known| known == wire),
            _ => false,
        }
    }

    pub fn plain(size: u64, mtime_ms: i64, head: String, tail: String) -> Print {
        Print {
            size,
            mtime_ms,
            head,
            tail,
            tail_names_copies: false,
            claude_name: None,
            claude_mirror: None,
            claude_group: None,
            usage_skipped: None,
            omp_oversized_checked: false,
            codex_oversized_checked: false,
            wal_size: None,
            wal_mtime_ms: None,
            msg_through: None,
            msg_head: None,
            codex_message_prefix: None,
            devin_pending_messages: None,
            devin_next_key: None,
            devin_cut_overlap_ms: None,
            devin_cut_replay: None,
            devin_null_messages: None,
            devin_clock_ms: false,
            progress: None,
            unreadable_records: None,
            oldest_unreadable_ms: None,
            sqlite_min_date_ms: None,
            wal_unread: None,
            unread_usage: None,
            estimated_clock: None,
            newest_usage_ms: None,
            usage_clock: false,
            path_key: None,
            file_identity: None,
            change_stamp: None,
            write_time_proof: None,
            settled_checked_slot: None,
            append_state: None,
            optional_root: None,
            session_rebound: false,
            recorded: false,
            msg_ids: None,
            msg_copies: None,
            msg_future_after: None,
            zcode_msg_rowid: None,
            grok_turns: None,
            grok_recheck: false,
            grok_messages_left: false,
            reader_revision: 0,
            evidence_only: false,
            saw_in_window_evidence: false,
            read_evidence: false,
        }
    }

    pub(crate) fn set_codex_message_cursor(&mut self, through: u64, prefix: CodexMessagePrefix, complete: bool) {
        self.msg_through = Some(through);
        if complete {
            self.msg_head = Some(prefix.complete_head());
            self.codex_message_prefix = None;
        } else {
            self.msg_head = None;
            self.codex_message_prefix = Some(prefix);
        }
    }

    pub(crate) fn defer_messages_to(&mut self, through: u64) {
        if let Some((cursor, head)) = self.msg_through.zip(self.msg_head.as_deref()) {
            self.codex_message_prefix = CodexMessagePrefix::from_complete(cursor, head);
        }
        self.msg_through = Some(through);
        self.msg_head = None;
    }

    pub fn to_json(&self) -> Value {
        let mut map = serde_json::Map::new();
        if self.usage_clock {
            map.insert(
                "newestUsageMs".into(),
                self.newest_usage_ms.map(Value::from).unwrap_or(Value::Null),
            );
        }
        map.insert("size".into(), Value::from(self.size));
        map.insert("mtimeMs".into(), Value::from(self.mtime_ms));
        if !self.head.is_empty() || self.wal_size.is_none() {
            map.insert("head".into(), Value::from(self.head.clone()));
            map.insert("tail".into(), Value::from(self.tail.clone()));
        }
        if let Some(name) = &self.claude_name {
            map.insert("claudeName".into(), Value::from(name.clone()));
        }
        if let Some(mirror) = self.claude_mirror {
            map.insert("claudeMirror".into(), Value::from(mirror));
        }
        if let Some(group) = &self.claude_group {
            map.insert("claudeGroup".into(), Value::from(group.clone()));
        }
        if let Some(skipped) = self.usage_skipped {
            map.insert("usageSkipped".into(), Value::from(skipped));
        }
        if self.omp_oversized_checked {
            map.insert("ompOversizedChecked".into(), Value::from(true));
        }
        if self.codex_oversized_checked {
            map.insert("codexOversizedChecked".into(), Value::from(true));
        }
        if let Some(size) = self.wal_size {
            map.insert("walSize".into(), Value::from(size));
        }
        if let Some(mtime) = self.wal_mtime_ms {
            map.insert("walMtimeMs".into(), Value::from(mtime));
        }
        if let Some(offset) = self.msg_through {
            map.insert("msgThrough".into(), Value::from(offset));
        }
        if let Some(head) = &self.msg_head {
            map.insert("msgHead".into(), Value::from(head.clone()));
        } else if let Some(prefix) = &self.codex_message_prefix {
            map.insert("msgHead".into(), json!(prefix));
        }
        if let Some(ids) = &self.msg_ids {
            map.insert("msgIds".into(), ids.clone());
        }
        if let Some(copies) = self.msg_copies {
            map.insert("msgCopies".into(), Value::from(copies));
        }
        if let Some(after) = self.msg_future_after {
            map.insert("msgFutureAfter".into(), Value::from(after));
        }
        if let Some(index) = &self.grok_turns {
            map.insert("grokTurns".into(), Value::from(index.as_ref()));
        }
        if self.grok_recheck {
            map.insert("grokRecheck".into(), Value::Bool(true));
        }
        if self.grok_messages_left {
            map.insert("grokMessagesLeft".into(), Value::Bool(true));
        }
        if let Some(rowid) = self.zcode_msg_rowid {
            map.insert("zcodeMsgRowid".into(), Value::from(rowid));
        }
        if let Some(keys) = &self.devin_pending_messages {
            map.insert("devinPendingMessages".into(), json!(keys));
        }
        if self.devin_clock_ms {
            map.insert("devinClockMs".into(), json!(true));
        }
        if let Some(key) = &self.devin_next_key {
            map.insert("devinNextKey".into(), json!(key));
        }
        if let Some(ms) = self.devin_cut_overlap_ms {
            map.insert("devinCutOverlapMs".into(), json!(ms));
        }
        if let Some(replay) = &self.devin_cut_replay {
            map.insert("devinCutReplay".into(), json!(replay));
        }
        if let Some(nulls) = &self.devin_null_messages {
            map.insert("devinNullMessages".into(), json!(nulls));
        }
        if let Some(count) = self.unreadable_records {
            map.insert("unreadableRecords".into(), Value::from(count));
            map.insert("oldestUnreadableMs".into(), json!(self.oldest_unreadable_ms));
        }
        if let Some(cutoff) = self.sqlite_min_date_ms {
            map.insert("sqliteMinDateMs".into(), json!(cutoff));
        }
        if let Some(wal) = self.wal_unread {
            map.insert("walUnread".into(), Value::from(wal));
        }
        if let Some(key) = &self.path_key {
            map.insert("pathKey".into(), json!(key));
        }
        if let Some(identity) = &self.file_identity {
            map.insert("fileIdentity".into(), json!(identity));
        }
        if let Some(stamp) = self.change_stamp {
            map.insert("changeStamp".into(), json!(stamp.to_string()));
        }
        if let Some(proof) = &self.write_time_proof {
            let wire = self.grok_time_wire().map_or_else(|| json!(proof), Value::from);
            map.insert("writeTimeProof".into(), wire);
        }
        if let Some(slot) = self.settled_checked_slot {
            map.insert("settledCheckedSlot".into(), Value::from(slot));
        }
        if let Some(state) = &self.append_state {
            map.insert("appendState".into(), state.clone());
        }
        if let Some(optional) = self.optional_root {
            map.insert("optionalRoot".into(), Value::from(optional));
        }
        if self.session_rebound {
            map.insert("sessionRebound".into(), Value::Bool(true));
        }
        if self.recorded {
            map.insert("recorded".into(), Value::Bool(true));
        }
        if let Some(unread) = self.unread_usage {
            map.insert("unreadUsage".into(), Value::from(unread));
        }
        if let Some(estimated) = self.estimated_clock {
            map.insert("estimatedClock".into(), Value::from(estimated));
        }
        if let Some(progress) = &self.progress {
            if let Some(through) = progress.through {
                map.insert("readThrough".into(), Value::from(through));
            }
            if let Some(from) = progress.from {
                map.insert("readFrom".into(), Value::from(from));
            }
            if let Some(state) = &progress.state {
                map.insert("readState".into(), state.clone());
            }
            if let Some(name) = &progress.name {
                map.insert("readName".into(), Value::from(name.clone()));
            }
            if let Some(decoded) = progress.decoded {
                map.insert("decodedSize".into(), Value::from(decoded));
            }
        }
        if self.reader_revision > 0 {
            map.insert("readerRevision".into(), Value::from(self.reader_revision));
        }
        Value::Object(map)
    }
}

pub(crate) fn fingerprint_raw(path: &Path) -> Option<(u64, i64, [u8; 32], [u8; 32])> {
    let mut handle = crate::fsx::open_regular(path).ok()?;
    let meta = handle.metadata().ok()?;
    let mut buffer = [0u8; 256];
    let read = read_up_to(&mut handle, &mut buffer).ok()?;
    let head: [u8; 32] = Sha256::digest(&buffer[..read]).into();
    let size = meta.len();
    let tail: [u8; 32] = if size > 256 {
        handle.seek(SeekFrom::Start(size.saturating_sub(256))).ok()?;
        let read = read_up_to(&mut handle, &mut buffer).ok()?;
        Sha256::digest(&buffer[..read]).into()
    } else {
        head
    };
    Some((size, mtime_ms(&meta), head, tail))
}

pub fn fingerprint(path: &Path) -> Option<Print> {
    let (size, mtime, head, tail) = fingerprint_raw(path)?;
    Some(Print::plain(size, mtime, digest_hex(&head), digest_hex(&tail)))
}

fn read_up_to(handle: &mut fs::File, buffer: &mut [u8]) -> std::io::Result<usize> {
    let mut total = 0;
    while total < buffer.len() {
        let read = handle.read(&mut buffer[total..])?;
        if read == 0 {
            break;
        }
        total += read;
    }
    Ok(total)
}

impl serde::Serialize for Print {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(None)?;
        if self.usage_clock {
            map.serialize_entry("newestUsageMs", &self.newest_usage_ms)?;
        }
        map.serialize_entry("size", &self.size)?;
        map.serialize_entry("mtimeMs", &self.mtime_ms)?;
        if !self.head.is_empty() || self.wal_size.is_none() {
            map.serialize_entry("head", &self.head)?;
            map.serialize_entry("tail", &self.tail)?;
        }
        if let Some(name) = &self.claude_name {
            map.serialize_entry("claudeName", name)?;
        }
        if let Some(mirror) = self.claude_mirror {
            map.serialize_entry("claudeMirror", &mirror)?;
        }
        if let Some(group) = &self.claude_group {
            map.serialize_entry("claudeGroup", group)?;
        }
        if let Some(skipped) = self.usage_skipped {
            map.serialize_entry("usageSkipped", &skipped)?;
        }
        if self.omp_oversized_checked {
            map.serialize_entry("ompOversizedChecked", &true)?;
        }
        if self.codex_oversized_checked {
            map.serialize_entry("codexOversizedChecked", &true)?;
        }
        if let Some(size) = self.wal_size {
            map.serialize_entry("walSize", &size)?;
        }
        if let Some(mtime) = self.wal_mtime_ms {
            map.serialize_entry("walMtimeMs", &mtime)?;
        }
        if let Some(offset) = self.msg_through {
            map.serialize_entry("msgThrough", &offset)?;
        }
        if let Some(head) = &self.msg_head {
            map.serialize_entry("msgHead", head)?;
        } else if let Some(prefix) = &self.codex_message_prefix {
            map.serialize_entry("msgHead", prefix)?;
        }
        if let Some(ids) = &self.msg_ids {
            map.serialize_entry("msgIds", ids)?;
        }
        if let Some(copies) = self.msg_copies {
            map.serialize_entry("msgCopies", &copies)?;
        }
        if let Some(after) = self.msg_future_after {
            map.serialize_entry("msgFutureAfter", &after)?;
        }
        if let Some(index) = &self.grok_turns {
            map.serialize_entry("grokTurns", index.as_ref())?;
        }
        if self.grok_recheck {
            map.serialize_entry("grokRecheck", &true)?;
        }
        if self.grok_messages_left {
            map.serialize_entry("grokMessagesLeft", &true)?;
        }
        if let Some(rowid) = self.zcode_msg_rowid {
            map.serialize_entry("zcodeMsgRowid", &rowid)?;
        }
        if let Some(keys) = &self.devin_pending_messages {
            map.serialize_entry("devinPendingMessages", keys)?;
        }
        if self.devin_clock_ms {
            map.serialize_entry("devinClockMs", &true)?;
        }
        if let Some(key) = &self.devin_next_key {
            map.serialize_entry("devinNextKey", key)?;
        }
        if let Some(ms) = self.devin_cut_overlap_ms {
            map.serialize_entry("devinCutOverlapMs", &ms)?;
        }
        if let Some(replay) = &self.devin_cut_replay {
            map.serialize_entry("devinCutReplay", replay)?;
        }
        if let Some(nulls) = &self.devin_null_messages {
            map.serialize_entry("devinNullMessages", nulls)?;
        }
        if let Some(count) = self.unreadable_records {
            map.serialize_entry("unreadableRecords", &count)?;
            map.serialize_entry("oldestUnreadableMs", &self.oldest_unreadable_ms)?;
        }
        if let Some(cutoff) = self.sqlite_min_date_ms {
            map.serialize_entry("sqliteMinDateMs", &cutoff)?;
        }
        if let Some(wal) = self.wal_unread {
            map.serialize_entry("walUnread", &wal)?;
        }
        if let Some(key) = &self.path_key {
            map.serialize_entry("pathKey", key)?;
        }
        if let Some(identity) = &self.file_identity {
            map.serialize_entry("fileIdentity", identity)?;
        }
        if let Some(stamp) = self.change_stamp {
            map.serialize_entry("changeStamp", &stamp.to_string())?;
        }
        if let Some(proof) = &self.write_time_proof {
            if let Some(wire) = self.grok_time_wire() {
                map.serialize_entry("writeTimeProof", &wire)?;
            } else {
                map.serialize_entry("writeTimeProof", proof)?;
            }
        }
        if let Some(slot) = self.settled_checked_slot {
            map.serialize_entry("settledCheckedSlot", &slot)?;
        }
        if let Some(state) = &self.append_state {
            map.serialize_entry("appendState", state)?;
        }
        if let Some(optional) = self.optional_root {
            map.serialize_entry("optionalRoot", &optional)?;
        }
        if self.session_rebound {
            map.serialize_entry("sessionRebound", &true)?;
        }
        if self.recorded {
            map.serialize_entry("recorded", &true)?;
        }
        if let Some(unread) = self.unread_usage {
            map.serialize_entry("unreadUsage", &unread)?;
        }
        if let Some(estimated) = self.estimated_clock {
            map.serialize_entry("estimatedClock", &estimated)?;
        }
        if let Some(progress) = &self.progress {
            if let Some(through) = progress.through {
                map.serialize_entry("readThrough", &through)?;
            }
            if let Some(from) = progress.from {
                map.serialize_entry("readFrom", &from)?;
            }
            if let Some(state) = &progress.state {
                map.serialize_entry("readState", state)?;
            }
            if let Some(name) = &progress.name {
                map.serialize_entry("readName", name)?;
            }
            if let Some(decoded) = progress.decoded {
                map.serialize_entry("decodedSize", &decoded)?;
            }
        }
        if self.reader_revision > 0 {
            map.serialize_entry("readerRevision", &self.reader_revision)?;
        }
        map.end()
    }
}

pub fn same_prior_print(prior: Option<&crate::prior::PriorPrint>, current: &Print) -> bool {
    let Some(prior) = prior else {
        return false;
    };
    prior.size() == Some(current.size)
        && prior.mtime_ms() == Some(current.mtime_ms)
        && prior.head_eq(&current.head)
        && prior.tail_eq(&current.tail)
}

fn has_control(text: &str) -> bool {
    text.chars().any(|c| (c as u32) < 0x20 || c as u32 == 0x7f)
}

fn credential_shaped(text: &str) -> bool {
    let lower: Vec<char> = text.chars().flat_map(char::to_lowercase).collect();
    let at = |i: usize, word: &[u8]| {
        lower
            .get(i..i + word.len())
            .is_some_and(|chars| chars.iter().zip(word).all(|(&c, &byte)| c == char::from(byte)))
    };
    lower.iter().enumerate().any(|(i, c)| match c {
        's' => at(i, b"sk-") || at(i, b"sk_"),
        'd' => at(i, b"dca:"),
        'h' => at(i, b"http://") || at(i, b"https://"),
        'a' => at(i, b"access_token"),
        'r' => at(i, b"refresh_token"),
        'b' => at(i, b"bearer") && lower.get(i + 6).is_some_and(|c| c.is_whitespace()),
        'e' => {
            at(i, b"eyj")
                && lower.len() >= i + 11
                && lower[i + 3..i + 11]
                    .iter()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_' || *c == '-')
        }
        _ => false,
    })
}

pub fn py_strip(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
}

pub fn clean_text(value: Option<&Value>, max: usize) -> Option<String> {
    let text = py_strip(value?.as_str()?);
    if text.is_empty() || text.chars().count() > max || has_control(text) || credential_shaped(text) {
        return None;
    }
    Some(text.to_string())
}

pub fn clean_model(value: Option<&Value>) -> Option<String> {
    clean_text(value, MODEL_MAX_LEN)
}

pub fn clean_provider(value: Option<&Value>) -> Option<String> {
    clean_text(value, PROVIDER_MAX_LEN)
}

pub fn session_key(kind: &str, session_id: Option<&str>) -> Option<String> {
    session_hash(kind, session_id).map(|hash| hash[..16].to_string())
}

pub fn session_hash(kind: &str, session_id: Option<&str>) -> Option<String> {
    let id = session_id?;
    if id.is_empty() {
        return None;
    }
    let mut digest = Sha256::new();
    digest.update(format!("{SESSION_KEY_PREFIX}{kind}:").as_bytes());
    digest.update(id.as_bytes());
    let mut text = String::with_capacity(64);
    for byte in digest.finalize().iter() {
        text.push_str(&format!("{byte:02x}"));
    }
    Some(text)
}

pub fn prefix_chars(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

pub fn non_negative(value: Option<&Value>) -> Option<f64> {
    let number = match value? {
        Value::Number(number) => number.as_f64()?,
        _ => return None,
    };
    if !number.is_finite() || number < 0.0 {
        None
    } else {
        Some(number)
    }
}

pub fn int_of(value: f64) -> u64 {
    if value >= 18446744073709551615.0 {
        u64::MAX
    } else {
        value.trunc() as u64
    }
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let mp = if month > 2 { month - 3 } else { month + 9 } as u64;
    let doy = (153 * mp + 2) / 5 + day as u64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

pub fn hour_label(epoch_ms: i64, now_ms: i64) -> Option<String> {
    if epoch_ms < 0 || epoch_ms > now_ms + 3_600_000 {
        return None;
    }
    let seconds = epoch_ms / 1000;
    let days = seconds.div_euclid(86_400);
    let hour = seconds.rem_euclid(86_400) / 3600;
    let (year, month, day) = civil_from_days(days);
    if !(0..=9999).contains(&year) {
        return None;
    }
    Some(format!("{year:04}-{month:02}-{day:02} {hour:02}:00"))
}

pub fn iso_ms(value: &str) -> Option<i64> {
    let text = py_strip(&value.replace('\u{feff}', "")).to_string();
    let bytes = text.as_bytes();
    if bytes.len() < 10 {
        return None;
    }
    let digits = |from: usize, len: usize| -> Option<i64> {
        let part = text.get(from..from + len)?;
        if part.bytes().all(|b| b.is_ascii_digit()) {
            part.parse().ok()
        } else {
            None
        }
    };
    let year = digits(0, 4)?;
    if bytes.get(4) != Some(&b'-') || bytes.get(7) != Some(&b'-') {
        return None;
    }
    let month = digits(5, 2)? as u32;
    let day = digits(8, 2)? as u32;
    if !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) {
        return None;
    }
    let mut index = 10;
    let (mut hour, mut minute, mut second, mut nanos) = (0i64, 0i64, 0i64, 0i64);
    if index < bytes.len() && (bytes[index] == b'T' || bytes[index] == b' ') {
        index += 1;
        hour = digits(index, 2)?;
        index += 2;
        if bytes.get(index) == Some(&b':') {
            minute = digits(index + 1, 2)?;
            index += 3;
            if bytes.get(index) == Some(&b':') {
                second = digits(index + 1, 2)?;
                index += 3;
                if matches!(bytes.get(index), Some(b'.') | Some(b',')) {
                    let start = index + 1;
                    let mut end = start;
                    while end < bytes.len() && bytes[end].is_ascii_digit() {
                        end += 1;
                    }
                    if end == start || end - start > 9 {
                        return None;
                    }
                    let fraction = &text[start..end];
                    nanos = format!("{fraction:0<9}").parse().ok()?;
                    index = end;
                }
            }
        }
        if hour > 23 || minute > 59 || second > 59 {
            return None;
        }
    } else if index != bytes.len() {
        return None;
    }
    let mut offset_seconds = 0i64;
    if index < bytes.len() {
        match bytes[index] {
            b'Z' | b'z' if index + 1 == bytes.len() => {}
            b'+' | b'-' => {
                let sign = if bytes[index] == b'-' { -1 } else { 1 };
                let oh = digits(index + 1, 2)?;
                let mut cursor = index + 3;
                let mut om = 0;
                if bytes.get(cursor) == Some(&b':') {
                    om = digits(cursor + 1, 2)?;
                    cursor += 3;
                } else if cursor + 2 <= bytes.len() && cursor < bytes.len() {
                    om = digits(cursor, 2)?;
                    cursor += 2;
                }
                if cursor != bytes.len() || oh > 23 || om > 59 {
                    return None;
                }
                offset_seconds = sign * (oh * 3600 + om * 60);
            }
            _ => return None,
        }
    }
    let days = days_from_civil(year, month, day);
    let seconds = days * 86_400 + hour * 3600 + minute * 60 + second - offset_seconds;
    let timestamp = seconds as f64 + nanos as f64 / 1e9;
    Some((timestamp * 1000.0) as i64)
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        _ => 28,
    }
}

pub fn iso_from_ms(epoch_ms: i64) -> String {
    let seconds = epoch_ms.div_euclid(1000);
    let millis = epoch_ms.rem_euclid(1000);
    let days = seconds.div_euclid(86_400);
    let rest = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{millis:03}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

pub fn head_digest(path: &Path, length: u64) -> Option<String> {
    let mut handle = crate::fsx::open_regular(path).ok()?;
    let mut buffer = vec![0u8; length.min(256) as usize];
    let read = read_up_to(&mut handle, &mut buffer).ok()?;
    if read != buffer.len() {
        return None;
    }
    Some(sha256_hex(&buffer))
}

const PLACE_WINDOW: u64 = 256;

pub fn place_digest(path: &Path, through: u64) -> Option<String> {
    let mut file = crate::fsx::open_regular(path).ok()?;
    let head = through.min(PLACE_WINDOW);
    let before = (through - head).min(PLACE_WINDOW);
    let mut buffer = vec![0u8; (head + before) as usize];
    let (start, end) = buffer.split_at_mut(head as usize);
    file.read_exact(start).ok()?;
    if before > 0 {
        file.seek(SeekFrom::Start(through - before)).ok()?;
        file.read_exact(end).ok()?;
    }
    Some(sha256_hex(&buffer))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credential_labels_keep_the_same_case_and_unicode_boundaries() {
        for label in [
            "prefix SK-demo",
            "prefix sK_demo",
            "Dca:demo",
            "prefix HTTPS://example.invalid",
            "ACCESS_TOKEN",
            "refresh_token",
            "Bearer\u{2003}demo",
            "prefix eyj01234567",
            "İ Sk-demo",
        ] {
            assert!(credential_shaped(label), "{label}");
        }
        for label in [
            "grok-build",
            "the bearer",
            "the bearer-token",
            "eyj0123456",
            "the http label",
            "i̇-model",
        ] {
            assert!(!credential_shaped(label), "{label}");
        }
    }

    #[test]
    fn hour_labels_match_python() {
        let now = 4_102_444_800_000;
        assert_eq!(hour_label(1_790_867_100_000, now).as_deref(), Some("2026-10-01 15:00"));
        assert_eq!(hour_label(-1, now), None);
        assert_eq!(hour_label(now + 3_600_001, now), None);
    }

    #[test]
    fn a_model_or_provider_the_server_would_refuse_never_leaves() {
        assert_eq!(clean_model(Some(&json!("gpt-6.1-sol"))).as_deref(), Some("gpt-6.1-sol"));
        assert_eq!(clean_model(Some(&json!("https://example.com/m"))), None);
        assert_eq!(clean_provider(Some(&json!("sk-live-abc"))), None);
        assert_eq!(clean_provider(Some(&json!("Bearer token"))), None);
        assert_eq!(
            clean_provider(Some(&json!("opencode-go"))).as_deref(),
            Some("opencode-go")
        );
    }

    #[test]
    fn usage_evidence_preserves_the_append_checkpoint() {
        let mut print = Print::plain(150, 20, String::new(), String::new());
        let checkpoint = json!({"through": 100});
        print.path_key = Some("path-key".into());
        print.file_identity = Some("file-identity".into());
        print.append_state = Some(checkpoint.clone());
        print.unread_usage = Some(true);
        print.estimated_clock = Some(true);

        let encoded = print.to_json();
        assert_eq!(encoded["pathKey"], "path-key");
        assert_eq!(encoded["fileIdentity"], "file-identity");
        assert_eq!(encoded["appendState"], checkpoint);
        assert_eq!(encoded["unreadUsage"], true);
        assert_eq!(encoded["estimatedClock"], true);
    }

    #[test]
    fn iso_timestamps_read_as_python_reads_them() {
        assert_eq!(iso_ms("2026-10-01T15:05:00Z"), Some(1_790_867_100_000));
        assert_eq!(iso_ms("2026-10-01T15:05:00.123Z"), Some(1_790_867_100_123));
        assert_eq!(iso_ms("2026-10-01T17:05:00+02:00"), Some(1_790_867_100_000));
        assert_eq!(iso_ms("2026-10-01T15:05:00"), Some(1_790_867_100_000));
        assert_eq!(iso_ms("2026-10-01"), Some(1_790_812_800_000));
        assert_eq!(iso_ms("yesterday"), None);
        assert_eq!(iso_ms("2026-02-30T00:00:00Z"), None);
    }

    #[test]
    fn session_keys_use_the_published_namespace() {
        let full = session_hash("omp", Some("abc")).unwrap();
        assert_eq!(full.len(), 64);
        assert_eq!(session_key("omp", Some("abc")).unwrap(), full[..16]);
        assert_eq!(session_key("omp", Some("")), None);
    }

    #[test]
    fn iso_round_trip() {
        assert_eq!(iso_from_ms(1_790_867_100_123), "2026-10-01T15:05:00.123Z");
    }
}
