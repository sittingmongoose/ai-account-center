use super::flows;
use super::settings::log_source_problem;
use super::*;
use crate::accounts::checks;
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};

fn clock() -> crate::accounts::view::Clock {
    crate::accounts::view::Clock {
        now: 1_764_043_200_000.0,
        zone: "America/New_York".into(),
        format: |ms: f64, _options: &[(&'static str, &'static str)], _zone: &str| {
            let days = ((ms - 1_764_043_200_000.0) / 86_400_000.0).round() as i64;
            format!("Nov {}", 14 + days)
        },
        parse: |value: &str| match value {
            "" => None,
            "2026-11-20T05:00:00Z" => Some(1_764_043_200_000.0 + 5.0 * 86_400_000.0),
            _ => None,
        },
    }
}

#[derive(Clone, Debug)]
enum Answer {
    Ok(Value),
    Refused { status: u16, payload: Value },
}

struct Server {
    routes: HashMap<String, VecDeque<Answer>>,
    pub calls: Vec<(String, String, Value)>,
    pub toasts: Vec<(String, String, String)>,
}

impl Server {
    fn new(routes: Vec<(&str, Vec<Answer>)>) -> Self {
        let mut map = HashMap::new();
        for (key, answers) in routes {
            map.insert(key.to_string(), answers.into_iter().collect());
        }
        Server {
            routes: map,
            calls: Vec::new(),
            toasts: Vec::new(),
        }
    }

    fn answer(&mut self, key: &str) -> Answer {
        let Some(queue) = self.routes.get_mut(key) else {
            return Answer::Refused {
                status: 404,
                payload: json!({ "code": "not_found" }),
            };
        };
        queue.pop_front().unwrap_or(Answer::Refused {
            status: 404,
            payload: json!({ "code": "not_found" }),
        })
    }

    fn run(&mut self, ctl: &mut Controller, fx: Vec<Effect>) {
        let mut queue: VecDeque<Effect> = fx.into();
        let mut steps = 0;
        while let Some(effect) = queue.pop_front() {
            steps += 1;
            assert!(steps < 400, "the effects did not settle");
            match effect {
                Effect::Call { id, request } => {
                    let key = format!("{} {}", request.method, request.path);
                    let answer = self.answer(&key);
                    self.calls.push((
                        request.method.to_string(),
                        request.path.clone(),
                        request.body.clone().unwrap_or(Value::Null),
                    ));
                    let arg = match answer {
                        Answer::Ok(payload) => {
                            json!({ "id": id, "ok": true, "status": 200, "payload": payload })
                        }
                        Answer::Refused { status, payload } => {
                            json!({ "id": id, "ok": false, "status": status, "payload": payload })
                        }
                    };
                    let more = ctl.command("answer", &arg);
                    queue.extend(more);
                }
                Effect::Changed => {}
                Effect::Toast {
                    kind, title, body, ..
                } => {
                    self.toasts.push((kind.to_string(), title, body));
                }
                Effect::SetData(data) => {
                    let more = ctl.command("dashboard", &json!({ "data": data }));
                    queue.extend(more);
                }
                Effect::Reload => {
                    let more = ctl.command("loadRegistry", &json!({ "now": 0 }));
                    queue.extend(more);
                }
                Effect::Copy { .. }
                | Effect::Strength(_)
                | Effect::Open(_)
                | Effect::Schedule { .. }
                | Effect::Cancel { .. }
                | Effect::NetworkChanged(_)
                | Effect::StorageRemove
                | Effect::SetZone(_)
                | Effect::Later { .. } => {}
            }
        }
    }

    fn last_toast(&self) -> &(String, String, String) {
        self.toasts.last().expect("a toast")
    }
}

fn dashboard(accounts: Value, settings: Value) -> Value {
    json!({ "schemaVersion": 1, "accounts": accounts, "providers": [], "settings": settings })
}

fn controller(dash: Value) -> Controller {
    let mut ctl = Controller::new(clock());
    ctl.command("dashboard", &json!({ "data": dash }));
    ctl
}

fn act(ctl: &mut Controller, server: &mut Server, action: &str, value: &str) {
    let fx = ctl.command(
        "handle",
        &json!({ "action": action, "value": value, "now": 1_764_043_200_000.0, "zone": "America/New_York" }),
    );
    server.run(ctl, fx);
}

#[test]
fn show_on_dashboard_and_in_the_tray_save_only_their_own_list() {
    let mut server = Server::new(vec![(
        "PATCH /api/accounts/visibility",
        vec![Answer::Ok(
            json!({ "hiddenProviders": ["zai", "kimi-code"], "hiddenAccountIds": ["codex:x"], "trayHiddenProviders": [] }),
        )],
    )]);
    let mut ctl = controller(dashboard(
        json!([{ "id": "kimi-code:usage", "provider": "kimi-code" }]),
        json!({ "hiddenProviders": ["zai"], "hiddenAccountIds": ["codex:x"], "trayHiddenProviders": [] }),
    ));
    act(&mut ctl, &mut server, "accounts-show", "kimi-code:hide");
    assert_eq!(
        server.calls[0].2,
        json!({ "hiddenProviders": { "hide": ["kimi-code"], "show": [] } })
    );
    let settings = ctl.dashboard()["settings"].clone();
    assert_eq!(settings["hiddenAccountIds"], json!(["codex:x"]));
    assert_eq!(settings["hiddenProviders"], json!(["zai", "kimi-code"]));
    assert_eq!(ctl.dashboard()["accounts"][0]["hidden"], json!(true));
    assert_eq!(server.last_toast().1, "Kimi Code hidden from the dashboard");
    assert!(ctl.state.vis_pending.is_empty());
    let mut refused = Server::new(vec![(
        "PATCH /api/accounts/visibility",
        vec![Answer::Refused {
            status: 500,
            payload: json!({ "code": "visibility_write_failed" }),
        }],
    )]);
    let mut ctl = controller(dashboard(json!([]), json!({ "hiddenProviders": [] })));
    act(&mut ctl, &mut refused, "accounts-show", "zai:hide");
    assert_eq!(ctl.dashboard()["settings"]["hiddenProviders"], json!([]));
    assert!(!refused.toasts.is_empty());
    let mut old = Server::new(vec![]);
    let mut ctl = controller(dashboard(json!([]), json!({ "hiddenProviders": [] })));
    act(&mut ctl, &mut old, "accounts-tray", "zai:hide");
    assert!(old.calls.is_empty());
}

