//! Parity and end-to-end integration tests for `aac-xtask perf`.
#![cfg_attr(not(target_os = "linux"), allow(dead_code, unused_imports))]

use aac_xtask::perf::budget::{
    AnalyticsPollRecord, AnalyticsReplyFailure, PollRoute, RouteRecord, RunOptions, Stage,
    Upstream, apply_realistic_env, assert_no_symlinks, assert_resolved_inside, build_isolated_env,
    check_built_artifacts, default_poll_plan, evaluate_route_failures, evaluate_sample_failures,
    evaluate_thresholds, exit_status_info, format_human_summary, load_threshold_config,
    parse_analytics_route, prepare_realistic_models_dev, run_memory_budget, stage_thresholds,
    summarize_routes, summarize_samples, validate_run_options, validate_threshold_config,
    verify_analytics_payload,
};
use aac_xtask::perf::fixture::{
    FixtureOptions, Rng, build_legacy_source_accounts, build_synthetic_accounts,
    generate_memory_fixture,
};
use aac_xtask::perf::http_client::{HttpClient, decode_content_encoding};
use aac_xtask::perf::proc_mem::{
    MemorySample, ProcStat, collect_descendants, parse_proc_stat, parse_proc_status_rss,
    parse_smaps_rollup,
};
use serde_json::{Value as Json, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::thread;
use std::time::Duration;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn walk_files(dir: &Path) -> Vec<String> {
    fn visit(dir: &Path, base: &Path, out: &mut Vec<String>) {
        for entry in fs::read_dir(dir).expect("read_dir") {
            let entry = entry.expect("dir entry");
            let path = entry.path();
            if path.is_dir() {
                visit(&path, base, out);
            } else {
                let rel = path
                    .strip_prefix(base)
                    .expect("strip_prefix")
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push(rel);
            }
        }
    }
    let mut out = Vec::new();
    visit(dir, dir, &mut out);
    out.sort();
    out
}

fn make_sample(
    t_sec: f64,
    server_rss_kib: u64,
    children_rss_kib: u64,
    server_pss_kib: u64,
) -> MemorySample {
    MemorySample {
        t_sec,
        server_rss_kib,
        server_pss_kib: Some(server_pss_kib),
        server_anon_kib: Some(server_pss_kib),
        server_file_kib: Some(0),
        server_swap_kib: 0,
        pss_available: true,
        server_pss_available: true,
        threads: 8,
        children_count: usize::from(children_rss_kib > 0),
        children_rss_kib,
        children_pss_kib: Some(children_rss_kib),
        total_rss_kib: server_rss_kib + children_rss_kib,
        total_pss_kib: Some(server_pss_kib + children_rss_kib),
    }
}

fn contains_blocked_personal_detail(text: &str) -> bool {
    const BLOCKED_WORDS: [&str; 5] = [
        "0fbcceaae1977bab1d7be30549247fecd78a75b3574d015eb097bcce71fd9f08",
        "237e1cae99b6c84038bd60299fc641a6859e603f3a7f7729042a8a5786d5bfe7",
        "27d300fe53b3b94f115cfd63be02d868bcb8f755e56893709418084c1bfab1cd",
        "8137bce2aa40deb8ef397346bb798ac40b16f98138b1e9a0205860653e7980ba",
        "49449cc1bb8fdaff47febe7ad8762087e7feaccbc5321935f39204ba1c496db8",
    ];
    for raw in text.split(|c: char| !c.is_ascii_alphanumeric()) {
        if raw.is_empty() {
            continue;
        }
        let lower = raw.to_ascii_lowercase();
        let hash = aac_core::sha256_hex(&lower);
        if BLOCKED_WORDS.contains(&hash.as_str()) {
            return true;
        }
    }
    false
}

fn write_fake_dashboard_py(
    dir: &Path,
    filename: &str,
    fail_after_first: bool,
    truncate_path: &str,
    startup_memory_mb: usize,
    analytics_mode: &str,
) -> PathBuf {
    let script_path = dir.join(filename);
    let source = format!(
        r#"import gzip
import http.server
import json
import os
import signal
import sys
import time
import urllib.parse

args = sys.argv[1:]
port = int(args[args.index('--port') + 1]) if '--port' in args else 0
fail_after_first = {fail_after_first}
truncate_path = {truncate_path:?}
analytics_mode = {analytics_mode:?}
startup_mb = {startup_mb}
hits = {{}}

class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'
    def log_message(self, fmt, *a):
        pass
    def do_GET(self):
        path = self.path
        if truncate_path and path == truncate_path:
            self.wfile.write(b'HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 1024\r\n\r\n{{')
            self.wfile.flush()
            time.sleep(0.05)
            os._exit(17)
        if path == '/api/health':
            body = b'{{"ok":true}}'
            self.send_response(200)
            self.send_header('Content-Type', 'application/json')
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        if path == '/api/auth/setup':
            body = b'{{"configured":false}}'
            self.send_response(200)
            self.send_header('Content-Type', 'application/json')
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        count = hits.get(path, 0) + 1
        hits[path] = count
        if fail_after_first and count > 1:
            body = b'{{"error":"simulated_late_failure"}}'
            self.send_response(500)
            self.send_header('Content-Type', 'application/json')
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        if path.startswith('/api/accounts/dashboard'):
            body = json.dumps({{'schemaVersion': 1, 'accounts': [{{'id': 'claude:synth-01', 'provider': 'claude'}}], 'hit': count}}).encode('utf-8')
            self.send_response(200)
            self.send_header('Content-Type', 'application/json')
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        parsed = urllib.parse.urlparse(path)
        if parsed.path in ('/api/accounts/analytics', '/api/accounts/analytics/'):
            qs = urllib.parse.parse_qs(parsed.query)
            preset = qs.get('range', [''])[0]
            if qs.get('account', [''])[0] == 'aac-gate-inventory-check':
                payload = {{
                    'stale': False,
                    'refreshing': False,
                    'range': {{'preset': preset}},
                    'history': {{
                        'status': 'ok',
                        'sampleCount': 0,
                        'message': 'No measured quota history is available for this selection yet.',
                    }},
                    'activity': {{'status': 'ok', 'byDay': []}},
                }}
                body = gzip.compress(json.dumps(payload).encode('utf-8'))
                self.send_response(200)
                self.send_header('Content-Type', 'application/json')
                self.send_header('Content-Encoding', 'gzip')
                self.send_header('Content-Length', str(len(body)))
                self.end_headers()
                self.wfile.write(body)
                return
            history_message = 'Current account inventory is unavailable. Stored quota readings are shown where the account can be identified.' if analytics_mode == 'unavailable' else 'Every changed quota reading is kept for 90 days, and hourly and daily summaries are kept after that. Missing readings remain gaps; percentages and balances are not added or averaged.'
            stale_val = analytics_mode in ('unavailable', 'swr-ok', 'stale-not-refreshing', 'history-unavailable', 'refresh-error-swr')
            refreshing_val = analytics_mode in ('swr-ok', 'history-unavailable', 'refresh-error-swr')
            history_status = 'ok' if analytics_mode in ('ok', 'swr-ok', 'stale-not-refreshing', 'refresh-error-swr', 'refresh-error-fresh') else ('unavailable' if analytics_mode in ('unavailable', 'history-unavailable') else analytics_mode)
            payload = {{
                'stale': stale_val,
                'refreshing': refreshing_val,
                'range': {{'preset': preset}},
                'history': {{'status': history_status, 'sampleCount': 19 if history_status == 'ok' else 0, 'message': history_message}},
                'activity': {{'status': 'ok', 'byDay': [{{'date': '2026-11-25'}}]}},
            }}
            if analytics_mode in ('refresh-error-swr', 'refresh-error-fresh'):
                payload['refreshError'] = "AAC's history store can't be written, so Analytics collection has stopped."
            body = gzip.compress(json.dumps(payload).encode('utf-8'))
            self.send_response(503 if analytics_mode == 'http-error' else 200)
            self.send_header('Content-Type', 'application/json')
            self.send_header('Content-Encoding', 'gzip')
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        body = json.dumps({{'ok': True, 'hit': count}}).encode('utf-8')
        self.send_response(200)
        self.send_header('Content-Type', 'application/json')
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        length = int(self.headers.get('Content-Length', '0'))
        if length > 0:
            self.rfile.read(length)
        if self.path == '/api/auth/setup':
            body = b'{{"ok":true}}'
            self.send_response(201)
            self.send_header('Content-Type', 'application/json')
            self.send_header('Set-Cookie', 'aac_session=fake-token; HttpOnly; Path=/')
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        self.send_response(404)
        self.send_header('Content-Length', '0')
        self.end_headers()

if startup_mb > 0:
    import ctypes
    buf = bytearray(startup_mb * 1024 * 1024)
    for i in range(0, len(buf), 4096):
        buf[i] = 1
    time.sleep(0.8)
    if buf[0] != 1:
        os._exit(18)
    del buf
    try:
        ctypes.CDLL('libc.so.6').malloc_trim(0)
    except Exception:
        pass

server = http.server.ThreadingHTTPServer(('127.0.0.1', port), Handler)
def handle_term(_sig, _frame):
    os._exit(0)
signal.signal(signal.SIGTERM, handle_term)
server.serve_forever()
"#,
        fail_after_first = if fail_after_first { "True" } else { "False" },
        truncate_path = truncate_path,
        analytics_mode = analytics_mode,
        startup_mb = startup_memory_mb,
    );
    fs::write(&script_path, source).expect("write fake dashboard");
    script_path
}

#[test]
#[cfg_attr(
    windows,
    ignore = "the Status/Scoreboard and memory fixtures are generated on the Linux gate; on Windows the generator is refused (Access is denied, os error 5)"
)]
fn fixture_is_byte_identical_to_js_oracle_and_has_no_personal_details() {
    let tmp_a = tempfile::tempdir().expect("tempdir a");
    let tmp_b = tempfile::tempdir().expect("tempdir b");
    let fixed_now = 1_795_608_000_000_i64;
    let opts = FixtureOptions {
        seed: 424_242,
        now: Some(fixed_now),
        writers: 16,
        run_writers: 4,
        runs: 110,
        registry_entries: 15,
        days: 3,
        accounts: 9,
        quota_samples_per_day: 2,
        activity_sessions: 8,
        pricing_providers: 4,
        pricing_models_per_provider: 3,
        skip_store: true,
    };

    let manifest_a = generate_memory_fixture(&repo_root(), tmp_a.path(), &opts).expect("gen a");
    let manifest_b = generate_memory_fixture(&repo_root(), tmp_b.path(), &opts).expect("gen b");

    assert_eq!(manifest_a.counts, manifest_b.counts);
    assert_eq!(manifest_a.counts.writers, 16);
    assert_eq!(manifest_a.counts.run_writers, 4);
    assert_eq!(manifest_a.counts.runs, 110);
    assert_eq!(manifest_a.counts.registry_entries, 15);
    assert_eq!(manifest_a.counts.providers, 3);
    assert_eq!(manifest_a.counts.accounts, 9);
    assert_eq!(manifest_a.counts.legacy_source_accounts, 8);
    assert_eq!(manifest_a.counts.days, 3);
    assert_eq!(manifest_a.counts.quota_observations, 102);
    assert_eq!(manifest_a.counts.activity_events, 572);
    assert_eq!(manifest_a.counts.activity_sessions, 8);
    assert_eq!(manifest_a.counts.pricing_providers, 7);
    assert_eq!(manifest_a.counts.pricing_models, 25);

    let files_a: Vec<String> = walk_files(tmp_a.path())
        .into_iter()
        .filter(|f| f != "fixture-manifest.json")
        .collect();
    let files_b: Vec<String> = walk_files(tmp_b.path())
        .into_iter()
        .filter(|f| f != "fixture-manifest.json")
        .collect();
    assert_eq!(files_a, files_b);
    assert_eq!(files_a.len(), 193);

    let root_a_str = tmp_a.path().to_string_lossy().to_string();
    let root_b_str = tmp_b.path().to_string_lossy().to_string();
    let mut hashes = serde_json::Map::new();
    for rel in &files_a {
        let bytes_a = fs::read(tmp_a.path().join(rel)).expect("read a");
        let bytes_b = fs::read(tmp_b.path().join(rel)).expect("read b");
        let norm_a = if rel.ends_with(".json")
            || rel.ends_with(".jsonl")
            || rel.ends_with(".md")
            || rel.ends_with(".pub")
            || rel.ends_with(".pem")
        {
            let text_a = String::from_utf8_lossy(&bytes_a).replace(&root_a_str, "<ROOT>");
            let text_b = String::from_utf8_lossy(&bytes_b).replace(&root_b_str, "<ROOT>");
            assert_eq!(text_a, text_b, "determinism mismatch in {rel}");
            if rel.ends_with(".json") || rel.ends_with(".jsonl") {
                assert!(
                    !contains_blocked_personal_detail(&text_a),
                    "personal detail in {rel}"
                );
            }
            text_a.into_bytes()
        } else {
            assert_eq!(bytes_a, bytes_b, "binary mismatch in {rel}");
            bytes_a
        };
        hashes.insert(rel.clone(), Json::String(aac_core::sha256_hex(&norm_a)));
    }

    let golden: Json = serde_json::from_str(include_str!("fixtures/memory-fixture-oracle.json"))
        .expect("fixture golden");
    assert_eq!(
        Json::Object(hashes),
        golden,
        "fixture drifted from its reviewed golden"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let key_mode = |dir: &Path| {
            fs::metadata(dir.join("home/.ccs/status/answer-key.pem"))
                .expect("answer key")
                .permissions()
                .mode()
                & 0o777
        };
        assert_eq!(key_mode(tmp_a.path()), 0o600);
    }
}

