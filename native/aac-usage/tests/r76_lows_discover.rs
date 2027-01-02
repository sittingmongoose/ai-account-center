#[cfg(unix)]
mod unix_permissions_and_symlinks {
    use aac_usage::discover::{self, Env};
    use aac_usage::protocol;
    use serde_json::{Map, Value, json};
    use std::fs;
    use std::path::Path;
    use std::time::Duration;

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

    fn scan_with(home: &Path, fingerprints: Map<String, Value>) -> Value {
        let request = protocol::parse_request(
            json!({"kinds": ["claude", "codex"], "minDateMs": 1_790_000_000_000u64, "deadlineMs": 60_000,
               "fingerprints": fingerprints})
            .to_string()
            .as_bytes(),
        )
        .unwrap();
        protocol::scan(&request, home, &Env::new())
    }

    fn scan(home: &Path) -> Value {
        scan_with(home, Map::new())
    }

    fn prior_of(answer: &Value) -> Map<String, Value> {
        prior_of_kinds(answer, &["claude", "codex"])
    }

    fn prior_of_kinds(answer: &Value, kinds: &[&str]) -> Map<String, Value> {
        let mut fingerprints = Map::new();
        for kind in kinds {
            if let Some(prints) = answer["kinds"][kind].get("fingerprints") {
                fingerprints.insert((*kind).to_string(), prints.clone());
            }
        }
        fingerprints
    }

    fn scan_kinds(home: &Path, kinds: &[&str], fingerprints: Map<String, Value>) -> Value {
        let request = protocol::parse_request(
            json!({"kinds": kinds, "minDateMs": 1_790_000_000_000u64, "deadlineMs": 60_000,
               "fingerprints": fingerprints})
            .to_string()
            .as_bytes(),
        )
        .unwrap();
        protocol::scan(&request, home, &Env::new())
    }

    fn omp_event(at: i64) -> String {
        json!({"type": "message", "timestamp": at, "message": {
        "role": "assistant", "model": "fixture-model", "provider": "fixture-provider",
        "usage": {"input": 100, "output": 20, "cacheRead": 0, "cacheWrite": 0}}})
        .to_string()
            + "\n"
    }

