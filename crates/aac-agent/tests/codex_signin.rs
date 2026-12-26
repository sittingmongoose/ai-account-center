#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use aac_agent::signin_session::process::relay_argv;
use base64::Engine;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

const STAND_IN_CODEX: &str = r#"#!/bin/sh
printf '%s\n' "$*" > "$HOME/codex-arguments"
if [ -f "$HOME/codex-waits" ]; then
  echo "started $$"
  exec sleep 600
fi
if [ -f "$HOME/codex-is-refused" ]; then
  echo 'device code expired' >&2
  exit 1
fi
cat "$HOME/issued.json" > "$CODEX_HOME/auth.json"
"#;

const JOB: &str = "job_00000000000000aa";
const NEXT_JOB: &str = "job_00000000000000bb";

fn private(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

fn folder(path: &Path) {
    std::fs::create_dir_all(path).unwrap();
    private(path, 0o700);
}

fn file(path: &Path, text: &str) {
    folder(path.parent().unwrap());
    std::fs::write(path, text).unwrap();
    private(path, 0o600);
}

fn age(folder: &Path, minutes: u64) {
    let when = std::time::SystemTime::now() - std::time::Duration::from_secs(minutes * 60);
    for entry in std::fs::read_dir(folder).unwrap().flatten() {
        std::fs::File::open(entry.path())
            .unwrap()
            .set_modified(when)
            .unwrap();
    }
}

fn jwt(claims: &Value) -> String {
    let encode =
        |value: &Value| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(value.to_string());
    format!("{}.{}.c2ln", encode(&json!({"alg":"none"})), encode(claims))
}

fn login(who: &str, refresh: &str) -> String {
    let account = json!({
        "chatgpt_account_id": format!("account-{who}"),
        "chatgpt_user_id": format!("person-{who}"),
        "chatgpt_plan_type": "pro",
    });
    let claims = json!({
        "email": format!("{who}@example.test"),
        "sub": format!("subject-{who}"),
        "iss": "https://auth.example.test",
        "https://api.openai.com/auth": account,
    });
    json!({
        "auth_mode": "chatgpt",
        "tokens": {
            "id_token": jwt(&claims),
            "access_token": jwt(&claims),
            "refresh_token": refresh,
            "account_id": format!("account-{who}"),
        },
        "last_refresh": "2026-12-14T00:00:00Z",
    })
    .to_string()
}

fn login_still_good(who: &str) -> String {
    login_ended(who, "own", Some(4_102_444_800))
}

fn login_ended(who: &str, refresh: &str, ends: Option<i64>) -> String {
    let mut value: Value = serde_json::from_str(&login(who, refresh)).unwrap();
    if let Some(ends) = ends {
        let claims = json!({
            "email": format!("{who}@example.test"),
            "sub": format!("subject-{who}"),
            "iss": "https://auth.example.test",
            "exp": ends,
            "https://api.openai.com/auth": {
                "chatgpt_account_id": format!("account-{who}"),
                "chatgpt_user_id": format!("person-{who}"),
                "chatgpt_plan_type": "pro",
            },
        });
        value["tokens"]["access_token"] = json!(jwt(&claims));
    }
    value.to_string()
}

struct Computer {
    _scope: tempfile::TempDir,
    home: PathBuf,
}
impl Computer {
    fn new() -> Self {
        let scope = tempfile::tempdir().unwrap();
        let home = scope.path().canonicalize().unwrap().join("home");
        let bin = home.join(".local/bin");
        folder(&bin);
        aac_test_support::write_executable(bin.join("codex"), STAND_IN_CODEX, 0o755).unwrap();
        Self {
            _scope: scope,
            home,
        }
    }

    fn instance(&self, name: &str) -> PathBuf {
        self.home.join(".codex-t3").join(name)
    }

    fn sign_in_instance(&self, name: &str, text: &str) {
        file(&self.instance(name).join("auth.json"), text);
    }

    fn read_instance(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.instance(name).join("auth.json")).ok()
    }

    fn name_instances(&self, instances: &[(&str, &str)]) {
        let entries: serde_json::Map<String, Value> = instances
            .iter()
            .enumerate()
            .map(|(index, (name, label))| {
                folder(&self.instance(name));
                (
                    format!("codex_{index}"),
                    json!({"driver":"codex","displayName":label,
                        "config":{"homePath":self.instance(name)}}),
                )
            })
            .collect();
        file(
            &self.home.join(".t3/userdata/settings.json"),
            &json!({"providerInstances": entries}).to_string(),
        );
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command
            .env_clear()
            .env("HOME", &self.home)
            .env("PATH", "/usr/bin:/bin");
        command
    }

    fn default_login(&self) -> PathBuf {
        self.home.join(".codex/auth.json")
    }

    fn inventory(&self) -> Value {
        self.agent(
            "failover-inventory",
            json!({"version":1,"action":"inventory","provider":"codex",
                "homeDir":self.home,"ccsDir":self.home.join(".ccs")}),
        )
    }

    fn t3_settings(&self, named: &[(&str, &str)]) {
        for (shadow, _) in named {
            folder(&self.instance(shadow));
        }
        file(
            &self.home.join(".t3/userdata/settings.json"),
            &aac_test_support::t3_codex_settings(named),
        );
    }

    fn shadow_name(&self, sorts_before_the_shared_home: bool) -> String {
        aac_test_support::t3_shadow_name(&self.home, sorts_before_the_shared_home, |bytes| {
            aac_core::sha256_hex(bytes)
        })
    }

    fn settings(&self, entries: Value) {
        file(
            &self.home.join(".t3/userdata/settings.json"),
            &json!({"providerInstances": entries}).to_string(),
        );
    }

    fn offered(&self, who: &str) -> Vec<Value> {
        let answered = self.inventory();
        let identity = self.pin(who);
        answered["homes"]
            .as_array()
            .expect("the inventory answers every home of an instance")
            .iter()
            .filter(|home| {
                home["offers"]
                    .as_array()
                    .expect("a home says whom it offers itself to")
                    .iter()
                    .any(|offer| offer["identity"] == identity && offer["needsSignIn"] == true)
            })
            .cloned()
            .collect()
    }

    fn choose(&self, who: &str, key: &str) -> Value {
        self.agent(
            "codex-signin",
            json!({"action":"prepare","jobId":JOB,"identity":self.pin(who),
                "email":format!("{who}@example.test"),"homeKey":key}),
        )
    }

    fn sign_in_at(&self, who: &str, key: &str) -> String {
        let issued = login(who, "new");
        file(&self.home.join("issued.json"), &issued);
        let reply = self.choose(who, key);
        assert_eq!(reply["status"], "ok", "{reply}");
        let argv: Vec<String> = serde_json::from_value(reply["argv"].clone()).unwrap();
        assert!(self.run_cli(argv));
        let installed = self.agent(
            "codex-signin",
            json!({"action":"install","jobId":JOB,"identity":self.pin(who),
                "email":format!("{who}@example.test"),"homeKey":key}),
        );
        assert_eq!(installed["status"], "ok", "{installed}");
        issued
    }

    fn remember_the_refusal(&self, folder: &Path, ends: i64) {
        use std::os::unix::ffi::OsStrExt;
        let auth = folder.join("auth.json");
        let resolved = std::fs::canonicalize(&auth).unwrap_or(auth);
        let tag = aac_core::sha256_hex(resolved.as_os_str().as_bytes());
        file(
            &self
                .home
                .join(".ccs")
                .join(format!("codex-renew-{}.json", &tag[..32])),
            &json!({"version":1,"nextAttempt":0,"failures":0,"refusedEnd":ends,
                "refusedLogin":"2026-12-14T00:00:00Z"})
            .to_string(),
        );
    }

    fn read_default(&self) -> String {
        std::fs::read_to_string(self.default_login()).unwrap()
    }

    fn agent(&self, verb: &str, args: Value) -> Value {
        let request = json!({"protocol":1,"verb":verb,"id":"test","deadlineMs":30000,"args":args});
        let mut child = self
            .command(env!("CARGO_BIN_EXE_aac-agent"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        writeln!(child.stdin.take().unwrap(), "{request}").unwrap();
        let output = child.wait_with_output().unwrap();
        let last = String::from_utf8(output.stdout).unwrap();
        let event: Value = serde_json::from_str(last.lines().last().unwrap()).unwrap();
        assert_eq!(event["type"], "result", "{event}");
        event["value"].clone()
    }

    fn pin(&self, who: &str) -> String {
        let other = Computer::new();
        other.sign_in_instance("pinned", &login(who, "pinned"));
        other.inventory()["candidates"][0]["identity"]["key"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn step(&self, action: &str, who: &str, job: &str) -> Value {
        self.agent(
            "codex-signin",
            json!({"action":action,"jobId":job,"identity":self.pin(who),
                "email":format!("{who}@example.test")}),
        )
    }

    fn prepared(&self, who: &str, job: &str) -> Vec<String> {
        let reply = self.step("prepare", who, job);
        assert_eq!(reply["status"], "ok", "{reply}");
        serde_json::from_value(reply["argv"].clone()).unwrap()
    }

    fn start(&self, argv: Vec<String>) -> Child {
        let relayed = relay_argv(true, argv);
        self.command(&relayed[0])
            .args(&relayed[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap()
    }

    fn run_cli(&self, argv: Vec<String>) -> bool {
        let mut child = self.start(argv);
        let input = child.stdin.take();
        let status = child.wait_with_output().unwrap().status;
        drop(input);
        status.success()
    }

    fn staged_homes(&self) -> usize {
        std::fs::read_dir(self.home.join(".ccs/codex-signin"))
            .map(|entries| entries.count())
            .unwrap_or(0)
    }
}

#[test]
fn the_same_account_replaces_the_instance_login_and_leaves_nothing_staged() {
    let computer = Computer::new();
    computer.sign_in_instance("work", &login("work", "old"));
    computer.sign_in_instance("team", &login("team", "team"));
    let issued = login("work", "new");
    file(&computer.home.join("issued.json"), &issued);

    let argv = computer.prepared("work", JOB);
    assert_eq!(computer.staged_homes(), 1);
    assert!(computer.run_cli(argv));
    let arguments = std::fs::read_to_string(computer.home.join("codex-arguments")).unwrap();
    assert!(arguments.ends_with("login --device-auth\n"), "{arguments}");
    assert_eq!(
        computer.read_instance("work").unwrap(),
        login("work", "old")
    );

    let reply = computer.step("install", "work", JOB);
    assert_eq!(
        reply,
        json!({"status":"ok","email":"work@example.test","plan":"pro"})
    );
    assert_eq!(computer.read_instance("work").unwrap(), issued);
    assert_eq!(
        computer.read_instance("team").unwrap(),
        login("team", "team")
    );
    let saved = std::fs::metadata(computer.instance("work").join("auth.json")).unwrap();
    assert_eq!(saved.permissions().mode() & 0o777, 0o600);
    assert_eq!(computer.staged_homes(), 0);
}

#[test]
fn a_clean_up_that_fails_does_not_replace_the_installs_answer() {
    let computer = Computer::new();
    computer.sign_in_instance("work", &login("work", "old"));
    let issued = login("work", "new");
    file(&computer.home.join("issued.json"), &issued);
    assert!(computer.run_cli(computer.prepared("work", JOB)));
    let staged = std::fs::read_dir(computer.home.join(".ccs/codex-signin"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let kept = staged.join("kept");
    file(&kept.join("file"), "x");
    private(&kept, 0o500);

    let reply = computer.step("install", "work", JOB);

    private(&kept, 0o700);
    assert_eq!(reply["status"], "ok", "{reply}");
    assert_eq!(computer.read_instance("work").unwrap(), issued);
}

#[test]
fn another_account_is_refused_and_the_instance_stays_byte_for_byte() {
    let computer = Computer::new();
    computer.sign_in_instance("work", &login("work", "old"));
    file(&computer.home.join("issued.json"), &login("team", "new"));

    assert!(computer.run_cli(computer.prepared("work", JOB)));
    let reply = computer.step("install", "work", JOB);

    assert_eq!(
        reply,
        json!({"status":"refused","code":"identity_mismatch"})
    );
    assert_eq!(
        computer.read_instance("work").unwrap(),
        login("work", "old")
    );
    assert_eq!(computer.staged_homes(), 0);
}

#[test]
fn a_login_renewed_while_the_code_was_open_is_still_replaced() {
    let computer = Computer::new();
    computer.sign_in_instance("work", &login("work", "old"));
    let issued = login("work", "new");
    file(&computer.home.join("issued.json"), &issued);

    assert!(computer.run_cli(computer.prepared("work", JOB)));
    computer.sign_in_instance("work", &login("work", "renewed"));

    assert_eq!(computer.step("install", "work", JOB)["status"], "ok");
    assert_eq!(computer.read_instance("work").unwrap(), issued);
}

#[test]
fn saved_accounts_beside_the_login_are_kept() {
    let computer = Computer::new();
    let mut old: Value = serde_json::from_str(&login("work", "old")).unwrap();
    old["other_sessions"] = json!([{"label":"kept"}]);
    computer.sign_in_instance("work", &old.to_string());
    file(&computer.home.join("issued.json"), &login("work", "new"));

    assert!(computer.run_cli(computer.prepared("work", JOB)));
    assert_eq!(computer.step("install", "work", JOB)["status"], "ok");

    let saved: Value = serde_json::from_str(&computer.read_instance("work").unwrap()).unwrap();
    assert_eq!(saved["other_sessions"], old["other_sessions"]);
    assert_eq!(saved["tokens"]["refresh_token"], "new");
}

#[test]
fn a_cancel_ends_the_cli_and_removes_the_staged_home() {
    let computer = Computer::new();
    computer.sign_in_instance("work", &login("work", "old"));
    file(&computer.home.join("codex-waits"), "");

    let mut child = computer.start(computer.prepared("work", JOB));
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let pid = line.trim().strip_prefix("started ").unwrap().to_owned();
    assert_eq!(computer.staged_homes(), 1);
    drop(child.stdin.take());
    assert!(!child.wait().unwrap().success());

    assert!(
        !computer
            .command("/bin/sh")
            .args(["-c", "kill -0 \"$1\"", "sh", &pid])
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(computer.staged_homes(), 0);
    assert_eq!(
        computer.read_instance("work").unwrap(),
        login("work", "old")
    );
}

#[test]
fn an_expired_code_leaves_nothing_staged_and_changes_nothing() {
    let computer = Computer::new();
    computer.sign_in_instance("work", &login("work", "old"));
    file(&computer.home.join("codex-is-refused"), "");

    assert!(!computer.run_cli(computer.prepared("work", JOB)));
    assert_eq!(computer.staged_homes(), 0);
    assert_eq!(
        computer.step("install", "work", JOB),
        json!({"status":"refused","code":"unexpected_output"})
    );
    assert_eq!(
        computer.read_instance("work").unwrap(),
        login("work", "old")
    );
}

#[test]
fn a_login_nobody_installed_is_cleared_by_the_next_sign_in() {
    let computer = Computer::new();
    computer.sign_in_instance("work", &login("work", "old"));
    file(&computer.home.join("issued.json"), &login("work", "new"));
    assert!(computer.run_cli(computer.prepared("work", JOB)));
    assert_eq!(computer.staged_homes(), 1);

    computer.prepared("work", NEXT_JOB);
    assert_eq!(computer.staged_homes(), 1);
    assert_eq!(computer.step("discard", "work", NEXT_JOB)["status"], "ok");
    assert_eq!(computer.staged_homes(), 0);
    assert_eq!(
        computer.read_instance("work").unwrap(),
        login("work", "old")
    );
}

#[test]
fn a_staged_login_nobody_fetched_is_cleared_by_a_later_pass() {
    let computer = Computer::new();
    computer.sign_in_instance("work", &login("work", "old"));
    file(&computer.home.join("issued.json"), &login("work", "new"));
    assert!(computer.run_cli(computer.prepared("work", JOB)));
    assert_eq!(computer.staged_homes(), 1);
    age(&computer.home.join(".ccs/codex-signin"), 31);

    computer.inventory();

    assert_eq!(computer.staged_homes(), 0);
    assert_eq!(
        computer.read_instance("work").unwrap(),
        login("work", "old")
    );
}

#[test]
fn a_staged_login_of_a_session_at_its_last_minute_stays() {
    let computer = Computer::new();
    computer.sign_in_instance("work", &login("work", "old"));
    file(&computer.home.join("issued.json"), &login("work", "new"));
    assert!(computer.run_cli(computer.prepared("work", JOB)));
    age(&computer.home.join(".ccs/codex-signin"), 14);

    computer.inventory();

    assert_eq!(computer.staged_homes(), 1);
}

#[test]
fn a_linked_login_is_never_written_through() {
    let computer = Computer::new();
    let elsewhere = computer.home.join("elsewhere/auth.json");
    file(&elsewhere, &login("work", "old"));
    folder(&computer.instance("work"));
    std::os::unix::fs::symlink(&elsewhere, computer.instance("work").join("auth.json")).unwrap();
    file(&computer.home.join("issued.json"), &login("work", "new"));
    computer.name_instances(&[("work", "work@example.test")]);

    let prepared = computer.step("prepare", "work", JOB);

    assert_eq!(prepared["status"], "refused", "{prepared}");
    assert_eq!(
        std::fs::read_to_string(&elsewhere).unwrap(),
        login("work", "old")
    );
}

#[test]
fn a_signed_out_instance_named_for_the_account_takes_the_login() {
    let computer = Computer::new();
    computer.name_instances(&[
        ("first", "work@example.test"),
        ("second", "team@example.test"),
        ("third", "Spare"),
    ]);
    let issued = login("work", "new");
    file(&computer.home.join("issued.json"), &issued);

    assert!(computer.run_cli(computer.prepared("work", JOB)));
    assert_eq!(computer.step("install", "work", JOB)["status"], "ok");

    assert_eq!(computer.read_instance("first").unwrap(), issued);
    assert_eq!(computer.read_instance("second"), None);
    assert_eq!(computer.read_instance("third"), None);
}

#[test]
fn the_only_signed_out_instance_takes_the_login() {
    let computer = Computer::new();
    computer.sign_in_instance("team", &login("team", "team"));
    computer.name_instances(&[("team", "Team"), ("spare", "Spare")]);
    let issued = login("work", "new");
    file(&computer.home.join("issued.json"), &issued);

    assert!(computer.run_cli(computer.prepared("work", JOB)));
    assert_eq!(computer.step("install", "work", JOB)["status"], "ok");

    assert_eq!(computer.read_instance("spare").unwrap(), issued);
    assert_eq!(
        computer.read_instance("team").unwrap(),
        login("team", "team")
    );
}

#[test]
fn a_computer_where_the_instance_cannot_be_told_starts_nothing() {
    for instances in [
        vec![("first", "One"), ("second", "Two")],
        vec![("first", "team@example.test")],
        vec![],
    ] {
        let computer = Computer::new();
        computer.name_instances(&instances);

        assert_eq!(
            computer.step("prepare", "work", JOB),
            json!({"status":"refused","code":"instance_missing"}),
            "{instances:?}"
        );
        assert_eq!(computer.staged_homes(), 0);
    }
}

#[test]
fn a_damaged_login_elsewhere_does_not_stop_a_sign_in() {
    let computer = Computer::new();
    computer.sign_in_instance("work", &login("work", "old"));
    computer.sign_in_instance("other", "{\"tokens\":");
    let issued = login("work", "new");
    file(&computer.home.join("issued.json"), &issued);

    assert!(computer.run_cli(computer.prepared("work", JOB)));
    assert_eq!(computer.step("install", "work", JOB)["status"], "ok");

    assert_eq!(computer.read_instance("work").unwrap(), issued);
    assert_eq!(computer.read_instance("other").unwrap(), "{\"tokens\":");
}

#[test]
fn a_damaged_login_of_the_instance_named_for_the_account_is_replaced() {
    let computer = Computer::new();
    computer.sign_in_instance("first", "{\"tokens\":");
    computer.sign_in_instance("second", "not a login");
    computer.name_instances(&[
        ("first", "work@example.test"),
        ("second", "team@example.test"),
    ]);
    let issued = login("work", "new");
    file(&computer.home.join("issued.json"), &issued);

    assert!(computer.run_cli(computer.prepared("work", JOB)));
    assert_eq!(computer.step("install", "work", JOB)["status"], "ok");

    assert_eq!(computer.read_instance("first").unwrap(), issued);
    assert_eq!(computer.read_instance("second").unwrap(), "not a login");
}

#[test]
fn a_damaged_login_that_cannot_be_told_to_be_the_accounts_is_left_alone() {
    let computer = Computer::new();
    computer.sign_in_instance("work", "{\"tokens\":");
    computer.name_instances(&[("work", "Work laptop")]);

    assert_eq!(
        computer.step("prepare", "work", JOB),
        json!({"status":"refused","code":"instance_missing"})
    );
    assert_eq!(computer.read_instance("work").unwrap(), "{\"tokens\":");
    assert_eq!(computer.staged_homes(), 0);
}

#[test]
fn the_t3_instances_login_is_replaced_rather_than_the_computers_own() {
    let computer = Computer::new();
    file(&computer.default_login(), &login("work", "own"));
    let instance = computer.shadow_name(false);
    computer.sign_in_instance(&instance, &login("work", "instance"));
    let issued = login("work", "new");
    file(&computer.home.join("issued.json"), &issued);

    assert!(computer.run_cli(computer.prepared("work", JOB)));
    assert_eq!(computer.step("install", "work", JOB)["status"], "ok");

    assert_eq!(computer.read_instance(&instance).unwrap(), issued);
    assert_eq!(
        std::fs::read_to_string(computer.default_login()).unwrap(),
        login("work", "own")
    );
}

#[test]
fn a_signed_out_instance_named_for_the_account_comes_before_the_computers_own_login() {
    for (label, takes_the_login) in [("work@example.test", true), ("Spare", false)] {
        let computer = Computer::new();
        file(&computer.default_login(), &login("work", "own"));
        computer.name_instances(&[("work", label)]);
        let issued = login("work", "new");
        file(&computer.home.join("issued.json"), &issued);

        assert!(computer.run_cli(computer.prepared("work", JOB)));
        assert_eq!(computer.step("install", "work", JOB)["status"], "ok");

        assert_eq!(
            computer.read_instance("work"),
            takes_the_login.then(|| issued.clone()),
            "{label}"
        );
        assert_eq!(
            std::fs::read_to_string(computer.default_login()).unwrap() == issued,
            !takes_the_login,
            "{label}"
        );
    }
}

#[test]
fn a_signed_out_shadow_home_takes_the_login_and_the_shared_home_stays() {
    for (label, takes_the_login) in [("work@example.test", true), ("team@example.test", false)] {
        let computer = Computer::new();
        file(&computer.default_login(), &login("work", "own"));
        computer.t3_settings(&[("gmail", label)]);
        let issued = login("work", "new");
        file(&computer.home.join("issued.json"), &issued);

        assert!(computer.run_cli(computer.prepared("work", JOB)));
        assert_eq!(computer.step("install", "work", JOB)["status"], "ok");

        assert_eq!(
            computer.read_instance("gmail"),
            takes_the_login.then(|| issued.clone()),
            "{label}"
        );
        assert_eq!(
            computer.read_default(),
            if takes_the_login {
                login("work", "own")
            } else {
                issued
            },
            "{label}"
        );
    }
}

#[test]
fn a_sign_in_separates_two_folders_that_hold_one_login() {
    let computer = Computer::new();
    let shared = login("work", "one-login");
    computer.t3_settings(&[("gmail", "work@example.test")]);
    computer.sign_in_instance("gmail", &shared);
    file(&computer.default_login(), &shared);

    let issued = computer.sign_in_anew();

    assert_eq!(
        computer.read_instance("gmail"),
        Some(issued),
        "the instance's own home takes the new login"
    );
    assert_eq!(
        computer.read_default(),
        shared,
        "the other copy keeps the login they shared"
    );
}

#[test]
fn a_leftover_folder_never_outranks_the_instances_own_login() {
    let computer = Computer::new();
    let own = computer.shadow_name(false);
    let leftover = computer.shadow_name(true);
    computer.t3_settings(&[(&own, "work@example.test")]);
    computer.sign_in_instance(&own, &login("work", "shadow"));
    computer.sign_in_instance(&leftover, &login("work", "leftover"));
    assert_eq!(computer.claimed_folder(), computer.instance(&own));

    let issued = computer.sign_in_anew();

    assert_eq!(computer.read_instance(&own), Some(issued));
    assert_eq!(
        computer.read_instance(&leftover),
        Some(login("work", "leftover"))
    );
}

#[test]
fn the_unnamed_instances_own_login_comes_before_a_leftover_folder() {
    for leftover in [false, true] {
        let computer = Computer::new();
        computer.t3_settings(&[("gmail", "team@example.test")]);
        file(&computer.default_login(), &login("work", "shared-base"));
        if leftover {
            computer.sign_in_instance("gmail_bak", &login("work", "leftover"));
        }
        assert_eq!(
            computer.claimed_folder(),
            computer.home.join(".codex"),
            "leftover {leftover}"
        );

        let issued = computer.sign_in_anew();

        assert_eq!(computer.read_default(), issued, "leftover {leftover}");
        if leftover {
            assert_eq!(
                computer.read_instance("gmail_bak"),
                Some(login("work", "leftover")),
                "leftover {leftover}"
            );
        }
    }
}

#[test]
fn a_computer_without_codex_says_so() {
    let computer = Computer::new();
    computer.sign_in_instance("work", &login("work", "old"));
    std::fs::remove_file(computer.home.join(".local/bin/codex")).unwrap();

    assert_eq!(
        computer.step("prepare", "work", JOB),
        json!({"status":"refused","code":"codex_missing"})
    );
    assert_eq!(computer.staged_homes(), 0);
}

#[test]
fn a_signed_out_home_is_offered_only_to_an_instance_that_names_the_account() {
    let computer = Computer::new();
    let shadow = computer.shadow_name(false);
    computer.t3_settings(&[(&shadow, "gmail work")]);
    file(&computer.default_login(), &login("work", "shared-base"));

    let offered = computer.offered("work");

    assert!(offered.is_empty(), "{offered:?}");
    let reply = computer.choose("work", &offered_key(&computer, "t3"));
    assert_eq!(
        reply,
        json!({"status":"refused","code":"instance_missing"}),
        "a home nobody claims takes no sign-in"
    );
}

#[test]
fn another_accounts_home_is_refused_by_the_agent_and_nothing_changes() {
    let computer = Computer::new();
    computer.settings(json!({
        "codex_0": {"driver":"codex","displayName":"gmail work@example.test",
            "config":{"homePath":"~/.codex-t3/gmail","shadowHomePath":"~/.codex-t3/gmail_new"}},
        "codex_1": {"driver":"codex","displayName":"party other@example.test",
            "config":{"homePath":"~/.codex-t3/party","shadowHomePath":"~/.codex-t3/party_new"}},
    }));
    computer.sign_in_instance("gmail", &login("work", "own"));
    computer.sign_in_instance("party", &login("other", "own"));
    folder(&computer.instance("gmail_new"));
    folder(&computer.instance("party_new"));
    the_reading_saw_it_then_it_went(
        &computer,
        &computer.instance("gmail_new").join("auth.json"),
        "work",
    );
    the_reading_saw_it_then_it_went(
        &computer,
        &computer.instance("party_new").join("auth.json"),
        "other",
    );
    let theirs = computer.offered("other");
    assert_eq!(theirs.len(), 1, "{theirs:?}");
    assert_eq!(theirs[0]["kind"], "t3", "{theirs:?}");

    let reply = computer.choose("work", theirs[0]["key"].as_str().unwrap());

    assert_eq!(
        reply,
        json!({"status":"refused","code":"instance_missing"}),
        "{reply}"
    );
    assert_eq!(computer.staged_homes(), 0);
    assert!(!computer.instance("party_new").join("auth.json").exists());
    assert_eq!(computer.read_instance("party"), Some(login("other", "own")));

    let mine = computer.offered("work");
    assert_eq!(mine.len(), 1, "{mine:?}");
    let issued = computer.sign_in_at("work", mine[0]["key"].as_str().unwrap());
    assert_eq!(computer.read_instance("gmail_new"), Some(issued));
    assert_eq!(computer.read_instance("party"), Some(login("other", "own")));
}

#[test]
fn a_home_signed_in_again_before_the_click_takes_nothing_and_loses_nothing() {
    for (who, text) in [
        ("work", login("work", "again")),
        ("stranger", login("stranger", "theirs")),
    ] {
        let computer = Computer::new();
        computer.settings(json!({
            "codex_0": {"driver":"codex","displayName":"gmail work@example.test",
                "config":{"homePath":"~/.codex-t3/gmail","shadowHomePath":"~/.codex-t3/gmail_new"}},
        }));
        computer.sign_in_instance("gmail", &login("work", "own"));
        folder(&computer.instance("gmail_new"));
        the_reading_saw_it_then_it_went(
            &computer,
            &computer.instance("gmail_new").join("auth.json"),
            "work",
        );
        let offered = computer.offered("work");
        assert_eq!(offered.len(), 1, "{offered:?}");
        computer.sign_in_instance("gmail_new", &text);

        let reply = computer.choose("work", offered[0]["key"].as_str().unwrap());

        assert_eq!(
            reply["status"], "refused",
            "signed in as {who} between the reading and the click: {reply}"
        );
        assert_eq!(computer.staged_homes(), 0);
        assert_eq!(computer.read_instance("gmail_new"), Some(text));
        assert_eq!(computer.read_instance("gmail"), Some(login("work", "own")));
    }
}

#[test]
fn a_login_that_ended_for_good_is_offered_where_it_sits_and_signed_in_there() {
    let computer = Computer::new();
    let shadow = computer.shadow_name(false);
    computer.t3_settings(&[(&shadow, "gmail work@example.test")]);
    computer.sign_in_instance(&shadow, &login("work", "shadow"));
    file(
        &computer.default_login(),
        &login_ended("work", "", Some(1_600_000_000)),
    );

    let offered = computer.offered("work");

    assert_eq!(offered.len(), 1, "{offered:?}");
    assert_eq!(offered[0]["kind"], "terminal", "{offered:?}");
    let issued = computer.sign_in_at("work", offered[0]["key"].as_str().unwrap());
    assert_eq!(computer.read_default(), issued);
    assert_eq!(
        computer.read_instance(&shadow),
        Some(login("work", "shadow")),
        "the home the row reads stays byte for byte"
    );
}

#[test]
fn the_renewal_memory_decides_whether_an_ended_login_needs_a_sign_in() {
    let computer = Computer::new();
    let shadow = computer.shadow_name(false);
    computer.t3_settings(&[(&shadow, "gmail work@example.test")]);
    computer.sign_in_instance(&shadow, &login("work", "shadow"));
    let ends = 1_600_000_000;
    file(
        &computer.default_login(),
        &login_ended("work", "still-there", Some(ends)),
    );
    assert!(
        computer.offered("work").is_empty(),
        "a login Codex may still renew is left alone"
    );

    computer.remember_the_refusal(&computer.home.join(".codex"), ends * 1000);

    let offered = computer.offered("work");
    assert_eq!(offered.len(), 1, "{offered:?}");
    assert_eq!(offered[0]["kind"], "terminal", "{offered:?}");
}

#[test]
fn one_instance_with_one_home_offers_no_second_home() {
    let computer = Computer::new();
    computer.settings(
        json!({"codex_0":{"driver":"codex","displayName":"work@example.test",
        "config":{"homePath":"~/.codex-t3/only"}}}),
    );
    computer.sign_in_instance("only", &login("work", "own"));

    assert!(computer.offered("work").is_empty());
}

#[test]
fn a_damaged_login_on_the_accounts_shadow_leaves_the_note_standing() {
    let computer = Computer::new();
    let shadow = computer.shadow_name(false);
    computer.t3_settings(&[(&shadow, "gmail work@example.test")]);
    the_reading_saw_it_then_it_went(
        &computer,
        &computer.instance(&shadow).join("auth.json"),
        "work",
    );
    computer.sign_in_instance(&shadow, "{\"tokens\":");
    file(&computer.default_login(), &login("work", "shared-base"));

    let offered = computer.offered("work");

    assert_eq!(offered.len(), 1, "{offered:?}");
    assert_eq!(offered[0]["kind"], "t3", "{offered:?}");
    let issued = computer.sign_in_at("work", offered[0]["key"].as_str().unwrap());
    assert_eq!(computer.read_instance(&shadow), Some(issued));
    assert_eq!(computer.read_default(), login("work", "shared-base"));
}

#[test]
fn damage_on_an_unrelated_instance_hides_no_note() {
    let computer = Computer::new();
    let shadow = computer.shadow_name(false);
    computer.settings(json!({
        "codex_0": {"driver":"codex","displayName":"gmail work@example.test",
            "config":{"homePath":"~/.codex","shadowHomePath":format!("~/.codex-t3/{shadow}")}},
        "codex_1": {"driver":"codex","displayName":"Spare",
            "config":{"homePath":"~/.codex-t3/broken"}},
    }));
    folder(&computer.instance(&shadow));
    folder(&computer.instance("broken"));
    computer.sign_in_instance(&shadow, &login("work", "shadow"));
    computer.sign_in_instance("broken", "{\"tokens\":");
    file(
        &computer.default_login(),
        &login_ended("work", "", Some(1_600_000_000)),
    );

    let offered = computer.offered("work");

    assert_eq!(offered.len(), 1, "{offered:?}");
    assert_eq!(offered[0]["kind"], "terminal", "{offered:?}");
}

#[test]
fn the_terminals_own_home_is_offered_though_no_instance_names_it() {
    let computer = Computer::new();
    computer.settings(json!({
        "codex_0": {"driver":"codex","displayName":"Spare",
            "config":{"homePath":"~/.codex-t3/spare"}},
    }));
    folder(&computer.instance("spare"));
    computer.sign_in_instance("spare", &login("work", "spare"));
    file(
        &computer.default_login(),
        &login_ended("work", "", Some(1_600_000_000)),
    );

    let offered = computer.offered("work");

    assert_eq!(offered.len(), 1, "{offered:?}");
    assert_eq!(offered[0]["kind"], "terminal", "{offered:?}");
    let issued = computer.sign_in_at("work", offered[0]["key"].as_str().unwrap());
    assert_eq!(computer.read_default(), issued);
    assert_eq!(
        computer.read_instance("spare"),
        Some(login("work", "spare")),
        "the instance's own home stays byte for byte"
    );
}

#[test]
fn an_instance_that_names_no_path_names_the_terminal() {
    let computer = Computer::new();
    computer.settings(json!({
        "codex_0": {"driver":"codex","displayName":"work@example.test"},
        "codex_1": {"driver":"codex","displayName":"Spare",
            "config":{"homePath":"~/.codex-t3/spare"}},
    }));
    folder(&computer.instance("spare"));
    folder(&computer.home.join(".codex"));
    computer.sign_in_instance("spare", &login("work", "spare"));
    the_reading_saw_it_then_it_went(&computer, &computer.default_login(), "work");

    let offered = computer.offered("work");

    assert_eq!(offered.len(), 1, "{offered:?}");
    assert_eq!(offered[0]["kind"], "terminal", "{offered:?}");
}

#[test]
fn a_signed_out_terminal_no_instance_names_is_shown_to_nobody_else() {
    let computer = Computer::new();
    computer.name_instances(&[("spare", "Spare")]);
    computer.sign_in_instance("spare", &login("work", "spare"));
    file(
        &computer.default_login(),
        &login_ended("other", "", Some(1_600_000_000)),
    );

    assert!(
        computer.offered("work").is_empty(),
        "another account's terminal is not work's note"
    );
    let theirs = computer.offered("other");
    assert_eq!(theirs.len(), 1, "{theirs:?}");
    assert_eq!(theirs[0]["kind"], "terminal", "{theirs:?}");
}

#[test]
fn an_instance_that_keeps_its_login_in_the_shared_base_comes_before_a_leftover_folder() {
    let computer = Computer::new();
    computer.settings(
        json!({"codex_0":{"driver":"codex","displayName":"work@example.test",
        "config":{"homePath":"~/.codex"}}}),
    );
    file(&computer.default_login(), &login("work", "shared-base"));
    computer.sign_in_instance("gmail_bak", &login("work", "leftover"));

    assert_eq!(computer.claimed_folder(), computer.home.join(".codex"));

    let issued = computer.sign_in_anew();

    assert_eq!(computer.read_default(), issued);
    assert_eq!(
        computer.read_instance("gmail_bak"),
        Some(login("work", "leftover"))
    );
}

#[test]
fn a_shared_base_no_instance_writes_stays_after_a_leftover_folder() {
    let computer = Computer::new();
    let shadow = computer.shadow_name(false);
    folder(&computer.home.join(".codex"));
    folder(&computer.instance(&shadow));
    computer.settings(
        json!({"codex_0":{"driver":"codex","displayName":"work@example.test",
        "config":{"homePath":"~/.codex","shadowHomePath":format!("~/.codex-t3/{shadow}")}}}),
    );
    file(&computer.default_login(), &login("work", "shared-base"));
    computer.sign_in_instance("gmail_bak", &login("work", "leftover"));

    assert_eq!(
        computer.claimed_folder(),
        computer.instance("gmail_bak"),
        "a shared base every instance writes elsewhere comes last"
    );
}

fn offered_key(computer: &Computer, kind: &str) -> String {
    let homes = computer.inventory()["homes"].clone();
    let wanted: Vec<Value> = homes
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|home| home["kind"] == kind)
        .collect();
    assert_eq!(wanted.len(), 1, "one {kind} home: {homes}");
    wanted[0]["key"].as_str().unwrap().to_owned()
}

impl Computer {
    fn settings_of_the_real_shape(&self, shared_sorts_first: bool) -> String {
        let name = self.shadow_name(!shared_sorts_first);
        folder(&self.home.join(".codex"));
        self.t3_settings(&[(&name, "work@example.test")]);
        name
    }

    fn sign_in_anew(&self) -> String {
        let issued = login("work", "new");
        file(&self.home.join("issued.json"), &issued);
        assert!(self.run_cli(self.prepared("work", JOB)));
        assert_eq!(self.step("install", "work", JOB)["status"], "ok");
        issued
    }

    fn claimed_folder(&self) -> PathBuf {
        match aac_agent::codex_tool_login(&self.home, &self.home.join(".ccs"), &self.pin("work")) {
            aac_agent::ToolLogin::Found(login) => login.folder,
            other => panic!("{other:?}"),
        }
    }
}

fn signs_into_the_shadow_home(shared_sorts_first: bool, shadow_is_signed_in: bool) {
    let computer = Computer::new();
    let name = computer.settings_of_the_real_shape(shared_sorts_first);
    file(&computer.default_login(), &login("work", "shared-base"));
    if shadow_is_signed_in {
        computer.sign_in_instance(&name, &login("work", "shadow"));
    }
    let issued = computer.sign_in_anew();
    assert_eq!(
        computer.read_instance(&name),
        Some(issued),
        "the instance's own shadow home takes the login"
    );
    assert_eq!(
        std::fs::read_to_string(computer.default_login()).unwrap(),
        login("work", "shared-base"),
        "the shared base stays byte for byte"
    );
}

#[test]
fn sign_in_shared_base_has_the_lower_hash() {
    signs_into_the_shadow_home(true, true);
}

#[test]
fn sign_in_shadow_home_has_the_lower_hash() {
    signs_into_the_shadow_home(false, true);
}

#[test]
fn sign_in_instance_signed_out_while_the_shared_base_has_a_login() {
    signs_into_the_shadow_home(false, false);
}

#[test]
fn sign_in_instance_signed_out_and_the_shared_base_empty() {
    let computer = Computer::new();
    let name = computer.settings_of_the_real_shape(true);
    let issued = computer.sign_in_anew();
    assert_eq!(computer.read_instance(&name), Some(issued));
    assert!(!computer.default_login().exists());
}

#[test]
fn reset_claim_shared_base_has_the_lower_hash() {
    let computer = Computer::new();
    let name = computer.settings_of_the_real_shape(true);
    file(&computer.default_login(), &login("work", "shared-base"));
    computer.sign_in_instance(&name, &login("work", "shadow"));
    assert_eq!(computer.claimed_folder(), computer.instance(&name));
}

#[test]
fn reset_claim_shadow_home_has_the_lower_hash() {
    let computer = Computer::new();
    let name = computer.settings_of_the_real_shape(false);
    file(&computer.default_login(), &login("work", "shared-base"));
    computer.sign_in_instance(&name, &login("work", "shadow"));
    assert_eq!(computer.claimed_folder(), computer.instance(&name));
}

fn login_in(who: &str, account: &str, refresh: &str) -> String {
    let claims = json!({
        "email": format!("{who}@example.test"),
        "sub": format!("subject-{who}"),
        "iss": "https://auth.example.test",
        "https://api.openai.com/auth": {
            "chatgpt_account_id": format!("account-{account}"),
            "chatgpt_user_id": format!("person-{who}"),
            "chatgpt_plan_type": "pro",
        },
    });
    json!({"auth_mode":"chatgpt","last_refresh":"2026-12-14T00:00:00Z","tokens":{
        "id_token": jwt(&claims), "access_token": jwt(&claims),
        "refresh_token": refresh, "account_id": format!("account-{account}")}})
    .to_string()
}

const API_KEY_LOGIN: &str = r#"{"auth_mode":"apikey","OPENAI_API_KEY":"INVENTED-KEY"}"#;

fn two_workspaces(computer: &Computer, team_label: &str) {
    computer.settings(json!({
        "codex_0": {"driver":"codex","displayName":team_label,
            "config":{"homePath":"~/.codex","shadowHomePath":"~/.codex-t3/team"}},
        "codex_1": {"driver":"codex","displayName":"work@example.test Plus",
            "config":{"homePath":"~/.codex","shadowHomePath":"~/.codex-t3/plus"}},
    }));
    folder(&computer.instance("team"));
    computer.sign_in_instance("plus", &login("work", "plus"));
}

#[test]
fn the_other_workspaces_signed_out_home_is_not_offered_to_this_one() {
    let computer = Computer::new();
    two_workspaces(&computer, "work@example.test Team");

    let offered = computer.offered("work");

    assert!(offered.is_empty(), "{offered:?}");
}

#[test]
fn neighbour_another_address_is_offered_nothing() {
    let computer = Computer::new();
    two_workspaces(&computer, "team@example.test Team");

    let offered = computer.offered("work");

    assert!(offered.is_empty(), "{offered:?}");
}

#[test]
fn two_known_logins_of_one_address_decide_by_identity_not_by_hash() {
    let computer = Computer::new();
    two_workspaces(&computer, "work@example.test Team");
    computer.sign_in_instance("team_old", &login_in("work", "team", "old-team"));

    let offered = computer.offered("work");

    let plus = computer.pin("work");
    assert!(
        !offered
            .iter()
            .any(|home| home["offers"].as_array().is_some_and(|offers| offers
                .iter()
                .any(|offer| offer["identity"] == plus.as_str()))),
        "{offered:?}"
    );
}

fn api_key_beside(computer: &Computer, label: &str) {
    computer.settings(json!({
        "codex_0": {"driver":"codex","displayName":label,
            "config":{"homePath":"~/.codex","shadowHomePath":"~/.codex-t3/keyed"}},
    }));
    computer.sign_in_instance("keyed", API_KEY_LOGIN);
    file(&computer.default_login(), &login("work", "shared-base"));
}

#[test]
fn an_api_key_home_is_not_offered_as_signed_out() {
    let computer = Computer::new();
    api_key_beside(&computer, "work@example.test");

    let offered = computer.offered("work");

    assert!(offered.is_empty(), "{offered:?}");
    assert_eq!(
        computer.read_instance("keyed").as_deref(),
        Some(API_KEY_LOGIN)
    );
}

#[test]
fn neighbour_an_api_key_home_nobody_names_is_offered_to_nobody() {
    let computer = Computer::new();
    api_key_beside(&computer, "Spare");

    let offered = computer.offered("work");

    assert!(offered.is_empty(), "{offered:?}");
}

fn reading(computer: &Computer) -> (Value, Value, usize) {
    let answered = computer.inventory();
    (
        answered["failed"].clone(),
        answered["incompleteSelectors"].clone(),
        answered["candidates"].as_array().map_or(0, Vec::len),
    )
}

#[test]
fn reading_an_api_key_login_alone_is_not_a_failed_reading() {
    let computer = Computer::new();
    file(&computer.default_login(), API_KEY_LOGIN);

    let (failed, incomplete, candidates) = reading(&computer);

    assert!(failed != true && incomplete.is_null() && candidates == 0);
}

#[test]
fn reading_an_api_key_login_beside_a_good_one_is_complete() {
    let computer = Computer::new();
    file(&computer.default_login(), API_KEY_LOGIN);
    computer.sign_in_instance("work", &login("work", "own"));

    let (failed, incomplete, candidates) = reading(&computer);

    assert!(failed != true && incomplete.is_null() && candidates == 1);
}

#[test]
fn reading_an_unreadable_login_file_hides_nobody() {
    let computer = Computer::new();
    computer.sign_in_instance("work", &login("work", "own"));
    computer.sign_in_instance("locked", &login("other", "own"));
    private(&computer.instance("locked").join("auth.json"), 0o000);

    let (failed, incomplete, candidates) = reading(&computer);
    let answered = computer.inventory();
    let keys = answered["unreadable"].as_array().expect("the damaged home");

    assert!(failed != true && candidates == 1);
    assert!(
        incomplete.as_array().is_some_and(|list| !list.is_empty()),
        "an older dashboard is told by the selectors: {incomplete}"
    );
    assert_eq!(keys.len(), 1, "{answered}");
    let damaged = answered["homes"]
        .as_array()
        .expect("homes")
        .iter()
        .find(|home| home["key"] == keys[0])
        .cloned()
        .expect("the damaged home is listed");
    assert_eq!(damaged["offers"], json!([]), "{answered}");
}

#[test]
fn reading_a_token_that_does_not_decode_hides_nobody() {
    let computer = Computer::new();
    computer.sign_in_instance("work", &login("work", "own"));
    let mut broken: Value = serde_json::from_str(&login("other", "own")).unwrap();
    broken["tokens"]["id_token"] = json!("e30.AB.c2ln");
    computer.sign_in_instance("odd", &broken.to_string());

    let (failed, _, candidates) = reading(&computer);
    let answered = computer.inventory();

    assert!(failed != true && candidates == 1);
    assert_eq!(
        answered["unreadable"].as_array().map(Vec::len),
        Some(1),
        "a token that does not decode is said to be unreadable, and hides nobody: {answered}"
    );
}

fn prepare_then_change(changed: Option<String>) -> (Value, Option<String>) {
    let computer = Computer::new();
    computer.t3_settings(&[("gmail", "work@example.test")]);
    computer.sign_in_instance("gmail", &login("work", "own"));
    file(
        &computer.default_login(),
        &login_ended("work", "", Some(1_600_000_000)),
    );
    let offered = computer.offered("work");
    let key = offered[0]["key"].as_str().unwrap().to_owned();
    file(&computer.home.join("issued.json"), &login("work", "new"));
    let reply = computer.choose("work", &key);
    assert_eq!(reply["status"], "ok", "{reply}");
    let argv: Vec<String> = serde_json::from_value(reply["argv"].clone()).unwrap();
    assert!(computer.run_cli(argv));
    if let Some(text) = changed {
        file(&computer.default_login(), &text);
    }
    let installed = computer.agent(
        "codex-signin",
        json!({"action":"install","jobId":JOB,"identity":computer.pin("work"),
            "email":"work@example.test","homeKey":key}),
    );
    (installed, Some(computer.read_default()))
}

#[test]
fn owner_change_after_the_code_was_shown_takes_nothing() {
    let theirs = login("stranger", "theirs");

    let (installed, held) = prepare_then_change(Some(theirs.clone()));

    assert_eq!(installed["status"], "refused", "{installed}");
    assert_eq!(held, Some(theirs));
}

#[test]
fn owner_unchanged_neighbour_installs() {
    let (installed, held) = prepare_then_change(None);

    assert_eq!(installed["status"], "ok", "{installed}");
    assert_eq!(held, Some(login("work", "new")));
}

fn the_reading_saw_it_then_it_went(computer: &Computer, path: &Path, who: &str) {
    file(path, &login_still_good(who));
    computer.inventory();
    std::fs::remove_file(path).unwrap();
}

#[test]
fn the_memory_names_a_home_whose_name_holds_no_address() {
    let computer = Computer::new();
    computer.name_instances(&[("spare", "Work laptop")]);
    the_reading_saw_it_then_it_went(
        &computer,
        &computer.instance("spare").join("auth.json"),
        "work",
    );

    let offered = computer.offered("work");

    assert_eq!(offered.len(), 1, "{offered:?}");
    assert_eq!(offered[0]["offers"][0]["proof"], "memory", "{offered:?}");
}

#[test]
fn neighbour_a_name_with_another_address_does_not_silence_the_memory() {
    let computer = Computer::new();
    computer.name_instances(&[("spare", "team@example.test")]);
    the_reading_saw_it_then_it_went(
        &computer,
        &computer.instance("spare").join("auth.json"),
        "work",
    );

    let offered = computer.offered("work");

    assert_eq!(offered.len(), 1, "{offered:?}");
    assert_eq!(offered[0]["offers"][0]["proof"], "memory", "{offered:?}");
}

#[test]
fn neighbour_a_name_holding_the_remembered_address_still_counts() {
    let computer = Computer::new();
    computer.name_instances(&[("spare", "work@example.test")]);
    the_reading_saw_it_then_it_went(
        &computer,
        &computer.instance("spare").join("auth.json"),
        "work",
    );

    let offered = computer.offered("work");

    assert_eq!(offered.len(), 1, "{offered:?}");
    assert_eq!(offered[0]["offers"][0]["proof"], "memory", "{offered:?}");
}

#[test]
fn a_home_the_memory_gives_away_is_not_the_only_unnamed() {
    let computer = Computer::new();
    computer.name_instances(&[("spare", "Spare"), ("other", "Other")]);
    the_reading_saw_it_then_it_went(
        &computer,
        &computer.instance("other").join("auth.json"),
        "team",
    );
    folder(&computer.instance("spare"));
    let issued = login("work", "new");
    file(&computer.home.join("issued.json"), &issued);

    assert!(computer.run_cli(computer.prepared("work", JOB)));
    assert_eq!(computer.step("install", "work", JOB)["status"], "ok");

    assert_eq!(computer.read_instance("spare").unwrap(), issued);
    assert_eq!(computer.read_instance("other"), None);
}

#[test]
fn a_file_with_a_key_and_a_login_is_read_the_way_codex_uses_it() {
    let computer = Computer::new();
    let mut both: Value = serde_json::from_str(&login("work", "own")).unwrap();
    both["OPENAI_API_KEY"] = json!("INVENTED-KEY");
    both["auth_mode"] = json!("chatgpt");
    file(&computer.default_login(), &both.to_string());

    let (failed, incomplete, candidates) = reading(&computer);

    assert!(failed != true && incomplete.is_null() && candidates == 1);
    assert!(computer.offered("work").is_empty());
}

#[test]
fn neighbour_a_key_codex_uses_is_never_a_login() {
    let computer = Computer::new();
    let mut both: Value = serde_json::from_str(&login("work", "own")).unwrap();
    both["OPENAI_API_KEY"] = json!("INVENTED-KEY");
    both["auth_mode"] = json!("apikey");
    file(&computer.default_login(), &both.to_string());

    let (failed, incomplete, candidates) = reading(&computer);

    assert!(failed != true && incomplete.is_null() && candidates == 0);
    assert!(computer.offered("work").is_empty());
}

fn settings_text(computer: &Computer, text: &str) {
    file(&computer.home.join(".t3/userdata/settings.json"), text);
}

fn the_terminal_signs_in(label: &str) {
    let computer = Computer::new();
    folder(&computer.home.join(".codex"));
    settings_text(
        &computer,
        &json!({"providerInstances":{"codex":{"driver":"codex","displayName":label}}}).to_string(),
    );
    let issued = login("work", "new");
    file(&computer.home.join("issued.json"), &issued);

    let reply = computer.step("prepare", "work", JOB);
    assert_eq!(reply["status"], "ok", "{reply}");
    let argv: Vec<String> = serde_json::from_value(reply["argv"].clone()).unwrap();
    assert!(computer.run_cli(argv));
    assert_eq!(computer.step("install", "work", JOB)["status"], "ok");
    assert_eq!(computer.read_default(), issued);
}

#[test]
fn the_terminal_that_is_the_only_unnamed_instance_takes_the_login() {
    the_terminal_signs_in("Codex");
}

#[test]
fn the_terminal_named_for_the_account_takes_the_login() {
    the_terminal_signs_in("work@example.test");
}

#[test]
fn an_api_key_home_named_for_the_account_is_not_signed_over() {
    let computer = Computer::new();
    computer.name_instances(&[("keyed", "work@example.test")]);
    computer.sign_in_instance(
        "keyed",
        "{\"auth_mode\":\"apikey\",\"OPENAI_API_KEY\":\"INVENTED-KEY\"}",
    );

    let reply = computer.step("prepare", "work", JOB);

    assert_eq!(reply["status"], "refused", "{reply}");
}

fn not_a_clean_empty_list(computer: &Computer) {
    let answered = computer.inventory();
    let found = answered["candidates"].as_array().map_or(0, Vec::len);
    assert!(
        answered["failed"] == true || found == 1,
        "failed {} found {found} unreadable {} homes {}",
        answered["failed"],
        answered["unreadable"],
        answered["homes"].is_array()
    );
}

#[test]
fn damaged_t3_settings_are_not_a_clean_empty_list() {
    let computer = Computer::new();
    file(&computer.default_login(), &login("work", "own"));
    settings_text(&computer, "{\"providerInstances\":");
    not_a_clean_empty_list(&computer);
}

#[test]
fn a_linked_login_is_not_a_clean_empty_list() {
    let computer = Computer::new();
    file(&computer.default_login(), &login("work", "own"));
    folder(&computer.instance("linked"));
    file(
        &computer.home.join("elsewhere.json"),
        &login("other", "own"),
    );
    std::os::unix::fs::symlink(
        computer.home.join("elsewhere.json"),
        computer.instance("linked").join("auth.json"),
    )
    .unwrap();
    not_a_clean_empty_list(&computer);
}

#[test]
fn a_folder_without_permission_is_not_a_clean_empty_list() {
    let computer = Computer::new();
    file(&computer.default_login(), &login("work", "own"));
    computer.sign_in_instance("locked", &login("other", "own"));
    private(&computer.instance("locked"), 0o000);
    not_a_clean_empty_list(&computer);
    private(&computer.instance("locked"), 0o700);
}

#[test]
fn a_key_beside_tokens_without_a_mode_is_what_codex_uses() {
    let computer = Computer::new();
    let mut both: Value = serde_json::from_str(&login("work", "own")).unwrap();
    both["OPENAI_API_KEY"] = json!("INVENTED-KEY");
    both.as_object_mut().unwrap().remove("auth_mode");
    file(&computer.default_login(), &both.to_string());

    let (failed, _, candidates) = reading(&computer);

    assert!(failed != true && candidates == 0, "{candidates}");
}

fn after_a_reading(label: &str, then: impl Fn(&Computer)) -> Value {
    let computer = Computer::new();
    computer.name_instances(&[("work", label)]);
    computer.sign_in_instance("work", &login_still_good("work"));
    computer.inventory();
    then(&computer);
    computer.step("prepare", "work", JOB)
}

#[test]
fn a_home_the_reading_remembers_takes_its_account_back() {
    let reply = after_a_reading("work@example.test", |computer| {
        std::fs::remove_file(computer.instance("work").join("auth.json")).unwrap();
    });

    assert_eq!(reply["status"], "ok", "{reply}");
}

#[test]
fn an_unnamed_home_the_reading_remembers_takes_its_account_back() {
    let reply = after_a_reading("Codex", |computer| {
        std::fs::remove_file(computer.instance("work").join("auth.json")).unwrap();
    });

    assert_eq!(reply["status"], "ok", "{reply}");
}

fn two_instances(computer: &Computer, first: &str, second: Option<&str>) {
    let mut entries = serde_json::Map::new();
    entries.insert(
        "codex_0".into(),
        json!({"driver":"codex","displayName":first,"config":{"homePath":computer.instance("gone")}}),
    );
    if let Some(second) = second {
        folder(&computer.instance("spare"));
        entries.insert(
            "codex_1".into(),
            json!({"driver":"codex","displayName":second,"config":{"homePath":computer.instance("spare")}}),
        );
    }
    file(
        &computer.home.join(".t3/userdata/settings.json"),
        &json!({"providerInstances": entries}).to_string(),
    );
}

#[test]
fn an_instance_whose_folder_is_gone_does_not_stop_the_other_ones_sign_in() {
    let computer = Computer::new();
    two_instances(&computer, "Gone", Some("Spare"));
    let reply = computer.step("prepare", "work", JOB);
    assert_eq!(reply["status"], "ok", "{reply}");
}

#[test]
fn an_instance_whose_folder_is_gone_starts_no_sign_in() {
    let computer = Computer::new();
    two_instances(&computer, "work@example.test", None);
    let reply = computer.step("prepare", "work", JOB);
    assert_eq!(reply["status"], "refused", "{reply}");
}

fn beside_tokens(field: &str, value: Value) -> usize {
    let computer = Computer::new();
    let mut both: Value = serde_json::from_str(&login("work", "own")).unwrap();
    both[field] = value;
    both.as_object_mut().unwrap().remove("auth_mode");
    file(&computer.default_login(), &both.to_string());
    reading(&computer).2
}

#[test]
fn a_personal_access_token_beside_tokens_is_what_codex_uses() {
    assert_eq!(beside_tokens("personal_access_token", json!("INVENTED")), 0);
}

#[test]
fn a_bedrock_key_beside_tokens_is_what_codex_uses() {
    assert_eq!(
        beside_tokens(
            "bedrock_api_key",
            json!({"api_key":"INVENTED","region":"us-east-1"})
        ),
        0
    );
}

fn team_took_the_home_after_work() -> Computer {
    let computer = Computer::new();
    computer.name_instances(&[("spare", "Work laptop")]);
    let spare = computer.instance("spare").join("auth.json");
    the_reading_saw_it_then_it_went(&computer, &spare, "work");
    the_reading_saw_it_then_it_went(&computer, &spare, "team");
    file(&computer.default_login(), &login_still_good("work"));
    computer
}

fn work_is_not_offered_the_home_team_held() {
    let computer = team_took_the_home_after_work();
    let offered = computer.offered("work");
    if !offered.is_empty() {
        let proof = offered[0]["offers"][0]["proof"].clone();
        computer.sign_in_at("work", offered[0]["key"].as_str().unwrap());
        let held = computer.read_instance("spare").unwrap_or_default();
        panic!(
            "work was offered the home team held last (proof {proof}); it now holds work: {}",
            held == login("work", "new")
        );
    }
}

#[test]
fn a_home_the_round_saw_team_in_is_not_offered_to_work() {
    work_is_not_offered_the_home_team_held();
}

#[test]
fn neighbour_a_home_the_round_saw_work_in_last_is_offered_to_work() {
    let computer = Computer::new();
    computer.name_instances(&[("spare", "Work laptop")]);
    the_reading_saw_it_then_it_went(
        &computer,
        &computer.instance("spare").join("auth.json"),
        "work",
    );

    let offered = computer.offered("work");

    assert_eq!(offered.len(), 1, "{offered:?}");
    assert_eq!(offered[0]["offers"][0]["proof"], "memory", "{offered:?}");
}

fn a_started_sign_in_can_finish(text: Option<&str>) {
    let computer = Computer::new();
    computer.name_instances(&[("work", "work@example.test")]);
    if let Some(text) = text {
        computer.sign_in_instance("work", text);
    }
    file(&computer.home.join("issued.json"), &login("work", "new"));
    let reply = computer.step("prepare", "work", JOB);
    assert_eq!(reply["status"], "ok", "{reply}");
    let argv: Vec<String> = serde_json::from_value(reply["argv"].clone()).unwrap();
    assert!(computer.run_cli(argv));
    let installed = computer.step("install", "work", JOB);
    assert_eq!(
        installed["status"], "ok",
        "prepare said ok, install: {installed}"
    );
}

fn the_saved_accounts_survive_a_new_login(held: &str) {
    let computer = Computer::new();
    computer.name_instances(&[("work", "work@example.test")]);
    computer.sign_in_instance("work", held);
    let kept = json!([{"account_id": "account-other", "refresh_token": "theirs"}]);
    file(&computer.home.join("issued.json"), &login("work", "new"));

    let reply = computer.step("prepare", "work", JOB);
    assert_eq!(reply["status"], "ok", "{reply}");
    let argv: Vec<String> = serde_json::from_value(reply["argv"].clone()).unwrap();
    assert!(computer.run_cli(argv));
    let installed = computer.step("install", "work", JOB);
    assert_eq!(installed["status"], "ok", "{installed}");

    let after: Value = serde_json::from_str(&computer.read_instance("work").unwrap()).unwrap();
    assert_eq!(after["other_sessions"], kept, "{after}");
    assert_eq!(after["tokens"]["refresh_token"], "new", "{after}");
}

#[test]
fn a_signed_out_file_keeps_the_other_accounts_codex_saved() {
    the_saved_accounts_survive_a_new_login(
        r#"{"auth_mode":"chatgpt","tokens":null,"other_sessions":[{"account_id":"account-other","refresh_token":"theirs"}]}"#,
    );
}

#[test]
fn a_file_without_an_account_keeps_the_other_accounts_codex_saved() {
    the_saved_accounts_survive_a_new_login(
        r#"{"auth_mode":"chatgpt","tokens":{"refresh_token":"theirs"},"other_sessions":[{"account_id":"account-other","refresh_token":"theirs"}]}"#,
    );
}

#[test]
fn neighbour_the_own_login_keeps_the_other_accounts_codex_saved() {
    let own = json!({
        "auth_mode": "chatgpt",
        "tokens": serde_json::from_str::<Value>(&login("work", "own")).unwrap()["tokens"].clone(),
        "other_sessions": [{"account_id": "account-other", "refresh_token": "theirs"}],
    });
    the_saved_accounts_survive_a_new_login(&own.to_string());
}

fn no_email_login() -> String {
    let claims = json!({"https://api.openai.com/auth": {"chatgpt_account_id": "account-work"}});
    json!({"auth_mode":"chatgpt","tokens":{"id_token": jwt(&claims), "access_token": jwt(&claims),
        "refresh_token": "own", "account_id": "account-work"}})
    .to_string()
}

#[test]
fn a_home_of_an_empty_object_can_be_signed_into() {
    a_started_sign_in_can_finish(Some("{}"));
}

#[test]
fn a_home_of_null_tokens_can_be_signed_into() {
    a_started_sign_in_can_finish(Some(r#"{"auth_mode":"chatgpt","tokens":null}"#));
}

#[test]
fn a_home_of_an_unusable_login_is_not_signed_over() {
    let computer = Computer::new();
    computer.name_instances(&[("work", "work@example.test")]);
    let held = no_email_login();
    computer.sign_in_instance("work", &held);
    file(&computer.home.join("issued.json"), &login("work", "new"));

    let reply = computer.step("prepare", "work", JOB);

    assert_eq!(reply["status"], "refused", "{reply}");
    assert_eq!(computer.read_instance("work"), Some(held));
}

#[test]
fn a_home_of_a_truncated_login_can_be_signed_into() {
    a_started_sign_in_can_finish(Some("{\"tokens\":"));
}

#[test]
fn a_home_with_no_login_file_can_be_signed_into() {
    a_started_sign_in_can_finish(None);
}

fn the_button_finishes(text: &str) {
    let computer = Computer::new();
    computer.name_instances(&[("spare", "work@example.test")]);
    the_reading_saw_it_then_it_went(
        &computer,
        &computer.instance("spare").join("auth.json"),
        "work",
    );
    computer.sign_in_instance("spare", text);
    file(&computer.default_login(), &login_still_good("work"));
    let offered = computer.offered("work");
    assert_eq!(offered.len(), 1, "{offered:?}");
    computer.sign_in_at("work", offered[0]["key"].as_str().unwrap());
}

#[test]
fn the_button_on_a_logged_out_home_finishes() {
    the_button_finishes(r#"{"auth_mode":"chatgpt","tokens":null}"#);
}

#[test]
fn the_button_on_a_truncated_home_finishes() {
    the_button_finishes("{\"tokens\":");
}

fn key_without_mode(key: Value) -> (usize, Value) {
    let computer = Computer::new();
    computer.name_instances(&[("keyed", "work@example.test")]);
    let mut both: Value = serde_json::from_str(&login("work", "own")).unwrap();
    both.as_object_mut().unwrap().remove("auth_mode");
    both["OPENAI_API_KEY"] = key;
    computer.sign_in_instance("keyed", &both.to_string());
    (
        reading(&computer).2,
        computer.step("prepare", "work", JOB)["status"].clone(),
    )
}

#[test]
fn a_key_without_a_mode_is_no_login() {
    assert_eq!(key_without_mode(json!("INVENTED-KEY")).0, 0);
}

#[test]
fn neighbour_a_null_key_beside_tokens_is_a_login() {
    assert_eq!(key_without_mode(Value::Null).0, 1);
}

fn damaged_shadow_of_another(damaged: bool) -> Value {
    let computer = Computer::new();
    computer.settings(json!({
        "codex_0": {"driver":"codex","displayName":"team@example.test",
            "config":{"homePath":"~/.codex","shadowHomePath":"~/.codex-t3/team"}},
    }));
    computer.sign_in_instance("team", if damaged { "{\"tokens\":" } else { "{}" });
    file(&computer.default_login(), &login("work", "own"));
    computer.inventory()
}

#[test]
fn a_damaged_shadow_of_another_hides_nobody() {
    let answered = damaged_shadow_of_another(true);
    assert!(answered["failed"] != true && answered["candidates"].as_array().unwrap().len() == 1);
    assert_eq!(
        answered["unreadable"].as_array().map(Vec::len),
        Some(1),
        "{answered}"
    );
}

#[test]
fn neighbour_an_empty_shadow_of_another_is_no_damage() {
    let answered = damaged_shadow_of_another(false);
    assert!(
        answered["unreadable"].is_null() && answered["candidates"].as_array().unwrap().len() == 1
    );
}

#[test]
fn an_older_dashboard_is_told_about_a_damaged_only_login() {
    let computer = Computer::new();
    computer.sign_in_instance("work", "{\"tokens\":");
    computer.t3_settings(&[("shadow", "work@example.test")]);
    computer.sign_in_instance("shadow", "{\"tokens\":");
    let answered = computer.inventory();
    let told = answered["failed"] == true
        || answered["incompleteSelectors"]
            .as_array()
            .is_some_and(|list| list.iter().any(|s| s == "t3" || s == "discover"));
    assert!(
        told,
        "a dashboard that knows no `unreadable` reads this as signed out: failed {} incomplete {} candidates {}",
        answered["failed"], answered["incompleteSelectors"], answered["candidates"]
    );
}

fn one_login_twice(separate: bool) -> String {
    let computer = Computer::new();
    let name = computer.shadow_name(false);
    computer.t3_settings(&[(&name, "work@example.test")]);
    let shared = login_ended("work", "one-login", Some(1_600_000_000));
    computer.sign_in_instance(&name, &shared);
    file(&computer.default_login(), &shared);
    if separate {
        computer.sign_in_anew();
    }
    let answer = computer.agent(
        "codex-renew",
        json!({"pinIdentity": computer.pin("work"), "pinEmail": "work@example.test", "refused": true}),
    );
    answer["reason"].as_str().unwrap_or_default().to_owned()
}

#[test]
fn a_shared_login_is_said_before_sign_in_again() {
    assert_eq!(one_login_twice(false), "shared");
}

#[test]
fn neighbour_a_shared_login_is_gone_after_sign_in_again() {
    assert_ne!(one_login_twice(true), "shared");
}

fn ranked(shared_path: &str, shadow: Option<&str>) -> (PathBuf, PathBuf, PathBuf) {
    let computer = Computer::new();
    let path = shared_path.replace("HOME", computer.home.to_str().unwrap());
    let mut config = json!({"homePath": path});
    if let Some(shadow) = shadow {
        folder(&computer.instance(shadow));
        config["shadowHomePath"] = json!(format!("~/.codex-t3/{shadow}"));
    }
    computer.settings(json!({"codex_0": {"driver":"codex","displayName":"gmail","config":config}}));
    file(&computer.default_login(), &login("work", "base"));
    computer.sign_in_instance("leftover", &login("work", "leftover"));
    (
        computer.claimed_folder(),
        computer.home.join(".codex"),
        computer.instance("leftover"),
    )
}

#[test]
fn an_absolute_shared_path_claims_the_terminal() {
    let (claimed, terminal, _) = ranked("HOME/.codex/", None);
    assert_eq!(claimed, terminal);
}

#[test]
fn neighbour_with_a_shadow_the_leftover_comes_first() {
    let (claimed, _, leftover) = ranked("HOME/.codex/", Some("own"));
    assert_eq!(claimed, leftover);
}

fn memory_under_data_folder(data_folder: &str) -> usize {
    let computer = Computer::new();
    computer.name_instances(&[("spare", "Work laptop")]);
    the_reading_saw_it_then_it_went(
        &computer,
        &computer.instance("spare").join("auth.json"),
        "work",
    );
    folder(&computer.home.join(data_folder));
    let answered = computer.agent(
        "failover-inventory",
        json!({"version":1,"action":"inventory","provider":"codex",
            "homeDir":computer.home,"ccsDir":computer.home.join(data_folder)}),
    );
    answered["homes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|home| {
            home["offers"]
                .as_array()
                .is_some_and(|offers| !offers.is_empty())
        })
        .count()
}

#[test]
fn another_data_folder_still_sees_the_memory() {
    assert_eq!(memory_under_data_folder("other-root"), 1);
}

#[test]
fn neighbour_the_usual_data_folder_sees_the_memory() {
    assert_eq!(memory_under_data_folder(".ccs"), 1);
}

#[test]
fn a_staged_home_at_31_minutes_goes_and_one_at_29_stays() {
    for (minutes, left) in [(31, 0), (29, 1)] {
        let computer = Computer::new();
        computer.sign_in_instance("work", &login("work", "old"));
        file(&computer.home.join("issued.json"), &login("work", "new"));
        assert!(computer.run_cli(computer.prepared("work", JOB)));
        age(&computer.home.join(".ccs/codex-signin"), minutes);
        file(
            &computer.home.join(".t3/userdata/settings.json"),
            "{\"providerInstances\":",
        );
        assert_eq!(computer.inventory()["failed"], true);
        assert_eq!(computer.staged_homes(), left, "{minutes}");
    }
}

#[test]
fn a_shared_base_two_accounts_one_signed_out_shadow_each() {
    let computer = Computer::new();
    computer.settings(json!({
        "codex_0": {"driver":"codex","displayName":"gmail work@example.test",
            "config":{"homePath":"~/.codex","shadowHomePath":"~/.codex-t3/gmail"}},
        "codex_1": {"driver":"codex","displayName":"party team@example.test",
            "config":{"homePath":"~/.codex","shadowHomePath":"~/.codex-t3/party"}},
    }));
    folder(&computer.instance("gmail"));
    folder(&computer.instance("party"));
    file(&computer.default_login(), &login("work", "base"));
    the_reading_saw_it_then_it_went(
        &computer,
        &computer.instance("gmail").join("auth.json"),
        "work",
    );
    let offered = computer.offered("work");
    assert_eq!(offered.len(), 1, "{offered:?}");
    computer.sign_in_at("work", offered[0]["key"].as_str().unwrap());
    assert_eq!(computer.read_instance("party"), None);
    assert_eq!(computer.read_default(), login("work", "base"));
}

#[test]
fn two_instances_of_one_account_one_logged_out_is_offered() {
    let computer = Computer::new();
    computer.name_instances(&[
        ("first", "work@example.test"),
        ("second", "work@example.test 2"),
    ]);
    computer.sign_in_instance("first", &login_still_good("work"));
    the_reading_saw_it_then_it_went(
        &computer,
        &computer.instance("second").join("auth.json"),
        "work",
    );
    let offered = computer.offered("work");
    assert_eq!(
        offered.len(),
        1,
        "no note for the logged-out second home: {offered:?}"
    );
}

#[test]
fn neighbour_two_instances_the_second_name_without_address() {
    let computer = Computer::new();
    computer.name_instances(&[("first", "gmail"), ("second", "work@example.test")]);
    the_reading_saw_it_then_it_went(
        &computer,
        &computer.instance("first").join("auth.json"),
        "work",
    );
    let offered = computer.offered("work");
    assert_eq!(offered.len(), 1, "{offered:?}");
}

fn team_row_signs_in_again(plus_signed_in: bool) -> Value {
    let computer = Computer::new();
    two_workspaces(&computer, "work@example.test Team");
    if !plus_signed_in {
        std::fs::remove_file(computer.instance("plus").join("auth.json")).unwrap();
        computer.settings(json!({
            "codex_0": {"driver":"codex","displayName":"work@example.test Team",
                "config":{"homePath":"~/.codex","shadowHomePath":"~/.codex-t3/team"}},
        }));
    }
    let other = Computer::new();
    other.sign_in_instance("pinned", &login_in("work", "team", "pinned"));
    let team = other.inventory()["candidates"][0]["identity"]["key"].clone();
    computer.agent(
        "codex-signin",
        json!({"action":"prepare","jobId":JOB,"identity":team,"email":"work@example.test"}),
    )
}

#[test]
fn team_can_still_sign_in_again_while_plus_is_in() {
    let reply = team_row_signs_in_again(true);
    assert_eq!(reply["status"], "ok", "{reply}");
}

#[test]
fn neighbour_team_alone_can_sign_in_again() {
    let reply = team_row_signs_in_again(false);
    assert_eq!(reply["status"], "ok", "{reply}");
}

fn one_address_two_workspaces_offers(second_label: &str, the_round_saw_team: bool) -> usize {
    let computer = Computer::new();
    computer.settings(json!({
        "codex_0": {"driver":"codex","displayName":"Work@Example.Test Team",
            "config":{"homePath":"~/.codex","shadowHomePath":"~/.codex-t3/team"}},
        "codex_1": {"driver":"codex","displayName":second_label,
            "config":{"homePath":"~/.codex"}},
    }));
    folder(&computer.instance("team"));
    file(&computer.default_login(), &login("work", "plus"));
    if the_round_saw_team {
        the_reading_saw_it_then_it_went(
            &computer,
            &computer.instance("team").join("auth.json"),
            "work",
        );
    }
    computer.offered("work").len()
}

#[test]
fn the_terminal_workspace_is_not_offered_the_other_ones_home() {
    assert_eq!(
        one_address_two_workspaces_offers("work@example.test Plus", false),
        0,
        "a name is no evidence, so nothing is offered"
    );
    assert_eq!(one_address_two_workspaces_offers("laptop", false), 0);
}

#[test]
fn neighbour_a_workspace_home_the_round_saw_the_account_in_is_offered_to_it() {
    assert_eq!(
        one_address_two_workspaces_offers("work@example.test Plus", true),
        1,
        "the memory, and only the memory, makes the home an offer"
    );
    assert_eq!(one_address_two_workspaces_offers("laptop", true), 1);
}

fn remembered_folder_then_signed_out(still_an_instance: bool) -> Vec<Value> {
    let computer = Computer::new();
    computer.name_instances(&[("old", "Work laptop")]);
    the_reading_saw_it_then_it_went(
        &computer,
        &computer.instance("old").join("auth.json"),
        "work",
    );
    if !still_an_instance {
        computer.settings(json!({}));
    }
    file(&computer.default_login(), &login_still_good("work"));
    computer.offered("work")
}

#[test]
fn a_folder_no_instance_uses_is_not_offered() {
    let offered = remembered_folder_then_signed_out(false);
    assert!(
        offered.is_empty(),
        "a folder T3 no longer uses is offered: {offered:?}"
    );
}

#[test]
fn neighbour_the_same_folder_still_in_use_is_offered() {
    assert_eq!(remembered_folder_then_signed_out(true).len(), 1);
}

#[test]
fn a_memory_that_cannot_be_read_is_no_failure_of_the_reading() {
    let computer = Computer::new();
    computer.name_instances(&[("spare", "Work laptop")]);
    the_reading_saw_it_then_it_went(
        &computer,
        &computer.instance("spare").join("auth.json"),
        "work",
    );
    file(
        &computer.home.join(".ccs/codex-homes.json"),
        "{\"version\":1,",
    );

    let answered = computer.inventory();

    assert!(answered["failed"] != true, "{answered}");
    assert!(answered["homes"].is_array(), "{answered}");
    assert!(computer.offered("work").is_empty());
}

#[test]
fn a_memory_that_cannot_be_written_is_no_failure_of_the_reading() {
    let computer = Computer::new();
    computer.name_instances(&[("spare", "Work laptop")]);
    computer.sign_in_instance("spare", &login_still_good("work"));
    folder(&computer.home.join(".ccs"));
    private(&computer.home.join(".ccs"), 0o500);

    let answered = computer.inventory();

    assert!(answered["failed"] != true, "{answered}");
    assert_eq!(
        answered["candidates"].as_array().map(Vec::len),
        Some(1),
        "{answered}"
    );
    private(&computer.home.join(".ccs"), 0o700);
}

fn other_login_without_an_email() -> String {
    let claims = json!({"exp": 4_102_444_800_i64, "https://api.openai.com/auth": {
        "chatgpt_account_id": "account-other", "chatgpt_user_id": "person-other"}});
    json!({"auth_mode":"chatgpt","last_refresh":"2026-12-20T00:00:00Z","tokens":{
        "id_token": jwt(&claims), "access_token": jwt(&claims),
        "refresh_token": "other-own", "account_id": "account-other"}})
    .to_string()
}

fn other_login_with(field: &str, value: &str) -> String {
    let mut held: Value = serde_json::from_str(&login_still_good("other")).unwrap();
    held["tokens"][field] = json!(value);
    held.to_string()
}

fn sign_in_again(computer: &Computer, who: &str) -> Value {
    file(&computer.home.join("issued.json"), &login(who, "new"));
    let reply = computer.step("prepare", who, JOB);
    if reply["status"] != "ok" {
        return reply;
    }
    let argv: Vec<String> = serde_json::from_value(reply["argv"].clone()).unwrap();
    assert!(computer.run_cli(argv));
    computer.step("install", who, JOB)
}

fn work_was_here_now(label: &str, held: &str) -> Computer {
    let computer = Computer::new();
    computer.name_instances(&[("spare", label)]);
    the_reading_saw_it_then_it_went(
        &computer,
        &computer.instance("spare").join("auth.json"),
        "work",
    );
    computer.sign_in_instance("spare", held);
    computer
}

fn the_other_login_stays(held: &str) {
    let computer = work_was_here_now("Work laptop", held);
    let answer = sign_in_again(&computer, "work");
    assert!(
        computer.read_instance("spare").as_deref() == Some(held),
        "another account's login is gone, the answer was {answer}"
    );
}

#[test]
fn a_login_without_an_email_is_not_signed_over() {
    the_other_login_stays(&other_login_without_an_email());
}

#[test]
fn a_login_whose_account_field_differs_is_not_signed_over() {
    the_other_login_stays(&other_login_with("account_id", "account-elsewhere"));
}

#[test]
fn a_login_with_an_opaque_access_token_is_not_signed_over() {
    the_other_login_stays(&other_login_with("access_token", "opaque"));
}

#[test]
fn a_named_home_with_a_login_without_an_email_is_not_signed_over() {
    let computer = Computer::new();
    computer.name_instances(&[("spare", "work@example.test")]);
    let held = other_login_without_an_email();
    computer.sign_in_instance("spare", &held);
    let answer = sign_in_again(&computer, "work");
    assert!(
        computer.read_instance("spare").as_deref() == Some(held.as_str()),
        "another account's login is gone, the answer was {answer}"
    );
}

#[test]
fn a_signed_in_home_is_not_said_to_be_signed_out() {
    let computer = work_was_here_now("Work laptop", &other_login_without_an_email());
    file(&computer.default_login(), &login_still_good("work"));
    let offered = computer.offered("work");
    assert!(offered.is_empty(), "{offered:?}");
}

#[test]
fn neighbour_a_file_without_a_login_is_signed_over() {
    for held in [
        "{}",
        r#"{"auth_mode":"chatgpt","tokens":null}"#,
        r#"{"auth_mode":"chatgpt","tokens":{"id_token":"","access_token":"","refresh_token":""}}"#,
        "{\"tokens\":",
        "",
    ] {
        let computer = work_was_here_now("Work laptop", held);
        file(&computer.default_login(), &login_still_good("team"));
        assert_eq!(computer.offered("work").len(), 1, "{held}");
        assert_eq!(sign_in_again(&computer, "work")["status"], "ok", "{held}");
        assert!(
            computer.read_instance("spare").unwrap() == login("work", "new"),
            "{held}"
        );
    }
}

fn usual_setup(work_was_once_in_the_terminal: bool) -> Computer {
    let computer = Computer::new();
    computer.t3_settings(&[("gmail", "work@example.test")]);
    folder(&computer.home.join(".codex"));
    if work_was_once_in_the_terminal {
        the_reading_saw_it_then_it_went(&computer, &computer.default_login(), "work");
    }
    the_reading_saw_it_then_it_went(
        &computer,
        &computer.instance("gmail").join("auth.json"),
        "work",
    );
    computer
}

fn the_named_instance_takes_work(computer: &Computer, name: &str) {
    let answer = sign_in_again(computer, "work");
    assert_eq!(answer["status"], "ok", "{answer}");
    assert!(computer.read_instance(name).unwrap() == login("work", "new"));
}

#[test]
fn two_seen_work_once_sat_in_the_terminal_too() {
    the_named_instance_takes_work(&usual_setup(true), "gmail");
}

#[test]
fn two_seen_neighbour_work_sat_only_in_its_instance() {
    the_named_instance_takes_work(&usual_setup(false), "gmail");
}

fn two_named(second: &str) -> Computer {
    let computer = Computer::new();
    computer.name_instances(&[
        ("first", "work@example.test"),
        ("second", "work@example.test 2"),
    ]);
    computer.sign_in_instance("second", second);
    computer
}

#[test]
fn two_named_one_empty_object_beside_a_home_without_a_file() {
    the_named_instance_takes_work(&two_named("{}"), "first");
}

#[test]
fn two_named_neighbour_another_account_in_the_second() {
    the_named_instance_takes_work(&two_named(&login_still_good("team")), "first");
}

fn team_beside_plus(saved_copy: bool) -> Value {
    let computer = Computer::new();
    two_workspaces(&computer, "work@example.test Team");
    let team_login = login_in("work", "team", "pinned");
    if saved_copy {
        file(
            &computer.home.join(".ccs/codex-instances/team/auth.json"),
            &team_login,
        );
    }
    let other = Computer::new();
    other.sign_in_instance("pinned", &team_login);
    let team = other.inventory()["candidates"][0]["identity"]["key"].clone();
    computer.agent(
        "codex-signin",
        json!({"action":"prepare","jobId":JOB,"identity":team,
            "email":"work@example.test","sharesTheAddress":true}),
    )
}

#[test]
fn saved_copy_is_no_login_team_signs_in_again() {
    let reply = team_beside_plus(true);
    assert_eq!(reply["status"], "ok", "{reply}");
}

#[test]
fn saved_copy_neighbour_without_the_copy() {
    let reply = team_beside_plus(false);
    assert_eq!(reply["status"], "ok", "{reply}");
}

fn ended_login_in_a_folder(an_instance_writes_there: bool) -> Vec<Value> {
    let computer = Computer::new();
    if an_instance_writes_there {
        computer.name_instances(&[("old", "Work laptop")]);
    } else {
        computer.settings(json!({}));
    }
    computer.sign_in_instance("old", &login_ended("work", "", Some(1_700_000_000)));
    file(&computer.default_login(), &login_still_good("work"));
    computer.offered("work")
}

#[test]
fn leftover_ended_login_no_instance_writes_there() {
    let offered = ended_login_in_a_folder(false);
    assert!(offered.is_empty(), "{offered:?}");
}

#[test]
fn leftover_neighbour_an_instance_writes_there() {
    assert_eq!(ended_login_in_a_folder(true).len(), 1);
}

#[test]
fn leftover_neighbour_the_terminals_ended_login_is_offered() {
    let computer = Computer::new();
    computer.name_instances(&[("mine", "Work laptop")]);
    computer.sign_in_instance("mine", &login_still_good("work"));
    file(
        &computer.default_login(),
        &login_ended("work", "", Some(1_700_000_000)),
    );
    let offered = computer.offered("work");
    assert_eq!(offered.len(), 1, "{offered:?}");
    assert_eq!(offered[0]["kind"], "terminal");
}

fn home_named_for_work_after(who: Option<&str>) -> Computer {
    let computer = Computer::new();
    computer.name_instances(&[("work", "work@example.test"), ("team", "team@example.test")]);
    if let Some(who) = who {
        the_reading_saw_it_then_it_went(
            &computer,
            &computer.instance("work").join("auth.json"),
            who,
        );
    }
    computer
}

#[test]
fn veto_work_takes_back_the_home_named_for_it() {
    the_named_instance_takes_work(&home_named_for_work_after(Some("team")), "work");
}

#[test]
fn veto_neighbour_nobody_else_was_seen_there() {
    the_named_instance_takes_work(&home_named_for_work_after(None), "work");
}

fn changed_hands(last: &str) -> Computer {
    let computer = Computer::new();
    computer.name_instances(&[("spare", "Work laptop")]);
    let auth = computer.instance("spare").join("auth.json");
    for who in ["work", "team", last] {
        the_reading_saw_it_then_it_went(&computer, &auth, who);
    }
    file(&computer.default_login(), &login_still_good("work"));
    computer
}

#[test]
fn the_last_one_seen_decides() {
    let computer = changed_hands("team");
    assert!(computer.offered("work").is_empty());
    assert_eq!(computer.offered("team").len(), 1);
    assert_eq!(sign_in_again(&computer, "work")["status"], "ok");
    assert_eq!(computer.read_instance("spare"), None);
}

#[test]
fn neighbour_work_came_back() {
    let computer = changed_hands("work");
    assert_eq!(computer.offered("work").len(), 1);
    assert!(computer.offered("team").is_empty());
    assert_eq!(sign_in_again(&computer, "work")["status"], "ok");
    assert!(computer.read_instance("spare").is_some());
}

#[test]
fn what_prepare_starts_install_finishes() {
    for held in [
        None,
        Some("{}".to_owned()),
        Some(r#"{"auth_mode":"chatgpt","tokens":null}"#.to_owned()),
        Some("{\"tokens\":".to_owned()),
        Some("[]".to_owned()),
        Some(API_KEY_LOGIN.to_owned()),
        Some(login_still_good("team")),
    ] {
        let computer = Computer::new();
        computer.name_instances(&[("spare", "work@example.test")]);
        if let Some(held) = &held {
            computer.sign_in_instance("spare", held);
        }
        let ready = computer.step("prepare", "work", NEXT_JOB)["status"] == "ok";
        let done = sign_in_again(&computer, "work")["status"] == "ok";
        assert_eq!(ready, done, "{held:?}");
        if !done {
            assert_eq!(computer.read_instance("spare"), held);
        }
    }
}

fn moved_instance(still_there_too: bool) -> Vec<Value> {
    let computer = Computer::new();
    computer.name_instances(&[("before", "Work laptop")]);
    let before = computer.instance("before").join("auth.json");
    the_reading_saw_it_then_it_went(&computer, &before, "work");
    let mut instances = vec![("after", "Work laptop")];
    if still_there_too {
        instances.push(("before", "Work laptop 2"));
    }
    computer.name_instances(&instances);
    file(&computer.default_login(), &login_still_good("work"));
    computer.offered("work")
}

#[test]
fn a_folder_the_instance_moved_away_from_is_not_offered() {
    assert!(moved_instance(false).is_empty());
}

#[test]
fn neighbour_the_folder_is_still_written() {
    assert_eq!(moved_instance(true).len(), 1);
}

fn shared_address_with_own_login_in_the_terminal(shares: bool) -> (Option<String>, String) {
    let computer = Computer::new();
    two_workspaces(&computer, "work@example.test Team");
    std::fs::remove_file(computer.instance("plus").join("auth.json")).unwrap();
    std::fs::remove_dir(computer.instance("plus")).unwrap();
    file(&computer.default_login(), &login("work", "old"));
    file(&computer.home.join("issued.json"), &login("work", "new"));
    let mut asked = json!({"action":"prepare","jobId":JOB,"identity":computer.pin("work"),
        "email":"work@example.test"});
    if shares {
        asked["sharesTheAddress"] = json!(true);
    }
    let reply = computer.agent("codex-signin", asked.clone());
    assert_eq!(reply["status"], "ok", "{reply}");
    assert!(computer.run_cli(serde_json::from_value(reply["argv"].clone()).unwrap()));
    asked["action"] = json!("install");
    let installed = computer.agent("codex-signin", asked);
    assert_eq!(installed["status"], "ok", "{installed}");
    (computer.read_instance("team"), computer.read_default())
}

#[test]
fn a_shared_address_moves_no_login_the_account_holds_elsewhere() {
    let (team, terminal) = shared_address_with_own_login_in_the_terminal(true);
    assert!(team.is_none());
    assert!(terminal == login("work", "new"));
}

#[test]
fn neighbour_an_address_of_its_own_still_goes_to_its_instance() {
    let (team, terminal) = shared_address_with_own_login_in_the_terminal(false);
    assert!(team.unwrap() == login("work", "new"));
    assert!(terminal == login("work", "old"));
}

fn while_the_code_is_open(happens: impl Fn(&Computer)) -> (Value, Option<String>) {
    let computer = Computer::new();
    computer.name_instances(&[("spare", "Work laptop")]);
    the_reading_saw_it_then_it_went(
        &computer,
        &computer.instance("spare").join("auth.json"),
        "work",
    );
    file(&computer.home.join("issued.json"), &login("work", "new"));
    let argv = computer.prepared("work", JOB);
    happens(&computer);
    assert!(computer.run_cli(argv));
    (
        computer.step("install", "work", JOB),
        computer.read_instance("spare"),
    )
}

#[test]
fn open_code_team_signs_in_meanwhile() {
    let (answer, held) = while_the_code_is_open(|computer| {
        computer.sign_in_instance("spare", &login_still_good("team"));
    });
    assert_eq!(answer["code"], "instance_missing", "{answer}");
    assert!(held.unwrap() == login_still_good("team"));
}

#[test]
fn the_code_opened_by_the_search_finishes_in_the_home_that_changed_hands() {
    let (answer, held) = while_the_code_is_open(|computer| {
        the_reading_saw_it_then_it_went(
            computer,
            &computer.instance("spare").join("auth.json"),
            "team",
        );
    });
    assert_eq!(answer["status"], "ok", "{answer}");
    assert_eq!(held, Some(login("work", "new")));
}

#[test]
fn the_code_opened_from_the_row_refuses_when_the_home_changed_hands() {
    let computer = Computer::new();
    computer.name_instances(&[("spare", "Work laptop")]);
    the_reading_saw_it_then_it_went(
        &computer,
        &computer.instance("spare").join("auth.json"),
        "work",
    );
    let key = offered_key(&computer, "t3");
    file(&computer.home.join("issued.json"), &login("work", "new"));
    let reply = computer.choose("work", &key);
    assert_eq!(reply["status"], "ok", "{reply}");
    let argv: Vec<String> = serde_json::from_value(reply["argv"].clone()).unwrap();
    assert!(computer.run_cli(argv));

    the_reading_saw_it_then_it_went(
        &computer,
        &computer.instance("spare").join("auth.json"),
        "team",
    );
    let installed = computer.agent(
        "codex-signin",
        json!({"action":"install","jobId":JOB,"identity":computer.pin("work"),
            "email":"work@example.test","homeKey":key}),
    );

    assert_eq!(installed["code"], "instance_missing", "{installed}");
    assert_eq!(computer.read_instance("spare"), None);
}

#[test]
fn open_code_a_login_without_an_email_arrives_meanwhile() {
    let arrived = other_login_without_an_email();
    let (answer, held) = while_the_code_is_open(|computer| {
        computer.sign_in_instance("spare", &arrived);
    });
    assert!(held.unwrap() == arrived, "{answer}");
}

#[test]
fn open_code_neighbour_only_a_reading_happens_meanwhile() {
    let (answer, held) = while_the_code_is_open(|computer| {
        computer.inventory();
    });
    assert_eq!(answer["status"], "ok", "{answer}");
    assert!(held.unwrap() == login("work", "new"));
}

#[test]
fn readings_at_once_leave_a_whole_memory() {
    let computer = Computer::new();
    computer.name_instances(&[("one", "one"), ("two", "two"), ("three", "three")]);
    for round in 0..12 {
        let who = if round % 2 == 0 { "work" } else { "team" };
        for name in ["one", "two", "three"] {
            computer.sign_in_instance(name, &login_still_good(who));
        }
        std::thread::scope(|scope| {
            for _ in 0..6 {
                scope.spawn(|| computer.inventory());
            }
        });
        let text = std::fs::read_to_string(computer.home.join(".ccs/codex-homes.json")).unwrap();
        let memory: Value = serde_json::from_str(&text).unwrap();
        let homes = memory["homes"].as_object().unwrap();
        assert_eq!(homes.len(), 3, "{homes:?}");
        let pin = computer.pin(who);
        assert!(homes.values().all(|home| home["identity"] == pin.as_str()));
    }
    let left: Vec<_> = std::fs::read_dir(computer.home.join(".ccs"))
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name())
        .collect();
    assert_eq!(left.len(), 1, "{left:?}");
}

fn saved_accounts_after(prefix: &str) -> Value {
    let held = json!({"auth_mode":"chatgpt","tokens":null,
        "other_sessions":[{"id":"another"}]});
    let computer = work_was_here_now("Work laptop", &format!("{prefix}{held}"));
    let answer = sign_in_again(&computer, "work");
    assert_eq!(answer["status"], "ok", "{answer}");
    let now = computer.read_instance("spare").unwrap();
    serde_json::from_str::<Value>(now.trim_start_matches('\u{feff}')).unwrap()["other_sessions"]
        .clone()
}

#[test]
fn mark_saved_accounts_behind_a_byte_order_mark_stay() {
    assert!(saved_accounts_after("\u{feff}").is_array());
}

#[test]
fn mark_neighbour_saved_accounts_without_the_mark_stay() {
    assert!(saved_accounts_after("").is_array());
}

fn refused_login_is_offered_under(data_folder: &str) -> usize {
    let computer = Computer::new();
    computer.name_instances(&[("spare", "Work laptop")]);
    let ended = 1_700_000_000;
    computer.sign_in_instance("spare", &login_ended("work", "own", Some(ended)));
    computer.remember_the_refusal(&computer.instance("spare"), ended * 1000);
    file(&computer.default_login(), &login_still_good("work"));
    let answered = computer.agent(
        "failover-inventory",
        json!({"version":1,"action":"inventory","provider":"codex",
            "homeDir":computer.home,"ccsDir":computer.home.join(data_folder)}),
    );
    answered["homes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|home| !home["offers"].as_array().unwrap().is_empty())
        .count()
}

#[test]
fn data_folder_a_refused_login_is_offered_under_another_one() {
    assert_eq!(refused_login_is_offered_under("elsewhere"), 1);
}

#[test]
fn data_folder_neighbour_the_usual_one() {
    assert_eq!(refused_login_is_offered_under(".ccs"), 1);
}

fn list_beside(held: &str) -> Value {
    let computer = Computer::new();
    computer.name_instances(&[("work", "Work laptop"), ("spare", "Spare")]);
    computer.sign_in_instance("work", &login_still_good("work"));
    computer.sign_in_instance("spare", held);
    computer.inventory()
}

#[test]
fn list_a_login_without_an_email_leaves_the_list_complete_for_the_live_dashboard() {
    let answered = list_beside(&other_login_without_an_email());
    assert!(
        answered["incompleteSelectors"].is_null(),
        "{}",
        answered["incompleteSelectors"]
    );
}

#[test]
fn list_neighbour_an_empty_object() {
    let answered = list_beside("{}");
    assert!(answered["incompleteSelectors"].is_null());
    assert!(answered["unreadable"].as_array().is_none_or(Vec::is_empty));
}

fn two_instances_on_one_folder(last: &str, asks: &str) -> Value {
    let computer = Computer::new();
    let one = computer.instance("one");
    folder(&one);
    computer.settings(json!({
        "codex_0": {"driver":"codex","displayName":"work@example.test","config":{"homePath":one}},
        "codex_1": {"driver":"codex","displayName":"team@example.test","config":{"homePath":one}},
    }));
    the_reading_saw_it_then_it_went(&computer, &one.join("auth.json"), last);
    sign_in_again(&computer, asks)
}

#[test]
fn one_folder_two_names_the_account_whose_address_is_not_the_one_seen_gets_in() {
    let answer = two_instances_on_one_folder("team", "work");
    assert_eq!(answer["status"], "ok", "{answer}");
}

fn a_free_home_beside_two_instances_on_one_folder() -> Computer {
    let computer = Computer::new();
    let one = computer.instance("one");
    folder(&one);
    computer.settings(json!({
        "codex_0": {"driver":"codex","displayName":"work@example.test","config":{"homePath":one}},
        "codex_1": {"driver":"codex","displayName":"team@example.test","config":{"homePath":one}},
        "codex_2": {"driver":"codex","displayName":"Spare","config":{"homePath":computer.instance("spare")}},
    }));
    folder(&computer.instance("spare"));
    the_reading_saw_it_then_it_went(&computer, &one.join("auth.json"), "team");
    computer
}

#[test]
fn neighbour_one_folder_two_names_a_free_home_nobody_was_seen_in_is_taken_first() {
    let computer = a_free_home_beside_two_instances_on_one_folder();
    let answer = sign_in_again(&computer, "work");
    assert_eq!(answer["status"], "ok", "{answer}");
    assert_eq!(computer.read_instance("spare"), Some(login("work", "new")));
    assert_eq!(computer.read_instance("one"), None);
}

#[test]
fn neighbour_one_folder_two_names_with_its_own_login_in_the_terminal_the_terminal_is_taken() {
    let computer = a_free_home_beside_two_instances_on_one_folder();
    file(&computer.default_login(), &login_still_good("work"));

    let answer = sign_in_again(&computer, "work");

    assert_eq!(answer["status"], "ok", "{answer}");
    assert_eq!(
        std::fs::read_to_string(computer.default_login()).unwrap(),
        login("work", "new")
    );
    assert_eq!(computer.read_instance("one"), None);
}

#[test]
fn one_folder_two_names_neighbour_the_last_account_gets_in() {
    let answer = two_instances_on_one_folder("team", "team");
    assert_eq!(answer["status"], "ok", "{answer}");
}

fn a_folder_where_the_login_belongs(it_is_a_folder: bool) -> (Value, Value) {
    let computer = Computer::new();
    computer.name_instances(&[("spare", "work@example.test")]);
    if it_is_a_folder {
        folder(&computer.instance("spare").join("auth.json/kept"));
    }
    (
        computer.step("prepare", "work", NEXT_JOB)["status"].clone(),
        sign_in_again(&computer, "work")["status"].clone(),
    )
}

#[test]
fn folder_named_like_the_login_starts_nothing_it_cannot_finish() {
    let (prepared, installed) = a_folder_where_the_login_belongs(true);
    assert_eq!(prepared, installed);
}

#[test]
fn folder_neighbour_nothing_there() {
    let (prepared, installed) = a_folder_where_the_login_belongs(false);
    assert_eq!((prepared, installed), (json!("ok"), json!("ok")));
}

fn a_workspace_of_works_address_was_seen_in_the_home_named_for_work() -> Computer {
    let computer = Computer::new();
    computer.name_instances(&[("spare", "work@example.test")]);
    file(
        &computer.instance("spare").join("auth.json"),
        &login_in("work", "team", "own"),
    );
    computer.inventory();
    std::fs::remove_file(computer.instance("spare").join("auth.json")).unwrap();
    computer
}

#[test]
fn a_home_named_for_the_account_takes_it_back_from_a_workspace_of_its_address() {
    let computer = a_workspace_of_works_address_was_seen_in_the_home_named_for_work();
    let answer = sign_in_again(&computer, "work");
    assert_eq!(answer["status"], "ok", "{answer}");
    assert_eq!(computer.read_instance("spare"), Some(login("work", "new")));
}

#[test]
fn neighbour_a_free_home_nobody_else_was_seen_in_is_taken_first() {
    let computer = Computer::new();
    computer.name_instances(&[("spare", "work@example.test"), ("other", "Spare")]);
    file(
        &computer.instance("spare").join("auth.json"),
        &login_in("work", "team", "own"),
    );
    computer.inventory();
    std::fs::remove_file(computer.instance("spare").join("auth.json")).unwrap();
    folder(&computer.instance("other"));

    let answer = sign_in_again(&computer, "work");

    assert_eq!(answer["status"], "ok", "{answer}");
    assert_eq!(computer.read_instance("other"), Some(login("work", "new")));
    assert_eq!(computer.read_instance("spare"), None);
}

#[test]
fn neighbour_with_its_own_login_in_the_terminal_the_terminal_is_taken() {
    let computer = a_workspace_of_works_address_was_seen_in_the_home_named_for_work();
    file(&computer.default_login(), &login_still_good("work"));

    let answer = sign_in_again(&computer, "work");

    assert_eq!(answer["status"], "ok", "{answer}");
    assert_eq!(
        std::fs::read_to_string(computer.default_login()).unwrap(),
        login("work", "new")
    );
    assert_eq!(computer.read_instance("spare"), None);
}

#[test]
fn two_seen_neighbour_two_homes_and_no_name_start_nothing() {
    let computer = Computer::new();
    computer.name_instances(&[("first", "Laptop"), ("second", "Spare")]);
    for name in ["first", "second"] {
        the_reading_saw_it_then_it_went(
            &computer,
            &computer.instance(name).join("auth.json"),
            "work",
        );
    }
    let answer = sign_in_again(&computer, "work");
    assert_eq!(answer["code"], "instance_missing", "{answer}");
}

fn one_folder(first: &str, second: Option<&str>, prepare: impl Fn(&Computer, &Path)) -> Value {
    let computer = Computer::new();
    let one = computer.instance("one");
    folder(&one);
    let mut entries = serde_json::Map::new();
    entries.insert(
        "codex_0".into(),
        json!({"driver":"codex","displayName":first,"config":{"homePath":one}}),
    );
    if let Some(second) = second {
        entries.insert(
            "codex_1".into(),
            json!({"driver":"codex","displayName":second,"config":{"homePath":one}}),
        );
    }
    computer.settings(Value::Object(entries));
    prepare(&computer, &one.join("auth.json"));
    sign_in_again(&computer, "work")
}

#[test]
fn lead_two_unnamed_instances_on_one_folder_are_one_home() {
    let answer = one_folder("Laptop", Some("Spare"), |_, _| {});
    assert_eq!(answer["status"], "ok", "{answer}");
}

#[test]
fn lead_two_instances_named_for_work_on_one_folder_are_one_home() {
    let answer = one_folder(
        "work@example.test",
        Some("work@example.test (second)"),
        |_, _| {},
    );
    assert_eq!(answer["status"], "ok", "{answer}");
}

#[test]
fn lead_two_instances_named_for_work_on_one_emptied_folder_are_one_home() {
    let answer = one_folder(
        "work@example.test",
        Some("work@example.test (second)"),
        |_, path| file(path, "{}"),
    );
    assert_eq!(answer["status"], "ok", "{answer}");
}

#[test]
fn lead_two_unnamed_instances_on_one_folder_work_was_seen_in_are_one_home() {
    let answer = one_folder("Laptop", Some("Spare"), |computer, path| {
        the_reading_saw_it_then_it_went(computer, path, "work")
    });
    assert_eq!(answer["status"], "ok", "{answer}");
}

#[test]
fn lead_one_named_and_one_unnamed_instance_on_one_folder_are_one_home() {
    let answer = one_folder("work@example.test", Some("Spare"), |_, _| {});
    assert_eq!(answer["status"], "ok", "{answer}");
}

#[test]
fn lead_one_unnamed_instance_on_its_own_folder_is_one_home() {
    let answer = one_folder("Laptop", None, |_, _| {});
    assert_eq!(answer["status"], "ok", "{answer}");
}

#[test]
fn lead_one_instance_named_for_work_on_its_own_folder_is_one_home() {
    let answer = one_folder("work@example.test", None, |_, _| {});
    assert_eq!(answer["status"], "ok", "{answer}");
}

#[test]
fn lead_another_accounts_name_and_a_spare_on_one_folder_hold_work() {
    let answer = one_folder("team@example.test", Some("Spare"), |_, _| {});
    assert_eq!(answer["status"], "ok", "{answer}");
}

#[test]
fn lead_two_folders_one_written_by_two_instances_the_named_one_is_taken() {
    let computer = Computer::new();
    let shared = computer.instance("shared");
    let named = computer.instance("named");
    folder(&shared);
    folder(&named);
    computer.settings(json!({
        "codex_0": {"driver":"codex","displayName":"Laptop","config":{"homePath":shared}},
        "codex_1": {"driver":"codex","displayName":"Spare","config":{"homePath":shared}},
        "codex_2": {"driver":"codex","displayName":"work@example.test",
            "config":{"homePath":named}},
    }));

    let answer = sign_in_again(&computer, "work");

    assert_eq!(answer["status"], "ok", "{answer}");
    assert_eq!(
        std::fs::read_to_string(named.join("auth.json")).unwrap(),
        login("work", "new")
    );
    assert!(!shared.join("auth.json").exists());
}

#[test]
fn lead_the_terminal_folder_named_once_as_a_tilde_path_and_once_as_an_empty_one() {
    let computer = Computer::new();
    folder(&computer.home.join(".codex"));
    computer.settings(json!({
        "codex_0": {"driver":"codex","displayName":"Laptop","config":{"homePath":"~/.codex"}},
        "codex_1": {"driver":"codex","displayName":"Spare","config":{"homePath":""}},
    }));

    let answer = sign_in_again(&computer, "work");

    assert_eq!(answer["status"], "ok", "{answer}");
    assert_eq!(computer.read_default(), login("work", "new"));
}
