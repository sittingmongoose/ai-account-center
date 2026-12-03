use crate::compress::{MIN_COMPRESS_BYTES, SpliceGzip};
use crate::status_compose::CompactFedTrace;
use crate::view_reply::EncodedView;
use aac_status::read_status::FedTrace;
use axum::body::Bytes;
use std::collections::VecDeque;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub(crate) enum StatusTrace {
    External(FedTrace),
    Compact(CompactFedTrace),
}

impl StatusTrace {
    pub(crate) fn keep(&self) -> bool {
        match self {
            Self::External(trace) => trace.keep(),
            Self::Compact(trace) => trace.keep(),
        }
    }

    pub(crate) fn matches(&self, now: i64) -> bool {
        match self {
            Self::External(trace) => trace.matches(now),
            Self::Compact(trace) => trace.matches(now),
        }
    }
}

impl From<FedTrace> for StatusTrace {
    fn from(trace: FedTrace) -> Self {
        Self::External(trace)
    }
}

impl From<CompactFedTrace> for StatusTrace {
    fn from(trace: CompactFedTrace) -> Self {
        Self::Compact(trace)
    }
}

pub(crate) const GENERATIONS: usize = 2;
pub(crate) const SLOTS: usize = 2;

pub(crate) const ISO_LEN: usize = 24;

pub(crate) enum CachedStatusBody {
    Splice(SpliceGzip),
    Plain { bytes: Bytes, at: usize },
}

impl CachedStatusBody {
    pub(crate) fn from_raw_and_keep(raw: Vec<u8>, at: usize) -> (Self, Bytes) {
        let raw_bytes = Bytes::from(raw);
        if raw_bytes.len() >= MIN_COMPRESS_BYTES
            && let Some(splice) = SpliceGzip::build(&raw_bytes, at, at + ISO_LEN)
            && splice.stored_len() < raw_bytes.len()
        {
            return (Self::Splice(splice), raw_bytes);
        }
        (
            Self::Plain {
                bytes: raw_bytes.clone(),
                at,
            },
            raw_bytes,
        )
    }

    pub(crate) fn render_encoded(
        &self,
        iso: &str,
        accept_gzip: bool,
        etag: String,
    ) -> Option<EncodedView> {
        if iso.len() != ISO_LEN {
            return None;
        }
        match self {
            Self::Splice(splice) => {
                let raw_len = splice.raw_len(ISO_LEN);
                if accept_gzip {
                    let bytes = splice.render_gzip(iso.as_bytes());
                    Some(EncodedView::Payload {
                        bytes,
                        raw_len,
                        gzip: true,
                        etag,
                    })
                } else {
                    let bytes = splice.render_raw(iso.as_bytes()).ok()?;
                    Some(EncodedView::Payload {
                        bytes,
                        raw_len,
                        gzip: false,
                        etag,
                    })
                }
            }
            Self::Plain { bytes, at } => {
                let filled = fill(bytes, *at, iso)?;
                let raw_len = filled.len();
                Some(EncodedView::Payload {
                    bytes: Bytes::from(filled),
                    raw_len,
                    gzip: false,
                    etag,
                })
            }
        }
    }

    pub(crate) fn render_raw(&self, iso: &str) -> Option<Vec<u8>> {
        if iso.len() != ISO_LEN {
            return None;
        }
        match self {
            Self::Splice(splice) => splice.render_raw(iso.as_bytes()).ok().map(|b| b.to_vec()),
            Self::Plain { bytes, at } => fill(bytes, *at, iso),
        }
    }
}

struct Slot {
    clock: String,
    day: String,
    trace: StatusTrace,
    body: Arc<CachedStatusBody>,
    etag: String,
}

struct Set {
    ids: [String; 6],
    slots: VecDeque<Slot>,
}

#[derive(Default)]
pub(crate) struct Cache {
    sets: VecDeque<Set>,
}

static CACHE: std::sync::Mutex<Cache> = std::sync::Mutex::new(Cache {
    sets: VecDeque::new(),
});

pub(crate) fn hit(ids: &[String; 6], clock: &str, day: &str, now: i64) -> Option<Hit> {
    CACHE.lock().ok()?.lookup(ids, clock, day, now)
}

#[cfg(test)]
pub(crate) struct Kept {
    pub(crate) ids: [String; 6],
    pub(crate) clock: String,
    pub(crate) day: String,
    pub(crate) trace: FedTrace,
    pub(crate) bytes: Vec<u8>,
    pub(crate) etag: String,
    pub(crate) at: usize,
}

pub(crate) fn remember_body(
    ids: [String; 6],
    clock: String,
    day: String,
    trace: StatusTrace,
    body: Arc<CachedStatusBody>,
    etag: String,
) {
    if !trace.keep() {
        return;
    }
    if let Ok(mut cache) = CACHE.lock() {
        cache.store_body(ids, clock, day, trace, body, etag);
    }
}