#[test]
fn one_accounts_dashboard_and_tray_switches_are_independent() {
    let id = "codex:party";
    let mut server = Server::new(vec![(
        "PATCH /api/accounts/visibility",
        vec![
            Answer::Ok(json!({ "hiddenAccountIds": [id], "trayHiddenAccountIds": [] })),
            Answer::Ok(json!({ "hiddenAccountIds": [id], "trayHiddenAccountIds": [id] })),
        ],
    )]);
    let mut ctl = controller(dashboard(
        json!([{ "id": id, "provider": "codex", "email": "party@example.test", "hidden": false, "trayHidden": false }]),
        json!({ "hiddenAccountIds": [], "trayHiddenAccountIds": [] }),
    ));
    act(&mut ctl, &mut server, "account-show", "codex:party|hide");
    assert_eq!(
        server.calls[0].2,
        json!({ "hiddenAccountIds": { "hide": [id], "show": [] } })
    );
    assert_eq!(
        ctl.dashboard()["settings"]["trayHiddenAccountIds"],
        json!([])
    );
    act(&mut ctl, &mut server, "account-tray", "codex:party|hide");
    assert_eq!(
        server.calls[1].2,
        json!({ "trayHiddenAccountIds": { "hide": [id], "show": [] } })
    );
    let mut bad = Server::new(vec![]);
    act(&mut ctl, &mut bad, "account-show", "Codex:Party|hide");
    assert!(bad.calls.is_empty());
}

#[test]
fn a_rename_patches_the_row_and_sends_the_display_email_only_when_the_field_is_there() {
    let mut server = Server::new(vec![
        (
            "PATCH /api/accounts/codex%3Aparty",
            vec![Answer::Ok(
                json!({ "account": { "id": "codex:party", "label": "Work", "ownerEmail": "me@example.test" } }),
            )],
        ),
        (
            "GET /api/accounts/registry",
            vec![Answer::Ok(json!({ "accounts": [] }))],
        ),
    ]);
    let mut ctl = controller(dashboard(
        json!([{ "id": "codex:party", "provider": "codex", "label": "Party" }]),
        json!({}),
    ));
    act(
        &mut ctl,
        &mut server,
        "account-rename",
        "codex:party\nWork\nme@example.test",
    );
    assert_eq!(
        server.calls[0].2,
        json!({ "label": "Work", "email": "me@example.test" })
    );
    assert_eq!(ctl.dashboard()["accounts"][0]["label"], json!("Work"));
    assert_eq!(
        ctl.dashboard()["accounts"][0]["ownerEmail"],
        json!("me@example.test")
    );
    assert_eq!(server.last_toast().1, "Renamed to Work");
    let mut quiet = Server::new(vec![]);
    act(&mut ctl, &mut quiet, "account-rename", "codex:party\n\n");
    assert!(quiet.calls.is_empty());
    assert!(ctl.state.lines.contains_key("codex:party"));
}

#[test]
fn remove_asks_then_commits_with_the_servers_token_and_a_refusal_opens_a_line() {
    let mut server = Server::new(vec![
        (
            "POST /api/accounts/codex%3Aother/remove",
            vec![
                Answer::Ok(json!({ "confirmation": { "token": "t-1", "effects": ["data"] } })),
                Answer::Ok(json!({ "trashId": "trash-9", "purgeAfter": "2026-11-20T05:00:00Z" })),
            ],
        ),
        (
            "GET /api/accounts/registry",
            vec![Answer::Ok(json!({ "accounts": [] }))],
        ),
    ]);
    let mut ctl = controller(dashboard(
        json!([{ "id": "codex:other", "provider": "codex", "label": "Other" }]),
        json!({}),
    ));
    act(&mut ctl, &mut server, "remove", "codex:other");
    assert_eq!(ctl.state.lines["codex:other"]["kind"], json!("confirm"));
    assert_eq!(ctl.state.lines["codex:other"]["token"], json!("t-1"));
    act(&mut ctl, &mut server, "remove-commit", "codex:other");
    assert_eq!(server.calls[1].2, json!({ "confirmationToken": "t-1" }));
    assert!(ctl.state.lines.get("codex:other").is_none());
    assert_eq!(server.last_toast().1, "Removed Other");
    assert!(
        server.last_toast().2.contains("until Nov 19"),
        "{:?}",
        server.last_toast()
    );
    assert!(server.last_toast().2.contains("Restore brings it back"));
    let before = server.calls.len();
    act(&mut ctl, &mut server, "remove-commit", "codex:other");
    assert_eq!(
        server.calls.len(),
        before,
        "a commit without its token sends nothing"
    );
    let mut refused = Server::new(vec![(
        "POST /api/accounts/claude%3Awork/remove",
        vec![Answer::Refused {
            status: 409,
            payload: json!({ "code": "account_protected" }),
        }],
    )]);
    act(&mut ctl, &mut refused, "remove", "claude:work");
    assert_eq!(ctl.state.lines["claude:work"]["kind"], json!("refused"));
    assert_eq!(
        ctl.state.lines["claude:work"]["code"],
        json!("account_protected")
    );
    assert!(refused.toasts.is_empty());
}

#[test]
fn a_default_claude_profile_removes_only_after_its_email_is_typed() {
    let mut server = Server::new(vec![(
        "POST /api/accounts/claude%3Awork/remove",
        vec![
            Answer::Ok(json!({ "confirmation": { "token": "t-2", "expectsTyped": "email" } })),
            Answer::Refused {
                status: 400,
                payload: json!({ "code": "invalid_body" }),
            },
            Answer::Ok(json!({ "trashId": "trash-3" })),
        ],
    )]);
    let mut ctl = controller(dashboard(
        json!([{ "id": "claude:work", "provider": "claude", "email": "work@example.test" }]),
        json!({}),
    ));
    act(&mut ctl, &mut server, "remove", "claude:work");
    let flow = &ctl.state.flows["claude"];
    assert_eq!(flow["type"], json!("remove-email"));
    assert_eq!(flow["step"], json!("type"));
    assert_eq!(flow["token"], json!("t-2"));
    assert!(ctl.state.lines.get("claude:work").is_none());
    act(
        &mut ctl,
        &mut server,
        "flow-submit",
        "claude\nnope@example.test\n",
    );
    assert_eq!(
        server.calls[1].2,
        json!({ "confirmationToken": "t-2", "confirm": "nope@example.test" })
    );
    assert_eq!(
        ctl.state.flows["claude"]["error"]["title"],
        json!("That email does not match this account.")
    );
    act(
        &mut ctl,
        &mut server,
        "flow-submit",
        "claude\nwork@example.test\n",
    );
    assert!(ctl.state.flows.get("claude").is_none());
    assert_eq!(server.last_toast().1, "Removed work@example.test");
}

