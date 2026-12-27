#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used)]

use crate::signin_world::{
    AGY_EMAIL, AGY_PAGE, HeldAnswer, LoginOn, Numbering, World, antigravity_login,
    end_of_the_program_holding, private, saved_antigravity_login, within,
};
use reqwest::StatusCode;
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt};

impl World {
    fn google_answers_for(&self, email: &str, name: &str) {
        private(
            &self.login_home.join("agy-issued.json"),
            &antigravity_login(email, name),
        );
        let digest = |word: String| aac_core::sha256_hex(word.as_bytes());
        let proof = json!({
            "email": email, "subject": if email == AGY_EMAIL { "1234" } else { "9999" },
            "access": digest(format!("antigravity-t3-access:access-{name}")),
            "verifiedAt": now()});
        let folder = aac_core::sha256_hex(b"antigravity-work");
        let proofs = json!({"version": 2, "proofs": {
            (digest(format!("antigravity-t3:{folder}:refresh-{name}"))): proof.clone(),
            (digest(format!("antigravity-t3:native:refresh-{name}"))): proof}});
        private(
            &self
                .login_home
                .join(".cache/ai-account-center/antigravity-t3-identities.json"),
            &proofs.to_string(),
        );
    }

    async fn antigravity_waiting_for_the_code(&mut self) -> String {
        let (status, body) = self
            .post("/api/accounts/antigravity:profile:alpha/signin-again")
            .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{body}");
        let id = body["job"]["id"].as_str().unwrap().to_owned();
        let job = self.job(&id, &["awaiting_code"]).await;
        assert_eq!(job["verification"]["url"], AGY_PAGE, "{job}");
        id
    }