    fn muse_event(input: u64) -> String {
        json!({"recorded_at": 1_791_000_000i64, "payload": {"event": {
        "kind": "model_completed", "model": "glm-5",
        "usage": {"input_tokens": input, "output_tokens": 10, "cache_read_tokens": 0, "cache_write_tokens": 0}}}})
        .to_string()
            + "\n"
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

    fn names(paths: &[std::path::PathBuf]) -> Vec<String> {
        paths
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    }

    fn failed_candidates(home: &Path) -> (Vec<String>, Vec<String>) {
        let env = Env::new();
        let instances: Vec<discover::T3Instance> = Vec::new();
        let found = discover::signature_homes(home);
        let claude = discover::claude_roots(home, &env, &[], &instances, &found);
        let codex = discover::codex_roots(home, &env, &[], &instances, &found);
        let causes = |plan: &discover::RootPlan| -> Vec<String> {
            plan.search_failures
                .iter()
                .map(|(path, cause)| format!("{cause} {}", path.display()))
                .collect()
        };
        (causes(&claude), causes(&codex))
    }

    fn failed_causes(answer: &Value, kind: &str) -> Vec<String> {
        answer["discovery"]["kinds"][kind]["roots"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|root| root["state"] == "unreadable")
            .map(|root| {
                format!(
                    "{} {}",
                    root["origin"].as_str().unwrap(),
                    root["cause"].as_str().unwrap()
                )
            })
            .collect()
    }

    fn walkers(home: &Path) -> (bool, bool) {
        let cache = tempfile::tempdir().unwrap();
        let plain = discover::experiment_roots(home, Duration::from_secs(10));
        let indexed =
            discover::experiment_roots_indexed(home, &cache.path().join("index"), Duration::from_secs(10), 20_000);
        (plain.optional_limited, indexed.optional_limited)
    }

    #[cfg(unix)]
    #[test]
    fn a_codex_home_whose_marker_link_dangles_is_still_found() {
        assert_ne!(unsafe { libc::geteuid() }, 0, "run permission regressions unprivileged");
        let home = tempfile::tempdir().unwrap();
        let linked = home.path().join("codex-linked-auth");
        write(
            &linked.join("sessions/2026/10/01/rollout-2026-10-01T15-00-00-eeeeeeee-0000-0000-0000-000000000001.jsonl"),
            &rollout("dangling-auth-1", 200),
        );
        std::os::unix::fs::symlink("/nonexistent/aac-r76-lows/auth.json", linked.join("auth.json")).unwrap();
        let configured = home.path().join("codex-linked-config");
        write(
            &configured
                .join("archived_sessions/rollout-2026-10-01T15-00-00-ffffffff-0000-0000-0000-000000000002.jsonl"),
            &rollout("dangling-config-2", 300),
        );
        std::os::unix::fs::symlink("/nonexistent/aac-r76-lows/config.toml", configured.join("config.toml")).unwrap();
        let found = discover::signature_homes(home.path());
        let (codex, claude, limit) = (found.codex, found.claude, found.limit);
        let answer = scan(home.path());
        assert_eq!(
            names(&codex),
            vec!["codex-linked-auth", "codex-linked-config"],
            "{codex:?}"
        );
        assert!(claude.is_empty(), "{claude:?}");
        assert_eq!(limit, None);
        assert_eq!(events(&answer, "codex"), 2, "{answer}");
        assert_ne!(answer["kinds"]["codex"]["partial"], true, "{answer}");
    }

    #[cfg(unix)]
    #[test]
    fn a_readable_log_free_child_keeps_the_signature_search_clean() {
        use std::os::unix::fs::PermissionsExt;
        assert_ne!(unsafe { libc::geteuid() }, 0, "run permission regressions unprivileged");
        let home = tempfile::tempdir().unwrap();
        let blind = home.path().join("log-free-copy");
        write(&blind.join("notes.txt"), "unrelated\n");
        write(
            &home.path().join(
                "codex-real/sessions/2026/10/01/rollout-2026-10-01T15-00-00-aaaaaaaa-0000-0000-0000-000000000001.jsonl",
            ),
            &rollout("readable-child-1", 400),
        );
        write(&home.path().join("codex-real/config.toml"), "");
        fs::set_permissions(&blind, fs::Permissions::from_mode(0o644)).unwrap();
        let (claude, codex) = failed_candidates(home.path());
        let answer = scan(home.path());
        fs::set_permissions(&blind, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!((claude, codex), (Vec::new(), Vec::new()));
        assert!(failed_causes(&answer, "claude").is_empty(), "{answer}");
        assert!(failed_causes(&answer, "codex").is_empty(), "{answer}");
        assert_ne!(answer["kinds"]["claude"]["partial"], true, "{answer}");
        assert_ne!(answer["kinds"]["codex"]["partial"], true, "{answer}");
        assert_eq!(events(&answer, "codex"), 1, "{answer}");
    }

    #[cfg(unix)]
    #[test]
    fn an_unlistable_folder_that_is_not_named_for_a_kind_still_marks_the_search_limited() {
        use std::os::unix::fs::PermissionsExt;
        assert_ne!(unsafe { libc::geteuid() }, 0, "run permission regressions unprivileged");
        let home = tempfile::tempdir().unwrap();
        let lab = home.path().join("lab");
        write(
            &lab.join("claude/projects/2026-10-01/p.jsonl"),
            &claude_line("lab-claude-1", "lab-claude"),
        );
        write(
            &lab.join(
                "codex/sessions/2026/10/01/rollout-2026-10-01T15-00-00-dddddddd-0000-0000-0000-000000000003.jsonl",
            ),
            &rollout("lab-codex-3", 500),
        );
        let first = scan(home.path());
        assert_eq!(walkers(home.path()), (false, false));
        assert_eq!(events(&first, "claude"), 1, "{first}");
        assert_eq!(events(&first, "codex"), 1, "{first}");
        fs::set_permissions(&lab, fs::Permissions::from_mode(0o311)).unwrap();
        let limited = walkers(home.path());
        let second = scan_with(home.path(), prior_of(&first));
        fs::set_permissions(&lab, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(limited, (true, true));
        for kind in ["claude", "codex"] {
            assert!(
                failed_causes(&second, kind).is_empty(),
                "no permission failure: {second}"
            );
            assert_eq!(second["kinds"][kind]["optionalSearchLimited"], true, "{second}");
            assert_eq!(second["kinds"][kind]["partial"], true, "{second}");
            assert!(
                second["kinds"][kind]["unconfirmedFiles"]
                    .as_u64()
                    .is_some_and(|count| count >= 1),
                "{second}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_unlistable_home_keeps_saved_omp_and_muse_prints() {
        use std::os::unix::fs::PermissionsExt;
        assert_ne!(unsafe { libc::geteuid() }, 0, "run permission regressions unprivileged");
        let home = tempfile::tempdir().unwrap();
        write(
            &home.path().join("lab/omp/2026-10-01_session.jsonl"),
            &omp_event(1_791_000_000_000),
        );
        write(&home.path().join("lab/muse/session.jsonl"), &muse_event(100));
        let kinds = ["omp", "muse"];
        let first = scan_kinds(home.path(), &kinds, Map::new());
        assert_eq!(walkers(home.path()), (false, false));
        assert_eq!(events(&first, "omp"), 1, "{first}");
        assert_eq!(events(&first, "muse"), 1, "{first}");
        fs::set_permissions(home.path(), fs::Permissions::from_mode(0o311)).unwrap();
        let limited = walkers(home.path());
        let second = scan_kinds(home.path(), &kinds, prior_of_kinds(&first, &kinds));
        fs::set_permissions(home.path(), fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(limited, (true, true));
        for kind in kinds {
            assert!(
                second["kinds"][kind]["unreadableFolders"].is_null(),
                "a home that cannot be listed is not an unreadable folder: {second}"
            );
            assert!(
                failed_causes(&second, kind).is_empty(),
                "no permission failure: {second}"
            );
            assert_eq!(second["kinds"][kind]["optionalSearchLimited"], true, "{second}");
            assert_eq!(second["kinds"][kind]["partial"], true, "{second}");
            assert!(
                second["kinds"][kind]["unconfirmedFiles"]
                    .as_u64()
                    .is_some_and(|count| count >= 1),
                "the saved {kind} print is unconfirmed, not dropped: {second}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_unlistable_home_named_for_a_kind_still_marks_the_search_limited() {
        use std::os::unix::fs::PermissionsExt;
        assert_ne!(unsafe { libc::geteuid() }, 0, "run permission regressions unprivileged");
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("claude");
        write(
            &home.join("lab/omp/2026-10-01_session.jsonl"),
            &omp_event(1_791_000_000_000),
        );
        write(&home.join("lab/muse/session.jsonl"), &muse_event(100));
        let kinds = ["omp", "muse"];
        let first = scan_kinds(&home, &kinds, Map::new());
        assert_eq!(walkers(&home), (false, false));
        assert_eq!(events(&first, "omp"), 1, "{first}");
        assert_eq!(events(&first, "muse"), 1, "{first}");
        fs::set_permissions(&home, fs::Permissions::from_mode(0o311)).unwrap();
        let limited = walkers(&home);
        let second = scan_kinds(&home, &kinds, prior_of_kinds(&first, &kinds));
        fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(
            limited,
            (true, true),
            "a home named for a kind is the user's home at depth 0, so its failure limits every search"
        );
        for kind in kinds {
            assert!(
                second["kinds"][kind]["unreadableFolders"].is_null(),
                "a home that cannot be listed is not an unreadable folder: {second}"
            );
            assert!(
                failed_causes(&second, kind).is_empty(),
                "no permission failure: {second}"
            );
            assert_eq!(second["kinds"][kind]["optionalSearchLimited"], true, "{second}");
            assert_eq!(second["kinds"][kind]["partial"], true, "{second}");
            assert!(
                second["kinds"][kind]["unconfirmedFiles"]
                    .as_u64()
                    .is_some_and(|count| count >= 1),
                "the saved {kind} print is unconfirmed, not dropped: {second}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_unlistable_folder_in_home_named_for_a_kind_still_limits_the_other_searches() {
        use std::os::unix::fs::PermissionsExt;
        assert_ne!(unsafe { libc::geteuid() }, 0, "run permission regressions unprivileged");
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join("claude");
        write(
            &folder.join("omp/2026-10-01_session.jsonl"),
            &omp_event(1_791_000_000_000),
        );
        write(&folder.join("muse/session.jsonl"), &muse_event(100));
        let kinds = ["omp", "muse"];
        let first = scan_kinds(home.path(), &kinds, Map::new());
        assert_eq!(walkers(home.path()), (false, false));
        assert_eq!(events(&first, "omp"), 1, "{first}");
        assert_eq!(events(&first, "muse"), 1, "{first}");
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o311)).unwrap();
        let limited = walkers(home.path());
        let second = scan_kinds(home.path(), &kinds, prior_of_kinds(&first, &kinds));
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(
            limited,
            (true, true),
            "a folder in home can hold roots of every kind, whatever its own name"
        );
        for kind in kinds {
            assert_eq!(second["kinds"][kind]["optionalSearchLimited"], true, "{second}");
            assert_eq!(second["kinds"][kind]["partial"], true, "{second}");
        }
    }
}