#[test]
fn restore_and_purge_keep_their_approvals() {
    let mut server = Server::new(vec![
        (
            "POST /api/accounts/trash/trash-9/restore",
            vec![
                Answer::Ok(json!({ "confirmation": { "token": "r-1" } })),
                Answer::Ok(json!({ "restored": true })),
            ],
        ),
        (
            "GET /api/accounts/registry",
            vec![Answer::Ok(json!({ "trash": [], "accounts": [] }))],
        ),
    ]);
    let mut ctl = controller(dashboard(json!([]), json!({})));
    ctl.state.registry =
        json!({ "trash": [{ "trashId": "trash-9", "label": "work" }], "accounts": [] });
    act(&mut ctl, &mut server, "restore", "trash-9");
    assert_eq!(ctl.state.lines["trash:trash-9"]["kind"], json!("confirm"));
    act(&mut ctl, &mut server, "restore-commit", "trash-9");
    assert_eq!(server.calls[1].2, json!({ "confirmationToken": "r-1" }));
    assert_eq!(server.last_toast().1, "Restored work");
    let mut purge = Server::new(vec![
        (
            "POST /api/accounts/trash/trash-9/purge",
            vec![
                Answer::Ok(json!({ "confirmation": { "token": "p-1" } })),
                Answer::Refused {
                    status: 400,
                    payload: json!({ "code": "invalid_body" }),
                },
                Answer::Ok(json!({ "purged": true })),
            ],
        ),
        (
            "GET /api/accounts/registry",
            vec![Answer::Ok(json!({ "trash": [], "accounts": [] }))],
        ),
    ]);
    act(&mut ctl, &mut purge, "purge", "trash-9");
    assert_eq!(ctl.state.flows["claude"]["step"], json!("type"));
    act(&mut ctl, &mut purge, "flow-submit", "claude\nDELET\n");
    assert_eq!(
        purge.calls[1].2,
        json!({ "confirmationToken": "p-1", "confirm": "DELET" })
    );
    assert_eq!(
        ctl.state.flows["claude"]["error"]["title"],
        json!("Type DELETE exactly as shown.")
    );
    act(&mut ctl, &mut purge, "flow-submit", "claude\nDELETE\n");
    assert_eq!(ctl.state.flows["claude"]["step"], json!("done"));
    assert_eq!(purge.last_toast().1, "Deleted this profile for good");
}

#[test]
fn the_session_block_saves_the_lifetime_and_the_trusted_network() {
    let mut server = Server::new(vec![
        (
            "PUT /api/auth/session-lifetime",
            vec![Answer::Ok(json!({ "hours": 168, "days": 7 }))],
        ),
        (
            "PUT /api/auth/network",
            vec![Answer::Ok(json!({ "trustLocalNetwork": true }))],
        ),
        (
            "GET /api/auth/session",
            vec![Answer::Ok(json!({ "sessionTimeoutHours": 168 }))],
        ),
        (
            "GET /api/auth/devices",
            vec![Answer::Ok(json!({ "devices": [] }))],
        ),
        (
            "GET /api/auth/network",
            vec![Answer::Ok(json!({ "trustLocalNetwork": true }))],
        ),
    ]);
    let mut ctl = controller(dashboard(json!([]), json!({})));
    ctl.state.signin = json!({
        "session": { "sessionLifetimeDays": 30, "sessionTimeoutHours": 720 },
        "devices": [], "devicesError": false, "network": { "trustLocalNetwork": false },
        "pw": blank_password(), "busy": ""
    });
    act(&mut ctl, &mut server, "session-lifetime", "7");
    assert_eq!(ctl.state.signin["session"]["sessionLifetimeDays"], json!(7));
    assert_eq!(server.last_toast().1, "Sessions now last 7 days");
    let before = server.calls.len();
    act(&mut ctl, &mut server, "session-lifetime", "7");
    assert_eq!(server.calls.len(), before);
    act(&mut ctl, &mut server, "network-on", "on");
    assert_eq!(
        ctl.state.signin["network"]["trustLocalNetwork"],
        json!(true)
    );
    assert_eq!(server.last_toast().1, "Local network trusted");
    assert!(ctl.state.signin["busy"].as_str() == Some(""));
}

#[test]
fn the_password_form_refuses_before_sending_and_maps_the_servers_codes_to_fields() {
    assert_eq!(
        checks::strength("").get("lv").and_then(Value::as_u64),
        Some(0)
    );
    assert_eq!(
        checks::strength("short")
            .get("word")
            .and_then(Value::as_str),
        Some("Too short")
    );
    assert_eq!(
        checks::strength("correct horse battery staple!")
            .get("word")
            .and_then(Value::as_str),
        Some("Strong")
    );
    let mut server = Server::new(vec![(
        "POST /api/auth/password",
        vec![
            Answer::Refused {
                status: 403,
                payload: json!({ "code": "wrong_password" }),
            },
            Answer::Ok(json!({ "signedOutBrowsers": 1, "pairedDevices": 1 })),
        ],
    )]);
    let mut ctl = controller(dashboard(json!([]), json!({})));
    ctl.state.signin["pw"] = json!({ "open": true, "busy": false, "done": false, "field": "", "error": "", "nonce": 0, "strength": Value::Null });
    ctl.state.signin["devices"] = json!([{ "id": "d1", "name": "Mac tray" }]);
    let before = server.calls.len();
    act(&mut ctl, &mut server, "pw-submit", "\n\n\n");
    assert_eq!(server.calls.len(), before);
    assert_eq!(ctl.state.signin["pw"]["field"], json!("cur"));
    act(
        &mut ctl,
        &mut server,
        "pw-submit",
        "old-password\nnew-password-9\nnew-password-9\n1",
    );
    assert_eq!(ctl.state.signin["pw"]["field"], json!("cur"));
    act(
        &mut ctl,
        &mut server,
        "pw-submit",
        "old-password\nnew-password-9\nnew-password-9\n1",
    );
    assert_eq!(ctl.state.signin["pw"]["done"], json!(true));
    assert_eq!(
        server.last_toast().1,
        "Password changed. Mac tray stays signed in."
    );
}

#[test]
fn a_pasted_session_holds_its_cookie_while_a_workspace_is_chosen() {
    let mut server = Server::new(vec![(
        "PUT /api/accounts/web-session/qwen",
        vec![
            Answer::Refused {
                status: 409,
                payload: json!({ "code": "choose_workspace", "workspaces": [{ "id": "w1" }, { "id": "w2" }] }),
            },
            Answer::Ok(json!({ "check": "ok", "session": { "account": "me" } })),
        ],
    )]);
    let mut ctl = controller(dashboard(json!([]), json!({})));
    act(&mut ctl, &mut server, "paste-session", "qwen");
    assert_eq!(ctl.state.flows["qwen"]["step"], json!("paste"));
    act(
        &mut ctl,
        &mut server,
        "flow-submit",
        "qwen\nname=value; other=1\n",
    );
    assert_eq!(ctl.state.flows["qwen"]["step"], json!("choose"));
    assert!(!format!("{:?}", ctl.state).contains("name=value"));
    act(&mut ctl, &mut server, "web-session-pick", "qwen:w2");
    assert_eq!(server.calls[1].2["workspaceId"], json!("w2"));
    assert_eq!(ctl.state.flows["qwen"]["step"], json!("done"));
    assert_eq!(server.last_toast().1, "Qwen Token Plan session saved");
}

