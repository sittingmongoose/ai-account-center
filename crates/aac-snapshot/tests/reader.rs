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
        aac_snapshot::reader::run(&opts, now).expect("read").text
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
        &aac_snapshot::reader::run(&opts, now)
            .expect("valid offline reader fixture")
            .text,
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
        &aac_snapshot::reader::run(&opts, now)
            .expect("valid offline reader fixture")
            .text,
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
        if !c["snapshot"].is_null() {
            std::fs::write(
                folder.join("usage.json"),
                serde_json::to_vec(&c["snapshot"]).expect("valid offline reader fixture"),
            )
            .expect("valid offline reader fixture");
        }
        let mut args = c["args"]
            .as_array()
            .expect("valid offline reader fixture")
            .iter()
            .map(|s| s.as_str().expect("valid offline reader fixture").to_owned())
            .collect::<Vec<_>>();
        args.extend(["--dir".into(), folder.display().to_string()]);
        let opts = Options::parse(&args).expect("valid offline reader fixture");
        let actual = aac_snapshot::reader::ascii(
            &aac_snapshot::reader::run(&opts, now)
                .expect("valid offline reader fixture")
                .text,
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
            &aac_snapshot::reader::run(&opts, now)
                .expect("valid offline reader fixture")
                .text,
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
fn a_signins_row_keeps_its_words_when_the_snapshot_cannot_be_read() {
    let now = aac_snapshot::js::date_parse_str("2027-01-15T08:00:00Z")
        .expect("valid offline reader fixture");
    let folder = tempfile::Builder::new()
        .prefix("aac-reader-unreadable-snapshot-")
        .tempdir()
        .expect("valid offline reader fixture");
    let signins = json!({
        "version": 1, "runner": "ubuntu", "generatedAt": "2027-01-15T06:00:00Z",
        "staleAfterSeconds": 3600, "renewWithinHours": 12, "needsYou": [],
        "signIns": [{"host": "ubuntu", "profile": "default", "state": "no_end_date",
                     "signInEndsAt": null, "usesSettingsToken": true}]
    });
    std::fs::write(
        folder.path().join("claude-signins.json"),
        serde_json::to_vec(&signins).expect("valid offline reader fixture"),
    )
    .expect("valid offline reader fixture");
    std::fs::write(folder.path().join("usage.json"), b"{").expect("valid offline reader fixture");
    let opts = Options::parse(&[
        "signins".into(),
        "--dir".into(),
        folder.path().display().to_string(),
    ])
    .expect("valid offline reader fixture");
    let out = aac_snapshot::reader::ascii(
        &aac_snapshot::reader::run(&opts, now)
            .expect("valid offline reader fixture")
            .text,
    );
    assert!(
        out.contains("the token in the settings file, end not read on this computer"),
        "{out}"
    );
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
            &aac_snapshot::reader::run(&opts, now)
                .expect("valid offline reader fixture")
                .text,
        );
        assert!(out.lines().any(|l| l == line), "{out}");
    }
    let folder = login_attention_folder(json!({"endingSoon": 0, "unapplied": 0}));
    let opts = Options::parse(&["--dir".into(), folder.path().display().to_string()])
        .expect("valid offline reader fixture");
    let out = aac_snapshot::reader::run(&opts, now)
        .expect("valid offline reader fixture")
        .text;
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

#[cfg(unix)]
#[test]
fn both_readers_take_the_token_end_or_none_and_name_the_saved_login_as_unused() {
    let reader = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/agent-usage/aac-usage");
    let folder = tempfile::Builder::new()
        .prefix("aac-reader-signins-review-")
        .tempdir()
        .expect("valid offline reader fixture")
        .keep();
    let signins = json!({
        "version": 1, "runner": "ubuntu", "generatedAt": "2027-01-15T06:00:00Z",
        "staleAfterSeconds": 3600, "renewWithinHours": 12, "needsYou": [], "signIns": [
            {"host": "ubuntu", "profile": "r1-dated", "state": "ok",
             "signInEndsAt": "2027-01-20T00:00:00Z"},
            {"host": "mac", "profile": "r2-undated", "state": "ok",
             "signInEndsAt": "2027-01-20T00:00:00Z"},
            {"host": "nas1", "profile": "r3-saved-only", "state": "ok",
             "signInEndsAt": "2027-01-20T00:00:00Z"},
            {"host": "odroid", "profile": "r4-flag-no-row", "state": "no_end_date",
             "signInEndsAt": null, "usesSettingsToken": true,
             "savedLoginEndsAt": "2027-01-14T00:00:00Z"},
            {"host": "windows", "profile": "r5-old-doc", "state": "no_end_date",
             "signInEndsAt": null}
        ]
    });
    let token = "sha256:b5d781900a1859d1";
    let snapshot = json!({
        "generatedAt": "2027-01-15T08:00:00Z", "staleAfterSeconds": 300, "accounts": [],
        "signIn": [
            {"provider": "claude", "platform": "ubuntu", "name": "r1-dated",
             "staticToken": token, "loggedOutAt": "2027-11-29T00:00:00Z", "state": "ok"},
            {"provider": "claude", "platform": "mac", "name": "r2-undated",
             "staticToken": token, "loggedOutAt": null, "state": "ok"},
            {"provider": "claude", "platform": "nas1", "name": "r3-saved-only",
             "loggedOutAt": "2027-01-20T00:00:00Z", "state": "ok"},
            {"provider": "claude", "platform": "windows", "name": "r5-old-doc",
             "staticToken": token, "loggedOutAt": null, "state": "ok"}
        ]
    });
    std::fs::write(
        folder.join("claude-signins.json"),
        serde_json::to_vec(&signins).expect("valid offline reader fixture"),
    )
    .expect("valid offline reader fixture");
    std::fs::write(
        folder.join("usage.json"),
        serde_json::to_vec(&snapshot).expect("valid offline reader fixture"),
    )
    .expect("valid offline reader fixture");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("the clock")
        .as_millis() as i64;
    let options = aac_snapshot::reader::Options::parse(&[
        "signins".to_owned(),
        "--dir".to_owned(),
        folder.display().to_string(),
    ])
    .expect("an offline reader command");
    let native = aac_snapshot::reader::run(&options, now)
        .expect("the native reader")
        .text;
    let output = std::process::Command::new("python3")
        .arg("-I")
        .arg(&reader)
        .args(["signins", "--dir"])
        .arg(&folder)
        .env_remove("AAC_USAGE_DIR")
        .output()
        .expect("python3 runs the portable reader");
    let portable = String::from_utf8_lossy(&output.stdout).into_owned();
    println!("REVIEW native\n{native}\nREVIEW portable\n{portable}");
    assert_eq!(native.trim(), portable.trim(), "the two readers differ");
    let line = |name: &str| {
        native
            .lines()
            .find(|line| line.contains(name))
            .unwrap_or_else(|| panic!("{name} is not listed: {native}"))
            .to_owned()
    };
    assert!(
        line("r1-dated").contains("the token in the settings file ends Nov 29 00:00 UTC"),
        "{}",
        line("r1-dated")
    );
    assert!(
        line("r2-undated")
            .contains("the token in the settings file, end not read on this computer"),
        "{}",
        line("r2-undated")
    );
    assert!(
        !line("r2-undated").contains("the token in the settings file ends Jan 20"),
        "{}",
        line("r2-undated")
    );
    assert!(
        line("r2-undated").contains("the saved login ends Jan 20 00:00 UTC"),
        "{}",
        line("r2-undated")
    );
    assert!(
        line("r2-undated").contains("unused"),
        "{}",
        line("r2-undated")
    );
    assert!(
        line("r3-saved-only").contains("ends Jan 20 00:00 UTC"),
        "{}",
        line("r3-saved-only")
    );
    assert!(
        line("r4-flag-no-row").contains("the saved login ends Jan 14 00:00 UTC"),
        "{}",
        line("r4-flag-no-row")
    );
}

#[cfg(unix)]
#[test]
fn the_portable_reader_takes_the_token_end_from_the_snapshot() {
    let reader = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/agent-usage/aac-usage");
    let folder = tempfile::Builder::new()
        .prefix("aac-reader-portable-signins-")
        .tempdir()
        .expect("valid offline reader fixture")
        .keep();
    let signins = json!({
        "version": 1, "runner": "ubuntu", "generatedAt": "2027-01-15T06:00:00Z",
        "staleAfterSeconds": 3600, "renewWithinHours": 12, "needsYou": [], "signIns": [
            {"host": "ubuntu", "profile": "default", "state": "no_end_date",
             "signInEndsAt": null, "usesSettingsToken": true,
             "savedLoginEndsAt": "2027-01-14T00:00:00Z"},
            {"host": "mac", "profile": "party", "state": "no_end_date", "signInEndsAt": null},
            {"host": "odroid", "profile": "gmail", "state": "ok",
             "signInEndsAt": "2027-01-16T08:00:00Z"}
        ]
    });
    let snapshot = json!({
        "generatedAt": "2027-01-15T08:00:00Z", "staleAfterSeconds": 300, "accounts": [],
        "signIn": [
            {"provider": "claude", "platform": "ubuntu", "name": "default",
             "staticToken": "sha256:b5d781900a1859d1", "loggedOutAt": "2027-11-29T00:00:00Z",
             "state": "ok", "account": "work"},
            {"provider": "claude", "platform": "mac", "name": "party",
             "staticToken": "sha256:b5d781900a1859d1", "loggedOutAt": "2027-12-01T00:00:00Z",
             "state": "ok", "account": "work"},
            {"provider": "claude", "platform": "odroid", "name": "gmail",
             "loggedOutAt": "2027-02-01T00:00:00Z", "state": "ok"}
        ]
    });
    std::fs::write(
        folder.join("claude-signins.json"),
        serde_json::to_vec(&signins).expect("valid offline reader fixture"),
    )
    .expect("valid offline reader fixture");
    std::fs::write(
        folder.join("usage.json"),
        serde_json::to_vec(&snapshot).expect("valid offline reader fixture"),
    )
    .expect("valid offline reader fixture");
    let run = |folder: &std::path::Path| {
        let output = std::process::Command::new("python3")
            .arg("-I")
            .arg(&reader)
            .arg("signins")
            .arg("--dir")
            .arg(folder)
            .env_remove("AAC_USAGE_DIR")
            .output()
            .expect("python3 runs the portable reader");
        let out = String::from_utf8_lossy(&output.stdout).into_owned();
        assert!(output.status.success(), "{out}");
        out
    };
    let out = run(&folder);
    assert!(
        out.contains("the token in the settings file ends Nov 29 00:00 UTC"),
        "{out}"
    );
    assert!(
        out.contains("the saved login ends Jan 14 00:00 UTC"),
        "{out}"
    );
    assert!(
        out.contains("the token in the settings file ends Dec 01 00:00 UTC"),
        "{out}"
    );
    assert!(out.contains("ends Jan 16 08:00 UTC"), "{out}");
    assert!(!out.contains("Feb 01"), "{out}");
    let bare = folder.join("bare");
    std::fs::create_dir(&bare).expect("valid offline reader fixture");
    std::fs::write(
        bare.join("claude-signins.json"),
        serde_json::to_vec(&signins).expect("valid offline reader fixture"),
    )
    .expect("valid offline reader fixture");
    let out = run(&bare);
    assert!(
        out.contains("the token in the settings file, end not read on this computer"),
        "{out}"
    );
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
        &aac_snapshot::reader::run(&opts, now)
            .expect("valid offline reader fixture")
            .text,
    );
    assert!(
        native
            .lines()
            .any(|l| l == "    Rate-limit resets: unavailable (ineligible: surface)"),
        "{native}"
    );
    assert!(!native.contains("raw_provider_secret"), "{native}");

    {
        let reader = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../scripts/agent-usage/aac-usage");
        let python = if cfg!(windows) { "python" } else { "python3" };
        let output = std::process::Command::new(python)
            .arg("-I")
            .arg(&reader)
            .arg("--dir")
            .arg(folder.path())
            .env_remove("AAC_USAGE_DIR")
            .output()
            .expect("python runs the portable reader");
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
const SECTIONS_OPEN: &str = "<!-- agent-sections: v1 start -->";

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
    aac_snapshot::reader::run(&opts, now)
        .expect("valid offline reader fixture")
        .text
}

