pub mod antigravity;

#[cfg(feature = "test-seams")]
pub mod seam {
    use std::cell::RefCell;
    use std::time::Instant;

    pub enum Chunk {
        Before(Instant),
        Read(Instant),
    }

    type ChunkHook = Box<dyn FnMut(Chunk)>;

    thread_local! {
        static CHUNK_HOOK: RefCell<Option<ChunkHook>> = const { RefCell::new(None) };
    }

    pub fn with_chunk_hook<T>(action: impl FnMut(Chunk) + 'static, run: impl FnOnce() -> T) -> T {
        struct Clear;

        impl Drop for Clear {
            fn drop(&mut self) {
                CHUNK_HOOK.with(|hook| *hook.borrow_mut() = None);
            }
        }

        CHUNK_HOOK.with(|hook| *hook.borrow_mut() = Some(Box::new(action)));
        let _clear = Clear;
        run()
    }

    fn fire(chunk: Chunk) {
        CHUNK_HOOK.with(|hook| {
            if let Some(action) = hook.borrow_mut().as_mut() {
                action(chunk);
            }
        });
    }

    pub(in crate::read) fn before_chunk(deadline: Instant) {
        fire(Chunk::Before(deadline));
    }

    pub(in crate::read) fn chunk_read(deadline: Instant) {
        fire(Chunk::Read(deadline));
    }
}
pub mod claude;
pub mod codex;
pub mod cursor;
pub(crate) mod decoded;
pub mod devin;
pub(crate) mod fast_hash;
pub mod grok;
pub mod kimi;
pub mod muse;
pub mod omp;
pub mod sqlite;
pub mod vibe;
pub mod zcode;

pub fn reader_revision(kind: &str) -> u16 {
    match kind {
        "devin" => devin::READER_REVISION,
        _ => 0,
    }
}

use crate::collector::{self, Collector, MAX_LINE_BYTES};
use crate::fsx;
use crate::util::{self, path_text};
use fast_hash::DualXxh64;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Default)]
pub struct LineBox {
    pub session: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub cwd: Option<String>,
    pub previous: Option<[f64; 4]>,
    pub(crate) codex_prefix: Option<DualXxh64>,
    plain_messages: bool,
    plain_message_tail: Option<(u64, Sha256)>,
    plain_message_cut: Option<u64>,
    plain_file_stamp: Option<codex::PlainFileStamp>,
    plain_message_verify: Option<(u64, String)>,
    plain_message_floor: Option<u64>,
    plain_message_mismatch: bool,
    plain_append_from: u64,
    pub codex_prefix_saved: Option<String>,
    pub codex_prefix_state_saved: Option<String>,
    pub codex_archive_fp: Option<String>,
    pub codex_archive_bind_saved: Option<String>,
    pub claude_pending: Option<claude::Pending>,
    pub offset: u64,
    pub message_from: u64,
    pub through: u64,
    pub restarted: bool,
    pub(crate) rebound: bool,
    pub line_ended: bool,
    pub claude_checkpoint: Option<String>,
    pub claude_previous: Option<String>,
    pub claude_retry: bool,
    pub omp_legacy_resume: bool,
    pub omp_track_recovered: bool,
    pub omp_recovered_offsets: Vec<u64>,
    pub omp_recovered_message_cut: bool,
    pub emitted_usage: bool,
    pub deduped_usage: bool,
}

impl LineBox {
    fn check_plain_message_verify(&mut self) {
        if let Some((verify_end, expected)) = &self.plain_message_verify
            && self.through >= *verify_end
        {
            let matched = self.through == *verify_end
                && self
                    .codex_prefix
                    .as_ref()
                    .is_some_and(|hasher| hasher.finish_hex() == *expected);
            if matched {
                self.plain_message_verify = None;
            } else {
                self.plain_message_mismatch = true;
            }
        }
    }

    fn complete_line(&mut self, through: u64, bytes: &[u8]) {
        if let Some(hasher) = self.codex_prefix.as_mut() {
            hasher.update(bytes);
            if self.plain_messages {
                note_plain_codex_hashed(bytes.len() as u64);
            }
        }
        self.plain_message_tail = None;
        self.through = through;
        self.check_plain_message_verify();
    }

    fn note_unterminated(&mut self, end: u64, tail: Option<Sha256>) {
        self.plain_message_tail = tail.map(|hasher| (end - self.through, hasher));
    }

    fn tail_hasher(&self, bytes: &[u8]) -> Option<Sha256> {
        self.plain_messages.then(|| {
            let mut hasher = Sha256::new();
            hasher.update(bytes);
            hasher
        })
    }

    fn save_plain_codex_messages(&self, collector: &mut Collector, key: &str, complete: bool) {
        if self.plain_messages
            && let Some(hasher) = &self.codex_prefix
        {
            let digest = hasher.finish_hex();
            let midstate = hasher.encode_midstate();
            let complete = complete && self.plain_message_cut.is_none() && self.plain_message_verify.is_none();
            let tail = self
                .plain_message_tail
                .as_ref()
                .filter(|_| complete)
                .map(|(len, tail)| util::UnterminatedTail {
                    len: *len,
                    digest: util::digest_hex(&tail.clone().finalize()),
                });
            let bind = self
                .plain_file_stamp
                .as_ref()
                .filter(|stamp| self.line_ended && self.through == stamp.size && tail.is_none())
                .and_then(|stamp| {
                    let current = collector.pending.get("codex")?.get(key)?;
                    if stamp.size != current.size {
                        return None;
                    }
                    codex::settled_bind(stamp, &current.head, &current.tail, self.through, &digest, &midstate)
                });
            let prefix = util::CodexMessagePrefix::v2(self.through, digest, midstate, bind, tail);
            let through = match &self.plain_message_verify {
                Some(_) => 0,
                None => self.plain_message_cut.unwrap_or(self.through),
            };
            collector.save_plain_codex_messages(key, through, prefix, complete, self.plain_message_floor);
        }
    }

    pub fn codex_state(&self) -> Value {
        self.checkpoint_state(false)
    }

    fn checkpoint_state(&self, plain_codex: bool) -> Value {
        let (prefix_hash, prefix_state, bind) = match self.codex_prefix.as_ref() {
            Some(hasher) => {
                let hash = hasher.finish_hex();
                let state = (!plain_codex).then(|| hasher.encode_midstate());
                let bind = state.as_deref().and_then(|state| {
                    self.codex_archive_fp
                        .as_deref()
                        .map(|fp| archive_bind(fp, self.through, &hash, state))
                });
                (Some(hash), state, bind)
            }
            None => (
                self.codex_prefix_saved.clone(),
                self.codex_prefix_state_saved.clone().filter(|_| !plain_codex),
                self.codex_archive_bind_saved.clone().filter(|_| !plain_codex),
            ),
        };
        let mut state = json!({
            "model": self.model,
            "provider": self.provider,
            "previous": self.previous.map(|p| p.to_vec()),
            "sessionDigest": self.session.as_deref().map(session_digest),
            "prefixHash": prefix_hash,
        });
        if let Some(map) = state.as_object_mut() {
            if let Some(prefix_state) = prefix_state {
                map.insert("prefixState".to_string(), Value::String(prefix_state));
            }
            if let Some(bind) = bind {
                map.insert("archiveBind".to_string(), Value::String(bind));
            }
        }
        state
    }

    pub fn restore_codex(&mut self, state: &Value) {
        let text = |key: &str, limit: usize| {
            state
                .get(key)
                .and_then(Value::as_str)
                .map(|t| util::prefix_chars(t, limit))
        };
        self.model = text("model", 200);
        self.provider = text("provider", 64);
        self.previous = state.get("previous").and_then(Value::as_array).and_then(|values| {
            let numbers: Vec<f64> = values.iter().filter_map(Value::as_f64).collect();
            (numbers.len() == 4 && numbers.iter().all(|n| n.is_finite() && *n >= 0.0))
                .then(|| [numbers[0], numbers[1], numbers[2], numbers[3]])
        });
        self.codex_prefix_saved = saved_hex64(state, "prefixHash");
        self.codex_prefix_state_saved = saved_prefix_state(state);
        self.codex_archive_bind_saved = saved_hex64(state, "archiveBind");
    }
}

pub fn session_digest(session: &str) -> String {
    util::sha256_hex(format!("aac-resume-v1:{session}").as_bytes())[..16].to_string()
}

fn archive_bind(archive_fp: &str, through: u64, prefix_hash: &str, prefix_state: &str) -> String {
    util::sha256_hex(format!("aac-archive-bind-v1:{archive_fp}:{through}:{prefix_hash}:{prefix_state}").as_bytes())
}

fn saved_hex64(state: &Value, key: &str) -> Option<String> {
    state
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .map(str::to_owned)
}

fn saved_prefix_state(state: &Value) -> Option<String> {
    state
        .get("prefixState")
        .and_then(Value::as_str)
        .filter(|text| DualXxh64::is_midstate(text))
        .map(str::to_owned)
}

fn resume_midstate<R: Read + Seek>(reader: &mut R, offset: u64, skip: u64, state: &str) -> Option<DualXxh64> {
    let tail_len = DualXxh64::tail_len(skip);
    let mut tail = [0u8; 32];
    reader.seek(SeekFrom::Start(offset + skip - tail_len as u64)).ok()?;
    reader.read_exact(&mut tail[..tail_len]).ok()?;
    DualXxh64::resume(state, &tail[..tail_len]).filter(|hasher| hasher.total_len() == skip)
}

static WARM_SEEKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[doc(hidden)]
pub fn warm_midstate_resumes() -> u64 {
    WARM_SEEKS.load(std::sync::atomic::Ordering::Relaxed)
}

std::thread_local! {
    static PLAIN_CODEX_PREFIX_BYTES_HASHED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[doc(hidden)]
pub fn plain_codex_prefix_bytes_hashed() -> u64 {
    PLAIN_CODEX_PREFIX_BYTES_HASHED.with(std::cell::Cell::get)
}

pub(super) fn note_plain_codex_hashed(bytes: u64) {
    PLAIN_CODEX_PREFIX_BYTES_HASHED.with(|count| count.set(count.get() + bytes));
}

struct HashWriter<'a>(&'a mut DualXxh64);

impl Write for HashWriter<'_> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.0.update(buffer);
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    Ok,
    Cut,
    Unreadable,
}

pub type Parse = fn(&str, &mut Collector, &str, &str, &mut LineBox);
pub type Flush = fn(&mut Collector, &str, &str, &mut LineBox);

pub fn newest_first(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut stamped: Vec<(i128, String, PathBuf)> = paths
        .iter()
        .filter_map(|p| match std::fs::metadata(p) {
            Ok(m) => Some((util::mtime_ns(&m), path_text(p), p.clone())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => Some((i128::MIN, path_text(p), p.clone())),
        })
        .collect();
    stamped.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    stamped.into_iter().map(|(_, _, p)| p).collect()
}

pub fn gone(path: &Path) -> bool {
    matches!(
        std::fs::symlink_metadata(path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound
    )
}

pub fn note_oversized(collector: &mut Collector, kind: &str, filekey: &str, chunk: &[u8]) {
    let prefix = String::from_utf8_lossy(&chunk[..chunk.len().min(512)]);
    let prefix = prefix.trim_start_matches('\u{feff}');
    let record_type = envelope_type(prefix);
    let carries = match kind {
        "muse" => {
            let compact: String = prefix.chars().filter(|c| !c.is_whitespace()).collect();
            compact.contains("\"children\":")
        }
        "codex" => codex::oversized_may_carry_usage(record_type.as_deref()),
        "claude" => record_type.is_none() || record_type.as_deref() == Some("assistant"),
        "omp" => omp_oversized_may_carry_usage(prefix),
        _ => true,
    };
    if carries {
        collector.usage_partial.insert(kind.to_string());
        collector.set_pending(kind, filekey, |print| {
            print.usage_skipped = Some(true);
            if kind == "omp" {
                print.omp_oversized_checked = true;
            }
            if kind == "codex" {
                print.codex_oversized_checked = true;
            }
        });
    }
}

#[derive(Clone, Copy)]
enum OmpPrefixField<'a> {
    Plain(&'a str),
    NonString,
    Unknown,
}

struct JsonPrefix<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonPrefix<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            bytes: text.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && matches!(self.bytes[self.pos], b' ' | b'\t' | b'\r' | b'\n') {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn take(&mut self, byte: u8) -> bool {
        if self.peek() == Some(byte) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn take_literal(&mut self, word: &[u8]) -> bool {
        if self.bytes.get(self.pos..self.pos + word.len()) == Some(word) {
            self.pos += word.len();
            true
        } else {
            false
        }
    }

    fn read_string(&mut self) -> Option<Option<&'a str>> {
        if !self.take(b'"') {
            return None;
        }
        let start = self.pos;
        let mut escaped = false;
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b'\\' => {
                    escaped = true;
                    self.pos += 2;
                    if self.pos > self.bytes.len() {
                        return None;
                    }
                }
                b'"' => {
                    let end = self.pos;
                    self.pos += 1;
                    return Some(
                        (!escaped)
                            .then_some(&self.bytes[start..end])
                            .and_then(|slice| std::str::from_utf8(slice).ok()),
                    );
                }
                _ => self.pos += 1,
            }
        }
        None
    }

    fn read_field(&mut self) -> Option<OmpPrefixField<'a>> {
        self.skip_ws();
        if self.peek() == Some(b'"') {
            self.read_string().map(|value| match value {
                Some(text) => OmpPrefixField::Plain(text),
                None => OmpPrefixField::Unknown,
            })
        } else if self.skip_value(0) {
            Some(OmpPrefixField::NonString)
        } else {
            None
        }
    }

    fn skip_value(&mut self, depth: usize) -> bool {
        self.skip_ws();
        if depth > 8 {
            return false;
        }
        match self.peek() {
            Some(b'"') => self.read_string().is_some(),
            Some(b'{') => {
                self.pos += 1;
                self.skip_ws();
                if self.take(b'}') {
                    return true;
                }
                loop {
                    if self.read_string().is_none() {
                        return false;
                    }
                    self.skip_ws();
                    if !self.take(b':') || !self.skip_value(depth + 1) {
                        return false;
                    }
                    self.skip_ws();
                    if self.take(b',') {
                        self.skip_ws();
                        continue;
                    }
                    return self.take(b'}');
                }
            }
            Some(b'[') => {
                self.pos += 1;
                self.skip_ws();
                if self.take(b']') {
                    return true;
                }
                loop {
                    if !self.skip_value(depth + 1) {
                        return false;
                    }
                    self.skip_ws();
                    if self.take(b',') {
                        self.skip_ws();
                        continue;
                    }
                    return self.take(b']');
                }
            }
            Some(b't') => self.take_literal(b"true"),
            Some(b'f') => self.take_literal(b"false"),
            Some(b'n') => self.take_literal(b"null"),
            Some(b'-' | b'0'..=b'9') => {
                while self
                    .peek()
                    .is_some_and(|b| matches!(b, b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9'))
                {
                    self.pos += 1;
                }
                self.peek()
                    .is_some_and(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n' | b',' | b'}' | b']'))
            }
            _ => false,
        }
    }
}

fn mark_omp_oversized_skipped(collector: &mut Collector, filekey: &str) {
    collector.usage_partial.insert("omp".to_string());
    collector.set_pending("omp", filekey, |print| {
        print.usage_skipped = Some(true);
        print.omp_oversized_checked = true;
    });
}

pub(super) fn omp_oversized_may_carry_usage(prefix: &str) -> bool {
    let mut parser = JsonPrefix::new(prefix);
    parser.skip_ws();
    if !parser.take(b'{') {
        return true;
    }
    let mut top_type: Option<OmpPrefixField<'_>> = None;
    let mut message_not_object = false;
    let mut message_role: Option<OmpPrefixField<'_>> = None;
    loop {
        parser.skip_ws();
        if parser.take(b'}') {
            break;
        }
        let Some(key) = parser.read_string() else {
            break;
        };
        parser.skip_ws();
        if !parser.take(b':') {
            break;
        }
        parser.skip_ws();
        match key {
            Some("type") => {
                let Some(field) = parser.read_field() else {
                    break;
                };
                top_type = Some(field);
            }
            Some("message") => {
                if parser.take(b'{') {
                    let mut closed = false;
                    loop {
                        parser.skip_ws();
                        if parser.take(b'}') {
                            closed = true;
                            break;
                        }
                        let Some(sub_key) = parser.read_string() else {
                            break;
                        };
                        parser.skip_ws();
                        if !parser.take(b':') {
                            break;
                        }
                        parser.skip_ws();
                        if sub_key == Some("role") {
                            let Some(field) = parser.read_field() else {
                                break;
                            };
                            message_role = Some(field);
                        } else if !parser.skip_value(0) {
                            break;
                        }
                        parser.skip_ws();
                        if parser.take(b',') {
                            continue;
                        }
                        if parser.take(b'}') {
                            closed = true;
                        }
                        break;
                    }
                    if !closed {
                        break;
                    }
                } else if parser.skip_value(0) {
                    message_not_object = true;
                } else {
                    break;
                }
            }
            _ => {
                if !parser.skip_value(0) {
                    break;
                }
            }
        }
        parser.skip_ws();
        if !parser.take(b',') {
            break;
        }
    }
    let non_message_type = matches!(top_type, Some(OmpPrefixField::NonString))
        || matches!(top_type, Some(OmpPrefixField::Plain(t)) if t != "message");
    let non_assistant_role = matches!(message_role, Some(OmpPrefixField::NonString))
        || matches!(message_role, Some(OmpPrefixField::Plain(r)) if r != "assistant");
    !(non_message_type || message_not_object || non_assistant_role)
}

fn envelope_type(text: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0usize;
    let skip_ws = |i: &mut usize| {
        while *i < chars.len() && chars[*i].is_whitespace() {
            *i += 1;
        }
    };
    let literal = |i: &mut usize, word: &str| -> bool {
        let w: Vec<char> = word.chars().collect();
        if chars.len() >= *i + w.len() && chars[*i..*i + w.len()] == w[..] {
            *i += w.len();
            true
        } else {
            false
        }
    };
    let key = |i: &mut usize, name: &str| -> bool {
        let mut j = *i;
        if !literal(&mut j, &format!("\"{name}\"")) {
            return false;
        }
        skip_ws(&mut j);
        if !literal(&mut j, ":") {
            return false;
        }
        skip_ws(&mut j);
        *i = j;
        true
    };
    let string = |i: &mut usize, nonempty: bool| -> Option<String> {
        let mut j = *i;
        if !literal(&mut j, "\"") {
            return None;
        }
        let begin = j;
        while j < chars.len() && chars[j] != '"' && chars[j] != '\\' {
            j += 1;
        }
        if j >= chars.len() || chars[j] != '"' || (nonempty && j == begin) {
            return None;
        }
        let value: String = chars[begin..j].iter().collect();
        *i = j + 1;
        Some(value)
    };
    skip_ws(&mut i);
    if !literal(&mut i, "{") {
        return None;
    }
    skip_ws(&mut i);
    let mut j = i;
    if key(&mut j, "timestamp") && string(&mut j, false).is_some() {
        skip_ws(&mut j);
        if literal(&mut j, ",") {
            skip_ws(&mut j);
            i = j;
        }
    }
    let mut j = i;
    if key(&mut j, "ordinal") {
        let begin = j;
        while j < chars.len() && chars[j].is_ascii_digit() {
            j += 1;
        }
        if j > begin {
            skip_ws(&mut j);
            if literal(&mut j, ",") {
                skip_ws(&mut j);
                i = j;
            }
        }
    }
    if !key(&mut i, "type") {
        return None;
    }
    string(&mut i, true)
}

pub fn read_lines<R: Read>(
    collector: &mut Collector,
    kind: &str,
    reader: R,
    filekey: &str,
    parse: Parse,
    flush: Option<Flush>,
    line_box: &mut LineBox,
) -> Outcome {
    read_lines_observed(collector, kind, (reader, None), filekey, parse, flush, line_box)
}

fn read_lines_observed<R: Read>(
    collector: &mut Collector,
    kind: &str,
    source: (R, Option<&mut codex::PlainBodyRead>),
    filekey: &str,
    parse: Parse,
    flush: Option<Flush>,
    line_box: &mut LineBox,
) -> Outcome {
    let (reader, body) = source;
    let mut reader = BufReader::with_capacity(1 << 16, reader);
    let mut uncommitted = None;
    let outcome = read_buffered_lines(
        collector,
        kind,
        (&mut reader, body.is_some().then_some(&mut uncommitted)),
        filekey,
        parse,
        flush,
        line_box,
    );
    if let Some(body) = body
        && let Some(mut observed) = uncommitted.or_else(|| line_box.codex_prefix.clone())
    {
        observed.update(reader.buffer());
        body.record_full_read(observed);
    }
    outcome
}

