//! Reading logs: whole files, line by line, with the Python helper's caps and copy rules.

pub mod antigravity;
pub mod claude;
pub mod codex;
pub mod cursor;
pub(crate) mod decoded;
pub mod devin;
pub(crate) mod fast_hash;
pub mod kimi;
pub mod muse;
pub mod omp;
pub mod sqlite;
pub mod vibe;
pub mod zcode;

use crate::collector::{self, Collector, MAX_FILES, MAX_LINE_BYTES};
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

/// Per-file parser state (the Python helper's `box`).
#[derive(Default)]
pub struct LineBox {
    // Codex
    pub session: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub cwd: Option<String>,
    pub previous: Option<[f64; 4]>,
    /// Running digest of the decoded bytes up to `through` in a compressed Codex read:
    /// the archive version a cut checkpoint binds its saved offset and parser state to.
    pub(crate) codex_prefix: Option<DualXxh64>,
    plain_message_prefix: Option<Sha256>,
    plain_message_cut: Option<u64>,
    /// That version as restored with the saved parser state (at `through`), before the
    /// resumed read revalidates the prefix and takes over the running hash.
    pub codex_prefix_saved: Option<String>,
    /// The hasher's midstate at `through` (lanes and length, never log bytes), carried across
    /// warm decoded-copy resumes so only the 0-31 tail bytes before `through` and the newly read
    /// bytes past it are hashed.
    pub codex_prefix_state_saved: Option<String>,
    /// Whole-archive fingerprint of the verified decoded copy currently backing this read.
    pub codex_archive_fp: Option<String>,
    /// Keyed binding of `(archiveFingerprint, through, prefixHash, prefixState)` restored
    /// from saved state; verified on warm-copy resume before taking the O(1) seek path.
    pub codex_archive_bind_saved: Option<String>,
    // Claude: the response in progress (key, model, hour, tokens, epoch ms, session, offset).
    pub claude_pending: Option<claude::Pending>,
    /// Byte offset of the line being parsed (per-message keys and `msgThrough`).
    pub offset: u64,
    /// Lines before this offset were sent as messages by an earlier scan.
    pub message_from: u64,
    /// Decoded byte offset after the last complete line: where a read starts (a resumed one past
    /// 0) and, after a cut, where the next one resumes (DESIGN 16.1).
    pub through: u64,
    /// Set when a resumed read could not trust its saved place and read the file from 0 instead.
    pub restarted: bool,
    /// Whether the last line ended at a safe append boundary.
    pub line_ended: bool,
    pub claude_checkpoint: Option<String>,
    pub claude_previous: Option<String>,
    pub claude_retry: bool,
}

impl LineBox {
    fn complete_line(&mut self, through: u64, bytes: &[u8]) {
        if let Some(hasher) = self.codex_prefix.as_mut() {
            hasher.update(bytes);
        }
        if let Some(hasher) = self.plain_message_prefix.as_mut() {
            hasher.update(bytes);
        }
        self.through = through;
    }

    fn save_plain_codex_messages(&self, collector: &mut Collector, key: &str, complete: bool) {
        if let Some(hasher) = &self.plain_message_prefix {
            let prefix = util::CodexMessagePrefix(self.through, util::digest_hex(&hasher.clone().finalize()));
            collector.save_plain_codex_messages(
                key,
                self.plain_message_cut.unwrap_or(self.through),
                prefix,
                complete && self.plain_message_cut.is_none(),
            );
        }
    }

