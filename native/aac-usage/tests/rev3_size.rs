use aac_usage::discover::Env;
use aac_usage::{protocol, util};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64
}

fn codex_text(session: &str) -> String {
    let stamp = util::iso_from_ms(now_ms() - 3_600_000);
    [
        json!({"timestamp": stamp, "type": "session_meta", "payload": {"id": session, "model_provider": "openai", "cwd": "/home/u/p"}}),
        json!({"timestamp": stamp, "type": "turn_context", "payload": {"model": "gpt-6.1-sol"}}),
        json!({"timestamp": stamp, "type": "event_msg", "payload": {"type": "token_count", "info": {
            "total_token_usage": {"input_tokens": 100, "output_tokens": 10},
            "last_token_usage": {"input_tokens": 100, "output_tokens": 10}}}}),
    ]
    .iter()
    .map(Value::to_string)
    .collect::<Vec<_>>()
    .join("\n")
        + "\n"
}

fn omp_text(id: &str) -> String {
    json!({"type": "message", "id": id, "timestamp": now_ms() - 3_600_000,
        "message": {"role": "assistant", "model": "fixture-model", "provider": "fixture-provider",
        "usage": {"input": 100, "output": 10, "cacheRead": 0, "cacheWrite": 0}}})
    .to_string()
        + "\n"
}

fn put(path: PathBuf, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn make(home: &Path) {
    for index in 0..4_000 {
        let day = home.join(format!(
            ".codex/sessions/2026/{:02}/{:02}",
            1 + index / 1000,
            1 + index % 25
        ));
        put(
            day.join(format!("rollout-2026-01-01T00-00-00-own{index:05}.jsonl")),
            &codex_text(&format!("own{index:05}")),
        );
    }
    for repo in 0..25 {
        let root = home.join(format!("code/repository-number-{repo:02}"));
        fs::create_dir_all(root.join(".git")).unwrap();
        for part in 0..40 {
            let folder = root.join(format!("source-part-{part:02}"));
            fs::create_dir_all(folder.join("inner")).unwrap();
            for file in 0..30 {
                fs::write(folder.join(format!("module_{file:02}.txt")), "x").unwrap();
            }
        }
    }
    for experiment in 0..300 {
        let base = home.join(format!(
            "PM-Experiments/2026-12-{:02}-experiment-{experiment:03}",
            1 + experiment % 28
        ));
        for lane in 0..4 {
            for work in 0..5 {
                fs::create_dir_all(base.join(format!("lane-{lane}/work-{work}/out"))).unwrap();
            }
        }
        put(
            base.join("omp/agent/sessions/-home-u-proj")
                .join("2026-12-24T00-00-00_a.jsonl"),
            &omp_text(&format!("e{experiment}")),
        );
        put(
            base.join("codex/sessions/2026/12/24")
                .join(format!("rollout-2026-12-24T00-00-00-lab{experiment:03}.jsonl")),
            &codex_text(&format!("lab{experiment:03}")),
        );
    }
    for lab in 0..40 {
        put(
            home.join(format!(
                "work/lab-{lab:02}/codex/sessions/rollout-2026-12-24T00-00-00-work{lab:02}.jsonl"
            )),
            &codex_text(&format!("work{lab:02}")),
        );
    }
}

fn pass(home: &Path, ccs: &Path, label: &str) {
    for kind in ["codex", "omp"] {
        let request = protocol::parse_request(
            json!({"kinds": [kind], "minDateMs": 0, "fingerprints": {}, "messages": false, "cwd": false, "deadlineMs": 90_000})
                .to_string()
                .as_bytes(),
        )
        .unwrap();
        let env = Env::from([("CCS_HOME".to_string(), ccs.to_string_lossy().into_owned())]);
        let started = Instant::now();
        let answer = protocol::scan_persistent(&request, home, &env);
        let elapsed = started.elapsed().as_millis();
        let k = &answer["kinds"][kind];
        println!(
            "DIAG size {label} kind={kind} ms={elapsed} rows={} partial={} optionalLimited={} searchLimit={} state={}",
            answer["rows"].as_array().map_or(0, Vec::len),
            k["partial"],
            k["optionalSearchLimited"],
            k["searchLimit"],
            k["state"],
        );
    }
    let index = ccs.join("analytics-scan-index-v1");
    let size = |name: &str| fs::metadata(index.join(name)).map(|m| m.len()).unwrap_or(0);
    let _ = Value::Null;
    println!(
        "DIAG size {label} book={} index_json={} set_aside={}",
        size("book-v2.bin"),
        size("index.json"),
        size("book-v2.bin.stale")
    );
}

#[test]
fn size_step() {
    let Ok(step) = std::env::var("REV_STEP") else {
        return;
    };
    let root = PathBuf::from(std::env::var("REV_FIX").unwrap());
    let home = root.join("home");
    let ccs = root.join(std::env::var("REV_CCS").unwrap_or_else(|_| "ccs".to_string()));
    match step.as_str() {
        "make" => make(&home),
        "grow" => {
            let log = home.join(".codex/sessions/2026/01/01/rollout-2026-01-01T00-00-00-own00000.jsonl");
            let mut text = fs::read_to_string(&log).unwrap();
            text.push_str(&codex_text("own00000"));
            fs::write(log, text).unwrap();
            put(
                home.join("PM-Experiments/2026-12-24-new-run/omp/agent/sessions/-p")
                    .join("2026-12-24T00-00-00_n.jsonl"),
                &omp_text("new"),
            );
        }
        label => pass(&home, &ccs, label),
    }
}