fn observe_uncommitted_line(
    observed: &mut Option<&mut Option<DualXxh64>>,
    prefix: impl FnOnce() -> Option<DualXxh64>,
    bytes: &[u8],
) {
    if let Some(observed) = observed.as_deref_mut()
        && let Some(mut hash) = prefix()
    {
        hash.update(bytes);
        *observed = Some(hash);
    }
}

fn read_buffered_lines<R: BufRead>(
    collector: &mut Collector,
    kind: &str,
    source: (&mut R, Option<&mut Option<DualXxh64>>),
    filekey: &str,
    parse: Parse,
    flush: Option<Flush>,
    line_box: &mut LineBox,
) -> Outcome {
    let (mut reader, mut observed) = source;
    let mut offset: u64 = line_box.through;
    let mut chunk = Vec::with_capacity(4096);
    loop {
        #[cfg(feature = "test-seams")]
        seam::before_chunk(collector.deadline());
        if collector.expired() {
            collector.truncated = true;
            return Outcome::Cut;
        }
        chunk.clear();
        let read = match (&mut reader)
            .take((MAX_LINE_BYTES + 2) as u64)
            .read_until(b'\n', &mut chunk)
        {
            Ok(read) => read,
            Err(error) => {
                if !chunk.is_empty() {
                    observe_uncommitted_line(&mut observed, || line_box.codex_prefix.clone(), &chunk);
                }
                if stopped_at_the_deadline(collector, &error) {
                    collector.truncated = true;
                    return Outcome::Cut;
                }
                return Outcome::Unreadable;
            }
        };
        if read == 0 {
            break;
        }
        #[cfg(feature = "test-seams")]
        seam::chunk_read(collector.deadline());
        let start = offset;
        offset += read as u64;
        line_box.line_ended = chunk.ends_with(b"\n");
        let body = if chunk.ends_with(b"\n") {
            &chunk[..chunk.len() - 1]
        } else {
            &chunk[..]
        };
        if body.len() > MAX_LINE_BYTES {
            let mut omp_scanner = if kind == "omp" {
                let mut scanner = omp::OmpOversizedLineScanner::new();
                scanner.feed(body);
                Some(scanner)
            } else {
                note_oversized(collector, kind, filekey, &chunk);
                None
            };
            let mut skipped_hash = line_box.codex_prefix.clone();
            let mut skipped_message_bytes = if line_box.plain_messages { chunk.len() as u64 } else { 0 };
            let mut skipped_tail = line_box.tail_hasher(&chunk);
            if let Some(hasher) = skipped_hash.as_mut() {
                hasher.update(&chunk);
            }
            while !chunk.ends_with(b"\n") {
                #[cfg(feature = "test-seams")]
                seam::before_chunk(collector.deadline());
                if collector.expired() {
                    observe_uncommitted_line(&mut observed, || skipped_hash.take(), &[]);
                    collector.truncated = true;
                    return Outcome::Cut;
                }
                chunk.clear();
                match (&mut reader)
                    .take((MAX_LINE_BYTES + 2) as u64)
                    .read_until(b'\n', &mut chunk)
                {
                    Ok(0) => break,
                    Ok(read) => {
                        #[cfg(feature = "test-seams")]
                        seam::chunk_read(collector.deadline());
                        offset += read as u64;
                        if let Some(scanner) = omp_scanner.as_mut() {
                            let part = chunk.strip_suffix(b"\n").unwrap_or(&chunk);
                            scanner.feed(part);
                        }
                        if line_box.plain_messages {
                            skipped_message_bytes += chunk.len() as u64;
                        }
                        if let Some(hasher) = skipped_tail.as_mut() {
                            hasher.update(&chunk);
                        }
                        if let Some(hasher) = skipped_hash.as_mut() {
                            hasher.update(&chunk);
                        }
                    }
                    Err(error) => {
                        observe_uncommitted_line(&mut observed, || skipped_hash.take(), &chunk);
                        if stopped_at_the_deadline(collector, &error) {
                            collector.truncated = true;
                            return Outcome::Cut;
                        }
                        return Outcome::Unreadable;
                    }
                }
            }
            if let Some(scanner) = omp_scanner {
                match scanner.finish() {
                    omp::OmpOversizedOutcome::CleanNonUsage => {}
                    omp::OmpOversizedOutcome::RecoveredClean {
                        joined_offset_in_line,
                        record,
                    } => {
                        if line_box.omp_track_recovered {
                            line_box.omp_recovered_offsets.push(start + joined_offset_in_line);
                        }
                        if !line_box.omp_legacy_resume {
                            line_box.offset = start + joined_offset_in_line;
                            let saved_message_from = line_box.message_from;
                            if line_box.omp_track_recovered {
                                line_box.message_from = 0;
                            }
                            omp::parse_recovered_record(&record, collector, kind, filekey, line_box);
                            line_box.message_from = saved_message_from;
                        }
                    }
                    omp::OmpOversizedOutcome::Partial { recovered } => {
                        mark_omp_oversized_skipped(collector, filekey);
                        if let Some((joined_offset_in_line, record)) = recovered {
                            if line_box.omp_track_recovered {
                                line_box.omp_recovered_offsets.push(start + joined_offset_in_line);
                            }
                            if !line_box.omp_legacy_resume {
                                line_box.offset = start + joined_offset_in_line;
                                let saved_message_from = line_box.message_from;
                                if line_box.omp_track_recovered {
                                    line_box.message_from = 0;
                                }
                                omp::parse_recovered_record(&record, collector, kind, filekey, line_box);
                                line_box.message_from = saved_message_from;
                            }
                        }
                    }
                }
            }
            line_box.line_ended = chunk.ends_with(b"\n");
            if line_box.line_ended {
                if skipped_message_bytes > 0 {
                    note_plain_codex_hashed(skipped_message_bytes);
                }
                line_box.through = offset;
                line_box.codex_prefix = skipped_hash;
                line_box.plain_message_tail = None;
                line_box.check_plain_message_verify();
                if line_box.plain_message_mismatch {
                    return Outcome::Cut;
                }
            } else {
                observe_uncommitted_line(&mut observed, || skipped_hash.take(), &[]);
                line_box.note_unterminated(offset, skipped_tail);
            }
            collector.count_line();
            if collector.row_cap {
                return Outcome::Cut;
            }
            continue;
        }
        if line_box.omp_legacy_resume {
            if line_box.line_ended {
                line_box.through = offset;
            }
            collector.count_line();
            continue;
        }
        let line: Cow<'_, str> = match std::str::from_utf8(&chunk) {
            Ok(line) => Cow::Borrowed(line),
            Err(_) if kind == "omp" => Cow::Owned(String::from_utf8_lossy(&chunk).into_owned()),
            Err(_) => {
                if line_box.line_ended {
                    line_box.complete_line(offset, &chunk);
                    if line_box.plain_message_mismatch {
                        return Outcome::Cut;
                    }
                } else {
                    observe_uncommitted_line(&mut observed, || line_box.codex_prefix.clone(), &chunk);
                    line_box.note_unterminated(offset, line_box.tail_hasher(&chunk));
                }
                continue;
            }
        };
        line_box.offset = start;
        parse(line.trim_start_matches('\u{feff}'), collector, kind, filekey, line_box);
        if line_box.claude_retry {
            return Outcome::Cut;
        }
        if line_box.line_ended {
            line_box.complete_line(offset, &chunk);
            if line_box.plain_message_mismatch {
                return Outcome::Cut;
            }
        } else {
            observe_uncommitted_line(&mut observed, || line_box.codex_prefix.clone(), &chunk);
            line_box.note_unterminated(offset, line_box.tail_hasher(&chunk));
        }
        collector.count_line();
        if collector.row_cap {
            return Outcome::Cut;
        }
    }
    if let Some(flush) = flush {
        flush(collector, kind, filekey, line_box);
    }
    Outcome::Ok
}

pub fn read_file(
    collector: &mut Collector,
    kind: &str,
    path: &Path,
    filekey: &str,
    parse: Parse,
    flush: Option<Flush>,
) -> Outcome {
    let mut line_box = LineBox::default();
    read_file_with(collector, kind, path, filekey, parse, flush, &mut line_box)
}

pub fn read_file_with(
    collector: &mut Collector,
    kind: &str,
    path: &Path,
    filekey: &str,
    parse: Parse,
    flush: Option<Flush>,
    line_box: &mut LineBox,
) -> Outcome {
    if line_box.omp_legacy_resume {
        return read_into(collector, kind, path, filekey, parse, flush, line_box);
    }
    let from = append_from(collector, kind, path, filekey, line_box);
    let mut outcome = read_into(collector, kind, path, filekey, parse, flush, line_box);
    let mut saved_from = from.max(line_box.plain_append_from);
    if line_box.claude_retry {
        *line_box = LineBox::default();
        outcome = read_into(collector, kind, path, filekey, parse, flush, line_box);
        saved_from = 0;
    }
    if outcome == Outcome::Ok {
        save_append(collector, kind, path, filekey, line_box, saved_from);
        if saved_from == 0 {
            collector.read_whole(kind, filekey);
        } else {
            collector.read_extend(kind, filekey);
        }
    }
    outcome
}

fn append_checkpoint<'a>(
    collector: &'a Collector,
    kind: &str,
    key: &str,
) -> Option<(&'a crate::prior::PriorKindMap, &'a crate::prior::PriorPrint, u64)> {
    if collector.capture.is_some()
        || collector.skip.is_some()
        || !collector.store_incremental
        || collector.evidence_backfill(kind, key)
    {
        return None;
    }
    let prior_map = collector.prior_kind(kind)?;
    let prior = prior_map.get_str(key)?;
    if prior.usage_skip_predates_classifier(kind) {
        return None;
    }
    let current = collector.pending.get(kind)?.get(key)?;
    let size = prior.size()?;
    if !prior.has_file_identity()
        || size == 0
        || size >= current.size
        || !current
            .file_identity
            .as_deref()
            .is_some_and(|identity| prior.file_identity_eq_str(identity))
        || !current
            .path_key
            .as_deref()
            .is_some_and(|path_key| prior.path_key_eq(path_key))
        || !prior_map.append_state_has_ends(prior)
    {
        return None;
    }
    Some((prior_map, prior, size))
}

fn append_from(collector: &Collector, kind: &str, path: &Path, key: &str, line: &mut LineBox) -> u64 {
    if kind == "codex" || collector.messages_wanted || path_text(path).ends_with(".zst") {
        return 0;
    }
    let Some((prior_map, prior, size)) = append_checkpoint(collector, kind, key) else {
        return 0;
    };
    let Ok(mut file) = fsx::open_regular(path) else {
        return 0;
    };
    if end_hashes(&mut file, size).is_none_or(|(h, t)| !prior_map.append_state_head_tail_match(prior, &h, &t)) {
        return 0;
    }
    let Some(parser) = prior_map.append_state_parser_value(prior) else {
        return 0;
    };
    line.restore_codex(&parser);
    line.claude_previous = parser["claudeLast"].as_str().map(str::to_owned);
    line.through = size;
    size
}

fn prepare_plain_append(collector: &Collector, key: &str, file: &mut std::fs::File, line: &mut LineBox) -> Option<()> {
    let (prior_map, prior, size) = append_checkpoint(collector, "codex", key)?;
    let parser = prior_map.append_state_parser_value(prior)?;
    let expected = parser["prefixHash"].as_str()?;
    if collector.messages_wanted {
        if prior.msg_through() != Some(size) {
            return None;
        }
        let head = prior.msg_head()?.to_hex_string();
        let saved = util::CodexMessagePrefix::from_complete(size, &head)?;
        if saved.digest != expected || saved.midstate.is_none() || saved.tail.is_some() {
            return None;
        }
    }
    if !codex::line_boundary_ok(file, size) {
        return None;
    }
    let prefix = codex::read_range_hash(file, 0, size, collector)?;
    note_plain_codex_hashed(size);
    if prefix.finish_hex() != expected {
        return None;
    }
    line.restore_codex(&parser);
    line.codex_prefix = Some(prefix);
    line.through = size;
    line.plain_append_from = size;
    Some(())
}

fn end_hashes(file: &mut std::fs::File, size: u64) -> Option<(String, String)> {
    let mut buffer = [0; 256];
    let sample = &mut buffer[..size.min(256) as usize];
    file.seek(SeekFrom::Start(0)).ok()?;
    file.read_exact(sample).ok()?;
    let head = util::sha256_hex(sample);
    file.seek(SeekFrom::Start(size.saturating_sub(256))).ok()?;
    file.read_exact(sample).ok()?;
    Some((head, util::sha256_hex(sample)))
}

fn save_append(collector: &mut Collector, kind: &str, path: &Path, key: &str, line: &LineBox, from: u64) {
    collector.save_append_state(kind, key, from, |print| {
        (line.line_ended
            && line.through == print.size
            && !path_text(path).ends_with(".zst")
            && print.file_identity.is_some())
        .then(|| {
            let (head, tail) = fsx::open_regular(path)
                .ok()
                .and_then(|mut file| end_hashes(&mut file, print.size))?;
            let mut parser = line.checkpoint_state(codex::is_plain(kind, path));
            if let Some(key) = &line.claude_checkpoint {
                parser["claudeLast"] = json!(key);
            }
            Some(json!({
                "head": head, "tail": tail, "parser": parser,
            }))
        })
        .flatten()
    });
}

pub fn read_into(
    collector: &mut Collector,
    kind: &str,
    path: &Path,
    filekey: &str,
    parse: Parse,
    flush: Option<Flush>,
    line_box: &mut LineBox,
) -> Outcome {
    let mut outcome = read_into_inner(collector, kind, path, filekey, parse, flush, line_box);
    if kind == "codex"
        && !filekey.is_empty()
        && !line_box.rebound
        && matches!(outcome, Outcome::Ok | Outcome::Cut)
        && !codex::still_holds(path, filekey, noted_file_identity(collector, filekey).as_deref())
    {
        line_box.rebound = true;
        outcome = Outcome::Unreadable;
    }
    if matches!(outcome, Outcome::Ok | Outcome::Unreadable)
        && kind == "codex"
        && let Some(cache) = &collector.decoded
    {
        cache.remove_finished(filekey);
    }
    outcome
}

fn noted_file_identity(collector: &Collector, filekey: &str) -> Option<String> {
    collector.pending.get("codex")?.get(filekey)?.file_identity.clone()
}

fn read_into_inner(
    collector: &mut Collector,
    kind: &str,
    path: &Path,
    filekey: &str,
    parse: Parse,
    flush: Option<Flush>,
    line_box: &mut LineBox,
) -> Outcome {
    let keyed_codex = kind == "codex" && !filekey.is_empty();
    let Ok(mut file) = fsx::open_regular(path) else {
        line_box.rebound = keyed_codex;
        return Outcome::Unreadable;
    };
    let plain_codex = codex::is_plain(kind, path);
    let before = (plain_codex || keyed_codex).then(|| codex::file_stamp(&file)).flatten();
    if keyed_codex {
        let noted = noted_file_identity(collector, filekey);
        if !codex::opened_as(&file, path, filekey, noted.as_deref(), before, collector.deadline()) {
            line_box.rebound = true;
            return Outcome::Unreadable;
        }
        if file.seek(SeekFrom::Start(0)).is_err() {
            return Outcome::Unreadable;
        }
        #[cfg(feature = "test-seams")]
        codex::seam::peeked(path);
    }
    let mut body = if let Some(before) = before.filter(|_| keyed_codex && plain_codex) {
        let size = collector
            .pending
            .get(kind)
            .and_then(|prints| prints.get(filekey))
            .map_or(before.size, |print| print.size);
        if size > before.size {
            line_box.rebound = true;
            return Outcome::Unreadable;
        }
        Some(codex::PlainBodyRead::new(size))
    } else {
        None
    };
    if let Some(body) = body.as_mut() {
        if line_box.through == 0 {
            let _ = prepare_plain_append(collector, filekey, &mut file, line_box);
        } else {
            let prefix = line_box.codex_prefix_saved.as_deref().and_then(|expected| {
                codex::read_range_hash(&mut file, 0, line_box.through, collector)
                    .filter(|prefix| prefix.finish_hex() == expected)
            });
            if let Some(prefix) = prefix {
                line_box.codex_prefix = Some(prefix.clone());
                body.seed_prefix(prefix);
            } else if !collector.expired() {
                *line_box = LineBox {
                    restarted: true,
                    ..LineBox::default()
                };
            }
        }
        if collector.expired() {
            collector.truncated = true;
            return Outcome::Cut;
        }
    }
    let outcome = read_open_file(
        collector,
        kind,
        (path, &mut file, body.as_mut()),
        filekey,
        parse,
        flush,
        line_box,
    );
    if let Some(before) = before {
        let after = codex::file_stamp(&file);
        let unchanged = after == Some(before);
        if keyed_codex
            && !unchanged
            && !body
                .as_ref()
                .zip(after)
                .is_some_and(|(body, after)| body.verifies_growth(&mut file, before, after, collector))
        {
            line_box.rebound = true;
            return Outcome::Unreadable;
        }
        if plain_codex && unchanged && outcome == Outcome::Ok {
            line_box.plain_file_stamp = Some(before);
        }
    }
    outcome
}