#[test]
#[cfg_attr(
    windows,
    ignore = "the Status/Scoreboard and memory fixtures are generated on the Linux gate; on Windows the generator is refused (Access is denied, os error 5)"
)]
fn fixture_migrates_directly_into_aac_store_without_node_binding() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let opts = FixtureOptions {
        seed: 424_242,
        now: Some(1_795_608_000_000),
        writers: 16,
        run_writers: 4,
        runs: 110,
        registry_entries: 15,
        days: 3,
        accounts: 9,
        quota_samples_per_day: 2,
        activity_sessions: 8,
        pricing_providers: 4,
        pricing_models_per_provider: 3,
        skip_store: false,
    };
    let manifest = generate_memory_fixture(&repo_root(), tmp.path(), &opts).expect("gen + store");
    let store = manifest.store.expect("store stats");
    assert!(store["quotaSampled"].as_u64().unwrap_or(0) > 0);
    assert_eq!(store["quotaRejected"].as_u64(), Some(0));
    assert!(store["activityReports"].as_u64().unwrap_or(0) > 0);
    assert!(store["activityCellsPut"].as_u64().unwrap_or(0) > 0);
    assert!(store["runsRecorded"].as_u64().unwrap_or(0) > 0);
    assert!(store["redbBytes"].as_u64().unwrap_or(0) > 0);
    assert!(tmp.path().join("home/.ccs/store/aac.redb").is_file());
}

#[test]
fn distributes_19_synthetic_accounts_legacy_rows_and_rng_matching_oracle() {
    let accounts = build_synthetic_accounts(19);
    assert_eq!(accounts.len(), 19);
    let providers: BTreeSet<&str> = accounts.iter().map(|a| a.provider.as_str()).collect();
    assert_eq!(providers.len(), 3);
    let identities: BTreeSet<&str> = accounts.iter().map(|a| a.identity.as_str()).collect();
    assert_eq!(identities.len(), 19);
    assert!(accounts.iter().all(|a| {
        a.email
            .as_deref()
            .is_some_and(|e| e.ends_with("@example.invalid"))
    }));

    let table: Json = serde_json::from_str(
        &fs::read_to_string(repo_root().join("config/tables/providers.json")).expect("providers"),
    )
    .expect("json");
    let additional: Vec<String> = table["additionalProviders"]
        .as_array()
        .expect("array")
        .iter()
        .map(|v| v.as_str().expect("str").to_string())
        .collect();
    let legacy = build_legacy_source_accounts(&repo_root()).expect("legacy accounts");
    let ids: Vec<String> = legacy.iter().map(|a| a.id.clone()).collect();
    let expected_ids: Vec<String> = additional.iter().map(|p| format!("{p}:usage")).collect();
    assert_eq!(ids, expected_ids);
    assert!(legacy.iter().all(|a| a.platform == "ubuntu"));
    for account in &legacy {
        let expected = aac_core::sha256_hex(
            serde_json::to_string(&(account.provider.as_str(), account.id.as_str(), Json::Null))
                .expect("json"),
        );
        assert_eq!(account.identity, expected);
    }

    let mut a = Rng::new(99);
    let mut b = Rng::new(99);
    let mut c = Rng::new(100);
    let seq_a: Vec<f64> = (0..10).map(|_| a.next_f64()).collect();
    let seq_b: Vec<f64> = (0..10).map(|_| b.next_f64()).collect();
    let seq_c: Vec<f64> = (0..10).map(|_| c.next_f64()).collect();
    assert_eq!(seq_a, seq_b);
    assert_ne!(seq_a, seq_c);
    assert_eq!(seq_a[0], 0.2604658124037087);
    assert_eq!(seq_a[9], 0.6709415460936725);
}

#[test]
fn parses_smaps_rollup_stat_and_descendants() {
    let rollup = parse_smaps_rollup(
        "55b8a000-7ffd0000 ---p 00000000 00:00 0 [rollup]\n\
         Rss:              256000 kB\n\
         Pss:              245760 kB\n\
         Pss_Anon:         220160 kB\n\
         Pss_File:          25600 kB\n\
         Swap:               1024 kB\n",
    );
    assert_eq!(rollup.rss_kib, 256_000);
    assert_eq!(rollup.pss_kib, Some(245_760));
    assert_eq!(rollup.pss_anon_kib, Some(220_160));
    assert_eq!(rollup.pss_file_kib, Some(25_600));
    assert_eq!(rollup.swap_kib, 1024);
    assert!(rollup.pss_available);

    let stat = parse_proc_stat(
        "1234 (ai-account (1)) S 42 1234 1234 0 -1 4194304 1 0 0 0 10 20 0 0 20 0 14 0 100 0 0",
    );
    assert_eq!(
        stat,
        Some(ProcStat {
            ppid: 42,
            threads: 14
        })
    );

    let parents = BTreeMap::from([(100, 1), (101, 100), (102, 100), (103, 101), (200, 1)]);
    let mut kids = collect_descendants(100, &parents);
    kids.sort();
    assert_eq!(kids, vec![101, 102, 103]);
}

#[test]
fn computes_steady_median_peaks_and_evaluates_thresholds() {
    let samples = vec![
        make_sample(0.0, 100 * 1024, 0, 90 * 1024),
        make_sample(60.0, 400 * 1024, 50 * 1024, 380 * 1024),
        make_sample(120.0, 200 * 1024, 10 * 1024, 190 * 1024),
        make_sample(180.0, 210 * 1024, 0, 200 * 1024),
        make_sample(240.0, 220 * 1024, 0, 210 * 1024),
    ];
    let summary = summarize_samples(&samples, 120.0, false).expect("summary");
    assert_eq!(summary.steady_median_rss_mib, 210.0);
    assert_eq!(summary.steady_median_pss_mib, Some(200.0));
    assert_eq!(summary.peak_rss_mib, 400.0);
    assert_eq!(summary.peak_pss_mib, Some(380.0));
    assert_eq!(summary.children_peak_rss_mib, 50.0);
    assert_eq!(summary.total_peak_rss_mib, 450.0);

    let pass = evaluate_thresholds(
        &summary,
        &json!({ "limits": { "steadyRssMiB": 220, "peakRssMiB": 410, "childrenPeakRssMiB": 60 } }),
    )
    .expect("pass");
    assert!(pass.ok);
    assert!(pass.violations.is_empty());

    let fail = evaluate_thresholds(
        &summary,
        &json!({ "limits": { "steadyRssMiB": 200, "peakRssMiB": 350, "childrenPeakRssMiB": 60 } }),
    )
    .expect("fail");
    assert!(!fail.ok);
    let metrics: Vec<&str> = fail.violations.iter().map(|v| v.metric.as_str()).collect();
    assert_eq!(metrics, vec!["steadyRssMiB", "peakRssMiB"]);
    assert_eq!(fail.violations[0].delta_mib, 10.0);
    assert_eq!(fail.violations[1].delta_mib, 50.0);
}

#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "memory-budget requires Linux /proc sampling and refuses first elsewhere"
)]
fn rejects_misspelled_missing_non_finite_and_unknown_limit_keys() {
    let summary = summarize_samples(
        &[
            make_sample(0.0, 700 * 1024, 0, 700 * 1024),
            make_sample(120.0, 700 * 1024, 0, 700 * 1024),
            make_sample(240.0, 900 * 1024, 80 * 1024, 900 * 1024),
        ],
        120.0,
        false,
    )
    .expect("summary");

    let misspelled = json!({
        "schemaVersion": 1,
        "limits": { "steadyRssMib": 320, "peakRssMib": 651, "childrenPeakRssMib": 16 }
    });
    assert!(
        validate_threshold_config(&misspelled, false, "test")
            .expect_err("unknown")
            .to_string()
            .to_lowercase()
            .contains("unknown limit key")
    );
    assert!(
        evaluate_thresholds(&summary, &misspelled)
            .expect_err("unknown")
            .to_string()
            .to_lowercase()
            .contains("unknown limit key")
    );

    let extra = json!({
        "schemaVersion": 1,
        "limits": { "steadyRssMiB": 320, "peakRssMiB": 651, "childrenPeakRssMiB": 16, "extraLimit": 5 }
    });
    assert!(
        validate_threshold_config(&extra, false, "test")
            .expect_err("extra")
            .to_string()
            .to_lowercase()
            .contains("unknown limit key")
    );

    let missing = json!({
        "schemaVersion": 1,
        "limits": { "steadyRssMiB": 320, "peakRssMiB": 651 }
    });
    assert!(
        validate_threshold_config(&missing, false, "test")
            .expect_err("missing")
            .to_string()
            .contains("missing required limit \"childrenPeakRssMiB\"")
    );

    for bad in [json!(null), json!(-1), json!("320")] {
        let cfg = json!({
            "schemaVersion": 1,
            "limits": { "steadyRssMiB": bad, "peakRssMiB": 651, "childrenPeakRssMiB": 16 }
        });
        assert!(
            validate_threshold_config(&cfg, false, "test")
                .expect_err("bad val")
                .to_string()
                .contains("finite non-negative number")
        );
    }

    let tmp = tempfile::tempdir().expect("tempdir");
    let bad_path = tmp.path().join("bad-budget.json");
    fs::write(
        &bad_path,
        serde_json::to_string_pretty(&misspelled).expect("json"),
    )
    .expect("write");
    assert!(
        load_threshold_config(&bad_path)
            .expect_err("load bad")
            .to_string()
            .to_lowercase()
            .contains("unknown limit key")
    );

    let cli_res = Command::new(env!("CARGO_BIN_EXE_aac-xtask"))
        .args([
            "perf",
            "--config",
            &bad_path.to_string_lossy(),
            "--fixture-dir",
            &tmp.path().join("does-not-exist").to_string_lossy(),
        ])
        .output()
        .expect("run cli");
    assert!(!cli_res.status.success());
    assert!(
        String::from_utf8_lossy(&cli_res.stderr)
            .to_lowercase()
            .contains("unknown limit key")
    );
}

#[test]
fn compares_unrounded_values_so_4_kib_over_fails_while_exact_passes() {
    let committed =
        load_threshold_config(&repo_root().join("config/memory-budget.json")).expect("cfg");
    assert_eq!(committed["schemaVersion"].as_u64(), Some(1));
    assert!(committed["limits"]["steadyRssMiB"].as_f64().unwrap_or(0.0) > 0.0);
    assert!(
        committed["limits"]["peakRssMiB"].as_f64().unwrap_or(0.0)
            >= committed["limits"]["steadyRssMiB"].as_f64().unwrap_or(0.0)
    );
    let config = json!({
        "schemaVersion": 1,
        "limits": { "steadyRssMiB": 320, "peakRssMiB": 651, "childrenPeakRssMiB": 16 }
    });

    let exact = summarize_samples(
        &[
            make_sample(0.0, 200 * 1024, 0, 200 * 1024),
            make_sample(60.0, 651 * 1024, 16 * 1024, 651 * 1024),
            make_sample(120.0, 320 * 1024, 0, 320 * 1024),
            make_sample(180.0, 320 * 1024, 0, 320 * 1024),
            make_sample(240.0, 320 * 1024, 0, 320 * 1024),
        ],
        120.0,
        false,
    )
    .expect("exact");
    let exact_res = evaluate_thresholds(&exact, &config).expect("eval");
    assert!(exact_res.ok);

    let over = summarize_samples(
        &[
            make_sample(0.0, 200 * 1024, 0, 200 * 1024),
            make_sample(60.0, 651 * 1024 + 4, 16 * 1024 + 4, 651 * 1024 + 4),
            make_sample(120.0, 320 * 1024 + 4, 0, 320 * 1024 + 4),
            make_sample(180.0, 320 * 1024 + 4, 0, 320 * 1024 + 4),
            make_sample(240.0, 320 * 1024 + 4, 0, 320 * 1024 + 4),
        ],
        120.0,
        false,
    )
    .expect("over");
    assert_eq!(over.peak_rss_mib, 651.0);
    assert_eq!(over.children_peak_rss_mib, 16.0);
    assert_eq!(over.steady_median_rss_mib, 320.0);

    let over_res = evaluate_thresholds(&over, &config).expect("eval over");
    assert!(!over_res.ok);
    let metrics: Vec<&str> = over_res
        .violations
        .iter()
        .map(|v| v.metric.as_str())
        .collect();
    assert_eq!(
        metrics,
        vec!["steadyRssMiB", "peakRssMiB", "childrenPeakRssMiB"]
    );
    for v in &over_res.violations {
        assert_eq!(v.delta_kib, 4.0);
        assert!(v.delta_mib > 0.0);
        assert!(v.measured_mib > v.limit_mib);
    }
}

