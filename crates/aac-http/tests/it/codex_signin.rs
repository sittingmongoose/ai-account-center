#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used)]

use crate::signin_world::{
    EMAIL, LoginOn, Numbering, World, end_of_the_program_holding, login, within,
};
use base64::Engine;
use reqwest::StatusCode;
use serde_json::{Value, json};
use std::{
    fs,
    time::{Duration, Instant},
};

impl World {
    async fn waiting_for_the_code(&mut self, account: &str) -> String {
        let (status, body) = self
            .post(&format!("/api/accounts/{account}/signin-again"))
            .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{body}");
        let id = body["job"]["id"].as_str().unwrap().to_owned();
        let job = self.job(&id, &["waiting", "awaiting_code"]).await;
        assert_eq!(job["verification"]["userCode"], "ABCD-12345", "{job}");
        id
    }

    fn instance_login(&self) -> String {
        fs::read_to_string(self.instance.join("auth.json")).unwrap()
    }

    fn shared_home_login(&self) -> Option<String> {
        fs::read_to_string(self.login_home.join(".codex/auth.json")).ok()
    }

    fn staged_homes(&self) -> usize {
        fs::read_dir(self.login_home.join(".ccs/codex-signin"))
            .map(|entries| entries.count())
            .unwrap_or(0)
    }
}

async fn signs_in_from_the_button(login_on: LoginOn) {
    let mut world = World::open(login_on).await;
    let ended = end_of_the_program_holding(&world.login_home.join("alive"));
    let id = world.waiting_for_the_code("codex:work").await;
    assert_eq!(world.instance_login(), login("old"));

    world.approve().await;
    let job = world.job(&id, &["succeeded"]).await;

    assert_eq!(job["result"]["email"], EMAIL, "{job}");
    assert_eq!(world.instance_login(), login("new"));
    assert_eq!(
        world.shared_home_login(),
        (login_on == LoginOn::AnotherComputer).then(|| login("shared"))
    );
    assert_eq!(world.staged_homes(), 0);
    within("the program's end", ended).await.unwrap();
}

async fn cancels_a_waiting_sign_in(login_on: LoginOn) {
    let mut world = World::open(login_on).await;
    let ended = end_of_the_program_holding(&world.login_home.join("alive"));
    let id = world.waiting_for_the_code("codex:work").await;

    let (status, body) = world
        .post(&format!("/api/accounts/signin-jobs/{id}/cancel"))
        .await;

    assert_eq!(status, StatusCode::OK, "{body}");
    within("the program's end", ended).await.unwrap();
    let job = world.job(&id, &["cancelled"]).await;
    assert!(job["error"].is_null(), "{job}");
    if login_on == LoginOn::AnotherComputer {
        world.staged_login_discarded().await;
    }
    assert_eq!(world.instance_login(), login("old"));
    assert_eq!(world.staged_homes(), 0);
}

#[tokio::test]
async fn codex_signin_from_the_button_installs_a_login_on_another_computer() {
    signs_in_from_the_button(LoginOn::AnotherComputer).await;
}

#[tokio::test]
async fn codex_signin_from_the_button_installs_a_login_on_the_dashboards_computer() {
    signs_in_from_the_button(LoginOn::TheDashboardsComputer).await;
}

#[tokio::test]
async fn codex_signin_cancel_ends_the_program_on_another_computer() {
    cancels_a_waiting_sign_in(LoginOn::AnotherComputer).await;
}

#[tokio::test]
async fn codex_signin_cancel_ends_the_program_on_the_dashboards_computer() {
    cancels_a_waiting_sign_in(LoginOn::TheDashboardsComputer).await;
}

#[tokio::test]
async fn codex_signin_relay_also_starts_the_muse_sign_in_on_the_mac() {
    let mut world = World::open(LoginOn::AnotherComputer).await;
    let ended = end_of_the_program_holding(&world.login_home.join("alive"));
    let id = world.waiting_for_the_code("muse:usage").await;

    let (status, body) = world
        .post(&format!("/api/accounts/signin-jobs/{id}/cancel"))
        .await;

    assert_eq!(status, StatusCode::OK, "{body}");
    within("the program's end", ended).await.unwrap();
}