#[test]
fn a_supervised_sign_in_polls_its_job_and_asks_for_the_code_it_needs() {
    let mut server = Server::new(vec![
        (
            "POST /api/accounts/add",
            vec![Answer::Ok(
                json!({ "job": { "id": "j1", "state": "awaiting_code", "provider": "muse",
                                             "verification": { "url": "https://example.test/device", "userCode": "ABCD-1234" } } }),
            )],
        ),
        (
            "POST /api/accounts/signin-jobs/j1/code",
            vec![Answer::Ok(
                json!({ "id": "j1", "state": "verifying", "provider": "muse" }),
            )],
        ),
        (
            "GET /api/accounts/signin-jobs/j1",
            vec![Answer::Ok(
                json!({ "id": "j1", "state": "succeeded", "provider": "muse",
                                     "profileName": "work", "result": { "email": "work@example.test" } }),
            )],
        ),
        (
            "GET /api/accounts/registry",
            vec![Answer::Ok(json!({ "accounts": [] }))],
        ),
    ]);
    let mut ctl = controller(dashboard(json!([]), json!({})));
    act(&mut ctl, &mut server, "add", "muse");
    assert_eq!(ctl.state.flows["muse"]["type"], json!("job-add"));
    act(&mut ctl, &mut server, "flow-submit", "muse\nwork\n");
    assert_eq!(
        server.calls[0].2,
        json!({ "provider": "muse", "profileName": "work" })
    );
    assert_eq!(ctl.state.flows["muse"]["step"], json!("job"));
    assert_eq!(
        ctl.state.flows["muse"]["job"]["verification"]["userCode"],
        json!("ABCD-1234")
    );
    act(&mut ctl, &mut server, "flow-submit", "muse\nABCD-1234\n");
    assert_eq!(server.calls[1].2, json!({ "code": "ABCD-1234" }));
    let fx = ctl.command("timer", &json!({ "provider": "muse" }));
    server.run(&mut ctl, fx);
    assert_eq!(ctl.state.flows["muse"]["job"]["state"], json!("succeeded"));
    assert_eq!(server.last_toast().1, "work added");
    assert_eq!(server.last_toast().2, "Signed in as work@example.test.");
}

#[test]
fn a_cancel_shows_what_the_dashboard_answers() {
    let job = |state: &str, error: Value| json!({ "id": "j1", "state": state, "provider": "codex", "error": error });
    for (answer, left_open, toast) in [
        (
            job("cancelled", Value::Null),
            Value::Null,
            Some("Sign-in cancelled"),
        ),
        (
            job("failed", json!({ "code": "still_running" })),
            json!("failed"),
            None,
        ),
    ] {
        let mut server = Server::new(vec![
            (
                "POST /api/accounts/add",
                vec![Answer::Ok(json!({ "job": job("waiting", Value::Null) }))],
            ),
            (
                "POST /api/accounts/signin-jobs/j1/cancel",
                vec![Answer::Ok(answer)],
            ),
        ]);
        let mut ctl = controller(dashboard(json!([]), json!({})));
        act(&mut ctl, &mut server, "add", "codex");
        act(&mut ctl, &mut server, "flow-submit", "codex\nwork\n");
        act(&mut ctl, &mut server, "flow-cancel", "codex");
        let flow = ctl.state.flows.get("codex").cloned().unwrap_or_default();
        assert_eq!(flow["job"]["state"], left_open);
        assert_eq!(server.toasts.last().map(|said| said.1.as_str()), toast);
    }
}

#[test]
fn a_registry_read_adopts_a_running_job_and_never_revives_a_dismissed_one() {
    let mut server = Server::new(vec![(
        "GET /api/accounts/registry",
        vec![Answer::Ok(
            json!({ "accounts": [], "jobs": [{ "id": "j7", "provider": "codex", "state": "awaiting_code", "mode": "signin-again", "accountId": "codex:work" }] }),
        )],
    )]);
    let mut ctl = controller(dashboard(
        json!([{ "id": "codex:work", "provider": "codex", "email": "work@example.test" }]),
        json!({}),
    ));
    let fx = ctl.command("loadRegistry", &json!({}));
    server.run(&mut ctl, fx);
    assert_eq!(ctl.state.flows["codex"]["job"]["id"], json!("j7"));
    assert_eq!(
        ctl.state.flows["codex"]["email"],
        json!("work@example.test")
    );
    let fx = ctl.command(
        "handle",
        &json!({ "action": "flow-cancel", "value": "codex" }),
    );
    server.run(&mut ctl, fx);
    assert!(ctl.state.flows.get("codex").is_none());
    let fx = ctl.command("loadRegistry", &json!({}));
    server.run(&mut ctl, fx);
    assert!(
        ctl.state.flows.get("codex").is_none(),
        "a dismissed job is not opened again"
    );
}

#[test]
fn a_codex_sign_in_takes_its_computer_name_from_the_row() {
    let mut server = Server::new(vec![(
        "GET /api/accounts/registry",
        vec![Answer::Ok(
            json!({ "accounts": [], "jobs": [{ "id": "j8", "provider": "codex", "state": "starting", "mode": "signin-again", "accountId": "codex:work" }] }),
        )],
    )]);
    let mut ctl = controller(dashboard(
        json!([{ "id": "codex:work", "provider": "codex", "email": "work@example.test", "host": "nas1", "hostLabel": "Nas1" }]),
        json!({}),
    ));
    let fx = ctl.command("loadRegistry", &json!({}));
    server.run(&mut ctl, fx);
    assert_eq!(ctl.state.flows["codex"]["computer"], json!("Nas1"));
}

#[test]
fn an_antigravity_sign_in_takes_its_computer_name_from_the_row() {
    let mut server = Server::new(vec![(
        "GET /api/accounts/registry",
        vec![Answer::Ok(
            json!({ "accounts": [], "jobs": [{ "id": "j9", "provider": "antigravity", "state": "starting", "mode": "signin-again", "accountId": "antigravity:profile:work" }] }),
        )],
    )]);
    let mut ctl = controller(dashboard(
        json!([{ "id": "antigravity:profile:work", "provider": "antigravity", "email": "work@example.test", "host": "nas1", "hostLabel": "Nas1" }]),
        json!({}),
    ));
    let fx = ctl.command("loadRegistry", &json!({}));
    server.run(&mut ctl, fx);
    assert_eq!(ctl.state.flows["antigravity"]["computer"], json!("Nas1"));
}

