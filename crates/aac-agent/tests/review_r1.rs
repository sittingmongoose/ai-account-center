#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use aac_agent::failover_special::{IdentityTransport, SpecialEnv, inventory_with, prepare};
use aac_core::sha256_hex;
use serde_json::{Value, json};
use std::{
    fs,
    future::Future,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{Arc, Mutex},
    time::Instant,
};

const NOW: f64 = 1_796_000_000.0;
const LATER: &str = "2026-12-30T00:00:00Z";
const EARLIER: &str = "2026-01-01T00:00:00Z";
const NATIVE: &str = ".gemini/antigravity-cli/antigravity-oauth-token";

struct Google {
    answers: Vec<(String, Value)>,
    asked: Mutex<usize>,
}

impl Google {
    fn new(answers: Vec<(&str, Value)>) -> Self {
        Self {
            answers: answers
                .into_iter()
                .map(|(access, answer)| (access.to_owned(), answer))
                .collect(),
            asked: Mutex::new(0),
        }
    }

    fn asked(&self) -> usize {
        *self.asked.lock().unwrap()
    }
}

impl IdentityTransport for Google {
    fn userinfo<'a>(
        &'a self,
        access_token: &'a str,
    ) -> Pin<Box<dyn Future<Output = Option<Value>> + Send + 'a>> {
        *self.asked.lock().unwrap() += 1;
        let answer = self
            .answers
            .iter()
            .find(|(access, _)| access == access_token)
            .map(|(_, answer)| answer.clone());
        Box::pin(async move { answer })
    }
}

fn person(sub: &str, email: &str) -> Value {
    json!({"sub": sub, "email": email, "email_verified": true})
}

fn fixture() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).unwrap();
    (dir, home)
}

fn login(email: &str, access: &str, refresh: &str, expiry: &str) -> String {
    json!({"auth_method": "consumer", "id_token_email": email, "token": {
        "access_token": access, "refresh_token": refresh, "token_type": "Bearer",
        "expiry": expiry, "expires_in": 3599}})
    .to_string()
}