#[tokio::test]
async fn codex_cancel_while_the_sign_in_is_being_saved_keeps_what_the_install_said() {
    for (answer_arrives, expected) in [(true, "succeeded"), (false, "failed")] {
        let mut world = World::open(LoginOn::AnotherComputer).await;
        let _ended = end_of_the_program_holding(&world.login_home.join("alive"));
        let held = world.hold_the_answer_to(r#""action":"install""#);
        let id = world.waiting_for_the_code("codex:work").await;
        world.approve().await;
        held.arrived().await;
        assert_eq!(world.instance_login(), login("new"));

        world.cancel_while_saving(&id).await;
        if answer_arrives {
            held.deliver().await;
        } else {
            held.lose().await;
        }
        let job = world.job(&id, &["succeeded", "cancelled", "failed"]).await;

        assert_eq!(job["state"], expected, "{job}");
        if !answer_arrives {
            assert_eq!(job["error"]["code"], "install_unconfirmed", "{job}");
        }
    }
}

async fn a_sign_in_starts_after_a_restart_cut_one_off_while_saving(numbering: Numbering) {
    let mut world = World::open(LoginOn::AnotherComputer).await;
    world.restart_as(Numbering::AsBefore).await;
    let _ended = end_of_the_program_holding(&world.login_home.join("alive"));
    let unsent = world.stop_before_sending(r#""action":"install""#);
    world.waiting_for_the_code("codex:work").await;
    world.approve().await;
    unsent.arrived().await;

    world.restart_as(numbering).await;

    let _again = end_of_the_program_holding(&world.login_home.join("alive"));
    world.waiting_for_the_code("codex:work").await;
}

#[tokio::test]
async fn codex_signin_starts_after_a_restart_under_the_same_process_number() {
    a_sign_in_starts_after_a_restart_cut_one_off_while_saving(Numbering::AsBefore).await;
}

#[tokio::test]
async fn codex_signin_starts_after_a_restart_under_another_process_number() {
    a_sign_in_starts_after_a_restart_cut_one_off_while_saving(Numbering::Shifted).await;
}

const RENEWING_CODEX: &str = r#"#!/usr/bin/python3
import base64, json, os, sys
auth = os.path.join(os.environ['CODEX_HOME'], 'auth.json')
if 'app-server' not in sys.argv:
    sys.exit(1)
for line in sys.stdin:
    request = json.loads(line)
    if 'id' not in request:
        continue
    result = {}
    if request.get('method') == 'getAuthStatus':
        with open(auth) as handle:
            current = json.load(handle)
        claims = base64.urlsafe_b64encode(json.dumps({'exp': 4102444800}).encode()).decode().rstrip('=')
        current['tokens']['access_token'] = 'e30.' + claims + '.c2ln'
        current['last_refresh'] = 'renewed'
        with open(auth, 'w') as handle:
            json.dump(current, handle)
        result = {'authMethod': 'chatgpt', 'authToken': 'x'}
    print(json.dumps({'id': request['id'], 'result': result}), flush=True)
"#;

fn login_ending_in(seconds: i64) -> String {
    let ends = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
        + seconds;
    let mut value: Value = serde_json::from_str(&login("old")).unwrap();
    let claims = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(
        json!({"exp": ends, "https://api.openai.com/auth": {"chatgpt_account_id": "account-work"}})
            .to_string(),
    );
    value["tokens"]["access_token"] = json!(format!("e30.{claims}.c2ln"));
    value.to_string()
}

/// The reading pass renews an ended login while it samples that login, on the machine that holds
/// it: the round is not what does this (it starts at 120 s and then every six hours), and a sampling
/// pass prints no line, so the renewed file is the only thing this test can wait on. Looked at
/// often, never slept on blindly.
async fn renewed_after(login_on: LoginOn, ends_in: i64, waited: u64) -> Option<u64> {
    let started = Instant::now();
    let world = World::open_with(login_on, RENEWING_CODEX, login_ending_in(ends_in)).await;
    while started.elapsed() < Duration::from_secs(waited) {
        if fs::read_to_string(world.instance.join("auth.json"))
            .is_ok_and(|text| text.contains("renewed"))
        {
            return Some(started.elapsed().as_secs());
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    None
}

fn shared_login_ended_for_good() -> String {
    let mut value: Value = serde_json::from_str(&login("")).unwrap();
    let claims = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(
        json!({"exp": 1_600_000_000, "email": "work@example.test",
            "https://api.openai.com/auth": {"chatgpt_account_id": "account-work"}})
        .to_string(),
    );
    value["tokens"]["access_token"] = json!(format!("e30.{claims}.c2ln"));
    value.to_string()
}

#[tokio::test]
async fn codex_signin_at_the_home_the_agent_offers_writes_there_and_nowhere_else() {
    let mut world = World::open(LoginOn::AnotherComputer).await;
    world.set_the_shared_login(&shared_login_ended_for_good());
    let answered = world.agent_value(
        "failover-inventory",
        json!({"version":1,"action":"inventory","provider":"codex",
            "homeDir":world.login_home,"ccsDir":world.login_home.join(".ccs")}),
    );
    let terminal = answered["homes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|home| home["kind"] == "terminal")
        .unwrap_or_else(|| panic!("the terminal home is offered: {answered}"))
        .clone();
    assert!(
        terminal["offers"]
            .as_array()
            .is_some_and(|offers| offers.iter().any(|offer| offer["needsSignIn"] == true)),
        "{terminal}"
    );
    let key = terminal["key"].as_str().unwrap().to_owned();
    let ended = end_of_the_program_holding(&world.login_home.join("alive"));

    let (status, body) = world
        .send(
            "/api/accounts/codex:work/signin-again",
            json!({"homeKey": key}),
        )
        .await;

    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let id = body["job"]["id"].as_str().unwrap().to_owned();
    let job = world.job(&id, &["waiting", "awaiting_code"]).await;
    assert_eq!(job["verification"]["userCode"], "ABCD-12345", "{job}");
    world.approve().await;
    let job = world.job(&id, &["succeeded"]).await;
    assert_eq!(job["result"]["email"], EMAIL, "{job}");
    assert_eq!(world.shared_home_login(), Some(login("new")));
    assert_eq!(world.instance_login(), login("old"));
    assert_eq!(world.staged_homes(), 0);
    within("the program's end", ended).await.unwrap();
}

#[tokio::test]
async fn codex_reading_pass_renews_an_ended_login_on_another_computer() {
    assert!(
        renewed_after(LoginOn::AnotherComputer, -3600, 80)
            .await
            .is_some()
    );
}

#[tokio::test]
async fn codex_reading_pass_renews_an_ended_login_on_the_dashboards_computer() {
    assert!(
        renewed_after(LoginOn::TheDashboardsComputer, -3600, 80)
            .await
            .is_some()
    );
}

async fn round_after(login_on: LoginOn, ends_in: i64) -> (u64, bool) {
    let started = Instant::now();
    let world = World::open_with(login_on, RENEWING_CODEX, login_ending_in(ends_in)).await;
    assert!(
        world.wait_for_round(1, Duration::from_secs(200)).await,
        "the renewal round did not end"
    );
    let after = started.elapsed().as_secs();
    let renewed = fs::read_to_string(world.instance.join("auth.json"))
        .is_ok_and(|text| text.contains("renewed"));
    (after, renewed)
}

#[tokio::test]
async fn codex_round_renews_a_due_login_on_another_computer() {
    let (after, renewed) = round_after(LoginOn::AnotherComputer, 2 * 86_400).await;
    assert!(after >= 90 && renewed, "{after} {renewed}");
}

#[tokio::test]
async fn codex_round_renews_a_due_login_on_the_dashboards_computer() {
    let (after, renewed) = round_after(LoginOn::TheDashboardsComputer, 2 * 86_400).await;
    assert!(after >= 90 && renewed, "{after} {renewed}");
}

#[tokio::test]
async fn codex_round_leaves_a_login_eight_days_from_its_end() {
    let (after, renewed) = round_after(LoginOn::AnotherComputer, 8 * 86_400).await;
    assert!(after >= 90 && !renewed, "{after} {renewed}");
}

async fn dashboard_row(terminal_ended: bool) -> Value {
    let world = World::open(LoginOn::AnotherComputer).await;
    if terminal_ended {
        world.set_the_shared_login(&shared_login_ended_for_good());
    }
    let mut row = Value::Null;
    for _ in 0..100 {
        let answer = world.get("/api/accounts/dashboard").await;
        row = answer["accounts"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|account| account["id"] == "codex:work")
            .cloned()
            .unwrap_or(Value::Null);
        if row["host"].is_string() {
            break;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    row
}

#[tokio::test]
async fn the_dashboard_answer_carries_the_other_home() {
    let row = dashboard_row(true).await;
    assert_eq!(row["otherHome"]["kind"], "terminal", "{row}");
}

#[tokio::test]
async fn neighbour_the_dashboard_answer_has_no_other_home() {
    let row = dashboard_row(false).await;
    assert!(
        row["host"].is_string() && row["otherHome"].is_null(),
        "{row}"
    );
}
