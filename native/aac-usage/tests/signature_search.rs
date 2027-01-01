use aac_usage::{discover, fsx, protocol};
use serde_json::json;
use std::fs;
use std::path::Path;

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn rollout(session: &str, input: u64) -> String {
    let at = "2026-10-01T15:05:00Z";
    [
        json!({"timestamp": at, "type": "session_meta", "payload": {"id": session, "model_provider": "openai", "cwd": "/home/u/proj"}}),
        json!({"timestamp": at, "type": "turn_context", "payload": {"model": "gpt-6.1-sol"}}),
        json!({"timestamp": at, "type": "event_msg", "payload": {"type": "token_count", "info": {
            "total_token_usage": {"input_tokens": input, "cached_input_tokens": 0, "output_tokens": 10},
            "last_token_usage": {"input_tokens": input, "cached_input_tokens": 0, "output_tokens": 10}}}}),
    ]
    .iter()
    .map(|v| v.to_string())
    .collect::<Vec<_>>()
    .join("\n")
        + "\n"
}

fn claude_line(id: &str, session: &str) -> String {
    json!({"type": "assistant", "timestamp": "2026-10-01T15:05:00Z", "sessionId": session, "cwd": "/home/u/p",
        "requestId": format!("r-{id}"),
        "message": {"id": id, "model": "claude-opus-5-5", "usage": {"input_tokens": 100, "output_tokens": 20}}})
    .to_string()
        + "\n"
}

fn names(paths: &[std::path::PathBuf]) -> Vec<String> {
    paths
        .iter()
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect()
}

fn scan_codex(home: &Path) -> serde_json::Value {
    let request = protocol::parse_request(
        json!({"kinds": ["codex"], "minDateMs": 1_790_000_000_000u64, "deadlineMs": 60_000})
            .to_string()
            .as_bytes(),
    )
    .unwrap();
    protocol::scan(&request, home, &aac_usage::discover::Env::new())
}

fn codex_events(answer: &serde_json::Value) -> u64 {
    answer["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["k"] == "codex")
        .map(|row| row["n"].as_u64().unwrap())
        .sum()
}

#[test]
fn the_signature_search_lists_each_folder_it_holds_once() {
    let home = tempfile::tempdir().unwrap();
    for name in ["alpha", "beta", "gamma", "delta", "epsilon"] {
        write(&home.path().join(name).join("notes.txt"), "unrelated\n");
    }
    write(&home.path().join("zeta/projects/p/z.jsonl"), &claude_line("z1", "z"));
    fsx::reset_listings();
    let (codex, claude, limit) = discover::signature_homes(home.path());
    let listed = fsx::listings();
    assert_eq!((codex.len(), claude.len(), limit), (0, 0, None));
    assert_eq!(listed, 1 + 6, "the search opened {listed} folders");
}

#[test]
fn a_sessions_folder_with_a_state_ledger_is_still_a_codex_home() {
    let home = tempfile::tempdir().unwrap();
    write(&home.path().join("codex-ledger/state_5.sqlite"), "");
    write(
        &home
            .path()
            .join("codex-ledger/sessions/rollout-2026-10-01T15-00-00-cccccccc-0000-0000-0000-000000000001.jsonl"),
        &rollout("ledger-1", 100),
    );
    let (codex, claude, limit) = discover::signature_homes(home.path());
    assert_eq!(names(&codex), vec!["codex-ledger"]);
    assert!(claude.is_empty(), "{claude:?}");
    assert_eq!(limit, None);
}

#[test]
fn a_codex_home_one_folder_deeper_is_found_by_what_it_holds() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    write(&h.join(".codex-lean/first/config.toml"), "");
    write(
        &h.join(".codex-lean/first/sessions/rollout-2026-10-01T15-00-00-aaaaaaaa-0000-0000-0000-000000000001.jsonl"),
        &rollout("deep-1", 400),
    );
    write(&h.join(".codex-lean/second/auth.json"), "{}");
    write(
        &h.join(
            ".codex-lean/second/archived_sessions/rollout-2026-10-01T15-00-00-aaaaaaaa-0000-0000-0000-000000000002.jsonl",
        ),
        &rollout("deep-2", 500),
    );
    let (codex, claude, limit) = discover::signature_homes(h);
    assert_eq!(limit, None);
    assert_eq!(names(&codex), vec!["first", "second"]);
    assert!(claude.is_empty(), "{claude:?}");
    assert_eq!(codex_events(&scan_codex(h)), 2);
}