#[test]
fn the_action_seam_is_the_pages_own_vocabulary() {
    let page = crate::page_actions::PAGE_ACTIONS;
    for kind in HANDLED_ACTIONS {
        assert!(page.contains(kind), "{kind} is a page action");
    }
    for kind in MUTATING_ACTIONS {
        assert!(handles(kind), "{kind} is answered");
        assert!(page.contains(kind), "{kind} is a page action");
    }
    for kind in [
        "accounts-show",
        "remove",
        "remove-commit",
        "restore",
        "purge",
        "pw-submit",
        "device-revoke",
    ] {
        assert!(handles(kind), "{kind} is answered");
    }
    for kind in ["refresh", "update-apps", "navigate", "theme", "logout"] {
        assert!(!handles(kind), "{kind} is not a page action");
    }
    assert_eq!(MUTATING_ACTIONS.len(), 33);
    assert!(!is_mutating("flow-cancel"));
    assert!(is_mutating("remove-commit"));
}

#[test]
fn the_log_source_form_refuses_what_the_server_would() {
    assert_eq!(
        log_source_problem("nope", "ubuntu", "/x", None).as_str(),
        "Pick a tool for the extra location."
    );
    assert_eq!(
        log_source_problem("jsonl", "mac", "/x", None).as_str(),
        "Generic JSONL usage is only scanned on Ubuntu."
    );
    assert!(
        log_source_problem("jsonl", "ubuntu", "relative", None).contains("Enter the absolute path")
    );
    assert!(log_source_problem("jsonl", "ubuntu", "/a/../b", None).contains("with no \"..\""));
    assert!(
        log_source_problem("omp", "ubuntu", "/ok", Some(&json!({}))).contains("Only generic JSONL")
    );
    assert_eq!(
        log_source_problem(
            "jsonl",
            "ubuntu",
            "/ok",
            Some(&json!({ "timestamp": "ts", "model": "m" }))
        ),
        String::new()
    );
    assert!(
        log_source_problem("jsonl", "ubuntu", "/ok", Some(&json!({ "model": "m" })))
            .contains("timestamp")
    );
    assert!(
        log_source_problem(
            "jsonl",
            "ubuntu",
            "/ok",
            Some(&json!({ "timestamp": "ts" }))
        )
        .contains("model")
    );
    assert!(
        log_source_problem(
            "jsonl",
            "ubuntu",
            "/ok",
            Some(&json!({ "timestamp": "a b", "model": "m" }))
        )
        .contains("not a dot path")
    );
    assert!(
        log_source_problem(
            "jsonl",
            "ubuntu",
            "/ok",
            Some(&json!({ "timestamp": "ts", "model": "m", "extra": "x" }))
        )
        .contains("no \"extra\"")
    );
}

#[test]
fn a_saved_log_source_bumps_the_form_and_a_duplicate_is_refused() {
    let prefs = json!({ "usageLogSources": [], "timeZone": "America/New_York" });
    let mut server = Server::new(vec![(
        "PATCH /api/accounts/preferences",
        vec![Answer::Ok(
            json!({ "usageLogSources": [{ "id": "log-1", "tool": "omp", "host": "ubuntu", "path": "/srv/a" }] }),
        )],
    )]);
    let mut ctl = controller(dashboard(json!([]), json!({})));
    ctl.state.prefs = json!({ "data": prefs, "busy": "", "cleanupBusy": false, "cleanupNote": "", "logSourcesError": "", "logSourcesNonce": 0 });
    act(
        &mut ctl,
        &mut server,
        "logsource-add",
        "omp\nNas1\n/srv/a\n".trim_end(),
    );
    assert_eq!(ctl.state.prefs["logSourcesNonce"], json!(1));
    assert_eq!(server.calls[0].2["addUsageLogSource"]["tool"], json!("omp"));
}

#[test]
fn reset_empties_every_owned_field() {
    let mut ctl = controller(dashboard(json!([]), json!({})));
    ctl.state.registry = json!({ "accounts": [{ "id": "a" }] });
    ctl.state
        .flows
        .insert("muse".into(), json!({ "kind": "job-add" }));
    ctl.state
        .lines
        .insert("a".into(), json!({ "kind": "asking" }));
    ctl.state.busy_act = "x".into();
    ctl.state.vis_pending = vec!["show:zai".into()];
    let fx = ctl.command("reset", &json!({}));
    assert!(
        fx.iter()
            .any(|effect| matches!(effect, Effect::Cancel { .. }))
    );
    assert!(ctl.state.registry.is_null());
    assert!(ctl.state.flows.is_empty());
    assert!(ctl.state.lines.is_empty());
    assert!(ctl.state.vis_pending.is_empty());
    assert_eq!(ctl.state.signin, blank_signin());
}

#[test]
fn the_inventorys_verified_at_matches_a_bare_profile_name() {
    let inventory = json!({ "profiles": [{ "id": "work", "verifiedAt": "2026-11-14T10:00:00Z" }] });
    assert_eq!(
        flows::terminal_verified_at(&inventory, "antigravity:profile:work"),
        Some("2026-11-14T10:00:00Z".into())
    );
    assert_eq!(
        flows::terminal_verified_at(&inventory, "antigravity:profile:other"),
        None
    );
}

#[test]
fn account_ids_follow_the_servers_list_rule() {
    assert!(account_id_ok("codex:party"));
    assert!(account_id_ok("plan-opencode-go-console-mac-0123456789ab"));
    assert!(!account_id_ok("plan-opencode-go-console-mac-0123456789AB"));
    assert!(!account_id_ok("Codex:party"));
    assert!(!account_id_ok("codex"));
    assert!(!account_id_ok("codex:a:b:c"));
    assert!(field_path_ok("usage.input_tokens"));
    assert!(!field_path_ok("usage..input"));
    assert!(!field_path_ok("usage."));
}

