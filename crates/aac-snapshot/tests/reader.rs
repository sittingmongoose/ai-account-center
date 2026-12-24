//! Offline snapshot reader parity checks.
use aac_snapshot::reader::{Options, filter_snapshot};
use serde_json::json;
#[test]
fn api_credits_are_hidden_before_searching_an_older_history_file() {
    let root = tempfile::tempdir().expect("fixture");
    let now = 1_800_000_000_000;
    let generated = aac_store::usage::iso(now);
    let data = json!({"generatedAt":generated,"series":[
        {"window":"api_credits","windowLabel":"API credits","points":[[generated,null,42]]},
        {"window":"balance","windowLabel":"Balance","points":[[generated,null,9]]},
        {"window":"other_credits","windowLabel":"Credits","points":[[generated,null,3]]}
    ]});
    let file = root.path().join("history.json");
    let bytes = serde_json::to_vec(&data).expect("history");
    std::fs::write(&file, &bytes).expect("save");
    std::fs::write(
        root.path().join("usage.json"),
        br#"{"staleAfterSeconds":300}"#,
    )
    .expect("usage");
    let read = |args: &[&str]| {
        let mut opts = Options::parse(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>())
            .expect("options");
        opts.directory = Some(root.path().into());
        aac_snapshot::reader::run(&opts, now).expect("read")
    };
    let all: serde_json::Value =
        serde_json::from_str(&read(&["history", "--json", "--all"])).expect("json");
    assert_eq!(all["series"], json!([data["series"][1], data["series"][2]]));
    let text = read(&["history"]);
    assert!(text.contains("Balance") && text.contains("Credits") && !text.contains("API credits"));
    let found: serde_json::Value =
        serde_json::from_str(&read(&["history", "--window", "api_credits", "--json"]))
            .expect("search");
    assert_eq!(found["series"], json!([]));
    assert_eq!(std::fs::read(file).expect("unchanged"), bytes);
}

#[test]
fn filters_aliases_hidden_accounts_and_expired_paces() {
    let now = 1_800_000_000_000;
    let data = json!({"accounts":[
        {"provider":"codex","label":"Work","sampledAt":"2020-01-01T00:00:00Z","windows":[{"resetAt":"2020-01-02T00:00:00Z","burn":{"pace":1}}]},
        {"provider":"codex","hidden":true}, {"provider":"claude"}],
        "signIn":[{"provider":"codex"},{"provider":"claude"}]});
    let opts = Options::parse(&["--provider".into(), "openai".into()])
        .expect("valid offline reader fixture");
    let out = filter_snapshot(data, &opts, now);
    assert_eq!(
        out["accounts"]
            .as_array()
            .expect("valid offline reader fixture")
            .len(),
        1
    );
    assert_eq!(
        out["signIn"]
            .as_array()
            .expect("valid offline reader fixture")
            .len(),
        1
    );
    assert_eq!(out["accounts"][0]["windows"][0]["resetPassed"], true);
    assert!(out["accounts"][0]["windows"][0]["burn"].is_null());
}
#[test]
fn reading_at_reset_keeps_pace_and_unknown_time_removes_it() {
    let opts = Options::parse(&[]).expect("valid offline reader fixture");
    let data = json!({"accounts":[{"sampledAt":"2027-01-15T08:00:00Z","windows":[{"resetAt":"2027-01-15T08:00:00Z","burn":{"pace":5}}]}]});
    let now = aac_snapshot::js::date_parse_str("2027-01-15T08:00:01Z")
        .expect("valid offline reader fixture");
    let out = filter_snapshot(data, &opts, now);
    assert_eq!(out["accounts"][0]["windows"][0]["burn"]["pace"], 5);
    let out = filter_snapshot(
        json!({"accounts":[{"windows":[{"burn":{"pace":5}}]}]}),
        &opts,
        now,
    );
    assert!(out["accounts"][0]["windows"][0]["burn"].is_null());
}
#[test]
fn a_static_token_profile_reads_as_healthy_and_an_unreadable_one_keeps_its_reason() {
    let folder = tempfile::Builder::new()
        .prefix("aac-reader-static-")
        .tempdir()
        .expect("valid offline reader fixture")
        .keep();
    let now = aac_snapshot::js::date_parse_str("2027-01-15T08:00:00Z")
        .expect("valid offline reader fixture");
    let snapshot = json!({
        "version": 1, "generatedAt": "2027-01-15T08:00:00.000Z", "refreshSeconds": 60,
        "staleAfterSeconds": 300, "accounts": [],
        "signIn": [
            {"name": "party", "provider": "claude", "platform": "mac", "machine": "mac",
             "state": "ok", "fixCommand": "", "loggedOutAt": "2027-11-29T00:00:00Z",
             "staticToken": "sha256:b5d781900a1859d1", "account": "work", "renewedBy": "none"},
            {"name": "me", "provider": "claude", "platform": "nas1", "machine": "nas1",
             "state": "unavailable", "fixCommand": "",
             "error": "credentials file missing or unreadable"}
        ]
    });
    std::fs::write(
        folder.join("usage.json"),
        serde_json::to_vec(&snapshot).expect("valid offline reader fixture"),
    )
    .expect("valid offline reader fixture");
    let opts = Options::parse(&["--dir".into(), folder.display().to_string()])
        .expect("valid offline reader fixture");
    let out = aac_snapshot::reader::ascii(
        &aac_snapshot::reader::run(&opts, now).expect("valid offline reader fixture"),
    );
    assert!(
        out.contains(
            "  claude | mac/party: static token for work, ends 2027-11-29T00:00:00Z, renewed by: none needed."
        ),
        "{out}"
    );
    assert!(
        out.contains(
            "  claude | nas1/me: not readable on this machine. (credentials file missing or unreadable)"
        ),
        "{out}"
    );
    assert!(!out.contains("reason unknown"), "{out}");
}

#[test]
fn only_a_projected_static_token_reads_as_one_and_its_end_and_settings_warning_show() {
    let folder = tempfile::Builder::new()
        .prefix("aac-reader-static-")
        .tempdir()
        .expect("valid offline reader fixture")
        .keep();
    let now = aac_snapshot::js::date_parse_str("2027-01-15T08:00:00Z")
        .expect("valid offline reader fixture");
    let snapshot = json!({
        "version": 1, "generatedAt": "2027-01-15T08:00:00.000Z", "refreshSeconds": 60,
        "staleAfterSeconds": 300, "accounts": [],
        "signIn": [
            {"name": "party", "provider": "claude", "platform": "mac", "machine": "mac",
             "state": "unavailable", "fixCommand": "claude /login",
             "error": "credentials file missing or unreadable",
             "staticToken": "sha256:b5d781900a1859d1"},
            {"name": "default", "provider": "claude", "platform": "ubuntu", "machine": "ubuntu",
             "state": "logged_out", "fixCommand": "claude /login",
             "loggedOutAt": "2027-01-14T00:00:00Z", "staticToken": "sha256:b5d781900a1859d1"},
            {"name": "expired-cached", "provider": "claude", "platform": "mac", "machine": "mac",
             "state": "ok", "fixCommand": "", "loggedOutAt": "2027-01-14T00:00:00Z",
             "staticToken": "sha256:b5d781900a1859d1", "account": "me", "renewedBy": "none"},
            {"name": "unread", "provider": "claude", "platform": "nas1", "machine": "nas1",
             "state": "unavailable", "fixCommand": "", "loggedOutAt": null,
             "staticToken": "sha256:b5d781900a1859d1", "account": "me", "renewedBy": "none",
             "error": "end of the delivered token not read on this computer"},
            {"name": "loose", "provider": "claude", "platform": "ubuntu", "machine": "ubuntu",
             "state": "ok", "fixCommand": "", "loggedOutAt": "2027-01-25T00:00:00Z",
             "settingsWarning": "settings file is not private"}
        ]
    });
    std::fs::write(
        folder.join("usage.json"),
        serde_json::to_vec(&snapshot).expect("valid offline reader fixture"),
    )
    .expect("valid offline reader fixture");
    let opts = Options::parse(&["--dir".into(), folder.display().to_string()])
        .expect("valid offline reader fixture");
    let out = aac_snapshot::reader::ascii(
        &aac_snapshot::reader::run(&opts, now).expect("valid offline reader fixture"),
    );
    for line in [
        "  claude | mac/party: not readable on this machine. (credentials file missing or unreadable)",
        "  claude | ubuntu/default: already logged out. sign-in ended 2027-01-14T00:00:00Z. re-login: `claude /login`",
        "  claude | mac/expired-cached: static token for me ended 2027-01-14T00:00:00Z (past its deadline; awaiting recheck), renewed by: none needed.",
        "  claude | ubuntu/loose: healthy. sign-in ends 2027-01-25T00:00:00Z. (settings file is not private)",
        "  claude | nas1/unread: not readable on this machine. (end of the delivered token not read on this computer)",
    ] {
        assert!(out.lines().any(|l| l == line), "{line}\n{out}");
    }
}

#[test]
fn python_oracle_text_and_json() {
    let cases: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/reader-corpus.json"))
            .expect("valid offline reader fixture");
    let folder = tempfile::Builder::new()
        .prefix("aac-reader-")
        .tempdir()
        .expect("valid offline reader fixture")
        .keep();
    let now = aac_snapshot::js::date_parse_str("2027-01-15T08:00:00Z")
        .expect("valid offline reader fixture");
    for (i, c) in cases
        .as_array()
        .expect("valid offline reader fixture")
        .iter()
        .enumerate()
    {
        let folder = folder.join(i.to_string());
        std::fs::create_dir(&folder).expect("valid offline reader fixture");
        for (key, name) in [
            ("history", "history.json"),
            ("signins", "claude-signins.json"),
        ] {
            if !c[key].is_null() {
                std::fs::write(
                    folder.join(name),
                    serde_json::to_vec(&c[key]).expect("valid offline reader fixture"),
                )
                .expect("valid offline reader fixture");
            }
        }
        std::fs::write(
            folder.join("usage.json"),
            serde_json::to_vec(&c["snapshot"]).expect("valid offline reader fixture"),
        )
        .expect("valid offline reader fixture");
        let mut args = c["args"]
            .as_array()
            .expect("valid offline reader fixture")
            .iter()
            .map(|s| s.as_str().expect("valid offline reader fixture").to_owned())
            .collect::<Vec<_>>();
        args.extend(["--dir".into(), folder.display().to_string()]);
        let opts = Options::parse(&args).expect("valid offline reader fixture");
        let actual = aac_snapshot::reader::ascii(
            &aac_snapshot::reader::run(&opts, now).expect("valid offline reader fixture"),
        )
        .replace(&folder.display().to_string(), "/snapshot")
        .replace("/snapshot\\usage.json", "/snapshot/usage.json");
        if opts.json {
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&actual)
                    .expect("valid offline reader fixture"),
                serde_json::from_str::<serde_json::Value>(
                    c["expected"]
                        .as_str()
                        .expect("valid offline reader fixture")
                )
                .expect("valid offline reader fixture"),
                "case {i}"
            );
        } else {
            assert_eq!(
                actual,
                c["expected"]
                    .as_str()
                    .expect("valid offline reader fixture"),
                "case {i}"
            );
        }
    }
}

fn login_attention_folder(attention: serde_json::Value) -> tempfile::TempDir {
    let folder = tempfile::Builder::new()
        .prefix("aac-reader-logins-")
        .tempdir()
        .expect("valid offline reader fixture");
    let snapshot = json!({
        "version": 1, "generatedAt": "2027-01-15T08:00:00.000Z", "refreshSeconds": 60,
        "staleAfterSeconds": 300, "accounts": [], "signIn": [],
        "loginAttention": attention
    });
    std::fs::write(
        folder.path().join("usage.json"),
        serde_json::to_vec(&snapshot).expect("valid offline reader fixture"),
    )
    .expect("valid offline reader fixture");
    folder
}