#[test]
fn a_home_of_forty_folders_costs_one_folder_open_each() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    for folder in 0..40u32 {
        write(&h.join(format!("work-{folder:02}/notes.txt")), "unrelated\n");
    }
    write(&h.join("work-07/.codex/config.toml"), "");
    write(
        &h.join("work-07/.codex/sessions/rollout-2026-10-01T15-00-00-eeeeeeee-0000-0000-0000-000000000001.jsonl"),
        &rollout("cost-1", 90),
    );
    fsx::reset_listings();
    let (codex, claude, limit) = discover::signature_homes(h);
    let opened = fsx::listings();
    assert_eq!(limit, None);
    assert_eq!(codex, vec![h.join("work-07/.codex")]);
    assert!(claude.is_empty(), "{claude:?}");
    assert_eq!(opened, 1 + 40, "the search opened {opened} folders");
}

#[test]
fn a_folder_holding_only_a_rollout_file_is_not_a_codex_home() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    write(&h.join("holder/config.toml"), "");
    write(
        &h.join("holder/rollout-2026-10-01T15-00-00-bbbbbbbb-0000-0000-0000-000000000001.jsonl"),
        &rollout("look-1", 50),
    );
    write(&h.join("kept/auth.json"), "{}");
    write(
        &h.join("kept/sessions/rollout-2026-10-01T15-00-00-bbbbbbbb-0000-0000-0000-000000000002.jsonl"),
        &rollout("kept-1", 60),
    );
    let (codex, claude, limit) = discover::signature_homes(h);
    assert_eq!(limit, None);
    assert_eq!(names(&codex), vec!["kept"]);
    assert!(claude.is_empty(), "{claude:?}");
    assert_eq!(codex_events(&scan_codex(h)), 1);
}

#[test]
fn a_home_two_folders_deeper_is_not_looked_for() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    write(&h.join("work/tree/home/config.toml"), "");
    write(
        &h.join("work/tree/home/sessions/rollout-2026-10-01T15-00-00-dddddddd-0000-0000-0000-000000000001.jsonl"),
        &rollout("far-1", 900),
    );
    let (codex, claude, limit) = discover::signature_homes(h);
    assert_eq!(limit, None);
    assert!(codex.is_empty(), "{codex:?}");
    assert!(claude.is_empty(), "{claude:?}");
}

#[cfg(unix)]
#[test]
fn a_link_to_a_home_one_folder_deeper_is_counted_once() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    write(&h.join("kept/codex/config.toml"), "");
    write(
        &h.join("kept/codex/sessions/rollout-2026-10-01T15-00-00-cccccccc-0000-0000-0000-000000000001.jsonl"),
        &rollout("once-1", 700),
    );
    std::os::unix::fs::symlink(h.join("kept/codex"), h.join("linked")).unwrap();
    let (codex, claude, limit) = discover::signature_homes(h);
    assert_eq!(limit, None);
    assert_eq!(codex.len(), 1, "{codex:?}");
    assert_eq!(
        fs::canonicalize(&codex[0]).unwrap(),
        fs::canonicalize(h.join("kept/codex")).unwrap(),
        "{codex:?}"
    );
    assert!(claude.is_empty(), "{claude:?}");
    assert_eq!(codex_events(&scan_codex(h)), 1);
}

#[ignore = "100,000 entries: one lane, before and after"]
#[test]
fn the_search_on_a_hundred_thousand_entries_stays_inside_its_limits() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    for entry in 0..100_000u32 {
        write(&h.join(format!("plain-{entry:06}.txt")), "");
    }
    fsx::reset_listings();
    let started = std::time::Instant::now();
    let (codex, claude, limit) = discover::signature_homes(h);
    let spent = started.elapsed();
    let opened = fsx::listings();
    println!("RESULT 100k-entries {spent:?} opened {opened} limit {limit:?}");
    assert!(codex.is_empty(), "{codex:?}");
    assert!(claude.is_empty(), "{claude:?}");
    assert_eq!(
        limit,
        Some((
            discover::SIGNATURE_MAX_RAW_ENTRIES,
            discover::SIGNATURE_MAX_RAW_ENTRIES + 1
        ))
    );
    assert_eq!(opened, 1, "the search opened {opened} folders");
}

#[cfg(unix)]
mod unix_permissions {
    use super::*;
    use aac_usage::discover::Env;
    use aac_usage::protocol;
    use serde_json::Value;
    use std::os::unix::fs::PermissionsExt;

    fn scan(home: &Path) -> Value {
        let request = protocol::parse_request(
            json!({"kinds": ["claude", "codex"], "minDateMs": 1_790_000_000_000u64, "deadlineMs": 60_000})
                .to_string()
                .as_bytes(),
        )
        .unwrap();
        protocol::scan(&request, home, &Env::new())
    }

