use super::super::gates;
use super::super::model::{Action, Flow, Line, TrashRow};
use super::{Clock, Ctx, article, boolean, clock_word, day_word, relative, text};
use serde_json::Value;

fn home_sentence(f: &Value) -> String {
    let whose = match text(f, "home") {
        "terminal" => "the terminal's Codex",
        "t3" => "T3's Codex",
        _ => return String::new(),
    };
    let computer = text(f, "computer");
    if computer.is_empty() {
        format!("This sign-in is for {whose}. ")
    } else {
        format!("This sign-in is for {whose} on {computer}. ")
    }
}

fn steps(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_string()).collect()
}

fn btn(act: &str, value: &str, label: &str) -> Action {
    Action {
        act: act.into(),
        value: value.into(),
        label: label.into(),
        enabled: true,
        probe: format!("{act}:{value}"),
        ..gates::action()
    }
}

fn styled(mut action: Action, style: &str) -> Action {
    action.style = style.into();
    action
}

fn provider_label(provider: &str) -> String {
    super::provider_label(provider)
}

fn partial_hosts_note(f: &Value) -> String {
    let hosts: Vec<&str> = f
        .get("partialHosts")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if hosts.is_empty() {
        String::new()
    } else {
        format!(
            " Could not check these computers for T3 Codex sign-ins: {}.",
            hosts.join(", ")
        )
    }
}

pub fn job_error_code(job: &Value) -> String {
    job.get("error")
        .map(|error| text(error, "code"))
        .unwrap_or_default()
        .to_owned()
}

pub fn job_error_text(job: &Value) -> String {
    let code = job_error_code(job);
    let provider = text(job, "provider");
    let label = provider_label(provider);
    match code.as_str() {
        "tool_missing" => format!(
            "The {label} command-line tool is not installed on the dashboard computer."
        ),
        "unexpected_output" => "The sign-in tool answered in a way the dashboard does not recognise. Nothing was saved.".into(),
        "identity_mismatch" => "You signed in as a different account. Sign in with the same account; nothing was changed.".into(),
        "duplicate_identity" => "That account is already saved as another profile. Nothing was added.".into(),
        "timeout" => "The code expired before it was approved. Start again for a new code.".into(),
        "provider_denied" => "The sign-in was refused or cancelled at the provider. Nothing was saved.".into(),
        "write_failed" => "The new sign-in could not be saved safely. Nothing was changed.".into(),
        "server_restarted" => "The dashboard restarted during the sign-in. Start again.".into(),
        "still_running" => "The sign-in tool is still running or being stopped. Nothing was saved. Try again in a moment.".into(),
        "computer_unreachable" | "codex_missing" | "instance_missing" | "logins_unreadable"
        | "agent_outdated" | "install_unconfirmed" | "agy_missing" | "account_unconfirmed"
        | "agy_logins_unreadable" | "saved_copy_not_updated" | "live_login_not_updated"
        | "end_unconfirmed"
        | "sign_in_unconfirmed" => job
            .get("error")
            .map(|error| text(error, "message"))
            .unwrap_or_default()
            .into(),
        _ => {
            if text(job, "state") == "cancelled" {
                "The sign-in was cancelled. Nothing was saved.".into()
            } else {
                "The sign-in did not finish. Nothing was saved.".into()
            }
        }
    }
}

fn apply_error(flow: &mut Flow, f: &Value) {
    if let Some(error) = f.get("error") {
        flow.error = text(error, "title").into();
        flow.error_body = text(error, "body").into();
    }
}

fn expires_line(clock: &Clock, iso: &str) -> String {
    let Some(at) = super::at(clock, iso) else {
        return String::new();
    };
    format!(
        "Code expires at {}{}",
        clock_word(clock, iso),
        if at - clock.now < 120_000.0 {
            " (soon)"
        } else {
            ""
        }
    )
}

fn job_of(f: &Value) -> Option<&Value> {
    f.get("job").filter(|job| job.is_object())
}

fn job_state(job: Option<&Value>) -> &str {
    job.map(|job| text(job, "state")).unwrap_or_default()
}