const LOGIN_ATTENTION_CASES: [(&str, &str); 4] = [
    (
        r#"{"endingSoon": 0, "unapplied": 0, "unavailable": true}"#,
        "Login attention unavailable. The login list could not be read safely, so login warnings are not known. Open Logins in Accounts & Settings.",
    ),
    (
        r#"{"endingSoon": 1, "unapplied": 2}"#,
        "Login attention. 1 static login ends within 30 days. 2 delivered Claude token copies are unused by any profile on their computers. Open Logins in Accounts & Settings.",
    ),
    (
        r#"{"endingSoon": 0, "unapplied": 0, "ended": 1}"#,
        "Login attention. 1 static login has ended and is still on a computer. Open Logins in Accounts & Settings.",
    ),
    (
        r#"{"endingSoon": 2, "unapplied": 1, "ended": 3}"#,
        "Login attention. 3 static logins have ended and are still on computers. 2 static logins end within 30 days. 1 computer holds a delivered Claude token that no profile uses. Open Logins in Accounts & Settings.",
    ),
];

const RENEWAL_OFF_WORDS: &str = "turned off on purpose";
const RENEWAL_STALE_WORDS: &str = "sign-ins are not being renewed.";
const RENEWAL_RUN_AT: &str = "2027-01-15T06:00:00.000Z";
const RENEWAL_STALE_LINE: &str =
    "Claude sign-in renewal on ubuntu last ran 2h 0m ago: sign-ins are not being renewed.";
const RENEWAL_OFF_HEADER: &str = "Claude Code sign-ins";

fn renewal_folder(enabled: Option<bool>, generated_at: &str) -> tempfile::TempDir {
    let folder = tempfile::Builder::new()
        .prefix("aac-reader-switch-")
        .tempdir()
        .expect("valid offline reader fixture");
    let snapshot = json!({
        "version": 1, "generatedAt": "2027-01-15T08:00:00.000Z", "refreshSeconds": 60,
        "staleAfterSeconds": 300, "accounts": [], "signIn": []
    });
    std::fs::write(
        folder.path().join("usage.json"),
        serde_json::to_vec(&snapshot).expect("valid offline reader fixture"),
    )
    .expect("valid offline reader fixture");
    let mut signins = json!({
        "version": 1, "runner": "ubuntu", "generatedAt": generated_at,
        "staleAfterSeconds": 3600, "renewWithinHours": 12, "needsYou": [],
        "signIns": [{
            "host": "ubuntu", "profile": "default", "email": "runner@example.invalid",
            "state": "ok", "signInEndsAt": "2027-11-29T00:00:00.000Z", "lastResult": null
        }]
    });
    if let Some(enabled) = enabled {
        signins["enabled"] = json!(enabled);
    }
    std::fs::write(
        folder.path().join("claude-signins.json"),
        serde_json::to_vec(&signins).expect("valid offline reader fixture"),
    )
    .expect("valid offline reader fixture");
    folder
}

fn read_commands(folder: &tempfile::TempDir, now: i64) -> (String, String) {
    let run = |args: &[&str]| {
        let mut args = args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
        args.extend(["--dir".into(), folder.path().display().to_string()]);
        let opts = Options::parse(&args).expect("valid offline reader fixture");
        aac_snapshot::reader::ascii(
            &aac_snapshot::reader::run(&opts, now).expect("valid offline reader fixture"),
        )
    };
    (run(&[]), run(&["signins"]))
}

#[test]
fn renewal_turned_off_says_nothing_about_renewal() {
    let now = aac_snapshot::js::date_parse_str("2027-01-15T08:00:00Z")
        .expect("valid offline reader fixture");
    let folder = renewal_folder(Some(false), RENEWAL_RUN_AT);
    let (usage, signins) = read_commands(&folder, now);
    for out in [&usage, &signins] {
        assert!(!out.to_lowercase().contains("renew"), "{out}");
        assert!(!out.contains(RENEWAL_OFF_WORDS), "{out}");
        assert!(!out.contains(RENEWAL_STALE_WORDS), "{out}");
    }
    assert!(
        signins.lines().any(|line| line == RENEWAL_OFF_HEADER),
        "{signins}"
    );
}

#[test]
fn renewal_on_but_stopped_keeps_the_warning() {
    let now = aac_snapshot::js::date_parse_str("2027-01-15T08:00:00Z")
        .expect("valid offline reader fixture");
    for enabled in [Some(true), None] {
        let folder = renewal_folder(enabled, RENEWAL_RUN_AT);
        let (usage, signins) = read_commands(&folder, now);
        for out in [&usage, &signins] {
            assert!(out.contains(RENEWAL_STALE_LINE), "{out}");
            assert!(!out.contains(RENEWAL_OFF_WORDS), "{out}");
        }
        assert!(
            signins.contains("each renews by itself 12 hours"),
            "{signins}"
        );
        assert!(
            !signins.lines().any(|line| line == RENEWAL_OFF_HEADER),
            "{signins}"
        );
    }
}

#[test]
fn the_native_reader_prints_the_login_attention_line() {
    let now = aac_snapshot::js::date_parse_str("2027-01-15T08:00:00Z")
        .expect("valid offline reader fixture");
    for (attention, line) in LOGIN_ATTENTION_CASES {
        let folder = login_attention_folder(
            serde_json::from_str(attention).expect("valid offline reader fixture"),
        );
        let opts = Options::parse(&["--dir".into(), folder.path().display().to_string()])
            .expect("valid offline reader fixture");
        let out = aac_snapshot::reader::ascii(
            &aac_snapshot::reader::run(&opts, now).expect("valid offline reader fixture"),
        );
        assert!(out.lines().any(|l| l == line), "{out}");
    }
    let folder = login_attention_folder(json!({"endingSoon": 0, "unapplied": 0}));
    let opts = Options::parse(&["--dir".into(), folder.path().display().to_string()])
        .expect("valid offline reader fixture");
    let out = aac_snapshot::reader::run(&opts, now).expect("valid offline reader fixture");
    assert!(!out.contains("Login attention"), "{out}");
}

#[cfg(unix)]
#[test]
fn the_portable_reader_says_nothing_about_renewal_when_it_is_off() {
    let reader = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/agent-usage/aac-usage");
    for enabled in [Some(false), None, Some(true)] {
        let folder = renewal_folder(enabled, "2026-01-01T00:00:00.000Z");
        for command in [None, Some("signins")] {
            let mut run = std::process::Command::new("python3");
            run.arg("-I").arg(&reader);
            if let Some(command) = command {
                run.arg(command);
            }
            let output = run
                .arg("--dir")
                .arg(folder.path())
                .env_remove("AAC_USAGE_DIR")
                .output()
                .expect("python3 runs the portable reader");
            let out = String::from_utf8_lossy(&output.stdout);
            assert!(output.status.success(), "{out}");
            if enabled == Some(false) {
                assert!(!out.to_lowercase().contains("renew"), "{out}");
            } else {
                assert!(out.contains(RENEWAL_STALE_WORDS), "{out}");
            }
            assert!(!out.contains(RENEWAL_OFF_WORDS), "{out}");
        }
    }
}

#[cfg(unix)]
#[test]
fn the_portable_reader_prints_the_same_login_attention_line() {
    let reader = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/agent-usage/aac-usage");
    for (attention, line) in LOGIN_ATTENTION_CASES {
        let folder = login_attention_folder(
            serde_json::from_str(attention).expect("valid offline reader fixture"),
        );
        let output = std::process::Command::new("python3")
            .arg("-I")
            .arg(&reader)
            .arg("--dir")
            .arg(folder.path())
            .env_remove("AAC_USAGE_DIR")
            .output()
            .expect("python3 runs the portable reader");
        let out = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{out}");
        assert!(out.lines().any(|l| l == line), "{out}");
    }
}

#[test]
fn projection_markdown_and_readers_show_allowlisted_reset_ineligible_reason() {
    let now = aac_snapshot::js::date_parse_str("2027-01-15T08:00:00Z")
        .expect("valid offline reader fixture");
    let rows = vec![
        json!({
            "id": "claude:me",
            "provider": "claude",
            "providerLabel": "Claude",
            "label": "me",
            "email": "me@example.test",
            "plan": "Ultra",
            "platform": "windows",
            "source": "Verified quota on Windows",
            "status": "ok",
            "sampledAt": "2027-01-15T07:59:00.000Z",
            "isActive": false,
            "resetIneligibleReason": "surface",
            "windows": [{"key": "seven_day", "label": "Weekly usage", "usedPercent": 10}]
        }),
        json!({
            "id": "claude:secret",
            "provider": "claude",
            "providerLabel": "Claude",
            "label": "secret",
            "email": "secret@example.test",
            "plan": "Pro",
            "platform": "windows",
            "source": "Verified quota on Windows",
            "status": "ok",
            "sampledAt": "2027-01-15T07:59:00.000Z",
            "isActive": false,
            "resetIneligibleReason": "raw_provider_secret",
            "windows": [{"key": "seven_day", "label": "Weekly usage", "usedPercent": 20}]
        }),
    ];
    let projected = aac_snapshot::project_agent_usage(&rows, now, None, false);
    let accounts: Vec<serde_json::Value> = projected.iter().map(|a| a.value()).collect();
    assert_eq!(accounts[0]["resetIneligibleReason"], "surface");
    assert!(accounts[1].get("resetIneligibleReason").is_none());

    let snapshot = json!({
        "version": 1,
        "generatedAt": "2027-01-15T08:00:00.000Z",
        "refreshSeconds": 60,
        "staleAfterSeconds": 300,
        "accounts": accounts,
        "signIn": []
    });
    let md = aac_snapshot::markdown::render_snapshot_markdown(&snapshot, now);
    assert!(
        md.contains("  - Rate-limit resets: unavailable (ineligible: surface)"),
        "{md}"
    );
    assert!(!md.contains("raw_provider_secret"), "{md}");

    let folder = tempfile::Builder::new()
        .prefix("aac-reader-reset-reason-")
        .tempdir()
        .expect("valid offline reader fixture");
    let mut raw_snapshot = snapshot;
    raw_snapshot["accounts"][1]["resetIneligibleReason"] = json!("raw_provider_secret");
    std::fs::write(
        folder.path().join("usage.json"),
        serde_json::to_vec(&raw_snapshot).expect("valid offline reader fixture"),
    )
    .expect("valid offline reader fixture");
    let opts = Options::parse(&["--dir".into(), folder.path().display().to_string()])
        .expect("valid offline reader fixture");
    let native = aac_snapshot::reader::ascii(
        &aac_snapshot::reader::run(&opts, now).expect("valid offline reader fixture"),
    );
    assert!(
        native
            .lines()
            .any(|l| l == "    Rate-limit resets: unavailable (ineligible: surface)"),
        "{native}"
    );
    assert!(!native.contains("raw_provider_secret"), "{native}");

    #[cfg(unix)]
    {
        let reader = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../scripts/agent-usage/aac-usage");
        let output = std::process::Command::new("python3")
            .arg("-I")
            .arg(&reader)
            .arg("--dir")
            .arg(folder.path())
            .env_remove("AAC_USAGE_DIR")
            .output()
            .expect("python3 runs the portable reader");
        let portable = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{portable}");
        assert!(
            portable
                .lines()
                .any(|l| l == "    Rate-limit resets: unavailable (ineligible: surface)"),
            "{portable}"
        );
        assert!(!portable.contains("raw_provider_secret"), "{portable}");
    }
}

const RULES_BEGIN: &str = "<!-- aac-usage rules: start (managed by `aac-usage install-rules`; edits inside are overwritten) -->";
const RULES_END: &str = "<!-- aac-usage rules: end -->";

