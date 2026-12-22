#![cfg(test)]
use super::{
    AGENT_REPLY_CAP, GROK_FORK, GROK_GRANDCHILD, GROK_OTHER, GROK_PARENT, GROK_TAIL_ROOT,
    grok_input, grok_parts, grok_pass_with, grok_session, grok_settle, grok_source,
    grok_stamped_hours, grok_store, grok_turn, land_calls,
};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

const HOUR: i64 = 3_600_000;
const MINUTE: i64 = 60_000;

#[derive(Debug)]
struct Reading {
    input: u64,
    checkpoint: u64,
    state: String,
    message_cursors: Vec<(u64, bool)>,
}

impl Reading {
    fn recorded(&self) -> (u64, u64) {
        (self.input, self.checkpoint)
    }

    fn complete(&self) -> bool {
        matches!(self.state.as_str(), "ok" | "no_usage")
    }

    fn assert_exact(&self, total: u64) {
        assert_eq!(self.recorded(), (total, total), "{self:?}");
        assert_eq!(self.state, if total == 0 { "no_usage" } else { "ok" });
    }

    fn assert_bounded(&self, most: u64) {
        assert!(
            self.input <= most && self.checkpoint <= most,
            "distinct total {most}, {self:?}"
        );
    }
}

fn read(home: &Path, at: i64, cap: Option<usize>, messages: bool) -> Reading {
    read_with_inventory(home, at, cap, messages, false).0
}

fn read_with_inventory(
    home: &Path,
    at: i64,
    cap: Option<usize>,
    messages: bool,
    inventory: bool,
) -> (Reading, HashSet<String>) {
    let store = grok_store(home);
    let activity = grok_pass_with(&store, home, at, &["grok"], cap, messages);
    let parts = grok_parts(&store);
    let checkpoint = parts
        .iter()
        .filter_map(|(_, part)| part["rows"].as_array())
        .flatten()
        .map(|row| row["i"].as_u64().unwrap_or(0))
        .sum();
    let reading = Reading {
        input: grok_input(&activity),
        checkpoint,
        state: grok_source(&activity)["state"]
            .as_str()
            .expect("Grok source state")
            .into(),
        message_cursors: if inventory {
            parts
                .iter()
                .filter_map(|(_, part)| part["fingerprints"].as_object())
                .flat_map(|prints| prints.values())
                .filter_map(|print| {
                    Some((
                        print["msgThrough"].as_u64()?,
                        print["grokMessagesLeft"] == true,
                    ))
                })
                .collect()
        } else {
            Vec::new()
        },
    };
    let keys = if inventory && reading.complete() {
        parts
            .iter()
            .filter_map(|(_, part)| part["fingerprints"].as_object())
            .flat_map(|prints| prints.keys().cloned())
            .collect()
    } else {
        HashSet::new()
    };
    (reading, keys)
}

fn now() -> i64 {
    (aac_store::engine::now_ms() as i64 - HOUR) / HOUR * HOUR + MINUTE
}

fn fork(home: &Path, id: &str, parent: &str, turns: Vec<Value>) -> PathBuf {
    let dir = grok_session(home, id, turns);
    fs::write(dir.join("grok-fork"), parent).expect("fork mark");
    dir
}

#[test]
fn a_grok_reply_over_the_projection_budget_holds_verified_usage_until_retry() {
    use super::super::{Call, scan_answer::Held, scan_state::Checkpoint};
    use base64::{Engine as _, engine::general_purpose::STANDARD_NO_PAD};

    for extra_models_in in ["rows", "srows", "messages"] {
        let home = tempfile::tempdir().expect("fixture home");
        let at = now();
        let anchor = at.div_euclid(HOUR) * HOUR;
        grok_session(
            home.path(),
            GROK_PARENT,
            vec![grok_turn("verified", anchor - HOUR, 100, 0, 0)],
        );
        let store = grok_store(home.path());
        let kinds = HashSet::from(["grok".to_owned()]);
        let seeded = grok_pass_with(&store, home.path(), at, &["grok"], None, false);
        assert_eq!(grok_input(&seeded), 100);
        let before = grok_parts(&store);
        let key = before
            .iter()
            .find_map(|(_, part)| part["fingerprints"].as_object()?.keys().next().cloned())
            .expect("verified Grok fingerprint");
        let reply =
            |count: usize, system_time: i64, tokens: u64| {
                let hour = aac_num::ecma::to_iso_string(anchor - HOUR)
                    .expect("format the fixture hour")[..16]
                    .replace('T', " ");
                let hourly = |i| {
                    json!({"k":"grok", "f":key, "m":format!("grok-fixture-{i:04}"),
                       "h":hour, "i":tokens, "n":1})
                };
                let mut groups = json!({"rows":[hourly(0)], "srows":[], "messages":[]});
                groups[extra_models_in] = Value::Array((0..count)
                .map(|i| {
                    let model = format!("grok-fixture-{i:04}");
                    match extra_models_in {
                        "rows" => hourly(i),
                        "srows" => json!({"k":"grok", "f":key, "m":model, "s":format!("{i:016x}"),
                                          "a":anchor-HOUR,"z":anchor-HOUR,"i":tokens}),
                        _ => json!({"k":"grok", "f":key, "m":model, "key":format!("{i:016x}"),
                                    "at":anchor-HOUR,"i":tokens}),
                    }
                })
                .collect());
                groups["version"] = json!(2);
                groups["reader"] = json!({"name":"aac-usage-scan"});
                groups["kinds"] = json!({"grok":{"state":"ok", "verifiedGrokOwnership":true,
                "fingerprints":{key.clone():{"size":system_time,"mtimeMs":system_time,
                    "head":"changed","tail":"changed","newestUsageMs":anchor-HOUR}}}});
                let inner = serde_json::to_vec(&groups).expect("encode the Grok rows and cursors");
                let packed = STANDARD_NO_PAD
                    .encode(zstd::bulk::compress(&inner, 1).expect("compress the Grok reply"));
                let bytes = serde_json::to_vec(&json!({
                    "version":2,"truncated":true,"kinds":{"grok":{"state":"pending"}},
                    "rows":[],"srows":[],"grokAtomic":packed
                }))
                .expect("encode the packed Grok envelope");
                land_calls(
                    &store,
                    home.path(),
                    "ubuntu",
                    (system_time, system_time - 31 * 24 * HOUR),
                    Checkpoint::load(&store, "ubuntu").expect("load the verified Grok checkpoint"),
                    vec![(
                        vec!["grok".into()],
                        Call::Answered {
                            packed: HashSet::new(),
                            ledger: HashSet::new(),
                            answer: Ok(Held::plain(bytes)),
                        },
                    )],
                    &kinds,
                )
            };
        let (states, activity) = reply(2_049, at + MINUTE, 1);
        assert_eq!(
            grok_input(&activity),
            100,
            "excess models in {extra_models_in}"
        );
        assert_eq!(
            grok_parts(&store),
            before,
            "a refused result cannot advance the print"
        );
        assert_eq!(states[0]["state"], "scanning");
        assert_eq!(states[0]["cause"], "source_limit");
        let (_, retried) = reply(1, at + 2 * MINUTE, 137);
        assert_eq!(grok_input(&retried), 137, "the later reply can still land");
    }
}

#[test]
fn a_deleted_donor_never_erases_its_orphan_at_the_settlement_boundary() {
    let now = now() - 3 * HOUR;
    let mut witnesses = Vec::new();
    for unrelated in [0, 50] {
        for cap in [None, Some(2_300), Some(3_600), Some(6_000)] {
            let home = tempfile::tempdir().expect("fixture home");
            let at = now - 71 * HOUR;
            let first = grok_turn("t-1", at, 100, 0, 0);
            let second = grok_turn("t-2", at, 5, 0, 0);
            fork(
                home.path(),
                GROK_FORK,
                GROK_TAIL_ROOT,
                vec![
                    first.clone(),
                    second.clone(),
                    grok_turn("o-1", at, 30, 0, 0),
                ],
            );
            let donor = grok_session(
                home.path(),
                GROK_PARENT,
                vec![first, second, grok_turn("g-1", at, 60, 0, 0)],
            );
            if unrelated != 0 {
                grok_session(
                    home.path(),
                    GROK_OTHER,
                    vec![grok_turn("independent", at, unrelated, 0, 0)],
                );
            }
            let seeded = grok_settle(
                home.path(),
                now,
                cap.unwrap_or(AGENT_REPLY_CAP),
                195 + unrelated,
                195 + unrelated,
                "seed deleted-donor witness",
            );
            fs::remove_dir_all(donor).expect("delete donor");
            let after: Vec<_> = (0..4)
                .map(|step| read(home.path(), seeded + 2 * HOUR + step * MINUTE, cap, false))
                .collect();
            witnesses.push((cap, unrelated, after));
        }
    }
    for (cap, unrelated, after) in witnesses {
        let kept_by_the_deleted_donor = if cap.is_some() { 60 } else { 0 };
        let total = 135 + kept_by_the_deleted_donor + unrelated;
        assert!(
            after.iter().all(|pass| pass.input >= total
                && pass.checkpoint >= total
                && (!pass.complete() || pass.recorded() == (total, total))),
            "cap {cap:?}, {unrelated} independent tokens, orphan present: {after:?}"
        );
        after
            .last()
            .expect("sample after donor deletion")
            .assert_exact(total);
    }
}

#[test]
fn swapping_or_replacing_a_donor_cannot_publish_two_owners_uncapped() {
    let now = now();
    let at = now - 2 * HOUR;
    let mut witnesses = Vec::new();
    for replace in [false, true] {
        let home = tempfile::tempdir().expect("fixture home");
        let first = grok_turn("t-1", at, 100, 0, 0);
        let second = grok_turn("t-2", at + MINUTE, 10, 0, 0);
        fork(
            home.path(),
            GROK_FORK,
            GROK_TAIL_ROOT,
            vec![first.clone(), second.clone(), grok_turn("o-1", at, 5, 0, 0)],
        );
        let donor = grok_session(home.path(), GROK_PARENT, vec![first]);
        read(home.path(), now, None, false).assert_exact(115);
        let destination = if replace {
            fs::remove_dir_all(donor).expect("delete old donor");
            GROK_OTHER
        } else {
            GROK_PARENT
        };
        grok_session(home.path(), destination, vec![second]);
        let exchanged = read(home.path(), now + MINUTE, None, false);
        read(home.path(), now + 2 * MINUTE, None, false).assert_exact(115);
        witnesses.push((replace, exchanged));
    }
    for (replaced, exchanged) in witnesses {
        assert_eq!(
            exchanged.recorded(),
            (115, 115),
            "replaced donor {replaced}: {exchanged:?}"
        );
        exchanged.assert_exact(115);
    }
}

fn ordered_orphan_home() -> tempfile::TempDir {
    for _ in 0..64 {
        let home = tempfile::tempdir().expect("fixture home");
        let sessions = fs::canonicalize(home.path())
            .expect("canonical fixture home")
            .join(".grok")
            .join("agent-host")
            .join("sessions");
        let key =
            |root: &str| aac_usage::util::filekey("grok", &sessions.join(root).join("usage.json"));
        if key(GROK_PARENT) < key(GROK_TAIL_ROOT) {
            return home;
        }
    }
    panic!("no fixture home in 64 tries orders the gaining orphan before the previous owner");
}