fn read_open_file(
    collector: &mut Collector,
    kind: &str,
    source: (&Path, &mut std::fs::File, Option<&mut codex::PlainBodyRead>),
    filekey: &str,
    parse: Parse,
    flush: Option<Flush>,
    line_box: &mut LineBox,
) -> Outcome {
    let (path, file, mut body) = source;
    let plain_codex = codex::is_plain(kind, path);
    let initial_skip = line_box.through;
    let initial_append =
        collector.store_incremental && initial_skip > 0 && collector.resume_point(kind, filekey).0 != initial_skip;
    let mut restored_plain: Option<DualXxh64> = None;
    let mut inline_verify = false;
    if plain_codex {
        if line_box.plain_append_from > 0 && collector.messages_wanted {
            line_box.message_from = initial_skip;
        } else if initial_append && !collector.messages_wanted {
            let preserved = collector.prior_print("codex", filekey).and_then(|prior| {
                let through = prior.msg_through().filter(|t| *t == initial_skip)?;
                let head = prior.msg_head()?.to_hex_string();
                let prefix = util::CodexMessagePrefix::from_complete(through, &head)?;
                if prefix.tail.is_some() {
                    return None;
                }
                let midstate = prefix.midstate.as_deref()?;
                codex::resume_plain_midstate(file, initial_skip, &prefix.digest, midstate)?;
                Some(util::CodexMessagePrefix::v2(
                    initial_skip,
                    prefix.digest,
                    midstate.to_owned(),
                    None,
                    None,
                ))
            });
            if let Some(prefix) = preserved {
                collector.set_pending("codex", filekey, |print| {
                    print.set_codex_message_cursor(initial_skip, prefix, false);
                });
            } else {
                collector.restore_plain_codex_messages(filekey, file, None);
            }
            line_box.message_from = collector
                .pending
                .get(kind)
                .and_then(|m| m.get(filekey))
                .and_then(|p| p.msg_through)
                .unwrap_or(0);
        } else if let Some(floor) = collector
            .codex_message_floor(filekey)
            .filter(|_| initial_skip == 0 && !line_box.restarted)
        {
            collector.keep_prior_message_cursor(filekey);
            line_box.plain_message_floor = Some(floor);
            line_box.message_from = floor;
        } else if initial_skip == 0 && collector.messages_wanted && !line_box.restarted {
            let candidate = collector.prior_print("codex", filekey).and_then(|prior| {
                let current_size = collector.pending.get("codex")?.get(filekey)?.size;
                let through = prior.msg_through().filter(|t| *t > 0 && *t <= current_size)?;
                if prior.has_file_identity()
                    && !file
                        .metadata()
                        .ok()
                        .and_then(|meta| fsx::opened_identity(file, &meta))
                        .is_some_and(|(device, inode)| prior.file_identity_eq_pair(device, inode))
                {
                    return None;
                }
                let prefix = prior
                    .codex_message_prefix()
                    .cloned()
                    .or_else(|| util::CodexMessagePrefix::from_complete(through, &prior.msg_head()?.to_hex_string()))?;
                if prefix.end != through || prefix.midstate.is_none() {
                    return None;
                }
                if !codex::line_boundary_ok(file, through) {
                    return None;
                }
                Some((through, prefix.digest))
            });
            if let Some((through, digest)) = candidate {
                line_box.message_from = through;
                line_box.plain_message_verify = Some((through, digest));
                inline_verify = true;
            } else {
                restored_plain = collector.restore_plain_codex_messages(filekey, file, None);
                line_box.message_from = collector
                    .pending
                    .get(kind)
                    .and_then(|m| m.get(filekey))
                    .and_then(|p| p.msg_through)
                    .unwrap_or(0);
            }
        } else {
            restored_plain = collector.restore_plain_codex_messages(filekey, file, line_box.codex_prefix.as_ref());
            let floor = collector
                .codex_message_floor(filekey)
                .filter(|floor| initial_skip > 0 && !line_box.restarted && *floor >= initial_skip);
            if let Some(floor) = floor {
                collector.keep_prior_message_cursor(filekey);
                line_box.plain_message_floor = Some(floor);
                line_box.message_from = floor;
            } else {
                let message_from = collector
                    .pending
                    .get(kind)
                    .and_then(|m| m.get(filekey))
                    .and_then(|p| p.msg_through)
                    .unwrap_or(0);
                if collector.messages_wanted && message_from < line_box.through {
                    *line_box = LineBox {
                        restarted: true,
                        ..LineBox::default()
                    };
                }
                line_box.message_from = message_from;
            }
        }
    } else {
        line_box.message_from = collector
            .pending
            .get(kind)
            .and_then(|m| m.get(filekey))
            .and_then(|p| p.msg_through)
            .unwrap_or(0);
    }
    let message_from = line_box.message_from;
    let compressed = kind == "codex" && path_text(path).ends_with(".jsonl.zst");
    let skip = line_box.through;
    if plain_codex {
        line_box.plain_messages = collector.wants_plain_messages(kind, filekey);
        if line_box.plain_messages && line_box.codex_prefix.is_none() {
            line_box.codex_prefix = if skip == 0 {
                Some(DualXxh64::new())
            } else if let Some(hasher) = restored_plain.filter(|h| h.total_len() == skip) {
                Some(hasher)
            } else if let Some((hasher, _)) = codex::dual_prefix_hasher(file, skip, 0, collector.deadline()) {
                Some(hasher)
            } else if collector.expired() {
                collector.truncated = true;
                return Outcome::Cut;
            } else {
                return Outcome::Unreadable;
            };
        }
        if file.seek(SeekFrom::Start(0)).is_err() {
            return Outcome::Unreadable;
        }
    }
    let track_plain_usage = body.is_some();
    if skip == 0 {
        if track_plain_usage && line_box.codex_prefix.is_none() {
            line_box.codex_prefix = Some(DualXxh64::new());
        }
        if compressed {
            line_box.codex_prefix = Some(DualXxh64::new());
            line_box.codex_prefix_saved = None;
            line_box.codex_prefix_state_saved = None;
            line_box.codex_archive_fp = None;
            line_box.codex_archive_bind_saved = None;
            let Ok(decoder) = zstd::stream::read::Decoder::new(UntilDeadline::over(&mut *file, collector)) else {
                note_unreadable_log(collector, path);
                return Outcome::Unreadable;
            };
            let outcome = read_lines(collector, kind, decoder, filekey, parse, flush, line_box);
            if outcome == Outcome::Unreadable {
                note_unreadable_log(collector, path);
            }
            return outcome;
        }
        let limit = body.as_ref().map_or(u64::MAX, |body| body.end());
        let outcome = read_lines_observed(
            collector,
            kind,
            ((&mut *file).take(limit), body.as_deref_mut()),
            filekey,
            parse,
            flush,
            line_box,
        );
        if inline_verify
            && (line_box.plain_message_mismatch || (outcome == Outcome::Ok && line_box.plain_message_verify.is_some()))
        {
            collector.drop_file_rows(&HashSet::from([filekey.to_owned()]));
            collector.set_pending("codex", filekey, |print| {
                print.msg_through = None;
                print.msg_head = None;
                print.codex_message_prefix = None;
            });
            *line_box = LineBox {
                restarted: true,
                codex_prefix: Some(DualXxh64::new()),
                plain_messages: true,
                ..LineBox::default()
            };
            if file.seek(SeekFrom::Start(0)).is_err() {
                return Outcome::Unreadable;
            }
            return read_lines_observed(
                collector,
                kind,
                (file.take(limit), body),
                filekey,
                parse,
                flush,
                line_box,
            );
        }
        return outcome;
    }
    if kind == "omp" && line_box.omp_legacy_resume {
        let size = file.metadata().map(|m| m.len()).unwrap_or(0);
        if skip > size || file.seek(SeekFrom::Start(skip)).is_err() {
            return Outcome::Unreadable;
        }
        return read_lines(collector, kind, file, filekey, parse, flush, line_box);
    }
    let append = collector.store_incremental && collector.resume_point(kind, filekey).0 != skip;
    if append && kind != "codex" {
        if file.seek(SeekFrom::Start(skip)).is_err() {
            return Outcome::Unreadable;
        }
        return read_lines(collector, kind, file, filekey, parse, flush, line_box);
    }
    let saved_state: Option<Value> = if append {
        collector
            .prior_kind(kind)
            .and_then(|m| m.get_str(filekey).and_then(|p| m.append_state_parser_value(p)))
    } else {
        collector
            .resume
            .get(&(kind.to_string(), filekey.to_string()))
            .map(|(_, state)| state.clone())
    };
    let expected = saved_state
        .as_ref()
        .and_then(|state| state.get("sessionDigest"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let saved_prefix = saved_state
        .as_ref()
        .and_then(|s| saved_hex64(s, "prefixHash"))
        .or_else(|| line_box.codex_prefix_saved.clone());
    let saved_prefix_state = saved_state
        .as_ref()
        .and_then(saved_prefix_state)
        .or_else(|| line_box.codex_prefix_state_saved.clone());
    let saved_archive_bind = saved_state
        .as_ref()
        .and_then(|s| saved_hex64(s, "archiveBind"))
        .or_else(|| line_box.codex_archive_bind_saved.clone());
    let restart = |collector: &mut Collector, line_box: &mut LineBox, file: &mut std::fs::File, body| {
        *line_box = LineBox {
            message_from,
            restarted: true,
            ..LineBox::default()
        };
        if file.seek(SeekFrom::Start(0)).is_err() {
            return Outcome::Unreadable;
        }
        read_open_file(collector, kind, (path, file, body), filekey, parse, flush, line_box)
    };
    if compressed {
        let Some(saved_prefix) = saved_prefix.as_deref() else {
            return restart(collector, line_box, file, body);
        };
        if let Some(copy) = collector.decoded_archive(file, path, filekey, Some(skip)) {
            let mut reader = BufReader::with_capacity(1 << 16, copy.file);
            let head = head_line(collector, kind, filekey, &mut reader, line_box, skip, None);
            if skip > copy.len
                || head.is_none()
                || expected.as_deref() != line_box.session.as_deref().map(session_digest).as_deref()
            {
                return restart(collector, line_box, file, body);
            }
            let verified_hasher = if let (Some(bind), Some(state_str)) =
                (saved_archive_bind.as_deref(), saved_prefix_state.as_deref())
                && archive_bind(&copy.fingerprint, skip, saved_prefix, state_str) == bind
                && let Some(hasher) = resume_midstate(&mut reader, copy.offset, skip, state_str)
                && hasher.finish_hex() == saved_prefix
            {
                WARM_SEEKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                hasher
            } else if let Some(hasher) = copy.prefix_at_skip {
                if hasher.total_len() != skip || hasher.finish_hex() != saved_prefix {
                    return restart(collector, line_box, file, body);
                }
                if reader.seek(SeekFrom::Start(copy.offset + skip)).is_err() {
                    return restart(collector, line_box, file, body);
                }
                hasher
            } else {
                if reader.seek(SeekFrom::Start(copy.offset)).is_err() {
                    return restart(collector, line_box, file, body);
                }
                let mut hasher = DualXxh64::new();
                let mut left = skip;
                let mut buffer = [0u8; 64 * 1024];
                while left > 0 {
                    if collector.expired() {
                        collector.truncated = true;
                        line_box.through = skip;
                        return Outcome::Cut;
                    }
                    let take = left.min(buffer.len() as u64) as usize;
                    match reader.read(&mut buffer[..take]) {
                        Ok(0) => return restart(collector, line_box, file, body),
                        Ok(read) => {
                            hasher.update(&buffer[..read]);
                            left -= read as u64;
                        }
                        Err(_) => return restart(collector, line_box, file, body),
                    }
                }
                if hasher.finish_hex() != saved_prefix {
                    return restart(collector, line_box, file, body);
                }
                hasher
            };
            line_box.codex_prefix = Some(verified_hasher);
            line_box.codex_archive_fp = Some(copy.fingerprint);
            line_box.through = skip;
            return read_lines(collector, kind, reader, filekey, parse, flush, line_box);
        }
        if file.seek(SeekFrom::Start(0)).is_err() {
            return Outcome::Unreadable;
        }
    }
    if compressed {
        let Ok(decoder) = zstd::stream::read::Decoder::new(UntilDeadline::over(&mut *file, collector)) else {
            note_unreadable_log(collector, path);
            return Outcome::Unreadable;
        };
        let mut reader = BufReader::with_capacity(1 << 16, decoder);
        let mut hasher = DualXxh64::new();
        let Some(head) = head_line(collector, kind, filekey, &mut reader, line_box, skip, Some(&mut hasher)) else {
            if collector.expired() {
                collector.truncated = true;
                line_box.through = skip;
                return Outcome::Cut;
            }
            return restart(collector, line_box, file, body);
        };
        if expected.as_deref() != line_box.session.as_deref().map(session_digest).as_deref() {
            return restart(collector, line_box, file, body);
        }
        match discard(collector, &mut reader, skip - head, &mut HashWriter(&mut hasher)) {
            Discarded::Done => {}
            Discarded::Cut => {
                collector.truncated = true;
                line_box.through = skip;
                return Outcome::Cut;
            }
            Discarded::Short => return restart(collector, line_box, file, body),
            Discarded::Failed => {
                note_unreadable_log(collector, path);
                return Outcome::Unreadable;
            }
        }
        let Some(saved_prefix) = saved_prefix.as_deref() else {
            return restart(collector, line_box, file, body);
        };
        if hasher.finish_hex() != saved_prefix {
            return restart(collector, line_box, file, body);
        }
        line_box.codex_prefix = Some(hasher);
        line_box.codex_archive_fp = None;
        line_box.through = skip;
        let outcome = read_lines(collector, kind, reader, filekey, parse, flush, line_box);
        if outcome == Outcome::Unreadable {
            note_unreadable_log(collector, path);
        }
        return outcome;
    }
    let size = file.metadata().map(|m| m.len()).unwrap_or(0);
    let mut reader = BufReader::with_capacity(1 << 16, &mut *file);
    let mut head = body.as_ref().map(|_| DualXxh64::new());
    let Some(_) = head_line(collector, kind, filekey, &mut reader, line_box, skip, head.as_mut()) else {
        return restart(collector, line_box, file, body);
    };
    if (append && skip >= size)
        || skip > size
        || expected.as_deref() != line_box.session.as_deref().map(session_digest).as_deref()
        || reader.seek(SeekFrom::Start(skip)).is_err()
    {
        return restart(collector, line_box, file, body);
    }
    line_box.through = skip;
    if let (Some(body), Some(head)) = (body.as_deref_mut(), head) {
        body.note_resume_head(head);
    }
    let reader = codex::PlainBodyRead::reader(body, reader.into_inner(), skip);
    read_lines(collector, kind, reader, filekey, parse, flush, line_box)
}

fn head_line<R: BufRead>(
    collector: &mut Collector,
    kind: &str,
    filekey: &str,
    reader: &mut R,
    line_box: &mut LineBox,
    skip: u64,
    mut hash: Option<&mut DualXxh64>,
) -> Option<u64> {
    let mut line = Vec::new();
    let read = reader
        .by_ref()
        .take(MAX_LINE_BYTES as u64 + 2)
        .read_until(b'\n', &mut line)
        .ok()? as u64;
    if read == 0 || read > skip || !line.ends_with(b"\n") {
        return None;
    }
    let text = std::str::from_utf8(&line).ok()?;
    if let Some(hasher) = hash.as_mut() {
        hasher.update(&line);
    }
    if text.contains("\"session_meta\"") {
        let (model, provider, previous) = (line_box.model.take(), line_box.provider.take(), line_box.previous);
        codex::parse_line(text.trim_start_matches('\u{feff}'), collector, kind, filekey, line_box);
        line_box.model = model.or(line_box.model.take());
        line_box.provider = provider.or(line_box.provider.take());
        line_box.previous = previous;
    }
    Some(read)
}

fn note_unreadable_log(collector: &mut Collector, path: &Path) {
    collector.codex_compressed_unread.insert(path_text(path));
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    collector.unreadable_logs.push((path.to_path_buf(), size));
}

enum Discarded {
    Done,
    Cut,
    Short,
    Failed,
}

fn discard<R: Read, W: Write>(collector: &Collector, reader: &mut R, count: u64, writer: &mut W) -> Discarded {
    let mut left = count;
    while left > 0 {
        if collector.expired() {
            return Discarded::Cut;
        }
        let step = left.min(8 << 20);
        match io::copy(&mut reader.by_ref().take(step), &mut *writer) {
            Ok(0) => return Discarded::Short,
            Ok(read) => left -= read,
            Err(error) if stopped_at_the_deadline(collector, &error) => return Discarded::Cut,
            Err(_) => return Discarded::Failed,
        }
    }
    Discarded::Done
}

struct UntilDeadline<R> {
    source: R,
    deadline: Instant,
}

impl<R> UntilDeadline<R> {
    fn over(source: R, collector: &Collector) -> Self {
        Self::until(source, collector.deadline())
    }

    fn until(source: R, deadline: Instant) -> Self {
        Self { source, deadline }
    }
}

impl<R: Read> Read for UntilDeadline<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if crate::clock::now() >= self.deadline {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "scan deadline"));
        }
        self.source.read(buffer)
    }
}

fn stopped_at_the_deadline(collector: &Collector, error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::TimedOut && collector.expired()
}

pub fn copy_key(kind: &str, path: &Path) -> String {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if kind == "codex"
        && let Some(id) = codex::conversation_id(&name)
    {
        return id;
    }
    if kind == "codex" && name.ends_with(".zst") {
        return name[..name.len() - 4].to_string();
    }
    name
}

pub fn deps_print(kind: &str, copies: &[PathBuf], deadline: Instant) -> Option<String> {
    let mut sorted: Vec<&PathBuf> = copies.iter().collect();
    sorted.sort_by_key(|p| path_text(p));
    let mut lines: Vec<String> = Vec::with_capacity(sorted.len());
    for path in sorted {
        if crate::clock::now() >= deadline {
            return None;
        }
        let print = util::fingerprint(path);
        lines.push(format!(
            "{}:{}:{}:{}:{}",
            util::filekey(kind, path),
            print.as_ref().map_or("None".to_string(), |p| p.size.to_string()),
            print.as_ref().map_or("None".to_string(), |p| p.mtime_ms.to_string()),
            print.as_ref().map_or("None".to_string(), |p| p.head.clone()),
            print.as_ref().map_or("None".to_string(), |p| p.tail.clone()),
        ));
    }
    Some(util::sha256_hex(lines.join("\n").as_bytes()))
}

pub fn owners(paths: &[PathBuf], key: &dyn Fn(&Path) -> String, length: &dyn Fn(&Path) -> Option<u64>) -> Vec<PathBuf> {
    ranked_groups(paths, key, length)
        .into_iter()
        .filter_map(|group| group.into_iter().next())
        .collect()
}

pub fn ranked_groups(
    paths: &[PathBuf],
    key: &dyn Fn(&Path) -> String,
    length: &dyn Fn(&Path) -> Option<u64>,
) -> Vec<Vec<PathBuf>> {
    let mut groups: HashMap<String, Vec<PathBuf>> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for path in paths {
        let group = key(path);
        if !groups.contains_key(&group) {
            order.push(group.clone());
        }
        groups.entry(group).or_default().push(path.clone());
    }
    order
        .into_iter()
        .map(|group| rank_candidates(groups.remove(&group).unwrap_or_default(), length))
        .collect()
}

pub fn rank_candidates(members: Vec<PathBuf>, length: &dyn Fn(&Path) -> Option<u64>) -> Vec<PathBuf> {
    let mut ranked: Vec<(u64, i128, PathBuf)> = members
        .into_iter()
        .map(|path| match std::fs::metadata(&path) {
            Ok(meta) => (length(&path).unwrap_or(meta.len()), util::mtime_ns(&meta), path),
            Err(_) => (0, i128::MIN, path),
        })
        .collect();
    ranked.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then(b.1.cmp(&a.1))
            .then_with(|| path_text(&a.2).cmp(&path_text(&b.2)))
    });
    ranked.into_iter().map(|(_, _, path)| path).collect()
}

pub fn content_length(path: &Path) -> Option<u64> {
    if path_text(path).ends_with(".zst") {
        collector::decoded_size(path)
    } else {
        std::fs::metadata(path).ok().map(|m| m.len())
    }
}

pub fn file_key(kind: &str, path: &Path) -> String {
    if kind == "codex" {
        codex::file_key(path)
    } else {
        util::filekey(kind, path)
    }
}

pub fn other_files(
    collector: &mut Collector,
    kind: &str,
    dirs: &[PathBuf],
    default_paths: &[PathBuf],
    other_dirs: &[PathBuf],
    accept: &dyn Fn(&str) -> bool,
) -> Vec<(PathBuf, Vec<PathBuf>)> {
    let exclude: Vec<PathBuf> = dirs
        .iter()
        .filter(|d| fsx::discovery_metadata(collector, kind, d).is_some_and(|meta| meta.is_dir()))
        .map(|d| util::realpath(d))
        .collect();
    let mut identities: HashSet<(u64, u64)> = default_paths
        .iter()
        .filter_map(|p| collector.known_identity(kind, p))
        .collect();
    let mut cap = collector::FileCap::over(collector, kind, default_paths);
    let mut found = Vec::new();
    for root in other_dirs {
        let start = found.len();
        for (path, identity) in fsx::walk_t3_files(kind, root, accept, collector, &exclude) {
            if !identities.insert(identity) {
                continue;
            }
            let admitted = cap.admit(collector, kind, &path);
            found.push(path);
            if !admitted {
                collector.truncated = true;
                break;
            }
        }
        collector.count_root(kind, &util::realpath(root), &found[start..]);
    }
    let mut by_key: HashMap<String, Vec<PathBuf>> = HashMap::new();
    for path in default_paths {
        by_key.entry(copy_key(kind, path)).or_default().push(path.clone());
    }
    found.sort_by_key(|p| path_text(p));
    let mut copies = Vec::new();
    for path in found {
        let key = copy_key(kind, &path);
        let refs = by_key.get(&key).cloned().unwrap_or_default();
        by_key.entry(key).or_default().push(path.clone());
        copies.push((path, refs));
    }
    copies
}

pub fn record_keys(
    collector: &mut Collector,
    kind: &str,
    copies: &[PathBuf],
    parse: Parse,
    flush: Option<Flush>,
) -> Option<HashSet<String>> {
    collector.capture = Some(HashSet::new());
    for path in copies {
        if read_file(collector, kind, path, "", parse, flush) == Outcome::Cut {
            collector.capture = None;
            return None;
        }
    }
    collector.capture.take()
}

struct KindScan<'a> {
    flush: Option<Flush>,
    codex_cache: Option<&'a mut crate::scan_index::CodexLogs>,
}

