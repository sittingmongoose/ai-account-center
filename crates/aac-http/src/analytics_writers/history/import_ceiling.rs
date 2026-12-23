#![cfg(test)]
use super::*;
use std::fs;
use std::time::{Duration, UNIX_EPOCH};

pub(in crate::analytics_writers) struct Import<'a> {
    pub store: &'a Engine,
    pub computer: &'a str,
    pub tool: &'a str,
    pub home: &'a Path,
    pub env: aac_usage::discover::Env,
    pub frame: usize,
}

pub(in crate::analytics_writers) struct Pass {
    pub request: usize,
    pub answer: usize,
    pub by_ledger: bool,
    pub complete: bool,
}

impl Import<'_> {
    fn source(&self) -> Source<'_> {
        Source {
            computer: self.computer,
            tool: self.tool,
            epoch: 0,
        }
    }

    pub fn saved(&self) -> Option<Vec<u8>> {
        analytics_cache::get(self.store, &self.source().checkpoint()).expect("read checkpoint")
    }

    pub fn save(&self, checkpoint: &[u8]) {
        analytics_cache::put(self.store, &self.source().checkpoint(), checkpoint)
            .expect("save checkpoint");
    }

    pub fn done(&self) -> bool {
        self.source().done(self.store).expect("completion marker")
    }

    pub fn pass(&self, now: i64, phase: &mut dyn FnMut()) -> Pass {
        let source = self.source();
        let (cache, sent) = source.load_sent(self.store).expect("checkpoint");
        let args = super::super::scan_request(
            &[self.tool.to_owned()],
            LOOKBACK,
            json!({}),
            false,
            None,
            false,
        );
        let request = source.request(self.store, &cache, args, now);
        let (packed, ledger) = carried(request.as_ref(), self.tool);
        let text = request
            .expect("the request fits its limit")
            .text
            .get()
            .to_owned();
        phase();
        let answer = aac_usage::protocol::scan_persistent_bounded_bytes(
            aac_usage::protocol::parse_request(text.as_bytes()).expect("agent request"),
            self.home,
            &self.env,
            self.frame,
        );
        phase();
        let (request, answered) = (text.len(), answer.len());
        drop(text);
        let complete = source.conclude(
            self.store,
            Scanned {
                cache,
                sent,
                packed,
                ledger,
                answer: Ok(answer),
                limited: false,
            },
            &mut Attempts::default(),
            Live::default(),
            now,
            &ResolverPricing::new(self.home),
        );
        phase();
        Pass {
            request,
            answer: answered,
            by_ledger: ledger,
            complete,
        }
    }
}

const SESSIONS: u32 = 60;
const PAGE_BYTES: usize = 16 * 1024;

struct Fixture {
    home: tempfile::TempDir,
    store: Engine,
    now: i64,
    used: i64,
}

impl Fixture {
    fn new() -> Self {
        let home = tempfile::tempdir().expect("fixture home");
        let store = aac_store::ops::open_engine(
            home.path().join("store").to_str().expect("store path"),
            None,
            None,
        )
        .expect("open store");
        let now = aac_store::engine::now_ms() as i64;
        let used = (now - 60 * super::super::DAY).div_euclid(3_600_000) * 3_600_000;
        let folder = home.path().join(".omp/agent/sessions/-home-fixture");
        fs::create_dir_all(&folder).expect("session folder");
        for index in 0..SESSIONS {
            let id = format!("01a10000-0000-7000-8000-{index:012x}");
            let header = json!({"type":"session","id":id,"cwd":"/home/fixture"});
            let turn = json!({"type":"message","timestamp":used,"message":{"role":"assistant",
                "model":"fixture-model","provider":"fixture-provider",
                "usage":{"input":10,"output":1,"cacheRead":0,"cacheWrite":0}}});
            let path = folder.join(format!("2026-10-20T10-00-00-000Z_{id}.jsonl"));
            fs::write(&path, format!("{header}\n{turn}\n")).expect("session file");
            fs::File::options()
                .write(true)
                .open(&path)
                .expect("session file")
                .set_modified(UNIX_EPOCH + Duration::from_millis(used as u64))
                .expect("session time");
        }
        Fixture {
            home,
            store,
            now,
            used,
        }
    }

