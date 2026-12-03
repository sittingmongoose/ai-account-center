//! Offline snapshot reader parity checks.
use aac_snapshot::reader::{Options, filter_snapshot};
use serde_json::json;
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
/// Central Logins step 3: a profile left on a delivered static token is healthy in the share text —
/// with its account, its end and no renewer — while a profile the switch left with neither keeps
/// saying what really stopped it.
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
             "staticToken": "sha256:b5d781900a1859d1", "account": "jmtashjian", "renewedBy": "none"},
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
            "  claude | mac/party: static token for jmtashjian, ends 2027-11-29T00:00:00Z, renewed by: none needed."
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
