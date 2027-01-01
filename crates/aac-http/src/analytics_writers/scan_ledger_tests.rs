use super::*;
use aac_usage::ledger::{BUCKETS, Buckets, Digests, SENT_BUDGET_BYTES};
use serde_json::json;
use std::time::Instant;

pub(super) const KIND: &str = "omp";
const INSTANCE: &str = "fixture-instance";
const NOW: i64 = 1_797_600_000_000;
pub(super) const SETTLED_BEFORE: u64 = 1_797_500_000_000;

struct Hex(u64);

impl Hex {
    fn next(&mut self, digits: usize) -> String {
        let mut out = String::with_capacity(digits);
        while out.len() < digits {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            out.push_str(&format!("{:016x}", self.0));
        }
        out.truncate(digits);
        out
    }
}

pub(super) fn real_size_prints(count: usize) -> Fingerprints {
    let mut hex = Hex(0x9e37_79b9_7f4a_7c15);
    let prints: serde_json::Map<String, Value> = (0..count)
        .map(|index| {
            let head = hex.next(64);
            let tail = if index % 4 == 0 {
                hex.next(64)
            } else {
                head.clone()
            };
            let size = 200 + (index * 7919) % 400_000;
            let at = 1_797_000_000_000 + index as i64 * 1_000;
            let print = json!({
                "newestUsageMs": at, "size": size, "mtimeMs": at, "head": head, "tail": tail,
                "msgThrough": size, "msgHead": head, "pathKey": hex.next(64),
                "fileIdentity": format!("2e:{:x}", 0x79f_0000 + index),
                "appendState": {"head": head, "tail": tail, "parser": {"model": "fixture-model",
                    "provider": "fixture-provider", "previous": null, "sessionDigest": hex.next(16),
                    "prefixHash": null}},
                "settledCheckedSlot": 2_995_949,
            });
            (hex.next(64), print)
        })
        .collect();
    Fingerprints::from_value(&json!({ KIND: prints }))
}

fn kind_requests(fingerprints: &Fingerprints) -> Requests {
    let kinds = [KIND.to_owned()];
    let args = super::super::scan_request(&kinds, 0, json!({}), false, None, true);
    let settled = HashMap::from([(KIND.to_owned(), SETTLED_BEFORE)]);
    Requests::new(args, &kinds, fingerprints, &settled, NOW).per_kind()
}

fn the_ask(args: &ScanArgs) -> Value {
    args.value()["fingerprints"]["_store"]["settledLedger"][KIND].clone()
}

fn packed_per_print(fingerprints: &Fingerprints) -> f64 {
    let prints = fingerprints.get(KIND).expect("prints");
    let refs: Vec<(&Arc<str>, &Print)> = prints.iter().collect();
    pack_settled(&refs[..4_000]).expect("pack").len() as f64 / 4_000.0
}

struct Agent {
    held: Buckets,
    writable: bool,
    echoes_next: bool,
}

impl Agent {
    fn answer(&mut self, ask: &Value) -> Value {
        let digests =
            Digests::from_wire(ask["digests"].as_str().expect("digests")).expect("digests");
        let sent = ask
            .get("sent")
            .map(|sent| Buckets::from_wire(sent.as_str().expect("sent")).expect("sent"));
        let mut held = Buckets::default();
        for bucket in 0..BUCKETS {
            let was_sent = sent.is_some_and(|sent| sent.contains(bucket));
            if digests.get(bucket) == 0 || self.writable && (was_sent || self.held.contains(bucket))
            {
                held.insert(bucket);
            }
        }
        self.held = held;
        let mut ack = json!({"id": ask["id"], "digests": ask["digests"], "held": held.to_wire()});
        if let Some(sent) = sent {
            ack["sent"] = json!(sent.to_wire());
        }
        if let Some(next) = ask.get("next").filter(|_| self.echoes_next) {
            ack["next"] = next.clone();
        }
        json!({ "settledLedger": ack })
    }
}

struct Fill {
    requests: Vec<usize>,
    sent: Vec<Buckets>,
    build_secs: f64,
}

fn fill(fingerprints: &Fingerprints, writable: bool, limit: usize) -> Fill {
    fill_with(fingerprints, writable, true, limit)
}