#[test]
fn committed_memory_limits_stay_within_a_step_of_their_measured_runs() {
    const SLACK: f64 = 1.25;
    const HEADROOM: f64 = 1.25;

    fn number(node: &Json, field: &str) -> f64 {
        node.get(field)
            .and_then(Json::as_f64)
            .unwrap_or_else(|| panic!("missing number at {field}"))
    }

    fn tracks_measurement(limit: f64, measured: f64, extra: f64) -> Result<(), String> {
        if measured < 0.0 {
            return Err(format!("measured {measured} MiB is negative"));
        }
        if limit < measured {
            return Err(format!(
                "ceiling {limit} MiB is below its measurement {measured} MiB"
            ));
        }
        let ceiling = (measured * SLACK).max(measured + extra);
        if limit > ceiling {
            return Err(format!(
                "ceiling {limit} MiB is more than a step above its measurement {measured} MiB \
                 (allowed up to {ceiling} MiB)"
            ));
        }
        Ok(())
    }

    let config =
        load_threshold_config(&repo_root().join("config/memory-budget.json")).expect("cfg");
    let limits = &config["limits"];
    let baseline = &config["baselineMeasured"];
    let stages = config["stages"].as_object().expect("stages");
    assert!(!stages.is_empty(), "the committed budget has no stages");

    let checked = |limit: f64, measured: f64, extra: f64, what: &str| {
        if let Err(err) = tracks_measurement(limit, measured, extra) {
            panic!("{what}: {err}");
        }
    };

    let mut records = vec![baseline];
    records.extend(stages.values().filter_map(|stage| stage.get("measured")));
    for (limit_key, field) in [
        ("steadyRssMiB", "steadyMedianRssMiB"),
        ("peakRssMiB", "peakRssMiB"),
    ] {
        let measured = records
            .iter()
            .map(|record| number(record, field))
            .fold(0.0, f64::max);
        assert!(
            measured > 0.0,
            "no positive {field} measurement was recorded"
        );
        let limit = number(limits, limit_key);
        assert!(
            limit <= measured * HEADROOM,
            "limits.{limit_key} ({limit} MiB) is more than {HEADROOM}x the highest measured \
             {field} ({measured} MiB)"
        );
    }

    checked(
        number(limits, "steadyRssMiB"),
        number(baseline, "steadyMedianRssMiB"),
        8.0,
        "baseline steadyRssMiB",
    );
    checked(
        number(limits, "peakRssMiB"),
        number(baseline, "peakRssMiB"),
        32.0,
        "baseline peakRssMiB",
    );
    checked(
        number(limits, "childrenPeakRssMiB"),
        number(baseline, "childrenPeakRssMiB"),
        16.0,
        "baseline childrenPeakRssMiB",
    );
    for (name, stage) in stages {
        let measured = stage
            .get("measured")
            .unwrap_or_else(|| panic!("stages.{name} has no recorded measurement"));
        for (limit_key, field, extra) in [
            ("totalSteadyRssMiB", "steadyMedianRssMiB", 8.0),
            ("totalPeakRssMiB", "peakRssMiB", 32.0),
        ] {
            checked(
                number(limits, limit_key),
                number(measured, field),
                extra,
                &format!("limits.{limit_key} against stages.{name}.{field}"),
            );
        }
        if let Some(stage_limits) = stage.get("limits") {
            for (limit_key, field, extra) in [
                ("steadyRssMiB", "steadyMedianRssMiB", 8.0),
                ("peakRssMiB", "peakRssMiB", 32.0),
                ("childrenPeakRssMiB", "childrenPeakRssMiB", 16.0),
                ("totalSteadyRssMiB", "steadyMedianRssMiB", 8.0),
                ("totalPeakRssMiB", "peakRssMiB", 32.0),
            ] {
                checked(
                    number(stage_limits, limit_key),
                    number(measured, field),
                    extra,
                    &format!("stages.{name}.limits.{limit_key}"),
                );
            }
        }
    }

    let steady = number(baseline, "steadyMedianRssMiB");
    assert!(
        tracks_measurement(900.0, steady, 8.0).is_err(),
        "the U-9 widened steady ceiling (900 MiB) must not pass"
    );
    assert!(
        tracks_measurement(10.0, steady, 8.0).is_err(),
        "a ceiling below its measurement must not pass"
    );
}

#[test]
fn refuses_steady_fallback_and_insufficient_steady_samples_in_check_mode() {
    let early = vec![
        make_sample(0.0, 120 * 1024, 0, 120 * 1024),
        make_sample(2.0, 130 * 1024, 0, 130 * 1024),
    ];
    assert!(
        summarize_samples(&early, 120.0, false)
            .expect_err("no steady")
            .to_string()
            .contains("steady window")
    );

    let fallback = summarize_samples(&early, 120.0, true).expect("fallback");
    assert_eq!(fallback.steady_sample_count, 0);
    assert!(fallback.steady_used_fallback);
    let config =
        load_threshold_config(&repo_root().join("config/memory-budget.json")).expect("cfg");
    assert!(
        evaluate_thresholds(&fallback, &config)
            .expect_err("fallback threshold")
            .to_string()
            .contains("steady-window samples")
    );
    let sample_failures = evaluate_sample_failures(&fallback, 300.0, 120.0, 2.0);
    assert!(sample_failures.len() >= 2);

    let short = summarize_samples(
        &[
            make_sample(0.0, 100 * 1024, 0, 100 * 1024),
            make_sample(120.0, 200 * 1024, 0, 200 * 1024),
            make_sample(122.0, 205 * 1024, 0, 205 * 1024),
            make_sample(124.0, 210 * 1024, 0, 210 * 1024),
        ],
        120.0,
        false,
    )
    .expect("short");
    let short_failures = evaluate_sample_failures(&short, 300.0, 120.0, 2.0);
    assert!(
        short_failures
            .iter()
            .any(|m| m.contains("Insufficient steady-window samples"))
    );
    assert!(short_failures.iter().any(|m| m.contains("ended too early")));
}

#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "memory-budget requires Linux /proc sampling and refuses first elsewhere"
)]
fn validates_run_options_cli_zero_duration_and_route_failures_including_last_poll() {
    let plan = default_poll_plan();
    let mut opts = RunOptions::default_for(&repo_root());
    opts.duration_sec = 0.0;
    assert!(
        validate_run_options(&opts, &plan)
            .expect_err("0 dur")
            .to_string()
            .contains("durationSec")
    );
    opts.check = false;
    assert!(
        validate_run_options(&opts, &plan)
            .expect_err("0 dur nc")
            .to_string()
            .contains("durationSec")
    );
    opts.duration_sec = 10.0;
    opts.check = true;
    assert!(
        validate_run_options(&opts, &plan)
            .expect_err("steady")
            .to_string()
            .contains("steadyAfterSec")
    );
    opts.check = false;
    assert!(validate_run_options(&opts, &plan).is_ok());

    let zero_cli = Command::new(env!("CARGO_BIN_EXE_aac-xtask"))
        .args(["perf", "--duration", "0"])
        .output()
        .expect("run zero cli");
    assert!(!zero_cli.status.success());
    assert!(String::from_utf8_lossy(&zero_cli.stderr).contains("durationSec"));

    let zero_routes = summarize_routes(&[], &plan);
    assert_eq!(
        evaluate_route_failures(&zero_routes, 300.0, &plan, true).len(),
        plan.len()
    );

    let mut late_records = Vec::new();
    for route in &plan {
        let mut idx = 0;
        let mut t = route.offset_sec;
        while t < 300.0 {
            late_records.push(RouteRecord {
                t_sec: t,
                route: route.name.clone(),
                status: if idx == 0 { 200 } else { 500 },
                bytes: if idx == 0 { 1024 } else { 0 },
                encoding: String::new(),
                ms: 5,
                error: None,
                analytics_failure: None,
                analytics_poll: None,
            });
            idx += 1;
            t += route.period_sec;
        }
    }
    let late_failures =
        evaluate_route_failures(&summarize_routes(&late_records, &plan), 300.0, &plan, true);
    assert_eq!(late_failures.len(), 6);
    assert!(late_failures.iter().all(|m| m.contains("polls failed")));

    let mut healthy = Vec::new();
    for route in &plan {
        let mut t = route.offset_sec;
        while t < 300.0 {
            healthy.push(RouteRecord {
                t_sec: t,
                route: route.name.clone(),
                status: 200,
                bytes: 1024,
                encoding: String::new(),
                ms: 5,
                error: None,
                analytics_failure: None,
                analytics_poll: None,
            });
            t += route.period_sec;
        }
    }
    assert!(
        evaluate_route_failures(&summarize_routes(&healthy, &plan), 300.0, &plan, true).is_empty()
    );

    for missing in &plan {
        let duration = 600.0;
        let mut recs = Vec::new();
        for route in &plan {
            let mut t = route.offset_sec;
            let mut route_recs = Vec::new();
            while t < duration {
                route_recs.push(RouteRecord {
                    t_sec: t,
                    route: route.name.clone(),
                    status: 200,
                    bytes: 1024,
                    encoding: String::new(),
                    ms: 5,
                    error: None,
                    analytics_failure: None,
                    analytics_poll: None,
                });
                t += route.period_sec;
            }
            if route.name == missing.name {
                route_recs.pop();
            }
            recs.extend(route_recs);
        }
        let failures =
            evaluate_route_failures(&summarize_routes(&recs, &plan), duration, &plan, true);
        assert_eq!(failures.len(), 1);
        assert!(failures[0].contains(&format!("{}: only ", missing.name)));
    }
}

#[test]
fn analytics_failure_shape_is_summarized_serialized_and_printed() {
    let plan = vec![PollRoute {
        name: "analytics7d".into(),
        path: "/api/accounts/analytics?platform=mac&range=7d&provider=all&account=all".into(),
        period_sec: 60.0,
        offset_sec: 0.0,
    }];
    let shape = AnalyticsReplyFailure {
        poll_index: 2,
        server_elapsed_sec: 512.25,
        status: 200,
        stale: Some(true),
        history_status: Some("unavailable".into()),
        inventory_present: Some(false),
        activity_status: Some("ok".into()),
        body_bytes: 123_456,
        refresh_error: None,
    };
    let stopped_error =
        "AAC's history store can't be written, so Analytics collection has stopped.";
    let refresh_err_shape = AnalyticsReplyFailure {
        poll_index: 3,
        server_elapsed_sec: 572.25,
        status: 200,
        stale: Some(true),
        history_status: Some("ok".into()),
        inventory_present: Some(true),
        activity_status: Some("ok".into()),
        body_bytes: 98_765,
        refresh_error: Some(stopped_error.into()),
    };
    let poll = AnalyticsPollRecord {
        poll_index: 2,
        server_elapsed_sec: 512.25,
        status: 200,
        ok: false,
        stale: Some(true),
        refreshing: Some(false),
        history_status: Some("unavailable".into()),
        inventory_present: Some(false),
        activity_status: Some("ok".into()),
        refresh_error: None,
        body_bytes: 123_456,
        ms: 42,
        error: Some("Analytics account inventory is unavailable.".into()),
    };
    let refresh_err_poll = AnalyticsPollRecord {
        poll_index: 3,
        server_elapsed_sec: 572.25,
        status: 200,
        ok: false,
        stale: Some(true),
        refreshing: Some(true),
        history_status: Some("ok".into()),
        inventory_present: Some(true),
        activity_status: Some("ok".into()),
        refresh_error: Some(stopped_error.into()),
        body_bytes: 98_765,
        ms: 19,
        error: Some(format!("Analytics refresh failed: {stopped_error}")),
    };
    let records = vec![
        RouteRecord {
            t_sec: 120.0,
            route: "analytics7d".into(),
            status: 200,
            bytes: 123_456,
            encoding: "gzip".into(),
            ms: 42,
            error: Some("Analytics account inventory is unavailable.".into()),
            analytics_failure: Some(shape.clone()),
            analytics_poll: Some(poll.clone()),
        },
        RouteRecord {
            t_sec: 180.0,
            route: "analytics7d".into(),
            status: 200,
            bytes: 98_765,
            encoding: "gzip".into(),
            ms: 19,
            error: Some(format!("Analytics refresh failed: {stopped_error}")),
            analytics_failure: Some(refresh_err_shape.clone()),
            analytics_poll: Some(refresh_err_poll.clone()),
        },
    ];
    let routes = summarize_routes(&records, &plan);
    let row = routes.get("analytics7d").expect("route row");
    assert_eq!(row.analytics_failures, vec![shape, refresh_err_shape]);
    assert_eq!(row.analytics_polls, vec![poll, refresh_err_poll]);
    let failures = evaluate_route_failures(&routes, 1.0, &plan, true);
    assert_eq!(failures.len(), 1);
    let line = &failures[0];
    for needle in [
        "pollIndex=2",
        "serverElapsedSec=512.25",
        "status=200",
        "stale=true",
        "history.status=unavailable",
        "inventoryPresent=false",
        "activity.status=ok",
        "bodyBytes=123456",
        "refreshError=AAC's history store can't be written, so Analytics collection has stopped.",
    ] {
        assert!(line.contains(needle), "{needle} missing from {line}");
    }

    let serialized = serde_json::to_value(row).expect("serialize route row");
    assert_eq!(serialized["analyticsFailures"][0]["pollIndex"], json!(2));
    assert_eq!(
        serialized["analyticsFailures"][0]["serverElapsedSec"],
        json!(512.25)
    );
    assert_eq!(serialized["analyticsFailures"][0]["status"], json!(200));
    assert_eq!(serialized["analyticsFailures"][0]["stale"], json!(true));
    assert_eq!(
        serialized["analyticsFailures"][0]["historyStatus"],
        json!("unavailable")
    );
    assert_eq!(
        serialized["analyticsFailures"][0]["inventoryPresent"],
        json!(false)
    );
    assert_eq!(
        serialized["analyticsFailures"][0]["activityStatus"],
        json!("ok")
    );
    assert_eq!(
        serialized["analyticsFailures"][0]["bodyBytes"],
        json!(123_456)
    );
    assert_eq!(serialized["analyticsPolls"][0]["pollIndex"], json!(2));
    assert_eq!(
        serialized["analyticsPolls"][0]["serverElapsedSec"],
        json!(512.25)
    );
    assert_eq!(serialized["analyticsPolls"][0]["ok"], json!(false));
    assert_eq!(serialized["analyticsPolls"][0]["stale"], json!(true));
    assert_eq!(serialized["analyticsPolls"][0]["refreshing"], json!(false));
    assert_eq!(
        serialized["analyticsPolls"][0]["historyStatus"],
        json!("unavailable")
    );
    assert_eq!(
        serialized["analyticsPolls"][0]["activityStatus"],
        json!("ok")
    );
    assert_eq!(
        serialized["analyticsFailures"][1]["refreshError"],
        json!(stopped_error)
    );
    assert_eq!(
        serialized["analyticsPolls"][1]["refreshError"],
        json!(stopped_error)
    );
}