fn install_block_case(name: &str, initial: Option<&str>, text: &str, expected: &str) -> Vec<u8> {
    let folder = tempfile::Builder::new()
        .prefix("aac-ar43-rules-")
        .tempdir()
        .expect("valid offline reader fixture");
    let native = folder.path().join("native.md");
    let portable = folder.path().join("portable.md");
    if let Some(content) = initial {
        std::fs::write(&native, content).expect("valid offline reader fixture");
        std::fs::write(&portable, content).expect("valid offline reader fixture");
    }
    let native_result =
        aac_snapshot::reader::rules::install_block(&native, text, Some(folder.path()));
    #[cfg(unix)]
    {
        let reader = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../scripts/agent-usage/aac-usage");
        let script = "import importlib.util,importlib.machinery,sys\nloader=importlib.machinery.SourceFileLoader('aac_usage',sys.argv[1])\nspec=importlib.util.spec_from_loader('aac_usage',loader)\nmod=importlib.util.module_from_spec(spec)\nspec.loader.exec_module(mod)\nprint(mod.install_block(mod.Path(sys.argv[2]),sys.argv[3],None,mod.Path(sys.argv[4])))\n";
        let output = std::process::Command::new("python3")
            .arg("-I")
            .arg("-c")
            .arg(script)
            .arg(&reader)
            .arg(&portable)
            .arg(text)
            .arg(folder.path())
            .env_remove("AAC_USAGE_DIR")
            .output()
            .expect("python3 runs the portable reader");
        let portable_out = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let portable_bytes = std::fs::read(&portable).unwrap_or_default();
        match &native_result {
            Ok(status) => {
                assert!(output.status.success(), "{name}: {portable_out}");
                assert_eq!(portable_out, *status, "{name}");
                assert_eq!(
                    portable_bytes,
                    std::fs::read(&native).unwrap_or_default(),
                    "{name}"
                );
            }
            Err(error) => {
                assert!(!output.status.success(), "{name}");
                let stderr = String::from_utf8_lossy(&output.stderr);
                assert!(stderr.contains(error), "{name}: {stderr}");
            }
        }
    }
    match native_result {
        Ok(status) => {
            assert_eq!(status, expected, "{name}");
            std::fs::read(&native).unwrap_or_default()
        }
        Err(error) => {
            assert_eq!(expected, "error", "{name}: {error}");
            std::fs::read(&native).unwrap_or_default()
        }
    }
}

#[cfg(unix)]
fn native_rules_text(snapshot_dir: &std::path::Path) -> String {
    std::fs::create_dir_all(snapshot_dir).expect("valid offline reader fixture");
    let opts = Options::parse(&[
        "rules".into(),
        "--dir".into(),
        snapshot_dir.display().to_string(),
    ])
    .expect("valid offline reader fixture");
    let now = aac_snapshot::js::date_parse_str("2027-01-15T08:00:00Z")
        .expect("valid offline reader fixture");
    aac_snapshot::reader::run(&opts, now).expect("valid offline reader fixture")
}

#[cfg(unix)]
fn portable_rules_text(snapshot_dir: &std::path::Path) -> String {
    let reader = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/agent-usage/aac-usage");
    let output = std::process::Command::new("python3")
        .arg("-I")
        .arg(&reader)
        .arg("rules")
        .arg("--dir")
        .arg(snapshot_dir)
        .env_remove("AAC_USAGE_DIR")
        .output()
        .expect("python3 runs the portable reader");
    let out = String::from_utf8_lossy(&output.stdout).to_string();
    assert!(output.status.success(), "{out}");
    out
}

fn status_word_for(output: &str, marker_path: &std::path::Path) -> String {
    let marker = marker_path.display().to_string();
    output
        .lines()
        .find_map(|line| {
            line.split_whitespace()
                .next()
                .filter(|_| line.contains(&marker))
        })
        .unwrap_or_default()
        .to_string()
}

#[test]
fn install_block_leaves_agent_core_files_alone_with_python_parity() {
    let text = "same text\n";
    let with_old_block =
        format!("Before\n{RULES_BEGIN}\nold\n{RULES_END}\n<!-- agent-core: 2026-12-12.1 end -->\n");
    let bytes = install_block_case(
        "agent-core-with-old-block",
        Some(&with_old_block),
        text,
        "managed",
    );
    assert_eq!(bytes, with_old_block.as_bytes());
    let without_block = "Before\n<!-- agent-core: 2026-12-12.1 end -->\n";
    let bytes = install_block_case(
        "agent-core-without-block",
        Some(without_block),
        text,
        "managed",
    );
    assert_eq!(bytes, without_block.as_bytes());
    let bytes = install_block_case("fresh", None, text, "updated");
    assert_eq!(
        bytes,
        format!("{RULES_BEGIN}\n{text}{RULES_END}\n").into_bytes()
    );
    let current = format!("{RULES_BEGIN}\n{text}{RULES_END}\n");
    let bytes = install_block_case("unchanged", Some(&current), text, "unchanged");
    assert_eq!(bytes, current.as_bytes());
    let stale = format!("{RULES_BEGIN}\nold\n{RULES_END}\n");
    let bytes = install_block_case("updated", Some(&stale), text, "updated");
    assert_eq!(bytes, current.as_bytes());
    let missing_end = format!("Before\n{RULES_BEGIN}\nbroken\n");
    let bytes = install_block_case("missing-end", Some(&missing_end), text, "error");
    assert_eq!(bytes, missing_end.as_bytes());
    let hard_break = format!("Before  \n{RULES_BEGIN}\nold\n{RULES_END}\nSuffix  \n\nAfter\n");
    let bytes = install_block_case("hard-break", Some(&hard_break), text, "updated");
    assert_eq!(
        bytes,
        format!("Before  \n{RULES_BEGIN}\n{text}{RULES_END}\nSuffix  \n\nAfter\n").into_bytes()
    );
    let crlf_initial = format!("Before\r\n{RULES_BEGIN}\r\nold\r\n{RULES_END}\r\nSuffix\r\n");
    let bytes = install_block_case("crlf", Some(&crlf_initial), text, "updated");
    assert_eq!(
        bytes,
        format!(
            "Before\r\n{RULES_BEGIN}\r\n{}{RULES_END}\r\nSuffix\r\n",
            text.replace('\n', "\r\n")
        )
        .into_bytes()
    );
    let no_eol = "Before without newline";
    let bytes = install_block_case("append-no-eol", Some(no_eol), text, "updated");
    assert_eq!(
        bytes,
        format!("Before without newline\n{RULES_BEGIN}\n{text}{RULES_END}\n").into_bytes()
    );
}

#[cfg(unix)]
#[test]
fn unaccounted_hard_link_is_refused_with_python_parity() {
    let folder = tempfile::Builder::new()
        .prefix("aac-ar43-hardlink-")
        .tempdir()
        .expect("valid offline reader fixture");
    let native = folder.path().join("native.md");
    let native_alias = folder.path().join("native-alias.md");
    std::fs::write(&native, "Before\n").expect("valid offline reader fixture");
    std::fs::hard_link(&native, &native_alias).expect("valid offline reader fixture");
    let native_error =
        aac_snapshot::reader::rules::install_block(&native, "new\n", Some(folder.path()))
            .expect_err("unaccounted alias refused");
    assert!(
        native_error.contains("unaccounted hard link"),
        "{native_error}"
    );
    assert_eq!(
        std::fs::read(&native).expect("valid offline reader fixture"),
        b"Before\n"
    );
    assert_eq!(
        std::fs::read(&native_alias).expect("valid offline reader fixture"),
        b"Before\n"
    );
    let portable = folder.path().join("portable.md");
    let portable_alias = folder.path().join("portable-alias.md");
    std::fs::write(&portable, "Before\n").expect("valid offline reader fixture");
    std::fs::hard_link(&portable, &portable_alias).expect("valid offline reader fixture");
    let reader = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/agent-usage/aac-usage");
    let script = "import importlib.util,importlib.machinery,sys\nloader=importlib.machinery.SourceFileLoader('aac_usage',sys.argv[1])\nspec=importlib.util.spec_from_loader('aac_usage',loader)\nmod=importlib.util.module_from_spec(spec)\nspec.loader.exec_module(mod)\ntry:\n print(mod.install_block(mod.Path(sys.argv[2]),sys.argv[3],None,mod.Path(sys.argv[4])))\nexcept ValueError as e:\n print('error:'+str(e))\n";
    let output = std::process::Command::new("python3")
        .arg("-I")
        .arg("-c")
        .arg(script)
        .arg(&reader)
        .arg(&portable)
        .arg("new\n")
        .arg(folder.path())
        .env_remove("AAC_USAGE_DIR")
        .output()
        .expect("python3 runs the portable reader");
    let portable_out = String::from_utf8_lossy(&output.stdout).trim().to_string();
    assert!(portable_out.starts_with("error:"), "{portable_out}");
    assert!(
        portable_out.contains("unaccounted hard link"),
        "{portable_out}"
    );
    assert_eq!(
        std::fs::read(&portable).expect("valid offline reader fixture"),
        b"Before\n"
    );
    assert_eq!(
        std::fs::read(&portable_alias).expect("valid offline reader fixture"),
        b"Before\n"
    );
}

#[cfg(unix)]
#[test]
fn symlink_target_is_refused_with_python_parity() {
    let folder = tempfile::Builder::new()
        .prefix("aac-ar43-symlink-")
        .tempdir()
        .expect("valid offline reader fixture");
    let native_victim = folder.path().join("native-victim.md");
    std::fs::write(&native_victim, "Victim\n").expect("valid offline reader fixture");
    let native_link = folder.path().join("native-link.md");
    std::os::unix::fs::symlink(&native_victim, &native_link).expect("valid offline reader fixture");
    let native_error =
        aac_snapshot::reader::rules::install_block(&native_link, "new\n", Some(folder.path()))
            .expect_err("symlink refused");
    assert!(native_error.contains("is a link"), "{native_error}");
    assert_eq!(
        std::fs::read(&native_victim).expect("valid offline reader fixture"),
        b"Victim\n"
    );
    let portable_victim = folder.path().join("portable-victim.md");
    std::fs::write(&portable_victim, "Victim\n").expect("valid offline reader fixture");
    let portable_link = folder.path().join("portable-link.md");
    std::os::unix::fs::symlink(&portable_victim, &portable_link)
        .expect("valid offline reader fixture");
    let reader = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/agent-usage/aac-usage");
    let script = "import importlib.util,importlib.machinery,sys\nloader=importlib.machinery.SourceFileLoader('aac_usage',sys.argv[1])\nspec=importlib.util.spec_from_loader('aac_usage',loader)\nmod=importlib.util.module_from_spec(spec)\nspec.loader.exec_module(mod)\ntry:\n print(mod.install_block(mod.Path(sys.argv[2]),sys.argv[3],None,mod.Path(sys.argv[4])))\nexcept ValueError as e:\n print('error:'+str(e))\n";
    let output = std::process::Command::new("python3")
        .arg("-I")
        .arg("-c")
        .arg(script)
        .arg(&reader)
        .arg(&portable_link)
        .arg("new\n")
        .arg(folder.path())
        .env_remove("AAC_USAGE_DIR")
        .output()
        .expect("python3 runs the portable reader");
    let portable_out = String::from_utf8_lossy(&output.stdout).trim().to_string();
    assert!(portable_out.starts_with("error:"), "{portable_out}");
    assert!(portable_out.contains("is a link"), "{portable_out}");
    assert_eq!(
        std::fs::read(&portable_victim).expect("valid offline reader fixture"),
        b"Victim\n"
    );
}