    /// Codex's carry-over between lines, for a read the deadline cut. No identifier: the session
    /// travels as a digest only, checked against the log's own first line on resume.
    pub fn codex_state(&self) -> Value {
        let (prefix_hash, prefix_state, bind) = match self.codex_prefix.as_ref() {
            Some(hasher) => {
                let hash = hasher.finish_hex();
                let state = hasher.encode_midstate();
                let bind = self
                    .codex_archive_fp
                    .as_deref()
                    .map(|fp| archive_bind(fp, self.through, &hash, &state));
                (Some(hash), Some(state), bind)
            }
            None => (
                self.codex_prefix_saved.clone(),
                self.codex_prefix_state_saved.clone(),
                self.codex_archive_bind_saved.clone(),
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

    /// Restore the model, provider and running totals saved by `codex_state`.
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

/// The session as a resume check: 16 hex of sha256("aac-resume-v1:" + id), never the id.
pub fn session_digest(session: &str) -> String {
    util::sha256_hex(format!("aac-resume-v1:{session}").as_bytes())[..16].to_string()
}

/// Cryptographic binding of a checkpoint's `(through, prefixHash, prefixState)` to the
/// scanner-private whole-archive fingerprint of the verified decoded copy. Neither
/// `through` nor the incremental hasher state can be tampered with or reused across a
/// rewritten archive without breaking this tag.
fn archive_bind(archive_fp: &str, through: u64, prefix_hash: &str, prefix_state: &str) -> String {
    util::sha256_hex(format!("aac-archive-bind-v1:{archive_fp}:{through}:{prefix_hash}:{prefix_state}").as_bytes())
}

/// A 64-character hex digest carried in a saved parser state, when valid.
fn saved_hex64(state: &Value, key: &str) -> Option<String> {
    state
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .map(str::to_owned)
}

/// A saved hasher midstate, when it has the tail-free form. A release 67 state (which carried up
/// to 31 raw decoded bytes) is dropped here, so it is neither used nor written back out.
fn saved_prefix_state(state: &Value) -> Option<String> {
    state
        .get("prefixState")
        .and_then(Value::as_str)
        .filter(|text| DualXxh64::is_midstate(text))
        .map(str::to_owned)
}

/// The hasher at `skip` from a saved midstate: the `skip % 32` bytes just before `skip` are read
/// back from the verified decoded copy, leaving `reader` at `skip`. None when the midstate does
/// not fit `skip` or the bytes cannot be read; the caller then takes a slower path.
fn resume_midstate<R: Read + Seek>(reader: &mut R, offset: u64, skip: u64, state: &str) -> Option<DualXxh64> {
    let tail_len = DualXxh64::tail_len(skip);
    let mut tail = [0u8; 32];
    reader.seek(SeekFrom::Start(offset + skip - tail_len as u64)).ok()?;
    reader.read_exact(&mut tail[..tail_len]).ok()?;
    DualXxh64::resume(state, &tail[..tail_len]).filter(|hasher| hasher.total_len() == skip)
}

/// Warm decoded-copy resumes that continued from a saved midstate (path 1 in [`read_into`]).
static WARM_SEEKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// How many warm resumes continued from a saved midstate in this process (a test probe: the
/// slower paths give the same totals, so only this shows the midstate path ran).
#[doc(hidden)]
pub fn warm_midstate_resumes() -> u64 {
    WARM_SEEKS.load(std::sync::atomic::Ordering::Relaxed)
}

/// Feeds discarded decoded bytes into the prefix hash instead of a sink.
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

/// Python's `_newest_first`: newest mtime first, ties by path. A file gone since the listing is
/// dropped; one stat cannot read for another reason stays (last), so its read attempt names the
/// failure instead of the file vanishing silently (RECHECK-BIG-1 M3).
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

/// True when `path` is simply gone (listed, then removed): no failure to name for it.
pub fn gone(path: &Path) -> bool {
    matches!(
        std::fs::symlink_metadata(path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound
    )
}

/// Python's `_note_oversized`: the same 512-byte envelope rules as the server.
pub fn note_oversized(collector: &mut Collector, kind: &str, filekey: &str, chunk: &[u8]) {
    let prefix = String::from_utf8_lossy(&chunk[..chunk.len().min(512)]);
    let prefix = prefix.trim_start_matches('\u{feff}');
    let record_type = envelope_type(prefix);
    let carries = match kind {
        "muse" => {
            let compact: String = prefix.chars().filter(|c| !c.is_whitespace()).collect();
            compact.contains("\"children\":")
        }
        "codex" => record_type.as_deref() != Some("response_item"),
        "claude" => record_type.is_none() || record_type.as_deref() == Some("assistant"),
        _ => true,
    };
    if carries {
        collector.usage_partial.insert(kind.to_string());
        collector.set_pending(kind, filekey, |print| print.usage_skipped = Some(true));
    }
}

/// `^\s*\{\s*("timestamp"\s*:\s*"[^"\\]*"\s*,\s*)?("ordinal"\s*:\s*\d+\s*,\s*)?"type"\s*:\s*"([^"\\]+)"`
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
    // "key" \s* : \s*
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
    // "[^"\\]*" ; returns the content when `nonempty` allows it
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

/// Python's `_read_open_file`: one file whole; "ok", "cut" (deadline or row cap) or "unreadable".
pub fn read_lines<R: Read>(
    collector: &mut Collector,
    kind: &str,
    reader: R,
    filekey: &str,
    parse: Parse,
    flush: Option<Flush>,
    line_box: &mut LineBox,
) -> Outcome {
    let mut reader = BufReader::with_capacity(1 << 16, reader);
    let mut offset: u64 = line_box.through;
    let mut chunk = Vec::with_capacity(4096);
    loop {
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
            Err(_) => return Outcome::Unreadable,
        };
        if read == 0 {
            break;
        }
        let start = offset;
        offset += read as u64;
        line_box.line_ended = chunk.ends_with(b"\n");
        let body = if chunk.ends_with(b"\n") {
            &chunk[..chunk.len() - 1]
        } else {
            &chunk[..]
        };
        if body.len() > MAX_LINE_BYTES {
            note_oversized(collector, kind, filekey, &chunk);
            // Skip the oversized line without decoding content. Its bytes enter the prefix
            // hash only once the whole line is past, matching `through`.
            let mut skipped_hash = line_box.codex_prefix.clone();
            let mut skipped_message_prefix = line_box.plain_message_prefix.clone();
            if let Some(hasher) = skipped_message_prefix.as_mut() {
                hasher.update(&chunk);
            }
            if let Some(hasher) = skipped_hash.as_mut() {
                hasher.update(&chunk);
            }
            while !chunk.ends_with(b"\n") {
                if collector.expired() {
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
                        offset += read as u64;
                        if let Some(hasher) = skipped_message_prefix.as_mut() {
                            hasher.update(&chunk);
                        }
                        if let Some(hasher) = skipped_hash.as_mut() {
                            hasher.update(&chunk);
                        }
                    }
                    Err(_) => return Outcome::Unreadable,
                }
            }
            line_box.line_ended = chunk.ends_with(b"\n");
            if line_box.line_ended {
                line_box.through = offset;
                line_box.codex_prefix = skipped_hash;
                line_box.plain_message_prefix = skipped_message_prefix;
            }
            continue;
        }
        // OMP's records are written whole and cut at arbitrary bytes, so a tear can split a
        // multi-byte character. Its text is parsed lossily instead of skipped: the torn record is
        // classified and a whole record joined after it is still counted. Other formats keep the
        // strict read.
        let line: Cow<'_, str> = match std::str::from_utf8(&chunk) {
            Ok(line) => Cow::Borrowed(line),
            Err(_) if kind == "omp" => Cow::Owned(String::from_utf8_lossy(&chunk).into_owned()),
            Err(_) => {
                if line_box.line_ended {
                    line_box.complete_line(offset, &chunk);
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

/// Python's `_read_file`: a compressed Codex rollout is decoded in-process (no external tool needed).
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

/// `read_file` with a prepared per-file state (OMP and Muse carry the file's session).
pub fn read_file_with(
    collector: &mut Collector,
    kind: &str,
    path: &Path,
    filekey: &str,
    parse: Parse,
    flush: Option<Flush>,
    line_box: &mut LineBox,
) -> Outcome {
    let from = append_from(collector, kind, path, filekey, line_box);
    let mut outcome = read_into(collector, kind, path, filekey, parse, flush, line_box);
    let mut saved_from = from;
    if line_box.claude_retry {
        // The append finished updating the same response. A whole read replaces that row
        // according to Claude's existing response deduplication rule.
        *line_box = LineBox::default();
        outcome = read_into(collector, kind, path, filekey, parse, flush, line_box);
        saved_from = 0;
    }
    if outcome == Outcome::Ok {
        save_append(collector, kind, path, filekey, line_box, saved_from);
    }
    outcome
}

/// Check the saved identity and both ends of the previous extent. Read the short probes
/// from the file's old extent, even when the last or first block has grown since then.
fn append_from(collector: &Collector, kind: &str, path: &Path, key: &str, line: &mut LineBox) -> u64 {
    if collector.messages_wanted
        || collector.capture.is_some()
        || collector.skip.is_some()
        || !collector.store_incremental
        || path_text(path).ends_with(".zst")
    {
        return 0;
    }
    let Some(prior_map) = collector.prior_kind(kind) else {
        return 0;
    };
    let Some(prior) = prior_map.get_str(key) else {
        return 0;
    };
    let Some(current) = collector.pending.get(kind).and_then(|files| files.get(key)) else {
        return 0;
    };
    let Some(size) = prior.size() else {
        return 0;
    };
    if !prior_map.has_append_state(prior) {
        return 0;
    }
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
    {
        return 0;
    }
    if !prior_map.append_state_has_ends(prior) {
        return 0;
    }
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
    if !collector.store_incremental {
        return;
    }
    collector.set_pending(kind, key, |print| {
        if line.line_ended
            && line.through == print.size
            && !path_text(path).ends_with(".zst")
            && print.file_identity.is_some()
            && let Some((head, tail)) = fsx::open_regular(path)
                .ok()
                .and_then(|mut file| end_hashes(&mut file, print.size))
        {
            let mut parser = line.codex_state();
            if let Some(key) = &line.claude_checkpoint {
                parser["claudeLast"] = json!(key);
            }
            print.append_state = Some(json!({
                "head": head, "tail": tail, "parser": parser,
            }));
        }
        if from > 0 {
            print.progress = Some(util::ReadProgress {
                from: Some(from),
                ..Default::default()
            });
        }
    });
}

/// Read one file from `line_box.through` (0, or where an earlier call stopped), leaving in
/// `line_box.through` the offset after the last complete line. A compressed log is decoded from
/// its start and the bytes before `through` discarded without parsing (a single zstd frame cannot
/// be entered in the middle); a plain file is entered by seeking. A resumed Codex read first takes
/// the session and cwd from the log's own first line and checks them against the saved digest; a
/// mismatch or a place past the end reads the file from 0 instead (`restarted`). DESIGN 16.1.
pub fn read_into(
    collector: &mut Collector,
    kind: &str,
    path: &Path,
    filekey: &str,
    parse: Parse,
    flush: Option<Flush>,
    line_box: &mut LineBox,
) -> Outcome {
    let outcome = read_into_inner(collector, kind, path, filekey, parse, flush, line_box);
    if outcome == Outcome::Ok
        && kind == "codex"
        && path.extension().is_some_and(|ext| ext == "zst")
        && let Some(cache) = &collector.decoded
    {
        cache.remove_finished(filekey);
    }
    outcome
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
    let Ok(mut file) = fsx::open_regular(path) else {
        return Outcome::Unreadable;
    };
    let plain_codex = codex::is_plain(kind, path);
    if plain_codex {
        collector.restore_plain_codex_messages(filekey, &mut file);
    }
    let message_from = collector
        .pending
        .get(kind)
        .and_then(|m| m.get(filekey))
        .and_then(|p| p.msg_through)
        .unwrap_or(0);
    if plain_codex && collector.messages_wanted && message_from < line_box.through {
        *line_box = LineBox {
            restarted: true,
            ..LineBox::default()
        };
    }
    line_box.message_from = message_from;
    let compressed = kind == "codex" && path_text(path).ends_with(".jsonl.zst");
    let skip = line_box.through;
    if plain_codex {
        if collector.messages_wanted {
            line_box.plain_message_prefix = if skip == 0 {
                Some(Sha256::new())
            } else if let Some((hasher, _)) = codex::prefix_hasher(&mut file, skip, 0, collector.deadline()) {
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
    if skip == 0 {
        if compressed {
            line_box.codex_prefix = Some(DualXxh64::new());
            line_box.codex_prefix_saved = None;
            line_box.codex_prefix_state_saved = None;
            line_box.codex_archive_fp = None;
            line_box.codex_archive_bind_saved = None;
            let Ok(decoder) = zstd::stream::read::Decoder::new(file) else {
                note_unreadable_log(collector, path);
                return Outcome::Unreadable;
            };
            let outcome = read_lines(collector, kind, decoder, filekey, parse, flush, line_box);
            if outcome == Outcome::Unreadable {
                note_unreadable_log(collector, path);
            }
            return outcome;
        }
        return read_lines(collector, kind, file, filekey, parse, flush, line_box);
    }
    let append = collector.store_incremental && collector.resume_point(kind, filekey).0 != skip;
    if append && kind != "codex" {
        let mut file = file;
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
    // A compressed checkpoint is bound to the decoded prefix it was saved from. A state
    // without that version (older scanner, hand-built checkpoint) is never resumed: the
    // print's size/mtime/edge samples cannot prove the already-read bytes are the same.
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
    let restart = |collector: &mut Collector, line_box: &mut LineBox| {
        *line_box = LineBox {
            message_from,
            restarted: true,
            ..LineBox::default()
        };
        read_into_inner(collector, kind, path, filekey, parse, flush, line_box)
    };
    if compressed {
        let Some(saved_prefix) = saved_prefix.as_deref() else {
            return restart(collector, line_box);
        };
        if let Some(copy) = collector.decoded_archive(&mut file, path, filekey, Some(skip)) {
            let mut reader = BufReader::with_capacity(1 << 16, copy.file);
            let head = head_line(collector, kind, filekey, &mut reader, line_box, skip, None);
            if skip > copy.len
                || head.is_none()
                || expected.as_deref() != line_box.session.as_deref().map(session_digest).as_deref()
            {
                return restart(collector, line_box);
            }
            // The copy is whole-archive verified against `copy.fingerprint`.
            // 1. If the checkpoint carries a valid `archiveBind` keyed by this exact
            //    whole-archive fingerprint and a matching `prefixState` midstate, re-hash only
            //    the 0-31 tail bytes before `skip` from the copy and continue at `skip`, without
            //    re-reading `[0, skip)`.
            // 2. If the copy was just prepared in this call, `[0, skip)` was already hashed
            //    in memory during preparation (`copy.prefix_at_skip`), so verify it and seek.
            // 3. Otherwise (first transition onto a pre-existing warm copy), hash `[0, skip)`
            //    from the copy with the fast digest before resuming.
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
                    return restart(collector, line_box);
                }
                if reader.seek(SeekFrom::Start(copy.offset + skip)).is_err() {
                    return restart(collector, line_box);
                }
                hasher
            } else {
                if reader.seek(SeekFrom::Start(copy.offset)).is_err() {
                    return restart(collector, line_box);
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
                        Ok(0) => return restart(collector, line_box),
                        Ok(read) => {
                            hasher.update(&buffer[..read]);
                            left -= read as u64;
                        }
                        Err(_) => return restart(collector, line_box),
                    }
                }
                if hasher.finish_hex() != saved_prefix {
                    return restart(collector, line_box);
                }
                hasher
            };
            line_box.codex_prefix = Some(verified_hasher);
            line_box.codex_archive_fp = Some(copy.fingerprint);
            line_box.through = skip;
            return read_lines(collector, kind, reader, filekey, parse, flush, line_box);
        }
        // Looking up or preparing a copy sampled the same opened archive.
        if file.seek(SeekFrom::Start(0)).is_err() {
            return Outcome::Unreadable;
        }
    }
    if compressed {
        let Ok(decoder) = zstd::stream::read::Decoder::new(file) else {
            note_unreadable_log(collector, path);
            return Outcome::Unreadable;
        };
        let mut reader = BufReader::with_capacity(1 << 16, decoder);
        let mut hasher = DualXxh64::new();
        let Some(head) = head_line(collector, kind, filekey, &mut reader, line_box, skip, Some(&mut hasher)) else {
            return restart(collector, line_box);
        };
        if expected.as_deref() != line_box.session.as_deref().map(session_digest).as_deref() {
            return restart(collector, line_box);
        }
        // The discarded prefix is hashed as it passes: the saved state is trusted only
        // when those exact decoded bytes are still there (REVIEW-aac-agent16 Medium 1).
        match discard(collector, &mut reader, skip - head, &mut HashWriter(&mut hasher)) {
            Discarded::Done => {}
            Discarded::Cut => {
                collector.truncated = true;
                line_box.through = skip;
                return Outcome::Cut;
            }
            Discarded::Short => return restart(collector, line_box),
            Discarded::Failed => {
                note_unreadable_log(collector, path);
                return Outcome::Unreadable;
            }
        }
        let Some(saved_prefix) = saved_prefix.as_deref() else {
            return restart(collector, line_box);
        };
        if hasher.finish_hex() != saved_prefix {
            return restart(collector, line_box);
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
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let mut reader = BufReader::with_capacity(1 << 16, file);
    let Some(_) = head_line(collector, kind, filekey, &mut reader, line_box, skip, None) else {
        return restart(collector, line_box);
    };
    if skip > size
        || expected.as_deref() != line_box.session.as_deref().map(session_digest).as_deref()
        || reader.seek(SeekFrom::Start(skip)).is_err()
    {
        return restart(collector, line_box);
    }
    line_box.through = skip;
    read_lines(collector, kind, reader, filekey, parse, flush, line_box)
}

/// A resumed read's first line: the session and cwd come from the log's own `session_meta`, never
/// from saved state. Returns its length, or None when it is not a whole line before `skip`.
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
        // The saved model and totals stand; the head line only names the session and its folder.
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

/// Decode and drop `count` bytes into `writer`, 8 MiB at a time, stopping at the deadline.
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
            Err(_) => return Discarded::Failed,
        }
    }
    Discarded::Done
}

/// Where copies of a log's records can be: a log of the same name, or (Codex) the same conversation id.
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

/// Python's `_deps_print`: a digest of each copy reference's key and print. None when the deadline
/// passes before every copy is printed (each print opens the file and reads its head and tail).
pub fn deps_print(kind: &str, copies: &[PathBuf], deadline: Instant) -> Option<String> {
    let mut sorted: Vec<&PathBuf> = copies.iter().collect();
    sorted.sort_by_key(|p| path_text(p));
    let mut lines: Vec<String> = Vec::with_capacity(sorted.len());
    for path in sorted {
        if Instant::now() >= deadline {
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

/// One identity rule per tool (FIX-ROUND-BIG 1 and 2): files grouped by what they hold (`key`: a
/// Codex conversation, a Muse session), and of each group only the single longest readable copy is
/// read, then the newest, then the first by path. Copies are never added together; a shorter copy
/// is a prefix the owner already holds (logs only grow), and a copy that diverged loses its own
/// tail rather than being guessed at. Hard links and plain copies fall out the same way.
pub fn owners(paths: &[PathBuf], key: &dyn Fn(&Path) -> String, length: &dyn Fn(&Path) -> Option<u64>) -> Vec<PathBuf> {
    ranked_groups(paths, key, length)
        .into_iter()
        .filter_map(|group| group.into_iter().next())
        .collect()
}

/// `owners` with every candidate kept, best first (RECHECK-BIG-1 M4): the owner is the longest
/// copy that actually opens and decodes, so a reader tries these in order and stops at the first
/// whole read. A copy stat cannot read ranks last, so its attempt still names the failure.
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

/// Copies in owner order: longest first, then newest, then first by path.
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

/// What a log holds, by bytes: a compressed Codex log's decoded size when its frame states it.
pub fn content_length(path: &Path) -> Option<u64> {
    if path_text(path).ends_with(".zst") {
        collector::decoded_size(path)
    } else {
        std::fs::metadata(path).ok().map(|m| m.len())
    }
}

/// A file's key in the answer: Codex logs by conversation, every other log by path.
pub fn file_key(kind: &str, path: &Path) -> String {
    if kind == "codex" {
        codex::file_key(path)
    } else {
        util::filekey(kind, path)
    }
}

/// Python's `_t3_files`: non-default files to read, each mapped to the default and earlier non-default
/// files that may hold copies of its records. A file that is a default file (a link or hard link to
/// it) or an earlier non-default file is not listed.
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
    let mut found = Vec::new();
    for root in other_dirs {
        let start = found.len();
        for (path, identity) in fsx::walk_t3_files(kind, root, accept, collector, &exclude) {
            if !identities.insert(identity) {
                continue;
            }
            found.push(path);
            if default_paths.len() + found.len() > MAX_FILES {
                collector.truncated = true;
                break;
            }
        }
        let added: Vec<PathBuf> = found[start..].to_vec();
        collector.count_root(kind, &util::realpath(root), &added);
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

/// The record keys the copy references hold, or None when the deadline cut the read.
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

/// Python's `_scan_kind_files` (Codex and Claude): default dirs, then non-default dirs through the
/// copy rule, newest first. True when the scan stopped early.
pub fn scan_kind_files(
    collector: &mut Collector,
    kind: &str,
    dirs: &[PathBuf],
    accept: &dyn Fn(&str) -> bool,
    parse: Parse,
    flush: Option<Flush>,
    other_dirs: &[PathBuf],
) -> bool {
    let mut paths: Vec<PathBuf> = Vec::new();
    for directory in dirs {
        if !fsx::discovery_metadata(collector, kind, directory).is_some_and(|meta| meta.is_dir())
            || fsx::is_link(directory)
        {
            continue;
        }
        let start = paths.len();
        let mut capped = false;
        for path in fsx::walk_files(kind, directory, accept, collector, None) {
            paths.push(path);
            if paths.len() > MAX_FILES {
                collector.truncated = true;
                capped = true;
                break;
            }
        }
        let added: Vec<PathBuf> = paths[start..].to_vec();
        collector.count_root(kind, &util::realpath(directory), &added);
        if collector.expired() || capped {
            break;
        }
    }
    let mut refs: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
    if !other_dirs.is_empty() {
        for (path, copies) in other_files(collector, kind, dirs, &paths.clone(), other_dirs, accept) {
            paths.push(path.clone());
            refs.insert(path, copies);
        }
    }
    if kind == "claude" {
        return claude::scan_groups(collector, &paths, parse, flush);
    }
    if kind == "codex" {
        // One owner per conversation across every folder, defaults and copies alike, identified by
        // the log's own session header (FIX-ROUND-BIG 1, RECHECK-BIG-1 M1 and M4).
        return scan_codex_groups(collector, &paths, parse, flush);
    }
    // The server's exact-copy rule: same size, head and tail. Unreadable files go to the read path.
    let mut seen: HashSet<Option<(u64, String, String)>> = HashSet::new();
    let mut distinct = Vec::new();
    for path in &paths {
        // Each print opens the file: on a slow disk with thousands of files this pass alone can
        // outlast the budget, and ssh would then time the whole computer out.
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
        if collector.expired() {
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
        // A resumable kind reads on from where an earlier call stopped (DESIGN 16.1).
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
        // A saved place that could not be trusted was read from 0: its rows replace, not add.
        let from = if line_box.restarted { 0 } else { from };
        collector.skip = None;
        match outcome {
            Outcome::Cut => {
                if collector::resumable(kind) && !collector.row_cap {
                    collector.cut_file(kind, &filekey, from, line_box.through, line_box.codex_state(), &path);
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
                // A failed decoder may have emitted a prefix. None of it is fresh.
                collector.drop_file_rows(&HashSet::from([filekey]));
            }
        }
    }
    false
}

/// Codex reads (RECHECK-BIG-1 M1 and M4): conversations are grouped by the validated
/// `session_meta` payload id of each log's own header, never by its file name. A log whose head
/// holds no valid header is named ("partly read: no session id") and never counted, so its copies
/// can never count separately. Of each conversation only one copy is read: the longest that
/// actually opens and decodes, trying the next candidate when one fails. True when cut short.
fn scan_codex_groups(collector: &mut Collector, paths: &[PathBuf], parse: Parse, flush: Option<Flush>) -> bool {
    // Groups by conversation key. A settled log is grouped by its print's key, unread.
    let mut order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, Vec<PathBuf>> = HashMap::new();
    for path in paths {
        if collector.expired() {
            collector.truncated = true;
            return true;
        }
        if let Some(key) = collector
            .settled_key("codex", path)
            .map(crate::prior::CompactHash::to_hex_string)
        {
            if !groups.contains_key(&key) {
                order.push(key.clone());
            }
            groups.entry(key).or_default().push(path.clone());
            continue;
        }
        match codex::session_id_of(path) {
            codex::SessionPeek::Found(id) => {
                let key = codex::file_key_for(&id);
                if !groups.contains_key(&key) {
                    order.push(key.clone());
                }
                groups.entry(key).or_default().push(path.clone());
            }
            codex::SessionPeek::NoHeader => {
                if gone(path) {
                    continue;
                }
                // A readable, empty rollout has no conversation or usage to attribute. It is
                // completely read, not a damaged header. Reinspect it next scan in case it grew.
                if crate::fsx::open_regular(path)
                    .and_then(|file| file.metadata())
                    .is_ok_and(|meta| meta.len() == 0)
                {
                    continue;
                }
                let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
                collector.no_session_logs.push((path.clone(), size));
                collector.read_failure("codex", util::filekey("codex", path));
            }
            codex::SessionPeek::Unreadable => {
                if gone(path) {
                    continue;
                }
                collector.read_failure("codex", util::filekey("codex", path));
                if path_text(path).ends_with(".jsonl.zst") {
                    note_unreadable_log(collector, path);
                }
            }
        }
    }
    let cutoff = (collector.min_date_ms - 86_400_000) as f64;
    let mut work: Vec<(i128, String, String, Vec<PathBuf>)> = Vec::new();
    for filekey in order {
        let members = groups.remove(&filekey).unwrap_or_default();
        let settled: Vec<PathBuf> = members
            .iter()
            .filter(|p| collector.settled_key("codex", p).is_some())
            .cloned()
            .collect();
        // A settled conversation with no other copy stays settled, untouched.
        if !settled.is_empty() && members.len() == 1 {
            continue;
        }
        let recent: Vec<PathBuf> = members
            .into_iter()
            .filter(|p| match std::fs::metadata(p) {
                Ok(meta) => util::mtime_seconds(&meta) * 1000.0 >= cutoff,
                Err(error) => error.kind() != std::io::ErrorKind::NotFound,
            })
            .collect();
        if recent.is_empty() {
            continue;
        }
        let candidates = rank_candidates(recent, &content_length);
        // Its settled owner still ranks first: confirmed unread, as an unchanged owner would be.
        // Otherwise another copy outranks it and the conversation is read again (FINAL-NEON M1).
        if candidates
            .first()
            .is_some_and(|p| collector.settled_key("codex", p).is_some())
        {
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
    for (_, _, filekey, candidates) in work {
        for path in &candidates {
            if collector.expired() {
                collector.truncated = true;
                return true;
            }
            // A copy that cannot even be printed is rejected by name; the next copy is tried.
            if util::fingerprint(path).is_none() {
                if !gone(path) {
                    collector.read_failure("codex", filekey.clone());
                }
                continue;
            }
            let Some(key) = collector.note_file_as("codex", path, filekey.clone(), None) else {
                if collector.is_pending("codex", &filekey) {
                    collector.confirm_file("codex", &filekey);
                    break; // unchanged: this copy is the confirmed owner
                }
                // It printed above, so only the file cap refuses it here.
                collector.truncated = true;
                return true;
            };
            let (from, state) = collector.resume_point("codex", &key);
            let mut line_box = LineBox {
                through: from,
                ..LineBox::default()
            };
            if from > 0 {
                line_box.restore_codex(&state);
            }
            let append = if from == 0 {
                append_from(collector, "codex", path, &key, &mut line_box)
            } else {
                0
            };
            let outcome = read_into(collector, "codex", path, &key, parse, flush, &mut line_box);
            let from = if line_box.restarted { 0 } else { from };
            let append = if line_box.restarted { 0 } else { append };
            match outcome {
                Outcome::Cut => {
                    if !collector.row_cap && append == 0 {
                        line_box.save_plain_codex_messages(collector, &key, false);
                        collector.cut_file("codex", &key, from, line_box.through, line_box.codex_state(), path);
                    }
                    return true;
                }
                Outcome::Ok => {
                    save_append(collector, "codex", path, &key, &line_box, append);
                    if codex::is_plain("codex", path) {
                        line_box.save_plain_codex_messages(collector, &key, true);
                    } else {
                        collector.sent_through("codex", &key, path, Some(line_box.through));
                    }
                    collector.confirm_file("codex", &key);
                    collector.finish_resumed("codex", &key, from);
                    break;
                }
                Outcome::Unreadable => {
                    // Named, its rows dropped, and the next copy is tried: still one owner.
                    collector.read_failure("codex", filekey.clone());
                    collector.drop_file_rows(&HashSet::from([key]));
                }
            }
        }
    }
    false
}
