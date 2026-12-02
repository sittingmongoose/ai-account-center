//! A Claude read that loses its credential host between capture and read (review finding 2):
//! the agent's plain `{"unavailable":true}` envelope is the unavailable-host outcome, never
//! `stale-inventory`. Successful envelopes keep the exact identity/binding comparison.
//! Offline only: a fake helper process, synthetic identities, no provider calls.
#![cfg(unix)]
#![allow(clippy::unwrap_used)]
use aac_status::reset_claude_source::{HelperCommand, read};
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
if req.get('action')=='capture':
 print(json.dumps({{'account':'fixture-account','organization':'fixture-organization','savedLoginBinding':'a'*64,'observedAtMs':1700000000000}}))
else:
 mode=open({mode:?}).read().strip()
 if mode=='unavailable':
  print(json.dumps({{'unavailable':True}}))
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
fn unavailable_after_capture_is_the_unavailable_host_outcome() {
    let fixture = Fixture::new();
    std::fs::write(&fixture.mode, "unavailable").unwrap();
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
