//! L1: the front door's feeds and the service's event stream (the "fed" level of the M3 design).
//! `PUT /internal/feed/<source>` takes a source's latest generation `{generation, data, facts}`;
//! `GET /internal/feed/<source>` reports which generation is held; `GET /internal/events` streams
//! NDJSON events to the front door. Only the reserved front-door principal reaches these routes
//! (the table's `service` role, plus the boot secret).
//!
//! R1: each source holds its latest generation's immutable bounded payload and facts (the request
//! body is capped at 4 MiB, and at most 16 sources are held). A prepared Home dashboard holds its
//! parsed value and its byte template (the fixed parts once, each flippable window twice), about
//! eight times the text for a string-heavy dashboard (measured; R1b: the template keeps no second
//! identity copy), plus its view memos (bounded per generation, `aac_views::home::memo`). D8 (option
//! A): the store keeps **one** dashboard prepared — the variant last read, or the first one
//! published (the front door's Mac/plain default) — and every other variant's payload is held
//! compressed (zstd) until a request needs it, then prepared from those bytes and the previous
//! variant goes cold. Four 3.69 MiB fixture dashboards retained 70.0 MiB of private memory when all
//! four were prepared (Nas1, MEASURE-d8.md); one prepared beside the others' compressed payloads
//! keeps the steady cost at one prepared dashboard. Home's sources are `home-dashboard-<platform>-<0|1>` (the
//! dashboard answer per platform and secure transport), `home-opens` (the Claude Open progress) and
//! `home-antigravity` (the composed Antigravity inventory). A source that names a numeric
//! generation only moves forward: an older one arriving late (two pushes racing) is not taken, and
//! the reply names the generation held, so the front door knows. A generation is immutable: the
//! same id with other bytes is refused. A request names the generations its front door read; any
//! other held generation, or none, is `stale`, and TS answers.
//!
//! R2: Status's six sources (`status-*`, crate::status_fed) are parsed once when they arrive, like Home's, and
//! need numeric generations too.
use aac_store::scoreboard_inputs::Scratch;
use aac_views::decline::Decline;
use aac_views::home::fed;
use axum::body::{Body, Bytes};
use serde::Deserialize;
use serde_json::{json, value::RawValue};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
};
use tokio::sync::broadcast;

/// At most this many sources are held.
const SOURCES: usize = 16;
const SCOREBOARD_FACTS: &str = "scoreboard-facts";
/// The dashboard sources' prefix; the rest of the name is `<platform>-<0|1>`.
pub(crate) const HOME_DASHBOARD: &str = "home-dashboard-";
pub(crate) const HOME_OPENS: &str = "home-opens";
pub(crate) const HOME_ANTIGRAVITY: &str = "home-antigravity";

/// What a generation was prepared into when it arrived. Every request for it reads this.
#[derive(Debug)]
pub(crate) enum Prepared {
    /// A source no composer reads yet: held as sent.
    Held,
    /// A dashboard generation (D8 option A): `Some(reason)` is its preparation decline; `None`
    /// means its prepared dashboard lives in the feed's one warm slot ([`Feeds::dashboard`]) or is
    /// rebuilt from the compressed payload on its first read (a cold publication is validated then,
    /// not when it arrives).
    Dashboard(Option<Decline>),
    Opens(Result<fed::Opens, Decline>),
    Antigravity(Result<serde_json::Value, Decline>),
    /// R2: a Status source's data object (and, for `status-facts`, its presentation facts).
    Status(Result<crate::status_fed::Part, Decline>),
}

/// One held generation: immutable. A Status generation whose `prepare` succeeded
/// retains no raw text (MEM5 Lane C): the composer reads only `prepared`, so the raw
/// `data`/`facts` bytes are a second live copy of the same JSON. Identity is kept as
/// `data_len`/`has_facts` plus `data_hash`/`facts_hash`/`digest`, which decide the
/// immutable-generation checks without storing the bytes.
#[derive(Debug)]
pub(crate) struct Generation {
    pub(crate) id: String,
    /// The payload's bytes when no composer reads them yet (`Held`) or `prepare`
    /// declined; `None` once a Status generation prepared successfully.
    pub(crate) data: Option<Box<RawValue>>,
    pub(crate) facts: Option<Box<RawValue>>,
    pub(crate) prepared: Prepared,
    /// A dashboard generation's bytes, compressed while it is cold (D8 option A). `None` for every
    /// other source (and for a dashboard whose payload was not retained).
    pub(crate) cold: Option<Cold>,
    /// R1b: SHA-256 of the generation's data and facts, once: what an answer built from it names in its
    /// `ETag` (Home's tag digests its inputs, not its 200 KB of bytes).
    pub(crate) digest: [u8; 32],
    /// The data bytes' length: what `/internal/feed` reports as `bytes`, without retaining them.
    pub(crate) data_len: usize,
    pub(crate) facts_present: bool,
    /// SHA-256 of the data and facts bytes, for the immutable-generation check and the
    /// producer's text digest pairing when the raw text is no longer retained.
    pub(crate) data_hash: [u8; 32],
    pub(crate) facts_hash: [u8; 32],
}

impl Generation {
    fn has_facts(&self) -> bool {
        self.facts_present
    }

    /// The payload's bytes when they are still retained (`Held`/declined), else `None`.
    pub(crate) fn data_text(&self) -> Option<&str> {
        self.data.as_ref().map(|raw| raw.get())
    }

    pub(crate) fn facts_text(&self) -> Option<&str> {
        self.facts.as_ref().map(|raw| raw.get())
    }

    /// A dashboard's payload, decompressed from its cold copy when it is not held raw. Its bytes
    /// are the ones the generation arrived with, so a prepare from them is the same prepare.
    pub(crate) fn payload_text(&self) -> Option<std::borrow::Cow<'_, str>> {
        if let Some(raw) = &self.data {
            return Some(std::borrow::Cow::Borrowed(raw.get()));
        }
        let cold = self.cold.as_ref()?;
        let bytes = zstd::bulk::decompress(&cold.data, cold.data_len).ok()?;
        String::from_utf8(bytes).ok().map(std::borrow::Cow::Owned)
    }

    pub(crate) fn facts_payload_text(&self) -> Option<std::borrow::Cow<'_, str>> {
        if let Some(raw) = &self.facts {
            return Some(std::borrow::Cow::Borrowed(raw.get()));
        }
        let cold = self.cold.as_ref()?;
        let bytes = zstd::bulk::decompress(&cold.facts, cold.facts_len).ok()?;
        String::from_utf8(bytes).ok().map(std::borrow::Cow::Owned)
    }
}