#[cfg(windows)]
#[test]
fn junction_target_is_refused_with_python_parity() {
    let folder = tempfile::Builder::new()
        .prefix("aac-ar43-junction-")
        .tempdir()
        .expect("valid offline reader fixture");
    let native_victim_dir = folder.path().join("native-victim");
    std::fs::create_dir(&native_victim_dir).expect("valid offline reader fixture");
    let native_victim = native_victim_dir.join("CLAUDE.md");
    std::fs::write(&native_victim, "Victim\n").expect("valid offline reader fixture");
    let native_link_dir = folder.path().join("native-link");
    let status = std::process::Command::new("cmd")
        .args([
            "/c",
            "mklink",
            "/J",
            native_link_dir.to_str().expect("path"),
            native_victim_dir.to_str().expect("path"),
        ])
        .status()
        .expect("mklink runs");
    assert!(status.success());
    let native_error = aac_snapshot::reader::rules::install_block(
        &native_link_dir.join("CLAUDE.md"),
        "new\n",
        None,
    )
    .expect_err("junction refused");
    assert!(native_error.contains("is a link"), "{native_error}");
    assert_eq!(
        std::fs::read(&native_victim).expect("valid offline reader fixture"),
        b"Victim\n"
    );
    let portable_victim_dir = folder.path().join("portable-victim");
    std::fs::create_dir(&portable_victim_dir).expect("valid offline reader fixture");
    let portable_victim = portable_victim_dir.join("CLAUDE.md");
    std::fs::write(&portable_victim, "Victim\n").expect("valid offline reader fixture");
    let portable_link_dir = folder.path().join("portable-link");
    let status = std::process::Command::new("cmd")
        .args([
            "/c",
            "mklink",
            "/J",
            portable_link_dir.to_str().expect("path"),
            portable_victim_dir.to_str().expect("path"),
        ])
        .status()
        .expect("mklink runs");
    assert!(status.success());
    let reader = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/agent-usage/aac-usage");
    let script = "import importlib.util,importlib.machinery,sys\nloader=importlib.machinery.SourceFileLoader('aac_usage',sys.argv[1])\nspec=importlib.util.spec_from_loader('aac_usage',loader)\nmod=importlib.util.module_from_spec(spec)\nspec.loader.exec_module(mod)\ntry:\n print(mod.install_block(mod.Path(sys.argv[2]),sys.argv[3],None,mod.Path(sys.argv[4])))\nexcept ValueError as e:\n print('error:'+str(e))\n";
    let output = std::process::Command::new("python")
        .arg("-I")
        .arg("-c")
        .arg(script)
        .arg(&reader)
        .arg(portable_link_dir.join("CLAUDE.md"))
        .arg("new\n")
        .arg(folder.path())
        .env_remove("AAC_USAGE_DIR")
        .output()
        .expect("python3 runs the portable reader");
    let portable_out = String::from_utf8_lossy(&output.stdout).trim().to_string();
    assert!(portable_out.starts_with("error:"), "{portable_out}");
    assert!(portable_out.contains("is a link"), "{portable_out}");
    assert_eq!(
        std::fs::read(&portable_victim).expect("valid offline reader fixture"),
        b"Victim\n"
    );
}

fn check_gemini_delivery(mut reader: std::process::Command) {
    let home = tempfile::tempdir().expect("isolated installer fixture");
    let root = home.path().join(".gemini");
    let rules = root.join("GEMINI.md");
    let config = root.join("config");
    reader
        .arg("install-rules")
        .arg("--dir")
        .arg(home.path())
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env_remove("AAC_USAGE_DIR");
    let mut install = || {
        let result = reader.output().expect("offline installer");
        assert!(result.status.success(), "{result:?}");
        String::from_utf8(result.stdout).expect("installer status")
    };
    install();
    assert!(!root.exists());
    std::fs::create_dir_all(&config).expect("Gemini present");
    std::fs::write(&rules, "Keep this line.\n").expect("user text");
    let first = install();
    assert_eq!(status_word_for(&first, &rules), "updated", "{first}");
    assert_eq!(first.matches("GEMINI.md").count(), 1, "{first}");
    assert_eq!(
        std::fs::read_dir(&config).expect("Gemini config").count(),
        0,
        "{first}"
    );
    let content = std::fs::read_to_string(&rules).expect("delivered rules");
    assert!(content.starts_with("Keep this line.\n"), "{content}");
    assert_eq!(content.matches(RULES_BEGIN).count(), 1);
    assert_eq!(content.matches(RULES_END).count(), 1);
    #[cfg(unix)]
    std::os::unix::fs::symlink("../GEMINI.md", config.join("GEMINI.md")).expect("linked rules");
    let second = install();
    assert_eq!(status_word_for(&second, &rules), "unchanged", "{second}");
    assert_eq!(second.matches("GEMINI.md").count(), 1, "{second}");
    assert_eq!(
        std::fs::read_to_string(&rules).expect("delivered rules"),
        content
    );
    #[cfg(unix)]
    assert_eq!(
        std::fs::read_link(config.join("GEMINI.md")).expect("link kept"),
        std::path::Path::new("../GEMINI.md")
    );
}

#[test]
fn install_rules_native_writes_one_gemini_file() {
    check_gemini_delivery(std::process::Command::new(env!("CARGO_BIN_EXE_aac-usage")));
}

#[cfg(unix)]
#[test]
fn install_rules_portable_writes_one_gemini_file() {
    let mut reader = std::process::Command::new("python3");
    reader.arg("-I").arg(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../scripts/agent-usage/aac-usage"),
    );
    check_gemini_delivery(reader);
}

fn check_zcode_home_stays_untouched(mut reader: std::process::Command) {
    let home = tempfile::tempdir().expect("isolated installer fixture");
    let zcode = home.path().join(".zcode");
    let gemini = home.path().join(".gemini");
    for folder in [&zcode, &gemini] {
        std::fs::create_dir(folder).expect("agent home present");
    }
    let result = reader
        .arg("install-rules")
        .arg("--dir")
        .arg(home.path())
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env_remove("AAC_USAGE_DIR")
        .output()
        .expect("offline installer");
    assert!(result.status.success(), "{result:?}");
    let status = String::from_utf8(result.stdout).expect("installer status");
    assert_eq!(
        std::fs::read_dir(&zcode).expect("ZCode home").count(),
        0,
        "{status}"
    );
    assert!(!status.contains(".zcode"), "{status}");
    assert!(!gemini.join("config").exists(), "{status}");
    assert_eq!(
        status_word_for(&status, &gemini.join("GEMINI.md")),
        "updated",
        "{status}"
    );
}

#[test]
fn install_rules_native_leaves_a_zcode_home_untouched() {
    check_zcode_home_stays_untouched(std::process::Command::new(env!("CARGO_BIN_EXE_aac-usage")));
}

#[cfg(unix)]
#[test]
fn install_rules_portable_leaves_a_zcode_home_untouched() {
    let mut reader = std::process::Command::new("python3");
    reader.arg("-I").arg(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../scripts/agent-usage/aac-usage"),
    );
    check_zcode_home_stays_untouched(reader);
}

#[cfg(unix)]
#[test]
fn install_rules_cli_reports_managed_for_agent_core_file() {
    let home = tempfile::Builder::new()
        .prefix("aac-ar43-home-")
        .tempdir()
        .expect("valid offline reader fixture");
    let home_path = home.path();
    let snapshot_dir = home_path.join("snapshot");
    let native_text = native_rules_text(&snapshot_dir);
    let _portable_text = portable_rules_text(&snapshot_dir);
    std::fs::create_dir(home_path.join(".claude")).expect("valid offline reader fixture");
    let native_target = home_path.join(".claude/CLAUDE.md");
    let initial = format!(
        "Before\n{RULES_BEGIN}\n{native_text}{RULES_END}\n<!-- agent-core: 2026-12-12.1 end -->\n"
    );
    std::fs::write(&native_target, &initial).expect("valid offline reader fixture");
    let native_output = std::process::Command::new(env!("CARGO_BIN_EXE_aac-usage"))
        .arg("install-rules")
        .arg("--dir")
        .arg(&snapshot_dir)
        .env("HOME", home_path)
        .env_remove("AAC_USAGE_DIR")
        .output()
        .expect("native reader runs");
    let native_out = String::from_utf8_lossy(&native_output.stdout).to_string();
    assert!(native_output.status.success(), "{native_out}");
    assert_eq!(status_word_for(&native_out, &native_target), "managed");
    assert_eq!(
        std::fs::read(&native_target).expect("valid offline reader fixture"),
        initial.as_bytes()
    );
    let reader = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/agent-usage/aac-usage");
    let portable_home = home_path.join("portable-home");
    std::fs::create_dir_all(portable_home.join(".claude")).expect("valid offline reader fixture");
    let portable_target = portable_home.join(".claude/CLAUDE.md");
    std::fs::write(&portable_target, &initial).expect("valid offline reader fixture");
    let portable_output = std::process::Command::new("python3")
        .arg("-I")
        .arg(&reader)
        .arg("install-rules")
        .arg("--dir")
        .arg(&snapshot_dir)
        .env("HOME", &portable_home)
        .env_remove("AAC_USAGE_DIR")
        .output()
        .expect("python3 runs the portable reader");
    let portable_out = String::from_utf8_lossy(&portable_output.stdout).to_string();
    assert!(portable_output.status.success(), "{portable_out}");
    assert_eq!(status_word_for(&portable_out, &portable_target), "managed");
    assert_eq!(
        std::fs::read(&portable_target).expect("valid offline reader fixture"),
        initial.as_bytes()
    );
}

#[cfg(unix)]
#[test]
fn install_rules_vm_t3_symlink_layout_reports_linked_then_managed() {
    let home = tempfile::Builder::new()
        .prefix("aac-ar43-vm-home-")
        .tempdir()
        .expect("valid offline reader fixture");
    let snapshot_dir = tempfile::Builder::new()
        .prefix("aac-ar43-vm-snap-")
        .tempdir()
        .expect("valid offline reader fixture");
    let exe = std::path::Path::new(env!("CARGO_BIN_EXE_aac-usage"));
    for (root, name) in [
        (".claude-t3", "CLAUDE.md"),
        (".codex-t3", "AGENTS.override.md"),
    ] {
        std::fs::create_dir_all(home.path().join(root)).expect("valid offline reader fixture");
        let dest = home.path().join(root).join(name);
        std::fs::write(&dest, "Before\n").expect("valid offline reader fixture");
        for account in ["a", "b"] {
            let dir = home.path().join(root).join(account);
            std::fs::create_dir_all(&dir).expect("valid offline reader fixture");
            std::os::unix::fs::symlink(format!("../{name}"), dir.join(name))
                .expect("valid offline reader fixture");
        }
    }
    let out = std::process::Command::new(exe)
        .arg("install-rules")
        .arg("--dir")
        .arg(snapshot_dir.path())
        .env("HOME", home.path())
        .env_remove("AAC_USAGE_DIR")
        .output()
        .expect("native reader runs");
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(out.status.success(), "{text}");
    assert!(!text.contains("error"), "{text}");
    assert_eq!(text.matches("linked").count(), 4, "{text}");
    let dest = home.path().join(".claude-t3/CLAUDE.md");
    assert_eq!(status_word_for(&text, &dest), "updated");
    std::fs::write(&dest, "<!-- agent-core: layer-1\n").expect("valid offline reader fixture");
    let out = std::process::Command::new(exe)
        .arg("install-rules")
        .arg("--dir")
        .arg(snapshot_dir.path())
        .env("HOME", home.path())
        .env_remove("AAC_USAGE_DIR")
        .output()
        .expect("native reader runs");
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(!text.contains("error"), "{text}");
    assert_eq!(
        status_word_for(&text, &home.path().join(".claude-t3/a/CLAUDE.md")),
        "managed"
    );
    assert_eq!(
        status_word_for(&text, &home.path().join(".claude-t3/b/CLAUDE.md")),
        "managed"
    );
    assert_eq!(status_word_for(&text, &dest), "managed");
    let reader = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/agent-usage/aac-usage");
    let portable_home = home.path().join("portable-home");
    for (root, name) in [
        (".claude-t3", "CLAUDE.md"),
        (".codex-t3", "AGENTS.override.md"),
    ] {
        std::fs::create_dir_all(portable_home.join(root)).expect("valid offline reader fixture");
        std::fs::write(portable_home.join(root).join(name), "Before\n")
            .expect("valid offline reader fixture");
        for account in ["a", "b"] {
            let dir = portable_home.join(root).join(account);
            std::fs::create_dir_all(&dir).expect("valid offline reader fixture");
            std::os::unix::fs::symlink(format!("../{name}"), dir.join(name))
                .expect("valid offline reader fixture");
        }
    }
    let portable_output = std::process::Command::new("python3")
        .arg("-I")
        .arg(&reader)
        .arg("install-rules")
        .arg("--dir")
        .arg(snapshot_dir.path())
        .env("HOME", &portable_home)
        .env_remove("AAC_USAGE_DIR")
        .output()
        .expect("python3 runs the portable reader");
    let portable_out = String::from_utf8_lossy(&portable_output.stdout).to_string();
    assert!(portable_output.status.success(), "{portable_out}");
    assert!(!portable_out.contains("error"), "{portable_out}");
    assert_eq!(portable_out.matches("linked").count(), 4, "{portable_out}");
    assert_eq!(
        status_word_for(&portable_out, &portable_home.join(".claude-t3/CLAUDE.md")),
        "updated"
    );
}