    async fn saving_the_renewal(&mut self) -> (String, HeldAnswer) {
        self.google_answers_for(AGY_EMAIL, "new");
        let held = self.hold_the_answer_to(r#""action":"install""#);
        let id = self.antigravity_waiting_for_the_code().await;
        self.paste(&id, "good-code").await;
        held.arrived().await;
        (id, held)
    }

    async fn add_waiting_for_the_code(&mut self) -> String {
        let (status, body) = self
            .send(
                "/api/accounts/add",
                json!({"provider": "antigravity", "profileName": "beta"}),
            )
            .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{body}");
        let id = body["job"]["id"].as_str().unwrap().to_owned();
        self.job(&id, &["awaiting_code"]).await;
        id
    }

    async fn paste(&self, id: &str, code: &str) {
        let (status, body) = self
            .send(
                &format!("/api/accounts/signin-jobs/{id}/code"),
                json!({"code": code}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    fn held_login(&self) -> String {
        fs::read_to_string(&self.agy_login).unwrap()
    }

    fn saved_copy(&self) -> (i64, String) {
        let folder = self.ccs.join("antigravity-profiles");
        let newest = fs::read_dir(&folder)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "json")
            })
            .max()
            .unwrap();
        let registry: Value = serde_json::from_slice(&fs::read(newest).unwrap()).unwrap();
        let fingerprint = registry["profiles"][0]["credential"]["fingerprint"]
            .as_str()
            .unwrap();
        let copy = self.ccs.join(format!(
            "antigravity-instances/alpha/ubuntu/credential-{fingerprint}.bin"
        ));
        (
            registry["revision"].as_i64().unwrap(),
            fs::read_to_string(copy).unwrap(),
        )
    }

    fn staged_antigravity_homes(&self) -> usize {
        fs::read_dir(self.login_home.join(".ccs/agy-signin"))
            .map(|entries| entries.count())
            .unwrap_or(0)
    }

    fn assert_nothing_changed(&self) {
        assert_eq!(self.held_login(), antigravity_login(AGY_EMAIL, "old"));
        assert_eq!(self.saved_copy(), (1, saved_antigravity_login("old")));
    }
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

async fn antigravity_signs_in_from_the_button(login_on: LoginOn) {
    let mut world = World::open(login_on).await;
    world.google_answers_for(AGY_EMAIL, "new");
    let ended = end_of_the_program_holding(&world.login_home.join("alive"));
    let id = world.antigravity_waiting_for_the_code().await;
    world.assert_nothing_changed();

    world.paste(&id, "good-code").await;
    let job = world.job(&id, &["succeeded"]).await;

    assert_eq!(job["result"]["email"], AGY_EMAIL, "{job}");
    assert_eq!(world.held_login(), antigravity_login(AGY_EMAIL, "new"));
    let (revision, copy) = world.saved_copy();
    assert_eq!(revision, 2);
    assert!(copy.contains("refresh-new"));
    assert_eq!(world.staged_antigravity_homes(), 0);
    within("the program's end", ended).await.unwrap();
}

async fn a_paste_ends_without_a_change(email: &str, code: &str) -> Value {
    let mut world = World::open(LoginOn::AnotherComputer).await;
    world.google_answers_for(email, "new");
    let ended = end_of_the_program_holding(&world.login_home.join("alive"));
    let id = world.antigravity_waiting_for_the_code().await;

    world.paste(&id, code).await;
    let job = world.job(&id, &["failed"]).await;

    world.assert_nothing_changed();
    assert_eq!(world.staged_antigravity_homes(), 0);
    within("the program's end", ended).await.unwrap();
    job
}

async fn cancels_a_waiting_antigravity_sign_in(login_on: LoginOn) {
    let mut world = World::open(login_on).await;
    let ended = end_of_the_program_holding(&world.login_home.join("alive"));
    let id = world.antigravity_waiting_for_the_code().await;

    let (status, body) = world
        .post(&format!("/api/accounts/signin-jobs/{id}/cancel"))
        .await;

    assert_eq!(status, StatusCode::OK, "{body}");
    within("the program's end", ended).await.unwrap();
    world.job(&id, &["cancelled"]).await;
    if login_on == LoginOn::AnotherComputer {
        world.staged_login_discarded().await;
    }
    world.assert_nothing_changed();
    assert_eq!(world.staged_antigravity_homes(), 0);
}

#[tokio::test]
async fn antigravity_signin_from_the_button_renews_the_login_on_another_computer() {
    antigravity_signs_in_from_the_button(LoginOn::AnotherComputer).await;
}

#[tokio::test]
async fn antigravity_signin_from_the_button_renews_the_login_on_the_dashboards_computer() {
    antigravity_signs_in_from_the_button(LoginOn::TheDashboardsComputer).await;
}

#[tokio::test]
async fn antigravity_signin_of_another_account_changes_nothing() {
    let job = a_paste_ends_without_a_change("other@example.test", "good-code").await;
    assert_eq!(job["error"]["code"], "identity_mismatch", "{job}");
}

#[tokio::test]
async fn antigravity_signin_with_a_wrong_code_changes_nothing() {
    let job = a_paste_ends_without_a_change(AGY_EMAIL, "wrong-code").await;
    assert!(job["error"]["code"].is_string(), "{job}");
}

#[tokio::test]
async fn antigravity_signin_cancel_ends_the_program_on_another_computer() {
    cancels_a_waiting_antigravity_sign_in(LoginOn::AnotherComputer).await;
}

#[tokio::test]
async fn antigravity_signin_cancel_ends_the_program_on_the_dashboards_computer() {
    cancels_a_waiting_antigravity_sign_in(LoginOn::TheDashboardsComputer).await;
}

#[tokio::test]
async fn antigravity_signin_that_loses_its_connection_ends_the_program_and_its_home() {
    let mut world = World::open(LoginOn::AnotherComputer).await;
    let ended = end_of_the_program_holding(&world.login_home.join("alive"));
    let id = world.antigravity_waiting_for_the_code().await;

    let connection = fs::read_to_string(world.scope.join("connection")).unwrap();
    let killed = std::process::Command::new("/bin/kill")
        .args(["-KILL", connection.as_str()])
        .status()
        .unwrap();
    assert!(killed.success());

    within("the program's end", ended).await.unwrap();
    let job = world.job(&id, &["failed"]).await;
    assert_eq!(job["error"]["code"], "still_running", "{job}");
    world.staged_login_discarded().await;
    world.assert_nothing_changed();
    assert_eq!(world.staged_antigravity_homes(), 0);
}

#[tokio::test]
async fn antigravity_signin_runs_once_at_a_time() {
    let mut world = World::open(LoginOn::AnotherComputer).await;
    let _ended = end_of_the_program_holding(&world.login_home.join("alive"));
    let id = world.antigravity_waiting_for_the_code().await;

    let (status, body) = world
        .post("/api/accounts/antigravity:profile:alpha/signin-again")
        .await;

    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(
        ["job_running", "signin_running"].contains(&body["code"].as_str().unwrap()),
        "{body}"
    );
    world
        .post(&format!("/api/accounts/signin-jobs/{id}/cancel"))
        .await;
    world.job(&id, &["cancelled"]).await;
}

async fn the_job_says_why_it_cannot_start(break_it: fn(&World)) -> Value {
    let mut world = World::open(LoginOn::AnotherComputer).await;
    break_it(&world);

    let (status, body) = world
        .post("/api/accounts/antigravity:profile:alpha/signin-again")
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let id = body["job"]["id"].as_str().unwrap().to_owned();
    let job = world.job(&id, &["failed"]).await;

    world.assert_nothing_changed();
    job["error"].clone()
}

#[tokio::test]
async fn antigravity_signin_on_a_computer_that_cannot_be_reached_says_so() {
    let error = the_job_says_why_it_cannot_start(|world| {
        fs::write(world.scope.join("unreachable"), "").unwrap();
    })
    .await;
    assert_eq!(error["code"], "computer_unreachable", "{error}");
    assert!(!error["message"].as_str().unwrap().is_empty(), "{error}");
}

#[tokio::test]
async fn antigravity_signin_on_a_computer_without_agy_says_so() {
    let error = the_job_says_why_it_cannot_start(|world| {
        fs::remove_file(world.login_home.join(".local/bin/agy")).unwrap();
    })
    .await;
    assert_eq!(error["code"], "agy_missing", "{error}");
    assert_eq!(
        error["message"],
        "agy is not installed on the VM. Nothing was changed."
    );
}

#[tokio::test]
async fn antigravity_signin_again_is_accepted_over_this_dashboards_own_clean_up_marker() {
    let mut world = World::open(LoginOn::AnotherComputer).await;
    let pid = world.dashboard_pid().expect("the dashboard runs");
    let start = aac_files::profile_writes::process_start_ticks(pid).expect("its start time");
    let started = now();
    let marker = world.ccs.join("antigravity-signin/alpha.running");
    fs::create_dir_all(marker.parent().expect("marker folder")).expect("marker folder");
    fs::write(
        &marker,
        json!({"pid": pid, "startedAt": started, "processStart": start, "bootId": null})
            .to_string(),
    )
    .expect("the marker");

    let (status, body) = world
        .post("/api/accounts/antigravity:profile:alpha/signin-again")
        .await;
    assert_eq!(
        status,
        StatusCode::ACCEPTED,
        "this dashboard's own clean-up no longer refuses the next sign-in: {body}"
    );
    let id = body["job"]["id"].as_str().expect("job id").to_owned();
    let job = world.job(&id, &["failed", "succeeded", "cancelled"]).await;
    assert_eq!(
        job["state"], "failed",
        "and the marker is still claimed by only one sign-in at a time: {job}"
    );
    assert_eq!(
        fs::read_to_string(&marker).expect("the marker stays"),
        json!({"pid": pid, "startedAt": started, "processStart": start, "bootId": null})
            .to_string(),
        "the click did not release this dashboard's marker before its clean-up answered"
    );
}

async fn waits_for_the_earlier_clean_up(world: &mut World) -> (HeldAnswer, String) {
    let _first_ends = end_of_the_program_holding(&world.login_home.join("alive"));
    let held = world.hold_the_answer_to(r#""action":"discard""#);
    let first = world.antigravity_waiting_for_the_code().await;
    world.paste(&first, "good-code").await;
    let done = world.job(&first, &["succeeded"]).await;
    assert_eq!(done["result"]["email"], AGY_EMAIL, "{done}");
    held.arrived().await;

    let (status, body) = world
        .post("/api/accounts/antigravity:profile:alpha/signin-again")
        .await;
    assert_eq!(
        status,
        StatusCode::ACCEPTED,
        "a click during the clean-up is accepted: {body}"
    );
    let second = body["job"]["id"].as_str().expect("job id").to_owned();
    assert_eq!(
        body["job"]["state"], "starting",
        "and it says it has not started: {body}"
    );
    (held, second)
}

#[tokio::test]
async fn antigravity_signin_again_waits_until_the_earlier_clean_up_has_ended() {
    let mut world = World::open(LoginOn::AnotherComputer).await;
    world.google_answers_for(AGY_EMAIL, "new");
    let (held, second) = waits_for_the_earlier_clean_up(&mut world).await;

    let (status, job) = world
        .get(&format!("/api/accounts/signin-jobs/{second}"))
        .await;
    assert_eq!(status, StatusCode::OK, "{job}");
    assert_eq!(
        job["state"], "starting",
        "no second program runs before the first clean-up has answered: {job}"
    );

    let second_ends = end_of_the_program_holding(&world.login_home.join("alive"));
    held.deliver().await;
    let waiting = world.job(&second, &["awaiting_code"]).await;
    assert_eq!(
        waiting["verification"]["url"], AGY_PAGE,
        "and then it shows its own page: {waiting}"
    );

    world
        .post(&format!("/api/accounts/signin-jobs/{second}/cancel"))
        .await;
    world.job(&second, &["cancelled"]).await;
    world.staged_login_discarded().await;
    within("the second program's end", second_ends)
        .await
        .unwrap();
    assert_eq!(world.staged_antigravity_homes(), 0);
}

#[tokio::test]
async fn antigravity_signin_again_cancelled_while_it_waits_is_ended_at_once() {
    let mut world = World::open(LoginOn::AnotherComputer).await;
    world.google_answers_for(AGY_EMAIL, "new");
    let (held, second) = waits_for_the_earlier_clean_up(&mut world).await;

    let (status, body) = within(
        "the cancel of a waiting sign-in",
        world.post(&format!("/api/accounts/signin-jobs/{second}/cancel")),
    )
    .await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["state"], "cancelled",
        "a sign-in cancelled while it waits is ended before it starts: {body}"
    );

    held.deliver().await;
    world.staged_login_discarded().await;
    let (status, job) = world
        .get(&format!("/api/accounts/signin-jobs/{second}"))
        .await;
    assert_eq!(status, StatusCode::OK, "{job}");
    assert_eq!(
        job["state"], "cancelled",
        "and it never starts a program of its own: {job}"
    );
    assert_eq!(world.staged_antigravity_homes(), 0);
}

#[tokio::test]
async fn antigravity_signin_again_still_refuses_a_marker_of_another_process() {
    let world = World::open(LoginOn::AnotherComputer).await;
    let marker = world.ccs.join("antigravity-signin/alpha.running");
    fs::create_dir_all(marker.parent().expect("marker folder")).expect("marker folder");
    fs::write(&marker, "the terminal command is signing in").expect("the marker");

    let (status, body) = world
        .post("/api/accounts/antigravity:profile:alpha/signin-again")
        .await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "another process's sign-in is refused: {body}"
    );
    assert_eq!(body["code"], "signin_running", "{body}");
}

async fn r3_record_after_a_restart(told_apart: bool) -> [(StatusCode, Value); 3] {
    let mut world = World::open(LoginOn::AnotherComputer).await;
    world.stop_the_dashboard().await;
    let id = "job_00000000000000aa";
    let mut owner = serde_json::to_value(aac_files::profile_writes::ProcessMark::of(
        std::process::id(),
    ))
    .unwrap();
    owner["processStart"] = if told_apart { json!("1") } else { Value::Null };
    let folder = world.ccs.join("signin-jobs");
    fs::create_dir_all(&folder).unwrap();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
    let file = folder.join(format!("{id}.json"));
    let at = now();
    fs::write(
        &file,
        json!({
            "job": {"id": id, "provider": "codex", "kind": "device-code", "mode": "add",
                "accountId": null, "profileName": "work", "platform": "ubuntu", "state": "waiting",
                "verification": null, "result": null, "error": null,
                "startedAt": at, "updatedAt": at, "expiresAt": at},
            "relay": null, "cli": null, "owner": owner, "frontDoor": null,
            "installPending": false, "cancelRequested": false, "finishedAt": null
        })
        .to_string(),
    )
    .unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    world.start_the_dashboard().await;
    let path = format!("/api/accounts/signin-jobs/{id}");
    let before = world.get(&path).await;
    let cancel = world.post(&format!("{path}/cancel")).await;
    let after = world.get(&path).await;
    [before, cancel, after]
}

#[tokio::test]
async fn r3_s4_fault_cancel_closes_a_record_nobody_can_tell_apart_on_the_page() {
    let [before, cancel, after] = r3_record_after_a_restart(false).await;
    assert_eq!(before.1["state"], "waiting", "{}", before.1);
    assert_eq!(
        after.1["state"], "cancelled",
        "R3 S4: Cancel answered {} {} and the page still says {}",
        cancel.0, cancel.1, after.1["state"]
    );
    assert_eq!(after.1["error"]["code"], "end_unconfirmed", "{}", after.1);
}

#[tokio::test]
async fn r3_s4_neighbour_a_record_whose_program_is_gone_is_ended() {
    let [before, _cancel, after] = r3_record_after_a_restart(true).await;
    assert_eq!(before.1["state"], "failed", "{}", before.1);
    assert_eq!(after.1["state"], "failed", "{}", after.1);
}

#[tokio::test]
async fn antigravity_clean_up_that_cannot_finish_is_logged_once_without_a_path() {
    let mut world = World::open(LoginOn::AnotherComputer).await;
    world.google_answers_for(AGY_EMAIL, "new");
    let ended = end_of_the_program_holding(&world.login_home.join("alive"));
    let id = world.antigravity_waiting_for_the_code().await;
    world.paste(&id, "good-code").await;
    world.job(&id, &["succeeded"]).await;
    within("the program's end", ended).await.unwrap();

    world.stop_the_dashboard().await;
    fs::write(world.scope.join("unreachable"), "").expect("the computer stops answering");
    world.start_the_dashboard().await;

    let current = world.ccs.join("logs/current.jsonl");
    let logged = |entry: &Value| {
        entry["level"] == "warn" && entry["message"] == aac_core::signin::LEFT_STAGED_HOME
    };
    within(
        "the clean-up of the left-behind home",
        world.until_printed("aac-http ended sign-ins settled"),
    )
    .await;
    let found: Vec<Value> = fs::read_to_string(&current)
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).expect("every log line is one JSON entry"))
        .collect();
    let said: Vec<&Value> = found.iter().filter(|entry| logged(entry)).collect();
    assert_eq!(said.len(), 1, "one line about the clean-up in {found:#?}");
    let line = said[0].to_string();
    for leaked in ["/", "@", "alpha", AGY_EMAIL] {
        assert!(
            !line.contains(leaked),
            "the line holds no path, address or name: {line}"
        );
    }
}