pub(crate) struct Hit {
    pub body: Arc<CachedStatusBody>,
    pub etag: String,
}

impl Cache {
    pub(crate) fn lookup(
        &mut self,
        ids: &[String; 6],
        clock: &str,
        day: &str,
        now: i64,
    ) -> Option<Hit> {
        let at = self.sets.iter().position(|set| &set.ids == ids)?;
        let set = self.sets.remove(at)?;
        let found = set.slots.iter().rev().find(|slot| {
            slot.clock == clock && slot.day == day && slot.trace.keep() && slot.trace.matches(now)
        });
        let hit = found.map(|slot| Hit {
            body: slot.body.clone(),
            etag: slot.etag.clone(),
        });
        self.sets.push_back(set);
        hit
    }

    #[cfg(test)]
    fn store(&mut self, kept: Kept) {
        let Kept {
            ids,
            clock,
            day,
            trace,
            bytes,
            etag,
            at,
        } = kept;
        if !trace.keep() || at + ISO_LEN > bytes.len() {
            return;
        }
        let (body, _) = CachedStatusBody::from_raw_and_keep(bytes, at);
        self.store_body(
            ids,
            clock,
            day,
            StatusTrace::from(trace),
            Arc::new(body),
            etag,
        );
    }

    fn store_body(
        &mut self,
        ids: [String; 6],
        clock: String,
        day: String,
        trace: StatusTrace,
        body: Arc<CachedStatusBody>,
        etag: String,
    ) {
        if !trace.keep() {
            return;
        }
        let slot = Slot {
            clock,
            day,
            trace,
            body,
            etag,
        };
        if let Some(pos) = self.sets.iter().position(|set| set.ids == ids) {
            let mut set = self.sets.remove(pos).expect("the set was just found");
            if let Some(old) = set
                .slots
                .iter()
                .position(|kept| kept.clock == slot.clock && kept.day == slot.day)
            {
                set.slots.remove(old);
            }
            if set.slots.len() >= SLOTS {
                set.slots.pop_front();
            }
            set.slots.push_back(slot);
            self.sets.push_back(set);
            return;
        }
        if self.sets.len() >= GENERATIONS {
            self.sets.pop_front();
        }
        let mut slots = VecDeque::new();
        slots.push_back(slot);
        self.sets.push_back(Set { ids, slots });
    }
}

pub(crate) fn generated_at(bytes: &[u8], iso: &str) -> Option<usize> {
    if iso.len() != ISO_LEN {
        return None;
    }
    let needle = format!("\"generatedAt\":\"{iso}\"");
    let pos = memmem(bytes, needle.as_bytes())?;
    let at = pos + "\"generatedAt\":\"".len();
    (bytes.get(at + ISO_LEN) == Some(&b'"') && &bytes[at..at + ISO_LEN] == iso.as_bytes())
        .then_some(at)
}

pub(crate) fn fill(bytes: &[u8], at: usize, iso: &str) -> Option<Vec<u8>> {
    if iso.len() != ISO_LEN || at + ISO_LEN > bytes.len() {
        return None;
    }
    let mut out = bytes.to_vec();
    out[at..at + ISO_LEN].copy_from_slice(iso.as_bytes());
    Some(out)
}