#[cfg(unix)]
#[test]
fn install_rules_home_under_symlink_and_hardlinked_targets_end_to_end() {
    let root = tempfile::Builder::new()
        .prefix("aac-ar43-home-link-")
        .tempdir()
        .expect("valid offline reader fixture");
    let real_home = root.path().join("real-home");
    std::fs::create_dir_all(real_home.join(".claude")).expect("valid offline reader fixture");
    let claude = real_home.join(".claude/CLAUDE.md");
    std::fs::write(&claude, "Before  ").expect("valid offline reader fixture");
    std::fs::create_dir_all(real_home.join(".codex")).expect("valid offline reader fixture");
    let codex = real_home.join(".codex/AGENTS.md");
    std::fs::hard_link(&claude, &codex).expect("valid offline reader fixture");
    let link_home = root.path().join("link-home");
    std::os::unix::fs::symlink(&real_home, &link_home).expect("valid offline reader fixture");
    let snapshot_dir = tempfile::Builder::new()
        .prefix("aac-ar43-homelink-snap-")
        .tempdir()
        .expect("valid offline reader fixture");
    let exe = std::path::Path::new(env!("CARGO_BIN_EXE_aac-usage"));
    let out = std::process::Command::new(exe)
        .arg("install-rules")
        .arg("--dir")
        .arg(snapshot_dir.path())
        .env("HOME", &link_home)
        .env_remove("AAC_USAGE_DIR")
        .output()
        .expect("native reader runs");
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(out.status.success(), "{text}");
    assert!(!text.contains("error"), "{text}");
    assert!(
        std::fs::read_to_string(&claude)
            .expect("valid offline reader fixture")
            .starts_with("Before  \n"),
        "{text}"
    );
    assert_eq!(
        std::fs::read_to_string(&claude).expect("valid offline reader fixture"),
        std::fs::read_to_string(&codex).expect("valid offline reader fixture")
    );
    let reader = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/agent-usage/aac-usage");
    let portable_real = root.path().join("portable-real");
    std::fs::create_dir_all(portable_real.join(".claude")).expect("valid offline reader fixture");
    std::fs::write(portable_real.join(".claude/CLAUDE.md"), "Before  ")
        .expect("valid offline reader fixture");
    std::fs::create_dir_all(portable_real.join(".codex")).expect("valid offline reader fixture");
    std::fs::hard_link(
        portable_real.join(".claude/CLAUDE.md"),
        portable_real.join(".codex/AGENTS.md"),
    )
    .expect("valid offline reader fixture");
    let portable_home = root.path().join("portable-link-home");
    std::os::unix::fs::symlink(&portable_real, &portable_home)
        .expect("valid offline reader fixture");
    let portable_output = std::process::Command::new("python3")
        .arg("-I")
        .arg(&reader)
        .arg("install-rules")
        .arg("--dir")
        .arg(snapshot_dir.path())
        .env("HOME", &portable_home)
        .env_remove("AAC_USAGE_DIR")
        .output()
        .expect("python3 runs the portable reader");
    let portable_out = String::from_utf8_lossy(&portable_output.stdout).to_string();
    assert!(portable_output.status.success(), "{portable_out}");
    assert!(!portable_out.contains("error"), "{portable_out}");
    assert!(
        std::fs::read_to_string(portable_real.join(".claude/CLAUDE.md"))
            .expect("valid offline reader fixture")
            .starts_with("Before  \n"),
        "{portable_out}"
    );
    assert_eq!(
        std::fs::read_to_string(portable_real.join(".claude/CLAUDE.md"))
            .expect("valid offline reader fixture"),
        std::fs::read_to_string(portable_real.join(".codex/AGENTS.md"))
            .expect("valid offline reader fixture")
    );
}

#[cfg(unix)]
#[test]
fn symlinked_account_folder_does_not_hide_an_outside_hard_link() {
    let home = tempfile::Builder::new()
        .prefix("aac-ar43-m1-home-")
        .tempdir()
        .expect("valid offline reader fixture");
    std::fs::create_dir_all(home.path().join(".claude")).expect("valid offline reader fixture");
    std::fs::create_dir_all(home.path().join(".claude-t3")).expect("valid offline reader fixture");
    let target = home.path().join(".claude/CLAUDE.md");
    std::fs::write(&target, "Before\n").expect("valid offline reader fixture");
    let outside = home.path().join("outside.md");
    std::fs::hard_link(&target, &outside).expect("valid offline reader fixture");
    std::os::unix::fs::symlink(
        home.path().join(".claude"),
        home.path().join(".claude-t3/acct"),
    )
    .expect("valid offline reader fixture");
    let snapshot_dir = tempfile::Builder::new()
        .prefix("aac-ar43-m1-snap-")
        .tempdir()
        .expect("valid offline reader fixture");
    let exe = std::path::Path::new(env!("CARGO_BIN_EXE_aac-usage"));
    let out = std::process::Command::new(exe)
        .arg("install-rules")
        .arg("--dir")
        .arg(snapshot_dir.path())
        .env("HOME", home.path())
        .env_remove("AAC_USAGE_DIR")
        .output()
        .expect("native reader runs");
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(out.status.success(), "{text}");
    assert!(text.contains("error"), "{text}");
    assert_eq!(
        std::fs::read(&target).expect("valid offline reader fixture"),
        b"Before\n"
    );
    assert_eq!(
        std::fs::read(&outside).expect("valid offline reader fixture"),
        b"Before\n"
    );
    let reader = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/agent-usage/aac-usage");
    let portable_home = home.path().join("portable-home");
    std::fs::create_dir_all(portable_home.join(".claude")).expect("valid offline reader fixture");
    std::fs::create_dir_all(portable_home.join(".claude-t3"))
        .expect("valid offline reader fixture");
    let portable_target = portable_home.join(".claude/CLAUDE.md");
    std::fs::write(&portable_target, "Before\n").expect("valid offline reader fixture");
    let portable_outside = portable_home.join("outside.md");
    std::fs::hard_link(&portable_target, &portable_outside).expect("valid offline reader fixture");
    std::os::unix::fs::symlink(
        portable_home.join(".claude"),
        portable_home.join(".claude-t3/acct"),
    )
    .expect("valid offline reader fixture");
    let portable_output = std::process::Command::new("python3")
        .arg("-I")
        .arg(&reader)
        .arg("install-rules")
        .arg("--dir")
        .arg(snapshot_dir.path())
        .env("HOME", &portable_home)
        .env_remove("AAC_USAGE_DIR")
        .output()
        .expect("python3 runs the portable reader");
    let portable_out = String::from_utf8_lossy(&portable_output.stdout).to_string();
    assert!(portable_output.status.success(), "{portable_out}");
    assert!(portable_out.contains("error"), "{portable_out}");
    assert_eq!(
        std::fs::read(&portable_target).expect("valid offline reader fixture"),
        b"Before\n"
    );
    assert_eq!(
        std::fs::read(&portable_outside).expect("valid offline reader fixture"),
        b"Before\n"
    );
}

#[cfg(unix)]
#[test]
fn install_rules_refuses_linked_folder_with_missing_middle() {
    let home = tempfile::Builder::new()
        .prefix("aac-ar43-midlink-home-")
        .tempdir()
        .expect("valid offline reader fixture");
    let elsewhere_omp = home.path().join("elsewhere/omp");
    std::fs::create_dir_all(&elsewhere_omp).expect("valid offline reader fixture");
    std::os::unix::fs::symlink(elsewhere_omp.as_path(), home.path().join(".omp"))
        .expect("valid offline reader fixture");
    let elsewhere_gemini = home.path().join("elsewhere/gemini");
    std::fs::create_dir_all(&elsewhere_gemini).expect("valid offline reader fixture");
    std::os::unix::fs::symlink(elsewhere_gemini.as_path(), home.path().join(".gemini"))
        .expect("valid offline reader fixture");
    let snapshot_dir = tempfile::Builder::new()
        .prefix("aac-ar43-midlink-snap-")
        .tempdir()
        .expect("valid offline reader fixture");
    let exe = std::path::Path::new(env!("CARGO_BIN_EXE_aac-usage"));
    let out = std::process::Command::new(exe)
        .arg("install-rules")
        .arg("--dir")
        .arg(snapshot_dir.path())
        .env("HOME", home.path())
        .env_remove("AAC_USAGE_DIR")
        .output()
        .expect("native reader runs");
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(out.status.success(), "{text}");
    for target in [".omp/agent/AGENTS.md", ".gemini/GEMINI.md"] {
        let line = text
            .lines()
            .find(|line| line.contains(target))
            .expect("target line present");
        assert!(line.starts_with("error"), "{text}");
        assert!(line.contains("is a link"), "{text}");
    }
    assert!(!elsewhere_omp.join("agent").exists(), "{text}");
    assert!(!elsewhere_gemini.join("config").exists(), "{text}");
    assert!(!elsewhere_gemini.join("GEMINI.md").exists(), "{text}");
    for (target, elsewhere) in [
        (".omp/agent/AGENTS.md", &elsewhere_omp),
        (".gemini/GEMINI.md", &elsewhere_gemini),
    ] {
        let error = aac_snapshot::reader::rules::install_block(
            &home.path().join(target),
            "new rules\n",
            Some(home.path()),
        )
        .expect_err("linked folder with a missing middle is refused");
        assert!(error.contains("is a link"), "{target}: {error}");
        assert!(!elsewhere.join("agent").exists(), "{target}: {error}");
        assert!(!elsewhere.join("config").exists(), "{target}: {error}");
        assert!(!elsewhere.join("GEMINI.md").exists(), "{target}: {error}");
    }
    let reader = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/agent-usage/aac-usage");
    let portable_home = home.path().join("portable-home");
    let portable_elsewhere_omp = portable_home.join("elsewhere/omp");
    std::fs::create_dir_all(&portable_elsewhere_omp).expect("valid offline reader fixture");
    std::os::unix::fs::symlink(portable_elsewhere_omp.as_path(), portable_home.join(".omp"))
        .expect("valid offline reader fixture");
    let portable_elsewhere_gemini = portable_home.join("elsewhere/gemini");
    std::fs::create_dir_all(&portable_elsewhere_gemini).expect("valid offline reader fixture");
    std::os::unix::fs::symlink(
        portable_elsewhere_gemini.as_path(),
        portable_home.join(".gemini"),
    )
    .expect("valid offline reader fixture");
    let portable_output = std::process::Command::new("python3")
        .arg("-I")
        .arg(&reader)
        .arg("install-rules")
        .arg("--dir")
        .arg(snapshot_dir.path())
        .env("HOME", &portable_home)
        .env_remove("AAC_USAGE_DIR")
        .output()
        .expect("python3 runs the portable reader");
    let portable_out = String::from_utf8_lossy(&portable_output.stdout).to_string();
    assert!(portable_output.status.success(), "{portable_out}");
    for target in [".omp/agent/AGENTS.md", ".gemini/GEMINI.md"] {
        let line = portable_out
            .lines()
            .find(|line| line.contains(target))
            .expect("target line present");
        assert!(line.starts_with("error"), "{portable_out}");
        assert!(line.contains("is a link"), "{portable_out}");
    }
    assert!(
        !portable_elsewhere_omp.join("agent").exists(),
        "{portable_out}"
    );
    assert!(
        !portable_elsewhere_gemini.join("config").exists(),
        "{portable_out}"
    );
    assert!(
        !portable_elsewhere_gemini.join("GEMINI.md").exists(),
        "{portable_out}"
    );
    let direct_script = "import importlib.util,importlib.machinery,sys\nloader=importlib.machinery.SourceFileLoader('aac_usage',sys.argv[1])\nspec=importlib.util.spec_from_loader('aac_usage',loader)\nmod=importlib.util.module_from_spec(spec)\nspec.loader.exec_module(mod)\ntry:\n print(mod.install_block(mod.Path(sys.argv[2]),sys.argv[3],None,mod.Path(sys.argv[4])))\nexcept ValueError as e:\n print('error:'+str(e))\n";
    for (target, elsewhere) in [
        (".omp/agent/AGENTS.md", &portable_elsewhere_omp),
        (".gemini/GEMINI.md", &portable_elsewhere_gemini),
    ] {
        let direct_output = std::process::Command::new("python3")
            .arg("-I")
            .arg("-c")
            .arg(direct_script)
            .arg(&reader)
            .arg(portable_home.join(target))
            .arg("new rules\n")
            .arg(&portable_home)
            .env_remove("AAC_USAGE_DIR")
            .output()
            .expect("python3 runs the portable reader");
        let direct_out = String::from_utf8_lossy(&direct_output.stdout)
            .trim()
            .to_string();
        assert!(direct_output.status.success(), "{direct_out}");
        assert!(direct_out.starts_with("error:"), "{target}: {direct_out}");
        assert!(direct_out.contains("is a link"), "{target}: {direct_out}");
        assert!(!elsewhere.join("agent").exists(), "{target}: {direct_out}");
        assert!(!elsewhere.join("config").exists(), "{target}: {direct_out}");
        assert!(
            !elsewhere.join("GEMINI.md").exists(),
            "{target}: {direct_out}"
        );
    }
}