#[test]
fn codex_add_in_step3_pins_unpinned_t3_login_and_handles_empty_and_multiple() {
    let id1 = "a".repeat(64);
    let id2 = "b".repeat(64);
    let mut server = Server::new(vec![
        (
            "GET /api/accounts/codex-candidates",
            vec![
                Answer::Ok(json!({ "step3": true, "host": "ubuntu", "candidates": [] })),
                Answer::Ok(json!({
                    "step3": true,
                    "host": "ubuntu",
                    "candidates": [
                        { "identity": id1, "email": "newone@example.test", "plan": "pro", "host": "ubuntu", "hostLabel": "Ubuntu VM" }
                    ]
                })),
                Answer::Ok(json!({
                    "step3": true,
                    "host": "ubuntu",
                    "candidates": [
                        { "identity": id1, "email": "first@example.test", "plan": "pro", "host": "ubuntu", "hostLabel": "Ubuntu VM" },
                        { "identity": id2, "email": "second@example.test", "plan": "plus", "host": "ubuntu", "hostLabel": "Ubuntu VM" }
                    ]
                })),
            ],
        ),
        (
            "POST /api/accounts/add",
            vec![
                Answer::Ok(json!({
                    "pinned": true,
                    "account": { "id": "codex:newone", "provider": "codex", "profileName": "newone", "email": "newone@example.test", "plan": "pro" }
                })),
                Answer::Ok(json!({
                    "pinned": true,
                    "account": { "id": "codex:second", "provider": "codex", "profileName": "second", "email": "second@example.test", "plan": "plus" }
                })),
            ],
        ),
    ]);

    let mut dash = dashboard(json!([]), json!({}));
    dash["loginsStep3"] = json!(true);
    let mut ctl = controller(dash);

    act(&mut ctl, &mut server, "add", "codex");
    assert_eq!(ctl.state.flows["codex"]["type"], json!("codex-pin"));
    assert_eq!(ctl.state.flows["codex"]["step"], json!("empty"));

    act(&mut ctl, &mut server, "codex-pin-refresh", "codex");
    assert_eq!(ctl.state.flows["codex"]["step"], json!("name"));
    assert_eq!(ctl.state.flows["codex"]["name"], json!("newone"));
    assert_eq!(ctl.state.flows["codex"]["identity"], json!(id1));

    act(&mut ctl, &mut server, "flow-submit", "codex\nnewone\n");
    assert_eq!(
        server.calls[2].2,
        json!({ "provider": "codex", "profileName": "newone", "identity": id1 })
    );
    assert!(ctl.state.flows.get("codex").is_none());
    assert_eq!(server.last_toast().1, "newone added");

    act(&mut ctl, &mut server, "add", "codex");
    assert_eq!(ctl.state.flows["codex"]["step"], json!("choose"));
    act(&mut ctl, &mut server, "codex-pin-pick", &id2);
    assert_eq!(ctl.state.flows["codex"]["step"], json!("name"));
    assert_eq!(ctl.state.flows["codex"]["name"], json!("second"));
    act(&mut ctl, &mut server, "flow-submit", "codex\nsecond\n");
    let last_post = server
        .calls
        .iter()
        .rev()
        .find(|call| call.0 == "POST" && call.1 == "/api/accounts/add")
        .expect("second pin POST");
    assert_eq!(
        last_post.2,
        json!({ "provider": "codex", "profileName": "second", "identity": id2 })
    );
    assert_eq!(server.last_toast().1, "second added");
}

#[test]
fn codex_pin_flow_handles_step3_off_inventory_errors_and_submit_refusals() {
    let id1 = "a".repeat(64);
    let mut server = Server::new(vec![
        (
            "GET /api/accounts/codex-candidates",
            vec![
                Answer::Refused {
                    status: 502,
                    payload: json!({"code": "inventory_failed"}),
                },
                Answer::Ok(json!({ "step3": false, "host": Value::Null, "candidates": [] })),
                Answer::Ok(json!({
                    "step3": true,
                    "host": "ubuntu",
                    "candidates": [
                        { "identity": id1, "email": "fresh@example.test", "plan": "pro", "host": "ubuntu", "hostLabel": "Ubuntu VM" }
                    ]
                })),
            ],
        ),
        (
            "POST /api/accounts/add",
            vec![
                Answer::Refused {
                    status: 409,
                    payload: json!({"code": "duplicate_identity"}),
                },
                Answer::Refused {
                    status: 409,
                    payload: json!({"code": "codex_candidate_missing"}),
                },
                Answer::Refused {
                    status: 409,
                    payload: json!({"code": "step3_off"}),
                },
            ],
        ),
    ]);

    let mut dash = dashboard(json!([]), json!({}));
    dash["loginsStep3"] = json!(true);
    let mut ctl = controller(dash);

    act(&mut ctl, &mut server, "add", "codex");
    assert_eq!(ctl.state.flows["codex"]["step"], json!("empty"));
    assert_eq!(
        ctl.state.flows["codex"]["error"]["title"],
        json!("Could not check T3 Codex sign-ins")
    );

    act(&mut ctl, &mut server, "codex-pin-refresh", "codex");
    assert_eq!(ctl.state.flows["codex"]["step"], json!("step3_off"));
    act(&mut ctl, &mut server, "flow-cancel", "codex");
    assert!(ctl.state.flows.get("codex").is_none());

    act(&mut ctl, &mut server, "add", "codex");
    assert_eq!(ctl.state.flows["codex"]["step"], json!("name"));

    act(
        &mut ctl,
        &mut server,
        "flow-submit",
        "codex
fresh
",
    );
    assert_eq!(ctl.state.flows["codex"]["step"], json!("name"));
    assert_eq!(
        ctl.state.flows["codex"]["error"]["title"],
        json!("Already saved")
    );

    act(
        &mut ctl,
        &mut server,
        "flow-submit",
        "codex
fresh
",
    );
    assert_eq!(
        ctl.state.flows["codex"]["error"]["title"],
        json!("T3 Codex sign-in is no longer available")
    );

    act(
        &mut ctl,
        &mut server,
        "flow-submit",
        "codex
fresh
",
    );
    assert_eq!(
        ctl.state.flows["codex"]["error"]["title"],
        json!("Central Logins step 3 is off")
    );

    act(&mut ctl, &mut server, "flow-cancel", "codex");
    assert!(ctl.state.flows.get("codex").is_none());
}

#[test]
fn codex_pin_suggests_hyphenated_name_for_dotted_email_local_part() {
    let id1 = "e".repeat(64);
    let mut server = Server::new(vec![(
        "GET /api/accounts/codex-candidates",
        vec![Answer::Ok(json!({
            "step3": true,
            "host": "ubuntu",
            "candidates": [
                { "identity": id1, "email": "First.Last+work@example.test", "plan": "pro", "host": "ubuntu", "hostLabel": "Ubuntu VM" }
            ]
        }))],
    )]);
    let mut dash = dashboard(json!([]), json!({}));
    dash["loginsStep3"] = json!(true);
    let mut ctl = controller(dash);

    act(&mut ctl, &mut server, "add", "codex");
    assert_eq!(ctl.state.flows["codex"]["step"], json!("name"));
    assert_eq!(ctl.state.flows["codex"]["name"], json!("first-last-work"));
}