#[test]
fn verify_analytics_payload_accepts_fresh_and_swr_and_rejects_invalid_shapes() {
    let url = url::Url::parse(
        "http://127.0.0.1/api/accounts/analytics?platform=mac&range=7d&provider=all&account=all",
    )
    .expect("analytics url");
    let ok_msg = "Every changed quota reading is kept for 90 days, and hourly and daily summaries are kept after that. Missing readings remain gaps; percentages and balances are not added or averaged.";
    let no_inv_msg = "Current account inventory is unavailable. Stored quota readings are shown where the account can be identified.";

    let accept_cases = [
        (
            "fresh-ok",
            json!({
                "stale": false,
                "refreshing": false,
                "range": {"preset": "7d"},
                "history": {"status": "ok", "sampleCount": 19, "message": ok_msg},
                "activity": {"status": "ok", "byDay": [{"date": "2026-11-25"}]}
            }),
        ),
        (
            "fresh-cached-activity",
            json!({
                "stale": false,
                "refreshing": false,
                "range": {"preset": "7d"},
                "history": {"status": "ok", "sampleCount": 19, "message": ok_msg},
                "activity": {"status": "cached", "byDay": [{"date": "2026-11-25"}]}
            }),
        ),
        (
            "swr-ok",
            json!({
                "stale": true,
                "refreshing": true,
                "range": {"preset": "7d"},
                "history": {"status": "ok", "sampleCount": 19, "message": ok_msg},
                "activity": {"status": "ok", "refreshing": true, "byDay": [{"date": "2026-11-25"}]}
            }),
        ),
        (
            "swr-cached-activity",
            json!({
                "stale": true,
                "refreshing": true,
                "range": {"preset": "7d"},
                "history": {"status": "ok", "sampleCount": 19, "message": ok_msg},
                "activity": {"status": "cached", "refreshing": true, "byDay": [{"date": "2026-11-25"}]}
            }),
        ),
        (
            "fresh-null-refresh-error",
            json!({
                "stale": false,
                "refreshing": false,
                "refreshError": null,
                "range": {"preset": "7d"},
                "history": {"status": "ok", "sampleCount": 19, "message": ok_msg},
                "activity": {"status": "ok", "byDay": [{"date": "2026-11-25"}]}
            }),
        ),
        (
            "swr-empty-refresh-error",
            json!({
                "stale": true,
                "refreshing": true,
                "refreshError": "",
                "range": {"preset": "7d"},
                "history": {"status": "ok", "sampleCount": 19, "message": ok_msg},
                "activity": {"status": "ok", "byDay": [{"date": "2026-11-25"}]}
            }),
        ),
        (
            "swr-whitespace-refresh-error",
            json!({
                "stale": true,
                "refreshing": true,
                "refreshError": "   ",
                "range": {"preset": "7d"},
                "history": {"status": "ok", "sampleCount": 19, "message": ok_msg},
                "activity": {"status": "ok", "byDay": [{"date": "2026-11-25"}]}
            }),
        ),
    ];
    for (name, payload) in accept_cases {
        assert!(
            verify_analytics_payload(&url, &payload).is_ok(),
            "{name} should be accepted"
        );
    }

    let reject_cases = [
        (
            "no-inventory-unavailable",
            json!({
                "stale": true,
                "refreshing": false,
                "range": {"preset": "7d"},
                "history": {"status": "unavailable", "sampleCount": 19, "message": no_inv_msg},
                "activity": {"status": "ok", "byDay": [{"date": "2026-11-25"}]}
            }),
            "inventory is unavailable",
        ),
        (
            "no-inventory-message-with-ok-status",
            json!({
                "stale": true,
                "refreshing": true,
                "range": {"preset": "7d"},
                "history": {"status": "ok", "sampleCount": 19, "message": no_inv_msg},
                "activity": {"status": "ok", "byDay": [{"date": "2026-11-25"}]}
            }),
            "inventory is unavailable",
        ),
        (
            "history-unavailable-fresh",
            json!({
                "stale": false,
                "refreshing": false,
                "range": {"preset": "7d"},
                "history": {"status": "unavailable", "sampleCount": 0, "message": "Quota history could not be saved or read."},
                "activity": {"status": "ok", "byDay": [{"date": "2026-11-25"}]}
            }),
            "quota history is unavailable",
        ),
        (
            "history-unavailable-swr",
            json!({
                "stale": true,
                "refreshing": true,
                "range": {"preset": "7d"},
                "history": {"status": "unavailable", "sampleCount": 19, "message": "Quota history could not be saved or read."},
                "activity": {"status": "ok", "byDay": [{"date": "2026-11-25"}]}
            }),
            "quota history is unavailable",
        ),
        (
            "stale-not-refreshing",
            json!({
                "stale": true,
                "refreshing": false,
                "range": {"preset": "7d"},
                "history": {"status": "ok", "sampleCount": 19, "message": ok_msg},
                "activity": {"status": "ok", "byDay": [{"date": "2026-11-25"}]}
            }),
            "stale without revalidation",
        ),
        (
            "stale-missing-refreshing",
            json!({
                "stale": true,
                "range": {"preset": "7d"},
                "history": {"status": "ok", "sampleCount": 19, "message": ok_msg},
                "activity": {"status": "ok", "byDay": [{"date": "2026-11-25"}]}
            }),
            "stale without revalidation",
        ),
        (
            "activity-unavailable",
            json!({
                "stale": false,
                "refreshing": false,
                "range": {"preset": "7d"},
                "history": {"status": "ok", "sampleCount": 19, "message": ok_msg},
                "activity": {"status": "unavailable", "byDay": [{"date": "2026-11-25"}]}
            }),
            "activity is unavailable",
        ),
        (
            "range-mismatch",
            json!({
                "stale": false,
                "refreshing": false,
                "range": {"preset": "30d"},
                "history": {"status": "ok", "sampleCount": 19, "message": ok_msg},
                "activity": {"status": "ok", "byDay": [{"date": "2026-11-25"}]}
            }),
            "missing quota or activity data",
        ),
        (
            "zero-samples",
            json!({
                "stale": false,
                "refreshing": false,
                "range": {"preset": "7d"},
                "history": {"status": "ok", "sampleCount": 0, "message": ok_msg},
                "activity": {"status": "ok", "byDay": [{"date": "2026-11-25"}]}
            }),
            "missing quota or activity data",
        ),
        (
            "empty-by-day",
            json!({
                "stale": false,
                "refreshing": false,
                "range": {"preset": "7d"},
                "history": {"status": "ok", "sampleCount": 19, "message": ok_msg},
                "activity": {"status": "ok", "byDay": []}
            }),
            "missing quota or activity data",
        ),
        (
            "missing-stale-flag",
            json!({
                "refreshing": false,
                "range": {"preset": "7d"},
                "history": {"status": "ok", "sampleCount": 19, "message": ok_msg},
                "activity": {"status": "ok", "byDay": [{"date": "2026-11-25"}]}
            }),
            "missing boolean stale flag",
        ),
        (
            "swr-refresh-error",
            json!({
                "stale": true,
                "refreshing": true,
                "refreshError": "AAC's history store can't be written, so Analytics collection has stopped.",
                "range": {"preset": "7d"},
                "history": {"status": "ok", "sampleCount": 19, "message": ok_msg},
                "activity": {"status": "ok", "byDay": [{"date": "2026-11-25"}]}
            }),
            "Analytics refresh failed: AAC's history store can't be written",
        ),
        (
            "fresh-refresh-error",
            json!({
                "stale": false,
                "refreshing": false,
                "refreshError": "AAC's history store can't be written, so Analytics collection has stopped.",
                "range": {"preset": "7d"},
                "history": {"status": "ok", "sampleCount": 19, "message": ok_msg},
                "activity": {"status": "ok", "byDay": [{"date": "2026-11-25"}]}
            }),
            "Analytics refresh failed: AAC's history store can't be written",
        ),
        (
            "non-string-refresh-error",
            json!({
                "stale": true,
                "refreshing": true,
                "refreshError": {"code": "disk_full"},
                "range": {"preset": "7d"},
                "history": {"status": "ok", "sampleCount": 19, "message": ok_msg},
                "activity": {"status": "ok", "byDay": [{"date": "2026-11-25"}]}
            }),
            "Analytics refresh failed:",
        ),
    ];
    for (name, payload, needle) in reject_cases {
        let err = verify_analytics_payload(&url, &payload)
            .expect_err(&format!("{name} should be rejected"))
            .to_string();
        assert!(
            err.contains(needle),
            "{name}: expected {needle:?} in {err:?}"
        );
    }
}

#[test]
#[cfg_attr(
    windows,
    ignore = "it runs the built dashboard from dist/native; Windows test runs have no Windows dashboard build"
)]
fn detects_sigkilled_child_isolates_env_and_drops_node_artifact_check() {
    #[cfg(unix)]
    {
        let mut child = Command::new("sleep")
            .arg("60")
            .spawn()
            .expect("spawn sleep");
        child.kill().expect("kill");
        let status = child.wait().expect("wait");
        let info = exit_status_info(status);
        assert_eq!(info.exit_code, None);
        assert_eq!(info.signal_code.as_deref(), Some("SIGKILL"));
        assert_eq!(info.reason, "signal=SIGKILL");
    }

    let env = build_isolated_env(
        Path::new("/tmp/aac-test-home"),
        Path::new("/tmp/aac-test-home/.ccs"),
        Path::new("/tmp/aac-test-reports"),
        Path::new("/tmp/aac-test-reports/pm-mail-registry"),
        Path::new("/tmp/aac-test-stubs"),
        Path::new("/tmp/aac-test-xdg"),
    );
    for key in [
        "HOME",
        "CCS_HOME",
        "USERPROFILE",
        "CODEX_HOME",
        "CLAUDE_CONFIG_DIR",
        "XDG_CONFIG_HOME",
    ] {
        assert!(env.get(key).expect(key).starts_with("/tmp/aac-test-home"));
    }
    assert_eq!(
        env.get("AAC_STATUS_DOORBELL").map(String::as_str),
        Some("off")
    );
    assert_eq!(
        env.get("AAC_AGENT_TRANSPORT").map(String::as_str),
        Some("off")
    );
    assert_eq!(
        env.get("AAC_STORE_SHARE_BACKUP_DIR").map(String::as_str),
        Some("off")
    );

    let by_name: BTreeMap<String, f64> = default_poll_plan()
        .into_iter()
        .map(|r| (r.name, r.period_sec))
        .collect();
    assert_eq!(
        by_name,
        BTreeMap::from([
            ("accounts".into(), 60.0),
            ("analytics30d".into(), 300.0),
            ("analytics7d".into(), 60.0),
            ("home-mac".into(), 60.0),
            ("home-win".into(), 60.0),
            ("scoreboard".into(), 30.0),
            ("status".into(), 10.0),
        ])
    );

    let tmp = tempfile::tempdir().expect("tempdir");
    let bin = tmp.path().join("dist/native/ai-account-center");
    let ui = tmp.path().join("dist/ui/app/index.html");
    fs::create_dir_all(bin.parent().expect("parent")).expect("mkdir");
    fs::create_dir_all(ui.parent().expect("parent")).expect("mkdir");
    fs::write(&bin, b"bin").expect("write bin");
    fs::write(&ui, b"<html/>").expect("write ui");
    assert_eq!(
        check_built_artifacts(tmp.path()).expect("no node required"),
        bin
    );
}