#[tokio::test]
async fn antigravity_add_saves_a_new_profile_and_leaves_the_logins_there_alone() {
    let mut world = World::open(LoginOn::AnotherComputer).await;
    world.google_answers_for("second@example.test", "second");
    let _ended = end_of_the_program_holding(&world.login_home.join("alive"));
    let id = world.add_waiting_for_the_code().await;

    world.paste(&id, "good-code").await;
    let job = world.job(&id, &["succeeded"]).await;

    assert_eq!(job["result"]["email"], "second@example.test", "{job}");
    assert_eq!(world.held_login(), antigravity_login(AGY_EMAIL, "old"));
    let (revision, copy) = world.saved_copy();
    assert_eq!(revision, 2);
    assert_eq!(copy, saved_antigravity_login("old"));
    let added: Vec<String> = fs::read_dir(world.ccs.join("antigravity-instances/beta/ubuntu"))
        .unwrap()
        .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect();
    assert_eq!(added.len(), 1);
    assert!(added[0].contains("refresh-second"));
    assert_eq!(world.staged_antigravity_homes(), 0);
}

#[tokio::test]
async fn antigravity_cancel_while_the_renewal_is_being_saved_still_saves_it() {
    let mut world = World::open(LoginOn::AnotherComputer).await;
    let _ended = end_of_the_program_holding(&world.login_home.join("alive"));
    let (id, held) = world.saving_the_renewal().await;
    assert_eq!(world.held_login(), antigravity_login(AGY_EMAIL, "new"));

    world.cancel_while_saving(&id).await;
    held.deliver().await;
    let job = world.job(&id, &["succeeded", "cancelled", "failed"]).await;

    assert_eq!(job["state"], "succeeded", "{job}");
    let (revision, copy) = world.saved_copy();
    assert_eq!(revision, 2);
    assert!(copy.contains("refresh-new"));
}