/// A cold dashboard generation's payload: the exact bytes it arrived with, zstd-compressed
/// (D8 option A). A 3.69 MiB fixture dashboard compresses to kilobytes; a real one to a few
/// hundred, so the three variants that are not warm cost a fraction of their text.
#[derive(Debug)]
pub(crate) struct Cold {
    data: Vec<u8>,
    facts: Vec<u8>,
    data_len: usize,
    facts_len: usize,
}

/// The one prepared dashboard this feed keeps warm (D8 option A): the variant last read, or the
/// first one published when nothing has been read yet (the front door's Mac/plain default).
#[derive(Debug)]
struct Warm {
    source: String,
    generation: String,
    dashboard: Arc<fed::Dashboard>,
}

#[derive(Default)]
struct WarmState {
    warm: Option<Warm>,
    /// D8: every cold-to-warm preparation, so a test can prove concurrent first reads prepare once.
    #[cfg(test)]
    preparations: usize,
}

fn hash_bytes(bytes: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).into()
}

fn digest_bytes(data_len: usize, data: &[u8], facts: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(data_len.to_le_bytes());
    hash.update(data);
    hash.update(facts);
    hash.finalize().into()
}

fn digest(data: &RawValue, facts: &RawValue) -> [u8; 32] {
    digest_bytes(
        data.get().len(),
        data.get().as_bytes(),
        facts.get().as_bytes(),
    )
}

/// Whether this generation keeps its raw bytes: a successfully prepared Status
/// generation drops them (the composer reads only the prepared share).
fn retain_raw(prepared: &Prepared) -> bool {
    !matches!(prepared, Prepared::Status(Ok(_)))
}