    fn import(&self) -> Import<'_> {
        Import {
            store: &self.store,
            computer: "ubuntu",
            tool: "omp",
            home: self.home.path(),
            env: aac_usage::discover::Env::from([
                (
                    "HOME".into(),
                    self.home.path().to_string_lossy().into_owned(),
                ),
                (
                    "CCS_HOME".into(),
                    self.home.path().join("ccs").to_string_lossy().into_owned(),
                ),
                ("PATH".into(), String::new()),
            ]),
            frame: PAGE_BYTES,
        }
    }

    fn input(&self) -> u64 {
        let range = aac_store::ops::call(
            &self.store,
            "activityRange",
            &json!({"fromMs": self.used, "toMs": self.used + 3_600_000}).to_string(),
        )
        .expect("stored hour");
        range["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| row[5].as_u64())
            .sum()
    }

    fn finish(&self) -> usize {
        let import = self.import();
        for pass in 1..=usize::from(MAX_ATTEMPTS) {
            let read = import.pass(self.now, &mut || ());
            assert!(read.answer <= PAGE_BYTES && read.request < scan_state::REQUEST_BYTES);
            assert!(!read.by_ledger, "a small import carries its prints whole");
            if read.complete {
                assert!(import.done());
                assert!(import.saved().is_none(), "a finished import leaves nothing");
                return pass;
            }
        }
        panic!("the import did not finish within its passes");
    }
}

#[test]
fn an_import_in_pages_counts_every_session_once() {
    let fixture = Fixture::new();
    assert!(fixture.finish() > 2, "the fixture pages");
    assert_eq!(fixture.input(), u64::from(SESSIONS) * 10);
}

#[test]
fn an_import_begun_by_an_older_version_continues() {
    let fixture = Fixture::new();
    let import = fixture.import();
    assert!(!import.pass(fixture.now, &mut || ()).complete);
    let begun = scan_state::Cache::decode(&import.saved().expect("begun")).expect("decode");
    let held = begun.fingerprints.count();
    assert!(held > 0 && held < SESSIONS as usize, "{held}");
    import.save(&begun.encode_as_older_versions().expect("older form"));
    assert!(!import.pass(fixture.now, &mut || ()).complete);
    let continued = scan_state::Cache::decode(&import.saved().expect("continued")).expect("decode");
    assert!(
        continued.fingerprints.count() > held,
        "the files the older version read stay read"
    );
    fixture.finish();
    assert_eq!(fixture.input(), u64::from(SESSIONS) * 10);
}

#[test]
fn an_older_version_that_finds_a_packed_import_counts_every_session_once() {
    let fixture = Fixture::new();
    let import = fixture.import();
    assert!(!import.pass(fixture.now, &mut || ()).complete);
    let mut document: Value =
        serde_json::from_slice(&import.saved().expect("begun")).expect("checkpoint json");
    assert!(
        document
            .as_object_mut()
            .expect("checkpoint object")
            .shift_remove("packedPrints")
            .is_some()
    );
    assert_eq!(document["_nativeRevision"], 1);
    assert_eq!(document["fingerprints"], json!({"omp": {}}));
    import.save(document.to_string().as_bytes());
    fixture.finish();
    assert_eq!(fixture.input(), u64::from(SESSIONS) * 10);
}

#[test]
fn an_answer_that_did_not_read_the_carried_prints_never_completes() {
    let answer = json!({
        "version": 2, "reader": {"name": "aac-usage-scan"}, "truncated": false,
        "rows": [], "srows": [], "discovery": {"kinds": {}},
        "kinds": {"omp": {"state": "ok", "fingerprints": {}}},
    });
    for (packed, ledger, completes) in [
        (false, false, true),
        (true, false, false),
        (false, true, false),
    ] {
        let fixture = Fixture::new();
        let import = fixture.import();
        let complete = import.source().conclude(
            &fixture.store,
            Scanned {
                cache: scan_state::Cache::default(),
                sent: None,
                packed,
                ledger,
                answer: Ok(serde_json::to_vec(&answer).expect("answer bytes")),
                limited: false,
            },
            &mut Attempts::default(),
            Live::default(),
            fixture.now,
            &ResolverPricing::new(fixture.home.path()),
        );
        assert_eq!(complete, completes, "packed {packed}, ledger {ledger}");
    }
}
