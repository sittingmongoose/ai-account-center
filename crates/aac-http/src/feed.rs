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

const SOURCES: usize = 16;
const SCOREBOARD_FACTS: &str = "scoreboard-facts";
pub(crate) const HOME_DASHBOARD: &str = "home-dashboard-";
pub(crate) const HOME_OPENS: &str = "home-opens";
pub(crate) const HOME_ANTIGRAVITY: &str = "home-antigravity";

#[derive(Debug)]
pub(crate) enum Prepared {
    Held,
    Dashboard(Option<Decline>),
    Opens(Result<fed::Opens, Decline>),
    Antigravity(Result<serde_json::Value, Decline>),
    Status(Result<crate::status_fed::Part, Decline>),
}

#[derive(Debug)]
pub(crate) struct Generation {
    pub(crate) id: String,
    pub(crate) data: Option<Box<RawValue>>,
    pub(crate) facts: Option<Box<RawValue>>,
    pub(crate) prepared: Prepared,
    pub(crate) cold: Option<Cold>,
    pub(crate) digest: [u8; 32],
    pub(crate) data_len: usize,
    pub(crate) facts_present: bool,
    pub(crate) data_hash: [u8; 32],
    pub(crate) facts_hash: [u8; 32],
}

impl Generation {
    fn has_facts(&self) -> bool {
        self.facts_present
    }

    pub(crate) fn data_text(&self) -> Option<&str> {
        self.data.as_ref().map(|raw| raw.get())
    }

