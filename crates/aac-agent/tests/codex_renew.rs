//! The `codex-renew` verb against invented logins and a stand-in `codex` program.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used)]
use aac_core::sha256_hex;
use serde_json::{Value, json};
use std::{
    io::Write,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Command, Stdio},
};

const ACCOUNT: &str = "acct-work-1";
const EMAIL: &str = "work@example.test";
const OTHER: &str = "acct-other-9";
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
const NOW: i64 = 1_800_000_000_000;
const LIMIT: std::time::Duration = std::time::Duration::from_secs(2);

fn stamp(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .unwrap()
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn real_now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

fn jwt(claims: Value) -> String {
    use base64::Engine;
    format!(
        "e30.{}.c2ln",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(claims.to_string())
    )
}

fn identity(account: &str) -> String {
    sha256_hex(serde_json::to_vec(&json!(["codex", [account, null, null, null, EMAIL]])).unwrap())
}

fn stand_in(
    mode_file: &str,
    launches: &str,
    seen: &str,
    grandchild: &str,
    ends_at: i64,
    refreshed: &str,
) -> String {
    format!(
        r#"#!/usr/bin/python3
import base64, json, os, sys, time

home = os.environ['CODEX_HOME']
auth_path = os.path.join(home, 'auth.json')
mode = open({mode:?}).read().strip()
with open({launches:?}, 'a') as log:
    log.write(mode + '\n')
with open({seen:?}, 'a') as log:
    log.write(json.dumps({{'home': home, 'real': os.path.realpath(auth_path)}}) + '\n')

def b64(value):
    return base64.urlsafe_b64encode(json.dumps(value).encode()).decode().rstrip('=')

def renew_to(account):
    with open(auth_path) as handle:
        current = json.load(handle)
    current['tokens']['access_token'] = 'e30.' + b64({{'exp': {seconds}}}) + '.c2ln'
    current['tokens']['id_token'] = 'e30.' + b64({{'email': {email:?}, 'https://api.openai.com/auth': {{'chatgpt_account_id': account}}}}) + '.c2ln'
    current['last_refresh'] = {refreshed:?}
    with open(auth_path, 'w') as handle:
        json.dump(current, handle)

if mode == 'renew':
    renew_to({account:?})
elif mode == 'other':
    renew_to({other:?})
elif mode == 'silent':
    renew_to({account:?})
    time.sleep(120)
elif mode == 'hang':
    import subprocess
    child = subprocess.Popen(['sleep', '300'])
    with open({grandchild:?}, 'w') as handle:
        handle.write(str(child.pid))
    time.sleep(300)
elif mode == 'slow':
    time.sleep(1)
    renew_to({account:?})

for line in sys.stdin:
    request = json.loads(line)
    if 'id' not in request:
        continue
    if request['method'] == 'getAuthStatus':
        token = None if mode == 'refuse' else 'x'
        answer = {{'authMethod': 'chatgpt', 'authToken': token}}
    else:
        answer = {{}}
    print(json.dumps({{'id': request['id'], 'result': answer}}), flush=True)
"#,
        mode = mode_file,
        launches = launches,
        seen = seen,
        grandchild = grandchild,
        seconds = ends_at / 1000,
        email = EMAIL,
        refreshed = refreshed,
        account = ACCOUNT,
        other = OTHER,
    )
}

struct Fixture {
    _dir: tempfile::TempDir,
    home: PathBuf,
    xdg: PathBuf,
    folder: PathBuf,
    mode: PathBuf,
    launches: PathBuf,
    seen: PathBuf,
    grandchild: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("vm-home");
        let xdg = dir.path().join("xdg");
        let folder = home.join(".codex-t3").join("work");
        for path in [&home, &xdg, &folder, &home.join(".local").join("bin")] {
            std::fs::create_dir_all(path).unwrap();
        }
        std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::set_permissions(&xdg, std::fs::Permissions::from_mode(0o700)).unwrap();
        Self {
            mode: dir.path().join("mode.txt"),
            launches: dir.path().join("launches.txt"),
            seen: dir.path().join("seen.txt"),
            grandchild: dir.path().join("grandchild.txt"),
            _dir: dir,
            home,
            xdg,
            folder,
        }
    }

    fn script(&self, ends_at: i64, refreshed: &str) -> String {
        stand_in(
            &self.mode.to_string_lossy(),
            &self.launches.to_string_lossy(),
            &self.seen.to_string_lossy(),
            &self.grandchild.to_string_lossy(),
            ends_at,
            refreshed,
        )
    }

    fn login(&self) -> PathBuf {
        self.folder.join("auth.json")
    }

    fn write_login(&self, account: &str, ends_at: i64, refreshed: i64, auth_mode: &str) -> String {
        self.write_login_with(
            &self.folder,
            account,
            ends_at,
            refreshed,
            auth_mode,
            "SYNTHETIC-NEVER-EXPOSE-REFRESH",
        )
    }

    fn write_login_with(
        &self,
        folder: &std::path::Path,
        account: &str,
        ends_at: i64,
        refreshed: i64,
        auth_mode: &str,
        refresh: &str,
    ) -> String {
        std::fs::create_dir_all(folder).unwrap();
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700)).unwrap();
        let login = folder.join("auth.json");
        let auth = json!({
            "auth_mode": auth_mode,
            "tokens": {
                "id_token": jwt(json!({
                    "email": EMAIL,
                    "https://api.openai.com/auth": {"chatgpt_account_id": account}
                })),
                "access_token": jwt(json!({"exp": ends_at / 1000})),
                "refresh_token": refresh,
                "account_id": account,
            },
            "last_refresh": stamp(refreshed),
        });
        let bytes = auth.to_string();
        std::fs::write(&login, &bytes).unwrap();
        std::fs::set_permissions(&login, std::fs::Permissions::from_mode(0o600)).unwrap();
        bytes
    }

    fn write_beside(&self, name: &str, bytes: &str) {
        let folder = self.home.join(".codex-t3").join(name);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap();
        let login = folder.join("auth.json");
        std::fs::write(&login, bytes).unwrap();
        std::fs::set_permissions(&login, std::fs::Permissions::from_mode(0o600)).unwrap();
    }

    fn install(&self, mode: &str, ends_at: i64, refreshed: &str) {
        std::fs::write(&self.mode, mode).unwrap();
        aac_test_support::write_executable(
            self.home.join(".local").join("bin").join("codex"),
            self.script(ends_at, refreshed),
            0o755,
        )
        .unwrap();
    }

    fn request(&self) -> Value {
        json!({"pinIdentity": identity(ACCOUNT), "pinEmail": EMAIL})
    }

    fn ask(&self, request: &Value, now: i64) -> Value {
        self.ask_within(request, now, LIMIT)
    }

    fn ask_within(&self, request: &Value, now: i64, limit: std::time::Duration) -> Value {
        aac_agent::codex_renew::handle_at(
            request,
            &self.home,
            Some(&self.xdg),
            Some(std::ffi::OsStr::new("/usr/bin:/bin")),
            now,
            limit,
        )
    }

    fn launched(&self) -> usize {
        std::fs::read_to_string(&self.launches)
            .map(|text| text.lines().count())
            .unwrap_or(0)
    }

    fn answers(&self) -> Vec<Value> {
        std::fs::read_to_string(&self.seen)
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
}

