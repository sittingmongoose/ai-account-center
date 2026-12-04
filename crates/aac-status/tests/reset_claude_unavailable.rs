#![cfg(unix)]
#![allow(clippy::unwrap_used)]
use aac_status::reset::Store;
use aac_status::reset_claude_source::{CapturedIdentity, HelperCommand, ReadFailure, read, read_target};
use serde_json::json;
use std::{os::unix::fs::PermissionsExt, path::PathBuf};

struct Fixture {
    _dir: tempfile::TempDir,
    db: PathBuf,
    mode: PathBuf,
    command: HelperCommand,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let mode = dir.path().join("mode");
        std::fs::write(&mode, "unavailable").unwrap();
        let script = dir.path().join("fake-helper");
        std::fs::write(
            &script,
            format!(
                r##"#!/usr/bin/python3
import json,sys
payload=json.loads(sys.stdin.buffer.read().decode('utf-8'))
req=payload['request']
mode=open({mode:?}).read().strip()
if req.get('action')=='capture':
 if mode=='capture-unavailable':
  print(json.dumps({{'unavailable':True}}))
 else:
  print(json.dumps({{'account':'fixture-account','organization':'fixture-organization','savedLoginBinding':'a'*64,'observedAtMs':1700000000000}}))
else:
 if mode=='unavailable':
  print(json.dumps({{'unavailable':True}}))
 elif mode=='ambiguous':
  print(json.dumps({{'unavailable':True,'outcome':'ambiguous'}}))
 else:
  print(json.dumps({{'savedLoginBinding':'b'*64,'identity':{{'provider':'claude','account':'fixture-account','organization':'fixture-organization','profile':'fixture-profile','host':'mac:fixture'}}}}))
"##,
                mode = mode.to_string_lossy(),
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        let command = HelperCommand {
            executable: script.to_string_lossy().into_owned(),
            args: vec![],
            payload: json!({"request":{"profile":"fixture-profile","host":"mac:fixture","expectedEmail":"fixture@example.test"}}),
        };
        Self {
            db: dir.path().join("claims.sqlite"),
            _dir: dir,
            mode,
            command,
        }
    }
}

#[test]
fn unavailable_after_capture_is_stale_inventory() {
    for mode in ["unavailable", "ambiguous"] {
        let fixture = Fixture::new();
        std::fs::write(&fixture.mode, mode).unwrap();
        assert_eq!(
            read(&fixture.db, "claude:fixture", &fixture.command),
            Err("stale-inventory"),
            "mode {mode}"
        );
    }
}

#[test]
fn unavailable_during_capture_is_credential_host_unavailable() {
    let fixture = Fixture::new();
    std::fs::write(&fixture.mode, "capture-unavailable").unwrap();
    assert_eq!(
        read(&fixture.db, "claude:fixture", &fixture.command),
        Err("credential-host-unavailable")
    );
}

#[test]
fn a_successful_envelope_still_faces_the_binding_comparison() {
    let fixture = Fixture::new();
    std::fs::write(&fixture.mode, "mismatch").unwrap();
    assert_eq!(
        read(&fixture.db, "claude:fixture", &fixture.command),
        Err("stale-inventory")
    );
}

#[test]
fn fallback_read_requires_matching_account_and_organization() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let db = dir.path().join("claims.sqlite");
    let log = dir.path().join("calls.log");
    let cfg = dir.path().join("cfg.json");
    let script = dir.path().join("fake-helper");
    std::fs::write(
        &script,
        format!(
            r##"#!/usr/bin/python3
import json,sys
from pathlib import Path
payload=json.loads(sys.stdin.buffer.read().decode('utf-8'))
req=payload['request']
action=req.get('action')
with Path({log:?}).open('a',encoding='utf-8') as f:
 f.write(f"{{req.get('host')}}:{{action}}\n")
c=json.loads(Path({cfg:?}).read_text(encoding='utf-8'))
if action=='capture':
 print(json.dumps({{'account':c['account'],'organization':c['org'],'savedLoginBinding':c['binding'],'observedAtMs':1700000000000}}))
elif c.get('failRead'):
 sys.exit(1)
else:
 print(json.dumps({{'identity':{{'provider':'claude','account':c['account'],'organization':c['org'],'profile':'fixture-profile','host':req['host']}},'observedAtMs':1700000000000,'savedLoginBinding':c['binding'],'raw':{{'eligible':True,'grants':[{{'id':'g1','resets_left':2,'resets_total':2,'paused':False,'usable_now':True,'clears':['five_hour']}}]}},'expiries':[None],'windows':{{'five_hour':50}},'sourceBinding':'c'*64,'accountLabel':'fixture@example.test'}}))
"##,
            log = log.to_string_lossy(),
            cfg = cfg.to_string_lossy(),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    let cmd = |host: &str| HelperCommand {
        executable: script.to_string_lossy().into_owned(),
        args: vec![],
        payload: json!({"request":{"profile":"fixture-profile","host":host,"expectedEmail":"fixture@example.test"}}),
    };

    std::fs::write(
        &cfg,
        json!({"account":"acct-a","org":"org-w","binding":"a".repeat(64),"failRead":true}).to_string(),
    )
    .unwrap();
    let first_err = read_target(&db, "claude:fixture", &cmd("windows:fixture-win"), false, None).unwrap_err();
    assert_eq!(
        first_err,
        ReadFailure {
            code: "credential-host-unavailable",
            captured: Some(CapturedIdentity {
                account: "acct-a".into(),
                organization: "org-w".into(),
            }),
        }
    );
    let expected = first_err.captured.as_ref();
    let baseline_key = Store::open(&db)
        .unwrap()
        .pending("claude:fixture", 1700000000000)
        .unwrap()["canonicalAccountKey"]
        .clone();

    for (acct, org, pass_expected) in [
        ("acct-a", "org-m", true),
        ("acct-a", "org-m", false),
        ("acct-b", "org-w", true),
        ("acct-b", "org-w", false),
    ] {
        let _ = std::fs::remove_file(&log);
        std::fs::write(
            &cfg,
            json!({"account":acct,"org":org,"binding":"b".repeat(64),"failRead":false}).to_string(),
        )
        .unwrap();
        let err = read_target(
            &db,
            "claude:fixture",
            &cmd("mac:fixture-mac"),
            true,
            if pass_expected { expected } else { None },
        )
        .unwrap_err();
        assert_eq!(
            err,
            ReadFailure {
                code: "stale-inventory",
                captured: None,
            },
            "({acct}, {org}, pass_expected={pass_expected})"
        );
        let calls = std::fs::read_to_string(&log).unwrap();
        assert_eq!(calls, "mac:fixture-mac:capture\n");
        let after_key = Store::open(&db)
            .unwrap()
            .pending("claude:fixture", 1700000000000)
            .unwrap()["canonicalAccountKey"]
            .clone();
        assert_eq!(after_key, baseline_key);
    }

    let _ = std::fs::remove_file(&log);
    std::fs::write(
        &cfg,
        json!({"account":"acct-a","org":"org-w","binding":"b".repeat(64),"failRead":false}).to_string(),
    )
    .unwrap();
    let snap = read_target(&db, "claude:fixture", &cmd("mac:fixture-mac"), true, expected).unwrap();
    assert_eq!(snap["identity"]["host"], "mac:fixture-mac");
    assert_eq!(snap["identity"]["account"], "acct-a");
    assert_eq!(snap["identity"]["organization"], "org-w");
    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        "mac:fixture-mac:capture\nmac:fixture-mac:read\n"
    );
}

#[test]
fn ineligible_reasons_pass_through_and_unknown_reason_stays_stale_inventory() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let reason_file = dir.path().join("reason");
    let script = dir.path().join("fake-helper");
    std::fs::write(
        &script,
        format!(
            r##"#!/usr/bin/python3
import json,sys
payload=json.loads(sys.stdin.buffer.read().decode('utf-8'))
req=payload['request']
if req.get('action')=='capture':
 print(json.dumps({{'account':'fixture-account','organization':'fixture-organization','savedLoginBinding':'a'*64,'observedAtMs':1700000000000}}))
else:
 reason=open({reason_file:?}).read().strip()
 print(json.dumps({{'unavailable':True,'reason':reason}}))
"##,
            reason_file = reason_file.to_string_lossy(),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    let command = HelperCommand {
        executable: script.to_string_lossy().into_owned(),
        args: vec![],
        payload: json!({"request":{"profile":"fixture-profile","host":"mac:fixture","expectedEmail":"fixture@example.test"}}),
    };
    for (raw, expected) in [
        ("reset-ineligible-surface", "reset-ineligible-surface"),
        ("reset-ineligible-cli-version", "reset-ineligible-cli-version"),
        ("reset-ineligible-other", "reset-ineligible-other"),
        ("provider-secret-text", "stale-inventory"),
    ] {
        let db = dir.path().join(format!("claims-{raw}.sqlite"));
        std::fs::write(&reason_file, raw).unwrap();
        assert_eq!(
            read(&db, "claude:fixture", &command),
            Err(expected),
            "raw {raw}"
        );
    }
}