fn fill_with(fingerprints: &Fingerprints, writable: bool, echoes_next: bool, limit: usize) -> Fill {
    let requests = kind_requests(fingerprints);
    let batch = [KIND.to_owned()];
    let mut agent = Agent {
        held: Buckets::default(),
        writable,
        echoes_next,
    };
    let mut state: Option<Value> = None;
    let mut out = Fill {
        requests: Vec::new(),
        sent: Vec::new(),
        build_secs: 0.0,
    };
    for pass in 1..=limit {
        let ledger = Ledger::of(INSTANCE, state.as_ref());
        let started = Instant::now();
        let args = requests.args(&batch, fingerprints, Some(&ledger));
        out.build_secs += started.elapsed().as_secs_f64();
        let args = args.unwrap_or_else(|| {
            panic!(
                "pass {pass}: no request fits, so the scan is skipped (requests so far {:?})",
                out.requests
            )
        });
        let bytes = args.text.get().len();
        assert!(bytes <= REQUEST_BYTES, "pass {pass}: {bytes} B");
        out.requests.push(bytes);
        let ask = the_ask(&args);
        out.sent.push(
            ask.get("sent")
                .and_then(Value::as_str)
                .and_then(Buckets::from_wire)
                .unwrap_or_default(),
        );
        if ask.get("sent").is_some() && ask.get("packed").is_none() {
            return out;
        }
        state = Some(agent.answer(&ask));
    }
    out
}

#[test]
fn a_first_contact_past_the_request_cap_fills_the_ledger_over_scans() {
    for count in [45_000usize, 67_500] {
        let fingerprints = real_size_prints(count);
        let per_print = packed_per_print(&fingerprints);
        assert!(
            (180.0..=200.0).contains(&per_print),
            "{count}: prints pack to {per_print:.1} B, not the live Store's ~190 B"
        );
        let today = kind_requests(&fingerprints).args(&[KIND.to_owned()], &fingerprints, None);
        assert!(
            today.is_none(),
            "{count}: today's request fits, so this is not past the cap"
        );
        let filled = fill(&fingerprints, true, 40);
        println!(
            "{count} real-size settled prints ({per_print:.1} B packed each): first fill in {} passes, request bytes per pass {:?}, central request building {:.2} s in all",
            filled.requests.len(),
            filled.requests,
            filled.build_secs
        );
        assert!(
            filled.requests.len() < 40,
            "{count}: the ledger never filled: {:?}",
            filled.requests
        );
        let steady = *filled.requests.last().expect("a pass");
        assert!(steady < 16 * 1024, "{count}: steady request {steady} B");
    }
}

#[test]
fn a_first_contact_that_fits_asks_in_todays_form() {
    let fingerprints = real_size_prints(10_600);
    let requests = kind_requests(&fingerprints);
    let batch = [KIND.to_owned()];
    let ledger = Ledger::of(INSTANCE, None);
    let args = requests
        .args(&batch, &fingerprints, Some(&ledger))
        .expect("today's request fits");
    let ask = the_ask(&args);
    assert!(ask.get("sent").is_none(), "{ask}");
    assert!(args.value()["fingerprints"]["_store"]["settledPacked"][KIND].is_string());
    assert!(args.ledger.is_empty());
}

#[test]
fn an_unwritable_ledger_store_still_visits_every_bucket() {
    let fingerprints = real_size_prints(20_000);
    let settled_json: usize = fingerprints
        .get(KIND)
        .expect("prints")
        .iter()
        .map(|(key, print)| key.len() + print.text().len() + 6)
        .sum();
    let rounds = settled_json.div_ceil(SENT_BUDGET_BYTES) + 2;
    for writable in [true, false] {
        let filled = fill(&fingerprints, writable, rounds + 2);
        let mut visited = Buckets::default();
        for sent in &filled.sent {
            for bucket in sent.iter() {
                visited.insert(bucket);
            }
        }
        println!(
            "writable {writable}: {} passes, {} buckets sent at least once, requests {:?}",
            filled.requests.len(),
            visited.iter().count(),
            filled.requests
        );
        assert_eq!(
            visited,
            Buckets::all(),
            "writable {writable}: every bucket is sent within {} passes",
            rounds + 2
        );
        if writable {
            assert!(filled.requests.len() <= rounds, "{:?}", filled.requests);
        }
    }
}