#[test]
fn a_login_inside_the_lead_is_renewed_and_then_left_alone() {
    let fixture = Fixture::new();
    let before = fixture.write_login(ACCOUNT, NOW + 2 * DAY_MS, NOW - 8 * DAY_MS, "chatgpt");
    fixture.install("renew", NOW + 10 * DAY_MS, &stamp(NOW));

    let answer = fixture.ask(&fixture.request(), NOW);
    assert_eq!(answer["outcome"], "renewed", "{answer}");
    assert_eq!(
        answer["endsAt"].as_i64(),
        Some(NOW + 10 * DAY_MS),
        "{answer}"
    );
    assert_eq!(fixture.launched(), 1);
    assert_ne!(std::fs::read_to_string(fixture.login()).unwrap(), before);
    let file = std::fs::metadata(fixture.login()).unwrap();
    assert!(file.is_file(), "the instance login stays a regular file");
    assert_eq!(file.permissions().mode() & 0o777, 0o600);

    let again = fixture.ask(&fixture.request(), NOW);
    assert_eq!(again["outcome"], "not-due", "{again}");
    assert_eq!(fixture.launched(), 1, "nothing starts while nothing is due");
}

#[test]
fn a_login_far_from_its_end_starts_no_program() {
    let fixture = Fixture::new();
    fixture.write_login(ACCOUNT, NOW + 4 * DAY_MS, NOW - DAY_MS, "chatgpt");
    fixture.install("renew", NOW + 10 * DAY_MS, &stamp(NOW));

    let answer = fixture.ask(&fixture.request(), NOW);
    assert_eq!(answer["outcome"], "not-due", "{answer}");
    assert_eq!(
        answer["endsAt"].as_i64(),
        Some(NOW + 4 * DAY_MS),
        "{answer}"
    );
    assert_eq!(fixture.launched(), 0);
}

