use super::{
    AGENT_REPLY_CAP, GROK_FORK, GROK_GRANDCHILD, GROK_OTHER, GROK_PARENT, GROK_TAIL_ROOT,
    grok_checkpoint_input, grok_input, grok_pass_with, grok_session, grok_settle, grok_source,
    grok_stamped_hours, grok_store, grok_turn,
};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

const HOUR: i64 = 3_600_000;
const MINUTE: i64 = 60_000;

#[derive(Debug)]
struct Reading {
    input: u64,
    checkpoint: u64,
    state: String,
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
    let activity = {
        let store = grok_store(home);
        grok_pass_with(&store, home, at, &["grok"], cap, messages)
    };
    Reading {
        input: grok_input(&activity),
        checkpoint: grok_checkpoint_input(home),
        state: grok_source(&activity)["state"].as_str().unwrap().into(),
    }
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
        let total = 135 + unrelated;
        assert!(
            after.iter().all(|pass| pass.input >= total
                && pass.checkpoint >= total
                && (!pass.complete() || pass.recorded() == (total, total))),
            "cap {cap:?}, {unrelated} independent tokens, orphan present: {after:?}"
        );
        after.last().unwrap().assert_exact(total);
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
        let sessions = aac_usage::util::realpath(home.path()).join(".grok/agent-host/sessions");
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
        after.last().unwrap().assert_exact(195);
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