fn uneven_prints() -> Fingerprints {
    let mut hex = Hex(0x2545_f491_4f6c_dd1d);
    let mut prints = serde_json::Map::new();
    for bucket in 0..BUCKETS {
        let count = match bucket {
            0..36 => 150,
            255 => 40,
            _ => 400,
        };
        for index in 0..count {
            let head = hex.next(64);
            let at = 1_797_000_000_000 + (bucket * 1_000 + index) as i64 * 1_000;
            let size = 200 + (index * 7919) % 400_000;
            let print = json!({
                "newestUsageMs": at, "size": size, "mtimeMs": at, "head": head, "tail": head,
                "msgThrough": size, "msgHead": head, "pathKey": format!("{bucket:02x}{}", hex.next(62)),
                "fileIdentity": format!("2e:{:x}", 0x7a0_0000 + bucket * 1_000 + index),
                "appendState": {"head": head, "tail": head, "parser": {"model": "fixture-model",
                    "provider": "fixture-provider", "previous": null, "sessionDigest": hex.next(16),
                    "prefixHash": null}},
                "settledCheckedSlot": 2_995_949,
            });
            prints.insert(hex.next(64), print);
        }
    }
    Fingerprints::from_value(&json!({ KIND: prints }))
}

fn passes_to_visit_all(sent: &[Buckets]) -> Option<usize> {
    let mut visited = Buckets::default();
    sent.iter()
        .position(|sent| {
            for bucket in sent.iter() {
                visited.insert(bucket);
            }
            visited == Buckets::all()
        })
        .map(|index| index + 1)
}

#[test]
fn an_unwritable_ledger_store_visits_uneven_buckets_within_twice_the_packed_passes() {
    let fingerprints = uneven_prints();
    let prints = fingerprints.get(KIND).expect("prints");
    let mut sizes = vec![0usize; BUCKETS];
    for (key, print) in prints.iter() {
        let path_key = print.fields().path_key.expect("pathKey");
        let path_key: String = serde_json::from_str(path_key.get()).expect("pathKey");
        sizes[usize::from_str_radix(&path_key[..2], 16).expect("hex")] +=
            key.len() + 2 + print.text().len() + 2;
    }
    let total: usize = sizes.iter().sum();
    let largest = sizes.iter().copied().max().expect("buckets");
    assert!(largest <= SENT_BUDGET_BYTES, "{largest} B");
    let packed = total.div_ceil(SENT_BUDGET_BYTES);
    let bound = 2 * packed - 1;
    let writable = fill(&fingerprints, true, bound + 4);
    let unwritable = fill(&fingerprints, false, bound + 4);
    let writable_passes = passes_to_visit_all(&writable.sent);
    let unwritable_passes = passes_to_visit_all(&unwritable.sent);
    let first_sent = |fill: &Fill| -> Vec<(Option<usize>, Option<usize>, usize)> {
        fill.sent
            .iter()
            .take(4)
            .map(|sent| (sent.iter().next(), sent.iter().last(), sent.iter().count()))
            .collect()
    };
    println!(
        "uneven buckets, {total} B in all, {packed} budgets: writable visits all in {writable_passes:?} of {} passes, unwritable in {unwritable_passes:?}; first sent (first, last, count) writable {:?} unwritable {:?}",
        writable.requests.len(),
        first_sent(&writable),
        first_sent(&unwritable)
    );
    let writable_passes = writable_passes.expect("the writable store visits every bucket");
    assert!(
        writable_passes <= packed + 2,
        "writable {writable_passes} passes against {packed} budgets"
    );
    let old_writable = fill_with(&fingerprints, true, false, bound + 4);
    let old_unwritable = fill_with(&fingerprints, false, false, bound + 4);
    let old_visited = |fill: &Fill| {
        let mut visited = Buckets::default();
        for sent in &fill.sent {
            for bucket in sent.iter() {
                visited.insert(bucket);
            }
        }
        visited.iter().count()
    };
    println!(
        "an agent without the echo: writable visits all in {:?} of {} passes, unwritable visits {}/256 in {} passes",
        passes_to_visit_all(&old_writable.sent),
        old_writable.requests.len(),
        old_visited(&old_unwritable),
        old_unwritable.sent.len()
    );
    assert_eq!(
        (
            passes_to_visit_all(&old_writable.sent),
            old_writable.requests.len()
        ),
        (Some(writable_passes), writable.requests.len()),
        "a writable store fills in the same passes with and without the echo"
    );
    let unwritable_passes = unwritable_passes.unwrap_or_else(|| {
        let mut visited = Buckets::default();
        for sent in &unwritable.sent {
            for bucket in sent.iter() {
                visited.insert(bucket);
            }
        }
        panic!(
            "the unwritable store visited {}/256 buckets in {} passes",
            visited.iter().count(),
            unwritable.sent.len()
        )
    });
    assert!(
        unwritable_passes <= bound && unwritable_passes <= 2 * writable_passes,
        "unwritable {unwritable_passes} passes against the bound {bound} and writable {writable_passes}"
    );
}