#[test]
fn a_refused_refresh_is_signed_out_and_not_tried_again() {
    let fixture = Fixture::new();
    let before = fixture.write_login(ACCOUNT, NOW + DAY_MS, NOW - 9 * DAY_MS, "chatgpt");
    fixture.install("refuse", NOW + 10 * DAY_MS, &stamp(NOW));

    let answer = fixture.ask(&fixture.request(), NOW);
    assert_eq!(answer["outcome"], "signed-out", "{answer}");
    assert_eq!(answer["endsAt"].as_i64(), Some(NOW + DAY_MS), "{answer}");
    assert_eq!(fixture.launched(), 1);

    let again = fixture.ask(&fixture.request(), NOW + 60_000);
    assert_eq!(again["outcome"], "signed-out", "{again}");
    assert_eq!(fixture.launched(), 1, "signed out is not tried again");
    assert_eq!(
        std::fs::read_to_string(fixture.login()).unwrap(),
        before,
        "a refusal leaves the instance login byte for byte"
    );
}

#[test]
fn a_changed_login_is_tried_again_after_a_refusal() {
    let fixture = Fixture::new();
    fixture.write_login(ACCOUNT, NOW + DAY_MS, NOW - 9 * DAY_MS, "chatgpt");
    fixture.install("refuse", NOW + 10 * DAY_MS, &stamp(NOW));
    assert_eq!(
        fixture.ask(&fixture.request(), NOW)["outcome"],
        "signed-out"
    );
    assert_eq!(fixture.launched(), 1);

    fixture.write_login(ACCOUNT, NOW + DAY_MS, NOW - 3_600_000, "chatgpt");
    fixture.ask(&fixture.request(), NOW + 60_000);
    assert_eq!(fixture.launched(), 2, "a changed login is tried again");
}

#[test]
fn a_server_that_never_answers_but_wrote_the_login_is_a_renewal() {
    let fixture = Fixture::new();
    fixture.write_login(ACCOUNT, NOW + DAY_MS, NOW - 9 * DAY_MS, "chatgpt");
    fixture.install("silent", NOW + 9 * DAY_MS, &stamp(NOW));

    let answer = fixture.ask(&fixture.request(), NOW);
    assert_eq!(answer["outcome"], "renewed", "{answer}");
    assert_eq!(fixture.launched(), 1);
}

#[test]
fn a_server_that_hangs_without_writing_leaves_the_login_byte_for_byte() {
    let fixture = Fixture::new();
    let before = fixture.write_login(ACCOUNT, NOW + DAY_MS, NOW - 9 * DAY_MS, "chatgpt");
    fixture.install("hang", NOW + 9 * DAY_MS, &stamp(NOW));

    let answer = fixture.ask(&fixture.request(), NOW);
    assert_eq!(answer["outcome"], "failed", "{answer}");
    assert_eq!(answer["reason"], "no-answer", "{answer}");
    assert_eq!(fixture.launched(), 1);
    assert_eq!(std::fs::read_to_string(fixture.login()).unwrap(), before);
}