fn portable_reader() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/agent-usage/aac-usage")
}

#[cfg(unix)]
fn portable_rules_text(snapshot_dir: &std::path::Path) -> String {
    let output = std::process::Command::new("python3")
        .arg("-I")
        .arg(portable_reader())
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
    let mut markers = vec![marker_path.display().to_string()];
    let canonical = marker_path
        .parent()
        .zip(marker_path.file_name())
        .and_then(|(parent, name)| {
            std::fs::canonicalize(parent)
                .ok()
                .map(|resolved| resolved.join(name).display().to_string())
        });
    if let Some(shown) = canonical {
        markers.push(shown.clone());
        markers.push(shown.trim_start_matches("\\\\?\\").to_string());
    }
    let markers: Vec<String> = markers
        .into_iter()
        .map(|marker| marker.replace('\\', "/"))
        .collect();
    output
        .lines()
        .find_map(|line| {
            let shown = line.replace('\\', "/");
            let word = shown.split_whitespace().next()?;
            markers
                .iter()
                .any(|marker| shown.contains(marker))
                .then(|| word.to_string())
        })
        .unwrap_or_default()
}

struct CliRun {
    out: String,
    code: i32,
}

fn run_native_cli(home: &std::path::Path, snapshot_dir: &std::path::Path) -> CliRun {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_aac-usage"))
        .arg("install-rules")
        .arg("--dir")
        .arg(snapshot_dir)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env_remove("AAC_USAGE_DIR")
        .output()
        .expect("native reader runs");
    CliRun {
        out: String::from_utf8_lossy(&output.stdout).to_string(),
        code: output.status.code().unwrap_or(-1),
    }
}

fn run_portable_cli(home: &std::path::Path, snapshot_dir: &std::path::Path) -> CliRun {
    let python = if cfg!(windows) { "python" } else { "python3" };
    let output = std::process::Command::new(python)
        .arg("-I")
        .arg(portable_reader())
        .arg("install-rules")
        .arg("--dir")
        .arg(snapshot_dir)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env_remove("AAC_USAGE_DIR")
        .output()
        .expect("python runs the portable reader");
    let out = String::from_utf8_lossy(&output.stdout).to_string();
    let err = String::from_utf8_lossy(&output.stderr).to_string();
    assert!(!err.contains("Traceback"), "{out}{err}");
    CliRun {
        out,
        code: output.status.code().unwrap_or(-1),
    }
}