#[cfg(unix)]
#[test]
fn install_rules_hard_and_symlink_delivery_layout_reports_linked_then_managed() {
    let home = tempfile::Builder::new()
        .prefix("aac-ar43-delivery-home-")
        .tempdir()
        .expect("valid offline reader fixture");
    std::fs::create_dir_all(home.path().join(".claude-t3/p"))
        .expect("valid offline reader fixture");
    std::fs::create_dir_all(home.path().join(".claude-t3/c"))
        .expect("valid offline reader fixture");
    let dest = home.path().join(".claude-t3/CLAUDE.md");
    std::fs::write(&dest, "Before\n").expect("valid offline reader fixture");
    std::fs::hard_link(&dest, home.path().join(".claude-t3/p/CLAUDE.md"))
        .expect("valid offline reader fixture");
    std::os::unix::fs::symlink("../CLAUDE.md", home.path().join(".claude-t3/c/CLAUDE.md"))
        .expect("valid offline reader fixture");
    let snapshot_dir = tempfile::Builder::new()
        .prefix("aac-ar43-delivery-snap-")
        .tempdir()
        .expect("valid offline reader fixture");
    let exe = std::path::Path::new(env!("CARGO_BIN_EXE_aac-usage"));
    let out = std::process::Command::new(exe)
        .arg("install-rules")
        .arg("--dir")
        .arg(snapshot_dir.path())
        .env("HOME", home.path())
        .env_remove("AAC_USAGE_DIR")
        .output()
        .expect("native reader runs");
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(out.status.success(), "{text}");
    assert!(!text.contains("error"), "{text}");
    assert_eq!(
        status_word_for(&text, &home.path().join(".claude-t3/c/CLAUDE.md")),
        "linked"
    );
    std::fs::write(&dest, "<!-- agent-core: layer-1\n").expect("valid offline reader fixture");
    let out = std::process::Command::new(exe)
        .arg("install-rules")
        .arg("--dir")
        .arg(snapshot_dir.path())
        .env("HOME", home.path())
        .env_remove("AAC_USAGE_DIR")
        .output()
        .expect("native reader runs");
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(!text.contains("error"), "{text}");
    for account in [
        ".claude-t3/CLAUDE.md",
        ".claude-t3/p/CLAUDE.md",
        ".claude-t3/c/CLAUDE.md",
    ] {
        assert_eq!(
            status_word_for(&text, &home.path().join(account)),
            "managed",
            "{text}"
        );
    }
    let reader = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/agent-usage/aac-usage");
    let portable_home = home.path().join("portable-home");
    std::fs::create_dir_all(portable_home.join(".claude-t3/p"))
        .expect("valid offline reader fixture");
    std::fs::create_dir_all(portable_home.join(".claude-t3/c"))
        .expect("valid offline reader fixture");
    let portable_dest = portable_home.join(".claude-t3/CLAUDE.md");
    std::fs::write(&portable_dest, "Before\n").expect("valid offline reader fixture");
    std::fs::hard_link(&portable_dest, portable_home.join(".claude-t3/p/CLAUDE.md"))
        .expect("valid offline reader fixture");
    std::os::unix::fs::symlink("../CLAUDE.md", portable_home.join(".claude-t3/c/CLAUDE.md"))
        .expect("valid offline reader fixture");
    let portable_output = std::process::Command::new("python3")
        .arg("-I")
        .arg(&reader)
        .arg("install-rules")
        .arg("--dir")
        .arg(snapshot_dir.path())
        .env("HOME", &portable_home)
        .env_remove("AAC_USAGE_DIR")
        .output()
        .expect("python3 runs the portable reader");
    let portable_out = String::from_utf8_lossy(&portable_output.stdout).to_string();
    assert!(portable_output.status.success(), "{portable_out}");
    assert!(!portable_out.contains("error"), "{portable_out}");
    assert_eq!(
        status_word_for(&portable_out, &portable_home.join(".claude-t3/c/CLAUDE.md")),
        "linked"
    );
    std::fs::write(&portable_dest, "<!-- agent-core: layer-1\n")
        .expect("valid offline reader fixture");
    let portable_output = std::process::Command::new("python3")
        .arg("-I")
        .arg(&reader)
        .arg("install-rules")
        .arg("--dir")
        .arg(snapshot_dir.path())
        .env("HOME", &portable_home)
        .env_remove("AAC_USAGE_DIR")
        .output()
        .expect("python3 runs the portable reader");
    let portable_out = String::from_utf8_lossy(&portable_output.stdout).to_string();
    assert!(portable_output.status.success(), "{portable_out}");
    assert!(!portable_out.contains("error"), "{portable_out}");
    for account in [
        ".claude-t3/CLAUDE.md",
        ".claude-t3/p/CLAUDE.md",
        ".claude-t3/c/CLAUDE.md",
    ] {
        assert_eq!(
            status_word_for(&portable_out, &portable_home.join(account)),
            "managed",
            "{portable_out}"
        );
    }
}

#[test]
fn install_rules_maps_punctuation_and_sorts_accounts_like_python() {
    let root = tempfile::Builder::new()
        .prefix("aac-ar45b-order-")
        .tempdir()
        .expect("valid offline reader fixture");
    let native_home = root.path().join("native-home");
    let portable_home = root.path().join("portable-home");
    for home in [&native_home, &portable_home] {
        for account in ["Zeta\u{2014}O\u{2019}Brien", "alpha"] {
            let folder = home.join(".claude-t3").join(account);
            std::fs::create_dir_all(&folder).expect("valid offline reader fixture");
            std::fs::write(folder.join("CLAUDE.md"), "<!-- agent-core: x\n")
                .expect("valid offline reader fixture");
        }
    }
    let snapshot_dir = tempfile::Builder::new()
        .prefix("aac-ar45b-order-snap-")
        .tempdir()
        .expect("valid offline reader fixture");
    let exe = std::path::Path::new(env!("CARGO_BIN_EXE_aac-usage"));
    let native = std::process::Command::new(exe)
        .arg("install-rules")
        .arg("--dir")
        .arg(snapshot_dir.path())
        .env("HOME", &native_home)
        .env("USERPROFILE", &native_home)
        .env_remove("AAC_USAGE_DIR")
        .output()
        .expect("native reader runs");
    let native_out = String::from_utf8_lossy(&native.stdout).to_string();
    assert!(native.status.success(), "{native_out}");
    let reader = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/agent-usage/aac-usage");
    let python = if cfg!(windows) { "python" } else { "python3" };
    let portable = std::process::Command::new(python)
        .arg("-I")
        .arg(&reader)
        .arg("install-rules")
        .arg("--dir")
        .arg(snapshot_dir.path())
        .env("HOME", &portable_home)
        .env("USERPROFILE", &portable_home)
        .env_remove("AAC_USAGE_DIR")
        .output()
        .expect("python runs the portable reader");
    let portable_out = String::from_utf8_lossy(&portable.stdout).to_string();
    assert!(portable.status.success(), "{portable_out}");
    for text in [&portable_out, &native_out] {
        let zeta_at = text
            .lines()
            .position(|line| line.contains("Zeta-O'Brien"))
            .unwrap_or_else(|| panic!("mapped punctuation missing: {text}"));
        let alpha_at = text
            .lines()
            .position(|line| line.contains("alpha/CLAUDE.md") || line.contains("alpha\\CLAUDE.md"))
            .unwrap_or_else(|| panic!("second account missing: {text}"));
        assert!(zeta_at < alpha_at, "{text}");
        assert!(
            text.lines()
                .nth(zeta_at)
                .unwrap_or_default()
                .starts_with("managed"),
            "{text}"
        );
        assert!(
            text.lines()
                .nth(alpha_at)
                .unwrap_or_default()
                .starts_with("managed"),
            "{text}"
        );
    }
    let normalized = |text: &str, home: &std::path::Path| {
        text.replace("\r\n", "\n")
            .replace(&home.display().to_string(), "<home>")
            .replace('\\', "/")
    };
    assert_eq!(
        normalized(&native_out, &native_home),
        normalized(&portable_out, &portable_home)
    );
}

fn code_span_after(text: &str, marker: &str) -> String {
    let after = text
        .split_once(marker)
        .unwrap_or_else(|| panic!("missing {marker:?} in {text}"))
        .1;
    let fence_len = after.chars().take_while(|c| *c == '`').count();
    assert!(fence_len > 0, "no code fence after {marker:?} in {text}");
    let rest = &after[fence_len..];
    let bytes = rest.as_bytes();
    let mut index = 0;
    let mut close = None;
    while index < bytes.len() {
        if bytes[index] == b'`' {
            let start = index;
            while index < bytes.len() && bytes[index] == b'`' {
                index += 1;
            }
            if index - start == fence_len {
                close = Some((start, index));
                break;
            }
        } else {
            index += 1;
        }
    }
    let (start, _) = close.unwrap_or_else(|| panic!("no closing fence in {text}"));
    let content = &rest[..start];
    let content =
        if content.starts_with(' ') && content.ends_with(' ') && !content.trim().is_empty() {
            &content[1..content.len() - 1]
        } else {
            content
        };
    content.to_owned()
}

#[cfg(unix)]
#[test]
fn printed_and_installed_rules_commands_run_with_the_real_folder_path() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::Builder::new()
        .prefix("aac-rules-run-")
        .tempdir()
        .expect("valid offline reader fixture");
    let base = root
        .path()
        .canonicalize()
        .expect("valid offline reader fixture");
    let snapshot = base.join("O\u{2019}Brien $x `y");
    let plain = base.join("plain");
    for folder in [&snapshot, &plain] {
        std::fs::create_dir_all(folder).expect("valid offline reader fixture");
    }
    let program = "#!/usr/bin/env python3\nprint(\"rules-command-ok\")\n";
    for folder in [&snapshot, &plain] {
        let script = folder.join("aac-usage");
        std::fs::write(&script, program).expect("valid script fixture");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("valid script fixture");
    }
    let exe = std::path::Path::new(env!("CARGO_BIN_EXE_aac-usage"));
    let reader = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/agent-usage/aac-usage");
    let native_rules = |folder: &std::path::Path| {
        std::process::Command::new(exe)
            .args(["rules", "--dir"])
            .arg(folder)
            .env_remove("AAC_USAGE_DIR")
            .output()
            .expect("native reader runs")
    };
    let portable_rules = |folder: &std::path::Path| {
        std::process::Command::new("python3")
            .arg("-I")
            .arg(&reader)
            .args(["rules", "--dir"])
            .arg(folder)
            .env_remove("AAC_USAGE_DIR")
            .output()
            .expect("python runs the portable reader")
    };
    let run = |command: &str| {
        let output = std::process::Command::new("sh")
            .args(["-c", command])
            .output()
            .expect("sh runs");
        assert!(
            output.status.success(),
            "command {command:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).to_string()
    };
    let native = native_rules(&snapshot);
    let portable = portable_rules(&snapshot);
    assert!(native.status.success());
    assert!(portable.status.success());
    let native_text = String::from_utf8_lossy(&native.stdout);
    let portable_text = String::from_utf8_lossy(&portable.stdout);
    for text in [&native_text, &portable_text] {
        assert!(
            text.contains("``"),
            "a backtick in the path needs a longer code fence: {text}"
        );
        assert!(run(&code_span_after(text, "Run it here as ")).contains("rules-command-ok"));
    }
    let native_command = code_span_after(&native_text, "Run it here as ");
    assert!(
        native_command.contains(&snapshot.display().to_string()),
        "{native_text}"
    );
    let portable_command = code_span_after(&portable_text, "Run it here as ");
    assert!(
        portable_command.contains(&snapshot.display().to_string()),
        "{portable_text}"
    );
    let native_rest = native_text.replacen(&native_command, "", 1);
    let portable_rest = portable_text.replacen(&portable_command, "", 1);
    assert!(native_rest.is_ascii(), "{native_text}");
    assert!(portable_rest.is_ascii(), "{portable_text}");

    let plain_native = String::from_utf8_lossy(&native_rules(&plain).stdout).to_string();
    let plain_portable = String::from_utf8_lossy(&portable_rules(&plain).stdout).to_string();
    let plain_native_command = code_span_after(&plain_native, "Run it here as ");
    let plain_portable_command = code_span_after(&plain_portable, "Run it here as ");
    assert_eq!(
        code_span_after(&plain_native, "Run it here as "),
        plain_native_command
    );
    assert_eq!(
        plain_portable_command.strip_prefix("python3 "),
        Some(plain_native_command.as_str())
    );
    assert!(run(&plain_native_command).contains("rules-command-ok"));
    assert!(run(&plain_portable_command).contains("rules-command-ok"));

    for label in ["native", "portable"] {
        let home = base.join(format!("{label}-home"));
        std::fs::create_dir_all(home.join(".claude")).expect("valid home fixture");
        let mut command = if label == "native" {
            std::process::Command::new(exe)
        } else {
            let mut command = std::process::Command::new("python3");
            command.arg("-I").arg(&reader);
            command
        };
        let output = command
            .args(["install-rules", "--dir"])
            .arg(&snapshot)
            .env("HOME", &home)
            .env("USERPROFILE", &home)
            .env_remove("AAC_USAGE_DIR")
            .output()
            .expect("rules writer runs");
        assert!(output.status.success(), "{label}");
        let written =
            std::fs::read_to_string(home.join(".claude/CLAUDE.md")).expect("rules file written");
        assert!(
            written.contains(&snapshot.display().to_string()),
            "{label}: {written}"
        );
        let installed = code_span_after(&written, "Run it here as ");
        assert!(run(&installed).contains("rules-command-ok"), "{label}");
    }
}