fn private(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

fn t3(home: &Path, name: &str, text: &str) {
    private(
        &home.join(format!(
            ".t3/userdata/providers/antigravity/{}/antigravity-acp/antigravity-oauth-token",
            sha256_hex(name)
        )),
        text,
    );
}

fn own(home: &Path, text: &str) {
    private(&home.join(NATIVE), text);
}

fn agy(directory: &Path, body: &str) -> PathBuf {
    fs::create_dir_all(directory).unwrap();
    fs::set_permissions(directory, fs::Permissions::from_mode(0o755)).unwrap();
    let script = format!(
        "#!/bin/sh\necho start >> '{}'\n{body}\n",
        directory.join("starts").display()
    );
    let binary = directory.join("agy");
    aac_test_support::write_executable(&binary, script.as_bytes(), 0o700).unwrap();
    binary
}

fn renews(access: &str, refresh: &str, email: &str) -> String {
    format!(
        "printf '%s' '{}' > \"$HOME/{NATIVE}\"\nexit 0",
        login(email, access, refresh, LATER)
    )
}

fn starts(directory: &Path) -> usize {
    fs::read_to_string(directory.join("starts")).map_or(0, |text| text.lines().count())
}

struct Reading {
    listed: Vec<String>,
    incomplete: Vec<String>,
    read_failures: usize,
}

async fn read(home: &Path, env: &SpecialEnv<'_>) -> Reading {
    prepare("antigravity", home, env).await;
    let found = inventory_with("antigravity", home, "ubuntu", None, env);
    Reading {
        listed: found
            .candidates
            .iter()
            .map(|candidate| {
                format!(
                    "{}:{}",
                    candidate["selectors"][0].as_str().unwrap_or("?"),
                    candidate["email"].as_str().unwrap_or("?")
                )
            })
            .collect(),
        incomplete: found.incomplete_selectors,
        read_failures: found.read_failures,
    }
}

async fn four_readings(t3_login: (&str, &str), agy_login: (&str, &str), label: &str) -> bool {
    let (_dir, home) = fixture();
    let mail = "person@example.com";
    t3(&home, "one", &login(mail, t3_login.0, t3_login.1, LATER));
    own(&home, &login(mail, agy_login.0, agy_login.1, LATER));
    let google = Google::new(vec![
        (t3_login.0, person("1234", mail)),
        (agy_login.0, person("1234", mail)),
    ]);
    let env = SpecialEnv {
        now_secs: Some(NOW),
        identity: Some(&google),
        ..SpecialEnv::default()
    };
    let mut every_reading_has_both = true;
    for number in 1..=4 {
        let reading = read(&home, &env).await;
        println!(
            "R1 {label} reading {number}: listed={:?} incomplete={:?} google_asks_so_far={}",
            reading.listed,
            reading.incomplete,
            google.asked()
        );
        every_reading_has_both &= reading.listed.len() == 2 && reading.incomplete.is_empty();
    }
    every_reading_has_both && google.asked() <= 2
}

#[tokio::test]
async fn fault_one_grant_in_t3_and_agy_with_two_live_tokens_stays_listed() {
    assert!(
        four_readings(
            ("t3-live", "grant-1"),
            ("agy-live", "grant-1"),
            "one-grant-two-tokens"
        )
        .await,
        "one of two healthy logins of one grant drops out and Google is asked every reading"
    );
}

#[tokio::test]
async fn neighbour_two_grants_stay_listed() {
    assert!(
        four_readings(
            ("t3-live", "grant-1"),
            ("agy-live", "grant-2"),
            "two-grants"
        )
        .await
    );
}

#[tokio::test]
async fn neighbour_one_grant_one_token_stays_listed() {
    assert!(
        four_readings(
            ("same-live", "grant-1"),
            ("same-live", "grant-1"),
            "one-grant-one-token"
        )
        .await
    );
}

async fn ten_readings(label: &str, script: String, answers: Vec<(&str, Value)>) {
    let tools = tempfile::tempdir().unwrap();
    let directory = tools.path().join("bin");
    let binary = agy(&directory, &script);
    let (_dir, home) = fixture();
    let mail = "person@example.com";
    own(&home, &login(mail, "stale", "grant-own", EARLIER));
    let google = Google::new(answers);
    let began = Instant::now();
    let env = SpecialEnv {
        now_secs: Some(NOW),
        identity: Some(&google),
        agy_binary: Some(binary),
        renewal_clock: Some(Arc::new(move || began + began.elapsed() * 40)),
        ..SpecialEnv::default()
    };
    let mut listed = 0;
    let mut incomplete = 0;
    for _ in 0..10 {
        let reading = read(&home, &env).await;
        listed += reading.listed.len();
        incomplete += usize::from(!reading.incomplete.is_empty());
    }
    println!(
        "R1 ten readings [{label}]: agy_starts={} google_asks={} readings_listing_it={listed} readings_saying_unread={incomplete}",
        starts(&directory),
        google.asked()
    );
}

#[tokio::test]
async fn data_what_each_ending_costs_ten_readings() {
    let mail = "person@example.com";
    ten_readings(
        "agy says please sign in",
        "echo 'Please sign in to continue.' >&2\nexit 1".into(),
        Vec::new(),
    )
    .await;
    ten_readings(
        "agy ends with another error (invalid_grant)",
        "echo 'oauth2: invalid_grant Token has been expired or revoked.' >&2\nexit 1".into(),
        Vec::new(),
    )
    .await;
    ten_readings(
        "agy hangs until its time is over",
        "exec sleep 30".into(),
        Vec::new(),
    )
    .await;
    ten_readings(
        "agy renews, Google silent",
        renews("renewed", "grant-own", mail),
        Vec::new(),
    )
    .await;
    ten_readings(
        "agy renews, Google names another account",
        renews("renewed", "grant-own", mail),
        vec![("renewed", person("9", "other@example.com"))],
    )
    .await;
    ten_readings(
        "agy renews, Google confirms",
        renews("renewed", "grant-own", mail),
        vec![("renewed", person("1234", mail))],
    )
    .await;
}

#[tokio::test]
async fn data_a_dead_login_is_listed_at_once_after_it_is_signed_in_again() {
    let tools = tempfile::tempdir().unwrap();
    let directory = tools.path().join("bin");
    let binary = agy(&directory, "echo 'Please sign in to continue.' >&2\nexit 1");
    let (_dir, home) = fixture();
    let mail = "person@example.com";
    own(&home, &login(mail, "stale", "grant-own", EARLIER));
    let google = Google::new(vec![("fresh", person("1234", mail))]);
    let env = SpecialEnv {
        now_secs: Some(NOW),
        identity: Some(&google),
        agy_binary: Some(binary),
        ..SpecialEnv::default()
    };
    let before = read(&home, &env).await;
    own(&home, &login(mail, "fresh", "grant-new", LATER));
    let after = read(&home, &env).await;
    println!(
        "R1 repaired login: before={:?} after={:?} after_incomplete={:?}",
        before.listed, after.listed, after.incomplete
    );
    assert_eq!(after.listed.len(), 1);
}

#[tokio::test]
async fn data_renewing_a_copy_leaves_the_original_and_no_copy() {
    let tools = tempfile::tempdir().unwrap();
    let directory = tools.path().join("bin");
    let mail = "person@example.com";
    let binary = agy(&directory, &renews("renewed", "grant-rotated", mail));
    let (_dir, home) = fixture();
    let original = login(mail, "stale", "grant-own", EARLIER);
    own(&home, &original);
    let google = Google::new(vec![("renewed", person("1234", mail))]);
    let env = SpecialEnv {
        now_secs: Some(NOW),
        identity: Some(&google),
        agy_binary: Some(binary),
        ..SpecialEnv::default()
    };
    let reading = read(&home, &env).await;
    let mode = fs::metadata(home.join(NATIVE))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    let mut staged = Vec::new();
    for root in [
        std::env::var_os("XDG_RUNTIME_DIR").map(|dir| PathBuf::from(dir).join("aac-agy-usage")),
        Some(home.join(".cache/ai-account-center/agy-usage")),
    ]
    .into_iter()
    .flatten()
    {
        let mine = format!("aac-agy-usage-{}-", std::process::id());
        for entry in fs::read_dir(root).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with(&mine) {
                staged.push(name);
            }
        }
    }
    println!(
        "R1 renewal: original_unchanged={} mode={mode:o} staged_left={} listed={:?}",
        fs::read_to_string(home.join(NATIVE)).unwrap() == original,
        staged.len(),
        reading.listed
    );
}