#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "memory-budget requires Linux /proc sampling and refuses first elsewhere"
)]
fn tool_batch_1126_guards_pss_interval_symlinks_sampling_note_and_http_decoders() {
    let fallback = parse_proc_status_rss("VmRSS: 78156 kB\nVmSwap: 0 kB\n");
    assert_eq!(fallback.rss_kib, 78_156);
    assert!(!fallback.pss_available);
    assert_eq!(fallback.pss_kib, None);

    let sample = MemorySample {
        t_sec: 130.0,
        server_rss_kib: 1000,
        server_pss_kib: None,
        server_anon_kib: None,
        server_file_kib: None,
        server_swap_kib: 0,
        pss_available: false,
        server_pss_available: false,
        threads: 1,
        children_count: 1,
        children_rss_kib: 200,
        children_pss_kib: None,
        total_rss_kib: 1200,
        total_pss_kib: None,
    };
    let mem = summarize_samples(std::slice::from_ref(&sample), 120.0, false).expect("mem");
    let rss_cfg = json!({ "schemaVersion": 1, "limits": { "steadyRssMiB": 100, "peakRssMiB": 100, "childrenPeakRssMiB": 100 } });
    let srv_cfg = json!({ "schemaVersion": 1, "limits": { "steadyRssMiB": 100, "peakRssMiB": 100, "childrenPeakRssMiB": 100, "steadyPssMiB": 50 } });
    let kid_cfg = json!({ "schemaVersion": 1, "limits": { "steadyRssMiB": 100, "peakRssMiB": 100, "childrenPeakRssMiB": 100, "childrenPeakPssMiB": 50 } });
    assert!(!mem.pss_available);
    assert_eq!(mem.steady_median_pss_kib, None);
    assert!(
        evaluate_thresholds(&mem, &srv_cfg)
            .expect_err("no pss")
            .to_string()
            .contains("PSS coverage")
    );
    assert!(evaluate_thresholds(&mem, &rss_cfg).expect("rss ok").ok);

    let mut srv_measured = sample;
    srv_measured.server_pss_kib = Some(900);
    srv_measured.server_pss_available = true;
    let mem2 = summarize_samples(&[srv_measured], 120.0, false).expect("mem2");
    assert!(!mem2.pss_available);
    assert!(evaluate_thresholds(&mem2, &srv_cfg).expect("srv pss ok").ok);
    assert_eq!(mem2.total_peak_pss_kib, None);
    assert!(
        evaluate_thresholds(&mem2, &kid_cfg)
            .expect_err("kid pss")
            .to_string()
            .contains("PSS coverage")
    );

    let plan = default_poll_plan();
    for (interval, check, should_ok) in [
        (0.05, true, false),
        (0.19, true, false),
        (0.2, true, true),
        (0.05, false, false),
    ] {
        let mut opts = RunOptions::default_for(&repo_root());
        opts.duration_sec = 10.0;
        opts.steady_after_sec = 5.0;
        opts.sample_interval_sec = interval;
        opts.check = check;
        let res = validate_run_options(&opts, &plan);
        assert_eq!(res.is_ok(), should_ok, "interval={interval} check={check}");
        if !should_ok {
            assert!(res.expect_err("err").to_string().contains(">= 0.2"));
        }
    }

    #[cfg(unix)]
    {
        let root = tempfile::tempdir().expect("tempdir");
        let fixture = root.path().join("fixture");
        let outside = root.path().join("outside");
        let home = fixture.join("home");
        fs::create_dir_all(&home).expect("mkdir");
        fs::create_dir_all(&outside).expect("mkdir");
        let fifo = root.path().join("pipe");
        assert!(
            Command::new("mkfifo")
                .arg(&fifo)
                .status()
                .expect("mkfifo")
                .success()
        );
        assert!(
            assert_no_symlinks(&fifo)
                .expect_err("fifo")
                .to_string()
                .contains("unexpected file type")
        );
        let linked = home.join(".ccs");
        std::os::unix::fs::symlink(&outside, &linked).expect("symlink");
        assert!(
            assert_no_symlinks(&fixture)
                .expect_err("symlink")
                .to_string()
                .contains("symlink")
        );
        assert!(
            assert_resolved_inside(&fixture, &linked)
                .expect_err("escape")
                .to_string()
                .contains("escapes the fixture")
        );
        assert!(assert_resolved_inside(&fixture, &home).is_ok());
        assert!(
            generate_memory_fixture(&repo_root(), &linked, &FixtureOptions::default())
                .expect_err("gen symlink")
                .to_string()
                .contains("symlink")
        );

        let mut sym_opts = RunOptions::default_for(&repo_root());
        sym_opts.duration_sec = 1.0;
        sym_opts.steady_after_sec = 0.0;
        sym_opts.sample_interval_sec = 0.2;
        sym_opts.check = false;
        sym_opts.fixture_dir = Some(fixture);
        sym_opts.launcher_path = Some(PathBuf::from("/nonexistent-must-not-start"));
        assert!(
            run_memory_budget(&repo_root(), &sym_opts)
                .expect_err("symlink fixture")
                .to_string()
                .contains("symlink")
        );
    }

    assert!(mem.sampling_note.contains("between samples"));
    assert!(mem.sampling_note.contains("missed"));

    use flate2::Compression;
    use flate2::write::{GzEncoder, ZlibEncoder};
    let raw = br#"{"hello":"world"}"#;
    assert_eq!(decode_content_encoding("", raw).expect("raw"), raw);
    assert_eq!(decode_content_encoding("identity", raw).expect("id"), raw);
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(raw).expect("gz");
    assert_eq!(
        decode_content_encoding("gzip", &gz.finish().expect("fin")).expect("dec gz"),
        raw
    );
    let mut zl = ZlibEncoder::new(Vec::new(), Compression::default());
    zl.write_all(raw).expect("zl");
    assert_eq!(
        decode_content_encoding("deflate", &zl.finish().expect("fin")).expect("dec zl"),
        raw
    );
    assert!(decode_content_encoding("zstd-unsupported", raw).is_err());

    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let srv = thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("accept");
        let mut buf = [0_u8; 1024];
        let _ = sock.read(&mut buf);
        sock.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n")
            .expect("write chunked");
        let _ = sock.read(&mut buf);
        sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .expect("write second");
    });
    let abort = AtomicBool::new(false);
    let mut client = HttpClient::new(port, true);
    let r1 = client
        .request("GET", "/chunked", &[], None, Duration::from_secs(5), &abort)
        .expect("r1");
    assert_eq!(r1.status, 200);
    assert_eq!(r1.body, b"hello world");
    let r2 = client
        .request("GET", "/second", &[], None, Duration::from_secs(5), &abort)
        .expect("r2");
    assert_eq!(r2.status, 200);
    assert_eq!(r2.body, b"ok");
    srv.join().expect("srv");
}