#[cfg(windows)]
#[test]
fn printed_rules_commands_quote_curly_apostrophes_on_windows() {
    let root = tempfile::Builder::new()
        .prefix("aac-rules-quote-win-")
        .tempdir()
        .expect("valid offline reader fixture");
    let base = root.path().to_path_buf();
    let snapshot = base.join("O\u{2019}Brien $x `y");
    std::fs::create_dir_all(&snapshot).expect("valid offline reader fixture");
    std::fs::write(snapshot.join("aac-usage"), "print(\"rules-command-ok\")\n")
        .expect("valid script fixture");
    std::fs::write(snapshot.join("aac-usage.cmd"), "@echo rules-command-ok\r\n")
        .expect("valid script fixture");
    let exe = std::path::Path::new(env!("CARGO_BIN_EXE_aac-usage"));
    let reader = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/agent-usage/aac-usage");
    let native_rules = |folder: &std::path::Path| {
        std::process::Command::new(exe)
            .args(["rules", "--dir"])
            .arg(folder)
            .env_remove("AAC_USAGE_DIR")
            .output()
            .expect("native reader runs")
    };
    let portable_rules = |folder: &std::path::Path| {
        std::process::Command::new("python")
            .arg("-I")
            .arg(&reader)
            .args(["rules", "--dir"])
            .arg(folder)
            .env_remove("AAC_USAGE_DIR")
            .output()
            .expect("python runs the portable reader")
    };
    let powershell = |command: &str| {
        let output = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", command])
            .output()
            .expect("powershell runs");
        assert!(
            output.status.success(),
            "powershell command {command:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).to_string()
    };
    let git_bash = |command: &str| {
        let candidates = [r"C:\Program Files\Git\bin\bash.exe", "bash"];
        let mut last = None;
        for candidate in candidates {
            match std::process::Command::new(candidate)
                .args(["-c", command])
                .output()
            {
                Ok(output) => {
                    assert!(
                        output.status.success(),
                        "bash command {command:?} failed: {}",
                        String::from_utf8_lossy(&output.stderr)
                    );
                    return String::from_utf8_lossy(&output.stdout).to_string();
                }
                Err(error) => last = Some(error),
            }
        }
        panic!("no bash found: {last:?}");
    };
    let native = native_rules(&snapshot);
    let portable = portable_rules(&snapshot);
    assert!(native.status.success());
    assert!(portable.status.success());
    let native_text = String::from_utf8_lossy(&native.stdout);
    let portable_text = String::from_utf8_lossy(&portable.stdout);
    let native_command = code_span_after(&native_text, "Run it here as ");
    assert!(
        native_command.contains("O\u{2019}\u{2019}Brien"),
        "{native_text}"
    );
    assert!(powershell(&native_command).contains("rules-command-ok"));
    let portable_powershell = code_span_after(&portable_text, "Run it here as ");
    let portable_bash = code_span_after(&portable_text, "from Git Bash: ");
    assert!(
        portable_powershell.contains("O\u{2019}\u{2019}Brien"),
        "{portable_text}"
    );
    assert!(portable_bash.contains("O\u{2019}Brien"), "{portable_text}");
    assert!(powershell(&portable_powershell).contains("rules-command-ok"));
    assert!(git_bash(&portable_bash).contains("rules-command-ok"));
    assert!(
        native_text.replacen(&native_command, "", 1).is_ascii(),
        "{native_text}"
    );
    let portable_rest = portable_text
        .replacen(&portable_powershell, "", 1)
        .replacen(&portable_bash, "", 1);
    assert!(portable_rest.is_ascii(), "{portable_text}");
}

#[cfg(windows)]
#[test]
fn install_rules_on_windows_doubles_curly_apostrophes_for_powershell() {
    let root = tempfile::Builder::new()
        .prefix("aac-rules-install-win-")
        .tempdir()
        .expect("valid offline reader fixture");
    let base = root.path().to_path_buf();
    let snapshot = base.join("O\u{2019}Brien $x");
    std::fs::create_dir_all(&snapshot).expect("valid offline reader fixture");
    std::fs::write(snapshot.join("aac-usage"), "print(\"rules-command-ok\")\n")
        .expect("valid script fixture");
    std::fs::write(snapshot.join("aac-usage.cmd"), "@echo rules-command-ok\r\n")
        .expect("valid script fixture");
    let exe = std::path::Path::new(env!("CARGO_BIN_EXE_aac-usage"));
    let reader = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/agent-usage/aac-usage");
    let powershell = |command: &str| {
        let output = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", command])
            .output()
            .expect("powershell runs");
        assert!(
            output.status.success(),
            "powershell command {command:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).to_string()
    };
    for label in ["native", "portable"] {
        let home = base.join(format!("{label}-home"));
        std::fs::create_dir_all(home.join(".claude")).expect("valid home fixture");
        let mut command = if label == "native" {
            std::process::Command::new(exe)
        } else {
            let mut command = std::process::Command::new("python");
            command.arg("-I").arg(&reader);
            command
        };
        let output = command
            .args(["install-rules", "--dir"])
            .arg(&snapshot)
            .env("HOME", &home)
            .env("USERPROFILE", &home)
            .env_remove("AAC_USAGE_DIR")
            .output()
            .expect("rules writer runs");
        assert!(output.status.success(), "{label}");
        let written =
            std::fs::read_to_string(home.join(".claude/CLAUDE.md")).expect("rules file written");
        let installed = code_span_after(&written, "Run it here as ");
        assert!(
            installed.contains("O\u{2019}\u{2019}Brien"),
            "{label}: {written}"
        );
        assert!(
            powershell(&installed).contains("rules-command-ok"),
            "{label}"
        );
    }
}

#[cfg(windows)]
#[test]
fn every_curly_apostrophe_is_quoted_for_powershell_and_pwsh() {
    let root = tempfile::Builder::new()
        .prefix("aac-rules-quote-four-win-")
        .tempdir()
        .expect("valid offline reader fixture");
    let base = root.path().to_path_buf();
    let exe = std::path::Path::new(env!("CARGO_BIN_EXE_aac-usage"));
    let reader = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/agent-usage/aac-usage");
    let shell = |binary: &str, command: &str| {
        let output = std::process::Command::new(binary)
            .args(["-NoProfile", "-NonInteractive", "-Command", command])
            .output()
            .unwrap_or_else(|error| panic!("{binary} runs: {error}"));
        assert!(
            output.status.success(),
            "{binary} command {command:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).to_string()
    };
    for apostrophe in ['\u{2018}', '\u{2019}', '\u{201a}', '\u{201b}'] {
        let snapshot = base.join(format!("O{apostrophe}Brien $x"));
        std::fs::create_dir_all(&snapshot).expect("valid offline reader fixture");
        std::fs::write(snapshot.join("aac-usage"), "print(\"rules-command-ok\")\n")
            .expect("valid script fixture");
        std::fs::write(snapshot.join("aac-usage.cmd"), "@echo rules-command-ok\r\n")
            .expect("valid script fixture");
        for label in ["native", "portable"] {
            let home = base.join(format!("{label}-{apostrophe:?}-home"));
            std::fs::create_dir_all(home.join(".claude")).expect("valid home fixture");
            let mut command = if label == "native" {
                std::process::Command::new(exe)
            } else {
                let mut command = std::process::Command::new("python");
                command.arg("-I").arg(&reader);
                command
            };
            let output = command
                .args(["install-rules", "--dir"])
                .arg(&snapshot)
                .env("HOME", &home)
                .env("USERPROFILE", &home)
                .env_remove("AAC_USAGE_DIR")
                .output()
                .expect("rules writer runs");
            assert!(output.status.success(), "{label} {apostrophe:?}");
            let written = std::fs::read_to_string(home.join(".claude/CLAUDE.md"))
                .expect("rules file written");
            let installed = code_span_after(&written, "Run it here as ");
            assert!(
                installed.contains(&format!("O{apostrophe}{apostrophe}Brien $x")),
                "{label} {apostrophe:?}: {written}"
            );
            for binary in ["powershell", "pwsh"] {
                assert!(
                    shell(binary, &installed).contains("rules-command-ok"),
                    "{label} {apostrophe:?} in {binary}: {installed}"
                );
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn rootless_install_block_refuses_linked_folder_above_missing_middle() {
    let root = tempfile::Builder::new()
        .prefix("aac-ar43-rootless-")
        .tempdir()
        .expect("valid offline reader fixture");
    let base = std::fs::canonicalize(root.path()).expect("valid offline reader fixture");
    let native_elsewhere = base.join("native-elsewhere");
    std::fs::create_dir_all(&native_elsewhere).expect("valid offline reader fixture");
    let native_linked = base.join("native-linked");
    std::os::unix::fs::symlink(&native_elsewhere, &native_linked)
        .expect("valid offline reader fixture");
    let error = aac_snapshot::reader::rules::install_block(
        &native_linked.join("missing/rules.md"),
        "new rules\n",
        None,
    )
    .expect_err("linked folder above a missing middle is refused without a root");
    assert!(error.contains("is a link"), "{error}");
    assert!(!native_elsewhere.join("missing").exists(), "{error}");
    let native_plain = base.join("native-plain/missing/rules.md");
    assert_eq!(
        aac_snapshot::reader::rules::install_block(&native_plain, "new rules\n", None)
            .expect("valid rootless path updates"),
        "updated"
    );
    assert_eq!(
        std::fs::read_to_string(&native_plain).expect("valid offline reader fixture"),
        format!("{RULES_BEGIN}\nnew rules\n{RULES_END}\n")
    );
    let reader = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/agent-usage/aac-usage");
    let portable_elsewhere = base.join("portable-elsewhere");
    std::fs::create_dir_all(&portable_elsewhere).expect("valid offline reader fixture");
    let portable_linked = base.join("portable-linked");
    std::os::unix::fs::symlink(&portable_elsewhere, &portable_linked)
        .expect("valid offline reader fixture");
    let script = "import importlib.util,importlib.machinery,sys\nloader=importlib.machinery.SourceFileLoader('aac_usage',sys.argv[1])\nspec=importlib.util.spec_from_loader('aac_usage',loader)\nmod=importlib.util.module_from_spec(spec)\nspec.loader.exec_module(mod)\ntry:\n print(mod.install_block(mod.Path(sys.argv[2]),sys.argv[3],None,None))\nexcept ValueError as e:\n print('error:'+str(e))\n";
    let run = |path: &std::path::Path| {
        let output = std::process::Command::new("python3")
            .arg("-I")
            .arg("-c")
            .arg(script)
            .arg(&reader)
            .arg(path)
            .arg("new rules\n")
            .env_remove("AAC_USAGE_DIR")
            .output()
            .expect("python3 runs the portable reader");
        assert!(output.status.success());
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    };
    let portable_out = run(&portable_linked.join("missing/rules.md"));
    assert!(portable_out.starts_with("error:"), "{portable_out}");
    assert!(portable_out.contains("is a link"), "{portable_out}");
    assert!(
        !portable_elsewhere.join("missing").exists(),
        "{portable_out}"
    );
    let portable_plain = base.join("portable-plain/missing/rules.md");
    assert_eq!(run(&portable_plain), "updated");
    assert_eq!(
        std::fs::read_to_string(&portable_plain).expect("valid offline reader fixture"),
        format!("{RULES_BEGIN}\nnew rules\n{RULES_END}\n")
    );
}

#[cfg(windows)]
#[test]
fn install_rules_windows_linked_file_and_junctioned_folder_report_linked() {
    let home = tempfile::Builder::new()
        .prefix("aac-ar43-winlink-home-")
        .tempdir()
        .expect("valid offline reader fixture");
    std::fs::create_dir_all(home.path().join(".claude-t3/a"))
        .expect("valid offline reader fixture");
    let dest = home.path().join(".claude-t3/CLAUDE.md");
    std::fs::write(&dest, "Before\n").expect("valid offline reader fixture");
    let link = home.path().join(".claude-t3/a/CLAUDE.md");
    std::os::windows::fs::symlink_file(&dest, &link)
        .expect("file symlink needs no elevation on this host");
    std::fs::create_dir_all(home.path().join(".codex-t3")).expect("valid offline reader fixture");
    let codex_dest = home.path().join(".codex-t3/AGENTS.override.md");
    std::fs::write(&codex_dest, "Before\n").expect("valid offline reader fixture");
    let junction = home.path().join(".codex-t3/j");
    let link_out = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            &format!(
                "New-Item -ItemType Junction -Path '{}' -Target '{}'",
                junction.display(),
                home.path().join(".codex-t3").display()
            ),
        ])
        .output()
        .expect("powershell runs");
    assert!(
        link_out.status.success(),
        "{} {}",
        String::from_utf8_lossy(&link_out.stdout),
        String::from_utf8_lossy(&link_out.stderr)
    );
    let snapshot_dir = tempfile::Builder::new()
        .prefix("aac-ar43-winlink-snap-")
        .tempdir()
        .expect("valid offline reader fixture");
    let exe = std::path::Path::new(env!("CARGO_BIN_EXE_aac-usage"));
    let out = std::process::Command::new(exe)
        .arg("install-rules")
        .arg("--dir")
        .arg(snapshot_dir.path())
        .env("USERPROFILE", home.path())
        .env("HOME", home.path())
        .env_remove("AAC_USAGE_DIR")
        .output()
        .expect("native reader runs");
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(out.status.success(), "{text}");
    assert!(!text.contains("error"), "{text}");
    assert!(
        text.lines()
            .any(|line| line.starts_with("linked") && line.ends_with("CLAUDE.md")),
        "{text}"
    );
    assert!(
        text.lines()
            .any(|line| line.starts_with("linked") && line.ends_with("AGENTS.override.md")),
        "{text}"
    );
    assert!(
        std::fs::read_to_string(&dest)
            .expect("valid offline reader fixture")
            .starts_with("Before\n")
    );
    let portable_home = home.path().join("portable-home");
    std::fs::create_dir_all(portable_home.join(".claude-t3/a"))
        .expect("valid offline reader fixture");
    let portable_dest = portable_home.join(".claude-t3/CLAUDE.md");
    std::fs::write(&portable_dest, "Before\n").expect("valid offline reader fixture");
    let portable_link = portable_home.join(".claude-t3/a/CLAUDE.md");
    std::os::windows::fs::symlink_file(&portable_dest, &portable_link)
        .expect("file symlink needs no elevation on this host");
    std::fs::create_dir_all(portable_home.join(".codex-t3")).expect("valid offline reader fixture");
    let portable_codex_dest = portable_home.join(".codex-t3/AGENTS.override.md");
    std::fs::write(&portable_codex_dest, "Before\n").expect("valid offline reader fixture");
    let portable_junction = portable_home.join(".codex-t3/j");
    let portable_link_out = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            &format!(
                "New-Item -ItemType Junction -Path '{}' -Target '{}'",
                portable_junction.display(),
                portable_home.join(".codex-t3").display()
            ),
        ])
        .output()
        .expect("powershell runs");
    assert!(
        portable_link_out.status.success(),
        "{} {}",
        String::from_utf8_lossy(&portable_link_out.stdout),
        String::from_utf8_lossy(&portable_link_out.stderr)
    );
    let reader = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/agent-usage/aac-usage");
    let portable_output = std::process::Command::new("python")
        .arg("-I")
        .arg(&reader)
        .arg("install-rules")
        .arg("--dir")
        .arg(snapshot_dir.path())
        .env("USERPROFILE", &portable_home)
        .env("HOME", &portable_home)
        .env_remove("AAC_USAGE_DIR")
        .output()
        .expect("python runs the portable reader");
    let portable_out = String::from_utf8_lossy(&portable_output.stdout).to_string();
    assert!(portable_output.status.success(), "{portable_out}");
    assert!(!portable_out.contains("error"), "{portable_out}");
    assert!(
        portable_out
            .lines()
            .any(|line| line.starts_with("linked") && line.ends_with("CLAUDE.md")),
        "{portable_out}"
    );
    assert!(
        portable_out
            .lines()
            .any(|line| line.starts_with("linked") && line.ends_with("AGENTS.override.md")),
        "{portable_out}"
    );
    assert!(
        std::fs::read_to_string(&portable_dest)
            .expect("valid offline reader fixture")
            .starts_with("Before\n")
    );
}

const UNREADABLE_LIST_TEXT: &str = "The account list could not be read. Kept accounts, if any, come from the last list that could be read.";

#[test]
fn an_unreadable_account_list_is_marked_in_the_snapshot_without_its_message() {
    let now = aac_snapshot::js::date_parse_str("2027-01-15T08:00:00Z")
        .expect("valid offline reader fixture");
    let row = |id: &str, label: &str, problem: Option<&str>| {
        let mut row = json!({
            "id": id,
            "provider": "codex",
            "providerLabel": "Codex",
            "label": label,
            "email": format!("{label}@example.test"),
            "profile": label,
            "platform": "ubuntu",
            "source": "Codex saved login on Ubuntu",
            "status": "ok",
            "sampledAt": "2027-01-15T07:59:00.000Z",
            "isActive": false,
            "windows": [{"key": "five_hour", "label": "5-hour", "usedPercent": 12}],
            "capabilities": {"codexProfile": label}
        });
        if let Some(problem) = problem {
            row["listProblem"] = json!(problem);
        }
        row
    };
    let event = aac_snapshot::SampleEvent {
        accounts: vec![
            row(
                "codex:kept",
                "kept",
                Some("The Codex account list cannot be read. sentinel-secret-7d1e"),
            ),
            row("codex:other", "other", None),
        ],
        history: None,
        sampled_at: now,
        long_burn: None,
    };
    let (snapshot, _) = aac_snapshot::build_snapshot_files(&event, 60.0, None, &[], None);
    let accounts = snapshot["accounts"].as_array().expect("accounts");
    assert_eq!(accounts.len(), 2, "{snapshot}");
    assert_eq!(accounts[0]["id"], "codex:kept");
    assert_eq!(accounts[0]["listUnreadable"], true);
    assert_eq!(accounts[0]["sampledAt"], "2027-01-15T07:59:00.000Z");
    assert!(accounts[1].get("listUnreadable").is_none(), "{snapshot}");
    let text = serde_json::to_string(&snapshot).expect("snapshot json");
    assert!(!text.contains("sentinel-secret-7d1e"), "{text}");
    let markdown = aac_snapshot::markdown::render_snapshot_markdown(&snapshot, now);
    assert!(markdown.contains(UNREADABLE_LIST_TEXT), "{markdown}");
    assert!(!markdown.contains("sentinel-secret-7d1e"), "{markdown}");
    let folder = tempfile::Builder::new()
        .prefix("aac-reader-list-")
        .tempdir()
        .expect("valid offline reader fixture");
    std::fs::write(
        folder.path().join("usage.json"),
        serde_json::to_vec(&snapshot).expect("valid offline reader fixture"),
    )
    .expect("valid offline reader fixture");
    let opts = Options::parse(&["--dir".into(), folder.path().display().to_string()])
        .expect("valid offline reader fixture");
    let native = aac_snapshot::reader::ascii(
        &aac_snapshot::reader::run(&opts, now).expect("valid offline reader fixture"),
    );
    let expected_line = format!("    {UNREADABLE_LIST_TEXT}");
    assert!(
        native.lines().any(|line| line == expected_line.as_str()),
        "{native}"
    );
    assert!(!native.contains("sentinel-secret-7d1e"), "{native}");
    #[cfg(unix)]
    {
        let reader = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../scripts/agent-usage/aac-usage");
        let output = std::process::Command::new("python3")
            .arg("-I")
            .arg(&reader)
            .arg("--dir")
            .arg(folder.path())
            .env_remove("AAC_USAGE_DIR")
            .output()
            .expect("python3 runs the portable reader");
        let portable = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{portable}");
        assert!(
            portable.lines().any(|line| line == expected_line.as_str()),
            "{portable}"
        );
        assert!(!portable.contains("sentinel-secret-7d1e"), "{portable}");
    }
}

#[test]
fn markdown_and_both_readers_name_an_unreadable_account_list() {
    let now = aac_snapshot::js::date_parse_str("2027-01-15T08:00:00Z")
        .expect("valid offline reader fixture");
    let snapshot = json!({
        "version": 1,
        "generatedAt": "2027-01-15T08:00:00.000Z",
        "refreshSeconds": 60,
        "staleAfterSeconds": 300,
        "accounts": [{
            "id": "codex:kept",
            "provider": "codex",
            "providerLabel": "Codex",
            "label": "kept",
            "email": null,
            "profile": "kept",
            "source": "Codex saved login on Ubuntu",
            "plan": null,
            "platform": "ubuntu",
            "host": "ubuntu",
            "active": false,
            "status": "unavailable",
            "sampledAt": null,
            "ageSeconds": null,
            "hidden": false,
            "listUnreadable": true,
            "windows": []
        }]
    });
    let markdown = aac_snapshot::markdown::render_snapshot_markdown(&snapshot, now);
    assert!(markdown.contains(UNREADABLE_LIST_TEXT), "{markdown}");
    let folder = tempfile::Builder::new()
        .prefix("aac-reader-list-")
        .tempdir()
        .expect("valid offline reader fixture");
    std::fs::write(
        folder.path().join("usage.json"),
        serde_json::to_vec(&snapshot).expect("valid offline reader fixture"),
    )
    .expect("valid offline reader fixture");
    let opts = Options::parse(&["--dir".into(), folder.path().display().to_string()])
        .expect("valid offline reader fixture");
    let native = aac_snapshot::reader::ascii(
        &aac_snapshot::reader::run(&opts, now).expect("valid offline reader fixture"),
    );
    let expected_line = format!("    {UNREADABLE_LIST_TEXT}");
    assert!(
        native.lines().any(|line| line == expected_line.as_str()),
        "{native}"
    );
    #[cfg(unix)]
    {
        let reader = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../scripts/agent-usage/aac-usage");
        let output = std::process::Command::new("python3")
            .arg("-I")
            .arg(&reader)
            .arg("--dir")
            .arg(folder.path())
            .env_remove("AAC_USAGE_DIR")
            .output()
            .expect("python3 runs the portable reader");
        let portable = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{portable}");
        assert!(
            portable.lines().any(|line| line == expected_line.as_str()),
            "{portable}"
        );
    }
}