    pub(crate) fn facts_text(&self) -> Option<&str> {
        self.facts.as_ref().map(|raw| raw.get())
    }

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

#[derive(Debug)]
pub(crate) struct Cold {
    data: Vec<u8>,
    facts: Vec<u8>,
    data_len: usize,
    facts_len: usize,
}

#[derive(Debug)]
struct Warm {
    source: String,
    generation: String,
    dashboard: Arc<fed::Dashboard>,
}

#[derive(Default)]
struct WarmState {
    warm: Option<Warm>,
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

fn retain_raw(prepared: &Prepared) -> bool {
    !matches!(prepared, Prepared::Status(Ok(_)))
}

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

#[derive(Clone)]
pub(crate) struct Feeds {
    held: Arc<Mutex<HashMap<String, Arc<Generation>>>>,
    scoreboard: Arc<OnceLock<Scratch>>,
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

fn number(generation: &str) -> Option<u64> {
    (generation == "0" || !generation.starts_with('0'))
        .then(|| generation.parse().ok())
        .flatten()
}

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
        let _ = self.events.send(Bytes::from(line));
    }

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
            _ => true,
        })
    }

    pub(crate) fn put(&self, source: &str, body: &[u8]) -> Result<serde_json::Value, Decline> {
        Ok(self.put_captured(source, body)?.0)
    }

    pub(crate) fn put_captured(
        &self,
        source: &str,
        body: &[u8],
    ) -> Result<(serde_json::Value, Arc<Generation>), Decline> {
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
        Ok(self.put_decoded(source, put, true)?.0)
    }

    fn put_decoded(
        &self,
        source: &str,
        put: Put,
        require_prepared: bool,
    ) -> Result<(serde_json::Value, Arc<Generation>), Decline> {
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
                return Ok((
                    json!({"source": source, "generation": current.id, "facts": current.has_facts()}),
                    Arc::clone(current),
                ));
            }
        }
        let mut candidate = None;
        let prepared = if source.starts_with(HOME_DASHBOARD) {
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
                let inserted = Arc::clone(&generation);
                drop(held);
                if let Some(dashboard) = candidate {
                    self.warm_dashboard(source, &generation.id, dashboard, !require_prepared);
                }
                (
                    json!({"source": source, "generation": generation.id, "facts": facts}),
                    inserted,
                )
            } else {
                let current = held.get(source).ok_or(Decline::Internal)?;
                return Ok((
                    json!({"source": source, "generation": current.id, "facts": current.has_facts()}),
                    Arc::clone(current),
                ));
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

    pub(crate) fn dashboard_of(
        &self,
        source: &str,
        held: &Generation,
        keep_warm: bool,
    ) -> Result<Arc<fed::Dashboard>, Decline> {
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
        let data = held.payload_text().ok_or(Decline::Internal)?;
        let facts = held.facts_payload_text().ok_or(Decline::Internal)?;
        let dashboard = Arc::new(fed::prepare_dashboard(data.as_bytes(), facts.as_bytes())?);
        #[cfg(test)]
        {
            state.preparations += 1;
        }
        if keep_warm && self.current(source, &held.id).is_ok() {
            state.warm = Some(Warm {
                source: source.to_owned(),
                generation: held.id.clone(),
                dashboard: Arc::clone(&dashboard),
            });
        }
        Ok(dashboard)
    }

    fn warm_wants(&self, source: &str) -> bool {
        self.warm
            .lock()
            .map(|state| state.warm.as_ref().is_none_or(|warm| warm.source == source))
            .unwrap_or(false)
    }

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

    pub(crate) fn publish_event(&self, event: serde_json::Value) {
        self.publish(event);
    }

    #[cfg(test)]
    pub(crate) fn test_events(&self) -> broadcast::Receiver<Bytes> {
        self.events.subscribe()
    }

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

    fn read_dashboard(
        feeds: &Feeds,
        source: &str,
        keep_warm: bool,
    ) -> Result<Arc<fed::Dashboard>, Decline> {
        let held = feeds.latest(source)?;
        feeds.dashboard_of(source, &held, keep_warm)
    }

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
        assert!(feeds.put("home", &put("g1")).is_ok());
        let line = events
            .try_recv()
            .map(|b| String::from_utf8_lossy(&b).into_owned());
        assert!(line.is_ok_and(|l| l.contains("facts-needed")));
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
        assert!(
            feeds
                .put(HOME_OPENS, &opens("2", r#"[["p",{"state":"copying"}]]"#))
                .is_ok()
        );
        let g = feeds.current(HOME_OPENS, "2").expect("held");
        assert_eq!(g.data_text(), Some(r#"[["p",{"state":"copying"}]]"#));
        assert!(matches!(g.prepared, Prepared::Opens(Ok(_))));
        let late = feeds.put(HOME_OPENS, &opens("1", "[]")).expect("reply");
        assert_eq!(late["generation"], json!("2"));
        assert_eq!(held(&feeds, HOME_OPENS).as_deref(), Some("2"));
        assert_eq!(feeds.current(HOME_OPENS, "1").err(), Some(Decline::Stale));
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
        let held_quota = feeds.latest("status-quota").unwrap();
        assert!(held_quota.data_text().is_none());
        assert_eq!(held_quota.data_hash, hash_bytes(br#"{"quota":{}}"#));
        assert_eq!(held_quota.data_len, r#"{"quota":{}}"#.len());
    }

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
        let first = read_dashboard(&feeds, "home-dashboard-mac-0", true).expect("warm");
        assert_eq!(first.render(updated, now), expected(0));
        let switched = read_dashboard(&feeds, "home-dashboard-windows-1", true)
            .expect("cold variant prepares");
        assert_eq!(switched.render(updated, now), expected(3));
        assert_ne!(switched.render(updated, now), expected(0));
        assert_eq!(
            feeds.warm_variant().map(|(source, _)| source),
            Some("home-dashboard-windows-1".to_owned())
        );
        let again = read_dashboard(&feeds, "home-dashboard-mac-0", true).expect("back");
        assert_eq!(again.render(updated, now), expected(0));
        assert_eq!(feeds.preparations(), 2);
    }

    #[test]
    fn a_read_that_holds_a_generation_answers_it_after_a_newer_publish() {
        let feeds = Feeds::new();
        let source = "home-dashboard-mac-0";
        let (first, data, facts) = home_dashboard("1", "account-first");
        feeds.put_dashboard(source, &first).expect("first publish");
        let taken = feeds.latest(source).expect("the read takes one generation");
        let (second, newer_data, newer_facts) = home_dashboard("2", "account-second");
        feeds.put_dashboard(source, &second).expect("newer publish");
        let expected = |data: &[u8], facts: &[u8]| {
            fed::prepare_dashboard(data, facts)
                .expect("fixture prepares")
                .render("2026-01-01T00:00:00.000Z", 0)
        };
        for read in [
            crate::account_usage::prepared_batch(&feeds, source, &taken),
            crate::account_usage::prepared(&feeds, source, &taken),
        ] {
            assert_eq!(
                read.expect("the held generation still answers")
                    .render("2026-01-01T00:00:00.000Z", 0),
                expected(&data, &facts)
            );
        }
        assert_eq!(
            feeds.warm_variant(),
            Some((source.to_owned(), "2".to_owned())),
            "a read of the older generation leaves the newest one warm"
        );
        let newest = feeds.latest(source).expect("newest");
        assert_eq!(
            crate::account_usage::prepared_batch(&feeds, source, &newest)
                .expect("the newest generation answers")
                .render("2026-01-01T00:00:00.000Z", 0),
            expected(&newer_data, &newer_facts)
        );
    }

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

    #[test]
    fn a_cold_dashboard_that_cannot_prepare_declines_with_its_reason() {
        let feeds = Feeds::new();
        let (body, _, _) = home_dashboard("1", "account-warm");
        feeds
            .put_dashboard("home-dashboard-mac-0", &body)
            .expect("warm dashboard");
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
            read_dashboard(&feeds, "home-dashboard-mac-1", true).err(),
            Some(Decline::Locale)
        );
        assert_eq!(
            feeds.warm_variant().map(|(source, _)| source),
            Some("home-dashboard-mac-0".to_owned()),
            "a failed preparation never replaces the warm variant"
        );
        assert!(read_dashboard(&feeds, "home-dashboard-mac-0", true).is_ok());
    }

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
                    read_dashboard(&feeds, "home-dashboard-windows-1", true)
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

    #[test]
    fn ten_unchanged_captures_after_another_platform_prepare_once() {
        use crate::home_producer::{HomeProducer, Inputs};
        let feeds = Feeds::new();
        let producer = HomeProducer::default();
        let mac = Inputs {
            platform: "mac".into(),
            secure: false,
            dashboard: json!({"schemaVersion": 1, "updatedAt": "x", "accounts": []}),
            opens: json!([]),
            antigravity: json!({"schemaVersion": 1, "hostId": "ubuntu", "profiles": []}),
        };
        let windows = Inputs {
            platform: "windows".into(),
            ..mac.clone()
        };
        producer.capture(&feeds, &mac).expect("mac");
        producer.capture(&feeds, &windows).expect("windows");
        let before = feeds.preparations();
        for _ in 0..10 {
            producer.capture(&feeds, &mac).expect("mac");
        }
        assert_eq!(feeds.preparations() - before, 1);
    }
}