fn scan_kind_files(
    collector: &mut Collector,
    kind: &str,
    dirs: &[PathBuf],
    accept: &dyn Fn(&str) -> bool,
    parse: Parse,
    other_dirs: &[PathBuf],
    scan: KindScan<'_>,
) -> bool {
    let KindScan { flush, codex_cache } = scan;
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut cap = collector::FileCap::default();
    for directory in dirs {
        if !fsx::discovery_metadata(collector, kind, directory).is_some_and(|meta| meta.is_dir())
            || fsx::is_link(directory)
        {
            continue;
        }
        let start = paths.len();
        let mut capped = false;
        for path in fsx::walk_files(kind, directory, accept, collector, None) {
            let admitted = cap.admit(collector, kind, &path);
            paths.push(path);
            if !admitted {
                collector.truncated = true;
                capped = true;
                break;
            }
        }
        collector.count_root(kind, &util::realpath(directory), &paths[start..]);
        if collector.expired() || capped {
            break;
        }
    }
    let mut refs: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
    if !other_dirs.is_empty() {
        let extra = other_files(collector, kind, dirs, &paths, other_dirs, accept);
        for (path, copies) in extra {
            paths.push(path.clone());
            refs.insert(path, copies);
        }
    }
    if kind == "claude" {
        return claude::scan_groups(collector, paths, parse, flush);
    }
    if kind == "codex" {
        return scan_codex_groups_cached(collector, &paths, parse, flush, codex_cache);
    }
    let mut seen: HashSet<Option<(u64, String, String)>> = HashSet::new();
    let mut distinct = Vec::new();
    for path in &paths {
        if collector.expired() {
            collector.truncated = true;
            return true;
        }
        let stamp = util::fingerprint(path).map(|p| (p.size, p.head, p.tail));
        if stamp.is_some() && seen.contains(&stamp) {
            continue;
        }
        seen.insert(stamp);
        distinct.push(path.clone());
    }
    for path in newest_first(&distinct) {
        if collector.expired() || collector.output_full(kind) {
            collector.truncated = true;
            return true;
        }
        let copies = refs.get(&path).cloned().unwrap_or_default();
        let deps = if copies.is_empty() {
            None
        } else {
            let Some(print) = deps_print(kind, &copies, collector.deadline()) else {
                collector.truncated = true;
                return true;
            };
            Some(print)
        };
        let key = file_key(kind, &path);
        let Some(filekey) = collector.note_file_as(kind, &path, key.clone(), deps.as_deref()) else {
            if collector.is_pending(kind, &key) {
                collector.confirm_file(kind, &key);
            }
            continue;
        };
        if !copies.is_empty() {
            let Some(known) = record_keys(collector, kind, &copies, parse, flush) else {
                return true;
            };
            collector.skip = Some(known);
        }
        let (from, state) = if collector::resumable(kind) {
            collector.resume_point(kind, &filekey)
        } else {
            (0, Value::Null)
        };
        let mut line_box = LineBox {
            through: from,
            ..LineBox::default()
        };
        if from > 0 {
            line_box.restore_codex(&state);
        }
        let outcome = read_into(collector, kind, &path, &filekey, parse, flush, &mut line_box);
        let from = if line_box.restarted { 0 } else { from };
        collector.skip = None;
        match outcome {
            Outcome::Cut => {
                if collector::resumable(kind) && !collector.row_cap {
                    let _ = collector.cut_file(kind, &filekey, from, line_box.through, line_box.codex_state(), &path);
                }
                return true;
            }
            Outcome::Ok => {
                collector.sent_through(kind, &filekey, &path, Some(line_box.through));
                collector.confirm_file(kind, &filekey);
                collector.finish_resumed(kind, &filekey, from);
            }
            Outcome::Unreadable => {
                collector.read_failure(kind, filekey.clone());
                collector.drop_file_rows(&HashSet::from([filekey]));
            }
        }
    }
    false
}

fn forget_decoded_copy(collector: &Collector, path: &Path) {
    if path_text(path).ends_with(".jsonl.zst")
        && let Some(cache) = &collector.decoded
    {
        cache.remove_for_source(path);
    }
}

type RankedCodexGroup = (i128, String, String, Vec<PathBuf>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CodexStep {
    Finished,
    Paused,
    Expired,
}

enum CodexHandled {
    Skipped(Vec<PathBuf>),
    Read(PathBuf),
    Confirmed(PathBuf, Vec<PathBuf>),
    Failed,
}

struct CodexPass<'a> {
    paths: &'a [PathBuf],
    next_path: usize,
    order: std::collections::VecDeque<String>,
    groups: HashMap<String, Vec<PathBuf>>,
    known: HashMap<PathBuf, i128>,
    parked: HashSet<String>,
    deferred: HashSet<String>,
    handled: HashMap<String, CodexHandled>,
    outranked: bool,
    rebound_before_read: bool,
    observed: Vec<crate::collector::RolloutHeader>,
}

impl<'a> CodexPass<'a> {
    fn leave_unread(&mut self, collector: &mut Collector, path: &Path, key: &str) -> bool {
        if !self.known.contains_key(path) || !collector.preserve_codex_prior_without_change_stamp(key) {
            collector.reopen_file("codex", key);
        }
        if collector.expired() {
            collector.truncated = true;
            return true;
        }
        self.rebound_before_read = true;
        false
    }

    fn new(paths: &'a [PathBuf]) -> Self {
        CodexPass {
            paths,
            next_path: 0,
            order: std::collections::VecDeque::new(),
            groups: HashMap::new(),
            known: HashMap::new(),
            parked: HashSet::new(),
            deferred: HashSet::new(),
            handled: HashMap::new(),
            outranked: false,
            rebound_before_read: false,
            observed: Vec::new(),
        }
    }

    fn add_member(
        &mut self,
        collector: &mut Collector,
        key: String,
        path: &Path,
        length: &dyn Fn(&Path) -> Option<u64>,
    ) {
        match self.handled.remove(&key) {
            None | Some(CodexHandled::Failed) => {}
            Some(CodexHandled::Skipped(members)) => {
                self.order.push_back(key.clone());
                self.groups.insert(key.clone(), members);
            }
            Some(CodexHandled::Read(chosen)) => {
                if outranks(collector, &chosen, path, length) {
                    self.outranked = true;
                }
                collector.unsettle("codex", path);
                self.handled.insert(key, CodexHandled::Read(chosen));
                return;
            }
            Some(CodexHandled::Confirmed(chosen, members)) => {
                if !outranks(collector, &chosen, path, length) {
                    collector.unsettle("codex", path);
                    self.handled.insert(key, CodexHandled::Confirmed(chosen, members));
                    return;
                }
                collector.reopen_file("codex", &key);
                self.order.push_back(key.clone());
                self.groups.insert(key.clone(), members);
            }
        }
        if self.deferred.remove(&key) || self.parked.remove(&key) || !self.groups.contains_key(&key) {
            self.order.push_back(key.clone());
        }
        self.groups.entry(key).or_default().push(path.to_path_buf());
    }

    fn known_alone(&self, members: &[PathBuf]) -> bool {
        matches!(members, [only] if self.known.contains_key(only))
    }

    fn confirm_parked(&mut self, min_date_ms: i64) -> Vec<RankedCodexGroup> {
        let cutoff = (min_date_ms - 86_400_000) as f64;
        let mut work: Vec<RankedCodexGroup> = Vec::new();
        for filekey in std::mem::take(&mut self.parked) {
            let members = self.groups.remove(&filekey).unwrap_or_default();
            let Some(mtime) = members.first().and_then(|only| self.known.get(only)).copied() else {
                continue;
            };
            if mtime as f64 / 1_000_000.0 >= cutoff {
                let tie = members.first().map(|p| path_text(p)).unwrap_or_default();
                work.push((mtime, tie, filekey, members));
            }
        }
        work.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        work
    }

    fn grouped(&self) -> bool {
        self.next_path >= self.paths.len()
    }

    fn finished(&self) -> bool {
        self.grouped() && self.order.is_empty() && self.deferred.is_empty()
    }
}

fn codex_window(collector: &Collector) -> f64 {
    (collector.min_date_ms - 86_400_000) as f64
}

fn codex_in_window(path: &Path, cutoff: f64) -> bool {
    match std::fs::metadata(path) {
        Ok(meta) => util::mtime_seconds(&meta) * 1000.0 >= cutoff,
        Err(error) => error.kind() != std::io::ErrorKind::NotFound,
    }
}

fn outranks(collector: &Collector, chosen: &Path, late: &Path, length: &dyn Fn(&Path) -> Option<u64>) -> bool {
    codex_in_window(late, codex_window(collector))
        && rank_candidates(vec![chosen.to_path_buf(), late.to_path_buf()], length)
            .first()
            .map(PathBuf::as_path)
            != Some(chosen)
}

fn saved_copy_unwalked(collector: &Collector, filekey: &str, members: &[PathBuf]) -> bool {
    collector.prior_print("codex", filekey).is_some_and(|print| {
        !print.session_rebound()
            && !members
                .iter()
                .any(|path| print.path_key_eq(&util::filekey("codex", path)))
    })
}

fn phase_deadline(deadline: Instant) -> Instant {
    let now = crate::clock::now();
    now + deadline.saturating_duration_since(now) / 2
}

fn group_codex_paths(
    collector: &mut Collector,
    pass: &mut CodexPass,
    peek: &dyn Fn(&Path) -> codex::GroupingPeek,
    length: &dyn Fn(&Path) -> Option<u64>,
    pause_at: Instant,
) -> CodexStep {
    let paths = pass.paths;
    let mut peeked = false;
    while pass.next_path < paths.len() {
        if collector.expired() {
            collector.truncated = true;
            return CodexStep::Expired;
        }
        if peeked && crate::clock::now() >= pause_at {
            return CodexStep::Paused;
        }
        let path = &paths[pass.next_path];
        pass.next_path += 1;
        if let Some(key) = collector
            .settled_key("codex", path)
            .map(crate::prior::CompactHash::to_hex_string)
        {
            pass.add_member(collector, key, path, length);
            continue;
        }
        if let Some((key, mtime)) = collector.unchanged_prior_key("codex", path) {
            pass.known.insert(path.clone(), mtime);
            pass.add_member(collector, key.to_hex_string(), path, length);
            continue;
        }
        let (header, binding) = peek(path);
        match header {
            codex::SessionPeek::Found(id) => {
                peeked = true;
                let key = codex::file_key_for(&id);
                if let Some(binding) = binding {
                    let observation = crate::collector::RolloutHeader {
                        path: path.clone(),
                        path_key: util::filekey("codex", path),
                        identity: binding.identity,
                        session: key.clone(),
                        settled_change_stamp: binding.settled_change_stamp,
                    };
                    if codex::witness_holds(&observation, collector.deadline()) {
                        pass.observed.push(observation);
                    } else {
                        pass.rebound_before_read = true;
                    }
                } else if !codex::opened_header(path, collector.deadline()).is_some_and(|(_, session)| session == key) {
                    pass.rebound_before_read = true;
                }
                pass.add_member(collector, key, path, length);
            }
            codex::SessionPeek::NoHeader => {
                if gone(path) {
                    continue;
                }
                if crate::fsx::open_regular(path)
                    .and_then(|file| file.metadata())
                    .is_ok_and(|meta| meta.len() == 0)
                {
                    continue;
                }
                forget_decoded_copy(collector, path);
                let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
                collector.no_session_logs.push((path.clone(), size));
                collector.read_failure("codex", util::filekey("codex", path));
            }
            codex::SessionPeek::Unreadable => {
                if collector.expired() {
                    collector.truncated = true;
                    return CodexStep::Expired;
                }
                if gone(path) {
                    continue;
                }
                forget_decoded_copy(collector, path);
                collector.read_failure("codex", util::filekey("codex", path));
                if path_text(path).ends_with(".jsonl.zst") {
                    note_unreadable_log(collector, path);
                }
            }
        }
    }
    CodexStep::Finished
}

fn rank_codex_groups(
    collector: &mut Collector,
    pass: &mut CodexPass,
    content_length: &dyn Fn(&Path) -> Option<u64>,
    pause_at: Instant,
) -> (Vec<RankedCodexGroup>, CodexStep) {
    let cutoff = codex_window(collector);
    let grouped = pass.grouped();
    if grouped && !pass.deferred.is_empty() {
        let deferred = std::mem::take(&mut pass.deferred);
        if !collector.truncated && !collector.search_limits.contains_key("codex") {
            pass.order.extend(deferred);
        }
    }
    let mut work: Vec<RankedCodexGroup> = Vec::new();
    let mut step = CodexStep::Finished;
    while let Some(filekey) = pass.order.pop_front() {
        if collector.expired() {
            collector.truncated = true;
            pass.order.push_front(filekey);
            step = CodexStep::Expired;
            break;
        }
        if !work.is_empty() && crate::clock::now() >= pause_at {
            pass.order.push_front(filekey);
            step = CodexStep::Paused;
            break;
        }
        let members = pass.groups.remove(&filekey).unwrap_or_default();
        let settled: Vec<PathBuf> = members
            .iter()
            .filter(|p| collector.settled_key("codex", p).is_some())
            .cloned()
            .collect();
        if !settled.is_empty() && members.len() == 1 {
            pass.handled.insert(filekey, CodexHandled::Skipped(members));
            continue;
        }
        if pass.known_alone(&members) {
            pass.groups.insert(filekey.clone(), members);
            pass.parked.insert(filekey);
            continue;
        }
        if !grouped && saved_copy_unwalked(collector, &filekey, &members) {
            pass.groups.insert(filekey.clone(), members);
            pass.deferred.insert(filekey);
            continue;
        }
        let recent: Vec<PathBuf> = members.iter().filter(|p| codex_in_window(p, cutoff)).cloned().collect();
        if recent.is_empty() {
            pass.handled.insert(filekey, CodexHandled::Skipped(members));
            continue;
        }
        let candidates = rank_candidates(recent, content_length);
        if candidates
            .first()
            .is_some_and(|p| collector.settled_key("codex", p).is_some())
        {
            pass.handled.insert(filekey, CodexHandled::Skipped(members));
            continue;
        }
        for path in &settled {
            collector.unsettle("codex", path);
        }
        let newest = candidates
            .iter()
            .filter_map(|p| std::fs::metadata(p).ok().map(|m| util::mtime_ns(&m)))
            .max()
            .unwrap_or(i128::MIN);
        let tie = candidates.first().map(|p| path_text(p)).unwrap_or_default();
        work.push((newest, tie, filekey, candidates));
    }
    work.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    (work, step)
}

fn scan_codex_groups_cached(
    collector: &mut Collector,
    paths: &[PathBuf],
    parse: Parse,
    flush: Option<Flush>,
    cache: Option<&mut crate::scan_index::CodexLogs>,
) -> bool {
    let deadline = collector.deadline();
    let cache = std::cell::RefCell::new(cache);
    let peek = |path: &Path| -> codex::GroupingPeek {
        let hit = {
            let guard = cache.borrow();
            guard.as_deref().and_then(|logs| logs.lookup(path))
        };
        if let Some(hit) = hit {
            return (
                codex::SessionPeek::Found(hit.session),
                Some(codex::HeaderBinding {
                    identity: hit.identity,
                    size: hit.size,
                    change_stamp: Some(hit.changed),
                    settled_change_stamp: codex::settled_change(hit.changed),
                }),
            );
        }
        let result = codex::grouping_header(path, Some(deadline));
        if let (codex::SessionPeek::Found(session), Some(binding)) = &result
            && let Some(changed) = binding.change_stamp
            && let Ok(mut guard) = cache.try_borrow_mut()
            && let Some(logs) = guard.as_deref_mut()
        {
            logs.record(path, binding.identity, binding.size, changed, session);
        }
        result
    };
    scan_codex_groups_with(collector, paths, parse, flush, &peek, &content_length)
}

fn scan_codex_groups_with(
    collector: &mut Collector,
    paths: &[PathBuf],
    parse: Parse,
    flush: Option<Flush>,
    peek: &dyn Fn(&Path) -> codex::GroupingPeek,
    length: &dyn Fn(&Path) -> Option<u64>,
) -> bool {
    let mut pass = CodexPass::new(paths);
    while !pass.finished() {
        let group_until = phase_deadline(collector.deadline());
        if group_codex_paths(collector, &mut pass, peek, length, group_until) == CodexStep::Expired {
            return true;
        }
        let rank_until = phase_deadline(collector.deadline());
        let (work, step) = rank_codex_groups(collector, &mut pass, length, rank_until);
        if step == CodexStep::Expired || scan_codex_work(collector, work, parse, flush, &mut pass) {
            return true;
        }
    }
    let parked = pass.confirm_parked(collector.min_date_ms);
    if scan_codex_work(collector, parked, parse, flush, &mut pass) {
        return true;
    }
    if pass.outranked || pass.rebound_before_read {
        collector.truncated = true;
        return true;
    }
    if !collector.search_limits.contains_key("codex") {
        let deadline = collector.deadline();
        let moved = collector
            .rebind_witnesses(&pass.observed)
            .into_iter()
            .any(|seen| !codex::witness_holds(seen, deadline));
        if moved {
            collector.truncated = true;
            return true;
        }
        collector.keep_rebound_codex_sessions(&pass.observed);
    }
    false
}