/// Sources whose generations never carry facts: no `facts-needed` for them (review L3).
fn without_facts(source: &str) -> bool {
    source == HOME_OPENS || source == HOME_ANTIGRAVITY
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Put {
    generation: String,
    data: Box<RawValue>,
    facts: Box<RawValue>,
}

/// The held feeds and the event channel.
#[derive(Clone)]
pub(crate) struct Feeds {
    held: Arc<Mutex<HashMap<String, Arc<Generation>>>>,
    scoreboard: Arc<OnceLock<Scratch>>,
    /// D8 option A: the one prepared dashboard this feed keeps, and its variant.
    warm: Arc<Mutex<WarmState>>,
    events: broadcast::Sender<Bytes>,
}

fn source_word(source: &str) -> bool {
    let mut bytes = source.bytes();
    bytes.next().is_some_and(|b| b.is_ascii_lowercase())
        && source.len() <= 32
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn generation_word(generation: &str) -> bool {
    (1..=64).contains(&generation.len())
        && generation
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
}

/// A numeric generation (digits, no leading zero), which orders.
fn number(generation: &str) -> Option<u64> {
    (generation == "0" || !generation.starts_with('0'))
        .then(|| generation.parse().ok())
        .flatten()
}

/// Home's sources need a numeric generation, so a late push never replaces a newer one.
fn home_source(source: &str) -> bool {
    source == HOME_OPENS
        || source == HOME_ANTIGRAVITY
        || source
            .strip_prefix(HOME_DASHBOARD)
            .is_some_and(|rest| ["mac-0", "mac-1", "windows-0", "windows-1"].contains(&rest))
}

fn prepare(source: &str, data: &RawValue, facts: &RawValue) -> Prepared {
    let bytes = data.get().as_bytes();
    if source.starts_with(HOME_DASHBOARD) {
        // D8 option A: the generation carries only the validation outcome; the prepared
        // dashboard lives in the feed's one warm slot and is rebuilt from the cold payload.
        Prepared::Dashboard(fed::prepare_dashboard(bytes, facts.get().as_bytes()).err())
    } else if source == HOME_OPENS {
        Prepared::Opens(fed::prepare_opens(bytes))
    } else if source == HOME_ANTIGRAVITY {
        Prepared::Antigravity(fed::prepare_antigravity(bytes))
    } else if crate::status_fed::source(source) {
        Prepared::Status(crate::status_fed::prepare(source, data, facts))
    } else {
        Prepared::Held
    }
}

impl Feeds {
    pub(crate) fn new() -> Self {
        Self {
            held: Arc::new(Mutex::new(HashMap::new())),
            scoreboard: Arc::new(OnceLock::new()),
            warm: Arc::new(Mutex::new(WarmState::default())),
            events: broadcast::channel(64).0,
        }
    }

    fn scoreboard_scratch(&self) -> Result<&Scratch, Decline> {
        if let Some(scratch) = self.scoreboard.get() {
            return Ok(scratch);
        }
        let file = tempfile::tempfile().map_err(|_| Decline::Internal)?;
        let scratch = Scratch::open(file).map_err(|_| Decline::Internal)?;
        Ok(self.scoreboard.get_or_init(|| scratch))
    }

    /// Resolve the pushed generation and read its facts under the same lock used
    /// by publication, so an older generation cannot read a newer one's bytes.
    pub(crate) fn scoreboard_facts(&self, generation: &str) -> Result<Vec<u8>, Decline> {
        let held = self.held.lock().map_err(|_| Decline::Internal)?;
        if held
            .get(SCOREBOARD_FACTS)
            .is_none_or(|value| value.id != generation)
        {
            return Err(Decline::Stale);
        }
        self.scoreboard_scratch()?
            .get(SCOREBOARD_FACTS)
            .map_err(|_| Decline::Internal)?
            .ok_or(Decline::Internal)
    }

    fn publish(&self, event: serde_json::Value) {
        let mut line = event.to_string().into_bytes();
        line.push(b'\n');
        // No subscriber is not an error: the front door opens the stream when it needs it.
        let _ = self.events.send(Bytes::from(line));
    }

    /// Whether generation `id` (with these bytes) may replace what is held for a source:
    /// `Ok(true)` to take it, `Ok(false)` when it or a newer one is held (the reply names it), an
    /// error when the same id comes with other bytes (a generation is immutable). Identity is
    /// the bytes' SHA-256, so a held generation that dropped its raw text still proves it.
    fn newer(
        held: Option<&Arc<Generation>>,
        id: &str,
        data_hash: [u8; 32],
        facts_hash: [u8; 32],
    ) -> Result<bool, Decline> {
        let Some(held) = held else {
            return Ok(true);
        };
        if held.id == id {
            return if held.data_hash == data_hash && held.facts_hash == facts_hash {
                Ok(false)
            } else {
                Err(Decline::Shape)
            };
        }
        Ok(match (number(&held.id), number(id)) {
            (Some(old), Some(new)) => new > old,
            // A source that does not name numbers: the latest push wins (L1).
            _ => true,
        })
    }

    /// Store a generation. A generation without facts asks the front door for them
    /// (`facts-needed`): composers serve only generations whose facts are present.
    pub(crate) fn put(&self, source: &str, body: &[u8]) -> Result<serde_json::Value, Decline> {
        if !source_word(source) {
            return Err(Decline::Unsupported);
        }
        let put: Put = crate::json_object::from_slice(body, &["generation", "data", "facts"])
            .map_err(|_| Decline::Shape)?;
        self.put_decoded(source, put, false)
    }

    pub(crate) fn put_dashboard(
        &self,
        source: &str,
        body: &[u8],
    ) -> Result<serde_json::Value, Decline> {
        if body.len() > 4 * 1024 * 1024 || !home_source(source) {
            return Err(Decline::Shape);
        }
        let put: Put = crate::json_object::from_slice(body, &["generation", "data", "facts"])
            .map_err(|_| Decline::Shape)?;
        self.put_decoded(source, put, true)
    }

    fn put_decoded(
        &self,
        source: &str,
        put: Put,
        require_prepared: bool,
    ) -> Result<serde_json::Value, Decline> {
        let ordered = home_source(source) || crate::status_fed::source(source);
        if !generation_word(&put.generation)
            || (source.starts_with("home-") && !home_source(source))
            || (source.starts_with("status-") && !crate::status_fed::source(source))
            || (ordered && number(&put.generation).is_none())
        {
            return Err(Decline::Shape);
        }
        {
            let held = self.held.lock().map_err(|_| Decline::Internal)?;
            if held.len() >= SOURCES && !held.contains_key(source) {
                return Err(Decline::Busy);
            }
            if !Self::newer(
                held.get(source),
                &put.generation,
                hash_bytes(put.data.get().as_bytes()),
                hash_bytes(put.facts.get().as_bytes()),
            )? {
                let current = held.get(source).ok_or(Decline::Internal)?;
                return Ok(
                    json!({"source": source, "generation": current.id, "facts": current.has_facts()}),
                );
            }
        }
        // Prepared outside the lock (a large dashboard takes a moment); the order is checked again.
        // D8 option A: a prepared dashboard is kept only while its variant is the warm one; the
        // others are stored cold (their bytes compressed below) and validate on first read.
        let mut candidate = None;
        let prepared = if source.starts_with(HOME_DASHBOARD) {
            // D8 option A: only the variant that will stay warm is prepared here. A cold one is
            // validated on its first read, where a decline is answered honestly; preparing it now
            // builds (and frees) a template the store is about to drop.
            if !require_prepared || self.warm_wants(source) {
                match fed::prepare_dashboard(put.data.get().as_bytes(), put.facts.get().as_bytes())
                {
                    Ok(dashboard) => {
                        candidate = Some(Arc::new(dashboard));
                        Prepared::Dashboard(None)
                    }
                    Err(reason) => {
                        if require_prepared {
                            return Err(reason);
                        }
                        Prepared::Dashboard(Some(reason))
                    }
                }
            } else {
                Prepared::Dashboard(None)
            }
        } else {
            if require_prepared {
                return Err(Decline::Shape);
            }
            prepare(source, &put.data, &put.facts)
        };
        let data_hash = hash_bytes(put.data.get().as_bytes());
        let facts_hash = hash_bytes(put.facts.get().as_bytes());
        let data_len = put.data.get().len();
        let facts_present = put.facts.get().trim() != "null";
        let generation_digest = digest(&put.data, &put.facts);
        let (data, facts, cold) = if source.starts_with(HOME_DASHBOARD) {
            let data_bytes = put.data.get().as_bytes();
            let facts_bytes = put.facts.get().as_bytes();
            // `zstd::bulk::compress` hands back a buffer sized for the worst case
            // (`compress_bound`), not for the compressed length; without the shrink a cold
            // 3.69 MiB dashboard would retain a 3.69 MiB capacity for a few-KiB payload (the
            // second D8 probe caught exactly that: four variants, 29.6 MiB retained).
            let mut packed = zstd::bulk::compress(data_bytes, 3).map_err(|_| Decline::Internal)?;
            packed.shrink_to_fit();
            let mut packed_facts =
                zstd::bulk::compress(facts_bytes, 3).map_err(|_| Decline::Internal)?;
            packed_facts.shrink_to_fit();
            let cold = Cold {
                data: packed,
                facts: packed_facts,
                data_len: data_bytes.len(),
                facts_len: facts_bytes.len(),
            };
            (None, None, Some(cold))
        } else if retain_raw(&prepared) {
            (Some(put.data), Some(put.facts), None)
        } else {
            (None, None, None)
        };
        let mut generation = Generation {
            prepared,
            cold,
            digest: generation_digest,
            id: put.generation.clone(),
            data,
            facts,
            data_len,
            facts_present,
            data_hash,
            facts_hash,
        };
        let facts = generation.has_facts();
        let id = generation.id.clone();
        let reply = {
            let mut held = self.held.lock().map_err(|_| Decline::Internal)?;
            if Self::newer(
                held.get(source),
                &generation.id,
                generation.data_hash,
                generation.facts_hash,
            )? {
                if held.len() >= SOURCES && !held.contains_key(source) {
                    return Err(Decline::Busy);
                }
                if source == SCOREBOARD_FACTS {
                    let bytes = generation.facts_text().ok_or(Decline::Internal)?.as_bytes();
                    self.scoreboard_scratch()?
                        .put(SCOREBOARD_FACTS, bytes)
                        .map_err(|_| Decline::Internal)?;
                    generation.data = None;
                    generation.facts = None;
                }
                let generation = Arc::new(generation);
                held.insert(source.to_owned(), generation.clone());
                drop(held);
                if let Some(dashboard) = candidate {
                    // The sampler's batch publication (`put_dashboard`) keeps the variant already
                    // warm; a request-driven producer push (`put`) is itself the ask, so it warms.
                    self.warm_dashboard(source, &generation.id, dashboard, !require_prepared);
                }
                json!({"source": source, "generation": generation.id, "facts": facts})
            } else {
                let current = held.get(source).ok_or(Decline::Internal)?;
                return Ok(
                    json!({"source": source, "generation": current.id, "facts": current.has_facts()}),
                );
            }
        };
        if !facts && !without_facts(source) {
            self.publish(json!({
                "event": "facts-needed",
                "source": source,
                "generation": id,
            }));
        }
        Ok(reply)
    }

    /// Validate and prepare one generation outside `self.held`, with the same rules `put` uses.
    #[cfg(test)]
    pub(crate) fn prepare_generation(
        &self,
        source: &str,
        body: &[u8],
    ) -> Result<Arc<Generation>, Decline> {
        self.prepare_generation_with_scan(source, body, None)
    }

    pub(crate) fn prepare_generation_with_scan(
        &self,
        source: &str,
        body: &[u8],
        scan: Option<crate::status_fed::ScanClock>,
    ) -> Result<Arc<Generation>, Decline> {
        if !source_word(source) {
            return Err(Decline::Unsupported);
        }
        let put: Put = crate::json_object::from_slice(body, &["generation", "data", "facts"])
            .map_err(|_| Decline::Shape)?;
        let ordered = home_source(source) || crate::status_fed::source(source);
        if !generation_word(&put.generation)
            || (source.starts_with("home-") && !home_source(source))
            || (source.starts_with("status-") && !crate::status_fed::source(source))
            || (ordered && number(&put.generation).is_none())
        {
            return Err(Decline::Shape);
        }
        let mut prepared = prepare(source, &put.data, &put.facts);
        if let Prepared::Status(Ok(part)) = &mut prepared {
            part.scan = scan;
        }
        let data_hash = hash_bytes(put.data.get().as_bytes());
        let facts_hash = hash_bytes(put.facts.get().as_bytes());
        let data_len = put.data.get().len();
        let facts_present = put.facts.get().trim() != "null";
        let generation_digest = digest(&put.data, &put.facts);
        let keep = retain_raw(&prepared);
        let (data, facts) = if keep {
            (Some(put.data), Some(put.facts))
        } else {
            (None, None)
        };
        Ok(Arc::new(Generation {
            prepared,
            cold: None,
            digest: generation_digest,
            id: put.generation,
            data,
            facts,
            data_len,
            facts_present,
            data_hash,
            facts_hash,
        }))
    }

    /// Compact owned `status-reports` generation (MEM7 Lane 4a): hashes the typed snapshot
    /// directly without building a multi-MB wire JSON string or `ReportView` cache.
    pub(crate) fn prepare_owned_reports_compact(
        id: String,
        data_hash: [u8; 32],
        data_len: usize,
        reports: Arc<crate::status_compose::OwnedReportsView>,
        valid: bool,
        scan: crate::status_fed::ScanClock,
    ) -> Result<Arc<Generation>, Decline> {
        let facts_hash = hash_bytes(b"{}");
        let generation_digest = digest_bytes(data_len, &data_hash, &facts_hash);
        let prepared = Prepared::Status(if valid {
            Ok(crate::status_fed::prepared_reports(reports, scan))
        } else {
            Err(Decline::Shape)
        });
        Ok(Arc::new(Generation {
            id,
            digest: generation_digest,
            data: None,
            facts: None,
            cold: None,
            prepared,
            data_len,
            facts_present: true,
            data_hash,
            facts_hash,
        }))
    }

    /// Compact owned `status-collected` generation (MEM7 Lane 4a): shares the typed
    /// `CompactRegistrySnapshot` and small collected panels directly without serializing
    /// thousands of registry entries to JSON.
    pub(crate) fn prepare_collected_owned_compact(
        id: String,
        data_hash: [u8; 32],
        data_len: usize,
        view: Arc<crate::status_fed::CollectedView>,
        valid: bool,
        scan: crate::status_fed::ScanClock,
    ) -> Result<Arc<Generation>, Decline> {
        let facts_hash = hash_bytes(b"{}");
        let generation_digest = digest_bytes(data_len, &data_hash, &facts_hash);
        let prepared = Prepared::Status(if valid {
            Ok(crate::status_fed::prepared_collected(view, scan))
        } else {
            Err(Decline::Shape)
        });
        Ok(Arc::new(Generation {
            id,
            digest: generation_digest,
            data: None,
            facts: None,
            cold: None,
            prepared,
            data_len,
            facts_present: true,
            data_hash,
            facts_hash,
        }))
    }

    /// Compact owned `status-facts` generation (MEM7 Lane 4a): holds the display `Zone`
    /// directly (~200 bytes) instead of building and retaining a multi-MB `Presentation` map.
    pub(crate) fn prepare_owned_facts(
        id: String,
        data_text: &str,
        data: serde_json::Value,
        zone: aac_num::intl::Zone,
        facts_hash: [u8; 32],
    ) -> Result<Arc<Generation>, Decline> {
        let data_hash = hash_bytes(data_text.as_bytes());
        let data_len = data_text.len();
        let generation_digest = digest_bytes(data_len, &data_hash, &facts_hash);
        let valid = crate::status_fed::fed_part(&data).is_some();
        let prepared = Prepared::Status(if valid {
            Ok(crate::status_fed::prepared_facts(data, zone))
        } else {
            Err(Decline::Shape)
        });
        Ok(Arc::new(Generation {
            id,
            digest: generation_digest,
            data: None,
            facts: None,
            cold: None,
            prepared,
            data_len,
            facts_present: true,
            data_hash,
            facts_hash,
        }))
    }

    /// Commit prepared generations atomically under one `self.held` lock, returning the
    /// generation held for each source (a newer existing generation stays, as in `put`).
    pub(crate) fn commit_generations(
        &self,
        entries: &[(&str, Arc<Generation>)],
    ) -> Result<Vec<Arc<Generation>>, Decline> {
        let mut out = Vec::with_capacity(entries.len());
        let mut need_facts: Vec<(String, String)> = Vec::new();
        {
            let mut held = self.held.lock().map_err(|_| Decline::Internal)?;
            let mut new_sources = std::collections::HashSet::new();
            for (source, generation) in entries {
                if Self::newer(
                    held.get(*source),
                    &generation.id,
                    generation.data_hash,
                    generation.facts_hash,
                )? && !held.contains_key(*source)
                {
                    new_sources.insert(*source);
                }
            }
            if held.len() + new_sources.len() > SOURCES {
                return Err(Decline::Busy);
            }
            for (source, generation) in entries {
                if Self::newer(
                    held.get(*source),
                    &generation.id,
                    generation.data_hash,
                    generation.facts_hash,
                )? {
                    if !generation.has_facts() && !without_facts(source) {
                        need_facts.push(((*source).to_owned(), generation.id.clone()));
                    }
                    held.insert((*source).to_owned(), Arc::clone(generation));
                    out.push(Arc::clone(generation));
                } else {
                    let current = held.get(*source).ok_or(Decline::Internal)?;
                    out.push(Arc::clone(current));
                }
            }
        }
        for (source, generation) in need_facts {
            self.publish(json!({
                "event": "facts-needed",
                "source": source,
                "generation": generation,
            }));
        }
        Ok(out)
    }

    pub(crate) fn latest(&self, source: &str) -> Result<Arc<Generation>, Decline> {
        self.held
            .lock()
            .map_err(|_| Decline::Internal)?
            .get(source)
            .cloned()
            .ok_or(Decline::Stale)
    }

    /// The generation held for a source, if it is the one named.
    pub(crate) fn current(
        &self,
        source: &str,
        generation: &str,
    ) -> Result<Arc<Generation>, Decline> {
        let held = self.held.lock().map_err(|_| Decline::Internal)?;
        match held.get(source) {
            Some(g) if g.id == generation => Ok(g.clone()),
            _ => Err(Decline::Stale),
        }
    }

    /// The prepared dashboard of the generation a request names (D8 option A). The one prepared
    /// variant is served from the warm slot; any other variant is prepared here from its compressed
    /// payload, replacing the warm one, so concurrent first reads prepare it once and every answer
    /// is its own variant's bytes. A declined generation answers its reason; a payload that no longer
    /// prepares declines too: never another variant's prepared dashboard.
    pub(crate) fn dashboard(
        &self,
        source: &str,
        generation: &str,
    ) -> Result<Arc<fed::Dashboard>, Decline> {
        self.dashboard_with(source, generation, true)
    }

    /// A batch reader's dashboard (the hub's Mac-then-Windows pair, Analytics' labels): prepared
    /// from its payload when cold, but it does not become the warm variant, so the page's last
    /// choice survives a producer pass. A warm variant is still served from the slot.
    pub(crate) fn dashboard_batch(
        &self,
        source: &str,
        generation: &str,
    ) -> Result<Arc<fed::Dashboard>, Decline> {
        self.dashboard_with(source, generation, false)
    }

    fn dashboard_with(
        &self,
        source: &str,
        generation: &str,
        keep_warm: bool,
    ) -> Result<Arc<fed::Dashboard>, Decline> {
        let held = self.current(source, generation)?;
        if let Prepared::Dashboard(Some(reason)) = &held.prepared {
            return Err(*reason);
        }
        if !matches!(held.prepared, Prepared::Dashboard(None)) {
            return Err(Decline::Internal);
        }
        let mut state = self.warm.lock().map_err(|_| Decline::Internal)?;
        if let Some(warm) = state.warm.as_ref()
            && warm.source == source
            && warm.generation == held.id
        {
            return Ok(Arc::clone(&warm.dashboard));
        }
        // Decompressed and prepared while the slot is held: a second request for this generation
        // finds it warm instead of preparing again.
        let data = held.payload_text().ok_or(Decline::Internal)?;
        let facts = held.facts_payload_text().ok_or(Decline::Internal)?;
        let dashboard = Arc::new(fed::prepare_dashboard(data.as_bytes(), facts.as_bytes())?);
        #[cfg(test)]
        {
            state.preparations += 1;
        }
        if keep_warm {
            state.warm = Some(Warm {
                source: source.to_owned(),
                generation: held.id.clone(),
                dashboard: Arc::clone(&dashboard),
            });
        }
        Ok(dashboard)
    }

    /// Whether a publication of `source` would keep its prepared dashboard: nothing is warm yet
    /// (this becomes the default) or the same variant is warm (its next generation replaces it).
    fn warm_wants(&self, source: &str) -> bool {
        self.warm
            .lock()
            .map(|state| state.warm.as_ref().is_none_or(|warm| warm.source == source))
            .unwrap_or(false)
    }

    /// Keep a newly published prepared dashboard warm when its variant is the warm one (its next
    /// generation replaces the previous), when nothing is warm yet (the first publication is the
    /// front door's default variant), or when the publication is the request that asked (`replace`).
    /// Another variant's dashboard is dropped, so only one is retained.
    fn warm_dashboard(
        &self,
        source: &str,
        generation: &str,
        dashboard: Arc<fed::Dashboard>,
        replace: bool,
    ) {
        let Ok(mut state) = self.warm.lock() else {
            return;
        };
        if !replace
            && state
                .warm
                .as_ref()
                .is_some_and(|warm| warm.source != source)
        {
            return;
        }
        state.warm = Some(Warm {
            source: source.to_owned(),
            generation: generation.to_owned(),
            dashboard,
        });
    }

    /// Which variant is warm, for the D8 retention tests.
    #[cfg(test)]
    pub(crate) fn warm_variant(&self) -> Option<(String, String)> {
        let state = self.warm.lock().ok()?;
        state
            .warm
            .as_ref()
            .map(|warm| (warm.source.clone(), warm.generation.clone()))
    }

    #[cfg(test)]
    pub(crate) fn preparations(&self) -> usize {
        self.warm
            .lock()
            .map(|state| state.preparations)
            .unwrap_or(0)
    }

    /// The generation held for a source, or `stale` when none is.
    #[cfg(any(unix, test))]
    pub(crate) fn status(&self, source: &str) -> Result<serde_json::Value, Decline> {
        let held = self.held.lock().map_err(|_| Decline::Internal)?;
        let feed = held.get(source).ok_or(Decline::Stale)?;
        let declined = match &feed.prepared {
            Prepared::Held => None,
            Prepared::Dashboard(reason) => *reason,
            Prepared::Opens(r) => r.as_ref().err().copied(),
            Prepared::Antigravity(r) => r.as_ref().err().copied(),
            Prepared::Status(r) => r.as_ref().err().copied(),
        };
        Ok(json!({
            "source": source,
            "generation": feed.id,
            "facts": feed.has_facts(),
            "bytes": feed.data_len,
            "declined": declined.map(Decline::as_str),
        }))
    }

    /// Publish one event on the front door's stream (R4: `status-changed`, `scoreboard-changed`).
    pub(crate) fn publish_event(&self, event: serde_json::Value) {
        self.publish(event);
    }

    /// An NDJSON body that streams every event published after it opened.
    pub(crate) fn stream(&self) -> Body {
        let receiver = self.events.subscribe();
        let stream = futures_util::stream::unfold(receiver, |mut receiver| async move {
            let line = match receiver.recv().await {
                Ok(line) => line,
                Err(broadcast::error::RecvError::Lagged(missed)) => {
                    Bytes::from(format!("{{\"event\":\"lagged\",\"missed\":{missed}}}\n"))
                }
                Err(broadcast::error::RecvError::Closed) => return None,
            };
            Some((Ok::<Bytes, std::io::Error>(line), receiver))
        });
        Body::from_stream(stream)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feeds_accept_only_exact_envelopes_and_named_sources() {
        let feeds = Feeds::new();
        assert!(
            feeds
                .put("home", br#"{"generation":"g1","data":{"a":1},"facts":{}}"#)
                .is_ok()
        );
        assert_eq!(
            feeds.status("home").map(|v| v["generation"].clone()),
            Ok(json!("g1"))
        );
        assert_eq!(feeds.status("status"), Err(Decline::Stale));
        for (source, body, reason) in [
            (
                "Home",
                r#"{"generation":"g","data":1,"facts":null}"#,
                Decline::Unsupported,
            ),
            (
                "home/x",
                r#"{"generation":"g","data":1,"facts":null}"#,
                Decline::Unsupported,
            ),
            ("home", r#"{"generation":"g","data":1}"#, Decline::Shape),
            (
                "home",
                r#"{"generation":"g","data":1,"facts":null,"x":0}"#,
                Decline::Shape,
            ),
            (
                "home",
                r#"{"generation":"","data":1,"facts":null}"#,
                Decline::Shape,
            ),
            (
                "home",
                r#"{"generation":"a b","data":1,"facts":null}"#,
                Decline::Shape,
            ),
            ("home", r#"[1,2,3]"#, Decline::Shape),
        ] {
            assert_eq!(
                feeds.put(source, body.as_bytes()).err(),
                Some(reason),
                "{source} {body}"
            );
        }
        for i in 0..SOURCES - 1 {
            assert!(
                feeds
                    .put(
                        &format!("s{i}"),
                        br#"{"generation":"g","data":1,"facts":{}}"#
                    )
                    .is_ok()
            );
        }
        assert_eq!(
            feeds
                .put("one-too-many", br#"{"generation":"g","data":1,"facts":{}}"#)
                .err(),
            Some(Decline::Busy)
        );
    }

    #[test]
    fn pushed_scoreboard_facts_keep_only_generation_metadata_in_the_feed() {
        let feeds = Feeds::new();
        let put = |id: &str, value: u64| {
            feeds.put(
                "scoreboard-facts",
                json!({
                    "generation": id, "data": {}, "facts": {"sample": value}
                })
                .to_string()
                .as_bytes(),
            )
        };
        put("first", 1).expect("publish first");
        let head = feeds.latest("scoreboard-facts").expect("head");
        assert!(head.data_text().is_none() && head.facts_text().is_none());
        assert_eq!(
            feeds.scoreboard_facts("first").expect("first facts"),
            b"{\"sample\":1}"
        );
        assert!(matches!(put("first", 2), Err(Decline::Shape)));
        put("second", 2).expect("publish replacement");
        assert!(matches!(
            feeds.scoreboard_facts("first"),
            Err(Decline::Stale)
        ));
        assert_eq!(
            feeds.scoreboard_facts("second").expect("second facts"),
            b"{\"sample\":2}"
        );
    }

    fn held(feeds: &Feeds, source: &str) -> Option<String> {
        feeds
            .status(source)
            .ok()
            .and_then(|v| v["generation"].as_str().map(str::to_owned))
    }

    #[test]
    fn sources_without_facts_ask_for_none() {
        // Review L3: Opens and Antigravity generations never carry facts, so they publish no `facts-needed`.
        let feeds = Feeds::new();
        let mut events = feeds.events.subscribe();
        let with = |g: &str, data: &str| {
            format!(r#"{{"generation":"{g}","data":{data},"facts":null}}"#).into_bytes()
        };
        let put = |g: &str| with(g, "[]");
        assert!(feeds.put(HOME_OPENS, &put("1")).is_ok());
        assert!(feeds.put(HOME_ANTIGRAVITY, &put("1")).is_ok());
        assert!(
            events.try_recv().is_err(),
            "no event for a source without facts"
        );
        // A source that takes facts still asks for them (L1).
        assert!(feeds.put("home", &put("g1")).is_ok());
        let line = events
            .try_recv()
            .map(|b| String::from_utf8_lossy(&b).into_owned());
        assert!(line.is_ok_and(|l| l.contains("facts-needed")));
        // Each generation carries the digest of its own bytes.
        let a = feeds.current(HOME_OPENS, "1").map(|g| g.digest);
        assert!(feeds.put(HOME_OPENS, &with("2", r#"[["p",{}]]"#)).is_ok());
        let b = feeds.current(HOME_OPENS, "2").map(|g| g.digest);
        assert!(matches!((a, b), (Ok(a), Ok(b)) if a != b));
    }

    #[test]
    fn a_generation_keeps_its_payload_and_only_a_newer_one_replaces_it() {
        let feeds = Feeds::new();
        let opens = |g: &str, data: &str| {
            format!(r#"{{"generation":"{g}","data":{data},"facts":null}}"#).into_bytes()
        };
        // R1 (review L2 of L1): the payload is held and prepared, not just its size.
        assert!(
            feeds
                .put(HOME_OPENS, &opens("2", r#"[["p",{"state":"copying"}]]"#))
                .is_ok()
        );
        let g = feeds.current(HOME_OPENS, "2").expect("held");
        assert_eq!(g.data_text(), Some(r#"[["p",{"state":"copying"}]]"#));
        assert!(matches!(g.prepared, Prepared::Opens(Ok(_))));
        // Two pushes racing: generation 1 arrives after 2 and is not taken; the reply names 2.
        let late = feeds.put(HOME_OPENS, &opens("1", "[]")).expect("reply");
        assert_eq!(late["generation"], json!("2"));
        assert_eq!(held(&feeds, HOME_OPENS).as_deref(), Some("2"));
        assert_eq!(feeds.current(HOME_OPENS, "1").err(), Some(Decline::Stale));
        // The same generation again is idempotent; with other bytes it is refused (immutable).
        assert!(
            feeds
                .put(HOME_OPENS, &opens("2", r#"[["p",{"state":"copying"}]]"#))
                .is_ok()
        );
        assert_eq!(
            feeds.put(HOME_OPENS, &opens("2", "[]")).err(),
            Some(Decline::Shape)
        );
        assert!(feeds.put(HOME_OPENS, &opens("3", "[]")).is_ok());
        assert_eq!(held(&feeds, HOME_OPENS).as_deref(), Some("3"));
        assert_eq!(feeds.current(HOME_OPENS, "2").err(), Some(Decline::Stale));
        // Home sources need numeric generations and known names; a prepared decline is held and reported.
        assert_eq!(
            feeds.put(HOME_OPENS, &opens("g4", "[]")).err(),
            Some(Decline::Shape)
        );
        assert_eq!(
            feeds.put("home-dashboard-linux-0", &opens("1", "{}")).err(),
            Some(Decline::Shape)
        );
        assert!(feeds.put(HOME_ANTIGRAVITY, &opens("1", "null")).is_ok());
        assert_eq!(
            feeds
                .status(HOME_ANTIGRAVITY)
                .map(|v| v["declined"].clone()),
            Ok(json!("shape"))
        );
        assert_eq!(
            feeds.current("home-dashboard-mac-0", "1").err(),
            Some(Decline::Stale)
        );
    }

    /// A failed multi-source commit changes nothing: an entry that would have committed
    /// first stays at its old generation when a later entry is refused (flicker-T1's
    /// commit_generations rollback coverage). A commit that inserted entries before
    /// checking every one of them fails this test.
    #[test]
    #[allow(clippy::unwrap_used)]
    fn a_failed_commit_leaves_every_source_unchanged() {
        let feeds = Feeds::new();
        assert!(
            feeds
                .put(
                    "status-reports",
                    br#"{"generation":"1","data":{"reports":{}},"facts":{}}"#
                )
                .is_ok()
        );
        assert!(
            feeds
                .put(
                    "status-quota",
                    br#"{"generation":"1","data":{"quota":{}},"facts":{}}"#
                )
                .is_ok()
        );
        let newer_reports = feeds
            .prepare_generation(
                "status-reports",
                br#"{"generation":"2","data":{"reports":{"a":1}},"facts":{}}"#,
            )
            .unwrap();
        // The same generation id with other bytes: a generation is immutable, so this is refused.
        let colliding_quota = feeds
            .prepare_generation(
                "status-quota",
                br#"{"generation":"1","data":{"quota":{"b":2}},"facts":{}}"#,
            )
            .unwrap();
        assert_eq!(
            feeds
                .commit_generations(&[
                    ("status-reports", newer_reports),
                    ("status-quota", colliding_quota)
                ])
                .err(),
            Some(Decline::Shape)
        );
        assert_eq!(
            held(&feeds, "status-reports").as_deref(),
            Some("1"),
            "the first entry must not commit when a later entry is refused"
        );
        assert_eq!(held(&feeds, "status-quota").as_deref(), Some("1"));
        // A prepared Status generation retains no raw text (MEM5 Lane C): its identity
        // is the bytes' hash, and the hash proves the held bytes.
        let held_quota = feeds.latest("status-quota").unwrap();
        assert!(held_quota.data_text().is_none());
        assert_eq!(held_quota.data_hash, hash_bytes(br#"{"quota":{}}"#));
        assert_eq!(held_quota.data_len, r#"{"quota":{}}"#.len());
    }

    /// A commit that would pass the source cap refuses as a whole: neither a brand-new
    /// source nor a newer generation of an existing one slips in (flicker-T1).
    #[test]
    #[allow(clippy::unwrap_used)]
    fn a_commit_over_the_source_cap_refuses_without_partial_inserts() {
        let feeds = Feeds::new();
        for i in 0..SOURCES {
            assert!(
                feeds
                    .put(
                        &format!("s{i}"),
                        br#"{"generation":"1","data":{},"facts":{}}"#
                    )
                    .is_ok()
            );
        }
        let newer_s0 = feeds
            .prepare_generation("s0", br#"{"generation":"2","data":{},"facts":{}}"#)
            .unwrap();
        let extra = feeds
            .prepare_generation("extra-a", br#"{"generation":"1","data":{},"facts":{}}"#)
            .unwrap();
        assert_eq!(
            feeds
                .commit_generations(&[("s0", newer_s0), ("extra-a", extra)])
                .err(),
            Some(Decline::Busy)
        );
        assert_eq!(held(&feeds, "s0").as_deref(), Some("1"));
        assert_eq!(feeds.status("extra-a").err(), Some(Decline::Stale));
    }

    /// One D8 dashboard variant: its push body, and the exact data/facts bytes it carries.
    fn home_dashboard(generation: &str, account: &str) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let data = json!({
            "schemaVersion": 1,
            "updatedAt": "",
            "accounts": [{"id": account, "platform": "mac", "windows": []}],
        });
        let facts = json!({"order": {}, "epochs": {}});
        let body = aac_views::js_json::write(&json!({
            "generation": generation,
            "data": data,
            "facts": facts,
        }));
        (
            body,
            aac_views::js_json::write(&data),
            aac_views::js_json::write(&facts),
        )
    }

    fn publish_four(feeds: &Feeds) -> Vec<(&'static str, Vec<u8>, Vec<u8>)> {
        let mut held = Vec::new();
        for (i, rest) in ["mac-0", "mac-1", "windows-0", "windows-1"]
            .into_iter()
            .enumerate()
        {
            let (body, data, facts) = home_dashboard("1", &format!("account-{i}"));
            let source = format!("home-dashboard-{rest}");
            feeds.put_dashboard(&source, &body).expect("dashboard");
            held.push((rest, data, facts));
        }
        held
    }

    /// D8 option A: publishing every variant keeps exactly one prepared dashboard. The first
    /// published variant (the front door's Mac/plain default) is warm; the rest hold their bytes
    /// compressed and no prepared dashboard.
    #[test]
    fn only_one_dashboard_variant_is_prepared() {
        let feeds = Feeds::new();
        publish_four(&feeds);
        assert_eq!(
            feeds.warm_variant().map(|(source, _)| source),
            Some("home-dashboard-mac-0".to_owned())
        );
        assert_eq!(
            feeds.preparations(),
            0,
            "publishing prepares, a read does not"
        );
        for rest in ["mac-1", "windows-0", "windows-1"] {
            let source = format!("home-dashboard-{rest}");
            let held = feeds.latest(&source).expect("held");
            assert!(matches!(held.prepared, Prepared::Dashboard(None)));
            assert!(held.cold.is_some(), "{source} keeps its bytes compressed");
            assert!(held.data_text().is_none(), "{source} keeps no raw copy");
            assert!(held.facts_payload_text().is_some());
        }
    }

    /// A switch prepares the requested variant from its bytes and answers that variant's own
    /// answer: the previous warm variant goes cold and never answers for another one.
    #[test]
    fn a_switch_prepares_and_answers_the_right_bytes() {
        let feeds = Feeds::new();
        let held = publish_four(&feeds);
        let now = 0;
        let updated = "2026-01-01T00:00:00.000Z";
        let expected = |index: usize| {
            fed::prepare_dashboard(&held[index].1, &held[index].2)
                .expect("fixture prepares")
                .render(updated, now)
        };
        let first = feeds.dashboard("home-dashboard-mac-0", "1").expect("warm");
        assert_eq!(first.render(updated, now), expected(0));
        // A cold variant prepares from its own bytes; the previous one goes cold.
        let switched = feeds
            .dashboard("home-dashboard-windows-1", "1")
            .expect("cold variant prepares");
        assert_eq!(switched.render(updated, now), expected(3));
        assert_ne!(switched.render(updated, now), expected(0));
        assert_eq!(
            feeds.warm_variant().map(|(source, _)| source),
            Some("home-dashboard-windows-1".to_owned())
        );
        // Switching back is a second preparation, and still the first variant's bytes.
        let again = feeds.dashboard("home-dashboard-mac-0", "1").expect("back");
        assert_eq!(again.render(updated, now), expected(0));
        // The first read was warm from publication; the switch and the switch back each prepared.
        assert_eq!(feeds.preparations(), 2);
    }

    /// A cold dashboard keeps only its compressed bytes: the buffer is shrunk to the packed
    /// length, so a large dashboard does not retain a `compress_bound`-sized capacity.
    #[test]
    fn a_cold_dashboard_keeps_only_its_compressed_bytes() {
        let feeds = Feeds::new();
        let (body, _, _) = home_dashboard("1", "account-warm");
        feeds
            .put_dashboard("home-dashboard-mac-0", &body)
            .expect("warm dashboard");
        let note = "a".repeat(256 * 1024);
        let data = json!({
            "schemaVersion": 1,
            "updatedAt": "",
            "accounts": [{"id": "account-cold", "windows": [], "note": note}],
        });
        let facts = json!({"order": {}, "epochs": {}});
        let body = aac_views::js_json::write(&json!({
            "generation": "1",
            "data": data,
            "facts": facts,
        }));
        feeds
            .put_dashboard("home-dashboard-mac-1", &body)
            .expect("cold dashboard");
        let held = feeds.latest("home-dashboard-mac-1").expect("held");
        let cold = held.cold.as_ref().expect("cold payload");
        assert!(cold.data_len > 256 * 1024);
        assert!(cold.data.len() < 4096, "{}", cold.data.len());
        assert!(
            cold.data.capacity() < 4096,
            "capacity {} keeps a bound-sized buffer",
            cold.data.capacity()
        );
    }

    /// A cold dashboard is validated on its first read: one that cannot prepare answers its own
    /// reason and never another variant's prepared body. The warm variant is left alone.
    #[test]
    fn a_cold_dashboard_that_cannot_prepare_declines_with_its_reason() {
        let feeds = Feeds::new();
        let (body, _, _) = home_dashboard("1", "account-warm");
        feeds
            .put_dashboard("home-dashboard-mac-0", &body)
            .expect("warm dashboard");
        // The same dashboard with a window whose `resetAt` has no epoch fact in `epochs`.
        let data = json!({
            "schemaVersion": 1,
            "updatedAt": "",
            "accounts": [{
                "id": "account-cold",
                "windows": [{"key": "five_hour", "resetAt": "2026-12-01T00:00:00.000Z"}],
            }],
        });
        let facts = json!({"order": {}, "epochs": {}});
        let body = aac_views::js_json::write(&json!({
            "generation": "1",
            "data": data,
            "facts": facts,
        }));
        feeds
            .put_dashboard("home-dashboard-mac-1", &body)
            .expect("a cold publication is accepted and validated on its first read");
        assert_eq!(
            feeds.dashboard("home-dashboard-mac-1", "1").err(),
            Some(Decline::Locale)
        );
        assert_eq!(
            feeds.warm_variant().map(|(source, _)| source),
            Some("home-dashboard-mac-0".to_owned()),
            "a failed preparation never replaces the warm variant"
        );
        assert!(feeds.dashboard("home-dashboard-mac-0", "1").is_ok());
    }

    /// Concurrent first reads of one cold variant prepare it once; every answer is its bytes.
    #[test]
    fn concurrent_first_requests_prepare_once() {
        use std::sync::Barrier;
        let feeds = Feeds::new();
        publish_four(&feeds);
        let barrier = std::sync::Arc::new(Barrier::new(8));
        let workers: Vec<_> = (0..8)
            .map(|_| {
                let feeds = feeds.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    feeds
                        .dashboard("home-dashboard-windows-1", "1")
                        .map(|dashboard| dashboard.render("2026-01-01T00:00:00.000Z", 0))
                })
            })
            .collect();
        let answers: Vec<_> = workers
            .into_iter()
            .map(|worker| worker.join().expect("thread").expect("dashboard"))
            .collect();
        assert!(answers.windows(2).all(|pair| pair[0] == pair[1]));
        assert_eq!(feeds.preparations(), 1);
    }
}