#[cfg(target_os = "linux")]
#[test]
fn e2e_runner_truncated_startup_analytics_sigkill_flaky_and_healthy() {
    let tmp = tempfile::tempdir().expect("tempdir");

    let trunc_script =
        write_fake_dashboard_py(tmp.path(), "trunc.py", false, "/api/auth/setup", 0, "ok");
    let mut trunc_opts = RunOptions::default_for(&repo_root());
    trunc_opts.duration_sec = 1.0;
    trunc_opts.steady_after_sec = 0.0;
    trunc_opts.sample_interval_sec = 0.2;
    trunc_opts.check = false;
    trunc_opts.launcher_path = Some(PathBuf::from("python3"));
    trunc_opts.launcher_args = Some(vec![
        trunc_script.to_string_lossy().into(),
        "--port".into(),
        "{port}".into(),
    ]);
    let trunc_err = run_memory_budget(&repo_root(), &trunc_opts)
        .expect_err("truncated must fail")
        .to_string();
    assert!(
        trunc_err.contains("/api/auth/setup") || trunc_err.contains("during loopback sign-in"),
        "got: {trunc_err}"
    );

    let startup_script = write_fake_dashboard_py(tmp.path(), "startup.py", false, "", 160, "ok");
    let tight_cfg = tmp.path().join("tight.json");
    fs::write(&tight_cfg, r#"{"schemaVersion":1,"limits":{"steadyRssMiB":128,"peakRssMiB":128,"childrenPeakRssMiB":16}}"#).expect("write");
    let mut startup_opts = RunOptions::default_for(&repo_root());
    startup_opts.duration_sec = 1.0;
    startup_opts.steady_after_sec = 0.0;
    startup_opts.sample_interval_sec = 0.2;
    startup_opts.check = true;
    startup_opts.config_path = tight_cfg;
    startup_opts.poll_plan = Some(vec![PollRoute {
        name: "status".into(),
        path: "/api/status".into(),
        period_sec: 2.0,
        offset_sec: 0.0,
    }]);
    startup_opts.launcher_path = Some(PathBuf::from("python3"));
    startup_opts.launcher_args = Some(vec![
        startup_script.to_string_lossy().into(),
        "--port".into(),
        "{port}".into(),
    ]);
    let startup_summary = run_memory_budget(&repo_root(), &startup_opts).expect("startup run");
    assert!(startup_summary.memory.steady_median_rss_mib < 128.0);
    assert!(startup_summary.memory.peak_rss_mib > 160.0);
    let vio: Vec<&str> = startup_summary
        .threshold
        .as_ref()
        .expect("thresh")
        .violations
        .iter()
        .map(|v| v.metric.as_str())
        .collect();
    assert_eq!(vio, vec!["peakRssMiB"]);
    assert!(!startup_summary.ok);

    let analytics_route = default_poll_plan()
        .into_iter()
        .find(|r| r.name == "analytics30d")
        .expect("a30");
    for (mode, expected_ok) in [
        ("ok", true),
        ("swr-ok", true),
        ("http-error", false),
        ("unavailable", false),
        ("history-unavailable", false),
        ("stale-not-refreshing", false),
        ("refresh-error-swr", false),
        ("refresh-error-fresh", false),
    ] {
        let s = write_fake_dashboard_py(tmp.path(), &format!("an_{mode}.py"), false, "", 0, mode);
        let mut opts = RunOptions::default_for(&repo_root());
        opts.duration_sec = 0.3;
        opts.steady_after_sec = 0.0;
        opts.sample_interval_sec = 0.2;
        opts.check = false;
        opts.poll_plan = Some(vec![PollRoute {
            offset_sec: 0.0,
            ..analytics_route.clone()
        }]);
        opts.launcher_path = Some(PathBuf::from("python3"));
        opts.launcher_args = Some(vec![
            s.to_string_lossy().into(),
            "--port".into(),
            "{port}".into(),
        ]);
        let sum = run_memory_budget(&repo_root(), &opts).expect("analytics run");
        assert_eq!(sum.ok, expected_ok, "mode={mode}");
        let row = sum.routes.get("analytics30d").expect("route");
        assert_eq!(row.calls, 1);
        assert_eq!(row.ok, usize::from(expected_ok));
        assert_eq!(row.failed, usize::from(!expected_ok));
        assert_eq!(row.analytics_polls.len(), 1, "mode={mode}");
        let poll = &row.analytics_polls[0];
        assert_eq!(poll.poll_index, 0);
        assert!(poll.server_elapsed_sec >= 0.0);
        assert_eq!(poll.ok, expected_ok, "mode={mode}");
        assert_eq!(poll.status, if mode == "http-error" { 503 } else { 200 });
        assert_eq!(poll.activity_status.as_deref(), Some("ok"));
        let serialized = serde_json::to_value(&sum).expect("serialize summary");
        assert_eq!(
            serialized["routes"]["analytics30d"]["analyticsPolls"][0]["pollIndex"],
            json!(0)
        );
        assert_eq!(
            serialized["routes"]["analytics30d"]["analyticsPolls"][0]["ok"],
            json!(expected_ok)
        );
        if expected_ok {
            assert!(row.analytics_failures.is_empty());
            assert_eq!(poll.stale, Some(mode == "swr-ok"));
            assert_eq!(poll.refreshing, Some(mode == "swr-ok"));
            assert_eq!(poll.history_status.as_deref(), Some("ok"));
            continue;
        }

        let failure = row
            .analytics_failures
            .first()
            .expect("analytics failure shape");
        assert_eq!(failure.poll_index, 0);
        assert!(failure.server_elapsed_sec >= 0.0);
        assert_eq!(failure.status, if mode == "http-error" { 503 } else { 200 });
        assert!(failure.body_bytes > 0);
        assert_eq!(failure.activity_status.as_deref(), Some("ok"));
        match mode {
            "http-error" => {
                assert_eq!(failure.stale, Some(false));
                assert_eq!(failure.history_status.as_deref(), Some("http-error"));
                assert_eq!(failure.inventory_present, None);
            }
            "unavailable" => {
                assert_eq!(failure.stale, Some(true));
                assert_eq!(failure.history_status.as_deref(), Some("unavailable"));
                assert_eq!(failure.inventory_present, Some(false));
            }
            "history-unavailable" => {
                assert_eq!(failure.stale, Some(true));
                assert_eq!(failure.history_status.as_deref(), Some("unavailable"));
                assert_eq!(failure.inventory_present, None);
            }
            "stale-not-refreshing" => {
                assert_eq!(failure.stale, Some(true));
                assert_eq!(failure.history_status.as_deref(), Some("ok"));
                assert_eq!(failure.inventory_present, Some(true));
            }
            "refresh-error-swr" => {
                assert_eq!(failure.stale, Some(true));
                assert_eq!(failure.history_status.as_deref(), Some("ok"));
                assert_eq!(failure.inventory_present, Some(true));
                assert_eq!(
                    failure.refresh_error.as_deref(),
                    Some(
                        "AAC's history store can't be written, so Analytics collection has stopped."
                    )
                );
                assert_eq!(poll.refreshing, Some(true));
                assert_eq!(poll.refresh_error, failure.refresh_error);
            }
            "refresh-error-fresh" => {
                assert_eq!(failure.stale, Some(false));
                assert_eq!(failure.history_status.as_deref(), Some("ok"));
                assert_eq!(failure.inventory_present, Some(true));
                assert_eq!(
                    failure.refresh_error.as_deref(),
                    Some(
                        "AAC's history store can't be written, so Analytics collection has stopped."
                    )
                );
                assert_eq!(poll.refreshing, Some(false));
                assert_eq!(poll.refresh_error, failure.refresh_error);
            }
            other => panic!("unexpected failed analytics mode {other}"),
        }
        let line = sum
            .route_failures
            .iter()
            .find(|line| line.contains("analytics30d"))
            .expect("analytics route failure line");
        for needle in [
            "pollIndex=0",
            "serverElapsedSec=",
            "inventoryPresent=",
            "bodyBytes=",
        ] {
            assert!(line.contains(needle), "{needle} missing from {line}");
        }
        assert_eq!(
            serialized["routes"]["analytics30d"]["analyticsFailures"][0]["pollIndex"],
            json!(0)
        );
        if matches!(mode, "refresh-error-swr" | "refresh-error-fresh") {
            assert!(
                line.contains("refreshError=AAC's history store can't be written"),
                "refreshError missing from {line}"
            );
            assert_eq!(
                serialized["routes"]["analytics30d"]["analyticsPolls"][0]["refreshError"],
                json!("AAC's history store can't be written, so Analytics collection has stopped.")
            );
        }
    }

    let generous_cfg = tmp.path().join("generous.json");
    fs::write(&generous_cfg, r#"{"schemaVersion":1,"limits":{"steadyRssMiB":2048,"peakRssMiB":2048,"childrenPeakRssMiB":512}}"#).expect("write");
    let fast_plan = vec![
        PollRoute {
            name: "status".into(),
            path: "/api/status".into(),
            period_sec: 0.4,
            offset_sec: 0.0,
        },
        PollRoute {
            name: "accounts".into(),
            path: "/api/accounts/dashboard".into(),
            period_sec: 0.5,
            offset_sec: 0.1,
        },
    ];
    let ok_script = write_fake_dashboard_py(tmp.path(), "ok.py", false, "", 0, "ok");

    let mut kill_opts = RunOptions::default_for(&repo_root());
    kill_opts.duration_sec = 4.0;
    kill_opts.steady_after_sec = 1.5;
    kill_opts.sample_interval_sec = 0.25;
    kill_opts.seed = 1;
    kill_opts.config_path = generous_cfg.clone();
    kill_opts.check = true;
    kill_opts.poll_plan = Some(fast_plan.clone());
    kill_opts.launcher_path = Some(PathBuf::from("python3"));
    kill_opts.launcher_args = Some(vec![
        ok_script.to_string_lossy().into(),
        "--port".into(),
        "{port}".into(),
    ]);
    kill_opts.kill_after_ms = Some(350);
    let kill_err = run_memory_budget(&repo_root(), &kill_opts)
        .expect_err("sigkill")
        .to_string();
    assert!(kill_err.contains("signal=SIGKILL"), "got: {kill_err}");

    let flaky_script = write_fake_dashboard_py(tmp.path(), "flaky.py", true, "", 0, "ok");
    let mut flaky_opts = RunOptions::default_for(&repo_root());
    flaky_opts.duration_sec = 1.8;
    flaky_opts.steady_after_sec = 0.5;
    flaky_opts.sample_interval_sec = 0.2;
    flaky_opts.seed = 1;
    flaky_opts.config_path = generous_cfg.clone();
    flaky_opts.check = true;
    flaky_opts.poll_plan = Some(fast_plan.clone());
    flaky_opts.launcher_path = Some(PathBuf::from("python3"));
    flaky_opts.launcher_args = Some(vec![
        flaky_script.to_string_lossy().into(),
        "--port".into(),
        "{port}".into(),
    ]);
    let flaky_sum = run_memory_budget(&repo_root(), &flaky_opts).expect("flaky");
    assert!(!flaky_sum.ok);
    assert!(flaky_sum.route_failures.len() >= 2);
    assert!(
        flaky_sum
            .route_failures
            .iter()
            .all(|m| m.contains("polls failed"))
    );

    let mut ok_opts = RunOptions::default_for(&repo_root());
    ok_opts.duration_sec = flaky_opts.duration_sec;
    ok_opts.steady_after_sec = flaky_opts.steady_after_sec;
    ok_opts.sample_interval_sec = flaky_opts.sample_interval_sec;
    ok_opts.seed = flaky_opts.seed;
    ok_opts.check = true;
    ok_opts.poll_plan = Some(fast_plan.clone());
    ok_opts.launcher_path = Some(PathBuf::from("python3"));
    ok_opts.launcher_args = Some(vec![
        ok_script.to_string_lossy().into(),
        "--port".into(),
        "{port}".into(),
    ]);
    let ok_sum = run_memory_budget(&repo_root(), &ok_opts).expect("healthy");
    assert!(ok_sum.ok);
    assert!(ok_sum.route_failures.is_empty());
    assert!(ok_sum.sample_failures.is_empty());
    assert!(!ok_sum.memory.steady_used_fallback);
    assert!(ok_sum.memory.steady_sample_count >= 3);
    let threshold = ok_sum.threshold.as_ref().expect("thresh");
    assert!(threshold.ok);
    assert_eq!(
        threshold.violations.len(),
        0,
        "a healthy pass has no violation rows: {:?}",
        threshold.violations
    );
    let ceiling = |metric: &str| {
        threshold
            .results
            .iter()
            .find(|row| row.metric == metric)
            .map(|row| row.limit_mib)
            .unwrap_or_else(|| panic!("the committed budget covers {metric}"))
    };
    assert_eq!(ceiling("steadyRssMiB"), 95.0);
    assert_eq!(ceiling("peakRssMiB"), 335.0);
    assert_eq!(ceiling("childrenPeakRssMiB"), 16.0);
    let human = format_human_summary(&ok_sum);
    assert!(human.contains("[OK] Memory within all configured limits:"));
    assert!(human.contains("A helper that starts and exits between samples may be missed."));
    let serialized = serde_json::to_value(&ok_sum).expect("serialize summary");
    assert!(serialized["memory"]["steadyMedianRssKiB"].is_number());
    assert!(serialized["memory"]["steadyMedianRssMiB"].is_number());
    assert!(serialized["memory"]["peakRssKiB"].is_number());
    assert!(serialized["memory"]["peakRssMiB"].is_number());
    assert!(serialized["memory"]["childrenPeakRssKiB"].is_number());
    assert!(serialized["threshold"]["results"][0]["measuredMiB"].is_number());
    assert!(serialized["threshold"]["results"][0]["limitKiB"].is_number());
}

#[test]
#[cfg_attr(
    windows,
    ignore = "the Status/Scoreboard and memory fixtures are generated on the Linux gate; on Windows the generator is refused (Access is denied, os error 5)"
)]
fn cli_memory_fixture_generates_and_validates_flags() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let missing = Command::new(env!("CARGO_BIN_EXE_aac-xtask"))
        .args(["perf", "memory-fixture"])
        .output()
        .expect("missing out-dir");
    assert_eq!(missing.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&missing.stderr).contains("Usage:"));

    let out_dir = tmp.path().join("cli-fix");
    let generated = Command::new(env!("CARGO_BIN_EXE_aac-xtask"))
        .args([
            "perf",
            "memory-fixture",
            &out_dir.to_string_lossy(),
            "--seed",
            "424242",
            "--now",
            "1795608000000",
            "--writers",
            "16",
            "--run-writers",
            "4",
            "--runs",
            "110",
            "--registry",
            "15",
            "--days",
            "3",
            "--accounts",
            "9",
            "--quota-per-day",
            "2",
            "--sessions",
            "8",
            "--pricing-providers",
            "4",
            "--pricing-models",
            "3",
            "--skip-store",
        ])
        .output()
        .expect("gen cli");
    assert!(
        generated.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&generated.stderr)
    );
    let stdout = String::from_utf8_lossy(&generated.stdout);
    assert!(stdout.contains("[OK] Generated synthetic fixture"));
    assert!(stdout.contains("writers=16 runs=110 registry=15"));
    assert!(stdout.contains("store: skipped (--skip-store)"));
    assert!(out_dir.join("fixture-manifest.json").is_file());
}

fn isolated_env_for_tests() -> BTreeMap<String, String> {
    build_isolated_env(
        Path::new("/tmp/aac-test-home"),
        Path::new("/tmp/aac-test-home/.ccs"),
        Path::new("/tmp/aac-test-reports"),
        Path::new("/tmp/aac-test-reports/pm-mail-registry"),
        Path::new("/tmp/aac-test-stubs"),
        Path::new("/tmp/aac-test-xdg"),
    )
}

#[test]
fn realistic_stage_turns_collection_on_and_routes_every_outbound_request_to_the_trap() {
    let baseline = isolated_env_for_tests();
    for key in [
        "AAC_STATUS_DOORBELL",
        "AAC_AGENT_TRANSPORT",
        "AAC_AGENT_VERBS",
        "AAC_STORE_SHARE_BACKUP_DIR",
    ] {
        assert_eq!(baseline.get(key).map(String::as_str), Some("off"), "{key}");
    }
    assert_eq!(baseline["AAC_CURSOR_BILLING_ENABLED"], "0");

    let mut env = baseline.clone();
    apply_realistic_env(&mut env, 41_234);
    assert_eq!(env["AAC_AGENT_TRANSPORT"], "on");
    assert_eq!(env["AAC_CURSOR_BILLING_ENABLED"], "1");
    assert!(!env.contains_key("AAC_AGENT_VERBS"));
    assert!(!env.contains_key("AAC_STATUS_DOORBELL"));
    assert_eq!(env["AAC_STORE_SHARE_BACKUP_DIR"], "off");
    for key in [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
    ] {
        assert_eq!(env[key], "http://127.0.0.1:41234", "{key}");
    }
    assert_eq!(env["NO_PROXY"], "127.0.0.1,localhost,::1");
    assert_eq!(env["AAC_MODELS_DEV_URL"], "http://127.0.0.1:41234/api.json");
    for key in ["HOME", "CCS_HOME", "CODEX_HOME", "CLAUDE_CONFIG_DIR"] {
        assert_eq!(env[key], baseline[key], "{key}");
    }
}

#[test]
fn stage_limits_come_from_the_top_level_or_stages_realistic() {
    let config = json!({
        "schemaVersion": 1,
        "limits": { "steadyRssMiB": 100, "peakRssMiB": 200, "childrenPeakRssMiB": 10 },
        "stages": { "realistic": {
            "limits": { "steadyRssMiB": 150, "peakRssMiB": 250, "childrenPeakRssMiB": 40 }
        } }
    });
    validate_threshold_config(&config, true, "test").expect("valid");
    assert_eq!(
        stage_thresholds(&config, Stage::Baseline).expect("test value"),
        config
    );
    assert_eq!(
        stage_thresholds(&config, Stage::Realistic).expect("test value")["limits"]["peakRssMiB"],
        json!(250)
    );
    let mut no_stage = config.clone();
    no_stage
        .as_object_mut()
        .expect("test value")
        .remove("stages");
    assert!(
        stage_thresholds(&no_stage, Stage::Realistic)
            .expect_err("missing stage")
            .to_string()
            .contains("stages.realistic")
    );
    for bad in [
        json!({"baseline": {"limits": {"steadyRssMiB": 1, "peakRssMiB": 1, "childrenPeakRssMiB": 1}}}),
        json!({"nightly": {"limits": {"steadyRssMiB": 1, "peakRssMiB": 1, "childrenPeakRssMiB": 1}}}),
        json!({"realistic": {"limits": {"steadyRssMiB": 1, "peakRssMiB": 1}}}),
        json!({"realistic": {"limits": {"steadyRssMiB": -1, "peakRssMiB": 1, "childrenPeakRssMiB": 1}}}),
        json!([]),
    ] {
        let mut broken = config.clone();
        broken["stages"] = bad.clone();
        assert!(
            validate_threshold_config(&broken, true, "test").is_err(),
            "{bad}"
        );
    }
    assert_eq!(
        Stage::parse("realistic").expect("test value"),
        Stage::Realistic
    );
    assert!(Stage::parse("live").is_err());

    let committed =
        load_threshold_config(&repo_root().join("config/memory-budget.json")).expect("cfg");
    let realistic = stage_thresholds(&committed, Stage::Realistic).expect("realistic");
    for key in [
        "steadyRssMiB",
        "peakRssMiB",
        "childrenPeakRssMiB",
        "totalPeakRssMiB",
    ] {
        assert!(realistic["limits"][key].is_number(), "{key}");
    }
}

fn http_exchange(port: u16, request: &str) -> String {
    let mut socket = std::net::TcpStream::connect(("127.0.0.1", port)).expect("connect");
    socket.write_all(request.as_bytes()).expect("write");
    let mut reply = String::new();
    socket.read_to_string(&mut reply).expect("read");
    reply
}