fn scan_codex_work(
    collector: &mut Collector,
    work: Vec<RankedCodexGroup>,
    parse: Parse,
    flush: Option<Flush>,
    pass: &mut CodexPass,
) -> bool {
    for (_, _, filekey, candidates) in work {
        if collector.expired() || collector.output_full("codex") {
            collector.truncated = true;
            return true;
        }
        let mut handled_as = CodexHandled::Failed;
        for (index, path) in candidates.iter().enumerate() {
            if collector.expired() {
                collector.truncated = true;
                return true;
            }
            if util::fingerprint(path).is_none() {
                if !gone(path) {
                    collector.read_failure("codex", filekey.clone());
                }
                continue;
            }
            let Some(key) = collector.note_file_as("codex", path, filekey.clone(), None) else {
                if collector.is_pending("codex", &filekey) {
                    collector.confirm_file("codex", &filekey);
                    handled_as = CodexHandled::Confirmed(path.clone(), candidates[index..].to_vec());
                    break;
                }
                collector.truncated = true;
                return true;
            };
            #[cfg(feature = "test-seams")]
            codex::seam::body_opening(path);
            let replaces_prior = collector.codex_replaces_prior(&key);
            let (from, state) = collector.resume_point("codex", &key);
            let mut line_box = LineBox {
                through: from,
                ..LineBox::default()
            };
            if from > 0 {
                line_box.restore_codex(&state);
            }
            let outcome = read_into(collector, "codex", path, &key, parse, flush, &mut line_box);
            if line_box.rebound {
                collector.drop_file_rows(&HashSet::from([key.clone()]));
                if pass.leave_unread(collector, path, &key) {
                    return true;
                }
                break;
            }
            let from = if line_box.restarted { 0 } else { from };
            let append = line_box.plain_append_from;
            match outcome {
                Outcome::Cut => {
                    if !collector.row_cap && append == 0 {
                        if replaces_prior && from == 0 && line_box.through > 0 {
                            collector.mark_replaced("codex", &key, collector::ReplaceReason::Content);
                        }
                        line_box.save_plain_codex_messages(collector, &key, false);
                        if collector.cut_file(
                            "codex",
                            &key,
                            from,
                            line_box.through,
                            line_box.checkpoint_state(codex::is_plain("codex", path)),
                            path,
                        ) {
                            if from == 0 {
                                collector.read_whole("codex", &key);
                            } else {
                                collector.read_extend("codex", &key);
                            }
                        }
                    }
                    return true;
                }
                Outcome::Ok => {
                    if replaces_prior && from == 0 && append == 0 {
                        let reason = if line_box.emitted_usage {
                            collector::ReplaceReason::Content
                        } else if line_box.deduped_usage {
                            collector::ReplaceReason::Moved
                        } else {
                            collector::ReplaceReason::Empty
                        };
                        collector.mark_replaced("codex", &key, reason);
                    }
                    collector.note_codex_read_from(&key, if append > 0 { append } else { from });
                    save_append(collector, "codex", path, &key, &line_box, append);
                    if codex::is_plain("codex", path) {
                        line_box.save_plain_codex_messages(collector, &key, true);
                    } else {
                        collector.sent_through("codex", &key, path, Some(line_box.through));
                    }
                    collector.confirm_file("codex", &key);
                    collector.finish_resumed("codex", &key, from);
                    if from == 0 && append == 0 {
                        collector.read_whole("codex", &key);
                    } else {
                        collector.read_extend("codex", &key);
                    }
                    handled_as = CodexHandled::Read(path.clone());
                    break;
                }
                Outcome::Unreadable => {
                    collector.read_failure("codex", filekey.clone());
                    collector.drop_file_rows(&HashSet::from([key]));
                }
            }
        }
        pass.handled.insert(filekey, handled_as);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prior::PriorState;

    struct SlowTail {
        bytes: io::Cursor<Vec<u8>>,
        tail_from: u64,
        tail_reads: std::rc::Rc<std::cell::Cell<usize>>,
    }

    impl Read for SlowTail {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            if self.bytes.position() >= self.tail_from {
                self.tail_reads.set(self.tail_reads.get() + 1);
                crate::clock::advance(std::time::Duration::from_millis(100));
            }
            self.bytes.read(buffer)
        }
    }

    fn no_rows(_: &str, _: &mut Collector, _: &str, _: &str, _: &mut LineBox) {}

    const LIVE_CODEX_HEADER: &[u8] = b"{\"type\":\"session_meta\",\"payload\":{\"id\":\"live-session\"}}\n";

    enum LiveCodexChange {
        Append,
        AppendTwice,
        RewriteAtVerification,
        RewriteAndRestore,
        Shrink,
    }

    fn scan_live_codex(change: LiveCodexChange) -> (bool, Collector) {
        use std::fs::OpenOptions;

        thread_local! {
            static LIVE: std::cell::RefCell<Option<(PathBuf, LiveCodexChange)>> =
                const { std::cell::RefCell::new(None) };
        }
        fn change_during_parse(line: &str, collector: &mut Collector, kind: &str, key: &str, line_box: &mut LineBox) {
            LIVE.with_borrow_mut(|live| {
                let Some((path, change)) = live.as_ref() else {
                    return;
                };
                let mut writer = OpenOptions::new()
                    .write(true)
                    .open(path)
                    .expect("open synthetic rollout for editing");
                match change {
                    LiveCodexChange::Append | LiveCodexChange::AppendTwice | LiveCodexChange::RewriteAtVerification => {
                        writer.seek(SeekFrom::End(0)).expect("seek to synthetic rollout end");
                        writer.write_all(b"next\n").expect("append the next record");
                    }
                    LiveCodexChange::Shrink => {
                        writer
                            .set_len(LIVE_CODEX_HEADER.len() as u64)
                            .expect("shrink after buffered read");
                    }
                    LiveCodexChange::RewriteAndRestore => {
                        if line_box.offset == 0 {
                            writer
                                .seek(SeekFrom::Start((LIVE_CODEX_HEADER.len() + (1 << 16)) as u64))
                                .expect("seek beyond the first read buffer");
                            writer.write_all(b"mutated\n").expect("write a transient record");
                            return;
                        }
                        if line != "mutated\n" {
                            return;
                        }
                        writer
                            .seek(SeekFrom::Start(line_box.offset))
                            .expect("seek to the consumed record");
                        writer
                            .write_all(b"genuine\nnext\n")
                            .expect("restore the record and grow the rollout");
                    }
                }
                live.take();
            });
            if line.starts_with('{') {
                codex::parse_line(line, collector, kind, key, line_box);
            }
            if line == "original\n" || line == "mutated\n" || line == "next\n" {
                collector.add(kind, key, "fixture-model", None, "2026-11-15T13", [1, 0, 0, 0], 0.0);
            }
        }

        let home = tempfile::tempdir().expect("synthetic Codex home");
        let path = home.path().join("rollout-live.jsonl");
        let mut bytes = LIVE_CODEX_HEADER.to_vec();
        if matches!(change, LiveCodexChange::RewriteAndRestore) {
            bytes.extend_from_slice(&vec![b' '; (1 << 16) - 1]);
            bytes.extend_from_slice(b"\ngenuine\n");
        } else {
            bytes.extend_from_slice(b"original\n");
        }
        std::fs::write(&path, &bytes).expect("write the original rollout");
        let second_append = matches!(change, LiveCodexChange::AppendTwice);
        let appended = matches!(change, LiveCodexChange::Append | LiveCodexChange::AppendTwice);
        let rewrite_at_verification = matches!(change, LiveCodexChange::RewriteAtVerification);
        if second_append || rewrite_at_verification {
            let path = path.clone();
            codex::BEFORE_GROWTH_STAMP.set(Some(Box::new(move || {
                if rewrite_at_verification {
                    let mut writer = OpenOptions::new()
                        .write(true)
                        .open(&path)
                        .expect("open the pinned rollout");
                    writer
                        .seek(SeekFrom::Start(LIVE_CODEX_HEADER.len() as u64))
                        .expect("seek to the counted record");
                    writer.write_all(b"mutated!\n").expect("change the counted record");
                }
                OpenOptions::new()
                    .append(true)
                    .open(path)
                    .expect("open synthetic rollout before final stamp")
                    .write_all(b"next\n")
                    .expect("second append while verifying growth");
            })));
        }
        LIVE.set(Some((path.clone(), change)));
        let _clock = crate::clock::VirtualClock::install();
        let mut prior = json!({"_store": {"settledBefore": {"codex": 0}, "settledSlot": 1}});
        let mut collector = Collector::with_prior(0, 20.0, PriorState::from_map(prior.as_object().unwrap()));
        let paths = [path];
        let partial = scan_codex_groups_cached(&mut collector, &paths, change_during_parse, None, None);
        assert!(
            codex::BEFORE_GROWTH_STAMP.take().is_none(),
            "the second append must run"
        );
        assert!(LIVE.take().is_none(), "the parse callback must perform the change");
        if appended && !partial {
            let key = codex::file_key_for("live-session");
            let print = &collector.fresh["codex"][&key];
            assert_eq!(print.size, bytes.len() as u64, "save the original snapshot size");
            prior["codex"] = json!({key.clone(): print.to_json()});
            let mut next = Collector::with_prior(0, 20.0, PriorState::from_map(prior.as_object().unwrap()));
            assert!(!scan_codex_groups_cached(
                &mut next,
                &paths,
                change_during_parse,
                None,
                None
            ));
            assert!(!next.truncated);
            assert_eq!(next.row_list.len(), 1);
            assert_eq!(
                next.row_list[0].tokens[0],
                if second_append { 2 } else { 1 },
                "the next pass counts exactly the appended records"
            );
            assert_eq!(
                next.fresh["codex"][&key].progress.as_ref().and_then(|p| p.from),
                Some(print.size)
            );
        }
        (partial, collector)
    }

    #[test]
    fn codex_append_rejects_a_same_session_header_rewrite_during_growth() {
        use std::fs::OpenOptions;

        thread_local! {
            static REWRITE: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
        }

        struct ClearRewrite;
        impl Drop for ClearRewrite {
            fn drop(&mut self) {
                drop(REWRITE.take());
            }
        }

        const BEFORE: &str =
            "{\"type\":\"session_meta\",\"payload\":{\"id\":\"live-session\",\"originator\":\"first\"}}\n";
        const AFTER: &str =
            "{\"type\":\"session_meta\",\"payload\":{\"id\":\"live-session\",\"originator\":\"other\"}}\n";

        fn read_and_rewrite(line: &str, collector: &mut Collector, kind: &str, key: &str, state: &mut LineBox) {
            if line.starts_with('{') {
                codex::parse_line(line, collector, kind, key, state);
            }
            if line == "appended\n" {
                assert!(
                    state.plain_append_from > 0,
                    "the existing checkpoint must select append mode"
                );
                let path = REWRITE.take().expect("pending header change");
                let mut file = OpenOptions::new().write(true).open(path).expect("reopen the rollout");
                file.write_all(AFTER.as_bytes())
                    .expect("rewrite the header with the same session");
                file.seek(SeekFrom::End(0)).expect("reach the live end");
                file.write_all(b"growth\n").expect("append while the reader is open");
                collector.add(kind, key, "fixture-model", None, "2026-11-15T13", [1, 0, 0, 0], 0.0);
            }
        }

        assert_eq!(BEFORE.len(), AFTER.len());
        let home = tempfile::tempdir().expect("synthetic Codex home");
        let path = home.path().join("rollout-live.jsonl");
        std::fs::write(&path, format!("{BEFORE}original\n")).expect("initial rollout");
        let key = codex::file_key_for("live-session");
        let mut prior = json!({"_store":{}});
        let mut first = Collector::with_prior(0, 20.0, PriorState::from_map(prior.as_object().unwrap()));
        assert!(!scan_codex_groups_cached(
            &mut first,
            std::slice::from_ref(&path),
            read_and_rewrite,
            None,
            None
        ));
        let saved = first.fresh["codex"][&key].to_json();
        assert!(saved["appendState"]["parser"]["prefixHash"].is_string());
        prior["codex"] = json!({key.clone():saved});
        OpenOptions::new()
            .append(true)
            .open(&path)
            .expect("original rollout")
            .write_all(b"appended\n")
            .expect("prepare the append");
        let _guard = ClearRewrite;
        REWRITE.set(Some(path.clone()));
        let mut next = Collector::with_prior(0, 20.0, PriorState::from_map(prior.as_object().unwrap()));
        assert!(scan_codex_groups_cached(
            &mut next,
            &[path],
            read_and_rewrite,
            None,
            None
        ));
        assert!(
            REWRITE.take().is_none(),
            "the append parser performed the header rewrite"
        );
        assert!(next.truncated);
        assert!(
            next.row_list.is_empty(),
            "reject the row associated with the rewritten header"
        );
    }

    #[test]
    fn codex_zero_start_growth_proof_covers_uncommitted_and_read_ahead_bytes() {
        use std::fs::OpenOptions;

        fn stop_after_one(_: &str, collector: &mut Collector, _: &str, _: &str, _: &mut LineBox) {
            collector.row_cap = true;
        }

        let cases: [(Vec<u8>, Parse, u64); 3] = [
            (b"first\nsecond\n".to_vec(), stop_after_one, 6),
            (b"first\ntrailing record".to_vec(), no_rows, 6),
            (
                [b"first\n".as_slice(), &vec![b'x'; MAX_LINE_BYTES + 4]].concat(),
                no_rows,
                6,
            ),
        ];
        for (bytes, parse, through) in cases {
            let temp = tempfile::tempdir().expect("synthetic rollover");
            let path = temp.path().join("body.jsonl");
            std::fs::write(&path, &bytes).expect("rollout");
            let mut file = OpenOptions::new()
                .read(true)
                .write(true)
                .open(&path)
                .expect("rollout file");
            let before = codex::file_stamp(&file).expect("original stamp");
            let mut collector = Collector::with_prior(0, 20.0, PriorState::default());
            let mut line_box = LineBox {
                codex_prefix: Some(DualXxh64::new()),
                ..LineBox::default()
            };
            let mut body = codex::PlainBodyRead::new(bytes.len() as u64);
            assert_ne!(
                read_lines_observed(
                    &mut collector,
                    "codex",
                    ((&mut file).take(bytes.len() as u64), Some(&mut body)),
                    "fixture",
                    parse,
                    None,
                    &mut line_box,
                ),
                Outcome::Unreadable
            );
            assert_eq!(line_box.through, through);
            let mut committed = DualXxh64::new();
            committed.update(&bytes[..through as usize]);
            assert_eq!(line_box.codex_prefix, Some(committed));

            file.seek(SeekFrom::End(0)).expect("end");
            file.write_all(b"\nmore\n").expect("safe growth");
            let grown = codex::file_stamp(&file).expect("grown stamp");
            assert!(body.verifies_growth(&mut file, before, grown, &collector));
            file.seek(SeekFrom::Start((bytes.len() - 2) as u64))
                .expect("uncommitted byte");
            file.write_all(b"!").expect("change the uncommitted byte");
            let rewritten = codex::file_stamp(&file).expect("rewritten stamp");
            assert!(!body.verifies_growth(&mut file, before, rewritten, &collector));
        }
    }

    #[test]
    fn codex_keeps_a_rollout_complete_when_the_body_grows_during_read() {
        let (partial, collector) = scan_live_codex(LiveCodexChange::Append);
        assert!(
            !partial && !collector.truncated,
            "an append must not make this scan partial"
        );
        assert_eq!(
            collector.row_list.iter().map(|row| row.tokens[0]).sum::<u64>(),
            1,
            "count the original record without folding the new record into the original fingerprint"
        );
    }

    #[test]
    fn codex_keeps_a_rollout_complete_when_it_grows_again_during_verification() {
        let (partial, collector) = scan_live_codex(LiveCodexChange::AppendTwice);
        assert!(
            !partial && !collector.truncated,
            "both appends must leave the pinned scan complete"
        );
        assert_eq!(collector.row_list.iter().map(|row| row.tokens[0]).sum::<u64>(), 1);
    }

    #[test]
    fn codex_rejects_a_consumed_rewrite_that_accompanies_growth_during_verification() {
        let (partial, collector) = scan_live_codex(LiveCodexChange::RewriteAtVerification);
        assert!(
            partial && collector.truncated,
            "the second append must not hide a rewrite"
        );
        assert!(collector.row_list.is_empty(), "defer rows from the changed prefix");
    }

    #[test]
    fn codex_rejects_a_rollout_if_growing_it_restores_a_consumed_rewrite() {
        let (partial, collector) = scan_live_codex(LiveCodexChange::RewriteAndRestore);
        assert!(
            partial && collector.truncated,
            "growth must not hide a rewrite of consumed bytes"
        );
        assert!(collector.row_list.is_empty(), "discard the transient record");
    }

    #[test]
    fn codex_rejects_a_rollout_shrunk_during_the_body_read() {
        let (partial, collector) = scan_live_codex(LiveCodexChange::Shrink);
        assert!(partial && collector.truncated, "a shrink must defer the rollout");
        assert!(collector.row_list.is_empty(), "discard the row read before the shrink");
    }

    #[test]
    fn codex_rejects_a_rollout_rewritten_and_restored_during_the_body_read() {
        thread_local! {
            static REWRITE: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
        }

        fn rewrite_once(_: &str, collector: &mut Collector, kind: &str, key: &str, _: &mut LineBox) {
            let Some(path) = REWRITE.with(|rewrite| rewrite.borrow_mut().take()) else {
                return;
            };
            let file = std::fs::File::open(&path).unwrap();
            let original = std::fs::read(&path).unwrap();
            let before = codex::file_stamp(&file).unwrap();
            let mtime = file.metadata().unwrap().modified().unwrap();
            let cap = Instant::now() + std::time::Duration::from_secs(5);
            loop {
                std::fs::write(
                    &path,
                    b"{\"type\":\"session_meta\",\"payload\":{\"id\":\"other-session\"}}\n",
                )
                .unwrap();
                {
                    let mut writer = std::fs::File::create(&path).unwrap();
                    writer.write_all(&original).unwrap();
                    writer.set_modified(mtime).unwrap();
                }
                let after = codex::file_stamp(&file).unwrap();
                if after.ctime_ns != before.ctime_ns {
                    assert_eq!(
                        (after.dev, after.ino, after.size, after.mtime_ns),
                        (before.dev, before.ino, before.size, before.mtime_ns)
                    );
                    break;
                }
                assert!(
                    Instant::now() < cap,
                    "the rollout change stamp did not advance in five seconds"
                );
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            collector.add(kind, key, "fixture-model", None, "2026-11-15T13", [100, 0, 0, 0], 0.0);
        }

        let home = tempfile::tempdir().unwrap();
        let original = b"{\"type\":\"session_meta\",\"payload\":{\"id\":\"original-session\"}}\n";
        let _clock = crate::clock::VirtualClock::install();
        for (name, bytes) in [
            ("rollout-original.jsonl", original.to_vec()),
            ("rollout-original.jsonl.zst", zstd::bulk::compress(original, 1).unwrap()),
        ] {
            let path = home.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            REWRITE.with(|rewrite| *rewrite.borrow_mut() = Some(path.clone()));
            let mut collector = Collector::with_prior(0, 20.0, PriorState::default());
            let partial = scan_codex_groups_cached(&mut collector, &[path], rewrite_once, None, None);
            assert!(
                partial && collector.truncated,
                "{name}: an in-place rewrite must leave the scan partial"
            );
            assert!(
                collector.row_list.is_empty(),
                "{name}: discard rows read during the rewrite"
            );
        }
    }

    #[test]
    fn a_skippable_archive_tail_stops_at_the_scan_deadline() {
        const TAIL_BYTES: usize = 16 << 20;
        let lines = b"{\"type\":\"first\"}\n{\"type\":\"last\"}\n";
        let mut archive = zstd::bulk::compress(lines, 1).expect("compress the lines");
        let tail_from = archive.len() as u64;
        archive.extend_from_slice(&0x184d_2a50u32.to_le_bytes());
        archive.extend_from_slice(&(TAIL_BYTES as u32).to_le_bytes());
        archive.resize(archive.len() + TAIL_BYTES, 0);
        let _clock = crate::clock::VirtualClock::install();
        let mut collector = Collector::with_prior(0, 1.0, PriorState::default());
        let tail_reads = std::rc::Rc::new(std::cell::Cell::new(0));
        let source = SlowTail {
            bytes: io::Cursor::new(archive),
            tail_from,
            tail_reads: tail_reads.clone(),
        };
        let decoder = zstd::stream::read::Decoder::new(UntilDeadline::over(source, &collector)).expect("decoder");
        let mut line_box = LineBox::default();
        let outcome = read_lines(&mut collector, "claude", decoder, "key", no_rows, None, &mut line_box);
        assert_eq!(outcome, Outcome::Cut, "the tail read ended at the deadline");
        assert!(collector.truncated);
        assert_eq!(line_box.through, lines.len() as u64, "both lines stay read");
        assert!(
            (1..=11).contains(&tail_reads.get()),
            "a one second scan reads the tail for one second, not to its end: {} reads",
            tail_reads.get()
        );
    }

    struct SlowSource {
        bytes: io::Cursor<Vec<u8>>,
        reads: std::rc::Rc<std::cell::Cell<usize>>,
    }

    impl Read for SlowSource {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.reads.set(self.reads.get() + 1);
            crate::clock::advance(std::time::Duration::from_millis(100));
            self.bytes.read(buffer)
        }
    }

    fn archive_behind_a_skippable_frame() -> Vec<u8> {
        const SKIPPED_BYTES: usize = 16 << 20;
        let header = b"{\"type\":\"session_meta\",\"payload\":{\"id\":\"late-header\"}}\n";
        let mut archive = Vec::new();
        archive.extend_from_slice(&0x184d_2a50u32.to_le_bytes());
        archive.extend_from_slice(&(SKIPPED_BYTES as u32).to_le_bytes());
        archive.resize(archive.len() + SKIPPED_BYTES, 0);
        archive.extend_from_slice(&zstd::bulk::compress(header, 1).expect("compress the header"));
        archive
    }

    #[test]
    fn r77_astra_an_archive_header_read_stops_at_the_scan_deadline() {
        let _clock = crate::clock::VirtualClock::install();
        let reads = std::rc::Rc::new(std::cell::Cell::new(0));
        let source = SlowSource {
            bytes: io::Cursor::new(archive_behind_a_skippable_frame()),
            reads: reads.clone(),
        };
        let deadline = crate::clock::now() + std::time::Duration::from_secs(1);
        let peek = codex::archive_session_id(source, Some(deadline));
        assert!(
            matches!(peek, codex::SessionPeek::Unreadable),
            "the header behind the skipped frame is not reached inside the budget"
        );
        assert!(
            (1..=11).contains(&reads.get()),
            "a one second budget reads for one second, not to the header: {} reads",
            reads.get()
        );

        let unhurried = SlowSource {
            bytes: io::Cursor::new(archive_behind_a_skippable_frame()),
            reads: std::rc::Rc::new(std::cell::Cell::new(0)),
        };
        assert!(
            matches!(codex::archive_session_id(unhurried, None), codex::SessionPeek::Found(id) if id == "late-header"),
            "the same archive names its session when nothing limits the read"
        );
    }

    #[test]
    fn r77_astra_a_header_read_that_meets_the_deadline_leaves_the_scan_partial() {
        let dir = tempfile::tempdir().expect("tempdir");
        let archive = dir.path().join("rollout-2026-11-15T13-00-00-late.jsonl.zst");
        std::fs::write(&archive, archive_behind_a_skippable_frame()).expect("write the archive");
        let _clock = crate::clock::VirtualClock::install();
        let mut collector = Collector::with_prior(0, 1.0, PriorState::default());
        let peek = |_: &Path| {
            crate::clock::advance(std::time::Duration::from_secs(2));
            (codex::SessionPeek::Unreadable, None)
        };
        let paths = [archive];
        let expired = scan_codex_groups_with(&mut collector, &paths, no_rows, None, &peek, &content_length);
        assert!(expired && collector.truncated, "the pass ends partial");
        assert!(
            collector.unreadable_logs.is_empty() && collector.codex_compressed_unread.is_empty(),
            "a header read cut by the deadline is not a damaged rollout"
        );
    }

    fn ranking_pass(paths: &[PathBuf], order: Vec<String>, groups: HashMap<String, Vec<PathBuf>>) -> CodexPass<'_> {
        let mut pass = CodexPass::new(paths);
        pass.next_path = paths.len();
        pass.order = order.into();
        pass.groups = groups;
        pass
    }

    #[test]
    fn r74_wincodex_loop2_stops_at_deadline() {
        let dir = tempfile::tempdir().expect("tempdir");
        let p1 = dir.path().join("rollout-2026-11-15T13-00-00-a.jsonl");
        let p2 = dir.path().join("rollout-2026-11-15T13-00-01-b.jsonl");
        std::fs::write(&p1, "{\"type\":\"session_meta\",\"payload\":{\"id\":\"s1\"}}\n").expect("write p1");
        std::fs::write(&p2, "{\"type\":\"session_meta\",\"payload\":{\"id\":\"s2\"}}\n").expect("write p2");
        let mut collector = Collector::with_prior(0, 0.0, PriorState::default());
        let order = vec!["k1".to_owned(), "k2".to_owned()];
        let groups = HashMap::from([("k1".to_owned(), vec![p1]), ("k2".to_owned(), vec![p2])]);
        let mut pass = ranking_pass(&[], order, groups);
        let deadline = collector.deadline();
        let (work, step) = rank_codex_groups(&mut collector, &mut pass, &content_length, deadline);
        assert!(
            work.is_empty(),
            "expired collector must stop Loop 2 before ranking groups"
        );
        assert_eq!(step, CodexStep::Expired);
        assert!(collector.truncated, "expired Loop 2 must mark collector truncated");
    }

    fn ranking_fixture(count: usize) -> (tempfile::TempDir, Vec<String>, HashMap<String, Vec<PathBuf>>) {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut order = Vec::new();
        let mut groups = HashMap::new();
        for index in 0..count {
            let key = format!("k{index}");
            let path = dir
                .path()
                .join(format!("rollout-2026-11-15T13-00-{index:02}-s{index}.jsonl"));
            std::fs::write(
                &path,
                format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"s{index}\"}}}}\n"),
            )
            .expect("write rollout");
            order.push(key.clone());
            groups.insert(key, vec![path]);
        }
        (dir, order, groups)
    }

    fn slow_length(_: &Path) -> Option<u64> {
        crate::clock::advance(std::time::Duration::from_millis(40));
        Some(1)
    }

    #[test]
    fn r75_expired_ranking_keeps_the_groups_it_ranked() {
        let _clock = crate::clock::VirtualClock::install();
        let (_dir, order, groups) = ranking_fixture(8);
        let total = order.len();
        let mut collector = Collector::with_prior(0, 0.11, PriorState::default());
        let mut pass = ranking_pass(&[], order, groups);
        let deadline = collector.deadline();
        let (work, step) = rank_codex_groups(&mut collector, &mut pass, &slow_length, deadline);
        assert!(!work.is_empty(), "at least one group ranked before the deadline");
        assert!(work.len() < total, "the deadline must cut this pass short");
        assert_eq!(step, CodexStep::Expired, "a cut pass must report itself cut");
        assert_eq!(work.len() + pass.order.len(), total, "unranked groups stay queued");
        assert!(collector.truncated, "a cut pass must stay honestly incomplete");
    }

    #[test]
    fn r76_wincodex_ranking_pauses_at_its_phase_and_resumes() {
        let _clock = crate::clock::VirtualClock::install();
        let (_dir, order, groups) = ranking_fixture(8);
        let total = order.len();
        let mut collector = Collector::with_prior(0, 30.0, PriorState::default());
        let mut pass = ranking_pass(&[], order, groups);
        let mut ranked: Vec<String> = Vec::new();
        let mut rounds = 0usize;
        while !pass.finished() {
            rounds += 1;
            assert!(rounds <= total, "ranking made no progress between phases");
            let pause_at = crate::clock::now() + std::time::Duration::from_millis(50);
            let (work, step) = rank_codex_groups(&mut collector, &mut pass, &slow_length, pause_at);
            assert!(!work.is_empty(), "round {rounds} ranked nothing");
            assert_ne!(step, CodexStep::Expired);
            ranked.extend(work.into_iter().map(|(_, _, key, _)| key));
        }
        ranked.sort();
        ranked.dedup();
        assert_eq!(ranked.len(), total, "every group is ranked exactly once");
        assert!(rounds > 1, "the phase must pause ranking at least once");
        assert!(!collector.truncated, "a paused phase is not a cut pass");
    }

    const R76_SLOT_MS: i64 = 600_000;
    const R76_NOW_MS: i64 = 1_795_212_000_000;
    const R76_OLD_MS: i64 = R76_NOW_MS - 5 * 86_400_000;
    const R76_RECENT_MS: i64 = R76_NOW_MS - 3_600_000;
    const R76_SETTLED_BEFORE_MS: i64 = R76_NOW_MS - 3 * 86_400_000;
    const R76_OLD_USE: &str = "2026-11-15T12:00:00Z";
    const R76_RECENT_USE: &str = "2026-11-20T20:00:00Z";
    const R76_STAMP_SETTLE: std::time::Duration = std::time::Duration::from_millis(60);

    struct R76Rollout {
        day: u32,
        stamp: String,
        session: usize,
        turns: u64,
        mtime_ms: i64,
    }

    impl R76Rollout {
        fn plain(index: usize, mtime_ms: i64) -> Self {
            R76Rollout {
                day: 10 + (index % 4) as u32,
                stamp: format!("{:02}-{:02}", index / 60, index % 60),
                session: index,
                turns: 1 + (index % 3) as u64,
                mtime_ms,
            }
        }
    }

    fn r76_write(sessions: &Path, rollout: &R76Rollout) -> PathBuf {
        let day = sessions.join("2026").join("11").join(format!("{:02}", rollout.day));
        r76_write_in(&day, rollout)
    }

    fn r76_archive(sessions: &Path, rollout: &R76Rollout) -> PathBuf {
        r76_write_in(&sessions.with_file_name("archived_sessions"), rollout)
    }

    fn r76_write_in(day: &Path, rollout: &R76Rollout) -> PathBuf {
        let id = format!("00000000-0000-4000-8000-{:012}", rollout.session);
        std::fs::create_dir_all(day).expect("create rollout folder");
        let path = day.join(format!(
            "rollout-2026-11-{:02}T12-{}-{id}.jsonl",
            rollout.day, rollout.stamp
        ));
        let used_at = if rollout.mtime_ms >= R76_SETTLED_BEFORE_MS {
            R76_RECENT_USE
        } else {
            R76_OLD_USE
        };
        let mut body = String::new();
        body.push_str(&format!(
            "{}\n",
            json!({"type": "session_meta", "payload": {"id": id, "model_provider": "openai"}})
        ));
        body.push_str(&format!(
            "{}\n",
            json!({"type": "turn_context", "payload": {"model": "gpt-6.1-sol"}})
        ));
        for turn in 1..=rollout.turns {
            let input = turn * (100 + rollout.session as u64);
            body.push_str(&format!(
                "{}\n",
                json!({
                    "timestamp": used_at,
                    "type": "event_msg",
                    "payload": {
                        "type": "token_count",
                        "info": {"total_token_usage": {"input_tokens": input, "output_tokens": turn}}
                    }
                })
            ));
        }
        std::fs::write(&path, body).expect("write rollout");
        let mtime = std::time::UNIX_EPOCH + std::time::Duration::from_millis(rollout.mtime_ms as u64);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .expect("open rollout")
            .set_modified(mtime)
            .expect("set rollout mtime");
        path
    }

    struct R76Home {
        _home: tempfile::TempDir,
        sessions: PathBuf,
    }

    fn r76_home(rollouts: &[R76Rollout]) -> R76Home {
        let home = tempfile::tempdir().expect("tempdir");
        let sessions = home.path().join(".codex").join("sessions");
        for rollout in rollouts {
            r76_write(&sessions, rollout);
        }
        R76Home { _home: home, sessions }
    }

    #[derive(Default)]
    struct R76Server {
        min_date_ms: i64,
        line_budget: Option<u64>,
        slow_peeks: HashMap<PathBuf, u64>,
        prefill_rows: usize,
        prints: serde_json::Map<String, Value>,
        rows: std::collections::BTreeMap<String, u64>,
        emitted: std::collections::BTreeMap<String, usize>,
        peek_hook: Option<R76PeekHook>,
    }

    type R76PeekHook = Box<dyn Fn(&Path)>;

    struct R76Pass {
        cut: bool,
        added: usize,
        tokens: std::collections::BTreeMap<String, u64>,
        peeks: usize,
        lengths: usize,
        settled_and_fresh: usize,
    }

    fn r76_pass(
        sessions: &Path,
        server: &mut R76Server,
        settled_before: Option<i64>,
        budget: f64,
        peek_ms: u64,
        length_ms: u64,
    ) -> R76Pass {
        r76_pass_found(sessions, server, settled_before, budget, peek_ms, length_ms, true)
    }

    fn r76_pass_found(
        sessions: &Path,
        server: &mut R76Server,
        settled_before: Option<i64>,
        budget: f64,
        peek_ms: u64,
        length_ms: u64,
        archive_found: bool,
    ) -> R76Pass {
        std::thread::sleep(R76_STAMP_SETTLE);
        let _clock = crate::clock::VirtualClock::install();
        let peeks = std::cell::Cell::new(0usize);
        let lengths = std::cell::Cell::new(0usize);
        let slow_peeks = server.slow_peeks.clone();
        let hook = server.peek_hook.take();
        let peek = |path: &Path| {
            peeks.set(peeks.get() + 1);
            if let Some(hook) = &hook {
                hook(path);
            }
            let pause = slow_peeks.get(path).copied().unwrap_or(peek_ms);
            crate::clock::advance(std::time::Duration::from_millis(pause));
            codex::grouping_header(path, None)
        };
        let length = |path: &Path| {
            lengths.set(lengths.get() + 1);
            crate::clock::advance(std::time::Duration::from_millis(length_ms));
            content_length(path)
        };
        let mut store = json!({"settledSlot": R76_NOW_MS / R76_SLOT_MS, "settledBefore": {}});
        if let Some(cutoff) = settled_before {
            store["settledBefore"]["codex"] = json!(cutoff);
        }
        let mut prior = serde_json::Map::new();
        prior.insert("_store".to_owned(), store);
        prior.insert("codex".to_owned(), Value::Object(server.prints.clone()));
        let mut collector = Collector::with_prior(server.min_date_ms, budget, PriorState::from_map(&prior));
        collector.lines_left = server.line_budget;
        for index in 0..server.prefill_rows {
            collector.add(
                "claude",
                &format!("prefill-{index}"),
                "prefill",
                None,
                "2026-11-20T20",
                [1, 0, 0, 0],
                0.0,
            );
        }
        let accept =
            |name: &str| name.starts_with("rollout-") && (name.ends_with(".jsonl") || name.ends_with(".jsonl.zst"));
        let mut paths = fsx::walk_files("codex", sessions, &accept, &mut collector, None);
        let archived = sessions.with_file_name("archived_sessions");
        if !archive_found {
            collector.search_limit(
                "codex",
                crate::discover::SIGNATURE_MAX_CHILDREN,
                Some(crate::discover::SIGNATURE_MAX_CHILDREN + 1),
            );
        } else if archived.is_dir() {
            paths.extend(fsx::walk_files("codex", &archived, &accept, &mut collector, None));
        }
        let cut = scan_codex_groups_with(&mut collector, &paths, codex::parse_line, None, &peek, &length);
        assert_eq!(
            cut, collector.truncated,
            "a cut pass must answer truncated, and only a cut pass"
        );
        if collector.truncated || collector.row_cap {
            collector.keep_confirmed_kind("codex");
        }
        let mut tokens = std::collections::BTreeMap::new();
        for row in collector.row_list.iter().filter(|row| row.kind == "codex") {
            *tokens.entry(row.filekey.clone()).or_default() += row.tokens[0];
        }
        let mut clocks: HashMap<String, i64> = HashMap::new();
        for ((kind, key), at) in &collector.verified_clocks {
            if kind == "codex" {
                let seen = clocks.entry(key.clone()).or_insert(*at);
                *seen = (*seen).max(*at);
            }
        }
        let settled_and_fresh = match (collector.settled.get("codex"), collector.fresh.get("codex")) {
            (Some(settled), Some(fresh)) => settled
                .keys()
                .filter(|key| fresh.contains_key(&key.to_hex_string()))
                .count(),
            _ => 0,
        };
        let before = server.prints.len();
        let mut confirmed: HashSet<String> = HashSet::new();
        let mut resumed: HashSet<String> = HashSet::new();
        for (key, mut print) in collector.fresh.remove("codex").unwrap_or_default() {
            if print.progress.as_ref().is_some_and(|progress| progress.from.is_some()) {
                resumed.insert(key.clone());
            }
            let saved = collector.prior_print("codex", &key);
            let retained = (util::same_prior_print(saved, &print) || print.progress.is_some())
                .then(|| saved.and_then(crate::prior::PriorPrint::newest_usage_ms))
                .flatten();
            print.newest_usage_ms = clocks.get(&key).copied().into_iter().chain(retained).max();
            print.usage_clock = true;
            confirmed.insert(key.clone());
            server.prints.insert(key, print.to_json());
        }
        for (key, slot) in collector.settled.remove("codex").unwrap_or_default() {
            let key = key.to_hex_string();
            let saved = server
                .prints
                .get_mut(&key)
                .and_then(Value::as_object_mut)
                .expect("a settled confirm names a saved print");
            saved.insert("settledCheckedSlot".to_owned(), json!(slot));
            confirmed.insert(key);
        }
        if !cut && !collector.discovery_truncated {
            server.prints.retain(|key, _| confirmed.contains(key));
        }
        for (key, input) in &tokens {
            if resumed.contains(key) {
                *server.rows.entry(key.clone()).or_default() += *input;
                server.emitted.entry(key.clone()).or_insert(1);
            } else {
                server.rows.insert(key.clone(), *input);
                *server.emitted.entry(key.clone()).or_default() += 1;
            }
        }
        R76Pass {
            cut,
            added: server.prints.len().saturating_sub(before) + resumed.len(),
            tokens,
            peeks: peeks.get(),
            lengths: lengths.get(),
            settled_and_fresh,
        }
    }

    fn r76_reference(sessions: &Path) -> std::collections::BTreeMap<String, u64> {
        let mut server = R76Server::default();
        let pass = r76_pass(sessions, &mut server, None, 30.0, 0, 0);
        assert!(!pass.cut, "the unhurried reference pass must finish");
        pass.tokens
    }

    fn r76_converge(
        home: &R76Home,
        server: &mut R76Server,
        settled_before: Option<i64>,
        budget: f64,
        peek_ms: u64,
        length_ms: u64,
        max_passes: usize,
    ) -> usize {
        let expected = r76_reference(&home.sessions);
        let mut passes = 0usize;
        loop {
            passes += 1;
            assert!(
                passes <= max_passes,
                "no complete pass after {max_passes} passes: {} of {} prints saved",
                server.prints.len(),
                expected.len()
            );
            let pass = r76_pass(&home.sessions, server, settled_before, budget, peek_ms, length_ms);
            for (key, input) in &pass.tokens {
                assert!(
                    expected.get(key).is_some_and(|want| input <= want),
                    "pass {passes} read one session more than once"
                );
            }
            if !pass.cut {
                break;
            }
            assert!(
                pass.added > 0,
                "cut pass {passes} saved no new print: {} of {} saved",
                server.prints.len(),
                expected.len()
            );
        }
        assert_eq!(
            server.prints.len(),
            expected.len(),
            "every session must end with its saved print"
        );
        assert_eq!(server.rows, expected, "every session's rows must arrive");
        passes
    }

    fn r76_rows_once(server: &R76Server) {
        let repeated: Vec<&usize> = server.emitted.values().filter(|count| **count != 1).collect();
        assert!(
            repeated.is_empty(),
            "rows were emitted again for unchanged sessions: {repeated:?}"
        );
    }

    fn r76_quiet(
        home: &R76Home,
        server: &mut R76Server,
        settled_before: Option<i64>,
        budget: f64,
        peek_ms: u64,
        length_ms: u64,
    ) {
        let quiet = r76_pass(&home.sessions, server, settled_before, budget, peek_ms, length_ms);
        assert!(!quiet.cut, "a pass over unchanged sessions must finish");
        assert!(quiet.tokens.is_empty(), "a pass over unchanged sessions emits no rows");
        assert_eq!(quiet.peeks, 0, "unchanged sessions must not be peeked again");
        assert_eq!(quiet.lengths, 0, "unchanged sessions must not be ranked again");
    }

    fn r76_files(count: usize, mtime_ms: i64) -> Vec<R76Rollout> {
        (0..count).map(|index| R76Rollout::plain(index, mtime_ms)).collect()
    }

    #[test]
    fn r76_wincodex_cold_start_loop1_cut_converges() {
        let home = r76_home(&r76_files(8, R76_OLD_MS));
        let mut server = R76Server::default();
        let passes = r76_converge(&home, &mut server, None, 0.22, 40, 0, 6);
        assert!(passes > 1, "the fixture must need more than one pass");
        r76_rows_once(&server);
        r76_quiet(&home, &mut server, None, 0.22, 40, 0);
    }

    #[test]
    fn r76_wincodex_cold_start_loop2_cut_converges() {
        let home = r76_home(&r76_files(8, R76_OLD_MS));
        let mut server = R76Server::default();
        let passes = r76_converge(&home, &mut server, None, 0.11, 0, 40, 8);
        assert!(passes > 1, "the fixture must need more than one pass");
        r76_rows_once(&server);
        r76_quiet(&home, &mut server, None, 0.11, 0, 40);
    }

    #[test]
    fn r76_wincodex_recent_files_after_settled_before_converge() {
        let home = r76_home(&r76_files(8, R76_RECENT_MS));
        let mut server = R76Server::default();
        let settled = Some(R76_SETTLED_BEFORE_MS);
        let passes = r76_converge(&home, &mut server, settled, 0.24, 25, 25, 8);
        assert!(passes > 1, "the fixture must need more than one pass");
        r76_rows_once(&server);
        r76_quiet(&home, &mut server, settled, 0.24, 25, 25);
    }

    #[test]
    fn r76_wincodex_fitting_budget_finishes_in_one_pass() {
        let settled = Some(R76_SETTLED_BEFORE_MS);
        for (peek_ms, length_ms) in [(40, 0), (0, 40)] {
            let home = r76_home(&r76_files(8, R76_RECENT_MS));
            let mut server = R76Server::default();
            let passes = r76_converge(&home, &mut server, settled, 0.55, peek_ms, length_ms, 1);
            assert_eq!(passes, 1, "work that fits the budget must finish in one pass");
            r76_rows_once(&server);
            r76_quiet(&home, &mut server, settled, 0.55, peek_ms, length_ms);
        }
    }

    #[test]
    fn r76_wincodex_gap_b_backlog_progresses_every_pass() {
        let settled = Some(R76_SETTLED_BEFORE_MS);
        let old = r76_files(20, R76_OLD_MS);
        let home = r76_home(&old);
        let mut server = R76Server::default();
        let first = r76_pass(&home.sessions, &mut server, settled, 30.0, 0, 0);
        assert!(!first.cut);
        assert_eq!(server.prints.len(), 20);
        let settle = r76_pass(&home.sessions, &mut server, settled, 30.0, 0, 0);
        assert!(!settle.cut && settle.tokens.is_empty() && settle.peeks == 0);
        for index in 20..60 {
            r76_write(&home.sessions, &R76Rollout::plain(index, R76_RECENT_MS));
        }
        server.emitted.clear();
        let passes = r76_converge(&home, &mut server, settled, 0.15, 10, 5, 12);
        assert!(passes > 2, "the backlog must span several cut passes");
        assert_eq!(server.emitted.len(), 40, "only the new sessions are read");
        r76_rows_once(&server);
        r76_quiet(&home, &mut server, settled, 0.15, 10, 5);
    }

    #[test]
    fn r76_wincodex_settled_old_files_control_converges() {
        let settled = Some(R76_SETTLED_BEFORE_MS);
        let home = r76_home(&r76_files(8, R76_OLD_MS));
        let mut server = R76Server::default();
        let passes = r76_converge(&home, &mut server, settled, 0.11, 0, 40, 8);
        assert!(passes > 1, "the fixture must need more than one pass");
        r76_rows_once(&server);
        r76_quiet(&home, &mut server, settled, 0.11, 0, 40);
    }

    #[test]
    fn r76_wincodex_late_copy_outranks_only_when_larger() {
        let home = r76_home(&[]);
        let small = r76_write(
            &home.sessions,
            &R76Rollout {
                day: 11,
                stamp: "00-00".to_owned(),
                session: 0,
                turns: 2,
                mtime_ms: R76_RECENT_MS,
            },
        );
        let larger = r76_write(
            &home.sessions,
            &R76Rollout {
                day: 10,
                stamp: "00-00".to_owned(),
                session: 0,
                turns: 3,
                mtime_ms: R76_RECENT_MS,
            },
        );
        let smaller = r76_write(
            &home.sessions,
            &R76Rollout {
                day: 12,
                stamp: "00-00".to_owned(),
                session: 0,
                turns: 1,
                mtime_ms: R76_RECENT_MS,
            },
        );
        let mut collector = Collector::with_prior(0, 30.0, PriorState::default());
        let mut pass = CodexPass::new(&[]);
        pass.handled.insert("k".to_owned(), CodexHandled::Read(small.clone()));
        pass.add_member(&mut collector, "k".to_owned(), &smaller, &content_length);
        assert!(!pass.outranked, "a smaller late copy leaves the read copy first");
        assert!(
            pass.order.is_empty() && pass.groups.is_empty(),
            "a handled session is not queued again"
        );
        pass.add_member(&mut collector, "k".to_owned(), &larger, &content_length);
        assert!(pass.outranked, "a larger late copy leaves the pass incomplete");
        assert!(
            pass.order.is_empty() && pass.groups.is_empty(),
            "a handled session is not read twice"
        );

        let mut pass = CodexPass::new(&[]);
        pass.handled.insert(
            "k".to_owned(),
            CodexHandled::Confirmed(small.clone(), vec![small.clone()]),
        );
        collector
            .fresh
            .entry("codex".to_owned())
            .or_default()
            .insert("k".to_owned(), util::fingerprint(&small).expect("small print"));
        pass.add_member(&mut collector, "k".to_owned(), &smaller, &content_length);
        assert!(pass.order.is_empty() && pass.groups.is_empty());
        assert!(collector.fresh["codex"].contains_key("k"), "a kept confirm stays");
        pass.add_member(&mut collector, "k".to_owned(), &larger, &content_length);
        assert!(!pass.outranked, "a confirmed copy reopens for a larger late copy");
        assert_eq!(pass.order, ["k".to_owned()]);
        assert_eq!(
            pass.groups["k"],
            vec![small.clone(), larger.clone()],
            "the confirmed copy ranks again with the larger copy"
        );
        assert!(
            !collector.fresh["codex"].contains_key("k"),
            "the reopened group owns the session's print"
        );

        let mut pass = CodexPass::new(&[]);
        pass.handled.insert("k".to_owned(), CodexHandled::Failed);
        pass.add_member(&mut collector, "k".to_owned(), &smaller, &content_length);
        assert!(
            !pass.outranked,
            "a session whose copies all failed reopens for any late copy"
        );
        assert_eq!(pass.groups["k"], vec![smaller]);
    }

    #[test]
    fn r76_wincodex_parked_known_session_reopens_for_a_late_copy() {
        let home = r76_home(&[]);
        let known = r76_write(
            &home.sessions,
            &R76Rollout {
                day: 11,
                stamp: "00-00".to_owned(),
                session: 0,
                turns: 1,
                mtime_ms: R76_RECENT_MS,
            },
        );
        let late = r76_write(
            &home.sessions,
            &R76Rollout {
                day: 10,
                stamp: "00-00".to_owned(),
                session: 0,
                turns: 3,
                mtime_ms: R76_RECENT_MS,
            },
        );
        let mut collector = Collector::with_prior(0, 30.0, PriorState::default());
        let mut pass = CodexPass::new(&[]);
        pass.known.insert(known.clone(), R76_RECENT_MS as i128 * 1_000_000);
        pass.add_member(&mut collector, "k".to_owned(), &known, &content_length);
        let deadline = collector.deadline();
        let (work, step) = rank_codex_groups(&mut collector, &mut pass, &content_length, deadline);
        assert!(work.is_empty(), "a known session waits for the end of the pass");
        assert_eq!(step, CodexStep::Finished);
        assert!(pass.parked.contains("k"));
        pass.add_member(&mut collector, "k".to_owned(), &late, &content_length);
        assert!(!pass.parked.contains("k"), "a late copy reopens the parked session");
        let (work, _) = rank_codex_groups(&mut collector, &mut pass, &content_length, deadline);
        assert_eq!(work.len(), 1);
        assert_eq!(work[0].3, vec![late, known], "the larger copy ranks first");
        assert!(!pass.outranked);
        assert!(pass.confirm_parked(0).is_empty(), "nothing is left parked");
    }

    #[test]
    fn r76_wincodex_larger_copy_found_late_replaces_the_smaller_read() {
        let mut rollouts: Vec<R76Rollout> = (0..6)
            .map(|index| R76Rollout {
                day: 11,
                stamp: format!("01-{index:02}"),
                session: index + 1,
                turns: 1,
                mtime_ms: R76_RECENT_MS,
            })
            .collect();
        rollouts.push(R76Rollout {
            day: 11,
            stamp: "00-00".to_owned(),
            session: 0,
            turns: 1,
            mtime_ms: R76_RECENT_MS,
        });
        rollouts.push(R76Rollout {
            day: 10,
            stamp: "00-00".to_owned(),
            session: 0,
            turns: 3,
            mtime_ms: R76_RECENT_MS,
        });
        let home = r76_home(&rollouts);
        let mut server = R76Server::default();
        let settled = Some(R76_SETTLED_BEFORE_MS);
        r76_converge(&home, &mut server, settled, 0.4, 40, 0, 3);
        let quiet = r76_pass(&home.sessions, &mut server, settled, 0.4, 40, 0);
        assert!(!quiet.cut, "a pass over unchanged sessions must finish");
        assert!(quiet.tokens.is_empty(), "a pass over unchanged sessions emits no rows");
        assert_eq!(quiet.peeks, 1, "only the unsaved copy is peeked again");
    }

    fn r76_copy(session: usize, turns: u64, day: u32, mtime_ms: i64) -> R76Rollout {
        R76Rollout {
            day,
            stamp: format!("00-{session:02}"),
            session,
            turns,
            mtime_ms,
        }
    }

    fn r76_key(session: usize) -> String {
        codex::file_key_for(&format!("00000000-0000-4000-8000-{session:012}"))
    }

    fn r76_saved_owners(count: usize, settled_owner: bool, turns: u64) -> (R76Home, R76Server, Option<i64>) {
        let home = r76_home(&[]);
        let mtime = if settled_owner { R76_OLD_MS } else { R76_RECENT_MS };
        for session in 0..count {
            r76_archive(&home.sessions, &r76_copy(session, turns, 14, mtime));
        }
        let settled = Some(R76_SETTLED_BEFORE_MS);
        let mut server = R76Server::default();
        let first = r76_pass(&home.sessions, &mut server, settled, 30.0, 0, 0);
        assert!(!first.cut);
        assert_eq!(server.prints.len(), count);
        let quiet = r76_pass(&home.sessions, &mut server, settled, 30.0, 0, 0);
        assert!(!quiet.cut && quiet.tokens.is_empty() && quiet.peeks == 0);
        server.emitted.clear();
        (home, server, settled)
    }

    #[test]
    fn r76_fix1_shorter_copies_beside_settled_owners_keep_a_fitting_pass_quiet() {
        let (home, mut server, settled) = r76_saved_owners(5, true, 3);
        let saved = server.rows.clone();
        for session in 0..5 {
            r76_write(&home.sessions, &r76_copy(session, 1, 20, R76_RECENT_MS));
        }
        let pass = r76_pass(&home.sessions, &mut server, settled, 0.55, 60, 0);
        assert!(!pass.cut, "a pass whose work fits the budget must finish");
        assert!(
            pass.tokens.is_empty(),
            "a shorter copy must not replace its saved owner"
        );
        assert_eq!(server.rows, saved);
        assert_eq!(server.prints.len(), 5);
    }

    #[test]
    fn r76_fix1_one_shorter_copy_never_oscillates() {
        for settled_owner in [false, true] {
            let (home, mut server, settled) = r76_saved_owners(1, settled_owner, 3);
            let saved = server.rows.clone();
            r76_write(&home.sessions, &r76_copy(0, 1, 20, R76_RECENT_MS));
            for round in 1..=4 {
                let pass = r76_pass(&home.sessions, &mut server, settled, 0.065, 40, 0);
                assert!(!pass.cut, "pass {round} must finish (settled owner {settled_owner})");
                assert!(
                    pass.tokens.is_empty(),
                    "pass {round} read the shorter copy (settled owner {settled_owner})"
                );
                assert_eq!(server.rows, saved);
            }
        }
    }

    #[test]
    fn r76_fix1_two_shorter_copies_never_livelock() {
        for settled_owner in [false, true] {
            let (home, mut server, settled) = r76_saved_owners(2, settled_owner, 3);
            let saved = server.rows.clone();
            for session in 0..2 {
                r76_write(&home.sessions, &r76_copy(session, 1, 20, R76_RECENT_MS));
            }
            for round in 1..=4 {
                let pass = r76_pass(&home.sessions, &mut server, settled, 0.12, 40, 0);
                assert!(!pass.cut, "pass {round} must finish (settled owner {settled_owner})");
                assert!(
                    pass.tokens.is_empty(),
                    "pass {round} read a shorter copy (settled owner {settled_owner})"
                );
                assert_eq!(server.rows, saved);
            }
        }
    }

    #[test]
    fn r76_fix1_expiry_between_copies_keeps_the_saved_session() {
        let (home, mut server, settled) = r76_saved_owners(1, false, 3);
        let saved = server.rows[&r76_key(0)];
        r76_write(&home.sessions, &r76_copy(0, 1, 20, R76_RECENT_MS));
        for session in 1..5 {
            r76_write(
                &home.sessions,
                &R76Rollout {
                    day: 20,
                    stamp: format!("01-{session:02}"),
                    session,
                    turns: 1,
                    mtime_ms: R76_RECENT_MS,
                },
            );
        }
        let pass = r76_pass(&home.sessions, &mut server, settled, 0.14, 40, 0);
        assert!(pass.cut, "the fixture must expire before the saved copy");
        assert!(
            !pass.tokens.contains_key(&r76_key(0)),
            "a cut pass must not send the shorter copy"
        );
        assert_eq!(server.rows[&r76_key(0)], saved);
    }

    #[test]
    fn r76_fix3_a_file_cut_mid_read_adds_its_resumed_rows() {
        let home = r76_home(&[]);
        r76_write(&home.sessions, &r76_copy(0, 6, 20, R76_RECENT_MS));
        let want = r76_reference(&home.sessions)[&r76_key(0)];
        let mut server = R76Server {
            line_budget: Some(4),
            ..R76Server::default()
        };
        let cut = r76_pass(&home.sessions, &mut server, None, 30.0, 0, 0);
        assert!(cut.cut, "the line budget must cut the file mid-read");
        let first = cut.tokens.get(&r76_key(0)).copied().unwrap_or(0);
        assert!(
            first > 0 && first < want,
            "the cut pass must send part of the file: {first} of {want}"
        );
        server.line_budget = None;
        let resumed = r76_pass(&home.sessions, &mut server, None, 30.0, 0, 0);
        assert!(!resumed.cut);
        assert_eq!(
            resumed.tokens.get(&r76_key(0)).copied().unwrap_or(0),
            want - first,
            "the resumed pass sends only the rest of the file"
        );
        assert_eq!(
            server.rows[&r76_key(0)],
            want,
            "a resumed file's rows add to the part already sent"
        );
        r76_rows_once(&server);
    }

    #[test]
    fn r76_fix3_a_file_cut_before_its_first_turn_is_emitted_once() {
        let home = r76_home(&[]);
        r76_write(&home.sessions, &r76_copy(0, 6, 20, R76_RECENT_MS));
        let want = r76_reference(&home.sessions)[&r76_key(0)];
        let mut server = R76Server {
            line_budget: Some(2),
            ..R76Server::default()
        };
        let cut = r76_pass(&home.sessions, &mut server, None, 30.0, 0, 0);
        assert!(
            cut.cut && cut.tokens.is_empty(),
            "the cut must fall before the first turn"
        );
        server.line_budget = None;
        let resumed = r76_pass(&home.sessions, &mut server, None, 30.0, 0, 0);
        assert!(!resumed.cut);
        assert_eq!(server.rows[&r76_key(0)], want);
        assert_eq!(
            server.emitted.get(&r76_key(0)),
            Some(&1),
            "a session first sent by its resumed pass is emitted once"
        );
    }

    #[test]
    fn r76_fix3_a_pass_that_only_advances_a_resumed_file_counts_as_progress() {
        let home = r76_home(&[]);
        r76_write(&home.sessions, &r76_copy(0, 6, 20, R76_RECENT_MS));
        let want = r76_reference(&home.sessions)[&r76_key(0)];
        let mut server = R76Server {
            line_budget: Some(4),
            ..R76Server::default()
        };
        let first = r76_pass(&home.sessions, &mut server, None, 30.0, 0, 0);
        assert!(first.cut && first.added == 1);
        server.line_budget = Some(3);
        let second = r76_pass(&home.sessions, &mut server, None, 30.0, 0, 0);
        assert!(second.cut, "the second pass must cut the resumed file again");
        assert!(
            second.added > 0,
            "a pass that advances a resumed file has made progress"
        );
        server.line_budget = None;
        let last = r76_pass(&home.sessions, &mut server, None, 30.0, 0, 0);
        assert!(!last.cut);
        assert_eq!(server.rows[&r76_key(0)], want);
        r76_rows_once(&server);
    }

    #[test]
    fn r76_fix2_a_search_limit_that_drops_the_saved_root_holds_the_shorter_copy() {
        let (home, mut server, settled) = r76_saved_owners(1, false, 3);
        let saved = server.rows[&r76_key(0)];
        r76_write(&home.sessions, &r76_copy(0, 1, 20, R76_RECENT_MS));
        for session in 1..9 {
            r76_write(
                &home.sessions,
                &R76Rollout {
                    day: 20,
                    stamp: format!("01-{session:02}"),
                    session,
                    turns: 1,
                    mtime_ms: R76_RECENT_MS,
                },
            );
        }
        let limited = r76_pass_found(&home.sessions, &mut server, settled, 0.5, 40, 0, false);
        assert!(!limited.cut, "the fixture must finish within its budget");
        assert!(
            !limited.tokens.contains_key(&r76_key(0)),
            "a shorter copy must not be read while the saved copy's root is out of the search"
        );
        assert_eq!(limited.tokens.len(), 8, "the other sessions are read");
        assert_eq!(server.rows[&r76_key(0)], saved);

        let found = r76_pass(&home.sessions, &mut server, settled, 30.0, 0, 0);
        assert!(!found.cut);
        assert!(
            found.tokens.is_empty(),
            "with the saved root found again the saved copy ranks first"
        );
        assert_eq!(server.rows[&r76_key(0)], saved);
    }

    fn r76_broken_archive(day: &Path, session: usize) -> PathBuf {
        let scratch = tempfile::tempdir().expect("scratch");
        let plain = r76_write_in(scratch.path(), &r76_copy(session, 2, 20, R76_RECENT_MS));
        let mut bytes = std::fs::read(&plain).expect("read plain rollout");
        let mut noise = 0x9e37_79b9_7f4a_7c15u64;
        for _ in 0..40 {
            let pad: String = (0..500)
                .map(|_| {
                    noise ^= noise << 13;
                    noise ^= noise >> 7;
                    noise ^= noise << 17;
                    format!("{noise:016x}")
                })
                .collect();
            let line = json!({"type": "turn_context", "payload": {"model": "gpt-6.1-sol", "pad": pad}});
            bytes.extend_from_slice(format!("{line}\n").as_bytes());
        }
        let packed = zstd::bulk::compress(&bytes, 3).expect("compress rollout");
        std::fs::create_dir_all(day).expect("create day");
        let broken = day.join(format!(
            "{}.zst",
            plain.file_name().expect("rollout name").to_string_lossy()
        ));
        std::fs::write(&broken, &packed[..packed.len() * 85 / 100]).expect("write truncated archive");
        assert!(matches!(codex::session_id_of(&broken), codex::SessionPeek::Found(_)));
        broken
    }

    fn r76_confirmed_owner() -> (R76Home, R76Server) {
        let home = r76_home(&[]);
        r76_write(
            &home.sessions,
            &R76Rollout {
                day: 20,
                stamp: "00-00".to_owned(),
                session: 0,
                turns: 2,
                mtime_ms: R76_RECENT_MS,
            },
        );
        let mut server = R76Server::default();
        let first = r76_pass(&home.sessions, &mut server, None, 30.0, 0, 0);
        assert!(!first.cut);
        assert_eq!(server.rows[&r76_key(0)], 200);
        let quiet = r76_pass(&home.sessions, &mut server, None, 30.0, 0, 0);
        assert!(!quiet.cut && quiet.tokens.is_empty() && quiet.peeks == 0);
        r76_write(
            &home.sessions,
            &R76Rollout {
                day: 20,
                stamp: "00-50".to_owned(),
                session: 0,
                turns: 1,
                mtime_ms: R76_RECENT_MS,
            },
        );
        (home, server)
    }

    fn r76_slow_filler(home: &R76Home, server: &mut R76Server, session: usize, stamp: &str, peek_ms: u64) {
        let path = r76_write(
            &home.sessions,
            &R76Rollout {
                day: 20,
                stamp: stamp.to_owned(),
                session,
                turns: 1,
                mtime_ms: R76_RECENT_MS,
            },
        );
        server.slow_peeks.insert(path, peek_ms);
    }

    fn r76_hourly_archive(sessions: &Path, session: usize, turns: u64) -> PathBuf {
        let archived = sessions.with_file_name("archived_sessions");
        std::fs::create_dir_all(&archived).expect("create archive");
        let id = format!("00000000-0000-4000-8000-{session:012}");
        let path = archived.join(format!("rollout-2026-11-14T12-00-00-{id}.jsonl"));
        let mut body = String::new();
        body.push_str(&format!(
            "{}\n",
            json!({"type": "session_meta", "payload": {"id": id, "model_provider": "openai"}})
        ));
        body.push_str(&format!(
            "{}\n",
            json!({"type": "turn_context", "payload": {"model": "gpt-6.1-sol"}})
        ));
        for turn in 1..=turns {
            body.push_str(&format!(
                "{}\n",
                json!({
                    "timestamp": format!("2026-11-20T{:02}:00:00Z", 9 + turn),
                    "type": "event_msg",
                    "payload": {
                        "type": "token_count",
                        "info": {"total_token_usage": {"input_tokens": turn * 100, "output_tokens": turn}}
                    }
                })
            ));
        }
        std::fs::write(&path, body).expect("write hourly rollout");
        path
    }

    #[test]
    fn r76_fix4_a_settled_copy_skipped_before_a_pause_gives_way_to_a_larger_late_copy() {
        let home = r76_home(&[]);
        r76_write(
            &home.sessions,
            &R76Rollout {
                day: 20,
                stamp: "00-00".to_owned(),
                session: 0,
                turns: 2,
                mtime_ms: R76_OLD_MS,
            },
        );
        let settled = Some(R76_SETTLED_BEFORE_MS);
        let mut server = R76Server::default();
        assert!(!r76_pass(&home.sessions, &mut server, settled, 30.0, 0, 0).cut);
        let quiet = r76_pass(&home.sessions, &mut server, settled, 30.0, 0, 0);
        assert!(!quiet.cut && quiet.tokens.is_empty() && quiet.peeks == 0);
        r76_slow_filler(&home, &mut server, 1, "01-01", 550);
        r76_archive(
            &home.sessions,
            &R76Rollout {
                day: 20,
                stamp: "00-51".to_owned(),
                session: 0,
                turns: 5,
                mtime_ms: R76_RECENT_MS,
            },
        );
        let pass = r76_pass(&home.sessions, &mut server, settled, 1.0, 0, 0);
        assert!(!pass.cut, "the fixture must finish within its budget");
        assert_eq!(pass.tokens.get(&r76_key(0)), Some(&500));
        assert_eq!(
            pass.settled_and_fresh, 0,
            "the skipped settled copy is no longer reported settled"
        );
    }

    #[test]
    fn r76_fix4_a_confirmed_copy_stays_the_fallback_when_a_larger_late_copy_fails() {
        let (home, mut server) = r76_confirmed_owner();
        let saved = server.rows[&r76_key(0)];
        r76_slow_filler(&home, &mut server, 1, "01-01", 550);
        r76_broken_archive(&home.sessions.with_file_name("archived_sessions"), 0);
        r76_archive(
            &home.sessions,
            &R76Rollout {
                day: 20,
                stamp: "00-51".to_owned(),
                session: 0,
                turns: 1,
                mtime_ms: R76_RECENT_MS,
            },
        );
        let pass = r76_pass(&home.sessions, &mut server, None, 1.0, 0, 0);
        assert!(!pass.cut, "the fixture must finish within its budget");
        assert!(
            !pass.tokens.contains_key(&r76_key(0)),
            "a smaller late copy must not replace the confirmed saved copy"
        );
        assert_eq!(server.rows[&r76_key(0)], saved);
    }

    #[test]
    fn r76_fix4_a_confirmed_copy_keeps_a_larger_late_copy_from_waiting_under_a_search_limit() {
        let (home, mut server) = r76_confirmed_owner();
        r76_slow_filler(&home, &mut server, 1, "01-01", 550);
        r76_write(
            &home.sessions,
            &R76Rollout {
                day: 20,
                stamp: "02-00".to_owned(),
                session: 0,
                turns: 5,
                mtime_ms: R76_RECENT_MS,
            },
        );
        r76_slow_filler(&home, &mut server, 2, "03-02", 250);
        r76_write(
            &home.sessions,
            &R76Rollout {
                day: 20,
                stamp: "04-03".to_owned(),
                session: 3,
                turns: 1,
                mtime_ms: R76_RECENT_MS,
            },
        );
        let pass = r76_pass_found(&home.sessions, &mut server, None, 1.0, 0, 0, false);
        assert!(!pass.cut, "the fixture must finish within its budget");
        assert_eq!(
            pass.tokens.get(&r76_key(0)),
            Some(&500),
            "the larger copy must be read once its saved copy was walked"
        );
        assert_eq!(server.rows[&r76_key(0)], 500);
    }

    #[test]
    fn r76_fix4_a_row_cap_never_pairs_partial_rows_with_the_confirmed_print() {
        let (home, mut server) = r76_confirmed_owner();
        let saved = server.rows[&r76_key(0)];
        r76_slow_filler(&home, &mut server, 1, "01-01", 550);
        r76_hourly_archive(&home.sessions, 0, 5);
        server.prefill_rows = collector::MAX_ROWS - 2;
        let pass = r76_pass(&home.sessions, &mut server, None, 1.0, 0, 0);
        assert!(pass.cut, "the row cap must cut the larger copy's read");
        assert!(
            !pass.tokens.contains_key(&r76_key(0)),
            "partial rows must not ship with the confirmed copy's complete print"
        );
        assert_eq!(server.rows[&r76_key(0)], saved);
    }

    #[test]
    fn r76_fix1_unreadable_larger_copy_falls_back_to_a_later_healthy_copy() {
        let home = r76_home(&[]);
        r76_broken_archive(&home.sessions.join("2026").join("11").join("20"), 0);
        for session in 1..6 {
            r76_write(
                &home.sessions,
                &R76Rollout {
                    day: 20,
                    stamp: format!("01-{session:02}"),
                    session,
                    turns: 1,
                    mtime_ms: R76_RECENT_MS,
                },
            );
        }
        r76_archive(&home.sessions, &r76_copy(0, 2, 14, R76_RECENT_MS));
        let healthy = r76_home(&[]);
        r76_archive(&healthy.sessions, &r76_copy(0, 2, 14, R76_RECENT_MS));
        let want = r76_reference(&healthy.sessions)[&r76_key(0)];
        let mut server = R76Server::default();
        let pass = r76_pass(&home.sessions, &mut server, None, 1.0, 100, 0);
        assert!(!pass.cut);
        assert_eq!(
            pass.tokens.get(&r76_key(0)),
            Some(&want),
            "the healthy copy must be read after the larger copy fails"
        );
        assert_eq!(pass.tokens.len(), 6);
    }

    #[test]
    fn r76_fix1_a_settled_copy_that_loses_is_no_longer_reported_settled() {
        let (home, mut server, settled) = r76_saved_owners(1, true, 1);
        r76_write(&home.sessions, &r76_copy(0, 3, 20, R76_RECENT_MS));
        let pass = r76_pass(&home.sessions, &mut server, settled, 0.07, 40, 0);
        assert!(!pass.cut);
        assert_eq!(pass.tokens.get(&r76_key(0)), Some(&300));
        assert_eq!(
            pass.settled_and_fresh, 0,
            "a settled copy that lost to a read copy must not stay settled"
        );
    }

    #[test]
    fn r76_fix1_an_out_of_window_late_copy_never_cuts_the_pass() {
        let home = r76_home(&[]);
        r76_write(&home.sessions, &r76_copy(0, 1, 20, R76_RECENT_MS));
        r76_archive(&home.sessions, &r76_copy(0, 3, 14, R76_NOW_MS - 60 * 86_400_000));
        let mut server = R76Server {
            min_date_ms: R76_NOW_MS - 30 * 86_400_000,
            ..R76Server::default()
        };
        let pass = r76_pass(&home.sessions, &mut server, None, 0.075, 40, 0);
        assert!(!pass.cut, "a copy outside the window must not make the pass incomplete");
        assert_eq!(pass.tokens.get(&r76_key(0)), Some(&100));
    }

    fn r76_restore_body(session: usize, input: u64) -> String {
        let id = format!("00000000-0000-4000-8000-{session:012}");
        [
            json!({"type": "session_meta", "payload": {"id": id, "model_provider": "openai"}}),
            json!({"type": "turn_context", "payload": {"model": "gpt-6.1-sol"}}),
            json!({
                "timestamp": R76_RECENT_USE,
                "type": "event_msg",
                "payload": {
                    "type": "token_count",
                    "info": {"total_token_usage": {"input_tokens": input, "output_tokens": 1}}
                }
            }),
        ]
        .iter()
        .map(|line| format!("{line}\n"))
        .collect()
    }

    fn r76_put(path: &Path, body: &str) {
        std::fs::create_dir_all(path.parent().expect("rollout folder")).expect("create rollout folder");
        std::fs::write(path, body).expect("write rollout");
        let mtime = std::time::UNIX_EPOCH + std::time::Duration::from_millis(R76_RECENT_MS as u64);
        std::fs::File::options()
            .write(true)
            .open(path)
            .expect("open rollout")
            .set_modified(mtime)
            .expect("restore rollout mtime");
    }

    fn r76_rollout_path(folder: &Path, session: usize, stamp: &str) -> PathBuf {
        folder.join(format!(
            "rollout-2026-11-20T12-{stamp}-00000000-0000-4000-8000-{session:012}.jsonl"
        ))
    }

    fn r76_stored(server: &R76Server) -> std::collections::BTreeMap<String, u64> {
        server
            .rows
            .iter()
            .filter(|(key, _)| server.prints.contains_key(*key))
            .map(|(key, input)| (key.clone(), *input))
            .collect()
    }

    fn r76_restored_archive() -> (R76Home, R76Server) {
        let home = r76_home(&[]);
        std::fs::create_dir_all(&home.sessions).expect("create sessions");
        let archive = r76_rollout_path(&home.sessions.with_file_name("archived_sessions"), 1, "00-00");
        r76_put(&archive, &r76_restore_body(1, 100));
        let mut server = R76Server::default();
        let first = r76_pass(&home.sessions, &mut server, None, 30.0, 0, 0);
        assert!(!first.cut);
        assert_eq!(
            r76_stored(&server),
            std::collections::BTreeMap::from([(r76_key(1), 100)])
        );
        let quiet = r76_pass(&home.sessions, &mut server, None, 30.0, 0, 0);
        assert!(
            !quiet.cut && quiet.tokens.is_empty() && quiet.peeks == 0,
            "the saved archive is known without a peek"
        );
        let identity = fsx::identity(&archive);
        let size = std::fs::metadata(&archive).expect("archive").len();
        r76_put(&archive, &r76_restore_body(2, 200));
        assert_eq!(fsx::identity(&archive), identity, "the restore keeps the file");
        assert_eq!(
            std::fs::metadata(&archive).expect("archive").len(),
            size,
            "the restore keeps the length"
        );
        (home, server)
    }

    fn r77_force_coarse_stamp(server: &mut R76Server, path: &Path, key: &str) {
        let stamp = fsx::identity_and_change_stamp(path, &std::fs::metadata(path).expect("rollout"))
            .expect("change stamp")
            .1;
        let print = server
            .prints
            .get_mut(key)
            .and_then(Value::as_object_mut)
            .expect("the saved rollout print");
        assert!(
            print.get("changeStamp").is_some(),
            "the saved rollout carries a change stamp"
        );
        print.insert("changeStamp".to_owned(), json!(stamp.to_string()));
    }

    #[test]
    fn r77_coarsestamp_unchanged_rollout_keeps_the_stamp_shortcut() {
        let home = r76_home(&[]);
        std::fs::create_dir_all(&home.sessions).expect("create sessions");
        let archive = r76_rollout_path(&home.sessions.with_file_name("archived_sessions"), 1, "00-00");
        r76_put(&archive, &r76_restore_body(1, 100));
        let mut server = R76Server::default();
        let first = r76_pass(&home.sessions, &mut server, None, 30.0, 0, 0);
        assert!(!first.cut);
        let quiet = r76_pass(&home.sessions, &mut server, None, 30.0, 0, 0);
        assert!(!quiet.cut, "an unchanged rollout must not cut the pass");
        assert!(quiet.tokens.is_empty(), "an unchanged rollout emits no rows");
        assert_eq!(quiet.peeks, 0, "an unchanged rollout takes the stamp shortcut");
        assert_eq!(quiet.lengths, 0, "an unchanged rollout is not ranked again");
    }

    #[test]
    fn r77_mismatch_keeps_the_stamp_unless_it_grouped_a_finished_print() {
        let (home, mut server) = r76_restored_archive();
        let archive = r76_rollout_path(&home.sessions.with_file_name("archived_sessions"), 1, "00-00");
        let key = r76_key(1);
        let mismatch = |prints: &serde_json::Map<String, Value>, stamp_grouped: &HashMap<PathBuf, i128>| {
            let mut prior = serde_json::Map::new();
            prior.insert(
                "_store".to_owned(),
                json!({"settledSlot": R76_NOW_MS / R76_SLOT_MS, "settledBefore": {}}),
            );
            prior.insert("codex".to_owned(), Value::Object(prints.clone()));
            let mut collector = Collector::with_prior(0, 30.0, PriorState::from_map(&prior));
            let work = vec![(0i128, String::new(), key.clone(), vec![archive.clone()])];
            let mut pass = CodexPass::new(&[]);
            pass.known = stamp_grouped.clone();
            let cut = scan_codex_work(&mut collector, work, codex::parse_line, None, &mut pass);
            assert!(!cut, "a re-peek mismatch leaves the rest of the pass its budget");
            assert!(pass.rebound_before_read, "a re-peek mismatch keeps the pass partial");
            collector.fresh.get("codex").and_then(|fresh| fresh.get(&key)).cloned()
        };
        let stamp_grouped = HashMap::from([(archive.clone(), 0i128)]);
        let preserved = mismatch(&server.prints, &stamp_grouped).expect("a stamp-grouped mismatch keeps the print");
        assert_eq!(preserved.change_stamp, None, "the preserved print loses its stamp");
        assert!(
            mismatch(&server.prints, &HashMap::new()).is_none(),
            "a peeked mismatch leaves the saved stamp alone"
        );
        let print = server
            .prints
            .get_mut(&key)
            .and_then(Value::as_object_mut)
            .expect("the saved rollout print");
        print.insert("readThrough".to_owned(), json!(1));
        print.insert(
            "readState".to_owned(),
            json!({"aggregatePage":true,"after":{"t":"row","h":"","p":"","m":"","s":"","c":false}}),
        );
        assert!(
            mismatch(&server.prints, &stamp_grouped).is_none(),
            "a mismatch never answers an unread aggregate continuation"
        );
    }

    #[test]
    fn r77_coarsestamp_repeek_mismatch_reads_the_header_next_pass() {
        let (home, mut server) = r76_restored_archive();
        let archive = r76_rollout_path(&home.sessions.with_file_name("archived_sessions"), 1, "00-00");
        r77_force_coarse_stamp(&mut server, &archive, &r76_key(1));
        let before = server
            .prints
            .get(&r76_key(1))
            .cloned()
            .expect("the saved rollout print");
        let first = r76_pass(&home.sessions, &mut server, None, 30.0, 0, 0);
        let invalidated = server
            .prints
            .get(&r76_key(1))
            .cloned()
            .expect("the mismatch keeps the saved print");
        let mut expected = before.as_object().cloned().expect("the saved print object");
        assert!(expected.shift_remove("changeStamp").is_some());
        assert_eq!(
            invalidated,
            Value::Object(expected),
            "the mismatch drops only the stamp's authority"
        );
        let second = r76_pass(&home.sessions, &mut server, None, 30.0, 0, 0);
        assert_eq!(
            [first.cut, second.cut],
            [true, false],
            "the mismatch cuts one pass, then the next pass must finish"
        );
        assert!(first.tokens.is_empty(), "the mismatched pass reads no usage");
        assert_eq!(
            first.peeks, 0,
            "the coarse stamp still groups the first pass without a peek"
        );
        assert_eq!(second.peeks, 1, "the next pass peeks the restored header");
        assert_eq!(
            second.tokens,
            std::collections::BTreeMap::from([(r76_key(2), 200)]),
            "the restored rollout counts once under its own session"
        );
        assert_eq!(
            r76_stored(&server),
            std::collections::BTreeMap::from([(r76_key(1), 100), (r76_key(2), 200)]),
            "the old session stays counted once beside the restored one"
        );
        r76_quiet(&home, &mut server, None, 30.0, 0, 0);
    }

    fn r77_put_at(path: &Path, body: &str, mtime_ms: i64) {
        std::fs::create_dir_all(path.parent().expect("rollout folder")).expect("create rollout folder");
        std::fs::write(path, body).expect("write rollout");
        let mtime = std::time::UNIX_EPOCH + std::time::Duration::from_millis(mtime_ms as u64);
        std::fs::File::options()
            .write(true)
            .open(path)
            .expect("open rollout")
            .set_modified(mtime)
            .expect("set rollout mtime");
    }

    #[test]
    fn r77_codexscan_a_rotating_rollout_never_starves_a_stable_rollout_ranked_after_it() {
        let home = r76_home(&[]);
        let day = home.sessions.join("2026").join("11").join("20");
        let rotating = r76_rollout_path(&day, 1, "00-00");
        let stable = r76_rollout_path(&home.sessions.with_file_name("archived_sessions"), 9, "00-30");
        let newer = R76_RECENT_MS + 60_000;
        r77_put_at(&rotating, &r76_restore_body(1, 100), newer);
        let mut server = R76Server::default();
        for pass_number in 1..=3usize {
            let input = 300 * pass_number as u64;
            r76_put(&stable, &r76_restore_body(9, input));
            let (rewritten, trigger) = (rotating.clone(), stable.clone());
            server.peek_hook = Some(Box::new(move |path: &Path| {
                if path == trigger {
                    r77_put_at(&rewritten, &r76_restore_body(pass_number + 1, 100), newer);
                }
            }));
            let pass = r76_pass(&home.sessions, &mut server, None, 30.0, 0, 0);
            let stable_only = std::collections::BTreeMap::from([(r76_key(9), input)]);
            assert_eq!(
                pass.tokens, stable_only,
                "pass {pass_number} reads the stable rollout and nothing from the rotating one"
            );
            assert!(
                pass.cut,
                "pass {pass_number}: the rotating rollout keeps the answer partial"
            );
            assert_eq!(
                r76_stored(&server),
                stable_only,
                "pass {pass_number} stores the stable rollout"
            );
            assert_eq!(
                server.prints.keys().collect::<Vec<_>>(),
                [&r76_key(9)],
                "pass {pass_number}: the rotating rollout saves no print"
            );
        }
    }

    #[test]
    fn r76_fix5_restored_archive_is_not_grouped_under_its_saved_key() {
        let (home, mut server) = r76_restored_archive();
        let restore = r76_pass(&home.sessions, &mut server, None, 30.0, 0, 0);
        assert!(!restore.cut);
        assert_eq!(
            restore.tokens,
            std::collections::BTreeMap::from([(r76_key(2), 200)]),
            "the restored archive is read under its own session"
        );
        assert_eq!(restore.peeks, 1, "a restored archive is peeked again");
        assert_eq!(
            r76_stored(&server),
            std::collections::BTreeMap::from([(r76_key(1), 100), (r76_key(2), 200)]),
            "the old session stays counted once beside the restored one"
        );
        r76_quiet(&home, &mut server, None, 30.0, 0, 0);
    }

    #[test]
    fn r76_fix5_restored_archive_beside_an_active_copy_counts_once() {
        let (home, mut server) = r76_restored_archive();
        let day = home.sessions.join("2026").join("11").join("20");
        r76_put(&r76_rollout_path(&day, 2, "00-00"), &r76_restore_body(2, 200));
        let restore = r76_pass(&home.sessions, &mut server, None, 30.0, 0, 0);
        assert!(!restore.cut);
        assert_eq!(
            restore.tokens.values().sum::<u64>(),
            200,
            "the restored session is read once: {:?}",
            restore.tokens
        );
        assert_eq!(
            r76_stored(&server),
            std::collections::BTreeMap::from([(r76_key(1), 100), (r76_key(2), 200)]),
            "the old session stays counted once beside the restored one"
        );
        let after = r76_pass(&home.sessions, &mut server, None, 30.0, 0, 0);
        assert!(!after.cut);
        assert_eq!(
            r76_stored(&server),
            std::collections::BTreeMap::from([(r76_key(1), 100), (r76_key(2), 200)]),
            "a quiet pass keeps one row for each session"
        );
    }

    #[test]
    fn r76_fix5_rollout_restored_between_grouping_and_reading_keeps_its_own_key() {
        let home = r76_home(&[]);
        let day = home.sessions.join("2026").join("11").join("20");
        let rollout = r76_rollout_path(&day, 1, "00-00");
        r76_put(&rollout, &r76_restore_body(1, 100));
        let mut server = R76Server::default();
        let first = r76_pass(&home.sessions, &mut server, None, 30.0, 0, 0);
        assert!(!first.cut);
        let quiet = r76_pass(&home.sessions, &mut server, None, 30.0, 0, 0);
        assert!(
            !quiet.cut && quiet.tokens.is_empty() && quiet.peeks == 0,
            "the saved rollout is known without a peek"
        );
        let late = r76_rollout_path(&home.sessions.with_file_name("archived_sessions"), 3, "00-10");
        r76_put(&late, &r76_restore_body(3, 300));
        let restored = rollout.clone();
        server.peek_hook = Some(Box::new(move |path: &Path| {
            if path == late {
                r76_put(&restored, &r76_restore_body(2, 200));
            }
        }));
        let mut passes = 0usize;
        loop {
            passes += 1;
            assert!(passes <= 4, "no complete pass after the restore");
            let pass = r76_pass(&home.sessions, &mut server, None, 30.0, 0, 0);
            assert_ne!(
                pass.tokens.get(&r76_key(1)),
                Some(&200),
                "pass {passes} read the restored rollout under its old session"
            );
            if !pass.cut {
                break;
            }
        }
        assert_eq!(
            r76_stored(&server),
            std::collections::BTreeMap::from([(r76_key(1), 100), (r76_key(2), 200), (r76_key(3), 300)]),
            "the session the rollout held before the restore stays counted once"
        );
    }

    #[test]
    fn r76_fix5_change_stamp_moves_when_a_rollout_is_restored_in_place() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = r76_rollout_path(dir.path(), 1, "00-00");
        r76_put(&path, &r76_restore_body(1, 100));
        let stamp = |path: &Path| {
            fsx::identity_and_change_stamp(path, &std::fs::metadata(path).expect("rollout"))
                .expect("change stamp")
                .1
        };
        let before = stamp(&path);
        assert_eq!(stamp(&path), before, "reading the stamp leaves it in place");
        assert_eq!(codex::session_key_until(&path, None), Some(r76_key(1)));
        std::thread::sleep(std::time::Duration::from_millis(20));
        let size = std::fs::metadata(&path).expect("rollout").len();
        r76_put(&path, &r76_restore_body(2, 200));
        assert_eq!(std::fs::metadata(&path).expect("rollout").len(), size);
        assert_ne!(
            stamp(&path),
            before,
            "an in-place restore that keeps the length and mtime moves the stamp"
        );
        assert_eq!(codex::session_key_until(&path, None), Some(r76_key(2)));
        std::thread::sleep(R76_STAMP_SETTLE);
        assert_eq!(codex::settled_change_stamp(&path), Some(stamp(&path)));
    }

    #[test]
    fn r76_fix5_reopened_confirmed_group_keeps_no_pending_print() {
        let dir = tempfile::tempdir().expect("tempdir");
        let folder = dir.path().join("sessions");
        let small = r76_write_in(
            &folder,
            &R76Rollout {
                day: 20,
                stamp: "00-00".to_owned(),
                session: 0,
                turns: 1,
                mtime_ms: R76_RECENT_MS,
            },
        );
        let larger = r76_write_in(
            &folder,
            &R76Rollout {
                day: 20,
                stamp: "00-50".to_owned(),
                session: 0,
                turns: 3,
                mtime_ms: R76_RECENT_MS,
            },
        );
        let mut collector = Collector::with_prior(0, 30.0, PriorState::default());
        let print = util::fingerprint(&small).expect("small print");
        collector
            .pending
            .entry("codex".to_owned())
            .or_default()
            .insert("k".to_owned(), print.clone());
        collector
            .fresh
            .entry("codex".to_owned())
            .or_default()
            .insert("k".to_owned(), print);
        let mut pass = CodexPass::new(&[]);
        pass.handled.insert(
            "k".to_owned(),
            CodexHandled::Confirmed(small.clone(), vec![small.clone()]),
        );
        pass.add_member(&mut collector, "k".to_owned(), &larger, &content_length);
        assert_eq!(pass.order, ["k".to_owned()], "the confirmed group reopens");
        assert!(
            !collector.is_pending("codex", "k"),
            "a reopened group keeps no pending print"
        );
        collector.confirm_file("codex", "k");
        assert!(
            !collector
                .fresh
                .get("codex")
                .is_some_and(|prints| prints.contains_key("k")),
            "the reopened group's old print cannot be confirmed again"
        );
    }
}