fn first_orphan_page(
    home: &Path,
    now: i64,
    cap: usize,
    shared: Vec<Value>,
    own: Vec<Value>,
    other: Vec<Value>,
    most: u64,
) -> Reading {
    let mut first = own.clone();
    let mut second = shared.clone();
    second.extend(other);
    fork(home, GROK_GRANDCHILD, GROK_PARENT, own);
    fork(home, GROK_FORK, GROK_TAIL_ROOT, second);
    let seeded = grok_settle(home, now, cap, most, most, "seed two orphan owners");
    first.extend(shared);
    fork(home, GROK_GRANDCHILD, GROK_PARENT, first);
    let first = read(home, seeded + MINUTE, Some(cap), false);
    first.assert_bounded(most);
    grok_settle(home, seeded + MINUTE, cap, most, most, "orphan takeover");
    first
}

#[test]
fn orphan_to_orphan_takeover_is_atomic_at_the_small_reply_cap() {
    let home = ordered_orphan_home();
    let now = now();
    let at = now - 6 * HOUR;
    let first = first_orphan_page(
        home.path(),
        now,
        2_300,
        vec![
            grok_turn("t-1", at, 100, 0, 0),
            grok_turn("t-2", at + MINUTE, 5, 0, 0),
        ],
        vec![
            grok_turn("g-1", at + 3 * HOUR, 25, 0, 0),
            grok_turn("g-2", at + 4 * HOUR, 35, 0, 0),
        ],
        vec![
            grok_turn("o-1", at + HOUR, 10, 0, 0),
            grok_turn("o-2", at + 2 * HOUR, 20, 0, 0),
        ],
        195,
    );
    assert_eq!(
        first.recorded(),
        (195, 195),
        "ownership should not disappear between pages"
    );
}

#[test]
fn orphan_to_orphan_takeover_is_atomic_at_the_agent_reply_cap() {
    let home = ordered_orphan_home();
    let now = now();
    let at = now - 2 * HOUR;
    let shared = grok_stamped_hours("shared", at, 0..300);
    let mut old = shared.clone();
    old.push(grok_turn("o-1", at - 40 * MINUTE, 30, 0, 0));
    fork(home.path(), GROK_FORK, GROK_TAIL_ROOT, old);
    let seeded = grok_settle(
        home.path(),
        now,
        AGENT_REPLY_CAP,
        48_030,
        48_030,
        "seed previous orphan owner",
    );
    let mut gaining = shared;
    gaining.push(grok_turn("g-1", at - 40 * MINUTE, 160, 0, 0));
    fork(home.path(), GROK_GRANDCHILD, GROK_PARENT, gaining);
    let first = read(home.path(), seeded + MINUTE, Some(AGENT_REPLY_CAP), false);
    first.assert_bounded(48_190);
    assert_eq!(first.checkpoint, 48_190, "{first:?}");
    grok_settle(
        home.path(),
        seeded + MINUTE,
        AGENT_REPLY_CAP,
        48_190,
        48_190,
        "agent cap orphan takeover",
    );
}

#[test]
fn an_unreadable_orphan_keeps_its_claim_against_a_new_readable_group() {
    let home = tempfile::tempdir().expect("fixture home");
    let now = now();
    let at = now - 2 * HOUR;
    let shared = grok_turn("t-1", at, 100, 0, 0);
    let own = vec![shared.clone(), grok_turn("o-1", at + MINUTE, 10, 0, 0)];
    let orphan = fork(home.path(), GROK_FORK, GROK_TAIL_ROOT, own.clone());
    read(home.path(), now, None, true).assert_exact(110);
    fs::write(orphan.join("usage.json"), "{").expect("truncated usage");
    grok_session(
        home.path(),
        GROK_PARENT,
        vec![shared, grok_turn("g-1", at + MINUTE, 20, 0, 0)],
    );
    for step in 1..=2 {
        let held = read(home.path(), now + step * MINUTE, None, true);
        held.assert_bounded(130);
        assert!(
            held.input >= 110 && held.checkpoint >= 110 && !held.complete(),
            "{held:?}"
        );
    }
    fork(home.path(), GROK_FORK, GROK_TAIL_ROOT, own);
    read(home.path(), now + 3 * MINUTE, None, true).assert_exact(130);
}

#[test]
fn an_equal_size_exchange_never_lands_a_copied_turn_twice() {
    let now = now();
    let at = now - 6 * HOUR;
    let mut witnesses = Vec::new();
    for cap in [None, Some(2_300), Some(AGENT_REPLY_CAP)] {
        let home = tempfile::tempdir().expect("fixture home");
        let first = grok_turn("t-1", at, 100, 0, 0);
        let second = grok_turn("t-2", at + MINUTE, 5, 0, 0);
        let donor = grok_turn("g-1", at + 3 * HOUR, 60, 0, 0);
        fork(
            home.path(),
            GROK_FORK,
            GROK_TAIL_ROOT,
            vec![
                first.clone(),
                second.clone(),
                grok_turn("o-1", at + HOUR, 30, 0, 0),
            ],
        );
        grok_session(home.path(), GROK_PARENT, vec![first, donor.clone()]);
        let seeded = grok_settle(
            home.path(),
            now,
            cap.unwrap_or(AGENT_REPLY_CAP),
            195,
            195,
            "seed exchange",
        );
        grok_session(home.path(), GROK_PARENT, vec![second, donor]);
        let after: Vec<_> = (1..=5)
            .map(|step| read(home.path(), seeded + step * MINUTE, cap, false))
            .collect();
        witnesses.push((cap, after));
    }
    for (cap, after) in witnesses {
        assert!(
            after.iter().all(|pass| pass.recorded() == (195, 195)),
            "cap {cap:?}: {after:?}"
        );
        after
            .last()
            .expect("sample after ownership exchange")
            .assert_exact(195);
    }
}

#[test]
fn a_partly_parsed_rewrite_keeps_the_unread_turns_saved_count() {
    let home = tempfile::tempdir().expect("fixture home");
    let now = now();
    let at = now - 2 * HOUR;
    let measured = grok_turn("t-1", at, 100, 0, 0);
    let other = grok_turn("t-2", at + MINUTE, 15, 0, 0);
    grok_session(
        home.path(),
        GROK_PARENT,
        vec![measured.clone(), other.clone()],
    );
    read(home.path(), now, None, true).assert_exact(115);
    let mut damaged = measured.clone();
    damaged["modelUsage"]["grok-4.6"]["inputTokens"] = json!("broken counter");
    grok_session(home.path(), GROK_PARENT, vec![damaged, other.clone()]);
    for step in 1..=2 {
        let held = read(home.path(), now + step * MINUTE, None, true);
        assert_eq!(held.recorded(), (115, 115), "{held:?}");
        assert!(!held.complete(), "{held:?}");
    }
    grok_session(home.path(), GROK_PARENT, vec![measured, other]);
    read(home.path(), now + 3 * MINUTE, None, true).assert_exact(115);
}

const SEEDS: [u64; 6] = [7, 19, 83, 199, 865, 15_609];
const SLOTS: [&str; 9] = [
    GROK_PARENT,
    GROK_FORK,
    GROK_GRANDCHILD,
    GROK_OTHER,
    "g-new",
    "g-isolated",
    "g-deadline-first",
    "g-deadline-second",
    "g-same-tick",
];