#[test]
fn upstream_serves_the_registry_and_refuses_and_lists_outbound_requests() {
    let upstream =
        Upstream::start(br#"{"openai":{"id":"openai","models":{}}}"#.to_vec()).expect("upstream");
    let reply = http_exchange(
        upstream.port,
        "GET /api.json HTTP/1.1\r\nHost: 127.0.0.1\r\nAccept: application/json\r\n\r\n",
    );
    assert!(reply.starts_with("HTTP/1.1 200 OK"), "{reply}");
    assert!(reply.ends_with(r#"{"openai":{"id":"openai","models":{}}}"#));

    let refused = http_exchange(
        upstream.port,
        "CONNECT api.example.invalid:443 HTTP/1.1\r\nHost: api.example.invalid:443\r\n\r\n",
    );
    assert!(refused.starts_with("HTTP/1.1 403"), "{refused}");
    let proxied = http_exchange(
        upstream.port,
        "GET http://usage.example.invalid/v1/usage?token=secret HTTP/1.1\r\nHost: usage.example.invalid\r\n\r\n",
    );
    assert!(proxied.starts_with("HTTP/1.1 403"), "{proxied}");
    let missing = http_exchange(upstream.port, "GET /other HTTP/1.1\r\n\r\n");
    assert!(missing.starts_with("HTTP/1.1 404"), "{missing}");

    let summary = upstream.summary();
    assert_eq!(summary.models_dev_fetches, 1);
    assert_eq!(
        summary.refused_outbound,
        vec![
            "CONNECT api.example.invalid:443".to_owned(),
            "GET http://usage.example.invalid/v1/usage".to_owned(),
        ]
    );
}

#[test]
fn realistic_models_dev_cache_is_aged_past_its_ttl_and_served_live_sized() {
    let dir = tempfile::tempdir().expect("tempdir");
    assert_eq!(
        prepare_realistic_models_dev(dir.path(), 1_800_000_000_000).expect("test value"),
        b"{}".to_vec()
    );
    let cache = dir.path().join("models-dev-registry-cache.json");
    fs::write(
        &cache,
        r#"{"version":1,"fetchedAt":1800000000000,"providers":{"openai":{"id":"openai","models":{}}}}"#,
    )
    .expect("test value");
    let body = prepare_realistic_models_dev(dir.path(), 1_800_000_000_000).expect("test value");
    assert_eq!(
        serde_json::from_slice::<Json>(&body).expect("test value"),
        json!({"openai":{"id":"openai","models":{}}})
    );
    let aged: Json =
        serde_json::from_str(&fs::read_to_string(&cache).expect("test value")).expect("test value");
    assert_eq!(
        aged["fetchedAt"],
        json!(1_800_000_000_000_i64 - 25 * 60 * 60 * 1000)
    );
    assert_eq!(aged["providers"]["openai"]["id"], "openai");
}

fn write_spiking_dashboard_py(dir: &Path, filename: &str, burst: &str) -> PathBuf {
    let script_path = dir.join(filename);
    let source = format!(
        r#"import http.server
import json
import os
import signal
import subprocess
import sys
import threading
import time

started_at = time.monotonic()
args = sys.argv[1:]
port = int(args[args.index('--port') + 1]) if '--port' in args else 0
burst = {burst:?}
burst_scheduled = threading.Event()

def quiet_slot_after(delay):
    candidate = time.monotonic() + delay
    while True:
        phase = (candidate - started_at) % 2.0
        if 0.5 <= phase <= 1.2:
            return candidate
        candidate += 0.05

def server_spike():
    time.sleep(max(0.0, quiet_slot_after(0.4) - time.monotonic()))
    blob = b'\x01' * (150 * 1024 * 1024)
    time.sleep(0.2)
    if blob[-1] != 1:
        os._exit(19)
    del blob
    try:
        import ctypes
        ctypes.CDLL('libc.so.6').malloc_trim(0)
    except Exception:
        pass

def short_child():
    time.sleep(max(0.0, quiet_slot_after(0.4) - time.monotonic()))
    helper = "import time\nblob = b'\\x01' * (48 * 1024 * 1024)\ntime.sleep(0.3)\nassert blob[-1] == 1\n"
    subprocess.run([sys.executable, '-c', helper], check=False)

def schedule_burst():
    if burst_scheduled.is_set():
        return
    burst_scheduled.set()
    work = server_spike if burst == 'server' else short_child
    threading.Thread(target=work, daemon=True).start()

class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'
    def log_message(self, fmt, *a):
        pass
    def reply(self, status, payload, cookie=None):
        body = json.dumps(payload).encode('utf-8')
        self.send_response(status)
        self.send_header('Content-Type', 'application/json')
        if cookie:
            self.send_header('Set-Cookie', cookie)
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def do_GET(self):
        if self.path == '/api/health':
            self.reply(200, {{'ok': True}})
        elif self.path == '/api/auth/setup':
            self.reply(200, {{'configured': False}})
        else:
            self.reply(200, {{'ok': True}})
    def do_POST(self):
        length = int(self.headers.get('Content-Length', '0'))
        if length > 0:
            self.rfile.read(length)
        if self.path == '/api/auth/setup':
            schedule_burst()
            self.reply(201, {{'ok': True}}, 'aac_session=fake-token; HttpOnly; Path=/')
        else:
            self.reply(404, {{}})

server = http.server.ThreadingHTTPServer(('127.0.0.1', port), Handler)
def handle_term(_sig, _frame):
    os._exit(0)
signal.signal(signal.SIGTERM, handle_term)
server.serve_forever()
"#
    );
    fs::write(&script_path, source).expect("write spiking dashboard");
    script_path
}

fn run_two_second_gate_on(script: &Path, config: &Path) -> aac_xtask::perf::budget::BudgetSummary {
    let mut opts = RunOptions::default_for(&repo_root());
    opts.duration_sec = 4.5;
    opts.steady_after_sec = 0.0;
    opts.sample_interval_sec = 2.0;
    opts.check = true;
    opts.config_path = config.to_path_buf();
    opts.poll_plan = Some(vec![PollRoute {
        name: "status".into(),
        path: "/api/status".into(),
        period_sec: 2.0,
        offset_sec: 0.0,
    }]);
    opts.launcher_path = Some(PathBuf::from("python3"));
    opts.launcher_args = Some(vec![
        script.to_string_lossy().into(),
        "--port".into(),
        "{port}".into(),
    ]);
    run_memory_budget(&repo_root(), &opts).expect("two-second gate run")
}

fn violated_metrics(summary: &aac_xtask::perf::budget::BudgetSummary) -> Vec<String> {
    summary
        .threshold
        .as_ref()
        .expect("check mode evaluates thresholds")
        .violations
        .iter()
        .map(|row| row.metric.clone())
        .collect()
}

#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "the memory gate samples Linux /proc"
)]
fn a_200_ms_dashboard_spike_between_two_second_samples_fails_the_gate() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let config = tmp.path().join("spike-limits.json");
    fs::write(
        &config,
        r#"{"schemaVersion":1,"limits":{"steadyRssMiB":100,"peakRssMiB":100,"childrenPeakRssMiB":16}}"#,
    )
    .expect("write limits");
    let script = write_spiking_dashboard_py(tmp.path(), "spike.py", "server");
    let summary = run_two_second_gate_on(&script, &config);
    assert!(
        summary.memory.steady_median_rss_mib < 100.0,
        "the spike is short, so the steady median stays low: {:?}",
        summary.memory
    );
    assert!(
        summary.memory.peak_rss_mib > 150.0,
        "the 150 MiB spike must be in the dashboard peak: {:?}",
        summary.memory
    );
    assert!(summary.memory.total_peak_rss_mib >= summary.memory.peak_rss_mib);
    assert_eq!(violated_metrics(&summary), vec!["peakRssMiB".to_string()]);
    assert!(!summary.ok);
    let serialized = serde_json::to_value(&summary).expect("serialize summary");
    assert_eq!(serialized["memory"]["peakRssSource"], "dashboard-vmhwm");
    assert!(format_human_summary(&summary).contains("(dashboard VmHWM)"));
}

#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "the memory gate samples Linux /proc"
)]
fn a_short_lived_helper_between_two_second_samples_is_counted() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let config = tmp.path().join("helper-limits.json");
    fs::write(
        &config,
        r#"{"schemaVersion":1,"limits":{"steadyRssMiB":100,"peakRssMiB":100,"childrenPeakRssMiB":16}}"#,
    )
    .expect("write limits");
    let script = write_spiking_dashboard_py(tmp.path(), "helper.py", "child");
    let summary = run_two_second_gate_on(&script, &config);
    assert!(
        summary.memory.children_peak_rss_mib > 48.0,
        "the 48 MiB helper must be in the children peak: {:?}",
        summary.memory
    );
    assert!(summary.memory.max_children >= 1);
    assert!(
        summary.memory.total_peak_rss_mib
            >= summary.memory.children_peak_rss_mib + summary.memory.steady_median_rss_mib * 0.5
    );
    assert_eq!(
        violated_metrics(&summary),
        vec!["childrenPeakRssMiB".to_string()]
    );
    assert!(!summary.ok);
    let serialized = serde_json::to_value(&summary).expect("serialize summary");
    assert_eq!(
        serialized["memory"]["childrenPeakRssSource"],
        "helper-rss-polls"
    );
    assert!(
        serialized["memory"]["largestHelperHwmMiB"]
            .as_f64()
            .is_some_and(|mib| mib >= 48.0),
        "the helper's own VmHWM stays a separate reading: {}",
        serialized["memory"]["largestHelperHwmMiB"]
    );
}

#[cfg(target_os = "linux")]
fn write_inventory_gated_dashboard_py(
    dir: &Path,
    filename: &str,
    trace_path: &Path,
    unavailable_analytics_probes: usize,
    post_barrier_no_inventory: bool,
) -> PathBuf {
    let script_path = dir.join(filename);
    let trace_str = trace_path.to_string_lossy().into_owned();
    let source = format!(
        r#"import gzip
import http.server
import json
import os
import signal
import sys
import urllib.parse

args = sys.argv[1:]
port = int(args[args.index('--port') + 1]) if '--port' in args else 0
trace_path = {trace_str:?}
threshold = {unavailable_analytics_probes}
post_barrier_no_inventory = {post_barrier_no_inventory}
state = {{'probe_calls': 0, 'analytics_published': False}}

def record(event):
    with open(trace_path, 'a', encoding='utf-8') as fh:
        fh.write(event + '\n')

class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'
    def log_message(self, fmt, *a):
        pass
    def do_GET(self):
        path = self.path
        if path == '/api/health':
            body = b'{{"ok":true}}'
            self.send_response(200)
            self.send_header('Content-Type', 'application/json')
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        if path == '/api/auth/setup':
            body = b'{{"configured":false}}'
            self.send_response(200)
            self.send_header('Content-Type', 'application/json')
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        if path.startswith('/api/accounts/dashboard'):
            record('dashboard:200')
            body = json.dumps({{'schemaVersion': 1, 'accounts': [{{'id': 'claude:synth-01', 'provider': 'claude'}}]}}).encode('utf-8')
            self.send_response(200)
            self.send_header('Content-Type', 'application/json')
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        parsed = urllib.parse.urlparse(path)
        if parsed.path in ('/api/accounts/analytics', '/api/accounts/analytics/'):
            qs = urllib.parse.parse_qs(parsed.query)
            preset = qs.get('range', [''])[0]
            account = qs.get('account', [''])[0]
            refresh = qs.get('refresh', [''])[0]
            no_inv_msg = 'Current account inventory is unavailable. Stored quota readings are shown where the account can be identified.'
            if account == 'aac-gate-inventory-check':
                state['probe_calls'] += 1
                if threshold == 0 or state['probe_calls'] <= threshold:
                    record(f'probe:unavailable:refresh={{refresh}}')
                    payload = {{
                        'stale': True,
                        'refreshing': False,
                        'range': {{'preset': preset}},
                        'history': {{
                            'status': 'unavailable',
                            'sampleCount': 0,
                            'message': no_inv_msg,
                        }},
                        'activity': {{'status': 'ok', 'byDay': []}},
                    }}
                else:
                    state['analytics_published'] = True
                    record(f'probe:ready:refresh={{refresh}}')
                    payload = {{
                        'stale': False,
                        'refreshing': False,
                        'range': {{'preset': preset}},
                        'history': {{
                            'status': 'ok',
                            'sampleCount': 0,
                            'message': 'No measured quota history is available for this selection yet.',
                        }},
                        'activity': {{'status': 'ok', 'byDay': []}},
                    }}
                body = gzip.compress(json.dumps(payload).encode('utf-8'))
                self.send_response(200)
                self.send_header('Content-Type', 'application/json')
                self.send_header('Content-Encoding', 'gzip')
                self.send_header('Content-Length', str(len(body)))
                self.end_headers()
                self.wfile.write(body)
                return
            published = state['analytics_published']
            if not published:
                record('scheduled:early')
                ok_reply = False
            elif post_barrier_no_inventory:
                record('scheduled:post-barrier-unavailable')
                ok_reply = False
            else:
                record('scheduled:ok')
                ok_reply = True
            payload = {{
                'stale': not ok_reply,
                'refreshing': False,
                'range': {{'preset': preset}},
                'history': {{
                    'status': 'ok' if ok_reply else 'unavailable',
                    'sampleCount': 19 if ok_reply else 0,
                    'message': 'Every changed quota reading is kept for 90 days, and hourly and daily summaries are kept after that. Missing readings remain gaps; percentages and balances are not added or averaged.' if ok_reply else no_inv_msg,
                }},
                'activity': {{'status': 'ok', 'byDay': [{{'date': '2026-11-25'}}]}},
            }}
            body = gzip.compress(json.dumps(payload).encode('utf-8'))
            self.send_response(200)
            self.send_header('Content-Type', 'application/json')
            self.send_header('Content-Encoding', 'gzip')
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        body = b'{{"ok":true}}'
        self.send_response(200)
        self.send_header('Content-Type', 'application/json')
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        length = int(self.headers.get('Content-Length', '0'))
        if length > 0:
            self.rfile.read(length)
        if self.path == '/api/auth/setup':
            body = b'{{"ok":true}}'
            self.send_response(201)
            self.send_header('Content-Type', 'application/json')
            self.send_header('Set-Cookie', 'aac_session=fake-token; HttpOnly; Path=/')
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        self.send_response(404)
        self.send_header('Content-Length', '0')
        self.end_headers()

server = http.server.ThreadingHTTPServer(('127.0.0.1', port), Handler)
def handle_term(_sig, _frame):
    os._exit(0)
signal.signal(signal.SIGTERM, handle_term)
server.serve_forever()
"#,
        trace_str = trace_str,
        unavailable_analytics_probes = unavailable_analytics_probes,
        post_barrier_no_inventory = if post_barrier_no_inventory {
            "True"
        } else {
            "False"
        },
    );
    fs::write(&script_path, source).expect("write inventory-gated dashboard");
    script_path
}