    fn events(answer: &Value, kind: &str) -> u64 {
        answer["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["k"] == kind)
            .map(|row| row["n"].as_u64().unwrap())
            .sum()
    }

    fn origins(answer: &Value, kind: &str) -> Vec<(String, u64)> {
        let mut list: Vec<(String, u64)> = answer["discovery"]["kinds"][kind]["roots"]
            .as_array()
            .unwrap()
            .iter()
            .map(|root| {
                (
                    root["origin"].as_str().unwrap().to_string(),
                    root["counts"]["filesFound"].as_u64().unwrap(),
                )
            })
            .collect();
        list.sort();
        list
    }

    fn failed_roots(answer: &Value, kind: &str) -> Vec<(String, String)> {
        answer["discovery"]["kinds"][kind]["roots"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|root| root["state"] == "unreadable")
            .map(|root| {
                (
                    root["origin"].as_str().unwrap().to_string(),
                    root["cause"].as_str().unwrap().to_string(),
                )
            })
            .collect()
    }

    fn failed_candidates(home: &Path) -> (Vec<String>, Vec<String>) {
        let env = Env::new();
        let instances: Vec<discover::T3Instance> = Vec::new();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let claude = discover::claude_roots(home, &env, &[], &instances, deadline);
        let codex = discover::codex_roots(home, &env, &[], &instances, deadline);
        let causes = |plan: &discover::RootPlan| -> Vec<String> {
            plan.search_failures
                .iter()
                .map(|(path, cause)| format!("{cause} {}", path.display()))
                .collect()
        };
        (causes(&claude), causes(&codex))
    }

    #[test]
    fn a_child_that_cannot_be_listed_but_holds_no_logs_is_not_a_failed_candidate() {
        assert_ne!(unsafe { libc::geteuid() }, 0, "run permission regressions unprivileged");
        let home = tempfile::tempdir().unwrap();
        let child = home.path().join("srv-backup");
        write(&child.join("notes.txt"), "unrelated\n");
        fs::set_permissions(&child, fs::Permissions::from_mode(0o311)).unwrap();
        let (claude, codex) = failed_candidates(home.path());
        fs::set_permissions(&child, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!((claude, codex), (Vec::new(), Vec::new()));
    }

    #[test]
    fn a_child_that_cannot_be_stat_into_keeps_one_named_permission_failure() {
        assert_ne!(unsafe { libc::geteuid() }, 0, "run permission regressions unprivileged");
        let home = tempfile::tempdir().unwrap();
        let child = home.path().join("protected-backup");
        fs::create_dir(&child).unwrap();
        fs::set_permissions(&child, fs::Permissions::from_mode(0o000)).unwrap();
        let (claude, codex) = failed_candidates(home.path());
        fs::set_permissions(&child, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(claude.len(), 1, "{claude:?}");
        assert_eq!(codex.len(), 1, "{codex:?}");
        assert!(claude[0].starts_with("permission_denied"), "{claude:?}");
        assert!(codex[0].starts_with("permission_denied"), "{codex:?}");
    }

    #[test]
    fn a_log_home_without_read_permission_is_still_found_and_counted() {
        assert_ne!(unsafe { libc::geteuid() }, 0, "run permission regressions unprivileged");
        let home = tempfile::tempdir().unwrap();
        let alt = home.path().join("codex-alt");
        write(&alt.join("config.toml"), "");
        write(
            &alt.join("sessions/2026/10/01/rollout-2026-10-01T15-00-00-bbbbbbbb-0000-0000-0000-000000000001.jsonl"),
            &rollout("unreadable-1", 300),
        );
        fs::set_permissions(&alt, fs::Permissions::from_mode(0o311)).unwrap();
        let answer = scan(home.path());
        fs::set_permissions(&alt, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(events(&answer, "codex"), 1, "{answer}");
        assert!(origins(&answer, "codex").contains(&("signature".into(), 1)), "{answer}");
    }

    #[test]
    fn an_unreadable_log_folder_inside_a_signature_home_reports_unreadable() {
        assert_ne!(unsafe { libc::geteuid() }, 0, "run permission regressions unprivileged");
        let home = tempfile::tempdir().unwrap();
        let alt = home.path().join("claude-alt");
        write(&alt.join(".claude.json"), "{}");
        fs::create_dir_all(alt.join("projects")).unwrap();
        fs::set_permissions(alt.join("projects"), fs::Permissions::from_mode(0o311)).unwrap();
        let answer = scan(home.path());
        fs::set_permissions(alt.join("projects"), fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(events(&answer, "claude"), 0, "{answer}");
        assert_eq!(answer["kinds"]["claude"]["partial"], true, "{answer}");
        let failed = failed_roots(&answer, "claude");
        assert!(failed.iter().any(|(_, cause)| cause == "permission_denied"), "{answer}");
    }
}