fn memmem(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(n: u8) -> [String; 6] {
        std::array::from_fn(|i| format!("{n}-{i}"))
    }

    fn bytes(mark: &str) -> Vec<u8> {
        format!(r#"{{"version":1,"generatedAt":"2026-11-14T12:00:00.500Z","mark":"{mark}"}}"#)
            .into_bytes()
    }

    fn put(
        cache: &mut Cache,
        ids: [String; 6],
        clock: &str,
        trace: FedTrace,
        raw: Vec<u8>,
        etag: &str,
        at: usize,
    ) {
        cache.store(Kept {
            ids,
            clock: clock.to_owned(),
            day: "Nov 14".to_owned(),
            trace,
            bytes: raw,
            etag: etag.to_owned(),
            at,
        });
    }

    #[test]
    fn a_kept_view_is_served_only_for_its_own_generations_and_thresholds() {
        let mut cache = Cache::default();
        let iso = "2026-11-14T12:00:00.500Z";
        let first = bytes("one");
        let at = generated_at(&first, iso).expect("generatedAt");
        put(
            &mut cache,
            ids(1),
            "12:00 PM",
            FedTrace::after(1_000, 0, 500),
            first.clone(),
            "etag-one",
            at,
        );
        put(
            &mut cache,
            ids(2),
            "12:00 PM",
            FedTrace::stable(),
            bytes("two"),
            "etag-two",
            at,
        );
        assert!(cache.lookup(&ids(3), "12:00 PM", "Nov 14", 1_000).is_none());
        let other = cache
            .lookup(&ids(2), "12:00 PM", "Nov 14", 1_000)
            .expect("two");
        assert_eq!(other.etag, "etag-two");
        let other_raw = other.body.render_raw(iso).expect("two raw");
        assert!(other_raw.windows(3).any(|w| w == b"two"));
        assert_ne!(other.etag, "etag-one");
        assert!(cache.lookup(&ids(1), "12:00 PM", "Nov 14", 500).is_none());
        let hit = cache
            .lookup(&ids(1), "12:00 PM", "Nov 14", 1_000)
            .expect("one");
        assert_eq!(hit.etag, "etag-one");
        assert_eq!(
            hit.body.render_raw(iso).expect("one raw").as_slice(),
            first.as_slice()
        );
        assert!(cache.lookup(&ids(1), "12:01 PM", "Nov 14", 1_000).is_none());
    }

    #[test]
    fn generated_at_is_the_only_bytes_a_hit_rewrites() {
        let raw = bytes("one");
        let iso = "2026-11-14T12:00:00.500Z";
        let at = generated_at(&raw, iso).expect("offset");
        let next = "2026-11-14T12:00:00.501Z";
        let filled = fill(&raw, at, next).expect("filled");
        assert!(filled.windows(next.len()).any(|w| w == next.as_bytes()));
        assert!(!filled.windows(iso.len()).any(|w| w == iso.as_bytes()));
        assert!(filled.windows(3).any(|w| w == b"one"));
        assert!(fill(&raw, at, "short").is_none());
        assert!(generated_at(&raw, "2026-11-14T12:00:00.999Z").is_none());
    }

    #[test]
    fn large_status_body_splices_generated_at_in_gzip_and_raw() {
        let iso = "2026-11-14T12:00:00.500Z";
        let next = "2026-11-14T12:00:04.123Z";
        let pad = "a".repeat(8192);
        let raw = format!(r#"{{"version":1,"generatedAt":"{iso}","pad":"{pad}"}}"#).into_bytes();
        let at = generated_at(&raw, iso).expect("offset");
        let (body, _) = CachedStatusBody::from_raw_and_keep(raw.clone(), at);
        assert!(matches!(body, CachedStatusBody::Splice(_)));
        let expected = fill(&raw, at, next).expect("expected");
        let EncodedView::Payload {
            bytes: gz,
            raw_len,
            gzip,
            ..
        } = body
            .render_encoded(next, true, "W/\"tag\"".into())
            .expect("gzip render")
        else {
            panic!("expected payload");
        };
        assert!(gzip);
        assert_eq!(raw_len, expected.len());
        assert!(gz.len() < expected.len());
        let inflated = crate::compress::gzip_decompress(&gz, raw_len).expect("gunzip");
        assert_eq!(inflated.as_ref(), expected.as_slice());
        assert_eq!(body.render_raw(next).expect("raw render"), expected);
    }

    #[test]
    fn a_generation_keeps_at_most_its_slots_and_the_cache_at_most_its_generations() {
        let mut cache = Cache::default();
        let raw = bytes("x");
        let at = generated_at(&raw, "2026-11-14T12:00:00.500Z").expect("offset");
        for n in 0..GENERATIONS + 3 {
            put(
                &mut cache,
                ids(n as u8),
                "12:00 PM",
                FedTrace::stable(),
                raw.clone(),
                &format!("e{n}"),
                at,
            );
        }
        assert!(cache.sets.len() <= GENERATIONS);
        assert!(cache.lookup(&ids(0), "12:00 PM", "Nov 14", 1).is_none());
        assert!(
            cache
                .lookup(&ids((GENERATIONS + 2) as u8), "12:00 PM", "Nov 14", 1)
                .is_some()
        );
        for minute in 0..=SLOTS {
            put(
                &mut cache,
                ids(GENERATIONS as u8 + 2),
                &format!("12:0{minute} PM"),
                FedTrace::stable(),
                raw.clone(),
                &format!("m{minute}"),
                at,
            );
        }
        let set = cache
            .sets
            .iter()
            .find(|set| set.ids == ids(GENERATIONS as u8 + 2))
            .expect("the set");
        assert!(set.slots.len() <= SLOTS);
        assert!(
            cache
                .lookup(&ids(GENERATIONS as u8 + 2), "12:00 PM", "Nov 14", 1)
                .is_none(),
            "the oldest clock words went"
        );
        assert!(
            cache
                .lookup(
                    &ids(GENERATIONS as u8 + 2),
                    &format!("12:0{SLOTS} PM"),
                    "Nov 14",
                    1
                )
                .is_some()
        );
    }
}