fn normalized(out: &str, home: &std::path::Path) -> String {
    let out = &out
        .lines()
        .map(|line| {
            if line.starts_with("Receipt ") {
                "Receipt <RECEIPT>".to_string()
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let out = &format!("{out}\n");
    let shown = home.display().to_string();
    let resolved = std::fs::canonicalize(home)
        .map(|path| path.display().to_string())
        .unwrap_or_default();
    let mut text = out.replace(&shown, "<HOME>");
    if !resolved.is_empty() {
        text = text.replace(&resolved, "<HOME>");
        text = text.replace(resolved.trim_start_matches("\\\\?\\"), "<HOME>");
    }
    text
}

#[cfg(unix)]
fn home_files(home: &std::path::Path) -> Vec<(String, Vec<u8>)> {
    let mut found = Vec::new();
    let mut stack = vec![home.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let mut entries = std::fs::read_dir(&dir)
            .expect("valid offline reader fixture")
            .map(|entry| entry.expect("valid offline reader fixture").path())
            .collect::<Vec<_>>();
        entries.sort();
        for path in entries {
            let rel = path
                .strip_prefix(home)
                .expect("below home")
                .to_string_lossy()
                .replace('\\', "/");
            let is_link = path
                .symlink_metadata()
                .is_ok_and(|meta| meta.file_type().is_symlink());
            if path.is_dir() && !is_link {
                stack.push(path);
            } else if is_link {
                found.push((
                    rel,
                    format!(
                        "link:{}",
                        std::fs::read_link(&path).unwrap_or_default().display()
                    )
                    .into_bytes(),
                ));
            } else {
                found.push((rel, std::fs::read(&path).unwrap_or_default()));
            }
        }
    }
    found.sort();
    found
}

#[cfg(unix)]
fn normalized_files(home: &std::path::Path) -> Vec<(String, Vec<u8>)> {
    let shown = home.display().to_string().into_bytes();
    home_files(home)
        .into_iter()
        .map(|(rel, mut data)| {
            if rel.contains("backup.json") || rel.ends_with("/done") || rel.ends_with("/cancelled")
            {
                let text = String::from_utf8_lossy(&data).to_string();
                data = text
                    .replace(&*String::from_utf8_lossy(&shown), "<HOME>")
                    .replace("\\\\", "\\")
                    .into_bytes();
            }
            (rel, data)
        })
        .collect()
}

#[cfg(unix)]
fn cli_pair(
    setups: &[(&str, &[u8])],
) -> (
    CliRun,
    CliRun,
    std::path::PathBuf,
    std::path::PathBuf,
    std::path::PathBuf,
) {
    cli_pair_with(setups, &|_| {})
}

fn cli_pair_with(
    setups: &[(&str, &[u8])],
    prepare: &dyn Fn(&std::path::Path),
) -> (
    CliRun,
    CliRun,
    std::path::PathBuf,
    std::path::PathBuf,
    std::path::PathBuf,
) {
    let native_home = tempfile::Builder::new()
        .prefix("aac-ar46-native-")
        .tempdir()
        .expect("valid offline reader fixture")
        .keep();
    let portable_home = tempfile::Builder::new()
        .prefix("aac-ar46-python-")
        .tempdir()
        .expect("valid offline reader fixture")
        .keep();
    let snapshot_dir = tempfile::Builder::new()
        .prefix("aac-ar46-snap-")
        .tempdir()
        .expect("valid offline reader fixture")
        .keep();
    for home in [&native_home, &portable_home] {
        for (rel, data) in setups {
            let path = home.join(rel);
            std::fs::create_dir_all(path.parent().expect("parent"))
                .expect("valid offline reader fixture");
            std::fs::write(&path, data).expect("valid offline reader fixture");
        }
        prepare(home);
    }
    let native = run_native_cli(&native_home, &snapshot_dir);
    let portable = run_portable_cli(&portable_home, &snapshot_dir);
    (native, portable, native_home, portable_home, snapshot_dir)
}

#[cfg(unix)]
#[test]
fn install_rules_cli_matches_portable_bytes_and_journal() {
    let (native, portable, native_home, portable_home, snapshot_dir) = cli_pair(&[
        (".claude/CLAUDE.md", b"# Mine\n- keep\n"),
        (".codex/AGENTS.md", b"Notes\r\nCRLF\r\n"),
    ]);
    assert_eq!(native.code, 0, "{}", native.out);
    assert_eq!(native.code, portable.code);
    assert_eq!(
        normalized(&native.out, &native_home),
        normalized(&portable.out, &portable_home)
    );
    assert_eq!(
        normalized_files(&native_home),
        normalized_files(&portable_home)
    );
    let native = run_native_cli(&native_home, &snapshot_dir);
    let portable = run_portable_cli(&portable_home, &snapshot_dir);
    assert_eq!(native.code, portable.code);
    assert_eq!(
        normalized(&native.out, &native_home),
        normalized(&portable.out, &portable_home)
    );
    assert_eq!(
        normalized_files(&native_home),
        normalized_files(&portable_home)
    );
    assert!(native.out.contains("unchanged"), "{}", native.out);
}

#[cfg(unix)]
fn kit_places() -> (Vec<String>, Vec<String>) {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/agent-usage/rule-places.json");
    let raw = std::fs::read(&fixture).expect("rule places fixture readable");
    assert_eq!(
        aac_core::sha256_hex(&raw),
        "d397cf42ca1a9aa65eb2fb9b641069c0c256690b7c0305afce9735676ed29183"
    );
    let spec: serde_json::Value = serde_json::from_slice(&raw).expect("rule places parse");
    assert_eq!(
        spec["from_sha256"],
        "513402ab3c8f147a0fdcc72c3ad71d46440731d598be302787fc4a2dc16803d8"
    );
    let listed = |key: &str| -> Vec<String> {
        spec[key]
            .as_array()
            .expect("rule places list")
            .iter()
            .map(|rel| rel.as_str().expect("rule place").to_string())
            .collect()
    };
    (listed("places"), listed("not_places"))
}

#[cfg(unix)]
fn at_every_place(places: &[String], ignored: &[String], data: &[u8]) -> Vec<(String, Vec<u8>)> {
    places
        .iter()
        .chain(ignored.iter())
        .map(|rel| (rel.clone(), data.to_vec()))
        .collect()
}

fn reported(out: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for line in out.replace('\\', "/").lines() {
        let mut words = line.split_whitespace();
        let word = words.next().unwrap_or_default();
        if !matches!(
            word,
            "updated" | "unchanged" | "managed" | "routed" | "linked" | "skip" | "error"
        ) {
            continue;
        }
        if let Some(path) = words.next() {
            found.push((word.to_string(), path.to_string()));
        }
    }
    found
}

fn names_place(out: &str, word: &str, rel: &str) -> bool {
    let wanted = format!("/{rel}");
    reported(out)
        .into_iter()
        .any(|(seen, path)| seen == word && path.ends_with(&wanted))
}

#[cfg(unix)]
#[test]
fn install_rules_both_writers_find_every_place_the_kit_names() {
    let (places, ignored) = kit_places();
    let files = at_every_place(&places, &ignored, b"# Mine\n");
    let setups: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(rel, data)| (rel.as_str(), data.as_slice()))
        .collect();
    let (native, portable, native_home, portable_home, _snapshot) = cli_pair(&setups);
    assert_eq!(native.code, 0, "{}", native.out);
    assert_eq!(portable.code, native.code);
    assert_eq!(
        normalized(&native.out, &native_home),
        normalized(&portable.out, &portable_home)
    );
    assert_eq!(
        normalized_files(&native_home),
        normalized_files(&portable_home)
    );
    for (home, run) in [(&native_home, &native), (&portable_home, &portable)] {
        for (word, path) in reported(&run.out) {
            assert_eq!(word, "updated", "{path} was not updated: {}", run.out);
            assert!(
                places.iter().any(|rel| path.ends_with(&format!("/{rel}"))),
                "{path} is not a place the kit names: {}",
                run.out
            );
        }
        for rel in &places {
            assert!(names_place(&run.out, "updated", rel), "{rel}: {}", run.out);
            let text = std::fs::read_to_string(home.join(rel))
                .unwrap_or_else(|error| panic!("{rel}: {error}"));
            assert!(
                text.contains(RULES_BEGIN),
                "{rel} was left without the section: {}",
                run.out
            );
        }
        for rel in &ignored {
            assert_eq!(
                std::fs::read(home.join(rel)).expect("ignored place"),
                b"# Mine\n",
                "{rel} was changed"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn install_rules_migrated_home_routes_every_place_the_kit_names() {
    let (places, ignored) = kit_places();
    let mut files = at_every_place(&places, &ignored, b"# Mine\n");
    files.push((".agent-guides/receipt.json".to_string(), b"{}\n".to_vec()));
    let setups: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(rel, data)| (rel.as_str(), data.as_slice()))
        .collect();
    let (native, portable, native_home, portable_home, _snapshot) = cli_pair(&setups);
    assert_eq!(native.code, 0, "{}", native.out);
    assert_eq!(portable.code, native.code);
    assert_eq!(
        normalized(&native.out, &native_home),
        normalized(&portable.out, &portable_home)
    );
    for (home, run) in [(&native_home, &native), (&portable_home, &portable)] {
        for rel in &places {
            assert_eq!(
                std::fs::read(home.join(rel)).expect("place file"),
                b"# Mine\n",
                "{rel} was written in a migrated home"
            );
            assert!(
                names_place(&run.out, "routed", rel),
                "{rel} was not reported as routed: {}",
                run.out
            );
        }
        assert!(!home.join(".agent-rules-history-v1").exists());
    }
}

#[cfg(unix)]
#[test]
fn install_rules_link_that_leads_nowhere_is_a_line_in_both_writers() {
    let (native, portable, native_home, portable_home, _snapshot) = cli_pair_with(
        &[
            (".gemini-t3-other/GEMINI.md", b"# Mine\n"),
            (".claude-t3-other/CLAUDE.md", b"# Keep\n"),
        ],
        &|home| {
            let loop_path = home.join(".claude-t3-other/CLAUDE.md");
            std::fs::remove_file(&loop_path).expect("place file");
            std::os::unix::fs::symlink(&loop_path, &loop_path).expect("link loop");
            let folder = home.join(".codex-t3-other");
            std::os::unix::fs::symlink(&folder, &folder).expect("link loop");
        },
    );
    assert_eq!(native.code, 0, "{}", native.out);
    assert_eq!(portable.code, native.code);
    assert_eq!(
        normalized(&native.out, &native_home),
        normalized(&portable.out, &portable_home)
    );
    for (home, run) in [(&native_home, &native), (&portable_home, &portable)] {
        assert!(
            names_place(&run.out, "skip", ".claude-t3-other/CLAUDE.md"),
            "{}",
            run.out
        );
        assert!(
            names_place(&run.out, "skip", ".codex-t3-other"),
            "{}",
            run.out
        );
        assert_eq!(
            run.out.matches("(a link that leads nowhere)").count(),
            2,
            "{}",
            run.out
        );
        let written = std::fs::read_to_string(home.join(".gemini-t3-other/GEMINI.md"))
            .expect("the other place stays readable");
        assert!(written.contains(RULES_BEGIN), "{}", run.out);
    }
}

#[cfg(unix)]
fn set_mode(path: &std::path::Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("mode");
}

fn both_writers_keep_out_of(
    theirs: &str,
    prepare: &dyn Fn(&std::path::Path),
    restore: &dyn Fn(&std::path::Path),
) -> String {
    let (native, portable, native_home, portable_home, _snapshot) = cli_pair_with(
        &[
            (".claude/CLAUDE.md", b"# Mine\n" as &[u8]),
            (".gemini-t3-other/GEMINI.md", b"# Mine\n"),
            (theirs, b"# Keep\n"),
        ],
        prepare,
    );
    for home in [&native_home, &portable_home] {
        restore(home);
    }
    assert_eq!(native.code, 0, "{}", native.out);
    assert_eq!(portable.code, 0, "{}", portable.out);
    let said = normalized(&native.out, &native_home);
    assert_eq!(said, normalized(&portable.out, &portable_home));
    for home in [&native_home, &portable_home] {
        assert!(
            std::fs::read(home.join(theirs))
                .expect("kept file")
                .ends_with(b"# Keep\n"),
            "{said}"
        );
        assert!(
            !std::fs::read(home.join(theirs))
                .expect("kept file")
                .starts_with(RULES_BEGIN.as_bytes()),
            "{said}"
        );
        for rel in [".claude/CLAUDE.md", ".gemini-t3-other/GEMINI.md"] {
            assert!(
                std::fs::read_to_string(home.join(rel))
                    .expect("written place")
                    .contains(RULES_BEGIN),
                "{rel}: {said}"
            );
        }
    }
    said
}

#[cfg(unix)]
#[test]
fn install_rules_unreadable_folder_is_a_line_in_both_writers() {
    for (theirs, closed) in [
        (".gemini-t3/work/deep/GEMINI.md", ".gemini-t3/work"),
        (".codex-t3/work/deep/AGENTS.md", ".codex-t3/work/deep"),
        (".codex-t3/AGENTS.override.md", ".codex-t3"),
        (
            ".t3/userdata/providers/antigravity/one/config/GEMINI.md",
            ".t3/userdata/providers/antigravity/one/config",
        ),
        (
            ".t3/userdata/providers/antigravity/one/config/GEMINI.md",
            ".t3/userdata",
        ),
        (".gemini/config/GEMINI.md", ".gemini/config"),
    ] {
        for mode in [0o000, 0o400] {
            let said = both_writers_keep_out_of(
                theirs,
                &|home| set_mode(&home.join(closed), mode),
                &|home| set_mode(&home.join(closed), 0o700),
            );
            assert!(names_place(&said, "skip", closed), "{closed}: {said}");
            assert_eq!(said.matches("(cannot be read:").count(), 1, "{said}");
        }
    }
}

#[cfg(unix)]
#[test]
fn install_rules_link_into_a_closed_folder_is_a_line_in_both_writers() {
    use std::os::unix::fs::symlink;
    for (theirs, target, link) in [
        (
            "closed/profile/AGENTS.md",
            "../closed/profile",
            ".codex-t3/one",
        ),
        ("closed/profile/CLAUDE.md", "closed/profile", ".claude-t3-x"),
        (
            "closed/AGENTS.md",
            "../../closed/AGENTS.md",
            ".codex-t3/one/AGENTS.md",
        ),
    ] {
        for (mode, unread) in [(0o000, 1), (0o700, 0)] {
            let said = both_writers_keep_out_of(
                theirs,
                &|home| {
                    let link = home.join(link);
                    std::fs::create_dir_all(link.parent().expect("folder")).expect("folder");
                    symlink(target, link).expect("link");
                    set_mode(&home.join("closed"), mode);
                },
                &|home| set_mode(&home.join("closed"), 0o700),
            );
            assert_eq!(said.matches("(cannot be read:").count(), unread, "{said}");
            assert_eq!(said.matches("is a link;").count(), 1 - unread, "{said}");
            assert!(
                unread == 0 || names_place(&said, "skip", link),
                "{link}: {said}"
            );
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn install_rules_folder_without_a_text_name_stops_no_other_place() {
    use std::os::unix::ffi::OsStrExt;
    let said = both_writers_keep_out_of(
        "elsewhere/AGENTS.md",
        &|home| {
            let folder = home
                .join(".codex-t3")
                .join(std::ffi::OsStr::from_bytes(b"\xff"));
            std::fs::create_dir_all(&folder).expect("folder");
            std::fs::write(folder.join("AGENTS.md"), b"# Theirs\n").expect("file");
        },
        &|_| {},
    );
    assert!(said.contains("codec can't encode"), "{said}");
}

#[test]
fn install_rules_read_only_found_file_stops_no_other_place_in_either_writer() {
    let theirs = ".codex-t3/one/AGENTS.md";
    let asked = |program: &str, before: &[&str], path: &std::path::Path, after: &[&str]| {
        let done = std::process::Command::new(program)
            .args(before)
            .arg(path)
            .args(after)
            .output()
            .expect("the system's own tool runs");
        assert!(done.status.success(), "{done:?}");
    };
    let read_only = |home: &std::path::Path| {
        let path = home.join(theirs);
        let mut rights = std::fs::metadata(&path).expect("file").permissions();
        rights.set_readonly(true);
        std::fs::set_permissions(&path, rights).expect("read-only");
    };
    let locked = |home: &std::path::Path| {
        if cfg!(windows) {
            asked(
                "icacls",
                &[],
                &home.join(theirs),
                &["/deny", "*S-1-1-0:(WD)"],
            );
        } else if cfg!(target_os = "macos") {
            asked("chflags", &["uchg"], &home.join(theirs), &[]);
        } else {
            read_only(home);
        }
    };
    let unlocked = |home: &std::path::Path| {
        if cfg!(windows) {
            asked("icacls", &[], &home.join(theirs), &["/reset"]);
        } else if cfg!(target_os = "macos") {
            asked("chflags", &["nouchg"], &home.join(theirs), &[]);
        }
    };
    for (prepare, restore) in [
        (
            &read_only as &dyn Fn(&std::path::Path),
            &(|_: &std::path::Path| {}) as &dyn Fn(&std::path::Path),
        ),
        (&locked, &unlocked),
    ] {
        let said = both_writers_keep_out_of(theirs, prepare, restore);
        assert!(names_place(&said, "skip", theirs), "{said}");
        assert_eq!(
            said.matches("(Profile is not writable at ").count(),
            1,
            "{said}"
        );
    }
}

#[test]
fn install_rules_place_that_is_named_and_found_is_one_line_in_both_writers() {
    let named = ".codex-t3/AGENTS.override.md";
    for dead in [false, true] {
        let (native, portable, native_home, portable_home, _snapshot) =
            cli_pair_with(&[(named, b"# Mine\n")], &|home| {
                if dead {
                    let path = home.join(named);
                    std::fs::remove_file(&path).expect("place file");
                    #[cfg(unix)]
                    std::os::unix::fs::symlink("nowhere.md", &path).expect("link");
                    #[cfg(windows)]
                    std::os::windows::fs::symlink_file("nowhere.md", &path).expect("link");
                }
            });
        let said = normalized(&native.out, &native_home);
        assert_eq!(said, normalized(&portable.out, &portable_home));
        assert_eq!((native.code, portable.code), (0, 0), "{said}");
        assert_eq!(said.matches("AGENTS.override.md").count(), 1, "{said}");
        let word = if dead { "skip" } else { "updated" };
        assert!(names_place(&said, word, named), "{said}");
    }
}

#[cfg(unix)]
#[test]
fn install_rules_found_place_that_cannot_be_written_stops_no_other_place() {
    use std::os::unix::fs::symlink;
    type Prepare = fn(&std::path::Path);
    let cases: [(&str, &str, &str, Prepare); 5] = [
        (
            "elsewhere/skills/AGENTS.md",
            ".codex-t3/one/skills/AGENTS.md",
            "is a link;",
            |home| {
                std::fs::create_dir_all(home.join(".codex-t3/one")).expect("folder");
                symlink("../../elsewhere/skills", home.join(".codex-t3/one/skills")).expect("link");
            },
        ),
        (
            "project/CLAUDE.md",
            ".claude-t3/up/project/CLAUDE.md",
            "is a link;",
            |home| {
                std::fs::create_dir_all(home.join(".claude-t3")).expect("folder");
                symlink("..", home.join(".claude-t3/up")).expect("link");
            },
        ),
        (
            "elsewhere/AGENTS.md",
            ".codex-t3/one/AGENTS.md",
            "has an unaccounted hard link;",
            |home| {
                std::fs::create_dir_all(home.join(".codex-t3/one")).expect("folder");
                std::fs::hard_link(
                    home.join("elsewhere/AGENTS.md"),
                    home.join(".codex-t3/one/AGENTS.md"),
                )
                .expect("second name");
            },
        ),
        (
            ".codex-t3/one/AGENTS.md",
            ".codex-t3/one/AGENTS.md",
            "invalid start byte",
            |home| {
                std::fs::write(home.join(".codex-t3/one/AGENTS.md"), b"\xff# Keep\n")
                    .expect("file");
            },
        ),
        (
            ".codex-t3/one/AGENTS.md",
            ".codex-t3/one/AGENTS.md",
            "Permission denied",
            |home| set_mode(&home.join(".codex-t3/one/AGENTS.md"), 0o000),
        ),
    ];
    for (theirs, place, reason, prepare) in cases {
        let said = both_writers_keep_out_of(theirs, &prepare, &|home| {
            set_mode(&home.join(theirs), 0o600)
        });
        assert!(names_place(&said, "skip", place), "{place}: {said}");
        assert!(said.contains(reason), "{reason}: {said}");
    }
}

#[cfg(unix)]
#[test]
fn install_rules_linked_folder_without_a_rule_file_is_no_line_in_both_writers() {
    use std::os::unix::fs::symlink;
    let said = both_writers_keep_out_of(
        "elsewhere/skills/README.md",
        &|home| {
            let one = home.join(".codex-t3/one");
            std::fs::create_dir_all(&one).expect("folder");
            symlink("../../elsewhere/skills", one.join("skills")).expect("link");
            symlink("nowhere", one.join("gone")).expect("link");
            symlink(".", one.join("again")).expect("link");
        },
        &|_| {},
    );
    assert!(!said.contains(".codex-t3/one/"), "{said}");
}

#[cfg(unix)]
#[test]
fn install_rules_cli_refusals_match_portable() {
    let legacy = format!("# Theirs\n{RULES_BEGIN}\nold\n{RULES_END}\n").into_bytes();
    let (native, portable, native_home, portable_home, _snapshot_dir) = cli_pair(&[
        (".claude/CLAUDE.md", b"# Mine\n"),
        (".codex/AGENTS.md", &legacy),
    ]);
    assert_eq!(native.code, 1, "{}", native.out);
    assert_eq!(native.code, portable.code);
    assert_eq!(
        normalized(&native.out, &native_home),
        normalized(&portable.out, &portable_home)
    );
    assert_eq!(home_files(&native_home), home_files(&portable_home));
    let (native, portable, native_home, portable_home, _snapshot_dir) =
        cli_pair(&[(".claude/CLAUDE.md", b"\x80\x81\n")]);
    assert_eq!(native.code, 1, "{}", native.out);
    assert_eq!(native.code, portable.code);
    assert_eq!(
        normalized(&native.out, &native_home),
        normalized(&portable.out, &portable_home)
    );
    let (native, portable, native_home, portable_home, _snapshot_dir) = cli_pair(&[(
        ".codex/AGENTS.md",
        b"<!-- pm-instructions: v2 start -->\nProject\n<!-- pm-instructions: v2 end -->\n",
    )]);
    assert_eq!(native.code, 0, "{}", native.out);
    assert_eq!(native.code, portable.code);
    assert_eq!(
        normalized(&native.out, &native_home),
        normalized(&portable.out, &portable_home)
    );
    assert_eq!(home_files(&native_home), home_files(&portable_home));
}

#[cfg(unix)]
#[test]
fn install_rules_cli_linked_layouts_match_portable() {
    let mut native_home = tempfile::Builder::new()
        .prefix("aac-ar46-native-")
        .tempdir()
        .expect("valid offline reader fixture")
        .keep();
    let mut portable_home = tempfile::Builder::new()
        .prefix("aac-ar46-portable-")
        .tempdir()
        .expect("valid offline reader fixture")
        .keep();
    let snapshot_dir = tempfile::Builder::new()
        .prefix("aac-ar46-snap-")
        .tempdir()
        .expect("valid offline reader fixture")
        .keep();
    for home in [&mut native_home, &mut portable_home] {
        let claude = home.join(".claude/CLAUDE.md");
        std::fs::create_dir_all(claude.parent().expect("parent"))
            .expect("valid offline reader fixture");
        std::fs::write(&claude, "# Mine\n").expect("valid offline reader fixture");
        let codex = home.join(".codex/AGENTS.md");
        std::fs::create_dir_all(codex.parent().expect("parent"))
            .expect("valid offline reader fixture");
        std::os::unix::fs::symlink(&claude, &codex).expect("valid offline reader fixture");
        let gemini = home.join(".gemini/GEMINI.md");
        std::fs::create_dir_all(gemini.parent().expect("parent"))
            .expect("valid offline reader fixture");
        std::fs::hard_link(&claude, &gemini).expect("valid offline reader fixture");
    }
    let native = run_native_cli(&native_home, &snapshot_dir);
    let portable = run_portable_cli(&portable_home, &snapshot_dir);
    assert_eq!(native.code, 0, "{}", native.out);
    assert_eq!(native.code, portable.code);
    assert_eq!(
        normalized(&native.out, &native_home),
        normalized(&portable.out, &portable_home)
    );
    assert!(native.out.contains("linked"), "{}", native.out);
    let native_files = normalized_files(&native_home);
    let portable_files = normalized_files(&portable_home);
    let journal = |files: &Vec<(String, Vec<u8>)>| {
        files
            .iter()
            .find(|(rel, _)| rel.contains("backup.json"))
            .map(|(_, data)| data.clone())
            .expect("journal present")
    };
    let normalize_journal = |files: &Vec<(String, Vec<u8>)>| {
        let text = String::from_utf8_lossy(&journal(files)).to_string();
        let text = text.replace(
            &native_home.display().to_string(),
            &portable_home.display().to_string(),
        );
        text.into_bytes()
    };
    assert_eq!(normalize_journal(&native_files), journal(&portable_files));
    assert_eq!(
        std::fs::read(native_home.join(".claude/CLAUDE.md")).expect("valid offline reader fixture"),
        std::fs::read(portable_home.join(".claude/CLAUDE.md"))
            .expect("valid offline reader fixture")
    );
}

#[cfg(unix)]
#[test]
fn install_rules_cli_home_symlink_layouts_match_portable() {
    let snapshot_dir = tempfile::Builder::new()
        .prefix("aac-ar46-snap-")
        .tempdir()
        .expect("valid offline reader fixture")
        .keep();
    let mut homes = Vec::new();
    for label in ["native", "portable"] {
        let root = tempfile::Builder::new()
            .prefix(&format!("aac-ar46-{label}-"))
            .tempdir()
            .expect("valid offline reader fixture")
            .keep();
        let outer_real = root.join("outer-real");
        let real = outer_real.join("home");
        std::fs::create_dir_all(real.join(".claude")).expect("valid offline reader fixture");
        std::fs::write(real.join(".claude/CLAUDE.md"), "# Mine\n")
            .expect("valid offline reader fixture");
        let outer_link = root.join("outer-link");
        std::os::unix::fs::symlink(&outer_real, &outer_link).expect("valid offline reader fixture");
        let top_link = root.join("top-link");
        std::os::unix::fs::symlink(&outer_link, &top_link).expect("valid offline reader fixture");
        homes.push((real, top_link.join("home")));
    }
    let (native_real, native_link) = &homes[0];
    let (portable_real, portable_link) = &homes[1];
    let native = run_native_cli(native_link, &snapshot_dir);
    let portable = run_portable_cli(portable_link, &snapshot_dir);
    assert_eq!(native.code, 0, "{}", native.out);
    assert_eq!(native.code, portable.code);
    assert_eq!(
        normalized(&native.out, native_real),
        normalized(&portable.out, portable_real)
    );
    assert!(
        std::fs::read_to_string(native_real.join(".claude/CLAUDE.md"))
            .expect("valid offline reader fixture")
            .starts_with(SECTIONS_OPEN)
    );
    assert_eq!(
        std::fs::read(native_real.join(".claude/CLAUDE.md")).expect("valid offline reader fixture"),
        std::fs::read(portable_real.join(".claude/CLAUDE.md"))
            .expect("valid offline reader fixture")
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
    assert!(content.starts_with(SECTIONS_OPEN), "{content}");
    assert!(content.ends_with("Keep this line.\n"), "{content}");
    assert_eq!(content.matches(RULES_BEGIN).count(), 1);
    assert_eq!(content.matches(RULES_END).count(), 1);
    #[cfg(unix)]
    std::os::unix::fs::symlink("../GEMINI.md", config.join("GEMINI.md")).expect("linked rules");
    let second = install();
    assert_eq!(status_word_for(&second, &rules), "unchanged", "{second}");
    let written: Vec<&str> = second
        .lines()
        .filter(|line| !line.starts_with("skip"))
        .collect();
    assert_eq!(
        written
            .iter()
            .filter(|line| line.contains("GEMINI.md"))
            .count(),
        1,
        "{second}"
    );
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
        .prefix("aac-ar46-home-")
        .tempdir()
        .expect("valid offline reader fixture");
    let home_path = home.path();
    let snapshot_dir = home_path.join("snapshot");
    let native_text = native_rules_text(&snapshot_dir);
    assert_eq!(native_text, portable_rules_text(&snapshot_dir));
    std::fs::create_dir(home_path.join(".claude")).expect("valid offline reader fixture");
    let native_target = home_path.join(".claude/CLAUDE.md");
    let initial = "<!-- agent-core: v1 -->\nCore\n<!-- agent-core: v1 end -->\n";
    std::fs::write(&native_target, initial).expect("valid offline reader fixture");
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
    let portable_home = home_path.join("portable-home");
    std::fs::create_dir_all(portable_home.join(".claude")).expect("valid offline reader fixture");
    let portable_target = portable_home.join(".claude/CLAUDE.md");
    std::fs::write(&portable_target, initial).expect("valid offline reader fixture");
    let portable_output = std::process::Command::new("python3")
        .arg("-I")
        .arg(portable_reader())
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
    let unverified = format!(
        "Before\n{RULES_BEGIN}\n{native_text}{RULES_END}\n<!-- agent-core: 2026-12-12.1 end -->\n"
    );
    std::fs::write(&native_target, &unverified).expect("valid offline reader fixture");
    let native_output = std::process::Command::new(env!("CARGO_BIN_EXE_aac-usage"))
        .arg("install-rules")
        .arg("--dir")
        .arg(&snapshot_dir)
        .env("HOME", home_path)
        .env_remove("AAC_USAGE_DIR")
        .output()
        .expect("native reader runs");
    let native_out = String::from_utf8_lossy(&native_output.stdout).to_string();
    assert!(!native_output.status.success(), "{native_out}");
    assert!(
        native_out.contains("Incomplete or misplaced guide markers"),
        "{native_out}"
    );
    assert_eq!(
        std::fs::read(&native_target).expect("valid offline reader fixture"),
        unverified.as_bytes()
    );
    assert!(!home_path.join(".agent-rules-history-v1").exists());
    std::fs::write(&portable_target, &unverified).expect("valid offline reader fixture");
    let portable_output = std::process::Command::new("python3")
        .arg("-I")
        .arg(portable_reader())
        .arg("install-rules")
        .arg("--dir")
        .arg(&snapshot_dir)
        .env("HOME", &portable_home)
        .env_remove("AAC_USAGE_DIR")
        .output()
        .expect("python3 runs the portable reader");
    let portable_out = String::from_utf8_lossy(&portable_output.stdout).to_string();
    assert!(!portable_output.status.success(), "{portable_out}");
    assert!(
        portable_out.contains("Incomplete or misplaced guide markers"),
        "{portable_out}"
    );
    assert_eq!(
        std::fs::read(&portable_target).expect("valid offline reader fixture"),
        unverified.as_bytes()
    );
    assert!(!portable_home.join(".agent-rules-history-v1").exists());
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
    std::fs::write(
        &dest,
        "<!-- agent-core: v1 -->\nCore\n<!-- agent-core: v1 end -->\n",
    )
    .expect("valid offline reader fixture");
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
            .starts_with(SECTIONS_OPEN),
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
            .starts_with(SECTIONS_OPEN),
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
    assert!(!out.status.success(), "{text}");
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
    assert!(!portable_output.status.success(), "{portable_out}");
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
    assert!(!out.status.success(), "{text}");
    for target in [".omp/agent/AGENTS.md", ".gemini/GEMINI.md"] {
        let line = text
            .lines()
            .find(|line| line.contains(target))
            .expect("target line present");
        assert!(line.starts_with("error"), "{text}");
        assert!(line.contains("is a link"), "{text}");
    }
    assert!(!elsewhere_omp.join("agent").exists(), "{text}");
    assert!(!elsewhere_gemini.join("GEMINI.md").exists(), "{text}");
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
    assert!(!portable_output.status.success(), "{portable_out}");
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
    std::fs::write(
        &dest,
        "<!-- agent-core: v1 -->\nCore\n<!-- agent-core: v1 end -->\n",
    )
    .expect("valid offline reader fixture");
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
    std::fs::write(
        &portable_dest,
        "<!-- agent-core: v1 -->\nCore\n<!-- agent-core: v1 end -->\n",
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
            std::fs::write(
                folder.join("CLAUDE.md"),
                "<!-- agent-core: v1 -->\nCore\n<!-- agent-core: v1 end -->\n",
            )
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
        let lines = text
            .replace("\r\n", "\n")
            .lines()
            .map(|line| {
                if line.starts_with("Receipt ") {
                    "Receipt <RECEIPT>".to_string()
                } else {
                    line.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        let shown = home.display().to_string();
        let mut text = lines.replace(&shown, "<home>");
        if let Ok(resolved) = std::fs::canonicalize(home) {
            let resolved = resolved.display().to_string();
            text = text.replace(&resolved, "<home>");
            text = text.replace(resolved.trim_start_matches("\\\\?\\"), "<home>");
        }
        text.replace('\\', "/")
    };
    assert_eq!(
        normalized(&native_out, &native_home),
        normalized(&portable_out, &portable_home)
    );
}

#[cfg(unix)]
struct InstalledProgram {
    box_dir: std::path::PathBuf,
    home: std::path::PathBuf,
}

#[cfg(unix)]
fn installed_program(prefix: &str) -> InstalledProgram {
    let root = tempfile::Builder::new()
        .prefix(prefix)
        .tempdir()
        .expect("valid offline reader fixture")
        .keep();
    let box_dir = std::fs::canonicalize(&root).expect("valid offline reader fixture");
    let home = box_dir.join("home");
    std::fs::create_dir_all(&home).expect("valid offline reader fixture");
    InstalledProgram { box_dir, home }
}

struct RunOutput {
    stdout: String,
    stderr: String,
    code: i32,
}

impl std::fmt::Display for RunOutput {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "code {}: {}{}",
            self.code, self.stdout, self.stderr
        )
    }
}

#[cfg(unix)]
impl InstalledProgram {
    fn write(&self, path: &std::path::Path, data: &str) {
        std::fs::create_dir_all(path.parent().expect("parent"))
            .expect("valid offline reader fixture");
        std::fs::write(path, data).expect("valid offline reader fixture");
    }

    fn program(&self, portable: bool) -> std::path::PathBuf {
        let name = if portable {
            "aac-usage-portable"
        } else {
            "aac-usage-native"
        };
        self.box_dir.join("aac-usage").join(name)
    }

    fn install(&self, portable: bool) {
        let path = self.program(portable);
        if path.exists() {
            return;
        }
        std::fs::create_dir_all(path.parent().expect("program folder"))
            .expect("valid offline reader fixture");
        let source = if portable {
            portable_reader()
        } else {
            std::path::PathBuf::from(env!("CARGO_BIN_EXE_aac-usage"))
        };
        let program = std::fs::read(source).expect("installed writer");
        aac_test_support::write_executable(&path, program, 0o755).expect("installed writer");
    }

    fn output(&self, args: &[String], portable: bool) -> RunOutput {
        self.output_with(args, portable, None, &[])
    }

    fn output_with(
        &self,
        args: &[String],
        portable: bool,
        cwd: Option<&std::path::Path>,
        env: &[(&str, std::ffi::OsString)],
    ) -> RunOutput {
        self.install(portable);
        let mut command = if portable {
            let mut command = std::process::Command::new("python3");
            command.arg("-I").arg(self.program(true));
            command
        } else {
            std::process::Command::new(self.program(false))
        };
        if let Some(cwd) = cwd {
            command.current_dir(cwd);
        }
        command
            .args(args)
            .env("HOME", &self.home)
            .env("USERPROFILE", &self.home)
            .env("T3SP_CONFIG_HOME", self.box_dir.join("config"))
            .env_remove("AAC_USAGE_DIR")
            .env_remove("XDG_CONFIG_HOME");
        for (key, value) in env {
            command.env(key, value);
        }
        let output = command.output().expect("installed reader runs");
        RunOutput {
            stdout: String::from_utf8_lossy(&output.stdout).to_string(),
            stderr: String::from_utf8_lossy(&output.stderr).to_string(),
            code: output.status.code().unwrap_or(-1),
        }
    }

    fn run(&self, snapshot: Option<&std::path::Path>) -> RunOutput {
        let mut args = vec!["install-rules".to_string()];
        if let Some(snapshot) = snapshot {
            args.push("--dir".to_string());
            args.push(snapshot.display().to_string());
        }
        self.output(&args, false)
    }

    fn target(&self) -> std::path::PathBuf {
        self.home.join(".claude/CLAUDE.md")
    }

    fn target_text(&self) -> String {
        std::fs::read_to_string(self.target()).expect("rules file")
    }
}

#[cfg(unix)]
#[test]
fn install_rules_reads_the_mail_folder_beside_the_program_folder() {
    let settings = "{\"skip_files\": [\"~/.claude/CLAUDE.md\"]}";

    let beside = installed_program("aac-rules-mail-beside-");
    beside.write(&beside.box_dir.join("Inbox/settings.json"), settings);
    beside.write(&beside.target(), "# Mine\n");
    let skipped = beside.run(None);
    assert_eq!(skipped.code, 0, "{skipped}");
    assert!(skipped.stdout.contains("skip"), "{skipped}");
    assert_eq!(beside.target_text(), "# Mine\n");
    assert!(!beside.home.join(".agent-rules-history-v1").exists());

    let with_dir = installed_program("aac-rules-mail-dir-");
    let elsewhere = with_dir.box_dir.join("elsewhere/snapshot");
    std::fs::create_dir_all(&elsewhere).expect("valid offline reader fixture");
    with_dir.write(&with_dir.box_dir.join("Inbox/settings.json"), settings);
    with_dir.write(&with_dir.target(), "# Mine\n");
    let skipped = with_dir.run(Some(&elsewhere));
    assert_eq!(skipped.code, 0, "{skipped}");
    assert!(skipped.stdout.contains("skip"), "{skipped}");
    assert_eq!(with_dir.target_text(), "# Mine\n");

    let own_folder = installed_program("aac-rules-mail-own-");
    own_folder.write(
        &own_folder.box_dir.join("aac-usage/Inbox/settings.json"),
        settings,
    );
    own_folder.write(&own_folder.target(), "# Mine\n");
    let written = own_folder.run(None);
    assert_eq!(written.code, 0, "{written}");
    assert!(own_folder.target_text().contains(RULES_BEGIN), "{written}");

    let beside_snapshot = installed_program("aac-rules-mail-snap-");
    let snapshot = beside_snapshot.box_dir.join("elsewhere/snapshot");
    std::fs::create_dir_all(&snapshot).expect("valid offline reader fixture");
    beside_snapshot.write(
        &beside_snapshot
            .box_dir
            .join("elsewhere/Inbox/settings.json"),
        settings,
    );
    beside_snapshot.write(&beside_snapshot.target(), "# Mine\n");
    let written = beside_snapshot.run(Some(&snapshot));
    assert_eq!(written.code, 0, "{written}");
    assert!(
        !beside_snapshot.target_text().contains(RULES_BEGIN),
        "{written}"
    );
    assert_eq!(beside_snapshot.target_text(), "# Mine\n");
}

#[cfg(unix)]
struct LaunchedShare {
    box_dir: std::path::PathBuf,
    home: std::path::PathBuf,
    share: std::path::PathBuf,
    bin: std::path::PathBuf,
}

#[cfg(unix)]
fn hand_over_to_a_file_no_test_ever_wrote(launcher: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(launcher)
        .expect("published launcher")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o755, "the published launcher can be run");
    let body = std::fs::read(launcher).expect("published launcher");
    std::fs::remove_file(launcher).expect("published launcher");
    aac_test_support::write_executable(launcher, body, mode).expect("published launcher");
}

#[cfg(unix)]
impl LaunchedShare {
    fn new(prefix: &str) -> LaunchedShare {
        let root = tempfile::Builder::new()
            .prefix(prefix)
            .tempdir()
            .expect("valid offline reader fixture")
            .keep();
        let box_dir = std::fs::canonicalize(&root).expect("valid offline reader fixture");
        let share = box_dir.join("aac-usage");
        let bin = box_dir.join("bin");
        let home = box_dir.join("home");
        for folder in [&share, &bin, &home] {
            std::fs::create_dir_all(folder).expect("valid offline reader fixture");
        }
        let computers = box_dir.join("computers-source.json");
        std::fs::write(&computers, b"{}").expect("computer registry");
        aac_snapshot::client::sync_snapshot_client(
            &share,
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/agent-usage"),
            &computers,
        )
        .expect("native publication");
        hand_over_to_a_file_no_test_ever_wrote(&share.join("aac-usage-native"));
        std::fs::write(share.join("usage.json"), "{}\n").expect("snapshot");
        let reader = bin.join("tool/aac-usage");
        std::fs::create_dir_all(reader.parent().expect("parent"))
            .expect("valid offline reader fixture");
        let program = std::fs::read(env!("CARGO_BIN_EXE_aac-usage")).expect("installed writer");
        aac_test_support::write_executable(&reader, program, 0o755).expect("installed writer");
        aac_test_support::write_executable(
            bin.join("ai-account-center"),
            "#!/bin/sh\n[ \"$1\" = usage ] || exit 23\nshift\nexec \"$AAC_READER_BIN\" \"$@\"\n",
            0o755,
        )
        .expect("native command double");
        LaunchedShare {
            box_dir,
            home,
            share,
            bin,
        }
    }

    fn write(&self, path: &std::path::Path, data: &str) {
        std::fs::create_dir_all(path.parent().expect("parent"))
            .expect("valid offline reader fixture");
        std::fs::write(path, data).expect("valid offline reader fixture");
    }

    fn target(&self) -> std::path::PathBuf {
        self.home.join(".claude/CLAUDE.md")
    }

    fn target_text(&self) -> String {
        std::fs::read_to_string(self.target()).expect("rules file")
    }

    fn run(&self, args: &[&str], env: &[(&str, &std::path::Path)]) -> RunOutput {
        let mut command = std::process::Command::new(self.share.join("aac-usage-native"));
        self.prepare(&mut command, args, env);
        finish(command)
    }

    fn python(&self, args: &[&str], env: &[(&str, &std::path::Path)]) -> RunOutput {
        let mut command = std::process::Command::new("python3");
        command.arg("-I").arg(self.share.join("aac-usage"));
        self.prepare(&mut command, args, env);
        finish(command)
    }

    fn prepare(
        &self,
        command: &mut std::process::Command,
        args: &[&str],
        env: &[(&str, &std::path::Path)],
    ) {
        command
            .args(args)
            .env("PATH", format!("{}:/usr/bin:/bin", self.bin.display()))
            .env("AAC_READER_BIN", self.bin.join("tool/aac-usage"))
            .env("HOME", &self.home)
            .env("USERPROFILE", &self.home)
            .env("T3SP_CONFIG_HOME", self.box_dir.join("config"))
            .env_remove("AAC_USAGE_DIR")
            .env_remove("XDG_CONFIG_HOME");
        for (key, value) in env {
            command.env(key, value);
        }
    }
}

#[cfg(unix)]
fn finish(mut command: std::process::Command) -> RunOutput {
    let output = command.output().expect("published launcher runs");
    RunOutput {
        stdout: String::from_utf8_lossy(&output.stdout).to_string(),
        stderr: String::from_utf8_lossy(&output.stderr).to_string(),
        code: output.status.code().unwrap_or(-1),
    }
}

#[cfg(windows)]
struct LaunchedShare {
    box_dir: std::path::PathBuf,
    home: std::path::PathBuf,
    share: std::path::PathBuf,
    bin: std::path::PathBuf,
}

#[cfg(windows)]
impl LaunchedShare {
    fn new(prefix: &str) -> LaunchedShare {
        let root = tempfile::Builder::new()
            .prefix(prefix)
            .tempdir()
            .expect("valid offline reader fixture")
            .keep();
        let box_dir = root;
        let share = box_dir.join("aac-usage");
        let bin = box_dir.join("bin");
        let home = box_dir.join("home");
        for folder in [&share, &bin, &home] {
            std::fs::create_dir_all(folder).expect("valid offline reader fixture");
        }
        let computers = box_dir.join("computers-source.json");
        std::fs::write(&computers, b"{}").expect("computer registry");
        aac_snapshot::client::sync_snapshot_client(
            &share,
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/agent-usage"),
            &computers,
        )
        .expect("native publication");
        std::fs::write(share.join("usage.json"), "{}\n").expect("snapshot");
        let reader = bin.join("tool/aac-usage.exe");
        std::fs::create_dir_all(reader.parent().expect("parent"))
            .expect("valid offline reader fixture");
        let staging = reader.with_extension("installing");
        std::fs::copy(env!("CARGO_BIN_EXE_aac-usage"), &staging).expect("installed writer");
        std::fs::rename(&staging, &reader).expect("installed writer");
        std::fs::write(
            bin.join("ai-account-center.cmd"),
            "@echo off\r\nif not \"%~1\"==\"usage\" exit /b 23\r\nshift\r\nset \"rest=\"\r\n:args\r\nif \"%~1\"==\"\" goto run\r\nset \"rest=%rest% \"%~1\"\"\r\nshift\r\ngoto args\r\n:run\r\n\"%AAC_READER_BIN%\" %rest%\r\n",
        )
        .expect("native command double");
        LaunchedShare {
            box_dir,
            home,
            share,
            bin,
        }
    }

    fn write(&self, path: &std::path::Path, data: &str) {
        std::fs::create_dir_all(path.parent().expect("parent"))
            .expect("valid offline reader fixture");
        std::fs::write(path, data).expect("valid offline reader fixture");
    }

    fn target(&self) -> std::path::PathBuf {
        self.home.join(".claude/CLAUDE.md")
    }

    fn target_text(&self) -> String {
        std::fs::read_to_string(self.target()).expect("rules file")
    }

    fn run(&self, args: &[&str], env: &[(&str, &std::path::Path)]) -> RunOutput {
        let mut command = std::process::Command::new("cmd");
        command
            .arg("/c")
            .arg(self.share.join("aac-usage-native.cmd"))
            .args(args);
        self.prepare(&mut command, env);
        finish(command)
    }

    fn python(&self, args: &[&str], env: &[(&str, &std::path::Path)]) -> RunOutput {
        let mut command = std::process::Command::new("python");
        command
            .arg("-I")
            .arg(self.share.join("aac-usage"))
            .args(args);
        self.prepare(&mut command, env);
        finish(command)
    }

    fn prepare(&self, command: &mut std::process::Command, env: &[(&str, &std::path::Path)]) {
        let system = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
        command
            .env(
                "PATH",
                format!("{};{system}\\system32;{system}", self.bin.display()),
            )
            .env("AAC_READER_BIN", self.bin.join("tool/aac-usage.exe"))
            .env("USERPROFILE", &self.home)
            .env("HOME", &self.home)
            .env("T3SP_CONFIG_HOME", self.box_dir.join("config"))
            .env_remove("AAC_USAGE_DIR")
            .env_remove("XDG_CONFIG_HOME");
        for (key, value) in env {
            command.env(key, value);
        }
    }
}

#[cfg(windows)]
fn finish(mut command: std::process::Command) -> RunOutput {
    let output = command.output().expect("published launcher runs");
    RunOutput {
        stdout: String::from_utf8_lossy(&output.stdout).to_string(),
        stderr: String::from_utf8_lossy(&output.stderr).to_string(),
        code: output.status.code().unwrap_or(-1),
    }
}

#[cfg(any(unix, windows))]
fn lists_the_file(output: &RunOutput, path: &str) -> bool {
    output
        .stdout
        .lines()
        .map(|line| line.replace('\\', "/"))
        .any(|line| line.contains("(listed in skip_files)") && line.contains(path))
}

#[cfg(any(unix, windows))]
#[test]
fn install_rules_reads_the_mail_folder_beside_the_folder_in_use() {
    let args = ["install-rules"];
    let skips_target = "{\"skip_files\": [\"~/.claude/CLAUDE.md\"]}";

    for portable in [false, true] {
        let case = LaunchedShare::new("aac-rules-mail-share-");
        case.write(&case.target(), "# Mine\n");
        case.write(&case.box_dir.join("Inbox/settings.json"), skips_target);
        let output = if portable {
            case.python(&args, &[])
        } else {
            case.run(&args, &[])
        };
        assert_eq!(output.code, 0, "{output}");
        assert!(lists_the_file(&output, ".claude/CLAUDE.md"), "{output}");
        assert_eq!(case.target_text(), "# Mine\n");
    }

    for portable in [false, true] {
        let case = LaunchedShare::new("aac-rules-mail-neighbour-");
        case.write(&case.target(), "# Mine\n");
        case.write(&case.home.join(".codex/AGENTS.md"), "# Theirs\n");
        case.write(
            &case.box_dir.join("Inbox/settings.json"),
            "{\"skip_files\": [\"~/.codex/AGENTS.md\"]}",
        );
        let output = if portable {
            case.python(&args, &[])
        } else {
            case.run(&args, &[])
        };
        assert_eq!(output.code, 0, "{output}");
        assert!(case.target_text().contains(RULES_BEGIN), "{output}");
        assert!(lists_the_file(&output, ".codex/AGENTS.md"), "{output}");
        assert_eq!(
            std::fs::read_to_string(case.home.join(".codex/AGENTS.md")).expect("other rules"),
            "# Theirs\n"
        );
    }

    for portable in [false, true] {
        let case = LaunchedShare::new("aac-rules-mail-configured-");
        case.write(&case.target(), "# Mine\n");
        let other = case.box_dir.join("other/aac-usage");
        case.write(&other.join("usage.json"), "{}\n");
        case.write(
            &case.box_dir.join("other/Inbox/settings.json"),
            skips_target,
        );
        let env = [("AAC_USAGE_DIR", other.as_path())];
        if portable {
            let output = case.python(&args, &env);
            assert_eq!(output.code, 0, "{output}");
            assert!(case.target_text().contains(RULES_BEGIN), "{output}");
            assert!(!lists_the_file(&output, ".claude/CLAUDE.md"), "{output}");
        } else {
            let output = case.run(&args, &env);
            assert_eq!(output.code, 0, "{output}");
            assert!(lists_the_file(&output, ".claude/CLAUDE.md"), "{output}");
            assert_eq!(case.target_text(), "# Mine\n");
        }
    }

    for portable in [false, true] {
        let case = LaunchedShare::new("aac-rules-mail-inside-");
        case.write(&case.target(), "# Mine\n");
        let other = case.box_dir.join("other/aac-usage");
        case.write(&other.join("usage.json"), "{}\n");
        case.write(&other.join("Inbox/settings.json"), skips_target);
        let env = [("AAC_USAGE_DIR", other.as_path())];
        let output = if portable {
            case.python(&args, &env)
        } else {
            case.run(&args, &env)
        };
        assert_eq!(output.code, 0, "{output}");
        assert!(case.target_text().contains(RULES_BEGIN), "{output}");
        assert!(!lists_the_file(&output, ".claude/CLAUDE.md"), "{output}");
    }

    for portable in [false, true] {
        let case = LaunchedShare::new("aac-rules-mail-unlisted-");
        case.write(&case.target(), "# Mine\n");
        let other = case.box_dir.join("second");
        case.write(&other.join("usage.json"), "{}\n");
        let env = [("AAC_USAGE_DIR", other.as_path())];
        let output = if portable {
            case.python(&args, &env)
        } else {
            case.run(&args, &env)
        };
        assert_eq!(output.code, 0, "{output}");
        assert!(case.target_text().contains(RULES_BEGIN), "{output}");
        assert!(!lists_the_file(&output, ".claude/CLAUDE.md"), "{output}");
    }
}

#[cfg(windows)]
#[test]
fn the_windows_launcher_passes_its_own_folder_with_a_dot() {
    let case = LaunchedShare::new("aac-rules-mail-dotted-");
    let dotted = format!("{}\\.", case.share.display());
    let args = ["rules", "--dir", dotted.as_str()];
    let native = case.run(&args, &[]);
    let portable = case.python(&args, &[]);
    assert_eq!(native.code, 0, "{native}");
    assert_eq!(portable.code, 0, "{portable}");
    assert_eq!(native.stdout, portable.stdout);
    assert!(
        native
            .stdout
            .contains(&format!("{}\\aac-usage", case.share.display())),
        "{native}"
    );
}

#[cfg(unix)]
#[test]
fn an_empty_directory_argument_counts_as_none_for_both_writers() {
    let case = installed_program("aac-rules-empty-dir-");
    case.write(&case.box_dir.join("aac-usage/usage.json"), "{}\n");
    let empty = vec!["rules".to_string(), "--dir".to_string(), String::new()];
    let unset = vec!["rules".to_string()];
    for portable in [false, true] {
        let from_empty = case.output(&empty, portable);
        let from_unset = case.output(&unset, portable);
        assert_eq!(from_empty.code, 0, "{from_empty}");
        assert_eq!(from_empty.stdout, from_unset.stdout, "{from_empty}");
        assert!(from_empty.stderr.is_empty(), "{from_empty}");
        assert!(
            from_empty
                .stdout
                .contains(&format!("{}/aac-usage/aac-usage'", case.box_dir.display())),
            "{from_empty}"
        );
    }
    let native = case.output(&empty, false);
    let portable = case.output(&empty, true);
    assert_eq!(native.stdout, portable.stdout, "{native}{portable}");

    let view = vec!["--dir".to_string(), String::new()];
    let native_view = case.output(&view, false);
    let portable_view = case.output(&view, true);
    assert_eq!(native_view.code, 0, "{native_view}");
    assert_eq!(portable_view.code, 0, "{portable_view}");
    let usage_file = format!("{}/usage.json", case.box_dir.join("aac-usage").display());
    assert!(native_view.stdout.contains(&usage_file), "{native_view}");
    assert!(
        portable_view.stdout.contains(&usage_file),
        "{portable_view}"
    );
}

#[cfg(unix)]
#[test]
fn both_writers_name_a_lone_dot_folder_as_a_dot() {
    let case = installed_program("aac-rules-dot-folder-");
    let in_place = vec!["signins".to_string(), "--dir".to_string(), ".".to_string()];
    let native = case.output_with(&in_place, false, Some(&case.box_dir), &[]);
    let portable = case.output_with(&in_place, true, Some(&case.box_dir), &[]);
    assert_eq!(native.code, 1, "{native}");
    assert_eq!(portable.code, 1, "{portable}");
    assert!(native.stderr.contains("publishes into ."), "{native}");
    assert_eq!(native.stderr, portable.stderr, "{native}{portable}");

    let under = case.box_dir.join("x");
    std::fs::create_dir_all(&under).expect("valid offline reader fixture");
    let plain = vec![
        "signins".to_string(),
        "--dir".to_string(),
        "./x".to_string(),
    ];
    let native = case.output_with(&plain, false, Some(&case.box_dir), &[]);
    let portable = case.output_with(&plain, true, Some(&case.box_dir), &[]);
    assert_eq!(native.code, 1, "{native}");
    assert_eq!(portable.code, 1, "{portable}");
    assert!(native.stderr.contains("publishes into x."), "{native}");
    assert_eq!(native.stderr, portable.stderr, "{native}{portable}");
}

#[cfg(unix)]
#[test]
fn both_writers_name_the_folder_in_use_in_one_spelling() {
    let case = installed_program("aac-rules-dir-spelling-");
    let share = case.box_dir.join("share/aac-usage");
    case.write(&share.join("usage.json"), "{}\n");
    let linked = case.box_dir.join("link");
    std::os::unix::fs::symlink(&share, &linked).expect("valid offline reader fixture");
    let dir = |text: String| vec!["rules".to_string(), "--dir".to_string(), text];
    let cases = vec![
        (
            dir("./share//aac-usage/".to_string()),
            Some(case.box_dir.clone()),
            Vec::new(),
            "python3 'share/aac-usage/aac-usage'".to_string(),
        ),
        (
            dir(".".to_string()),
            Some(share.clone()),
            Vec::new(),
            "python3 'aac-usage'".to_string(),
        ),
        (
            dir("//tmp/aac-rules-spelling".to_string()),
            None,
            Vec::new(),
            "python3 '//tmp/aac-rules-spelling/aac-usage'".to_string(),
        ),
        (
            dir(linked.display().to_string()),
            None,
            Vec::new(),
            format!("python3 '{}/aac-usage'", linked.display()),
        ),
        (
            vec!["rules".to_string()],
            Some(case.box_dir.clone()),
            vec![(
                "AAC_USAGE_DIR",
                std::ffi::OsString::from("./share//aac-usage/"),
            )],
            "python3 'share/aac-usage/aac-usage'".to_string(),
        ),
    ];
    for (args, cwd, env, expected) in cases {
        let native = case.output_with(&args, false, cwd.as_deref(), &env);
        let portable = case.output_with(&args, true, cwd.as_deref(), &env);
        assert_eq!(native.code, 0, "{args:?} {native}");
        assert_eq!(portable.code, 0, "{args:?} {portable}");
        assert_eq!(native.stdout, portable.stdout, "{args:?}");
        assert!(native.stdout.contains(&expected), "{args:?}: {native}");
    }
}

#[cfg(unix)]
#[test]
fn skip_files_names_another_users_home_and_windows_whole_paths() {
    let install = vec!["install-rules".to_string()];
    for portable in [false, true] {
        let case = installed_program("aac-rules-skip-name-");
        case.write(
            &case.box_dir.join("config/machine.json"),
            &serde_json::json!({"skip_files": ["~root/CLAUDE.md"]}).to_string(),
        );
        case.write(&case.target(), "# Mine\n");
        let output = case.output(&install, portable);
        assert_eq!(output.code, 0, "{output}");
        assert!(case.target_text().contains(RULES_BEGIN), "{output}");
    }
    for name in ["\\\\server", "1:\\x"] {
        let case = installed_program("aac-rules-skip-name-");
        case.write(
            &case.box_dir.join("config/machine.json"),
            &serde_json::json!({"skip_files": [name]}).to_string(),
        );
        case.write(&case.target(), "# Mine\n");
        let output = case.output(&install, false);
        assert_eq!(output.code, 0, "{name}: {output}");
        assert!(case.target_text().contains(RULES_BEGIN), "{name}: {output}");
    }
    for portable in [false, true] {
        let case = installed_program("aac-rules-skip-unknown-");
        case.write(
            &case.box_dir.join("config/machine.json"),
            &serde_json::json!({"skip_files": ["~no-such-person-here/CLAUDE.md"]}).to_string(),
        );
        case.write(&case.target(), "# Mine\n");
        let output = case.output(&install, portable);
        assert_eq!(output.code, 1, "{output}");
        assert!(output.stderr.contains("no-such-person-here"), "{output}");
        assert_eq!(case.target_text(), "# Mine\n");
    }
}

#[cfg(unix)]
#[test]
fn both_writers_report_a_home_folder_that_is_not_there() {
    let case = installed_program("aac-rules-missing-home-");
    std::fs::remove_dir_all(&case.home).expect("valid offline reader fixture");
    let args = vec!["install-rules".to_string()];
    let line = format!(
        "aac-usage: the home folder is not there: {}",
        case.home.display()
    );
    let mut reported = Vec::new();
    for portable in [false, true] {
        let output = case.output(&args, portable);
        assert_eq!(output.code, 1, "{output}");
        assert!(output.stdout.is_empty(), "{output}");
        assert_eq!(output.stderr, format!("{line}\n"), "{output}");
        reported.push(output.stderr);
    }
    assert_eq!(reported[0], reported[1]);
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
        aac_test_support::write_executable(&script, program, 0o755).expect("valid script fixture");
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
    assert_eq!(plain_portable_command, plain_native_command);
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
    let native_bash = code_span_after(&native_text, "from Git Bash: ");
    assert!(
        native_command.contains("O\u{2019}\u{2019}Brien"),
        "{native_text}"
    );
    assert!(native_bash.contains("O\u{2019}Brien"), "{native_text}");
    assert!(powershell(&native_command).contains("rules-command-ok"));
    assert!(git_bash(&native_bash).contains("rules-command-ok"));
    let portable_powershell = code_span_after(&portable_text, "Run it here as ");
    let portable_bash = code_span_after(&portable_text, "from Git Bash: ");
    assert!(
        portable_powershell.contains("O\u{2019}\u{2019}Brien"),
        "{portable_text}"
    );
    assert!(portable_bash.contains("O\u{2019}Brien"), "{portable_text}");
    assert!(powershell(&portable_powershell).contains("rules-command-ok"));
    assert!(git_bash(&portable_bash).contains("rules-command-ok"));
    let native_rest = native_text
        .replacen(&native_command, "", 1)
        .replacen(&native_bash, "", 1);
    assert!(native_rest.is_ascii(), "{native_text}");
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

#[cfg(unix)]
#[test]
fn rootless_python_link_walk_checks_linked_folder_above_missing_middle() {
    let root = tempfile::Builder::new()
        .prefix("aac-ar43-rootless-")
        .tempdir()
        .expect("valid offline reader fixture");
    let elsewhere = root.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).expect("valid offline reader fixture");
    let linked = root.path().join("linked");
    std::os::unix::fs::symlink(&elsewhere, &linked).expect("valid offline reader fixture");
    let reader = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/agent-usage/aac-usage");
    let script = "import importlib.util,importlib.machinery,sys\nloader=importlib.machinery.SourceFileLoader('aac_usage',sys.argv[1])\nspec=importlib.util.spec_from_loader('aac_usage',loader)\nmod=importlib.util.module_from_spec(spec)\nspec.loader.exec_module(mod)\nprint('|'.join(str(path) for path in mod._link_walk(mod.Path(sys.argv[2]), None)))\n";
    let output = std::process::Command::new("python3")
        .arg("-I")
        .arg("-c")
        .arg(script)
        .arg(&reader)
        .arg(linked.join("missing/rules.md"))
        .env_remove("AAC_USAGE_DIR")
        .output()
        .expect("python3 runs the portable reader");
    let walked = String::from_utf8_lossy(&output.stdout).to_string();
    assert!(output.status.success(), "{walked}");
    assert!(walked.contains(&linked.display().to_string()), "{walked}");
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
            .starts_with(SECTIONS_OPEN)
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
            .starts_with(SECTIONS_OPEN)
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
        &aac_snapshot::reader::run(&opts, now)
            .expect("valid offline reader fixture")
            .text,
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
        &aac_snapshot::reader::run(&opts, now)
            .expect("valid offline reader fixture")
            .text,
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

#[cfg(windows)]
#[test]
fn skip_files_another_users_home_asks_python_and_the_writer_the_same_question() {
    let root = tempfile::Builder::new()
        .prefix("aac-rules-skip-home-")
        .tempdir()
        .expect("valid offline reader fixture");
    let base = std::fs::canonicalize(root.path()).expect("valid offline reader fixture");
    let home = base.join("Users").join("lexx");
    let sibling = base.join("Users").join("lexxm");
    std::fs::create_dir_all(home.join(".claude")).expect("valid offline reader fixture");
    std::fs::create_dir_all(&sibling).expect("valid offline reader fixture");
    std::fs::write(home.join(".claude/CLAUDE.md"), "# Mine\n")
        .expect("valid offline reader fixture");
    std::fs::write(sibling.join("CLAUDE.md"), "# Theirs\n").expect("valid offline reader fixture");
    let config = base.join("config");
    std::fs::create_dir_all(&config).expect("valid offline reader fixture");
    let name = "~lexxm/.claude/CLAUDE.md";
    std::fs::write(
        config.join("machine.json"),
        serde_json::json!({"skip_files": [name]}).to_string(),
    )
    .expect("valid offline reader fixture");
    let exe = std::path::Path::new(env!("CARGO_BIN_EXE_aac-usage"));
    let prepare = |command: &mut std::process::Command, user: &str| {
        command
            .env("HOME", &home)
            .env("USERPROFILE", &home)
            .env("USERNAME", user)
            .env("HOMEDRIVE", "")
            .env("HOMEPATH", &home)
            .env("T3SP_CONFIG_HOME", &config)
            .env_remove("AAC_USAGE_DIR")
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("APPDATA");
    };
    let python_answer = |user: &str| {
        let mut command = std::process::Command::new("python");
        prepare(&mut command, user);
        let output = command
            .args([
                "-I",
                "-c",
                "import pathlib, sys; print(pathlib.Path(sys.argv[1]).expanduser())",
                name,
            ])
            .output()
            .expect("python runs");
        (
            output.status.success(),
            String::from_utf8_lossy(&output.stdout).trim().to_string(),
            String::from_utf8_lossy(&output.stderr).to_string(),
        )
    };
    let writer = |user: &str| {
        let mut command = std::process::Command::new(exe);
        prepare(&mut command, user);
        let output = command
            .arg("install-rules")
            .output()
            .expect("native writer runs");
        (
            output.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&output.stdout).to_string(),
            String::from_utf8_lossy(&output.stderr).to_string(),
        )
    };
    let sibling_file = sibling.join(".claude").join("CLAUDE.md");
    let (python_ok, python_text, python_error) = python_answer("lexx");
    assert!(python_ok, "python failed: {python_error}");
    assert_eq!(python_text, sibling_file.display().to_string());
    let (code, stdout, stderr) = writer("lexx");
    assert_eq!(code, 0, "{stdout}{stderr}");
    let written = std::fs::read_to_string(home.join(".claude/CLAUDE.md"))
        .expect("valid offline reader fixture");
    assert!(written.contains(RULES_BEGIN), "{stdout}{stderr}");
    let (refused_code, _, refused_stderr) = writer("runneradmin");
    let (python_ok, _, python_error) = python_answer("runneradmin");
    assert_eq!(refused_code, 1, "{refused_stderr}");
    assert!(refused_stderr.contains("Could not determine home directory."));
    assert!(!python_ok, "{python_error}");
    assert!(python_error.contains("Could not determine home directory."));
}
