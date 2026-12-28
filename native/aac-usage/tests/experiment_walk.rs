#[cfg(unix)]
mod unix_permissions {
    use aac_usage::discover::{self, Env};
    use aac_usage::protocol;
    use serde_json::{Value, json};
    use std::fs;
    use std::path::Path;
    use std::time::Duration;

    fn scan(home: &Path) -> Value {
        let request = protocol::parse_request(
            json!({"kinds": ["claude", "codex"], "minDateMs": 1_790_000_000_000u64, "deadlineMs": 60_000})
                .to_string()
                .as_bytes(),
        )
        .unwrap();
        protocol::scan(&request, home, &Env::new())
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

    fn failed_names(failed: &std::collections::HashMap<&'static str, Vec<std::path::PathBuf>>) -> Vec<String> {
        let mut list: Vec<String> = failed
            .iter()
            .map(|(kind, paths)| format!("{kind}:{}", paths.len()))
            .collect();
        list.sort();
        list
    }

    fn both_walkers(home: &Path) -> (Vec<String>, Vec<String>) {
        let cache = tempfile::tempdir().unwrap();
        let plain = discover::experiment_roots(home, Duration::from_secs(10));
        let indexed =
            discover::experiment_roots_indexed(home, &cache.path().join("index"), Duration::from_secs(10), 20_000);
        (failed_names(&plain.failed), failed_names(&indexed.failed))
    }

    #[cfg(unix)]
    #[test]
    fn a_log_free_unlistable_child_never_reports_an_experiment_failure() {
        use std::os::unix::fs::PermissionsExt;
        assert_ne!(unsafe { libc::geteuid() }, 0, "run permission regressions unprivileged");
        let home = tempfile::tempdir().unwrap();
        let child = home.path().join("srv-backup");
        fs::create_dir_all(&child).unwrap();
        fs::write(child.join("notes.txt"), "unrelated\n").unwrap();
        fs::set_permissions(&child, fs::Permissions::from_mode(0o311)).unwrap();
        let walkers = both_walkers(home.path());
        let answer = scan(home.path());
        fs::set_permissions(&child, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(walkers, (Vec::new(), Vec::new()));
        for kind in ["claude", "codex"] {
            assert!(failed_causes(&answer, kind).is_empty(), "{answer}");
            assert_ne!(answer["kinds"][kind]["partial"], true, "{answer}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_kind_named_folder_that_cannot_be_listed_still_reports_unreadable() {
        use std::os::unix::fs::PermissionsExt;
        assert_ne!(unsafe { libc::geteuid() }, 0, "run permission regressions unprivileged");
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join("claude");
        fs::create_dir_all(folder.join("projects")).unwrap();
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o311)).unwrap();
        let walkers = both_walkers(home.path());
        let answer = scan(home.path());
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(walkers, (vec!["claude:1".to_string()], vec!["claude:1".to_string()]));
        assert!(
            failed_causes(&answer, "claude")
                .iter()
                .any(|cause| cause.contains("permission_denied")),
            "{answer}"
        );
        assert_eq!(answer["kinds"]["claude"]["partial"], true, "{answer}");
        assert_ne!(answer["kinds"]["codex"]["partial"], true, "{answer}");
    }
}