fn fixture_tokens(id: u8) -> u64 {
    if id < 28 {
        1_u64 << id
    } else {
        1_000_000 + u64::from(id)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Health {
    Readable,
    Truncated,
    PartlyParsed,
    MissingEnd,
    InvalidMark,
    #[cfg(unix)]
    DeniedFolder,
}

#[derive(Clone, PartialEq, Eq)]
struct Log {
    ids: Vec<u8>,
    parent: Option<&'static str>,
    health: Health,
}

impl Log {
    fn readable(ids: Vec<u8>, parent: Option<&'static str>) -> Self {
        Self {
            ids,
            parent,
            health: Health::Readable,
        }
    }

    fn render(&self, home: &Path, at: i64, slot: usize) {
        let mut turns: Vec<_> = self
            .ids
            .iter()
            .map(|&id| {
                grok_turn(
                    &format!("turn-{id:02}"),
                    at + i64::from(id) * MINUTE,
                    fixture_tokens(id),
                    0,
                    0,
                )
            })
            .collect();
        if self.health == Health::PartlyParsed {
            turns[0]["modelUsage"]["grok-4.6"]["inputTokens"] = json!("bad counter");
        } else if self.health == Health::MissingEnd {
            turns[0] = json!({"turnId": "incomplete-turn"});
        }
        let dir = grok_session(home, SLOTS[slot], turns);
        let mark = dir.join("grok-fork");
        if self.health == Health::InvalidMark {
            fs::write(mark, "  \n").expect("render blank fork mark");
        } else if let Some(parent) = self.parent {
            fs::write(mark, parent).expect("render fork mark");
        } else if mark.exists() {
            fs::remove_file(mark).expect("remove fork mark");
        }
        if matches!(self.health, Health::Truncated | Health::InvalidMark) {
            fs::write(dir.join("usage.json"), "{").expect("render truncated usage");
        }
    }
}

struct History {
    files: [Option<Log>; SLOTS.len()],
    verified: [Vec<u8>; SLOTS.len()],
    keeps_deleted: bool,
    kept: Vec<u8>,
}

impl History {
    fn new(keeps_deleted: bool) -> Self {
        Self {
            files: [
                Some(Log::readable(vec![0, 2], None)),
                Some(Log::readable(vec![0, 1, 3], Some(GROK_PARENT))),
                Some(Log::readable(vec![0, 1, 4], Some(GROK_TAIL_ROOT))),
                Some(Log::readable(vec![0, 1, 5], Some("g-gone"))),
                None,
                Some(Log::readable(vec![6], None)),
                None,
                None,
                None,
            ],
            verified: std::array::from_fn(|_| Vec::new()),
            keeps_deleted,
            kept: Vec::new(),
        }
    }

    fn delete(&mut self, slot: usize) {
        let observed = self.keeps_deleted && self.all_readable();
        if let Some(log) = self.files[slot].take()
            && observed
        {
            self.kept.extend(log.ids);
        }
    }

    fn render(&self, home: &Path, at: i64, prior: Option<&[Option<Log>; SLOTS.len()]>) {
        for (slot, entry) in self.files.iter().enumerate() {
            if prior.is_some_and(|old| &old[slot] == entry) {
                continue;
            }
            let path = home.join(".grok/agent-host/sessions").join(SLOTS[slot]);
            if let Some(log) = entry {
                log.render(home, at, slot);
            } else if path.exists() {
                fs::remove_dir_all(path).expect("delete fixture session");
            }
        }
    }

    fn total(&self) -> u64 {
        let unique: HashSet<_> = self
            .files
            .iter()
            .zip(&self.verified)
            .filter_map(|(file, saved)| {
                let log = file.as_ref()?;
                Some(if log.health == Health::Readable {
                    &log.ids
                } else {
                    saved
                })
            })
            .flatten()
            .chain(&self.kept)
            .copied()
            .collect();
        unique.into_iter().map(fixture_tokens).sum()
    }

    fn all_readable(&self) -> bool {
        self.files
            .iter()
            .flatten()
            .all(|log| log.health == Health::Readable)
    }

    fn verified(&mut self) {
        for (verified, source) in self.verified.iter_mut().zip(&self.files) {
            *verified = source.as_ref().map_or_else(Vec::new, |log| log.ids.clone());
        }
    }

    fn check_inventory(&self, home: &Path, keys: &HashSet<String>) {
        let sessions = fs::canonicalize(home)
            .expect("canonical fixture home")
            .join(".grok")
            .join("agent-host")
            .join("sessions");
        for (slot, log) in self
            .files
            .iter()
            .enumerate()
            .filter(|(_, item)| item.is_some())
        {
            let mut root = SLOTS[slot];
            let mut source = log.as_ref();
            for _ in 0..SLOTS.len() {
                let Some(parent) = source.and_then(|log| log.parent) else {
                    break;
                };
                root = parent;
                source = SLOTS
                    .iter()
                    .position(|name| *name == root)
                    .and_then(|slot| self.files[slot].as_ref());
            }
            let key = aac_usage::util::filekey("grok", &sessions.join(root).join("usage.json"));
            assert!(
                keys.contains(&key),
                "complete pass omitted fixture slot {slot}"
            );
        }
    }
}

struct Sequence<'a> {
    home: &'a Path,
    at: i64,
    cap: Option<usize>,
    seed: u64,
    passes: i64,
    last_complete: bool,
}

const GROK_WRITE_TIME_MARGIN: std::time::Duration = std::time::Duration::from_secs(2);

fn newest_grok_write(home: &Path) -> Option<std::time::SystemTime> {
    let sessions = home.join(".grok").join("agent-host").join("sessions");
    let mut newest: Option<std::time::SystemTime> = None;
    for entry in fs::read_dir(sessions).ok()?.flatten() {
        let dir = entry.path();
        for name in ["usage.json", "grok-fork"] {
            let Ok(meta) = fs::metadata(dir.join(name)) else {
                continue;
            };
            let mut stamps = Vec::new();
            if let Ok(modified) = meta.modified() {
                stamps.push(modified);
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                let seconds = u64::try_from(meta.ctime()).unwrap_or(0);
                let nanos = u32::try_from(meta.ctime_nsec())
                    .unwrap_or(0)
                    .min(999_999_999);
                stamps.push(
                    std::time::SystemTime::UNIX_EPOCH + std::time::Duration::new(seconds, nanos),
                );
            }
            for stamp in stamps {
                newest = Some(newest.map_or(stamp, |old| old.max(stamp)));
            }
        }
    }
    newest
}

fn wait_for_settled_grok_writes(home: &Path) {
    let Some(newest) = newest_grok_write(home) else {
        return;
    };
    let Some(until) = newest
        .checked_add(GROK_WRITE_TIME_MARGIN)
        .and_then(|time| time.checked_add(std::time::Duration::from_millis(100)))
    else {
        return;
    };
    let Ok(wait) = until.duration_since(std::time::SystemTime::now()) else {
        return;
    };
    std::thread::sleep(wait.min(GROK_WRITE_TIME_MARGIN + std::time::Duration::from_millis(100)));
}

impl Sequence<'_> {
    fn sample(&mut self, history: &mut History, event: &str) -> Reading {
        self.sample_with_messages(history, event, true)
    }

    fn sample_with_messages(
        &mut self,
        history: &mut History,
        event: &str,
        messages: bool,
    ) -> Reading {
        self.passes += 1;
        let scan_at = self.at + 2 * HOUR + self.passes * MINUTE;
        #[cfg(unix)]
        let _denials: Vec<_> = history
            .files
            .iter()
            .enumerate()
            .filter(|(_, file)| {
                file.as_ref()
                    .is_some_and(|log| log.health == Health::DeniedFolder)
            })
            .map(|(slot, _)| {
                let path = self
                    .home
                    .join(".grok/agent-host/sessions")
                    .join(SLOTS[slot]);
                super::Denied::search(&path, &path.join("usage.json"))
            })
            .collect();
        let (seen, keys) = read_with_inventory(self.home, scan_at, self.cap, messages, true);
        let most = history.total();
        assert!(
            seen.input <= most && seen.checkpoint <= most,
            "seed {}, cap {:?}, {event}, pass {}: truth {most}, {seen:?}",
            self.seed,
            self.cap,
            self.passes
        );
        if !history.all_readable() {
            assert!(
                !seen.complete(),
                "seed {}, cap {:?}, {event}: {seen:?}",
                self.seed,
                self.cap
            );
        }
        if seen.complete() {
            assert_eq!(
                seen.recorded(),
                (most, most),
                "seed {}, cap {:?}, {event}: {seen:?}",
                self.seed,
                self.cap
            );
            history.check_inventory(self.home, &keys);
            history.verified();
        }
        self.last_complete = seen.complete();
        seen
    }

    fn settle(&mut self, history: &mut History, event: &str) {
        if self.last_complete {
            return;
        }
        wait_for_settled_grok_writes(self.home);
        let mut passes = Vec::new();
        for _ in 0..12 {
            let pass = self.sample(history, event);
            if pass.complete() {
                return;
            }
            passes.push((
                pass.input,
                pass.checkpoint,
                pass.state,
                pass.message_cursors,
            ));
        }
        panic!(
            "seed {}, cap {:?}, {event}: no complete pass within 12 reads: {passes:?}",
            self.seed, self.cap,
        );
    }

    fn change(
        &mut self,
        history: &mut History,
        event: &str,
        edit: impl FnOnce(&mut History),
    ) -> Reading {
        let prior = history.files.clone();
        edit(history);
        history.render(self.home, self.at, Some(&prior));
        self.sample(history, event)
    }

    fn obstruct_live_fork(&mut self, history: &mut History, health: Health, event: &str) {
        if !self.last_complete {
            self.settle(history, "verify the live fork before obstructing it");
        }
        let total = history.total();
        let held = self.change(history, event, |h| {
            h.files[1].as_mut().expect("live fork").health = health;
        });
        assert_eq!(
            held.recorded(),
            (total, total),
            "seed {}, cap {:?}, {event}: {held:?}",
            self.seed,
            self.cap
        );
        self.change(history, "unblock the live fork", |h| {
            h.files[1].as_mut().expect("obstructed fork").health = Health::Readable;
        });
    }

    fn change_damaged_topology(&mut self, history: &mut History, variant: u64) {
        self.settle(
            history,
            "verify the live family before changing its topology",
        );
        let original = history.files.clone();
        if variant == 3 {
            self.change(
                history,
                "attach a readable grandchild to the live fork",
                |h| {
                    h.files[2].as_mut().expect("grandchild").parent = Some(GROK_FORK);
                },
            );
            self.settle(history, "verify the multi-level live family");
        }
        let saved = history.total();
        let changed = self.change(
            history,
            "change the marker on a partly unreadable live family",
            |h| {
                let fork = h.files[1].as_mut().expect("live fork");
                match variant {
                    0 => {
                        fork.parent = None;
                        fork.health = Health::MissingEnd;
                    }
                    1 => {
                        fork.parent = Some("corrupted-parent-prefix");
                        fork.health = Health::Truncated;
                    }
                    2 => {
                        fork.parent = Some(SLOTS[5]);
                        fork.health = Health::PartlyParsed;
                    }
                    _ => {
                        fork.parent = None;
                        fork.health = Health::Truncated;
                        h.files[2].as_mut().expect("grandchild").health = Health::Truncated;
                    }
                }
            },
        );
        assert_eq!(
            changed.recorded(),
            (saved, saved),
            "seed {}, variant {variant}, cap {:?}: {changed:?}",
            self.seed,
            self.cap
        );
        self.change(
            history,
            "restore the verified family's files and markers",
            |h| h.files = original,
        );
    }

    fn cut_deadline(&mut self, history: &mut History, first: u8) {
        use aac_usage::read::grok::with_scan_fixture;

        self.settle(history, "verify rows before cutting a legacy upgrade");
        let donor = fs::canonicalize(
            self.home
                .join(".grok")
                .join("agent-host")
                .join("sessions")
                .join(SLOTS[5])
                .join("usage.json"),
        )
        .expect("canonical donor usage path");
        let donor = aac_usage::util::filekey("grok", &donor);
        assert_eq!(
            legacy_grok_prints_matching(self.home, |key| key == donor),
            1
        );
        let limited = with_scan_fixture(Some(1), None, || {
            self.change(
                history,
                "publish a new copy and a standalone session under a one-file upgrade deadline",
                |h| {
                    h.files[6] = Some(Log::readable(vec![first], None));
                    h.files[7] = Some(Log::readable(vec![6, first + 1], Some("g-upgrade-orphan")));
                },
            )
        });
        assert!(
            !limited.complete(),
            "the deadline omitted a session: {limited:?}"
        );
        self.settle(history, "finish the sessions after the deadline cut");
    }

    fn page_messages(&mut self, history: &mut History, first: u8) {
        self.settle(history, "verify usage before message recovery");
        let saved = super::grok_messages(&grok_store(self.home));
        let prior = history.files.clone();
        history.files[5]
            .as_mut()
            .expect("independent session")
            .ids
            .extend(first..first + 12);
        history.render(self.home, self.at, Some(&prior));
        self.sample_with_messages(history, "publish usage with messages off", false);
        self.last_complete = false;
        self.settle(history, "drain messages under the original reply cap");
        let after = super::grok_messages(&grok_store(self.home));
        assert!(
            after >= saved + 12,
            "the message drain missed the new turns: {saved} before, {after} after"
        );
    }

    fn rewrite_in_one_tick(&mut self, history: &mut History, first: u8) {
        use aac_usage::read::grok::with_scan_fixture;

        self.settle(history, "verify usage before the same-tick fixture");
        let usage = fs::canonicalize(self.home)
            .expect("canonical fixture home")
            .join(".grok")
            .join("agent-host")
            .join("sessions")
            .join(SLOTS[8])
            .join("usage.json");
        with_scan_fixture(None, Some(&usage), || {
            self.change(history, "seed a file in one coarse timestamp tick", |h| {
                h.files[8] = Some(Log::readable(vec![first], None));
            });
            self.settle(history, "verify the first contents in the tick");
            let length = fs::metadata(&usage)
                .expect("same-tick fixture metadata")
                .len();
            self.change(
                history,
                "rewrite a file without changing its size or observed tick",
                |h| {
                    h.files[8].as_mut().expect("same-tick file").ids = vec![first + 1];
                },
            );
            assert_eq!(
                fs::metadata(&usage).expect("rewritten metadata").len(),
                length
            );
            self.settle(history, "verify the rewritten contents in the same tick");
        });
    }
}