async fn inventory_cost(label: &str, expiry: &str) {
    let tools = tempfile::tempdir().unwrap();
    let directory = tools.path().join("bin");
    let body = "name=$(sed -n 's/.*\"refresh_token\":\"grant-\\([0-9]\\)\".*/\\1/p' \"$HOME/.gemini/antigravity-cli/antigravity-oauth-token\")\n\
        printf '{\"auth_method\":\"consumer\",\"id_token_email\":\"p%s@example.com\",\"token\":{\"access_token\":\"renewed-%s\",\"refresh_token\":\"grant-%s\",\"token_type\":\"Bearer\",\"expiry\":\"2026-12-30T00:00:00Z\",\"expires_in\":3599}}' \"$name\" \"$name\" \"$name\" > \"$HOME/.gemini/antigravity-cli/antigravity-oauth-token\"\nexit 0";
    let binary = agy(&directory, body);
    let (_dir, home) = fixture();
    let mut answers = Vec::new();
    for number in 1..=5 {
        let mail = format!("p{number}@example.com");
        let text = login(
            &mail,
            &format!("live-{number}"),
            &format!("grant-{number}"),
            expiry,
        );
        if number == 5 {
            own(&home, &text);
        } else {
            t3(&home, &format!("instance-{number}"), &text);
        }
        answers.push((
            format!("live-{number}"),
            person(&format!("10{number}"), &mail),
        ));
        answers.push((
            format!("renewed-{number}"),
            person(&format!("10{number}"), &mail),
        ));
    }
    let google = Google {
        answers,
        asked: Mutex::new(0),
    };
    let env = SpecialEnv {
        now_secs: Some(NOW),
        identity: Some(&google),
        agy_binary: Some(binary),
        ..SpecialEnv::default()
    };
    for reading in 1..=3 {
        let began = Instant::now();
        let found = read(&home, &env).await;
        println!(
            "R1 cost [{label}] reading {reading}: listed={} google_asks_so_far={} agy_starts_so_far={} read_failures={} ms={}",
            found.listed.len(),
            google.asked(),
            starts(&directory),
            found.read_failures,
            began.elapsed().as_millis()
        );
    }
}

