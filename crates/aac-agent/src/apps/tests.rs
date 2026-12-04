use super::*;

#[tokio::test]
async fn rejects_callers_selecting_a_path_or_foreign_platform() {
    for invalid in [
        json!({"action":"inventory","platform":"windows","path":"fixture"}),
        json!({"action":"inventory","platform":"nas1"}),
        json!({"action":"inventory","platform":null}),
        json!({"action":"inventory","platform":if cfg!(windows) { "mac" } else { "windows" }}),
    ] {
        assert_eq!(
            run_inventory(&invalid).await.expect_err("refused").cause,
            Cause::Refused
        );
    }
}

#[test]
fn job_ids_cannot_select_a_path() {
    assert!(valid_job("cdc2d248a04f48a894be80bd777d866d"));
    for invalid in ["", "../../fixture", "cDc2d248a04f48a894be80bd777d866d"] {
        assert!(!valid_job(invalid));
    }
}

#[test]
fn version_matches_python_grammar() {
    assert_eq!(
        version(Some("codex-cli 0.50.0-alpha-1")).as_deref(),
        Some("0.50.0-alpha-1")
    );
    assert_eq!(
        version(Some("codex-cli 0.50.0+build.1")).as_deref(),
        Some("0.50.0+build.1")
    );
    assert_eq!(version(Some("0.50.0")).as_deref(), Some("0.50.0"));
    assert_eq!(
        version(Some("0.50.0-alpha.1")).as_deref(),
        Some("0.50.0-alpha.1")
    );
}

struct Idle;

impl Probe for Idle {
    async fn run(&self, _: &Path, _: &[OsString], _: u64) -> ProbeResult {
        ProbeResult::Failed(String::new())
    }
}

#[tokio::test]
async fn inventory_answers_every_reported_app_with_grok_build_before_the_adapter() {
    let root = tempfile::tempdir().expect("root");
    for platform in [Platform::Ubuntu, Platform::Mac, Platform::Windows] {
        let host = Host {
            platform,
            home: root.path().join("home"),
            local: root.path().join("home/AppData/Local"),
            roaming: root.path().join("home/AppData/Roaming"),
            program_files: root.path().join("Program Files"),
            path: Vec::new(),
            path_ext: vec![".EXE".into()],
            powershell: None,
            npm_prefix: None,
            arch: "x86_64",
            system_root: Some(root.path().join("system")),
        };
        let value = inventory(&host, &Idle).await;
        let ids: Vec<&str> = value["apps"]
            .as_array()
            .expect("apps")
            .iter()
            .map(|app| app["appId"].as_str().expect("app id"))
            .collect();
        assert_eq!(ids, aac_providers::APP_INVENTORY.to_vec());
        assert_eq!(ids.last(), Some(&"antigravity-acp"));
        let at = ids
            .iter()
            .position(|app| *app == "grok-build")
            .expect("Grok Build is reported");
        assert_eq!(ids[at - 1], "cursor-cli");
    }
}