#[test]
fn codex_pin_repairs_pin_only_candidate_with_locked_name_even_when_row_is_listed() {
    let id1 = "f".repeat(64);
    let mut server = Server::new(vec![
        (
            "GET /api/accounts/codex-candidates",
            vec![Answer::Ok(json!({
                "step3": true,
                "host": "ubuntu",
                "candidates": [
                    {
                        "identity": id1,
                        "email": "different-local@example.test",
                        "plan": "pro",
                        "host": "ubuntu",
                        "hostLabel": "Ubuntu VM",
                        "pinnedName": "team"
                    }
                ]
            }))],
        ),
        (
            "POST /api/accounts/add",
            vec![Answer::Ok(json!({
                "pinned": true,
                "account": {
                    "id": "codex:team",
                    "provider": "codex",
                    "profileName": "team",
                    "email": "different-local@example.test",
                    "plan": "pro"
                }
            }))],
        ),
    ]);
    let mut dash = dashboard(
        json!([{
            "id": "codex:team",
            "provider": "codex",
            "label": "team",
            "email": "different-local@example.test",
            "status": "unavailable",
            "capabilities": { "codexProfile": "team" }
        }]),
        json!({}),
    );
    dash["loginsStep3"] = json!(true);
    let mut ctl = controller(dash);

    act(&mut ctl, &mut server, "add", "codex");
    assert_eq!(ctl.state.flows["codex"]["step"], json!("name"));
    assert_eq!(ctl.state.flows["codex"]["name"], json!("team"));
    assert_eq!(ctl.state.flows["codex"]["pinnedName"], json!("team"));

    act(
        &mut ctl,
        &mut server,
        "flow-submit",
        "codex\nwrong-override\n",
    );
    let last_post = server
        .calls
        .iter()
        .rev()
        .find(|(method, path, _)| method == "POST" && path == "/api/accounts/add")
        .expect("repair POST");
    assert_eq!(
        last_post.2,
        json!({ "provider": "codex", "profileName": "team", "identity": id1 })
    );
    assert_eq!(server.last_toast().1, "team repaired");
}

#[test]
fn codex_pin_candidates_keep_partial_hosts_for_empty_and_choose_steps() {
    let id1 = "a".repeat(64);
    let id2 = "b".repeat(64);
    let mut server = Server::new(vec![(
        "GET /api/accounts/codex-candidates",
        vec![
            Answer::Ok(json!({
                "step3": true,
                "host": "ubuntu",
                "candidates": [],
                "partialHosts": ["Nas lab"]
            })),
            Answer::Ok(json!({
                "step3": true,
                "host": "ubuntu",
                "candidates": [
                    { "identity": id1, "email": "first@example.test", "plan": "pro", "host": "ubuntu", "hostLabel": "Ubuntu VM" },
                    { "identity": id2, "email": "second@example.test", "plan": "plus", "host": "ubuntu", "hostLabel": "Ubuntu VM" }
                ],
                "partialHosts": ["Nas lab", "Lab (lab-b)"]
            })),
        ],
    )]);
    let mut dash = dashboard(json!([]), json!({}));
    dash["loginsStep3"] = json!(true);
    let mut ctl = controller(dash);

    act(&mut ctl, &mut server, "add", "codex");
    assert_eq!(ctl.state.flows["codex"]["step"], json!("empty"));
    assert_eq!(ctl.state.flows["codex"]["partialHosts"], json!(["Nas lab"]));

    act(&mut ctl, &mut server, "codex-pin-refresh", "codex");
    assert_eq!(ctl.state.flows["codex"]["step"], json!("choose"));
    assert_eq!(
        ctl.state.flows["codex"]["partialHosts"],
        json!(["Nas lab", "Lab (lab-b)"])
    );
}

#[test]
fn codex_pin_rollback_failed_copy_follows_the_servers_rollback_state() {
    for (state, expected) in [
        (
            "unpinned",
            "The change failed and the account is still in the list but has no pin, so AAC does not read it now. Reload to check the Codex accounts. Remove it if Remove is offered. If it is the only account, add another account before you remove it; if it is the default account, it cannot be removed here. Add it again if you want it.",
        ),
        (
            "stillPinned",
            "The change failed and the account is still in the list and pinned. Reload to check the Codex accounts.",
        ),
        (
            "restored",
            "The change failed and the account is still in the list and pinned. Reload to check the Codex accounts.",
        ),
        (
            "unknown",
            "The change failed and AAC could not check whether the account is pinned. Reload to check the Codex accounts.",
        ),
        (
            "",
            "The profile list could not be restored after the change failed. Reload to check the Codex accounts.",
        ),
    ] {
        let mut payload = json!({ "code": "rollback_failed" });
        if !state.is_empty() {
            payload["rollbackState"] = json!(state);
        }
        let mut server = Server::new(vec![
            (
                "GET /api/accounts/codex-candidates",
                vec![Answer::Ok(json!({
                    "step3": true,
                    "host": "ubuntu",
                    "candidates": [{
                        "identity": "a".repeat(64),
                        "email": "fresh@example.test",
                        "plan": "pro",
                        "host": "ubuntu",
                        "hostLabel": "Ubuntu VM"
                    }]
                }))],
            ),
            (
                "POST /api/accounts/add",
                vec![Answer::Refused {
                    status: 500,
                    payload,
                }],
            ),
        ]);
        let mut dash = dashboard(json!([]), json!({}));
        dash["loginsStep3"] = json!(true);
        let mut ctl = controller(dash);

        act(&mut ctl, &mut server, "add", "codex");
        assert_eq!(ctl.state.flows["codex"]["step"], json!("name"));
        act(&mut ctl, &mut server, "flow-submit", "codex\nfresh\n");
        let error = &ctl.state.flows["codex"]["error"];
        assert_eq!(error["title"], json!("Saved partially"), "state={state}");
        assert_eq!(error["body"], json!(expected), "state={state}");
    }
}

#[test]
fn codex_remove_rollback_failed_copy_follows_the_servers_rollback_state() {
    for (state, expected) in [
        (
            "unpinned",
            "The change failed and the account is still in the list but has no pin, so AAC does not read it now. Reload to check the Codex accounts. Remove it if Remove is offered. If it is the only account, add another account before you remove it; if it is the default account, it cannot be removed here. Add it again if you want it.",
        ),
        (
            "restored",
            "The change failed and the account is still in the list and pinned. Reload to check the Codex accounts.",
        ),
        (
            "unknown",
            "The change failed and AAC could not check whether the account is pinned. Reload to check the Codex accounts.",
        ),
        (
            "",
            "The profile list could not be restored after the change failed. Reload to check the Codex accounts.",
        ),
    ] {
        let mut payload = json!({ "code": "rollback_failed" });
        if !state.is_empty() {
            payload["rollbackState"] = json!(state);
        }
        let mut server = Server::new(vec![(
            "POST /api/accounts/codex%3Aother/remove",
            vec![
                Answer::Ok(json!({ "confirmation": { "token": "t-1", "effects": ["data"] } })),
                Answer::Refused {
                    status: 500,
                    payload,
                },
            ],
        )]);
        let mut ctl = controller(dashboard(
            json!([{ "id": "codex:other", "provider": "codex", "label": "Other" }]),
            json!({}),
        ));
        act(&mut ctl, &mut server, "remove", "codex:other");
        assert_eq!(ctl.state.lines["codex:other"]["kind"], json!("confirm"));
        act(&mut ctl, &mut server, "remove-commit", "codex:other");
        assert!(ctl.state.lines.get("codex:other").is_none());
        assert_eq!(server.last_toast().1, "Saved partially", "state={state}");
        assert_eq!(server.last_toast().2, expected, "state={state}");
    }
}