pub fn flow_view(
    provider: &str,
    f: Option<&Value>,
    ctx: &Ctx,
    clock: &Clock,
    trust_note: &str,
    data: &Value,
) -> Flow {
    let closed = Flow::default();
    let Some(f) = f else {
        return closed;
    };
    if !f.is_object() {
        return closed;
    }
    let label = provider_label(provider);
    let kind = text(f, "type");
    let mut v = Flow {
        open: true,
        key: format!(
            "{kind}:{}:{}",
            text(f, "accountId"),
            f.get("serial").and_then(Value::as_f64).unwrap_or(0.0) as i64
        ),
        ..Flow::default()
    };
    let cancel = styled(btn("flow-cancel", provider, "Cancel"), "ghost");
    let close = styled(btn("flow-cancel", provider, "Close"), "ghost");
    let done = btn("flow-done", provider, "Done");
    let busy = boolean(f, "busy");
    match kind {
        "codex-pin" => {
            v.steps = steps(&["Find T3 login", "Name the profile", "Pinned"]);
            let step = text(f, "step");
            if step == "loading" {
                v.cur = 0;
                v.title = "Add a Codex account".into();
                v.waiting = "Checking T3 Codex sign-ins".into();
                v.actions = vec![cancel];
                return v;
            }
            if step == "step3_off" {
                v.cur = 0;
                v.title = "Central Logins step 3 is off".into();
                v.body = "Central Logins step 3 is off on this server. Reload the page to add a Codex account with a sign-in.".into();
                v.actions = vec![cancel];
                apply_error(&mut v, f);
                return v;
            }
            if step == "empty" {
                v.cur = 0;
                v.title = "Add a Codex account".into();
                v.body = format!(
                    "No unpinned T3 Codex sign-in was found yet. Sign in to the new Codex account in T3 Code first, then refresh.{}",
                    partial_hosts_note(f)
                );
                v.actions = vec![
                    Action {
                        busy,
                        enabled: !busy,
                        style: "primary".into(),
                        ..btn("codex-pin-refresh", "codex", "Refresh")
                    },
                    cancel,
                ];
                apply_error(&mut v, f);
                return v;
            }
            if step == "choose" {
                v.cur = 0;
                v.title = "Choose a T3 Codex sign-in".into();
                v.body = format!(
                    "Pick the unpinned Codex account you want the dashboard to read from T3.{}",
                    partial_hosts_note(f)
                );
                let candidates = f
                    .get("candidates")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                for (index, cand) in candidates.iter().enumerate() {
                    let identity = text(cand, "identity");
                    let email = text(cand, "email");
                    let plan = text(cand, "plan");
                    let host_label = text(cand, "hostLabel");
                    let pinned_name = text(cand, "pinnedName");
                    let base = if plan.is_empty() {
                        email.to_string()
                    } else {
                        format!("{email} ({plan})")
                    };
                    let with_host = if host_label.is_empty() {
                        base
                    } else {
                        format!("{base} on {host_label}")
                    };
                    let btn_label = if pinned_name.is_empty() {
                        with_host
                    } else {
                        format!("{with_host} (repair {pinned_name})")
                    };
                    v.actions.push(Action {
                        busy,
                        enabled: !busy,
                        style: if index == 0 { "primary" } else { "default" }.into(),
                        ..btn("codex-pin-pick", identity, &btn_label)
                    });
                }
                v.actions.push(Action {
                    busy,
                    enabled: !busy,
                    ..btn("codex-pin-refresh", "codex", "Refresh")
                });
                v.actions.push(cancel);
                apply_error(&mut v, f);
                return v;
            }
            v.cur = 1;
            let email = text(f, "email");
            let plan = text(f, "plan");
            let pinned_name = text(f, "pinnedName");
            let is_repair = !pinned_name.is_empty();
            let partial_note = partial_hosts_note(f);
            if is_repair {
                v.steps = steps(&["Find T3 login", "Repair profile", "Repaired"]);
                v.title = format!("Repair Codex profile {pinned_name}");
                v.body = if plan.is_empty() {
                    format!(
                        "Restore {email} to the profile list under its existing step-3 pin {pinned_name}.{partial_note}"
                    )
                } else {
                    format!(
                        "Restore {email} ({plan}) to the profile list under its existing step-3 pin {pinned_name}.{partial_note}"
                    )
                };
                v.input_kind = "name".into();
                v.input_label = "Pinned profile name (locked)".into();
                v.input_placeholder = pinned_name.into();
                v.input_seed = pinned_name.into();
                v.input_readonly = true;
            } else {
                v.title = "Name the Codex profile".into();
                v.body = if plan.is_empty() {
                    format!("Pin {email} from its T3 Codex sign-in.{partial_note}")
                } else {
                    format!("Pin {email} ({plan}) from its T3 Codex sign-in.{partial_note}")
                };
                v.input_kind = "name".into();
                v.input_label = "Profile name".into();
                v.input_placeholder = "codex-2".into();
                v.input_seed = text(f, "name").into();
            }
            let submit_label = if is_repair {
                "Repair profile"
            } else {
                "Pin account"
            };
            v.actions = vec![
                Action {
                    busy,
                    enabled: !busy,
                    style: "primary".into(),
                    ..btn("flow-submit", provider, submit_label)
                },
                Action {
                    busy,
                    enabled: !busy,
                    ..btn("codex-pin-refresh", "codex", "Refresh")
                },
                cancel,
            ];
            apply_error(&mut v, f);
            v
        }
        "job-add" | "job-again" => {
            v.steps = if kind == "job-add" {
                steps(&["Name the profile", "Approve the code", "Signed in"])
            } else {
                steps(&["Approve the code", "Signed in"])
            };
            let again = kind == "job-again";
            let job = job_of(f);
            let who = if again {
                let email = text(f, "email");
                if email.is_empty() {
                    "this account".to_string()
                } else {
                    email.to_string()
                }
            } else {
                let name = text(f, "name");
                if name.is_empty() {
                    "the new profile".to_string()
                } else {
                    name.to_string()
                }
            };
            let step = text(f, "step");
            if step == "name" {
                v.cur = 0;
                v.title = format!("Add {} {label} account", article(&label));
                v.body = "Name the profile. It keeps this account's sign-in apart from the others."
                    .into();
                v.input_kind = "name".into();
                v.input_label = "Profile name".into();
                v.input_placeholder = "codex-2".into();
                v.input_seed = text(f, "name").into();
                v.actions = vec![
                    Action {
                        busy,
                        enabled: !busy,
                        style: "primary".into(),
                        ..btn("flow-submit", provider, "Continue")
                    },
                    cancel,
                ];
                apply_error(&mut v, f);
                return v;
            }
            let state = job_state(job);
            if step == "starting" || job.is_none() || state == "starting" {
                v.cur = if again { 0 } else { 1 };
                v.title = if again {
                    format!("Sign in again as {who}")
                } else {
                    format!("Signing in {who}")
                };
                let computer = text(f, "computer");
                let where_ = if !computer.is_empty() {
                    computer.to_string()
                } else if provider == "muse"
                    || job.is_some_and(|job| text(job, "platform") == "mac")
                {
                    "the Mac".to_string()
                } else {
                    "Ubuntu".to_string()
                };
                v.waiting = match text(f, "home") {
                    "terminal" => {
                        format!("Starting the sign-in for the terminal's Codex on {where_}")
                    }
                    "t3" => format!("Starting the sign-in for T3's Codex on {where_}"),
                    _ => format!("Starting the {label} sign-in on {where_}"),
                };
                v.actions = vec![cancel];
                return v;
            }
            if state == "succeeded" {
                v.cur = v.steps.len() as u32;
                let email = job
                    .and_then(|job| job.get("result"))
                    .map(|result| text(result, "email"))
                    .unwrap_or_default();
                v.done = if again {
                    "Signed in again".into()
                } else {
                    let name = job
                        .map(|job| text(job, "profileName"))
                        .filter(|name| !name.is_empty())
                        .map(str::to_string)
                        .unwrap_or_else(|| who.clone());
                    format!(
                        "{name} is signed in{}",
                        if email.is_empty() {
                            String::new()
                        } else {
                            format!(" as {email}")
                        }
                    )
                };
                let remark = job
                    .and_then(|job| job.get("remark"))
                    .map(|remark| text(remark, "message"))
                    .filter(|message| !message.is_empty());
                v.body = match remark {
                    Some(message) => message.into(),
                    None if again => format!("{who} refreshes on the next cycle."),
                    None => format!(
                        "It joins the {label} list as an inactive account; its first reading arrives with the next refresh."
                    ),
                };
                v.actions = vec![done];
                return v;
            }
            if matches!(state, "failed" | "expired" | "cancelled") {
                v.cur = if again { 0 } else { 1 };
                v.title = match (state, job.map(job_error_code).as_deref()) {
                    ("cancelled", Some("end_unconfirmed")) => "The sign-in was closed here".into(),
                    ("cancelled", _) => "Sign-in cancelled".into(),
                    _ => "The sign-in did not finish".into(),
                };
                let said = job.map(job_error_text).unwrap_or_default();
                v.error = if !said.is_empty() {
                    said
                } else if state == "cancelled" {
                    "Nothing was saved.".into()
                } else {
                    String::new()
                };
                v.actions = vec![
                    styled(btn("flow-retry", provider, "Start again"), "primary"),
                    close,
                ];
                return v;
            }
            v.cur = if again { 0 } else { 1 };
            if state == "verifying" {
                v.title = if again {
                    format!("Sign in again as {who}")
                } else {
                    format!("Signing in {who}")
                };
                v.waiting = "Approved. Saving the sign-in".into();
                v.actions = vec![cancel];
                return v;
            }
            let ver = job.and_then(|job| job.get("verification"));
            v.title = if job.map(|job| text(job, "kind")) == Some("supervised-cli") {
                "Sign in with Google in a browser".into()
            } else {
                "Approve the sign-in in any browser".into()
            };
            let url = ver.map(|ver| text(ver, "url")).unwrap_or_default();
            if !url.is_empty() {
                v.code_shown = true;
                v.code_url = url.to_string();
                v.code_text = ver
                    .map(|ver| text(ver, "userCode"))
                    .unwrap_or_default()
                    .into();
                v.code_expires = expires_line(
                    clock,
                    ver.map(|ver| text(ver, "expiresAt")).unwrap_or_default(),
                );
                v.body = if job.map(|job| text(job, "kind")) == Some("supervised-cli") {
                    "Open the sign-in page the CLI prepared, choose the account, then paste the code Google shows.".into()
                } else if again {
                    format!(
                        "{}Open the verification page and enter the code. The profile and its history stay as they are.",
                        home_sentence(f)
                    )
                } else {
                    format!(
                        "Open the verification page, sign in to the account you want as {who}, and enter this code."
                    )
                };
            } else {
                v.body = "The page and code are only shown on a trusted connection. Open this page on the dashboard computer, or turn on local network trust there.".into();
            }
            if state == "awaiting_code" {
                v.code_input = true;
                v.input_kind = "code".into();
                v.input_label = "Code from the sign-in page".into();
                v.input_placeholder = "Paste the code".into();
                v.input_seed = String::new();
                v.actions = vec![Action {
                    busy,
                    enabled: !busy,
                    style: "primary".into(),
                    ..btn("flow-submit", provider, "Submit code")
                }];
                if !v.code_url.is_empty() {
                    v.actions.push(Action {
                        icon: "external".into(),
                        ..btn("flow-open-url", provider, "Open sign-in page")
                    });
                }
                v.actions.push(cancel);
            } else {
                v.waiting = format!(
                    "Waiting for approval{}",
                    if job.map(|job| text(job, "kind")) == Some("device-code") {
                        ""
                    } else {
                        " in the browser"
                    }
                );
                if !v.code_url.is_empty() {
                    v.actions.push(Action {
                        icon: "external".into(),
                        style: "primary".into(),
                        ..btn("flow-open-url", provider, "Open verification page")
                    });
                }
                if !v.code_text.is_empty() {
                    v.actions.push(Action {
                        icon: "copy".into(),
                        ..btn("flow-copy", provider, "Copy code")
                    });
                }
                v.actions.push(cancel);
            }
            v.note = trust_note.to_string();
            apply_error(&mut v, f);
            v
        }
        "claude-add" => {
            v.steps = steps(&[
                "Name the profile",
                "Account email",
                "Where to sign in",
                "Sign in",
            ]);
            let step = text(f, "step");
            if step == "name" {
                v.title = "Add a Claude account".into();
                v.body = "Each Claude account gets its own desktop profile on Mac and Windows, so several stay signed in side by side.".into();
                v.input_kind = "name".into();
                v.input_label = "Profile name".into();
                v.input_placeholder = "work-2".into();
                v.input_seed = text(f, "name").into();
                v.actions = vec![
                    Action {
                        busy,
                        enabled: !busy,
                        style: "primary".into(),
                        ..btn("flow-submit", provider, "Continue")
                    },
                    cancel,
                ];
                apply_error(&mut v, f);
                return v;
            }
            if step == "email" {
                v.cur = 1;
                v.title = "Which account will sign in?".into();
                v.body = "Re-check pins this email when the sign-in lands; the first reading verifies it against the provider.".into();
                v.input_kind = "email".into();
                v.input_label = "Account email".into();
                v.input_placeholder = "name@example.com".into();
                v.input_seed = text(f, "accountEmail").into();
                v.actions = vec![
                    Action {
                        busy,
                        enabled: !busy,
                        style: "primary".into(),
                        ..btn("flow-submit", provider, "Continue")
                    },
                    cancel,
                ];
                apply_error(&mut v, f);
                return v;
            }
            if step == "host" {
                v.cur = 2;
                v.title = "Where will you sign in?".into();
                v.body = "Claude opens there right after the profile is created.".into();
                v.actions = vec![
                    Action {
                        platform: "apple".into(),
                        busy,
                        enabled: !busy,
                        style: "primary".into(),
                        ..btn("claude-host", &format!("{provider}:mac"), "Sign in on Mac")
                    },
                    Action {
                        platform: "windows".into(),
                        busy,
                        enabled: !busy,
                        ..btn(
                            "claude-host",
                            &format!("{provider}:windows"),
                            "Sign in on Windows",
                        )
                    },
                    cancel,
                ];
                apply_error(&mut v, f);
                return v;
            }
            if step == "creating" {
                v.cur = 2;
                v.title = format!("Creating {}", text(f, "name"));
                v.waiting = "Creating the profile and its launchers on Mac and Windows".into();
                return v;
            }
            v.cur = 3;
            let host = if text(f, "host") == "windows" {
                "Windows"
            } else {
                "the Mac"
            };
            v.done = format!("Profile {} created", text(f, "name"));
            if boolean(f, "checked") && boolean(f, "found") {
                let email = text(f, "accountEmail");
                v.body = format!(
                    "Signed in as {}. Its row is live.",
                    if email.is_empty() {
                        "the account"
                    } else {
                        email
                    }
                );
            } else if !boolean(f, "opened") && f.get("opened").is_some() {
                v.body = format!(
                    "The profile is created, but Claude could not be opened on {host}. Open it below and sign in there."
                );
            } else {
                v.body = "Sign in in the Claude window that just opened.".into();
            }
            if f.get("opened").and_then(Value::as_bool) == Some(false) {
                v.actions.push(Action {
                    busy,
                    enabled: !busy,
                    style: "primary".into(),
                    ..btn(
                        "claude-open",
                        provider,
                        &format!(
                            "Open on {} again",
                            if text(f, "host") == "windows" {
                                "Windows"
                            } else {
                                "Mac"
                            }
                        ),
                    )
                });
            }
            if !(boolean(f, "checked") && boolean(f, "found")) {
                let account_id = text(f, "accountId");
                v.actions.push(Action {
                    busy: ctx.busy_act == format!("recheck:{account_id}"),
                    enabled: !busy && !account_id.is_empty(),
                    ..btn("flow-recheck", provider, "Re-check")
                });
            }
            v.actions.push(done);
            apply_error(&mut v, f);
            v
        }
        "key-add" | "key-replace" => {
            v.steps = steps(&["Paste the key", "Check", "Stored"]);
            let replace = kind == "key-replace";
            let step = text(f, "step");
            if step == "key" {
                v.title = if replace {
                    format!("Replace the {label} API key")
                } else if boolean(f, "second") {
                    format!("Add another {label} key")
                } else {
                    format!("Add {} {label} API key", article(&label))
                };
                v.body = "The key is stored on the dashboard computer and never shown again, here or anywhere else.".into();
                v.input_kind = "key".into();
                v.input_label = "API key".into();
                v.input_placeholder = "Paste the key".into();
                v.input_password = true;
                v.label_field = !replace;
                v.actions = vec![
                    Action {
                        busy,
                        enabled: !busy,
                        style: "primary".into(),
                        ..btn(
                            "flow-submit",
                            provider,
                            if replace { "Replace key" } else { "Save key" },
                        )
                    },
                    cancel,
                ];
                v.note = trust_note.to_string();
                apply_error(&mut v, f);
                return v;
            }
            if step == "checking" {
                v.cur = 1;
                v.title = "Checking the key".into();
                v.waiting = format!("Asking {label} for usage with the new key");
                return v;
            }
            v.cur = 3;
            let last4 = f
                .get("result")
                .and_then(|result| result.get("account"))
                .and_then(|account| account.get("credential"))
                .map(|credential| text(credential, "last4"))
                .unwrap_or_default();
            v.done = format!(
                "{}{}",
                if replace {
                    "Key replaced"
                } else {
                    "Key stored"
                },
                if last4.is_empty() {
                    String::new()
                } else {
                    format!(", ending in {last4}")
                }
            );
            v.body = if f.get("result").map(|result| text(result, "check")) == Some("unverified") {
                format!(
                    "{label} could not be reached to check it, so it was kept; the row shows its readings after the next refresh."
                )
            } else {
                "Only the dashboard computer keeps it; this page no longer has it.".into()
            };
            v.actions = vec![done];
            v
        }
        "web-session" => {
            v.steps = steps(&["Paste cookie", "Verify", "Saved"]);
            let surface = {
                let surface = text(f, "surface");
                if surface.is_empty() {
                    if provider == "opencode-go" {
                        "opencode-wallet"
                    } else {
                        provider
                    }
                } else {
                    surface
                }
            };
            let step = text(f, "step");
            if step == "paste" {
                let region = if text(f, "region") == "cn" {
                    "cn"
                } else {
                    "intl"
                };
                match surface {
                    "qwen" => {
                        v.title = "Paste Qwen console session".into();
                        v.body = if region == "cn" {
                            "In your browser, sign in at bailian.console.aliyun.com, open DevTools Network, copy the Cookie request header, and paste it below. Stored privately and never shown again."
                        } else {
                            "In your browser, sign in at home.qwencloud.com, open DevTools Network, copy the Cookie request header, and paste it below. Stored privately and never shown again."
                        }.into();
                        v.input_kind = "web-session".into();
                        v.input_label = "Cookie header".into();
                        v.input_placeholder = "Paste Cookie header".into();
                        v.input_password = true;
                        v.actions = vec![
                            Action {
                                busy,
                                enabled: !busy,
                                style: "primary".into(),
                                ..btn("flow-submit", provider, "Verify and save")
                            },
                            Action {
                                busy,
                                enabled: !busy,
                                style: if region == "intl" {
                                    "accent-line"
                                } else {
                                    "ghost"
                                }
                                .into(),
                                ..btn("web-session-region", "qwen:intl", "International")
                            },
                            Action {
                                busy,
                                enabled: !busy,
                                style: if region == "cn" {
                                    "accent-line"
                                } else {
                                    "ghost"
                                }
                                .into(),
                                ..btn("web-session-region", "qwen:cn", "China")
                            },
                            cancel,
                        ];
                    }
                    "opencode-wallet" => {
                        let account_id = text(f, "accountId");
                        let account = super::array(data, "accounts")
                            .iter()
                            .find(|row| text(row, "id") == account_id);
                        let who = account
                            .map(|account| {
                                let label = text(account, "label");
                                if label.is_empty() {
                                    text(account, "email").to_string()
                                } else {
                                    label.to_string()
                                }
                            })
                            .unwrap_or_default();
                        v.title = if who.is_empty() {
                            "Paste OpenCode console wallet session".into()
                        } else {
                            format!("Paste wallet session for {who}")
                        };
                        v.body = "In your browser, sign in at opencode.ai/console, open DevTools Network, copy the Cookie header (containing auth or __Host-console_session), and paste it below. Stored privately and never shown again.".into();
                        v.input_kind = "web-session".into();
                        v.input_label = "Cookie header".into();
                        v.input_placeholder = "auth=...; __Host-console_session=...".into();
                        v.input_password = true;
                        v.actions = vec![
                            Action {
                                busy,
                                enabled: !busy,
                                style: "primary".into(),
                                ..btn("flow-submit", provider, "Verify and save")
                            },
                            cancel,
                        ];
                    }
                    _ => {
                        v.title = "Paste Muse Code portal session".into();
                        v.body = "In your browser, sign in at dev.meta.ai, open DevTools Network, copy the Cookie header (containing llama_dev_sess or llm_sess \u{2014} never a dca: CLI token), and paste it below. Stored privately and never shown again.".into();
                        v.input_kind = "web-session".into();
                        v.input_label = "Cookie header".into();
                        v.input_placeholder = "llama_dev_sess=...".into();
                        v.input_password = true;
                        v.actions = vec![
                            Action {
                                busy,
                                enabled: !busy,
                                style: "primary".into(),
                                ..btn("flow-submit", provider, "Verify and save")
                            },
                            cancel,
                        ];
                    }
                }
                v.note = trust_note.to_string();
                apply_error(&mut v, f);
                return v;
            }
            if step == "checking" {
                v.cur = 1;
                v.title = "Verifying session".into();
                v.waiting = format!("Checking the pasted {label} session directly over HTTPS");
                return v;
            }
            if step == "choose" {
                v.cur = 1;
                let team = text(f, "choiceKind") == "team";
                v.title = if team {
                    "Choose a Muse Code team".into()
                } else {
                    "Choose an OpenCode workspace".into()
                };
                v.body = if team {
                    "Multiple Muse Code teams belong to this session. Pick the team you want the dashboard to read.".into()
                } else {
                    "Multiple OpenCode workspaces belong to this session. Pick the workspace with your prepaid Zen wallet.".into()
                };
                let choices = f
                    .get("choices")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                for (index, choice) in choices.iter().enumerate() {
                    let id = text(choice, "id");
                    let name = text(choice, "name");
                    v.actions.push(Action {
                        busy,
                        enabled: !busy,
                        style: if index == 0 { "primary" } else { "default" }.into(),
                        ..btn(
                            "web-session-pick",
                            &format!("{provider}:{id}"),
                            if name.is_empty() { id } else { name },
                        )
                    });
                }
                v.actions.push(cancel);
                apply_error(&mut v, f);
                return v;
            }
            v.cur = 3;
            let meta = f
                .get("result")
                .and_then(|result| result.get("session"))
                .cloned()
                .unwrap_or(Value::Null);
            let detail = {
                let email = text(&meta, "email");
                let workspace = text(&meta, "workspaceId");
                let team = text(&meta, "teamId");
                if !email.is_empty() {
                    email.to_string()
                } else if !workspace.is_empty() {
                    workspace.to_string()
                } else if !team.is_empty() {
                    format!("team {team}")
                } else if text(&meta, "region") == "cn" {
                    "China console".into()
                } else if text(&meta, "region") == "intl" {
                    "International console".into()
                } else {
                    String::new()
                }
            };
            v.done = format!(
                "{label} session saved{}",
                if detail.is_empty() {
                    String::new()
                } else {
                    format!(" ({detail})")
                }
            );
            v.body = "Only the dashboard computer keeps it; this page no longer has it. Readings continue on the refresh interval.".into();
            v.actions = vec![done];
            v
        }
        "guide" => {
            v.steps = steps(&["Open", "Sign in", "Re-check"]);
            let guide = f.get("guide").cloned().unwrap_or(Value::Null);
            v.title = format!("Sign in to {label}");
            if text(&guide, "kind") == "open-app" {
                let platforms: Vec<&str> = guide
                    .get("platforms")
                    .and_then(Value::as_array)
                    .map(|rows| rows.iter().filter_map(Value::as_str).collect())
                    .unwrap_or_default();
                let where_word = if platforms.is_empty() {
                    "its computer".to_string()
                } else {
                    platforms
                        .iter()
                        .map(|platform| crate::words::platform_label(platform))
                        .collect::<Vec<_>>()
                        .join(" or ")
                };
                v.body = if provider == "cursor" {
                    "Sign in inside Cursor on any computer the dashboard reads, then re-check. The dashboard uses whichever of those computers is signed in.".into()
                } else {
                    format!(
                        "Open {label} on {where_word} and sign in there, then re-check. The dashboard reads that session."
                    )
                };
                for platform in platforms
                    .iter()
                    .filter(|platform| matches!(**platform, "mac" | "windows"))
                {
                    v.actions.push(Action {
                        platform: if *platform == "mac" {
                            "apple"
                        } else {
                            "windows"
                        }
                        .into(),
                        busy: ctx.busy_act == format!("open:{provider}:{platform}"),
                        ..btn(
                            "flow-open-app",
                            &format!("{provider}:{platform}"),
                            &format!("Open on {}", crate::words::platform_label(platform)),
                        )
                    });
                }
            } else {
                let platform = {
                    let named = text(&guide, "platform");
                    if named.is_empty() {
                        if provider == "qwen" { "windows" } else { "mac" }
                    } else {
                        named
                    }
                };
                let where_word = crate::words::platform_label(platform);
                v.body = if provider == "qwen" {
                    format!(
                        "On {where_word}, open the Qwen console in the browser that has the AI Account Center extension and sign in there. The extension syncs the session; then re-check."
                    )
                } else {
                    format!(
                        "On {where_word}, open the console in the browser that has the AI Account Center extension and sign in there. The extension syncs the session; then re-check."
                    )
                };
            }
            v.cur = if boolean(f, "checked") { 2 } else { 1 };
            v.actions.push(Action {
                icon: "refresh".into(),
                style: "primary".into(),
                busy,
                enabled: !busy && !text(f, "accountId").is_empty(),
                ..btn("flow-recheck", provider, "Re-check")
            });
            v.actions.push(close);
            if boolean(f, "found") {
                v.cur = 3;
                v.done = "Session found".into();
                v.body = "Readings continue on the normal refresh interval.".into();
                v.actions = vec![done];
            }
            apply_error(&mut v, f);
            v
        }
        "remove-email" => {
            v.steps = steps(&["Type the email", "Removed"]);
            let who = {
                let name = text(f, "name");
                if name.is_empty() {
                    "this account".to_string()
                } else {
                    name.to_string()
                }
            };
            v.title = format!("Remove {who}?");
            let effects = f
                .get("effects")
                .and_then(Value::as_array)
                .map(|effects| {
                    effects
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .unwrap_or_default();
            v.body = format!(
                "{} Type the account email to confirm.",
                if effects.is_empty() {
                    "Its Claude data moves to the trash on Mac and Windows for 30 days.".to_string()
                } else {
                    effects
                }
            );
            v.input_kind = "email".into();
            v.input_label = "Account email".into();
            v.input_placeholder = if who.contains('@') {
                who.clone()
            } else {
                "name@example.com".into()
            };
            v.input_seed = String::new();
            v.actions = vec![
                Action {
                    busy,
                    enabled: !busy,
                    style: "danger-solid".into(),
                    ..btn("flow-submit", provider, "Remove")
                },
                cancel,
            ];
            apply_error(&mut v, f);
            v
        }
        "terminal" => {
            v.steps = steps(&["Run the command"]);
            v.cur = 0;
            let who = {
                let email = text(f, "email");
                if email.is_empty() {
                    "this account".to_string()
                } else {
                    email.to_string()
                }
            };
            let command = text(f, "command").to_string();
            v.title = format!("Sign in again as {who}");
            v.body = if command.is_empty() {
                "The sign-in command is missing. Close this panel and choose Sign in again once more."
                    .into()
            } else {
                format!(
                    "Antigravity signs in on Ubuntu, outside the browser. Run this command there: {command}. The dashboard picks the account up when it is done."
                )
            };
            if !command.is_empty() && !boolean(f, "terminalExpired") {
                v.waiting = "Waiting for the terminal sign-in to finish".into();
            }
            if !command.is_empty() && boolean(f, "terminalExpired") {
                v.body.push_str(
                    " The 15-minute watch has lapsed; refresh the dashboard if the sign-in finished.",
                );
            }
            if !command.is_empty() {
                v.actions.push(Action {
                    icon: "copy".into(),
                    ..btn("flow-copy", provider, "Copy command")
                });
            }
            v.actions.push(close);
            apply_error(&mut v, f);
            v
        }
        "purge" => {
            v.steps = steps(&["Type DELETE", "Deleted"]);
            let who = {
                let label = text(f, "label");
                if label.is_empty() {
                    "this profile".to_string()
                } else {
                    label.to_string()
                }
            };
            let step = text(f, "step");
            if step == "asking" {
                v.title = format!("Delete {who} now?");
                v.waiting = "Checking what deleting it does".into();
                v.actions = vec![cancel];
                return v;
            }
            if step == "done" {
                v.cur = 2;
                v.done = format!("{who} deleted for good");
                v.body =
                    "Its Claude data is gone on Mac and Windows. The trash no longer lists it."
                        .into();
                v.actions = vec![done];
                return v;
            }
            v.title = format!("Delete {who} now?");
            let effects = f
                .get("effects")
                .and_then(Value::as_array)
                .map(|effects| {
                    effects
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .unwrap_or_default();
            v.body = if effects.is_empty() {
                "Its Claude data is deleted for good on Mac and Windows. This cannot be undone."
                    .into()
            } else {
                effects
            };
            v.input_kind = "purge".into();
            v.input_label = "Type DELETE to confirm".into();
            v.input_placeholder = "DELETE".into();
            v.input_seed = String::new();
            v.actions = vec![
                Action {
                    busy,
                    enabled: !busy,
                    style: "danger-solid".into(),
                    ..btn("flow-submit", provider, "Delete now")
                },
                cancel,
            ];
            apply_error(&mut v, f);
            v
        }
        _ => closed,
    }
}

const REFUSAL_LINE: &[(&str, &str)] = &[
    (
        "account_active",
        "is the live login on its computer, so it cannot be removed.",
    ),
    (
        "account_default",
        "is the saved default. Make another account the default first.",
    ),
    (
        "account_protected",
        "is this computer's default Claude profile. It can't be removed here.",
    ),
    (
        "last_account",
        "is the last account of this provider, so it stays.",
    ),
    (
        "activation_running",
        "cannot be removed while another change to these saved logins runs. Try again when it finishes.",
    ),
    (
        "signin_running",
        "cannot be removed while its sign-in runs. Finish or cancel the sign-in first.",
    ),
    (
        "app_running",
        "is open in Claude on one of the computers. Quit it there first.",
    ),
    (
        "app_state_unknown",
        "could not be checked: whether Claude is open is unknown. Try again later.",
    ),
];

pub fn home_line(row_id: &str, account: &Value) -> Line {
    let Some(home) = account.get("otherHome").filter(|home| home.is_object()) else {
        return Line::default();
    };
    let whose = if text(home, "kind") == "terminal" {
        "The terminal's Codex"
    } else {
        "T3's Codex"
    };
    let computer = super::rows::host_label(account);
    let key = text(home, "key");
    Line {
        shown: !key.is_empty(),
        kind: "confirm".into(),
        icon: "login".into(),
        lead: format!("{whose} on {computer} is signed out."),
        text: String::new(),
        actions: if key.is_empty() {
            Vec::new()
        } else {
            vec![btn(
                "signin-there",
                &format!("{row_id}\n{key}"),
                "Sign in there",
            )]
        },
    }
}

pub fn line_view(row_id: &str, label: &str, l: Option<&Value>, restore: bool) -> Line {
    let Some(l) = l.filter(|l| l.is_object()) else {
        return Line::default();
    };
    let kind = text(l, "kind");
    let keep = styled(btn("line-cancel", row_id, "Keep"), "ghost");
    if kind == "rename" {
        return Line {
            shown: true,
            kind: "refuse".into(),
            icon: "alert".into(),
            lead: text(l, "title").into(),
            text: text(l, "body").into(),
            actions: vec![btn("line-cancel", row_id, "OK")],
        };
    }
    if kind == "refused" {
        let code = text(l, "code");
        let sentence = REFUSAL_LINE
            .iter()
            .find(|(name, _)| *name == code)
            .map(|(_, sentence)| *sentence)
            .unwrap_or("cannot be removed now.");
        return Line {
            shown: true,
            kind: "refuse".into(),
            icon: "alert".into(),
            lead: label.into(),
            text: sentence.into(),
            actions: vec![btn("line-cancel", row_id, "OK")],
        };
    }
    if kind == "asking" || kind == "removing" {
        return Line {
            shown: true,
            kind: "busy".into(),
            icon: "trash".into(),
            lead: label.into(),
            text: if kind == "removing" {
                if restore {
                    "Restoring\u{2026}"
                } else {
                    "Removing\u{2026}"
                }
            } else {
                "Checking what removing it does\u{2026}"
            }
            .into(),
            actions: Vec::new(),
        };
    }
    let effects = l
        .get("effects")
        .and_then(Value::as_array)
        .map(|effects| {
            effects
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default();
    let verb = if restore { "Restore" } else { "Remove" };
    Line {
        shown: true,
        kind: "confirm".into(),
        icon: if restore { "rotate" } else { "trash" }.into(),
        lead: format!("{verb} {label}?"),
        text: if effects.is_empty() {
            if restore {
                "It moves back from the trash.".to_string()
            } else {
                "It stops being read here.".to_string()
            }
        } else {
            effects
        },
        actions: vec![
            keep,
            Action {
                style: if restore {
                    "accent-line"
                } else {
                    "danger-solid"
                }
                .into(),
                ..btn(
                    if restore {
                        "restore-commit"
                    } else {
                        "remove-commit"
                    },
                    row_id,
                    verb,
                )
            },
        ],
    }
}

pub fn trash_rows(entries: &[Value], ctx: &Ctx, clock: &Clock) -> Vec<TrashRow> {
    entries
        .iter()
        .filter(|entry| text(entry, "provider") == "claude")
        .map(|entry| {
            let deleting = text(entry, "state") == "deleting";
            let purge_after = entry
                .get("purgeAfter")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let when = if super::at(clock, purge_after).is_some() {
                day_word(clock, purge_after)
            } else {
                String::new()
            };
            let restore = if deleting {
                Action {
                    act: "restore".into(),
                    value: text(entry, "trashId").into(),
                    label: "Restore".into(),
                    icon: "rotate".into(),
                    enabled: false,
                    tip: "It is being deleted for good.".into(),
                    probe: format!("restore:{}", text(entry, "trashId")),
                    ..gates::action()
                }
            } else {
                Action {
                    act: "restore".into(),
                    value: text(entry, "trashId").into(),
                    label: "Restore".into(),
                    icon: "rotate".into(),
                    enabled: true,
                    tip: "Move its Claude data back on Mac and Windows and list it again.".into(),
                    probe: format!("restore:{}", text(entry, "trashId")),
                    ..gates::action()
                }
            };
            let purge = if deleting {
                Action {
                    act: "purge".into(),
                    value: text(entry, "trashId").into(),
                    label: "Delete now".into(),
                    style: "ghost".into(),
                    enabled: false,
                    tip: "It is being deleted for good.".into(),
                    probe: format!("purge:{}", text(entry, "trashId")),
                    ..gates::action()
                }
            } else {
                Action {
                    act: "purge".into(),
                    value: text(entry, "trashId").into(),
                    label: "Delete now".into(),
                    style: "ghost".into(),
                    enabled: true,
                    tip: "Delete its Claude data for good on Mac and Windows now. Type DELETE to confirm."
                        .into(),
                    probe: format!("purge:{}", text(entry, "trashId")),
                    ..gates::action()
                }
            };
            let label = {
                let label = text(entry, "label");
                if label.is_empty() {
                    "Claude profile".to_string()
                } else {
                    label.to_string()
                }
            };
            let trashed = entry
                .get("trashedAt")
                .and_then(Value::as_str)
                .filter(|value| super::at(clock, value).is_some());
            let sub = if deleting {
                "Deleting for good".to_string()
            } else {
                let mut words = String::new();
                if let Some(trashed) = trashed {
                    words.push_str(&format!("moved to the trash {}", relative(clock, trashed)));
                } else {
                    words.push_str("in the trash");
                }
                if !when.is_empty() {
                    words.push_str(&format!(" \u{b7} deleted for good {when}"));
                }
                words
            };
            let key = format!("trash:{}", text(entry, "trashId"));
            TrashRow {
                id: text(entry, "trashId").into(),
                label: label.clone(),
                sub,
                actions: vec![restore, purge],
                line: line_view(
                    text(entry, "trashId"),
                    if text(entry, "label").is_empty() {
                        "this profile"
                    } else {
                        text(entry, "label")
                    },
                    ctx.line(&key),
                    true,
                ),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn signed_out_home(kind: &str) -> serde_json::Value {
        json!({
            "id": "codex:work",
            "provider": "codex",
            "label": "work@example.invalid",
            "email": "work@example.invalid",
            "platform": "ubuntu",
            "hostLabel": "Ubuntu VM",
            "status": "ok",
            "windows": [],
            "otherHome": {"key": "a".repeat(64), "kind": kind},
        })
    }

    #[test]
    fn a_signed_out_terminal_names_the_terminal_and_offers_its_own_button() {
        let line = home_line("codex:work", &signed_out_home("terminal"));
        assert!(line.shown);
        assert_eq!(
            line.lead,
            "The terminal's Codex on Ubuntu VM is signed out."
        );
        assert_eq!(line.text, "");
        assert_eq!(line.actions.len(), 1);
        assert_eq!(line.actions[0].label, "Sign in there");
        assert_eq!(line.actions[0].act, "signin-there");
        assert_eq!(
            line.actions[0].value,
            format!("codex:work\n{}", "a".repeat(64))
        );
    }

    #[test]
    fn a_signed_out_instance_folder_names_t3() {
        let line = home_line("codex:work", &signed_out_home("t3"));
        assert_eq!(line.lead, "T3's Codex on Ubuntu VM is signed out.");
    }

    #[test]
    fn a_row_with_no_second_home_has_no_line() {
        let mut account = signed_out_home("terminal");
        account.as_object_mut().unwrap().remove("otherHome");
        assert!(!home_line("codex:work", &account).shown);
    }

    #[test]
    fn the_panel_says_which_codex_the_sign_in_is_for() {
        let flow = json!({"type":"job-again","step":"starting","serial": 1,
            "home": "terminal", "computer": "Ubuntu VM", "email": "work@example.invalid"});
        let shown = flow_view(
            "codex",
            Some(&flow),
            &ctx(),
            &clock(1_763_121_600_000.0),
            "",
            &Value::Null,
        );
        assert_eq!(
            shown.waiting,
            "Starting the sign-in for the terminal's Codex on Ubuntu VM"
        );
    }

    fn stub_parse(value: &str) -> Option<f64> {
        match value {
            "2026-11-14T11:55:00Z" => Some(1_763_121_300_000.0),
            "2026-12-14T00:00:00Z" => Some(1_765_756_800_000.0),
            _ => None,
        }
    }

    fn stub_format(ms: f64, options: &[(&'static str, &'static str)], _zone: &str) -> String {
        if options.iter().any(|(key, _)| *key == "hour") && options.len() == 2 {
            "3:05 PM".into()
        } else if ms == 1_763_121_300_000.0 {
            "Nov 14, 11:55 AM".into()
        } else if ms == 1_765_756_800_000.0 {
            "Dec 14".into()
        } else {
            format!("{ms:.0}")
        }
    }

    fn clock(now: f64) -> Clock {
        Clock {
            now,
            zone: "America/New_York".into(),
            format: stub_format,
            parse: stub_parse,
        }
    }

    fn ctx() -> Ctx {
        Ctx {
            now: 1_763_121_600_000.0,
            zone: "America/New_York".into(),
            ..Ctx::default()
        }
    }

    #[test]
    fn the_waiting_line_names_the_rows_computer_else_the_dashboards() {
        for (computer, expected) in [
            ("Nas1", "Starting the Codex sign-in on Nas1"),
            ("", "Starting the Codex sign-in on Ubuntu"),
        ] {
            let starting = json!({ "type": "job-again", "step": "starting", "serial": 4,
                "computer": computer, "email": "work@example.test" });
            let flow = flow_view(
                "codex",
                Some(&starting),
                &ctx(),
                &clock(1_763_121_600_000.0),
                "",
                &Value::Null,
            );
            assert_eq!(flow.waiting, expected);
        }
    }

    #[test]
    fn a_codex_job_flow_walks_naming_the_code_the_wait_and_a_failure() {
        let naming = json!({ "type": "job-add", "step": "name", "serial": 2, "name": "codex-2", "busy": false });
        let flow = flow_view(
            "codex",
            Some(&naming),
            &ctx(),
            &clock(1_763_121_600_000.0),
            "",
            &Value::Null,
        );
        assert!(flow.open);
        assert_eq!(flow.key, "job-add::2");
        assert_eq!(flow.title, "Add a Codex account");
        assert_eq!(flow.input_kind, "name");
        assert_eq!(flow.input_seed, "codex-2");
        assert_eq!(flow.actions.len(), 2);
        assert_eq!(flow.actions[0].label, "Continue");

        let awaiting = json!({
            "type": "job-add", "step": "job", "serial": 3,
            "job": {
                "id": "j1", "kind": "device-code", "state": "awaiting_code", "provider": "codex",
                "verification": { "url": "https://example.com/device", "userCode": "ABCD-EFGH",
                    "expiresAt": "2026-11-14T11:55:00Z" }
            }
        });
        let flow = flow_view(
            "codex",
            Some(&awaiting),
            &ctx(),
            &clock(1_763_121_600_000.0),
            "",
            &Value::Null,
        );
        assert_eq!(flow.title, "Approve the sign-in in any browser");
        assert!(flow.code_shown);
        assert_eq!(flow.code_url, "https://example.com/device");
        assert_eq!(flow.code_text, "ABCD-EFGH");
        assert!(flow.code_expires.starts_with("Code expires at 3:05 PM"));
        assert!(flow.code_input);
        let labels: Vec<&str> = flow
            .actions
            .iter()
            .map(|action| action.label.as_str())
            .collect();
        assert_eq!(labels, ["Submit code", "Open sign-in page", "Cancel"]);

        let failed = json!({
            "type": "job-add", "step": "job", "serial": 4,
            "job": { "state": "failed", "provider": "codex", "error": { "code": "timeout" } }
        });
        let flow = flow_view(
            "codex",
            Some(&failed),
            &ctx(),
            &clock(1_763_121_600_000.0),
            "",
            &Value::Null,
        );
        assert_eq!(flow.title, "The sign-in did not finish");
        assert_eq!(
            flow.error,
            "The code expired before it was approved. Start again for a new code."
        );
        assert_eq!(flow.actions[0].act, "flow-retry");
        assert_eq!(
            job_error_text(&json!({
                "state": "failed", "provider": "codex", "error": { "code": "still_running" }
            })),
            "The sign-in tool is still running or being stopped. Nothing was saved. Try again in a moment."
        );
    }

    #[test]
    fn a_codex_device_flow_reads_the_code_and_its_expiry() {
        let page = json!({ "type": "job-add", "step": "job", "serial": 1, "job": {
            "state": "awaiting_code", "kind": "device-code", "provider": "codex",
            "verification": { "url": "https://x", "userCode": "AB", "expiresAt": "2026-11-14T11:56:00Z" }
        }});
        let mut c = clock(1_763_121_600_000.0);
        c.parse = |value| match value {
            "2026-11-14T11:56:00Z" => Some(1_763_121_360_000.0),
            _ => None,
        };
        let flow = flow_view("codex", Some(&page), &ctx(), &c, "", &Value::Null);
        assert!(flow.code_expires.ends_with("(soon)"));
    }

    #[test]
    fn a_claude_flow_names_the_account_email_and_the_host_choice() {
        let name = json!({ "type": "claude-add", "step": "name", "serial": 1 });
        let flow = flow_view(
            "claude",
            Some(&name),
            &ctx(),
            &clock(1_763_121_600_000.0),
            "",
            &Value::Null,
        );
        assert_eq!(flow.title, "Add a Claude account");
        assert_eq!(flow.steps.len(), 4);
        let host = json!({ "type": "claude-add", "step": "host", "serial": 1, "name": "work",
            "accountEmail": "me@example.com", "busy": false });
        let flow = flow_view(
            "claude",
            Some(&host),
            &ctx(),
            &clock(1_763_121_600_000.0),
            "",
            &Value::Null,
        );
        assert_eq!(flow.title, "Where will you sign in?");
        assert_eq!(flow.actions[0].act, "claude-host");
        assert_eq!(flow.actions[0].value, "claude:mac");
        assert_eq!(flow.actions[0].platform, "apple");
    }

    #[test]
    fn a_purge_asks_for_the_typed_word_and_reports_it_gone() {
        let asking = json!({ "type": "purge", "step": "type", "serial": 1, "label": "work",
            "effects": ["Its Claude data is deleted for good on Mac and Windows."] });
        let flow = flow_view(
            "claude",
            Some(&asking),
            &ctx(),
            &clock(1_763_121_600_000.0),
            "",
            &Value::Null,
        );
        assert_eq!(flow.title, "Delete work now?");
        assert_eq!(flow.input_kind, "purge");
        assert_eq!(flow.input_placeholder, "DELETE");
        assert_eq!(
            flow.body,
            "Its Claude data is deleted for good on Mac and Windows."
        );
        let done = json!({ "type": "purge", "step": "done", "serial": 1, "label": "work" });
        let flow = flow_view(
            "claude",
            Some(&done),
            &ctx(),
            &clock(1_763_121_600_000.0),
            "",
            &Value::Null,
        );
        assert_eq!(flow.done, "work deleted for good");
    }

    #[test]
    fn a_line_confirms_restores_and_words_refusals() {
        let confirm =
            json!({ "kind": "confirm", "token": "t", "effects": ["It moves to the trash."] });
        let line = line_view("codex:work", "Work", Some(&confirm), false);
        assert!(line.shown && line.kind == "confirm");
        assert_eq!(line.lead, "Remove Work?");
        assert_eq!(line.text, "It moves to the trash.");
        assert_eq!(line.actions[0].label, "Keep");
        assert_eq!(line.actions[1].act, "remove-commit");
        assert_eq!(line.actions[1].style, "danger-solid");
        let restore = line_view("t1", "Work", Some(&confirm), true);
        assert_eq!(restore.lead, "Restore Work?");
        assert_eq!(restore.actions[1].act, "restore-commit");
        let refused = json!({ "kind": "refused", "code": "app_running" });
        let line = line_view("claude:work", "Work", Some(&refused), false);
        assert_eq!(
            line.text,
            "is open in Claude on one of the computers. Quit it there first."
        );
        assert_eq!(line.kind, "refuse");
        let busy = json!({ "kind": "removing" });
        let line = line_view("claude:work", "Work", Some(&busy), false);
        assert_eq!(line.kind, "busy");
        assert_eq!(line.text, "Removing\u{2026}");
        assert!(line.actions.is_empty());
    }

    #[test]
    fn the_trash_lists_restore_and_delete_now_with_the_days_it_lasts() {
        let entries = json!([{
            "provider": "claude", "trashId": "t1", "label": "work", "state": "ready",
            "trashedAt": "2026-11-14T11:55:00Z", "purgeAfter": "2026-12-14T00:00:00Z"
        }, { "provider": "codex", "trashId": "t2" }]);
        let c = ctx();
        let rows = trash_rows(entries.as_array().unwrap(), &c, &clock(1_763_121_600_000.0));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "t1");
        assert_eq!(rows[0].label, "work");
        assert!(!rows[0].sub.contains("Dec 14") || rows[0].sub.contains("deleted for good"));
        assert!(rows[0].sub.starts_with("moved to the trash"));
        assert_eq!(rows[0].actions[0].act, "restore");
        assert!(rows[0].actions[0].enabled);
        assert_eq!(rows[0].actions[1].act, "purge");
        let deleting = json!([{ "provider": "claude", "trashId": "t3", "label": "gone",
            "state": "deleting", "trashedAt": "2026-11-14T11:55:00Z" }]);
        let rows = trash_rows(
            deleting.as_array().unwrap(),
            &c,
            &clock(1_763_121_600_000.0),
        );
        assert_eq!(rows[0].sub, "Deleting for good");
        assert!(!rows[0].actions[0].enabled);
        assert!(!rows[0].actions[1].enabled);
    }

    #[test]
    fn codex_pin_choose_shows_host_label_and_optional_plan() {
        let choose = json!({
            "type": "codex-pin",
            "step": "choose",
            "serial": 2,
            "busy": false,
            "candidates": [
                { "identity": "a".repeat(64), "email": "same@example.test", "plan": "pro", "host": "ubuntu", "hostLabel": "Ubuntu VM" },
                { "identity": "b".repeat(64), "email": "same@example.test", "plan": Value::Null, "host": "nas", "hostLabel": "Nas Lab" }
            ]
        });
        let flow = flow_view(
            "codex",
            Some(&choose),
            &ctx(),
            &clock(1_763_121_600_000.0),
            "",
            &Value::Null,
        );
        assert_eq!(flow.actions[0].act, "codex-pin-pick");
        assert_eq!(
            flow.actions[0].label,
            "same@example.test (pro) on Ubuntu VM"
        );
        assert_eq!(flow.actions[1].act, "codex-pin-pick");
        assert_eq!(flow.actions[1].label, "same@example.test on Nas Lab");
    }

    #[test]
    fn codex_pin_repair_locks_name_and_labels_repair_action() {
        let choose = json!({
            "type": "codex-pin",
            "step": "choose",
            "serial": 3,
            "busy": false,
            "candidates": [
                { "identity": "a".repeat(64), "email": "team@example.test", "plan": "pro", "host": "ubuntu", "hostLabel": "Ubuntu VM", "pinnedName": "team" }
            ]
        });
        let choose_view = flow_view(
            "codex",
            Some(&choose),
            &ctx(),
            &clock(1_763_121_600_000.0),
            "",
            &Value::Null,
        );
        assert_eq!(
            choose_view.actions[0].label,
            "team@example.test (pro) on Ubuntu VM (repair team)"
        );

        let name = json!({
            "type": "codex-pin",
            "step": "name",
            "serial": 3,
            "busy": false,
            "identity": "a".repeat(64),
            "email": "team@example.test",
            "plan": "pro",
            "name": "team",
            "pinnedName": "team"
        });
        let name_view = flow_view(
            "codex",
            Some(&name),
            &ctx(),
            &clock(1_763_121_600_000.0),
            "",
            &Value::Null,
        );
        assert_eq!(name_view.title, "Repair Codex profile team");
        assert_eq!(name_view.input_kind, "name");
        assert_eq!(name_view.input_seed, "team");
        assert!(name_view.input_readonly);
        assert_eq!(name_view.actions[0].act, "flow-submit");
        assert_eq!(name_view.actions[0].label, "Repair profile");
    }

    #[test]
    fn codex_pin_names_hosts_that_could_not_be_checked() {
        let empty_old = json!({
            "type": "codex-pin",
            "step": "empty",
            "serial": 1,
            "busy": false
        });
        let empty_old_view = flow_view(
            "codex",
            Some(&empty_old),
            &ctx(),
            &clock(1_763_121_600_000.0),
            "",
            &Value::Null,
        );
        assert_eq!(
            empty_old_view.body,
            "No unpinned T3 Codex sign-in was found yet. Sign in to the new Codex account in T3 Code first, then refresh."
        );

        let empty = json!({
            "type": "codex-pin",
            "step": "empty",
            "serial": 1,
            "busy": false,
            "partialHosts": ["Nas lab", "Lab (lab-b)"]
        });
        let empty_view = flow_view(
            "codex",
            Some(&empty),
            &ctx(),
            &clock(1_763_121_600_000.0),
            "",
            &Value::Null,
        );
        assert_eq!(
            empty_view.body,
            "No unpinned T3 Codex sign-in was found yet. Sign in to the new Codex account in T3 Code first, then refresh. Could not check these computers for T3 Codex sign-ins: Nas lab, Lab (lab-b)."
        );

        let choose = json!({
            "type": "codex-pin",
            "step": "choose",
            "serial": 2,
            "busy": false,
            "candidates": [
                { "identity": "a".repeat(64), "email": "same@example.test", "plan": "pro", "host": "ubuntu", "hostLabel": "Ubuntu VM" },
                { "identity": "b".repeat(64), "email": "other@example.test", "plan": "plus", "host": "ubuntu", "hostLabel": "Ubuntu VM" }
            ],
            "partialHosts": ["Nas lab"]
        });
        let choose_view = flow_view(
            "codex",
            Some(&choose),
            &ctx(),
            &clock(1_763_121_600_000.0),
            "",
            &Value::Null,
        );
        assert_eq!(
            choose_view.body,
            "Pick the unpinned Codex account you want the dashboard to read from T3. Could not check these computers for T3 Codex sign-ins: Nas lab."
        );
    }

    #[test]
    fn codex_pin_name_step_names_hosts_that_could_not_be_checked() {
        let name = json!({
            "type": "codex-pin",
            "step": "name",
            "serial": 3,
            "busy": false,
            "identity": "a".repeat(64),
            "email": "fresh@example.test",
            "plan": "pro",
            "name": "fresh",
            "pinnedName": "",
            "partialHosts": ["Nas lab"]
        });
        let name_view = flow_view(
            "codex",
            Some(&name),
            &ctx(),
            &clock(1_763_121_600_000.0),
            "",
            &Value::Null,
        );
        assert_eq!(
            name_view.body,
            "Pin fresh@example.test (pro) from its T3 Codex sign-in. Could not check these computers for T3 Codex sign-ins: Nas lab."
        );

        let repair = json!({
            "type": "codex-pin",
            "step": "name",
            "serial": 4,
            "busy": false,
            "identity": "a".repeat(64),
            "email": "fresh@example.test",
            "plan": "pro",
            "name": "fresh",
            "pinnedName": "fresh",
            "partialHosts": ["Nas lab", "Lab (lab-b)"]
        });
        let repair_view = flow_view(
            "codex",
            Some(&repair),
            &ctx(),
            &clock(1_763_121_600_000.0),
            "",
            &Value::Null,
        );
        assert_eq!(
            repair_view.body,
            "Restore fresh@example.test (pro) to the profile list under its existing step-3 pin fresh. Could not check these computers for T3 Codex sign-ins: Nas lab, Lab (lab-b)."
        );
    }

    #[test]
    fn a_sign_in_that_left_a_login_behind_is_a_success_that_says_so() {
        let body = |job: Value| {
            let flow = json!({"type":"job-again","email":"fresh@example.test","job":job});
            let view = flow_view(
                "antigravity",
                Some(&flow),
                &ctx(),
                &clock(1_763_121_600_000.0),
                "",
                &Value::Null,
            );
            assert_eq!(view.done, "Signed in again");
            assert_eq!(view.error, "");
            view.body
        };
        assert_eq!(
            body(json!({"state":"succeeded",
                "remark":{"code":"other_login_kept","message":"the remark"}})),
            "the remark"
        );
        assert_eq!(
            body(json!({"state":"succeeded"})),
            "fresh@example.test refreshes on the next cycle."
        );
    }

    fn r3_what_the_panel_says(state: &str) -> String {
        let shown = json!({"type":"job-add","step":"job","serial":3,"job":{
            "id":"j1","kind":"device-code","state":state,"provider":"codex",
            "error":{"code":"end_unconfirmed",
                "message":"AAC can't tell whether it still runs; it was not ended."}}});
        flow_view(
            "codex",
            Some(&shown),
            &ctx(),
            &clock(1_763_121_600_000.0),
            "",
            &Value::Null,
        )
        .error
    }

    #[test]
    fn r3_s4_fault_the_panel_says_a_record_was_closed_and_not_ended() {
        let said = r3_what_the_panel_says("cancelled");
        assert!(
            said.contains("it was not ended"),
            "R3 S4: the agent closes such a record as cancelled, and the panel says {said:?}"
        );
    }

    #[test]
    fn r3_s4_neighbour_the_same_words_on_a_failed_sign_in_are_shown() {
        assert!(r3_what_the_panel_says("failed").contains("it was not ended"));
    }

    #[test]
    fn a_sign_in_on_another_computer_says_what_stopped_it_in_the_servers_words() {
        for code in [
            "computer_unreachable",
            "codex_missing",
            "instance_missing",
            "logins_unreadable",
            "agent_outdated",
            "install_unconfirmed",
            "agy_missing",
            "account_unconfirmed",
            "agy_logins_unreadable",
            "saved_copy_not_updated",
            "live_login_not_updated",
            "end_unconfirmed",
            "sign_in_unconfirmed",
        ] {
            let job = json!({"provider":"codex","state":"failed",
                "error":{"code":code,"message":format!("sentence for {code}")}});
            assert_eq!(job_error_text(&job), format!("sentence for {code}"));
        }
    }
}