#[test]
fn nothing_of_the_program_survives_a_timeout() {
    let fixture = Fixture::new();
    fixture.write_login(ACCOUNT, NOW + DAY_MS, NOW - 9 * DAY_MS, "chatgpt");
    fixture.install("hang", NOW + 9 * DAY_MS, &stamp(NOW));

    assert_eq!(fixture.ask(&fixture.request(), NOW)["outcome"], "failed");
    let grandchild: u32 = std::fs::read_to_string(&fixture.grandchild)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let mut ended = false;
    for _ in 0..40 {
        if aac_files::process::is_dead(grandchild) {
            ended = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(ended, "the program's own child outlived the call");
    let homes: Vec<_> = std::fs::read_dir(&fixture.xdg)
        .unwrap()
        .filter_map(Result::ok)
        .flat_map(|entry| std::fs::read_dir(entry.path()).into_iter().flatten())
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("aac-codex-reset-"))
        .collect();
    assert!(
        homes.is_empty(),
        "a temporary home was left behind: {homes:?}"
    );
}

#[test]
fn the_limit_ends_a_program_that_says_nothing() {
    let fixture = Fixture::new();
    fixture.write_login(ACCOUNT, NOW + DAY_MS, NOW - 9 * DAY_MS, "chatgpt");
    fixture.install("hang", NOW + 9 * DAY_MS, &stamp(NOW));

    let asked = std::time::Instant::now();
    let answer = fixture.ask_within(&fixture.request(), NOW, std::time::Duration::from_secs(2));
    let took = asked.elapsed();
    assert_eq!(answer["reason"], "no-answer", "{answer}");
    assert!(took >= LIMIT, "took {took:?}");
    assert!(
        took < LIMIT + std::time::Duration::from_secs(3),
        "took {took:?}"
    );
    let grandchild: u32 = std::fs::read_to_string(&fixture.grandchild)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let mut ended = false;
    for _ in 0..40 {
        if aac_files::process::is_dead(grandchild) {
            ended = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(ended, "the program outlived its limit");
}

#[test]
fn a_refused_reading_is_renewed_although_days_are_left() {
    let fixture = Fixture::new();
    fixture.write_login(ACCOUNT, NOW + 5 * DAY_MS, NOW - DAY_MS, "chatgpt");
    fixture.install("renew", NOW + 10 * DAY_MS, &stamp(NOW));

    let plain = fixture.ask(&fixture.request(), NOW);
    assert_eq!(plain["outcome"], "not-due", "{plain}");
    assert_eq!(fixture.launched(), 0);

    let mut request = fixture.request();
    request["refused"] = json!(true);
    let asked = fixture.ask(&request, NOW);
    assert_eq!(asked["outcome"], "renewed", "{asked}");
    assert_eq!(fixture.launched(), 1);
}

#[test]
fn a_login_beside_tokens_without_an_account_is_still_renewed() {
    let fixture = Fixture::new();
    fixture.write_login(ACCOUNT, NOW + DAY_MS, NOW - 9 * DAY_MS, "chatgpt");
    fixture.write_beside(
        "spare",
        r#"{"auth_mode":"chatgpt","tokens":{"refresh_token":"theirs"}}"#,
    );
    fixture.install("renew", NOW + 10 * DAY_MS, &stamp(NOW));

    let answer = fixture.ask(&fixture.request(), NOW);

    assert_eq!(answer["outcome"], "renewed", "{answer}");
    assert_eq!(fixture.launched(), 1);
}

#[test]
fn a_login_beside_an_empty_object_is_still_renewed() {
    let fixture = Fixture::new();
    fixture.write_login(ACCOUNT, NOW + DAY_MS, NOW - 9 * DAY_MS, "chatgpt");
    fixture.write_beside("spare", "{}");
    fixture.install("renew", NOW + 10 * DAY_MS, &stamp(NOW));

    let answer = fixture.ask(&fixture.request(), NOW);

    assert_eq!(answer["outcome"], "renewed", "{answer}");
    assert_eq!(fixture.launched(), 1);
}

#[test]
fn a_login_beside_a_cut_off_login_is_not_renewed() {
    let fixture = Fixture::new();
    let before = fixture.write_login(ACCOUNT, NOW + DAY_MS, NOW - 9 * DAY_MS, "chatgpt");
    fixture.write_beside("spare", "{\"tokens\":");
    fixture.install("renew", NOW + 10 * DAY_MS, &stamp(NOW));

    let answer = fixture.ask(&fixture.request(), NOW);

    assert_eq!(answer["outcome"], "failed", "{answer}");
    assert_eq!(answer["reason"], "not-listed", "{answer}");
    assert_eq!(fixture.launched(), 0);
    assert_eq!(std::fs::read_to_string(fixture.login()).unwrap(), before);
}

#[test]
fn the_claims_lookup_beside_a_cut_off_login_is_not_listed() {
    let fixture = Fixture::new();
    fixture.write_login(ACCOUNT, NOW + 9 * DAY_MS, NOW - DAY_MS, "chatgpt");
    fixture.write_beside("spare", "{\"tokens\":");
    let ccs = fixture.home.join(".ccs");

    let found = aac_agent::codex_tool_login(&fixture.home, &ccs, &identity(ACCOUNT));

    assert_eq!(found, aac_agent::ToolLogin::NotListed);
}

#[test]
fn the_pick_is_the_t3_instance_when_the_computer_also_has_its_own_codex_home() {
    let fixture = Fixture::new();
    fixture.write_login_with(
        &fixture.home.join(".codex"),
        ACCOUNT,
        NOW + 2 * DAY_MS,
        NOW - 8 * DAY_MS,
        "chatgpt",
        "SYNTHETIC-OWN-CODEX",
    );
    fixture.write_login(ACCOUNT, NOW + 2 * DAY_MS, NOW - 8 * DAY_MS, "chatgpt");

    let ccs = fixture.home.join(".ccs");
    let aac_agent::ToolLogin::Found(found) =
        aac_agent::codex_tool_login(&fixture.home, &ccs, &identity(ACCOUNT))
    else {
        panic!("a login of the identity is there");
    };
    assert_eq!(found.folder, fixture.folder, "the T3 instance is the login");
    assert_eq!(found.email, EMAIL);
}

#[test]
fn the_pick_is_the_own_codex_home_when_that_is_the_only_login() {
    let fixture = Fixture::new();
    let own = fixture.home.join(".codex");
    fixture.write_login_with(
        &own,
        ACCOUNT,
        NOW + 2 * DAY_MS,
        NOW - 8 * DAY_MS,
        "chatgpt",
        "SYNTHETIC-OWN-CODEX",
    );

    let ccs = fixture.home.join(".ccs");
    let aac_agent::ToolLogin::Found(found) =
        aac_agent::codex_tool_login(&fixture.home, &ccs, &identity(ACCOUNT))
    else {
        panic!("the computer's own login is there");
    };
    assert_eq!(found.folder, own);
}

fn inventory(home: &std::path::Path, ccs: &std::path::Path, provider: &str) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_aac-agent"))
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut frame = json!({
        "protocol": 1,
        "verb": "failover-inventory",
        "id": "inventory-fixture",
        "deadlineMs": 15_000,
        "args": {
            "version": 1,
            "action": "inventory",
            "provider": provider,
            "homeDir": home.to_string_lossy(),
            "ccsDir": ccs.to_string_lossy(),
        },
    })
    .to_string();
    frame.push('\n');
    child
        .stdin
        .take()
        .unwrap()
        .write_all(frame.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    text.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|event| event["type"] == "result")
        .unwrap_or_else(|| panic!("{text}"))["value"]
        .clone()
}

fn write_settings(home: &std::path::Path, driver: &str, home_path: &str) {
    let dir = home.join(".t3").join("userdata");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("settings.json"),
        json!({"providerInstances":{"instance":{"driver":driver,"config":{"homePath":home_path}}}})
            .to_string(),
    )
    .unwrap();
}

fn write_claude(home: &std::path::Path) {
    write_claude_login(
        home,
        &home.join(".claude"),
        "11111111-1111-1111-1111-111111111111",
        "claude@example.test",
    );
}

fn write_claude_login(
    home: &std::path::Path,
    folder: &std::path::Path,
    account: &str,
    address: &str,
) {
    std::fs::create_dir_all(folder).unwrap();
    let metadata = if folder == home.join(".claude") {
        home.join(".claude.json")
    } else {
        folder.join(".claude.json")
    };
    std::fs::write(
        metadata,
        json!({"oauthAccount":{
            "accountUuid":account,
            "organizationUuid":"22222222-2222-2222-2222-222222222222",
            "emailAddress":address}})
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        folder.join(".credentials.json"),
        json!({"claudeAiOauth":{
            "accessToken":"SYNTHETIC-CLAUDE-NEVER-EXPOSE",
            "subscriptionType":"max",
            "expiresAt":9000000000000_i64}})
        .to_string(),
    )
    .unwrap();
}

fn write_instances(home: &std::path::Path, driver: &str, paths: &[&str]) {
    let dir = home.join(".t3").join("userdata");
    std::fs::create_dir_all(&dir).unwrap();
    let entries: serde_json::Map<String, Value> = paths
        .iter()
        .enumerate()
        .map(|(index, path)| {
            (
                format!("instance_{index}"),
                json!({"driver":driver,"config":{"homePath":path}}),
            )
        })
        .collect();
    std::fs::write(
        dir.join("settings.json"),
        json!({"providerInstances": entries}).to_string(),
    )
    .unwrap();
}

#[test]
fn a_t3_instance_on_the_own_codex_home_keeps_both_selectors_and_is_one_entry() {
    let fixture = Fixture::new();
    fixture.write_login_with(
        &fixture.home.join(".codex"),
        ACCOUNT,
        NOW + 2 * DAY_MS,
        NOW - 8 * DAY_MS,
        "chatgpt",
        "SYNTHETIC-OWN-CODEX",
    );
    write_settings(&fixture.home, "codex", "~/.codex");

    let answer = inventory(&fixture.home, &fixture.home.join(".ccs"), "codex");
    let rows = answer["candidates"].as_array().cloned().unwrap_or_default();
    assert_eq!(rows.len(), 1, "one file, one row: {answer}");
    let mut selectors: Vec<String> = rows[0]["selectors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    selectors.sort();
    assert_eq!(
        selectors,
        ["codex-profile:default", "discover", "t3"],
        "{answer}"
    );
    let logins = answer["logins"].as_array().cloned().unwrap_or_default();
    assert_eq!(logins.len(), 1, "one file, one entry: {answer}");
    assert_eq!(logins[0]["locator"], rows[0]["locator"], "{answer}");
}

#[test]
fn on_t3s_settings_a_refused_renewal_is_the_shadow_home_in_both_hash_orders() {
    for shadow_sorts_first in [true, false] {
        let mut fixture = Fixture::new();
        let shadow = aac_test_support::t3_shadow_name(&fixture.home, shadow_sorts_first, |bytes| {
            sha256_hex(bytes)
        });
        std::fs::remove_dir(&fixture.folder).unwrap();
        fixture.folder = fixture.home.join(".codex-t3").join(&shadow);
        let settings = fixture.home.join(".t3/userdata");
        std::fs::create_dir_all(&settings).unwrap();
        std::fs::write(
            settings.join("settings.json"),
            aac_test_support::t3_codex_settings(&[(&shadow, EMAIL), (&shadow, "Second name")]),
        )
        .unwrap();
        let own = fixture.home.join(".codex");
        let shared = fixture.write_login_with(
            &own,
            ACCOUNT,
            NOW + 9 * DAY_MS,
            NOW - DAY_MS,
            "chatgpt",
            "SYNTHETIC-OWN-CODEX",
        );
        let before = fixture.write_login(ACCOUNT, NOW + 9 * DAY_MS, NOW - DAY_MS, "chatgpt");
        fixture.install("renew", NOW + 20 * DAY_MS, &stamp(NOW));

        let answer = inventory(&fixture.home, &fixture.home.join(".ccs"), "codex");
        let logins = answer["logins"].as_array().cloned().unwrap_or_default();
        assert_eq!(logins.len(), 2, "one entry per file: {answer}");
        let first = logins[0]["locator"].as_str().unwrap();
        let second = logins[1]["locator"].as_str().unwrap();
        assert_eq!(first < second, shadow_sorts_first, "{answer}");

        let mut request = fixture.request();
        request["refused"] = json!(true);
        let asked = fixture.ask(&request, NOW);

        assert_eq!(asked["outcome"], "renewed", "{asked}");
        assert_eq!(fixture.launched(), 1, "{asked}");
        assert_ne!(std::fs::read_to_string(fixture.login()).unwrap(), before);
        assert_eq!(
            std::fs::read_to_string(own.join("auth.json")).unwrap(),
            shared
        );
    }
}

#[test]
fn the_claude_reading_lists_the_shared_folder_first_whether_or_not_an_instance_writes_it() {
    let fixture = Fixture::new();
    write_claude(&fixture.home);
    write_claude_login(
        &fixture.home,
        &fixture.home.join(".claude-t3/own"),
        "44444444-4444-4444-4444-444444444444",
        "own@example.test",
    );
    write_claude_login(
        &fixture.home,
        &fixture.home.join(".claude-t3/party"),
        "33333333-3333-3333-3333-333333333333",
        "party@example.test",
    );
    write_instances(
        &fixture.home,
        "claudeAgent",
        &["~/.claude", "~/.claude-t3/own"],
    );

    let answer = inventory(&fixture.home, &fixture.home.join(".ccs"), "claude");

    assert_eq!(
        order_of(&answer),
        [
            "claude@example.test",
            "own@example.test",
            "party@example.test"
        ],
        "{answer}"
    );
}

fn order_of(answer: &Value) -> Vec<&str> {
    answer["candidates"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| row["email"].as_str())
        .collect()
}

#[test]
fn a_t3_instance_on_the_own_claude_home_keeps_its_selector_and_gets_no_list() {
    let fixture = Fixture::new();
    write_claude(&fixture.home);
    write_settings(&fixture.home, "claudeAgent", "~/.claude");

    let answer = inventory(&fixture.home, &fixture.home.join(".ccs"), "claude");
    assert!(answer.get("logins").is_none(), "{answer}");
    let rows = answer["candidates"].as_array().cloned().unwrap_or_default();
    assert_eq!(rows.len(), 1, "one file, one row: {answer}");
    let mut selectors: Vec<String> = rows[0]["selectors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    selectors.sort();
    assert_eq!(
        selectors,
        ["claude-profile:default", "discover", "t3"],
        "{answer}"
    );
    let text = answer.to_string();
    assert!(!text.contains("SYNTHETIC"), "{text}");
}

#[test]
fn every_login_of_the_identity_on_this_computer_is_renewed_one_after_another() {
    let fixture = Fixture::new();
    let second = fixture.home.join(".codex-t3").join("second");
    fixture.write_login_with(
        &second,
        ACCOUNT,
        NOW + 2 * DAY_MS,
        NOW - 8 * DAY_MS,
        "chatgpt",
        "SYNTHETIC-SECOND-HOME",
    );
    fixture.write_login(ACCOUNT, NOW + 2 * DAY_MS, NOW - 8 * DAY_MS, "chatgpt");
    fixture.install("renew", NOW + 10 * DAY_MS, &stamp(NOW));

    let answer = fixture.ask(&fixture.request(), NOW);
    assert_eq!(answer["outcome"], "renewed", "{answer}");
    let rows = answer["logins"].as_array().cloned().unwrap_or_default();
    assert_eq!(rows.len(), 2, "{answer}");
    assert!(
        rows.iter().all(|row| row["outcome"] == "renewed"),
        "{answer}"
    );
    assert_eq!(fixture.launched(), 2, "{answer}");
    let text = answer.to_string();
    assert!(!text.contains("auth.json"), "{text}");
    assert!(!text.contains(".codex-t3"), "{text}");
    assert!(!text.contains("SYNTHETIC"), "{text}");
}

#[test]
fn a_login_another_home_shares_is_not_renewed() {
    let fixture = Fixture::new();
    let second = fixture.home.join(".codex-t3").join("second");
    let shared = fixture.write_login_with(
        &second,
        ACCOUNT,
        NOW + 2 * DAY_MS,
        NOW - 8 * DAY_MS,
        "chatgpt",
        "SYNTHETIC-NEVER-EXPOSE-REFRESH",
    );
    let before = fixture.write_login(ACCOUNT, NOW + 2 * DAY_MS, NOW - 8 * DAY_MS, "chatgpt");
    fixture.install("renew", NOW + 10 * DAY_MS, &stamp(NOW));

    let answer = fixture.ask(&fixture.request(), NOW);
    assert_eq!(answer["outcome"], "failed", "{answer}");
    assert_eq!(answer["reason"], "shared", "{answer}");
    assert_eq!(fixture.launched(), 0, "nothing is spent twice");
    assert_eq!(std::fs::read_to_string(fixture.login()).unwrap(), before);
    assert_eq!(
        std::fs::read_to_string(second.join("auth.json")).unwrap(),
        shared
    );
}

#[test]
fn a_login_replaced_by_another_identity_is_reported_not_claimed() {
    let fixture = Fixture::new();
    fixture.write_login(ACCOUNT, NOW + DAY_MS, NOW - 9 * DAY_MS, "chatgpt");
    fixture.install("other", NOW + 20 * DAY_MS, &stamp(NOW));

    let answer = fixture.ask(&fixture.request(), NOW);
    assert_eq!(answer["outcome"], "failed", "{answer}");
    assert_eq!(answer["reason"], "identity-changed", "{answer}");
}

#[test]
fn an_api_key_login_is_not_signed_out_and_starts_nothing() {
    let fixture = Fixture::new();
    fixture.write_login(ACCOUNT, NOW + 1000, NOW, "apiKey");
    fixture.install("renew", NOW + 10 * DAY_MS, &stamp(NOW));

    let answer = fixture.ask(&fixture.request(), NOW);
    assert_eq!(answer["outcome"], "no-login", "{answer}");
    assert_eq!(fixture.launched(), 0);
}

#[test]
fn two_calls_at_once_renew_one_login_once() {
    let fixture = Fixture::new();
    fixture.write_login(ACCOUNT, NOW + DAY_MS, NOW - 9 * DAY_MS, "chatgpt");
    fixture.install("slow", NOW + 10 * DAY_MS, &stamp(NOW));

    let answers: Vec<Value> = std::thread::scope(|scope| {
        let first = scope.spawn(|| fixture.ask(&fixture.request(), NOW));
        let second = scope.spawn(|| fixture.ask(&fixture.request(), NOW));
        vec![first.join().unwrap(), second.join().unwrap()]
    });
    assert_eq!(fixture.launched(), 1, "{answers:?}");
    assert_eq!(
        answers
            .iter()
            .filter(|answer| answer["outcome"] == "renewed")
            .count(),
        1,
        "{answers:?}"
    );
    assert!(
        answers
            .iter()
            .all(|answer| match answer["outcome"].as_str() {
                Some("renewed") => true,
                Some("failed") => answer["reason"] == "busy",
                Some("not-due") => true,
                _ => false,
            }),
        "{answers:?}"
    );
}

#[test]
fn the_program_never_gets_the_instance_home() {
    let fixture = Fixture::new();
    fixture.write_login(ACCOUNT, NOW + DAY_MS, NOW - 9 * DAY_MS, "chatgpt");
    fixture.install("renew", NOW + 10 * DAY_MS, &stamp(NOW));

    assert_eq!(fixture.ask(&fixture.request(), NOW)["outcome"], "renewed");
    let seen = fixture.answers();
    assert_eq!(seen.len(), 1, "{seen:?}");
    let real = std::fs::canonicalize(fixture.login()).unwrap();
    assert_eq!(seen[0]["real"], real.to_string_lossy().as_ref(), "{seen:?}");
    assert_ne!(
        std::path::Path::new(seen[0]["home"].as_str().unwrap()),
        fixture.folder.as_path(),
        "the program runs in its own home"
    );
}

#[test]
fn the_verb_is_answered_without_a_secret_in_every_shape() {
    let fixture = Fixture::new();
    fixture.write_login(ACCOUNT, NOW + DAY_MS, NOW - 9 * DAY_MS, "chatgpt");
    fixture.install("renew", NOW + 10 * DAY_MS, &stamp(NOW));
    let answers = [
        fixture.ask(&json!({}), NOW),
        fixture.ask(&json!({"pinIdentity": "not-a-digest"}), NOW),
        fixture.ask(
            &json!({"pinIdentity": identity(ACCOUNT), "pinEmail": EMAIL, "extra": 1}),
            NOW,
        ),
        fixture.ask(
            &json!({"pinIdentity": identity(ACCOUNT), "pinEmail": "other@example.test"}),
            NOW,
        ),
        fixture.ask(
            &json!({"pinIdentity": "f".repeat(64), "pinEmail": EMAIL}),
            NOW,
        ),
    ];
    for answer in &answers {
        let text = answer.to_string();
        assert!(!text.contains("SYNTHETIC"), "{text}");
        assert!(!text.contains("eyJ"), "{text}");
        assert!(!text.contains("e30."), "{text}");
    }
    assert_eq!(answers[0]["outcome"], "failed", "{}", answers[0]);
    assert_eq!(answers[1]["outcome"], "failed", "{}", answers[1]);
    assert_eq!(answers[2]["outcome"], "failed", "{}", answers[2]);
    assert_eq!(answers[3]["outcome"], "failed", "{}", answers[3]);
    assert_eq!(answers[4]["outcome"], "no-login", "{}", answers[4]);
    assert_eq!(fixture.launched(), 0, "no answer needed the program");
}

#[test]
fn the_installed_binary_answers_the_verb_through_the_framed_dispatch() {
    let fixture = Fixture::new();
    let now = real_now_ms();
    fixture.write_login(ACCOUNT, now + 4 * DAY_MS, now - DAY_MS, "chatgpt");
    fixture.install("renew", now + 10 * DAY_MS, &stamp(now));
    let mut child = Command::new(env!("CARGO_BIN_EXE_aac-agent"))
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &fixture.home)
        .env("XDG_RUNTIME_DIR", &fixture.xdg)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut frame = json!({
        "protocol": 1,
        "verb": "codex-renew",
        "id": "renew-fixture",
        "deadlineMs": 75_000,
        "args": fixture.request(),
    })
    .to_string();
    frame.push('\n');
    child
        .stdin
        .take()
        .unwrap()
        .write_all(frame.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("not-due"), "{text}");
    assert!(!text.contains("SYNTHETIC"), "{text}");
    assert_eq!(fixture.launched(), 0);
}

fn refused_renewal_of_the_shadow_home(shared_sorts_first: bool) {
    let fixture = Fixture::new();
    let shared = fixture.home.join(".codex");
    let name = aac_test_support::t3_shadow_name(&fixture.home, !shared_sorts_first, |bytes| {
        sha256_hex(bytes)
    });
    let own = fixture.home.join(".codex-t3").join(name);
    std::fs::remove_dir_all(&fixture.folder).unwrap();
    let base = fixture.write_login_with(
        &shared,
        ACCOUNT,
        NOW + 9 * DAY_MS,
        NOW - DAY_MS,
        "chatgpt",
        "SYNTHETIC-SHARED-BASE",
    );
    let shadow = fixture.write_login_with(
        &own,
        ACCOUNT,
        NOW + 9 * DAY_MS,
        NOW - DAY_MS,
        "chatgpt",
        "SYNTHETIC-SHADOW",
    );
    let settings = fixture.home.join(".t3").join("userdata");
    std::fs::create_dir_all(&settings).unwrap();
    std::fs::write(
        settings.join("settings.json"),
        json!({"providerInstances": {
            "codex": {"driver":"codex","config":{"homePath":"","shadowHomePath":""}},
            "codex_gmail": {"driver":"codex","displayName":EMAIL,
                "config":{"homePath": shared, "shadowHomePath": own}},
        }})
        .to_string(),
    )
    .unwrap();
    fixture.install("renew", NOW + 10 * DAY_MS, &stamp(NOW + 1000));
    let mut request = fixture.request();
    request["refused"] = json!(true);
    let answer = fixture.ask(&request, NOW);
    assert_ne!(
        std::fs::read_to_string(own.join("auth.json")).unwrap(),
        shadow,
        "a refused reading renews the instance's own login: {answer}"
    );
    assert_eq!(
        std::fs::read_to_string(shared.join("auth.json")).unwrap(),
        base,
        "the shared base is not the refused login: {answer}"
    );
}

#[test]
fn refused_renewal_shared_base_has_the_lower_hash() {
    refused_renewal_of_the_shadow_home(true);
}

#[test]
fn refused_renewal_shadow_home_has_the_lower_hash() {
    refused_renewal_of_the_shadow_home(false);
}