#[test]
fn a_failed_codex_pin_refresh_clears_earlier_partial_hosts() {
    let mut server = Server::new(vec![(
        "GET /api/accounts/codex-candidates",
        vec![
            Answer::Ok(json!({
                "step3": true,
                "host": "ubuntu",
                "candidates": [],
                "partialHosts": ["Nas lab"]
            })),
            Answer::Refused {
                status: 502,
                payload: json!({
                    "code": "inventory_failed",
                    "error": "T3 Codex logins could not be listed right now."
                }),
            },
        ],
    )]);
    let mut dash = dashboard(json!([]), json!({}));
    dash["loginsStep3"] = json!(true);
    let mut ctl = controller(dash);

    act(&mut ctl, &mut server, "add", "codex");
    assert_eq!(ctl.state.flows["codex"]["partialHosts"], json!(["Nas lab"]));
    act(&mut ctl, &mut server, "codex-pin-refresh", "codex");
    assert_eq!(ctl.state.flows["codex"]["step"], json!("empty"));
    assert_eq!(ctl.state.flows["codex"]["partialHosts"], json!([]));
    assert_eq!(
        ctl.state.flows["codex"]["error"]["title"],
        json!("Could not check T3 Codex sign-ins")
    );
}

#[test]
fn a_single_codex_pin_candidate_keeps_partial_hosts_for_the_name_step() {
    let id1 = "a".repeat(64);
    let mut server = Server::new(vec![(
        "GET /api/accounts/codex-candidates",
        vec![Answer::Ok(json!({
            "step3": true,
            "host": "ubuntu",
            "candidates": [{
                "identity": id1,
                "email": "fresh@example.test",
                "plan": "pro",
                "host": "ubuntu",
                "hostLabel": "Ubuntu VM"
            }],
            "partialHosts": ["Nas lab"]
        }))],
    )]);
    let mut dash = dashboard(json!([]), json!({}));
    dash["loginsStep3"] = json!(true);
    let mut ctl = controller(dash);

    act(&mut ctl, &mut server, "add", "codex");
    assert_eq!(ctl.state.flows["codex"]["step"], json!("name"));
    assert_eq!(ctl.state.flows["codex"]["partialHosts"], json!(["Nas lab"]));
}

#[test]
fn a_recheck_of_a_refused_key_asks_for_the_key_and_of_a_signed_out_one_for_the_sign_in() {
    for (provider, badge, wanted) in [
        (
            "opencode-go",
            Some("New key needed"),
            "New key needed. The provider no longer accepts the key saved in OpenCode; replace it there.",
        ),
        (
            "cursor",
            Some("New key needed"),
            "New key needed. The provider no longer accepts the Cursor key; run cursor-key set to replace it.",
        ),
        (
            "opencode-go",
            None,
            "Sign-in needed. Sign in again on the configured source to refresh usage.",
        ),
    ] {
        let id = format!("{provider}:usage:aaaaaaaa");
        let sentence = if badge.is_none() {
            "Sign in again on the configured source to refresh usage."
        } else if provider == "cursor" {
            "The provider no longer accepts the Cursor key; run cursor-key set to replace it."
        } else {
            "The provider no longer accepts the key saved in OpenCode; replace it there."
        };
        let mut row = json!({
            "id": id, "provider": provider, "status": "needs_sign_in", "windows": [],
            "message": sentence
        });
        if let Some(badge) = badge {
            row["badge"] = json!(badge);
        }
        let mut ctl = controller(dashboard(json!([row.clone()]), json!({})));
        let route = format!("POST {}", routes::recheck(&id, None).path);
        let mut server = Server::new(vec![(
            route.as_str(),
            vec![Answer::Ok(json!({ "account": row }))],
        )]);
        act(&mut ctl, &mut server, "recheck", &id);
        let said = server.toasts.last().expect("a toast");
        assert_eq!(said.2, wanted, "{provider} {badge:?}");
    }
}

#[test]
fn a_recheck_says_the_rows_own_word_and_sentence_for_every_answer() {
    let refused_key = "The provider no longer accepts the key saved in OpenCode; replace it there.";
    let limit = "Usage refresh is rate limited. The provider cooldown is being respected.";
    for (status, badge, sentence, there, wanted) in [
        (
            "needs_sign_in",
            "New key needed",
            refused_key,
            "",
            "New key needed. The provider no longer accepts the key saved in OpenCode; replace it there.",
        ),
        (
            "needs_sign_in",
            "New key needed",
            refused_key,
            " there",
            "New key needed. The provider no longer accepts the key saved in OpenCode; replace it there.",
        ),
        ("needs_sign_in", "New key needed", "", "", "New key needed"),
        (
            "unavailable",
            "",
            limit,
            "",
            "Unavailable. Usage refresh is rate limited. The provider cooldown is being respected.",
        ),
        (
            "unavailable",
            "",
            "The configured account subscription is inactive.",
            "",
            "Unavailable. The configured account subscription is inactive.",
        ),
        (
            "needs_sign_in",
            "",
            "Choose a team in the configured browser quota session.",
            "",
            "Sign-in needed. Choose a team in the configured browser quota session.",
        ),
        (
            "needs_sign_in",
            "",
            "Sign in again on the configured source to refresh usage.",
            "",
            "Sign-in needed. Sign in again on the configured source to refresh usage.",
        ),
        (
            "unavailable",
            "",
            "",
            "",
            "Unavailable. Sign in, then re-check.",
        ),
        (
            "unavailable",
            "",
            "",
            " there",
            "Unavailable. Sign in there, then re-check.",
        ),
    ] {
        let mut row = json!({ "status": status, "message": sentence });
        if !badge.is_empty() {
            row["badge"] = json!(badge);
        }
        assert_eq!(
            flows::recheck_words(&row, there),
            wanted,
            "{status} {badge} '{sentence}'"
        );
    }
    assert_eq!(
        flows::recheck_words(&Value::Null, ""),
        "No reading. Sign in, then re-check."
    );
    assert_eq!(
        flows::recheck_words(&Value::Null, " there"),
        "No reading. Sign in there, then re-check."
    );
}