fn draw(state: &mut u64, count: usize) -> usize {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    (*state % count as u64) as usize
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Event {
    Append,
    Rewrite,
    Exchange,
    DeleteDonor,
    Damage,
    RestoreDonor,
    Repair,
    DeleteCompetitor,
    InvalidMark,
    DamagedTopology,
    DeadlineCut,
    MessagePages,
    SameTickRewrite,
    #[cfg(unix)]
    DeniedFolder,
}

struct Round {
    round: u8,
    added: u8,
    extra: usize,
    choose: u8,
    damaged: usize,
    health: Health,
}

impl Round {
    fn ready(&self, event: Event, pending: &[Event], history: &History) -> bool {
        use Event::*;
        let done = |event| !pending.contains(&event);
        let donor = history.files[0].is_some();
        match event {
            Append => history.files[self.extra]
                .as_ref()
                .is_some_and(|log| log.health == Health::Readable),
            Rewrite | InvalidMark | DamagedTopology => donor && history.all_readable(),
            DeadlineCut | MessagePages | SameTickRewrite => history.all_readable(),
            #[cfg(unix)]
            DeniedFolder => donor && history.all_readable(),
            Exchange => donor && history.all_readable() && done(Rewrite),
            DeleteDonor => donor,
            Damage => history.all_readable(),
            RestoreDonor => done(DeleteDonor) && done(Damage),
            Repair => done(RestoreDonor),
            DeleteCompetitor => done(Repair),
        }
    }

    fn apply(&self, event: Event, sequence: &mut Sequence<'_>, history: &mut History) {
        match event {
            Event::Append => {
                sequence.change(history, "append a private turn", |h| {
                    h.files[self.extra]
                        .as_mut()
                        .expect("seeded append target")
                        .ids
                        .push(self.added);
                });
            }
            Event::Rewrite | Event::Exchange => {
                let exchange = event == Event::Exchange;
                let retained = if exchange {
                    1 - self.choose
                } else {
                    self.choose
                };
                sequence.change(
                    history,
                    if exchange {
                        "exchange ownership"
                    } else {
                        "rewrite copied turn"
                    },
                    |h| {
                        h.files[0].as_mut().expect("readable donor").ids = vec![retained, 2];
                    },
                );
                if exchange {
                    sequence.settle(history, "settle the exchange");
                }
            }
            Event::DeleteDonor => {
                if history.keeps_deleted && history.all_readable() {
                    sequence.settle(
                        history,
                        "deliver the donor's latest turns before deleting it",
                    );
                }
                sequence.change(history, "delete a donor and add a competing group", |h| {
                    h.delete(0);
                    h.files[4] = Some(Log::readable(vec![self.choose, self.added + 1], None));
                });
                if history.all_readable() {
                    sequence.settle(history, "settle the deletion and new group");
                }
            }
            Event::Damage => {
                if !sequence.last_complete {
                    sequence.settle(history, "verify rows before damaging a fork or orphan");
                }
                sequence.change(
                    history,
                    "damage a previously verified fork or orphan",
                    |h| {
                        h.files[self.damaged]
                            .as_mut()
                            .expect("seeded damage target")
                            .health = self.health;
                    },
                );
            }
            Event::RestoreDonor => {
                sequence.change(
                    history,
                    "add readable competing copies while the saved owner is unreadable",
                    |h| {
                        h.files[0] = Some(Log::readable(vec![0, 1, 2, self.added + 2], None));
                        h.files[5]
                            .as_mut()
                            .expect("seeded independent session")
                            .ids
                            .push(self.added + 3);
                    },
                );
            }
            Event::Repair => {
                sequence.change(history, "repair the unreadable file", |h| {
                    h.files[self.damaged]
                        .as_mut()
                        .expect("damaged file still present")
                        .health = Health::Readable;
                });
                sequence.settle(history, "repair converges");
            }
            Event::DeleteCompetitor => {
                sequence.change(history, "delete the added group", |h| h.delete(4));
                sequence.settle(history, "all surviving files readable");
            }
            Event::InvalidMark => {
                sequence.obstruct_live_fork(
                    history,
                    Health::InvalidMark,
                    "blank mark and truncate a live fork",
                );
            }
            Event::DamagedTopology => sequence
                .change_damaged_topology(history, (sequence.seed + u64::from(self.round)) % 4),
            Event::DeadlineCut => sequence.cut_deadline(history, 24 + self.round * 2),
            Event::MessagePages => sequence.page_messages(history, 28 + self.round * 12),
            Event::SameTickRewrite => sequence.rewrite_in_one_tick(history, 20 + self.round * 2),
            #[cfg(unix)]
            Event::DeniedFolder => {
                sequence.obstruct_live_fork(
                    history,
                    Health::DeniedFolder,
                    "deny a live fork directory",
                );
            }
        }
    }

    fn run(
        &self,
        sequence: &mut Sequence<'_>,
        history: &mut History,
        generator: &mut u64,
        shuffled: bool,
    ) {
        use Event::*;
        let mut pending = vec![
            Append,
            Rewrite,
            Exchange,
            DeleteDonor,
            Damage,
            RestoreDonor,
            Repair,
            DeleteCompetitor,
            InvalidMark,
            DamagedTopology,
            #[cfg(unix)]
            DeniedFolder,
            DeadlineCut,
            MessagePages,
            SameTickRewrite,
        ];
        while !pending.is_empty() {
            let ready: Vec<_> = (0..pending.len())
                .filter(|&index| self.ready(pending[index], &pending, history))
                .collect();
            assert!(
                !ready.is_empty(),
                "seed {}: no applicable event in the generated round",
                sequence.seed
            );
            let pick = if shuffled {
                draw(generator, ready.len())
            } else {
                0
            };
            self.apply(pending.remove(ready[pick]), sequence, history);
        }
        sequence.last_complete = false;
        sequence.settle(history, "quiet exact reopen at the end of the round");
    }
}

fn generated_sequence_reopens(seeds: &[u64], at: i64, caps: &[Option<usize>]) -> i64 {
    let mut reopens = 0;
    for &seed in seeds {
        for &cap in caps {
            let home = tempfile::tempdir().expect("fixture home");
            let mut sequence = Sequence {
                home: home.path(),
                at,
                cap,
                seed,
                passes: 0,
                last_complete: false,
            };
            let mut history = History::new(cap.is_some());
            let mut generator = seed;
            history.render(home.path(), at, None);
            sequence.settle(&mut history, "seeded parent, fork, and orphans");
            for (round, added, shuffled) in [(0, 7, false), (1, 12, true)] {
                Round {
                    round,
                    added,
                    extra: [1, 2, 3, 5][draw(&mut generator, 4)],
                    choose: draw(&mut generator, 2) as u8,
                    damaged: [1, 2, 3][draw(&mut generator, 3)],
                    health: if draw(&mut generator, 2) == 0 {
                        Health::Truncated
                    } else {
                        Health::PartlyParsed
                    },
                }
                .run(&mut sequence, &mut history, &mut generator, shuffled);
            }
            reopens += sequence.passes;
        }
    }
    reopens
}

#[test]
fn generated_grok_ownership_sequences_survive_store_reopens_at_every_cap() {
    let at = now() - 4 * HOUR;
    let caps = [None, Some(2_300), Some(3_600), Some(AGENT_REPLY_CAP)];
    let reopens: i64 = std::thread::scope(|scope| {
        let workers: Vec<_> = SEEDS
            .chunks(2)
            .map(|seeds| scope.spawn(move || generated_sequence_reopens(seeds, at, &caps)))
            .collect();
        workers
            .into_iter()
            .map(|worker| worker.join().expect("generated Grok sequence failed"))
            .sum()
    });
    println!(
        "{} seeds at four caps in ordered and shuffled rounds, {reopens} Store reopens",
        SEEDS.len()
    );
}

#[test]
fn generated_grok_short_cap_recovers_messages_after_other_ownership_changes() {
    generated_sequence_reopens(&[865], now() - 4 * HOUR, &[Some(2_300)]);
}

#[test]
fn a_verified_grok_rewrite_lowers_analytics_even_with_an_unreadable_peer() {
    let home = tempfile::tempdir().expect("fixture home");
    let now = now();
    let at = now - 2 * HOUR;
    let unreadable = grok_session(
        home.path(),
        GROK_FORK,
        vec![grok_turn("retained", at, 10, 0, 0)],
    );
    grok_session(
        home.path(),
        GROK_OTHER,
        vec![grok_turn("before-rewrite", at + HOUR, 100, 0, 0)],
    );
    read(home.path(), now, None, true).assert_exact(110);
    fs::write(unreadable.join("usage.json"), "{").expect("truncate one session");
    grok_session(
        home.path(),
        GROK_OTHER,
        vec![grok_turn("after-rewrite", at, 20, 0, 0)],
    );
    let partial = read(home.path(), now + MINUTE, None, true);
    assert!(!partial.complete());
    assert_eq!(partial.recorded(), (30, 30), "{partial:?}");
}

#[test]
fn deleting_a_large_forks_parent_replaces_its_same_key_rows_together() {
    let home = tempfile::tempdir().expect("fixture home");
    let now = now();
    let turns: Vec<_> = (0..12)
        .map(|index| {
            grok_turn(
                &format!("copied-{index}"),
                now - (index + 1) * HOUR,
                10,
                0,
                0,
            )
        })
        .collect();
    let parent = grok_session(home.path(), GROK_PARENT, turns.clone());
    fork(home.path(), GROK_FORK, GROK_PARENT, turns);
    let seeded = grok_settle(
        home.path(),
        now,
        2_300,
        120,
        120,
        "seed a large parent and fork",
    );
    fs::remove_dir_all(parent).expect("delete parent");
    let next = read(home.path(), seeded + MINUTE, Some(2_300), false);
    assert_eq!(
        next.recorded(),
        (120, 120),
        "the same file key must not publish half a replacement: {next:?}"
    );
    let stable = read(home.path(), seeded + 2 * MINUTE, Some(2_300), false);
    stable.assert_exact(120);
}

fn a_verified_live_fork() -> (tempfile::TempDir, PathBuf, i64, Vec<Value>) {
    let home = tempfile::tempdir().expect("fixture home");
    let now = now();
    let at = now - 2 * HOUR;
    let shared = grok_turn("live-copy", at, 100, 0, 0);
    grok_session(home.path(), GROK_PARENT, vec![shared.clone()]);
    let turns = vec![shared, grok_turn("fork-private", at + MINUTE, 20, 0, 0)];
    let child = fork(home.path(), GROK_FORK, GROK_PARENT, turns.clone());
    read(home.path(), now, Some(AGENT_REPLY_CAP), true).assert_exact(120);
    (home, child, now, turns)
}

fn assert_held_fork(home: &Path, now: i64) {
    let samples: Vec<_> = [None, Some(2_300), Some(AGENT_REPLY_CAP)]
        .into_iter()
        .enumerate()
        .map(|(index, cap)| read(home, now + (index as i64 + 1) * MINUTE, cap, true))
        .collect();
    assert!(
        samples
            .iter()
            .all(|pass| !pass.complete() && pass.recorded() == (120, 120)),
        "a live parent must not replace its unreadable fork's verified rows: {samples:?}"
    );
}

#[cfg(unix)]
#[test]
fn review_fix1_a_denied_fork_folder_keeps_its_verified_private_turn() {
    let (home, child, now, _) = a_verified_live_fork();
    let denied = super::Denied::search(&child, &child.join("usage.json"));
    assert_held_fork(home.path(), now);
    drop(denied);
    read(home.path(), now + 4 * MINUTE, None, true).assert_exact(120);
}

#[test]
fn review_fix1_a_blank_fork_mark_and_truncated_usage_keep_the_verified_private_turn() {
    let (home, child, now, turns) = a_verified_live_fork();
    fs::write(child.join("grok-fork"), "  \n").expect("blank fork mark");
    fs::write(child.join("usage.json"), "{").expect("truncate fork usage");
    assert_held_fork(home.path(), now);
    fork(home.path(), GROK_FORK, GROK_PARENT, turns);
    read(home.path(), now + 4 * MINUTE, None, true).assert_exact(120);
}

#[test]
fn review_fix1_older_prints_do_not_hold_an_unrelated_live_group_in_the_store() {
    let home = tempfile::tempdir().expect("fixture home");
    let now = now();
    let at = now - 2 * HOUR;
    let first = grok_turn("independent-before-upgrade", at, 100, 0, 0);
    grok_session(home.path(), GROK_PARENT, vec![first.clone()]);
    let unavailable = grok_turn("unavailable-before-upgrade", at, 10, 0, 0);
    let unreadable = grok_session(home.path(), GROK_OTHER, vec![unavailable.clone()]);
    read(home.path(), now, None, false).assert_exact(110);
    {
        let engine = grok_store(home.path());
        let mut removed = 0;
        for (key, mut part) in grok_parts(&engine) {
            for print in part["fingerprints"]
                .as_object_mut()
                .expect("saved prints")
                .values_mut()
            {
                removed += usize::from(
                    print
                        .as_object_mut()
                        .expect("print")
                        .remove("grokTurns")
                        .is_some(),
                );
            }
            let bytes = serde_json::to_vec(&part).expect("legacy part");
            aac_store::analytics_cache::put(&engine, &key, &bytes)
                .expect("store an older agent's prints");
        }
        assert_eq!(
            removed, 2,
            "both saved records predate ownership membership"
        );
    }
    fs::write(unreadable.join("usage.json"), "{").expect("truncate the unrelated session");
    grok_session(
        home.path(),
        GROK_PARENT,
        vec![first, grok_turn("independent-new", at + MINUTE, 50, 0, 0)],
    );
    let samples: Vec<_> = (1..=3)
        .map(|step| {
            read(
                home.path(),
                now + step * MINUTE,
                Some(AGENT_REPLY_CAP),
                false,
            )
        })
        .collect();
    assert!(
        samples
            .iter()
            .all(|pass| !pass.complete() && pass.recorded() == (160, 160)),
        "the unrelated update must land and the unreadable group's 10 must stay: {samples:?}"
    );
    grok_session(home.path(), GROK_OTHER, vec![unavailable]);
    read(home.path(), now + 4 * MINUTE, None, false).assert_exact(160);
}

#[test]
fn review_neon_h1_a_missing_mark_cannot_drop_a_dark_forks_private_turn() {
    let (home, child, now, turns) = a_verified_live_fork();
    fs::remove_file(child.join("grok-fork")).expect("remove fork mark");
    fs::write(child.join("usage.json"), "{").expect("truncate fork usage");
    assert_held_fork(home.path(), now);
    fork(home.path(), GROK_FORK, GROK_PARENT, turns);
    read(home.path(), now + 4 * MINUTE, None, true).assert_exact(120);
}

fn verify_paged_replacement_keeps_analytics(
    cap: usize,
    mut turns: Vec<Value>,
    initial: u64,
    now: i64,
) {
    let home = tempfile::tempdir().expect("fixture home");
    let folder = grok_session(home.path(), GROK_PARENT, turns.clone());
    let seeded = grok_settle(
        home.path(),
        now,
        cap,
        initial,
        initial,
        "seed every usage page",
    );
    turns.push(grok_turn("appended", now - HOUR, 10, 0, 0));
    grok_session(home.path(), GROK_PARENT, turns.clone());
    let first = read(home.path(), seeded + MINUTE, Some(cap), false);
    fs::write(folder.join("usage.json"), "{").expect("truncate the file during its row pages");
    let stopped = read(home.path(), seeded + 2 * MINUTE, Some(cap), false);
    let samples = [first, stopped];
    assert!(
        samples
            .iter()
            .all(|seen| !seen.complete() && seen.input >= initial && seen.input <= initial + 10),
        "cap {cap}: a partial replacement erased previously verified Analytics hours: {samples:?}"
    );
    grok_session(home.path(), GROK_PARENT, turns);
    grok_settle(
        home.path(),
        seeded + 2 * MINUTE,
        cap,
        initial + 10,
        initial + 10,
        "repair the paged replacement",
    );
}

#[test]
fn review_neon_h2_a_small_single_file_page_keeps_previously_verified_hours() {
    let now = now();
    let turns = (0..12)
        .map(|hour| grok_turn(&format!("hour-{hour}"), now - (hour + 2) * HOUR, 10, 0, 0))
        .collect();
    verify_paged_replacement_keeps_analytics(2_300, turns, 120, now);
}

#[test]
fn review_neon_h2_the_agent_cap_keeps_previously_verified_hours() {
    let now = now();
    let turns = grok_stamped_hours("paged-agent", now - 2 * HOUR, 0..313);
    verify_paged_replacement_keeps_analytics(AGENT_REPLY_CAP, turns, 50_080, now);
}

#[test]
fn review_neon_m1_shared_turn_groups_can_drain_messages_without_replacing_hours() {
    let home = tempfile::tempdir().expect("fixture home");
    let now = now();
    let at = now - 6 * HOUR;
    let shared = grok_turn("copied-message", at, 100, 0, 0);
    let turns = |prefix: &str, at: i64| {
        std::iter::once(shared.clone())
            .chain((0..80).map(|index| {
                grok_turn(
                    &format!("{prefix}-{index:03}"),
                    at + index * MINUTE,
                    10,
                    0,
                    0,
                )
            }))
            .collect()
    };
    grok_session(home.path(), GROK_PARENT, turns("live", at));
    fork(
        home.path(),
        GROK_FORK,
        GROK_TAIL_ROOT,
        turns("orphan", at + 2 * HOUR),
    );
    let cap = 2_300;
    let seeded = grok_settle(
        home.path(),
        now,
        cap,
        1_700,
        1_700,
        "seed shared usage without messages",
    );
    let mut results = Vec::new();
    for step in 1..=140 {
        let engine = grok_store(home.path());
        let activity = grok_pass_with(
            &engine,
            home.path(),
            seeded + step * MINUTE,
            &["grok"],
            Some(cap),
            true,
        );
        let count = super::grok_messages(&engine);
        let state = grok_source(&activity)["state"]
            .as_str()
            .expect("source state")
            .to_owned();
        assert_eq!(
            grok_input(&activity),
            1_700,
            "messages cannot replace verified usage"
        );
        results.push((count, state));
        assert!(
            step != 5 || count > 0,
            "no shared-turn message progress on five capped passes: {results:?}"
        );
        if count == 161 && results.last().is_some_and(|(_, state)| state == "ok") {
            return;
        }
    }
    panic!("both groups must drain 161 unique messages within 140 passes: {results:?}");
}

fn legacy_grok_prints(home: &Path) -> usize {
    legacy_grok_prints_matching(home, |_| true)
}

fn legacy_grok_prints_matching(home: &Path, keep: impl Fn(&str) -> bool) -> usize {
    let engine = grok_store(home);
    let mut removed = 0;
    for (key, mut part) in grok_parts(&engine) {
        for (_, print) in part["fingerprints"]
            .as_object_mut()
            .expect("fingerprints")
            .iter_mut()
            .filter(|(key, _)| keep(key))
        {
            removed += usize::from(
                print
                    .as_object_mut()
                    .expect("print")
                    .remove("grokTurns")
                    .is_some(),
            );
        }
        aac_store::analytics_cache::put(
            &engine,
            &key,
            &serde_json::to_vec(&part).expect("legacy checkpoint"),
        )
        .expect("write legacy checkpoint");
    }
    removed
}

#[test]
fn a_deleted_legacy_donor_and_its_orphan_transfer_before_unrelated_usage_pages() {
    let home = tempfile::tempdir().expect("legacy transfer fixture home");
    let at = now();
    for file in 0..4 {
        grok_session(
            home.path(),
            &format!("independent-{file}"),
            (1..=120)
                .map(|hour| {
                    grok_turn(
                        &format!("private-{file}-{hour}"),
                        at - hour * HOUR,
                        10,
                        0,
                        0,
                    )
                })
                .collect(),
        );
    }
    let shared = grok_turn("legacy-retired-turn", at - HOUR, 100, 0, 0);
    let donor = grok_session(home.path(), "deleted-donor", vec![shared.clone()]);
    grok_session(
        home.path(),
        "z-active",
        vec![grok_turn("active-old", at - HOUR, 10, 0, 0)],
    );
    let previous = 4_910;
    read(home.path(), at, None, false).assert_exact(previous);
    assert_eq!(legacy_grok_prints(home.path()), 6);
    fs::remove_dir_all(donor).expect("delete the legacy donor directory");
    fork(
        home.path(),
        "fresh-orphan",
        "a-different-absent-root",
        vec![shared, grok_turn("orphan-private", at - HOUR, 7, 0, 0)],
    );
    grok_session(
        home.path(),
        "z-active",
        vec![
            grok_turn("active-old", at - HOUR, 10, 0, 0),
            grok_turn("active-new", at - HOUR, 17, 0, 0),
        ],
    );
    for pass in 1..=40 {
        let reading = read(home.path(), at + pass * MINUTE, Some(2_300), false);
        reading.assert_bounded(previous + 24);
        assert!(
            reading.input >= previous && reading.checkpoint >= previous,
            "pass {pass}: {reading:?}"
        );
        if pass == 4 {
            assert_eq!(
                reading.recorded(),
                (previous + 24, previous + 24),
                "{reading:?}"
            );
        }
        if reading.complete() {
            reading.assert_exact(previous + 24);
            return;
        }
    }
    panic!("the upgrade did not settle in 40 capped scans");
}

fn legacy_donor_and_orphan(orphan_already_saved: bool, cut: bool) {
    use aac_usage::read::grok::with_scan_fixture;

    let home = tempfile::tempdir().expect("fixture home");
    let at = now();
    let copy = grok_turn("legacy-copied", at - HOUR, 100, 0, 0);
    let orphan_turns = vec![
        copy.clone(),
        grok_turn("orphan-private", at - HOUR + MINUTE, 7, 0, 0),
    ];
    let donor = grok_session(home.path(), "z-donor", vec![copy.clone()]);
    if orphan_already_saved {
        fork(home.path(), "a-orphan", "gone-root", orphan_turns.clone());
    }
    let verified = if orphan_already_saved { 107 } else { 100 };
    read(home.path(), at, None, false).assert_exact(verified);
    assert_eq!(
        legacy_grok_prints(home.path()),
        1 + usize::from(orphan_already_saved)
    );
    if !orphan_already_saved {
        fork(home.path(), "a-orphan", "gone-root", orphan_turns);
    }
    if !cut {
        fs::write(donor.join("usage.json"), "{").expect("truncate the legacy donor");
    }
    for step in 1..=if cut { 1 } else { 3 } {
        let state = with_scan_fixture(cut.then_some(1), None, || {
            read(home.path(), at + step * MINUTE, None, false)
        });
        assert_eq!(
            state.recorded(),
            (verified, verified),
            "a blind donor cannot hand off copied turns: {state:?}"
        );
        assert!(!state.complete(), "the donor was not read: {state:?}");
    }
    if !cut {
        grok_session(home.path(), "z-donor", vec![copy]);
    }
    read(home.path(), at + 4 * MINUTE, None, false).assert_exact(107);
}

#[test]
fn adv_a1_unreadable_legacy_standalone_donor_and_readable_orphan_never_overcount() {
    legacy_donor_and_orphan(true, false);
}

#[test]
fn adv_a1b_unreadable_legacy_standalone_donor_and_brand_new_orphan_never_overcount() {
    legacy_donor_and_orphan(false, false);
}

#[test]
fn adv_a2_legacy_standalone_donor_and_orphan_under_deadline_cut_never_overcount() {
    legacy_donor_and_orphan(false, true);
}

#[test]
fn adv_b1_removed_fork_mark_and_partly_parsed_usage_keeps_verified_turns() {
    let (home, child, at, turns) = a_verified_live_fork();
    fs::remove_file(child.join("grok-fork")).expect("remove fork mark");
    fs::write(
        child.join("usage.json"),
        json!({"sessionId": GROK_FORK, "turns": [{"turnId": "broken-missing-ended-at"}]})
            .to_string(),
    )
    .expect("write partly parsed usage");
    assert_held_fork(home.path(), at);
    fork(home.path(), GROK_FORK, GROK_PARENT, turns);
    read(home.path(), at + 4 * MINUTE, None, true).assert_exact(120);
}

#[test]
fn adv_b2_corrupted_fork_mark_prefix_and_truncated_usage_keeps_verified_turns() {
    let (home, child, at, turns) = a_verified_live_fork();
    fs::write(child.join("grok-fork"), "g-par").expect("write corrupted parent ID");
    fs::write(child.join("usage.json"), "{").expect("truncate fork usage");
    assert_held_fork(home.path(), at);
    fork(home.path(), GROK_FORK, GROK_PARENT, turns);
    read(home.path(), at + 4 * MINUTE, None, true).assert_exact(120);
}

#[test]
fn adv_b3_grandchild_chain_removed_fork_mark_and_truncated_usage_keeps_verified_turns() {
    let (home, child, at, turns) = a_verified_live_fork();
    let mut descendants = turns.clone();
    descendants.push(grok_turn("grandchild-private", at - HOUR, 30, 0, 0));
    let grandchild = fork(home.path(), GROK_GRANDCHILD, GROK_FORK, descendants.clone());
    read(home.path(), at + MINUTE, None, true).assert_exact(150);
    fs::remove_file(child.join("grok-fork")).expect("unmark subtree");
    for dir in [child, grandchild] {
        fs::write(dir.join("usage.json"), "{").expect("truncate subtree usage");
    }
    for step in 2..=4 {
        let state = read(home.path(), at + step * MINUTE, Some(2_300), true);
        assert!(!state.complete(), "{state:?}");
        assert_eq!(state.recorded(), (150, 150), "{state:?}");
    }
    fork(home.path(), GROK_FORK, GROK_PARENT, turns);
    fork(home.path(), GROK_GRANDCHILD, GROK_FORK, descendants);
    read(home.path(), at + 5 * MINUTE, None, true).assert_exact(150);
}

#[test]
fn diag_d1_unsettled_cut_convergence() {
    use aac_usage::read::grok::with_scan_fixture;

    let home = tempfile::tempdir().expect("fixture home");
    let at = now();
    for (id, input) in [("a", 100), ("b", 50), ("c", 25)] {
        grok_session(home.path(), id, vec![grok_turn(id, at - HOUR, input, 0, 0)]);
    }
    let store = grok_store(home.path());
    let state = with_scan_fixture(Some(1), None, || {
        grok_pass_with(&store, home.path(), at, &["grok"], None, false)
    });
    let source = grok_source(&state);
    assert_eq!(grok_input(&state), 100);
    assert_eq!(
        source["cause"],
        Value::Null,
        "a deadline is not a failed read: {source}"
    );
    assert!(
        matches!(source["state"].as_str(), Some("cached" | "scanning")),
        "{source}"
    );
    drop(store);
    read(home.path(), at + MINUTE, None, false).assert_exact(175);
}

fn migrated_grok_prints(home: &Path) -> usize {
    let engine = grok_store(home);
    grok_parts(&engine)
        .iter()
        .filter_map(|(_, part)| part["fingerprints"].as_object())
        .flat_map(|prints| prints.values())
        .filter(|print| {
            print["grokTurns"]
                .as_str()
                .is_some_and(|text| !text.is_empty())
        })
        .count()
}

fn partly_parsed_usage(session: &str) -> String {
    json!({"sessionId": session, "turns": [{"turnId": "broken-missing-ended-at"}]}).to_string()
}

#[test]
fn grok_gaps_h1a_deleted_parent_and_detached_partly_parsed_fork_keeps_verified_turns() {
    for cap in [None, Some(2_300)] {
        let (home, child, at, turns) = a_verified_live_fork();
        let parent = home
            .path()
            .join(".grok/agent-host/sessions")
            .join(GROK_PARENT);
        fs::remove_dir_all(parent).expect("delete live parent");
        fs::remove_file(child.join("grok-fork")).expect("detach fork");
        fs::write(child.join("usage.json"), partly_parsed_usage(GROK_FORK))
            .expect("write partly parsed fork");
        for step in 1..=4 {
            let state = read(home.path(), at + step * MINUTE, cap, true);
            assert!(!state.complete(), "cap {cap:?} pass {step}: {state:?}");
            assert_eq!(
                state.recorded(),
                (120, 120),
                "cap {cap:?} pass {step} dropped verified turns: {state:?}"
            );
            assert_eq!(
                migrated_grok_prints(home.path()),
                1,
                "cap {cap:?} pass {step} forged grokTurns on detached partly parsed fork"
            );
        }
        grok_session(home.path(), GROK_FORK, turns);
        read(home.path(), at + 5 * MINUTE, cap, true).assert_exact(120);
    }
}

#[test]
fn grok_gaps_h1b_deleted_parent_and_reparented_partly_parsed_fork_to_new_parent_keeps_verified_turns()
 {
    for cap in [None, Some(2_300)] {
        let (home, child, at, turns) = a_verified_live_fork();
        let parent = home
            .path()
            .join(".grok/agent-host/sessions")
            .join(GROK_PARENT);
        fs::remove_dir_all(parent).expect("delete live parent");
        grok_session(
            home.path(),
            GROK_OTHER,
            vec![grok_turn("new-parent-turn", at - HOUR, 50, 0, 0)],
        );
        fs::write(child.join("grok-fork"), GROK_OTHER).expect("reparent fork");
        fs::write(child.join("usage.json"), partly_parsed_usage(GROK_FORK))
            .expect("write partly parsed fork");
        for step in 1..=4 {
            let state = read(home.path(), at + step * MINUTE, cap, true);
            assert!(!state.complete(), "cap {cap:?} pass {step}: {state:?}");
            state.assert_bounded(170);
            assert!(
                state.input >= 120 && state.checkpoint >= 120,
                "cap {cap:?} pass {step} dropped verified turns: {state:?}"
            );
        }
        fork(home.path(), GROK_FORK, GROK_OTHER, turns);
        read(home.path(), at + 5 * MINUTE, cap, true).assert_exact(170);
    }
}

#[test]
fn grok_gaps_h1c_deleted_parent_and_detached_partly_parsed_fork_past_72h_settlement() {
    let (home, child, at, turns) = a_verified_live_fork();
    let parent = home
        .path()
        .join(".grok/agent-host/sessions")
        .join(GROK_PARENT);
    fs::remove_dir_all(parent).expect("delete live parent");
    fs::remove_file(child.join("grok-fork")).expect("detach fork");
    fs::write(child.join("usage.json"), partly_parsed_usage(GROK_FORK))
        .expect("write partly parsed fork");
    let settled_at = at + 75 * HOUR;
    for step in 0..4 {
        let state = read(home.path(), settled_at + step * MINUTE, None, true);
        assert!(!state.complete(), "settled pass {step}: {state:?}");
        assert_eq!(
            state.recorded(),
            (120, 120),
            "settled pass {step} dropped verified turns: {state:?}"
        );
    }
    grok_session(home.path(), GROK_FORK, turns);
    read(home.path(), settled_at + 5 * MINUTE, None, true).assert_exact(120);
}

#[test]
fn grok_gaps_h1d_deleted_parent_and_reparented_partly_parsed_fork_to_legacy_parent_keeps_verified_turns()
 {
    let (home, child, at, turns) = a_verified_live_fork();
    let legacy_dir = grok_session(
        home.path(),
        GROK_OTHER,
        vec![grok_turn("legacy-parent-turn", at - HOUR, 50, 0, 0)],
    );
    read(home.path(), at + MINUTE, None, true).assert_exact(170);
    let legacy_key = aac_usage::util::filekey(
        "grok",
        &fs::canonicalize(legacy_dir.join("usage.json")).expect("legacy usage path"),
    );
    assert_eq!(
        legacy_grok_prints_matching(home.path(), |key| key == legacy_key),
        1
    );
    let parent = home
        .path()
        .join(".grok/agent-host/sessions")
        .join(GROK_PARENT);
    fs::remove_dir_all(parent).expect("delete live parent");
    fs::write(child.join("grok-fork"), GROK_OTHER).expect("reparent fork to legacy parent");
    fs::write(child.join("usage.json"), partly_parsed_usage(GROK_FORK))
        .expect("write partly parsed fork");
    for step in 2..=5 {
        let state = read(home.path(), at + step * MINUTE, None, true);
        assert!(!state.complete(), "pass {step}: {state:?}");
        state.assert_bounded(170);
        assert!(
            state.input >= 120 && state.checkpoint >= 120,
            "pass {step} dropped verified turns: {state:?}"
        );
    }
    fork(home.path(), GROK_FORK, GROK_OTHER, turns);
    read(home.path(), at + 6 * MINUTE, None, true).assert_exact(170);
}

#[test]
fn grok_gaps_h1e_previously_partly_parsed_standalone_keeps_claims_and_blocks_parent_deletion() {
    let (home, child, at, _) = a_verified_live_fork();
    let partial_dir = home
        .path()
        .join(".grok/agent-host/sessions")
        .join(GROK_OTHER);
    fs::create_dir_all(&partial_dir).expect("create partly parsed standalone dir");
    let valid_turn = grok_turn("standalone-ok", at - HOUR, 10, 0, 0);
    fs::write(
        partial_dir.join("usage.json"),
        json!({
            "sessionId": GROK_OTHER,
            "turns": [valid_turn.clone(), {"turnId": "broken-missing-ended-at"}]
        })
        .to_string(),
    )
    .expect("write partly parsed standalone");
    let seeded = read(home.path(), at + MINUTE, None, true);
    assert!(!seeded.complete(), "{seeded:?}");
    assert_eq!(seeded.recorded(), (130, 130), "{seeded:?}");
    assert_eq!(
        migrated_grok_prints(home.path()),
        2,
        "partly parsed standalone must retain accepted turn claims in grokTurns"
    );
    let parent = home
        .path()
        .join(".grok/agent-host/sessions")
        .join(GROK_PARENT);
    fs::remove_dir_all(parent).expect("delete live parent");
    fs::remove_dir_all(child).expect("delete fork");
    for step in 2..=4 {
        let state = read(home.path(), at + step * MINUTE, None, true);
        assert!(!state.complete(), "pass {step}: {state:?}");
        assert_eq!(
            state.recorded(),
            (130, 130),
            "pass {step} retired parent while standalone was still partly parsed: {state:?}"
        );
    }
    fs::write(partial_dir.join("usage.json"), "{").expect("corrupt partly parsed standalone");
    let copy = grok_session(home.path(), "standalone-copy", vec![valid_turn.clone()]);
    let copied = read(home.path(), at + 5 * MINUTE, None, true);
    assert!(!copied.complete(), "{copied:?}");
    assert_eq!(
        copied.recorded(),
        (130, 130),
        "standalone copy must not double count corrupted partial-read turn: {copied:?}"
    );
    fs::remove_dir_all(copy).expect("remove standalone copy");
    grok_session(home.path(), GROK_OTHER, vec![valid_turn]);
    read(home.path(), at + 6 * MINUTE, None, true).assert_exact(10);
}

#[test]
fn grok_gaps_h2a_legacy_standalone_migrates_beside_unread_legacy_orphan_and_live_fork() {
    use aac_usage::read::grok::with_scan_fixture;

    let at = now();
    let home = tempfile::tempdir().expect("orphan layout home");
    grok_session(
        home.path(),
        "a-plain",
        vec![grok_turn("plain-turn", at - HOUR, 100, 0, 0)],
    );
    fork(
        home.path(),
        "z-orphan",
        "gone-root",
        vec![grok_turn("orphan-turn", at - HOUR, 25, 0, 0)],
    );
    read(home.path(), at, None, false).assert_exact(125);
    assert_eq!(legacy_grok_prints(home.path()), 2);
    let first = with_scan_fixture(Some(1), None, || {
        read(home.path(), at + MINUTE, None, false)
    });
    assert_eq!(first.recorded(), (125, 125), "{first:?}");
    assert!(!first.complete(), "{first:?}");
    assert_eq!(
        migrated_grok_prints(home.path()),
        1,
        "a-plain must migrate even with unread legacy orphan past max_files=1"
    );
    let second = with_scan_fixture(Some(1), None, || {
        read(home.path(), at + 2 * MINUTE, None, false)
    });
    assert_eq!(second.recorded(), (125, 125), "{second:?}");
    assert_eq!(migrated_grok_prints(home.path()), 2);
    read(home.path(), at + 3 * MINUTE, None, false).assert_exact(125);

    let home = tempfile::tempdir().expect("live fork layout home");
    let shared = grok_turn("fork-shared", at - HOUR, 40, 0, 0);
    grok_session(
        home.path(),
        "a-plain",
        vec![grok_turn("plain-turn", at - HOUR, 100, 0, 0)],
    );
    grok_session(home.path(), "z-parent", vec![shared.clone()]);
    fork(
        home.path(),
        "z-child",
        "z-parent",
        vec![shared, grok_turn("child-own", at - HOUR, 15, 0, 0)],
    );
    read(home.path(), at, None, false).assert_exact(155);
    assert_eq!(legacy_grok_prints(home.path()), 2);
    let first = with_scan_fixture(Some(1), None, || {
        read(home.path(), at + MINUTE, None, false)
    });
    assert_eq!(first.recorded(), (155, 155), "{first:?}");
    assert!(!first.complete(), "{first:?}");
    assert_eq!(
        migrated_grok_prints(home.path()),
        1,
        "a-plain must migrate even with unread legacy live fork past max_files=1"
    );
    let second = with_scan_fixture(Some(2), None, || {
        read(home.path(), at + 2 * MINUTE, None, false)
    });
    assert_eq!(second.recorded(), (155, 155), "{second:?}");
    assert_eq!(migrated_grok_prints(home.path()), 2);
    read(home.path(), at + 3 * MINUTE, None, false).assert_exact(155);
}

#[test]
fn grok_gaps_h2b_cold_and_legacy_upgrade_orphans_make_progress_under_budget_cut() {
    use aac_usage::read::grok::with_scan_fixture;

    let at = now();
    let home = tempfile::tempdir().expect("cold orphan+donor home");
    fork(
        home.path(),
        "a-orphan",
        "gone-root",
        vec![grok_turn("orphan-own", at - HOUR, 20, 0, 0)],
    );
    grok_session(
        home.path(),
        "z-donor",
        vec![grok_turn("donor-own", at - HOUR, 100, 0, 0)],
    );
    let p1 = with_scan_fixture(Some(1), None, || {
        read(home.path(), at + MINUTE, None, false)
    });
    assert_eq!(p1.recorded(), (100, 100), "donor must commit first: {p1:?}");
    assert!(!p1.complete(), "{p1:?}");
    assert_eq!(migrated_grok_prints(home.path()), 1);
    let p2 = with_scan_fixture(Some(1), None, || {
        read(home.path(), at + 2 * MINUTE, None, false)
    });
    assert_eq!(p2.recorded(), (120, 120), "{p2:?}");
    assert_eq!(migrated_grok_prints(home.path()), 2);
    read(home.path(), at + 3 * MINUTE, None, false).assert_exact(120);

    for (orphan_name, donor_name) in [("a-orphan", "z-donor"), ("z-orphan", "a-donor")] {
        let home = tempfile::tempdir().expect("upgrade donor+orphan home");
        let copy = grok_turn("shared-turn", at - HOUR, 100, 0, 0);
        grok_session(home.path(), donor_name, vec![copy.clone()]);
        read(home.path(), at, None, false).assert_exact(100);
        assert_eq!(legacy_grok_prints(home.path()), 1);
        fork(
            home.path(),
            orphan_name,
            "gone-root",
            vec![copy, grok_turn("orphan-own", at - HOUR, 7, 0, 0)],
        );
        let p1 = with_scan_fixture(Some(1), None, || {
            read(home.path(), at + MINUTE, None, false)
        });
        assert_eq!(
            p1.recorded(),
            (100, 100),
            "{orphan_name}/{donor_name} must not overcount: {p1:?}"
        );
        assert!(!p1.complete(), "{p1:?}");
        assert_eq!(
            migrated_grok_prints(home.path()),
            1,
            "{orphan_name}/{donor_name} must migrate legacy donor on pass 1"
        );
        let p2 = with_scan_fixture(Some(2), None, || {
            read(home.path(), at + 2 * MINUTE, None, false)
        });
        assert_eq!(p2.recorded(), (107, 107), "{p2:?}");
        assert_eq!(migrated_grok_prints(home.path()), 2);
        read(home.path(), at + 3 * MINUTE, None, false).assert_exact(107);
    }

    let home = tempfile::tempdir().expect("cold multi-orphan home");
    for index in 0..4 {
        fork(
            home.path(),
            &format!("orphan-{index:02}"),
            &format!("gone-{index:02}"),
            vec![grok_turn(&format!("o-turn-{index}"), at - HOUR, 10, 0, 0)],
        );
    }
    for pass in 1..=4 {
        let state = with_scan_fixture(Some(1), None, || {
            read(home.path(), at + pass * MINUTE, None, false)
        });
        assert_eq!(
            migrated_grok_prints(home.path()),
            pass as usize,
            "cold orphan pass {pass} made no progress: {state:?}"
        );
        assert_eq!(state.recorded(), (pass as u64 * 10, pass as u64 * 10));
    }
    read(home.path(), at + 5 * MINUTE, None, false).assert_exact(40);
}

#[test]
fn grok_gaps_h2c_deleted_opaque_legacy_and_unchanged_legacy_standalones_converge_under_cut() {
    use aac_usage::read::grok::with_scan_fixture;

    let at = now();
    let home = tempfile::tempdir().expect("opaque retirement cut home");
    let deleted = grok_session(
        home.path(),
        "a-deleted",
        vec![grok_turn("deleted-turn", at - HOUR, 100, 0, 0)],
    );
    grok_session(
        home.path(),
        "b-keep",
        vec![grok_turn("keep-1", at - HOUR, 150, 0, 0)],
    );
    grok_session(
        home.path(),
        "c-keep",
        vec![grok_turn("keep-2", at - HOUR, 100, 0, 0)],
    );
    read(home.path(), at, None, false).assert_exact(350);
    assert_eq!(legacy_grok_prints(home.path()), 3);
    fs::remove_dir_all(deleted).expect("delete opaque legacy session");
    let mut converged = false;
    let mut last_migrated = 0;
    for pass in 1..=6 {
        let state = with_scan_fixture(Some(1), None, || {
            read(home.path(), at + pass * MINUTE, None, false)
        });
        state.assert_bounded(350);
        assert!(
            state.input >= 250 && state.checkpoint >= 250,
            "pass {pass} dropped kept turns: {state:?}"
        );
        let migrated = migrated_grok_prints(home.path());
        if pass == 1 {
            assert!(
                migrated > 0,
                "pass 1 under max_files=1 must migrate preserved legacy standalone: {state:?}"
            );
        }
        assert!(
            migrated >= last_migrated,
            "migrated count regressed {last_migrated} -> {migrated}"
        );
        last_migrated = migrated;
        if migrated == 2 {
            converged = true;
            break;
        }
    }
    assert!(
        converged,
        "deleted opaque legacy home did not migrate kept files in 6 max_files=1 passes"
    );
    read(home.path(), at + 7 * MINUTE, None, false).assert_exact(250);
    assert_eq!(migrated_grok_prints(home.path()), 2);
}

#[test]
fn grok_gaps_h2d_multi_legacy_live_forks_and_large_orphan_upgrade_converge_under_cut() {
    use aac_usage::read::grok::with_scan_fixture;

    let at = now();
    let home = tempfile::tempdir().expect("multi-fork upgrade home");
    for index in 0..4 {
        let shared = grok_turn(&format!("mf-shared-{index}"), at - HOUR, 20, 0, 0);
        let parent_id = format!("p-{index:02}");
        grok_session(home.path(), &parent_id, vec![shared.clone()]);
        fork(
            home.path(),
            &format!("f-{index:02}"),
            &parent_id,
            vec![
                shared,
                grok_turn(&format!("mf-own-{index}"), at - HOUR, 5, 0, 0),
            ],
        );
    }
    for index in 0..4 {
        grok_session(
            home.path(),
            &format!("s-{index:02}"),
            vec![grok_turn(&format!("ms-own-{index}"), at - HOUR, 10, 0, 0)],
        );
    }
    read(home.path(), at, None, false).assert_exact(140);
    assert_eq!(legacy_grok_prints(home.path()), 8);
    let mut converged = false;
    for pass in 1..=12 {
        let state = with_scan_fixture(Some(2), None, || {
            read(home.path(), at + pass * MINUTE, None, false)
        });
        assert_eq!(state.recorded(), (140, 140), "pass {pass}: {state:?}");
        let migrated = migrated_grok_prints(home.path());
        if pass == 1 {
            assert!(
                migrated > 0,
                "pass 1 with max_files=2 over multiple legacy live forks made zero progress"
            );
        }
        if migrated == 8 {
            converged = true;
            break;
        }
    }
    assert!(
        converged,
        "multi-fork legacy upgrade did not converge under max_files=2"
    );
    read(home.path(), at + 13 * MINUTE, None, false).assert_exact(140);
    let home = tempfile::tempdir().expect("legacy+orphans upgrade home");
    for index in 0..5 {
        grok_session(
            home.path(),
            &format!("z-legacy-{index:02}"),
            vec![grok_turn(&format!("leg-{index}"), at - HOUR, 10, 0, 0)],
        );
    }
    read(home.path(), at, None, false).assert_exact(50);
    assert_eq!(legacy_grok_prints(home.path()), 5);
    for index in 0..12 {
        fork(
            home.path(),
            &format!("a-orphan-{index:02}"),
            &format!("gone-root-{index:02}"),
            vec![grok_turn(&format!("orp-{index}"), at - HOUR, 5, 0, 0)],
        );
    }
    let mut converged = false;
    let mut prev = 0;
    for pass in 1..=12 {
        let state = with_scan_fixture(Some(3), None, || {
            read(home.path(), at + pass * MINUTE, None, false)
        });
        state.assert_bounded(110);
        assert!(
            state.input >= 50 && state.checkpoint >= 50,
            "pass {pass}: {state:?}"
        );
        let migrated = migrated_grok_prints(home.path());
        assert!(
            migrated > prev,
            "pass {pass} made zero progress ({prev} -> {migrated}): {state:?}"
        );
        prev = migrated;
        if migrated == 17 {
            assert_eq!(state.recorded(), (110, 110), "{state:?}");
            converged = true;
            break;
        }
    }
    assert!(
        converged,
        "5 legacy + 12 orphans did not converge under max_files=3"
    );
    read(home.path(), at + 13 * MINUTE, None, false).assert_exact(110);
}

#[test]
fn grok_gaps_h2e_changed_legacy_standalone_and_failing_earlier_orphan_never_overcount() {
    use aac_usage::read::grok::with_scan_fixture;

    let at = now();
    let home = tempfile::tempdir().expect("changed legacy standalone home");
    let copied = grok_turn("orphan-owned-turn", at - HOUR, 100, 0, 0);
    grok_session(
        home.path(),
        "a-plain",
        vec![grok_turn("plain-initial", at - HOUR, 10, 0, 0)],
    );
    fork(
        home.path(),
        "z-orphan",
        "gone-root",
        vec![
            copied.clone(),
            grok_turn("orphan-extra", at - HOUR, 5, 0, 0),
        ],
    );
    read(home.path(), at, None, false).assert_exact(115);
    assert_eq!(legacy_grok_prints(home.path()), 2);
    grok_session(
        home.path(),
        "a-plain",
        vec![grok_turn("plain-initial", at - HOUR, 10, 0, 0), copied],
    );
    let cut1 = with_scan_fixture(Some(1), None, || {
        read(home.path(), at + MINUTE, None, false)
    });
    cut1.assert_bounded(115);
    assert_eq!(
        cut1.recorded(),
        (115, 115),
        "changed legacy standalone must wait for unread legacy orphan: {cut1:?}"
    );
    assert!(!cut1.complete(), "{cut1:?}");
    assert_eq!(
        migrated_grok_prints(home.path()),
        1,
        "unchanged legacy orphan must migrate under repeated max_files=1 cut"
    );
    let cut2 = with_scan_fixture(Some(1), None, || {
        read(home.path(), at + 2 * MINUTE, None, false)
    });
    cut2.assert_bounded(115);
    assert_eq!(cut2.recorded(), (115, 115), "{cut2:?}");
    assert!(!cut2.complete(), "{cut2:?}");
    let cut3 = with_scan_fixture(Some(2), None, || {
        read(home.path(), at + 3 * MINUTE, None, false)
    });
    assert_eq!(cut3.recorded(), (115, 115), "{cut3:?}");
    assert_eq!(migrated_grok_prints(home.path()), 2);
    read(home.path(), at + 4 * MINUTE, None, false).assert_exact(115);

    let home = tempfile::tempdir().expect("failing earlier orphan home");
    let shared = grok_turn("shared-between-orphans", at - HOUR, 80, 0, 0);
    let first = fork(home.path(), "a-first", "gone-a", vec![shared.clone()]);
    fork(
        home.path(),
        "b-second",
        "gone-b",
        vec![shared.clone(), grok_turn("second-own", at - HOUR, 12, 0, 0)],
    );
    read(home.path(), at, None, false).assert_exact(92);
    assert_eq!(legacy_grok_prints(home.path()), 2);
    fs::write(first.join("usage.json"), "{").expect("break earlier orphan");
    let held = read(home.path(), at + MINUTE, None, false);
    held.assert_bounded(92);
    assert_eq!(held.recorded(), (92, 92), "{held:?}");
    assert!(!held.complete(), "{held:?}");
    fork(home.path(), "a-first", "gone-a", vec![shared]);
    read(home.path(), at + 2 * MINUTE, None, false).assert_exact(92);
}

#[test]
fn grok_gaps_sol_h1_partial_read_and_opaque_failure_never_double_count_copy() {
    let at = now();

    let home = tempfile::tempdir().expect("partial read copy home");
    let shared = grok_turn("partial-shared-turn", at - HOUR, 100, 0, 0);
    let first = home.path().join(".grok/agent-host/sessions/a-partial");
    fs::create_dir_all(&first).expect("create partial dir");
    fs::write(
        first.join("usage.json"),
        json!({
            "sessionId": "a-partial",
            "turns": [shared.clone(), {"turnId": "broken-missing-ended-at"}]
        })
        .to_string(),
    )
    .expect("write partial usage");
    let seeded = read(home.path(), at, None, false);
    assert_eq!(seeded.recorded(), (100, 100), "{seeded:?}");
    assert!(!seeded.complete(), "{seeded:?}");
    fs::write(first.join("usage.json"), "{").expect("corrupt partial file");
    grok_session(home.path(), "b-copy", vec![shared.clone()]);
    let held = read(home.path(), at + MINUTE, None, false);
    held.assert_bounded(100);
    assert_eq!(
        held.recorded(),
        (100, 100),
        "corrupted partial-read session plus standalone copy must not double count: {held:?}"
    );
    assert!(!held.complete(), "{held:?}");
    grok_session(home.path(), "a-partial", vec![shared]);
    read(home.path(), at + 2 * MINUTE, None, false).assert_exact(100);

    let home = tempfile::tempdir().expect("opaque legacy failure copy home");
    let shared = grok_turn("opaque-shared-turn", at - HOUR, 100, 0, 0);
    let legacy = grok_session(home.path(), "a-legacy", vec![shared.clone()]);
    read(home.path(), at, None, false).assert_exact(100);
    assert_eq!(legacy_grok_prints(home.path()), 1);
    fs::write(legacy.join("usage.json"), "{").expect("corrupt opaque legacy file");
    grok_session(home.path(), "b-copy", vec![shared.clone()]);
    let held = read(home.path(), at + MINUTE, None, false);
    held.assert_bounded(100);
    assert_eq!(
        held.recorded(),
        (100, 100),
        "corrupted opaque legacy file plus standalone copy must not double count: {held:?}"
    );
    assert!(!held.complete(), "{held:?}");
    grok_session(home.path(), "a-legacy", vec![shared]);
    read(home.path(), at + 2 * MINUTE, None, false).assert_exact(100);
}

#[test]
fn grok_gaps_sol_h2_disjoint_legacy_orphans_and_changed_donor_progress_under_cut() {
    use aac_usage::read::grok::with_scan_fixture;

    let at = now();
    let home = tempfile::tempdir().expect("two legacy orphans home");
    fork(
        home.path(),
        "a-orphan",
        "gone-a",
        vec![grok_turn("orphan-a-turn", at - HOUR, 100, 0, 0)],
    );
    fork(
        home.path(),
        "z-orphan",
        "gone-z",
        vec![grok_turn("orphan-z-turn", at - HOUR, 25, 0, 0)],
    );
    read(home.path(), at, None, false).assert_exact(125);
    assert_eq!(legacy_grok_prints(home.path()), 2);
    let p1 = with_scan_fixture(Some(1), None, || {
        read(home.path(), at + MINUTE, None, false)
    });
    assert_eq!(p1.recorded(), (125, 125), "{p1:?}");
    assert!(!p1.complete(), "{p1:?}");
    assert_eq!(
        migrated_grok_prints(home.path()),
        1,
        "first legacy orphan must migrate under max_files=1"
    );
    let p2 = with_scan_fixture(Some(1), None, || {
        read(home.path(), at + 2 * MINUTE, None, false)
    });
    assert_eq!(p2.recorded(), (125, 125), "{p2:?}");
    assert_eq!(
        migrated_grok_prints(home.path()),
        2,
        "second legacy orphan must migrate under max_files=1"
    );
    read(home.path(), at + 3 * MINUTE, None, false).assert_exact(125);

    let home = tempfile::tempdir().expect("changed legacy donor disjoint home");
    grok_session(
        home.path(),
        "a-plain",
        vec![grok_turn("plain-initial", at - HOUR, 10, 0, 0)],
    );
    fork(
        home.path(),
        "z-orphan",
        "gone-root",
        vec![
            grok_turn("orphan-turn-1", at - HOUR, 100, 0, 0),
            grok_turn("orphan-turn-2", at - HOUR, 5, 0, 0),
        ],
    );
    read(home.path(), at, None, false).assert_exact(115);
    assert_eq!(legacy_grok_prints(home.path()), 2);
    grok_session(
        home.path(),
        "a-plain",
        vec![
            grok_turn("plain-initial", at - HOUR, 10, 0, 0),
            grok_turn("plain-disjoint-new", at - HOUR, 40, 0, 0),
        ],
    );
    let p1 = with_scan_fixture(Some(1), None, || {
        read(home.path(), at + MINUTE, None, false)
    });
    p1.assert_bounded(155);
    assert_eq!(p1.recorded(), (115, 115), "{p1:?}");
    assert_eq!(
        migrated_grok_prints(home.path()),
        1,
        "unchanged legacy orphan must migrate ahead of changed legacy standalone under max_files=1"
    );
    let p2 = with_scan_fixture(Some(1), None, || {
        read(home.path(), at + 2 * MINUTE, None, false)
    });
    assert_eq!(p2.recorded(), (155, 155), "{p2:?}");
    assert_eq!(migrated_grok_prints(home.path()), 2);
    read(home.path(), at + 3 * MINUTE, None, false).assert_exact(155);
}

#[test]
fn grok_gaps_sol_h3_opaque_retirement_exact_cut_with_clean_saved_peer_makes_progress() {
    use aac_usage::read::grok::with_scan_fixture;

    let at = now();
    let home = tempfile::tempdir().expect("exact cut opaque retirement home");
    let deleted = grok_session(
        home.path(),
        "a-deleted",
        vec![grok_turn("del-turn", at - HOUR, 100, 0, 0)],
    );
    let legacy = grok_session(
        home.path(),
        "b-legacy",
        vec![grok_turn("leg-turn", at - HOUR, 150, 0, 0)],
    );
    let shared = grok_turn("saved-shared-turn", at - HOUR, 80, 0, 0);
    grok_session(home.path(), "c-saved", vec![shared.clone()]);
    wait_for_settled_grok_writes(home.path());
    read(home.path(), at, None, false).assert_exact(330);
    let del_key = aac_usage::util::filekey(
        "grok",
        &fs::canonicalize(deleted.join("usage.json")).expect("deleted usage path"),
    );
    let leg_key = aac_usage::util::filekey(
        "grok",
        &fs::canonicalize(legacy.join("usage.json")).expect("legacy usage path"),
    );
    assert_eq!(
        legacy_grok_prints_matching(home.path(), |key| key == del_key || key == leg_key),
        2
    );
    assert_eq!(migrated_grok_prints(home.path()), 1);
    fs::remove_dir_all(&deleted).expect("delete opaque legacy session");
    grok_session(
        home.path(),
        "d-new",
        vec![shared, grok_turn("new-own-turn", at - HOUR, 20, 0, 0)],
    );
    let p1 = with_scan_fixture(Some(2), None, || {
        read(home.path(), at + MINUTE, None, false)
    });
    p1.assert_bounded(350);
    assert!(p1.input >= 230 && p1.checkpoint >= 230, "{p1:?}");
    assert!(!p1.complete(), "{p1:?}");
    assert_eq!(
        migrated_grok_prints(home.path()),
        2,
        "b-legacy must not be discarded when c-saved cannot fit in max_files=2: {p1:?}"
    );
    let p2 = with_scan_fixture(Some(2), None, || {
        read(home.path(), at + 2 * MINUTE, None, false)
    });
    assert_eq!(p2.recorded(), (250, 250), "{p2:?}");
    assert_eq!(migrated_grok_prints(home.path()), 3);
    read(home.path(), at + 3 * MINUTE, None, false).assert_exact(250);
}

#[test]
fn grok_gaps_sol_h4_untouched_legacy_and_new_standalone_matches_ar40_order() {
    use aac_usage::read::grok::with_scan_fixture;

    let at = now();
    let home = tempfile::tempdir().expect("untouched ar40 parity home");
    grok_session(
        home.path(),
        "a-legacy",
        vec![grok_turn("legacy-turn", at - HOUR, 100, 0, 0)],
    );
    read(home.path(), at, None, false).assert_exact(100);
    assert_eq!(legacy_grok_prints(home.path()), 1);
    grok_session(
        home.path(),
        "b-new",
        vec![grok_turn("new-turn", at - HOUR, 20, 0, 0)],
    );
    let p1 = with_scan_fixture(Some(1), None, || {
        read(home.path(), at + MINUTE, None, false)
    });
    assert_eq!(
        p1.recorded(),
        (120, 120),
        "untouched home must publish new standalone first under max_files=1 like AR40: {p1:?}"
    );
    assert!(!p1.complete(), "{p1:?}");
    assert_eq!(migrated_grok_prints(home.path()), 1);
    let p2 = with_scan_fixture(Some(1), None, || {
        read(home.path(), at + 2 * MINUTE, None, false)
    });
    assert_eq!(p2.recorded(), (120, 120), "{p2:?}");
    assert_eq!(migrated_grok_prints(home.path()), 2);
    read(home.path(), at + 3 * MINUTE, None, false).assert_exact(120);
}

#[cfg(all(
    target_os = "linux",
    feature = "linux-jemalloc",
    not(feature = "memory-twin")
))]
#[path = "grok_packed_budget.rs"]
mod packed_budget;