#[cfg(target_os = "linux")]
#[test]
fn analytics_polls_wait_for_first_inventory_publish_and_fail_on_timeout() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let analytics_route = default_poll_plan()
        .into_iter()
        .find(|r| r.name == "analytics7d")
        .expect("a7d");

    let trace_ok = tmp.path().join("trace-ok.log");
    let delayed_script =
        write_inventory_gated_dashboard_py(tmp.path(), "delayed.py", &trace_ok, 3, false);
    let mut opts = RunOptions::default_for(&repo_root());
    opts.duration_sec = 0.3;
    opts.steady_after_sec = 0.0;
    opts.sample_interval_sec = 0.2;
    opts.check = false;
    opts.inventory_wait_timeout_ms = 5_000;
    opts.poll_plan = Some(vec![PollRoute {
        offset_sec: 0.0,
        ..analytics_route.clone()
    }]);
    opts.launcher_path = Some(PathBuf::from("python3"));
    opts.launcher_args = Some(vec![
        delayed_script.to_string_lossy().into(),
        "--port".into(),
        "{port}".into(),
    ]);
    let sum = run_memory_budget(&repo_root(), &opts).expect("delayed publish succeeds");
    assert!(sum.ok, "route failures: {:?}", sum.route_failures);
    let row = sum.routes.get("analytics7d").expect("analytics7d row");
    assert_eq!(row.calls, 1);
    assert_eq!(row.ok, 1);
    assert_eq!(row.analytics_polls.len(), 1);
    assert!(row.analytics_polls[0].ok);
    let events: Vec<String> = fs::read_to_string(&trace_ok)
        .expect("read ok trace")
        .lines()
        .map(str::to_owned)
        .collect();
    assert!(
        !events.iter().any(|e| e.starts_with("dashboard:")),
        "readiness wait must observe Analytics owner directly without polling /api/accounts/dashboard: {events:?}"
    );
    assert!(
        !events.iter().any(|e| e.contains("refresh=true")),
        "readiness wait must be passive (never refresh=true): {events:?}"
    );
    let unavailable_probes = events
        .iter()
        .filter(|e| e.as_str() == "probe:unavailable:refresh=false")
        .count();
    assert_eq!(
        unavailable_probes, 3,
        "expected 3 unavailable Analytics probes before publish: {events:?}"
    );
    let first_ready = events
        .iter()
        .position(|e| e == "probe:ready:refresh=false")
        .expect("Analytics probe ready recorded");
    let first_scheduled = events
        .iter()
        .position(|e| e.starts_with("scheduled:"))
        .expect("scheduled analytics poll recorded");
    assert!(
        first_scheduled > first_ready,
        "scheduled analytics must start only after Analytics owner publishes inventory: {events:?}"
    );
    assert!(
        !events.iter().any(|e| e == "scheduled:early"),
        "no early scheduled analytics poll allowed: {events:?}"
    );

    let trace_post_barrier = tmp.path().join("trace-post-barrier.log");
    let post_barrier_script = write_inventory_gated_dashboard_py(
        tmp.path(),
        "post_barrier.py",
        &trace_post_barrier,
        1,
        true,
    );
    let mut post_opts = RunOptions::default_for(&repo_root());
    post_opts.duration_sec = 0.3;
    post_opts.steady_after_sec = 0.0;
    post_opts.sample_interval_sec = 0.2;
    post_opts.check = false;
    post_opts.inventory_wait_timeout_ms = 5_000;
    post_opts.poll_plan = Some(vec![PollRoute {
        offset_sec: 0.0,
        ..analytics_route.clone()
    }]);
    post_opts.launcher_path = Some(PathBuf::from("python3"));
    post_opts.launcher_args = Some(vec![
        post_barrier_script.to_string_lossy().into(),
        "--port".into(),
        "{port}".into(),
    ]);
    let post_sum =
        run_memory_budget(&repo_root(), &post_opts).expect("post-barrier run returns summary");
    assert!(!post_sum.ok, "post-barrier no-inventory poll must fail run");
    let post_row = post_sum.routes.get("analytics7d").expect("analytics7d row");
    assert_eq!(post_row.calls, 1);
    assert_eq!(post_row.ok, 0);
    assert_eq!(post_row.failed, 1);
    assert_eq!(post_row.analytics_polls.len(), 1);
    assert!(!post_row.analytics_polls[0].ok);
    assert_eq!(post_row.analytics_polls[0].inventory_present, Some(false));
    assert_eq!(post_row.analytics_failures.len(), 1);
    assert_eq!(
        post_row.analytics_failures[0].inventory_present,
        Some(false)
    );
    let post_events: Vec<String> = fs::read_to_string(&trace_post_barrier)
        .expect("read post-barrier trace")
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(
        post_events
            .iter()
            .filter(|e| e.as_str() == "scheduled:post-barrier-unavailable")
            .count(),
        1,
        "post-barrier no-inventory reply must not be retried or suppressed: {post_events:?}"
    );

    let trace_timeout = tmp.path().join("trace-timeout.log");
    let never_script =
        write_inventory_gated_dashboard_py(tmp.path(), "never.py", &trace_timeout, 0, false);
    let mut timeout_opts = RunOptions::default_for(&repo_root());
    timeout_opts.duration_sec = 0.3;
    timeout_opts.steady_after_sec = 0.0;
    timeout_opts.sample_interval_sec = 0.2;
    timeout_opts.check = false;
    timeout_opts.inventory_wait_timeout_ms = 350;
    timeout_opts.poll_plan = Some(vec![PollRoute {
        offset_sec: 0.0,
        ..analytics_route
    }]);
    timeout_opts.launcher_path = Some(PathBuf::from("python3"));
    timeout_opts.launcher_args = Some(vec![
        never_script.to_string_lossy().into(),
        "--port".into(),
        "{port}".into(),
    ]);
    let err = run_memory_budget(&repo_root(), &timeout_opts)
        .expect_err("never-published analytics inventory must time out even when dashboard is 200")
        .to_string();
    assert!(
        err.contains("Analytics owner")
            && err.contains("account inventory")
            && err.contains("350 ms"),
        "unexpected timeout error: {err}"
    );
    let timeout_events = fs::read_to_string(&trace_timeout).unwrap_or_default();
    assert!(
        timeout_events.contains("probe:unavailable:refresh=false"),
        "expected passive Analytics readiness probes before timeout: {timeout_events}"
    );
    assert!(
        !timeout_events.contains("dashboard:"),
        "timeout path must not poll /api/accounts/dashboard: {timeout_events}"
    );
    assert!(
        !timeout_events.contains("scheduled:"),
        "no scheduled analytics poll may fire when inventory never published: {timeout_events}"
    );
}

#[test]
fn analytics_route_matcher_admits_canonical_and_trailing_slash_only() {
    for admitted in [
        "/api/accounts/analytics",
        "/api/accounts/analytics/",
        "/api/accounts/analytics?platform=mac&range=7d&provider=all&account=all",
        "/api/accounts/analytics/?platform=windows&range=30d&provider=all&account=all",
    ] {
        assert!(
            parse_analytics_route(admitted).is_some(),
            "expected {admitted} to match analytics route"
        );
    }
    for rejected in [
        "/api/accounts/analytics//?platform=mac&range=7d",
        "/api/accounts/analytics/export?platform=mac&range=7d",
        "/api/accounts/dashboard?platform=mac",
        "/api/status",
        "api/accounts/analytics?platform=mac&range=7d",
    ] {
        assert!(
            parse_analytics_route(rejected).is_none(),
            "expected {rejected} not to match analytics route"
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn trailing_slash_analytics_alias_runs_readiness_validation_and_recording() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let alias_route = PollRoute {
        name: "analyticsAlias".into(),
        path: "/api/accounts/analytics/?platform=mac&range=7d&provider=all&account=all".into(),
        period_sec: 60.0,
        offset_sec: 0.0,
    };

    let trace_ready = tmp.path().join("alias-ready.log");
    let gated_script =
        write_inventory_gated_dashboard_py(tmp.path(), "alias_gated.py", &trace_ready, 2, false);
    let mut gated_opts = RunOptions::default_for(&repo_root());
    gated_opts.duration_sec = 0.3;
    gated_opts.steady_after_sec = 0.0;
    gated_opts.sample_interval_sec = 0.2;
    gated_opts.check = false;
    gated_opts.inventory_wait_timeout_ms = 5_000;
    gated_opts.poll_plan = Some(vec![alias_route.clone()]);
    gated_opts.launcher_path = Some(PathBuf::from("python3"));
    gated_opts.launcher_args = Some(vec![
        gated_script.to_string_lossy().into(),
        "--port".into(),
        "{port}".into(),
    ]);
    let gated_sum = run_memory_budget(&repo_root(), &gated_opts).expect("alias readiness succeeds");
    assert!(
        gated_sum.ok,
        "route failures: {:?}",
        gated_sum.route_failures
    );
    let gated_row = gated_sum
        .routes
        .get("analyticsAlias")
        .expect("analyticsAlias row");
    assert_eq!(gated_row.calls, 1);
    assert_eq!(gated_row.ok, 1);
    assert_eq!(gated_row.analytics_polls.len(), 1);
    assert!(gated_row.analytics_polls[0].ok);
    let ready_events: Vec<String> = fs::read_to_string(&trace_ready)
        .expect("read alias ready trace")
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(
        ready_events
            .iter()
            .filter(|e| e.as_str() == "probe:unavailable:refresh=false")
            .count(),
        2,
        "trailing-slash alias must trigger readiness wait: {ready_events:?}"
    );
    assert!(
        ready_events
            .iter()
            .any(|e| e == "probe:ready:refresh=false"),
        "expected ready probe for alias: {ready_events:?}"
    );
    assert!(
        !ready_events.iter().any(|e| e == "scheduled:early"),
        "alias must not poll before readiness completes: {ready_events:?}"
    );

    let swr_script = write_fake_dashboard_py(tmp.path(), "alias_swr.py", false, "", 0, "swr-ok");
    let mut swr_opts = RunOptions::default_for(&repo_root());
    swr_opts.duration_sec = 0.3;
    swr_opts.steady_after_sec = 0.0;
    swr_opts.sample_interval_sec = 0.2;
    swr_opts.check = false;
    swr_opts.poll_plan = Some(vec![alias_route.clone()]);
    swr_opts.launcher_path = Some(PathBuf::from("python3"));
    swr_opts.launcher_args = Some(vec![
        swr_script.to_string_lossy().into(),
        "--port".into(),
        "{port}".into(),
    ]);
    let swr_sum = run_memory_budget(&repo_root(), &swr_opts).expect("alias swr succeeds");
    assert!(swr_sum.ok, "route failures: {:?}", swr_sum.route_failures);
    let swr_row = swr_sum
        .routes
        .get("analyticsAlias")
        .expect("analyticsAlias swr row");
    assert_eq!(swr_row.analytics_polls.len(), 1);
    assert!(swr_row.analytics_polls[0].ok);
    assert_eq!(swr_row.analytics_polls[0].stale, Some(true));
    assert_eq!(swr_row.analytics_polls[0].refreshing, Some(true));

    let bad_script =
        write_fake_dashboard_py(tmp.path(), "alias_unavail.py", false, "", 0, "unavailable");
    let mut bad_opts = RunOptions::default_for(&repo_root());
    bad_opts.duration_sec = 0.3;
    bad_opts.steady_after_sec = 0.0;
    bad_opts.sample_interval_sec = 0.2;
    bad_opts.check = false;
    bad_opts.poll_plan = Some(vec![alias_route]);
    bad_opts.launcher_path = Some(PathBuf::from("python3"));
    bad_opts.launcher_args = Some(vec![
        bad_script.to_string_lossy().into(),
        "--port".into(),
        "{port}".into(),
    ]);
    let bad_sum = run_memory_budget(&repo_root(), &bad_opts).expect("alias unavailable summary");
    assert!(!bad_sum.ok, "alias HTTP-200 unavailable must fail run");
    let bad_row = bad_sum
        .routes
        .get("analyticsAlias")
        .expect("analyticsAlias bad row");
    assert_eq!(bad_row.calls, 1);
    assert_eq!(bad_row.ok, 0);
    assert_eq!(bad_row.failed, 1);
    assert_eq!(bad_row.analytics_polls.len(), 1);
    assert!(!bad_row.analytics_polls[0].ok);
    assert_eq!(bad_row.analytics_polls[0].inventory_present, Some(false));
    assert_eq!(bad_row.analytics_failures.len(), 1);
    assert_eq!(bad_row.analytics_failures[0].inventory_present, Some(false));
}