#[tokio::test]
async fn antigravity_cancel_while_an_add_is_being_saved_adds_nothing() {
    let mut world = World::open(LoginOn::AnotherComputer).await;
    world.google_answers_for("second@example.test", "second");
    let _ended = end_of_the_program_holding(&world.login_home.join("alive"));
    let held = world.hold_the_answer_to(r#""action":"install""#);
    let id = world.add_waiting_for_the_code().await;
    world.paste(&id, "good-code").await;
    held.arrived().await;

    world.cancel_while_saving(&id).await;
    held.deliver().await;
    let job = world.job(&id, &["succeeded", "cancelled", "failed"]).await;

    assert_eq!(job["state"], "cancelled", "{job}");
    world.assert_nothing_changed();
    assert!(!world.ccs.join("antigravity-instances/beta").exists());
}

#[tokio::test]
async fn antigravity_cancel_does_not_hide_that_agys_own_login_was_not_updated() {
    let mut world = World::open(LoginOn::AnotherComputer).await;
    let _ended = end_of_the_program_holding(&world.login_home.join("alive"));
    let native = world.login_home.join(".gemini/antigravity-cli");
    private(
        &native.join("antigravity-oauth-token"),
        &antigravity_login(AGY_EMAIL, "old"),
    );
    fs::set_permissions(&native, fs::Permissions::from_mode(0o500)).unwrap();
    let (id, held) = world.saving_the_renewal().await;

    world.cancel_while_saving(&id).await;
    held.deliver().await;
    let job = world.job(&id, &["succeeded", "cancelled", "failed"]).await;

    fs::set_permissions(&native, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(job["state"], "succeeded", "{job}");
    assert_eq!(job["error"], Value::Null, "{job}");
    assert_eq!(job["remark"]["code"], "agy_own_login_not_updated", "{job}");
    assert_eq!(
        job["remark"]["message"],
        "The account is signed in again in AAC, but agy's own login on the VM could not be \
         updated and still holds the old sign-in."
    );
    assert_eq!(world.saved_copy().0, 2);
}

#[tokio::test]
async fn antigravity_cancel_does_not_hide_that_the_saved_copy_was_not_updated() {
    let mut world = World::open(LoginOn::AnotherComputer).await;
    let _ended = end_of_the_program_holding(&world.login_home.join("alive"));
    let (id, held) = world.saving_the_renewal().await;
    private(
        &world
            .ccs
            .join("antigravity-profiles/registry-000000000002.json"),
        "damaged",
    );

    world.cancel_while_saving(&id).await;
    held.deliver().await;
    let job = world.job(&id, &["succeeded", "cancelled", "failed"]).await;

    assert_eq!(job["error"]["code"], "saved_copy_not_updated", "{job}");
    assert_eq!(world.held_login(), antigravity_login(AGY_EMAIL, "new"));
}

#[tokio::test]
async fn antigravity_cancel_does_not_hide_that_the_install_answer_was_lost() {
    let mut world = World::open(LoginOn::AnotherComputer).await;
    let _ended = end_of_the_program_holding(&world.login_home.join("alive"));
    let (id, held) = world.saving_the_renewal().await;

    world.cancel_while_saving(&id).await;
    held.lose().await;
    let job = world.job(&id, &["succeeded", "cancelled", "failed"]).await;

    assert_eq!(job["error"]["code"], "install_unconfirmed", "{job}");
}

async fn a_sign_in_cut_off_by_a_restart_is_discarded_and_the_next_one_starts(numbering: Numbering) {
    let mut world = World::open(LoginOn::AnotherComputer).await;
    world.restart_as(Numbering::AsBefore).await;
    world.google_answers_for(AGY_EMAIL, "new");
    let _ended = end_of_the_program_holding(&world.login_home.join("alive"));
    let unsent = world.stop_before_sending(r#""action":"install""#);
    let id = world.antigravity_waiting_for_the_code().await;
    world.paste(&id, "good-code").await;
    unsent.arrived().await;
    assert_eq!(world.staged_antigravity_homes(), 1);

    world.restart_as(numbering).await;

    world.staged_login_discarded().await;
    assert_eq!(world.staged_antigravity_homes(), 0);
    let _again = end_of_the_program_holding(&world.login_home.join("alive"));
    world.antigravity_waiting_for_the_code().await;
}

#[tokio::test]
async fn antigravity_a_restart_under_the_same_process_number_leaves_no_sign_in_behind() {
    a_sign_in_cut_off_by_a_restart_is_discarded_and_the_next_one_starts(Numbering::AsBefore).await;
}

#[tokio::test]
async fn antigravity_a_restart_under_another_process_number_leaves_no_sign_in_behind() {
    a_sign_in_cut_off_by_a_restart_is_discarded_and_the_next_one_starts(Numbering::Shifted).await;
}