#[tokio::test]
async fn data_what_one_inventory_costs_with_four_t3_instances_and_agy() {
    inventory_cost("all live", LATER).await;
    inventory_cost("all expired, first sight", EARLIER).await;
}

fn proven(access: &str, mail: &str, subject: &str) -> Value {
    json!({"email": mail, "subject": subject,
        "access": sha256_hex(format!("antigravity-t3-access:{access}")),
        "verifiedAt": "2026-01-01T00:00:00Z"})
}

async fn wire_inventory(name: &str, own_login: Option<String>) -> Value {
    let (_dir, home) = fixture();
    let mail = "person@example.com";
    t3(
        &home,
        "one",
        &login(mail, "t3-live", "grant-t3", "2099-01-01T00:00:00Z"),
    );
    let mut proofs = serde_json::Map::new();
    proofs.insert(
        sha256_hex("antigravity-t3:grant-t3"),
        proven("t3-live", mail, "1234"),
    );
    private(
        &home.join(".cache/ai-account-center/antigravity-t3-identities.json"),
        &json!({"version": 2, "proofs": proofs}).to_string(),
    );
    if let Some(text) = own_login {
        own(&home, &text);
    }
    agy(
        &home.join(".local/bin"),
        "echo 'Please sign in to continue.' >&2\nexit 1",
    );
    let request = json!({"protocol": 1, "verb": "failover-inventory", "id": "r1",
        "deadlineMs": 15_000, "args": {"version": 1, "action": "inventory",
        "provider": "antigravity", "homeDir": home, "ccsDir": home.join(".ccs")}})
    .to_string()
        + "\n";
    let mut output = Vec::new();
    let code = aac_agent::run(tokio::io::BufReader::new(request.as_bytes()), &mut output)
        .await
        .unwrap();
    assert_eq!(code, 0);
    let event: Value = serde_json::from_slice(&output).unwrap();
    let value = event["value"].clone();
    println!(
        "R1 wire [{name}]: locations={} incomplete={} candidates={}",
        value["loginInventory"]
            .as_array()
            .map(|rows| rows
                .iter()
                .map(|row| row["location"].as_str().unwrap_or("?"))
                .collect::<Vec<_>>()
                .join(","))
            .unwrap_or_default(),
        value["incompleteSelectors"],
        value["candidates"].as_array().map_or(0, Vec::len)
    );
    if let Some(out) = std::env::var_os("R1_OUT") {
        fs::write(
            PathBuf::from(out).join(format!("{name}.json")),
            value.to_string(),
        )
        .unwrap();
    }
    value
}

#[tokio::test]
async fn data_the_wire_answer_of_one_healthy_t3_login_beside_agys_own_file() {
    wire_inventory("no-agy-file", None).await;
    wire_inventory(
        "agy-signed-out",
        Some(login("other@example.com", "old", "grant-own", EARLIER)),
    )
    .await;
    wire_inventory(
        "agy-of-another-kind",
        Some(
            login(
                "other@example.com",
                "old",
                "grant-own",
                "2099-01-01T00:00:00Z",
            )
            .replace("consumer", "gcp"),
        ),
    )
    .await;
}
