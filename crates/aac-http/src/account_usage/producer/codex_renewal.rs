use super::{Producer, row_needs_reauth};
use aac_files::login_rollback::CodexPin;
use serde_json::{Value, json};

pub(super) const RENEW_VERB: &str = "codex-renew";

pub(crate) const DEADLINE_MS: u64 = aac_agent::codex_renew::RENEW_LIMIT_MS + 5_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Scope {
    Primary {
        platform: &'static str,
        alias: Option<String>,
    },
    Computer(String),
}

impl Scope {
    fn target(&self) -> (&'static str, Option<&str>) {
        match self {
            Scope::Primary { platform, alias } => (platform, alias.as_deref()),
            Scope::Computer(id) => ("ubuntu", Some(id.as_str())),
        }
    }
}

pub(super) struct LoginFacts {
    pub(super) ends_at: Option<i64>,
    pub(super) renewable: bool,
}

fn listed(inventory: &Value) -> &[Value] {
    inventory["logins"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
}

fn facts(entry: &Value) -> LoginFacts {
    LoginFacts {
        ends_at: entry["endsAt"].as_i64(),
        renewable: entry["refreshTokenPresent"] == true,
    }
}

pub(super) fn facts_of(inventory: Option<&Value>, locator: &str) -> Option<LoginFacts> {
    listed(inventory?)
        .iter()
        .find(|entry| entry["locator"].as_str() == Some(locator))
        .map(facts)
}

pub(super) fn facts_of_identity(inventory: Option<&Value>, identity: &str) -> Vec<LoginFacts> {
    inventory
        .map(listed)
        .unwrap_or_default()
        .iter()
        .filter(|entry| entry["identity"].as_str() == Some(identity))
        .map(facts)
        .collect()
}

pub(super) fn due(login: &LoginFacts, now: i64) -> bool {
    login
        .ends_at
        .is_some_and(|ends| ends <= now.saturating_add(aac_agent::codex_renew::RENEW_DUE_MS))
        && login.renewable
}

pub(super) fn ended(login: &LoginFacts, now: i64) -> bool {
    login.ends_at.is_some_and(|ends| ends <= now)
}

pub(super) fn refused(reply: &(Option<Value>, Option<String>)) -> bool {
    row_needs_reauth(false, reply.1.as_deref(), reply.0.as_ref())
}

fn not_read_again() -> Value {
    json!({"outcome": "failed", "reason": "not-read-again"})
}

pub(super) struct Renewed {
    pub(super) reply: (Option<Value>, Option<String>),
    pub(super) inventory: Option<Value>,
    pub(super) login: Value,
    pub(super) renewal: Option<Value>,
}

impl Producer {
    pub(super) async fn codex_login_reply(
        &self,
        scope: &Scope,
        inventory: Option<&Value>,
        login: &Value,
        pin: &CodexPin,
        now: i64,
    ) -> Renewed {
        let (platform, alias) = scope.target();
        let reply = self
            .read_primary_reply(platform, alias, "codex", login, now)
            .await;
        let facts = facts_of(inventory, login["locator"].as_str().unwrap_or_default());
        if !facts.as_ref().is_some_and(|login| login.renewable)
            || !(refused(&reply) || facts.is_some_and(|login| ended(&login, now)))
        {
            return Renewed {
                reply,
                inventory: None,
                login: login.clone(),
                renewal: None,
            };
        }
        let answer = self.codex_renewed(scope, pin, true).await;
        if answer["outcome"] != "renewed" {
            return Renewed {
                reply,
                inventory: None,
                login: login.clone(),
                renewal: Some(answer),
            };
        }
        let Some(fresh) = self.inventory_of(scope).await else {
            return Renewed {
                reply,
                inventory: None,
                login: login.clone(),
                renewal: Some(not_read_again()),
            };
        };
        match super::codex_instances::own_login(&Some(fresh.clone()), pin) {
            Ok(again) => Renewed {
                reply: self
                    .read_primary_reply(platform, alias, "codex", again, now)
                    .await,
                inventory: Some(fresh),
                login: again.clone(),
                renewal: Some(answer),
            },
            Err(_) => Renewed {
                reply,
                inventory: Some(fresh),
                login: login.clone(),
                renewal: Some(not_read_again()),
            },
        }
    }

    pub(super) async fn codex_renewal_round(&self, now: i64) {
        if let Some(pins) = self.codex_pins().await
            && !pins.is_empty()
        {
            for scope in self.codex_renewal_scopes().await {
                let Some(inventory) = self.inventory_of(&scope).await else {
                    continue;
                };
                for pin in pins.values() {
                    if facts_of_identity(Some(&inventory), &pin.identity)
                        .iter()
                        .any(|login| due(login, now))
                    {
                        self.codex_renewed(&scope, pin, false).await;
                    }
                }
            }
        }
        println!("aac-http codex renewal round done");
    }

    async fn inventory_of(&self, scope: &Scope) -> Option<Value> {
        match scope {
            Scope::Primary { platform, alias } => {
                self.instance_inventory("codex", platform, alias.as_deref())
                    .await
            }
            Scope::Computer(id) => self.computer_inventory(id, "codex").await,
        }
    }

    async fn codex_renewed(&self, scope: &Scope, pin: &CodexPin, refused: bool) -> Value {
        let mut request = json!({"pinIdentity": pin.identity, "pinEmail": pin.email});
        if refused {
            request["refused"] = json!(true);
        }
        let (platform, alias) = scope.target();
        self.ask(platform, alias, RENEW_VERB, &request)
            .await
            .unwrap_or_else(|_| json!({"outcome": "failed", "reason": "no-answer"}))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use crate::account_usage::producer::codex_instances;
    use serde_json::json;
    #[cfg(target_os = "linux")]
    use {
        super::Scope,
        crate::account_usage::producer::{AskFixture, CodexFound, Producer, reading},
        crate::agent_transport::Agents,
        aac_core::UtcMs,
        aac_files::login_rollback::CodexPin,
        serde_json::Value,
        std::sync::Arc,
    };

    const EMAIL: &str = "fixture@example.test";
    #[cfg(target_os = "linux")]
    const ACCOUNT: &str = "acct-fixture";
    #[cfg(target_os = "linux")]
    const DAY_MS: i64 = 86_400_000;

    #[cfg(target_os = "linux")]
    fn now() -> i64 {
        UtcMs::now().map_or(0, |now| now.get() as i64)
    }

    #[cfg(target_os = "linux")]
    fn identity() -> String {
        aac_core::sha256_hex(
            serde_json::to_vec(&json!(["codex", [ACCOUNT, null, null, null, EMAIL]])).unwrap(),
        )
    }

    #[cfg(target_os = "linux")]
    fn pin(identity: &str) -> CodexPin {
        CodexPin {
            identity: identity.to_owned(),
            email: EMAIL.to_owned(),
        }
    }

    #[cfg(target_os = "linux")]
    fn primary() -> Scope {
        Scope::Primary {
            platform: "ubuntu",
            alias: None,
        }
    }

    #[cfg(target_os = "linux")]
    fn owners() -> aac_files::registry::Owners {
        super::super::tests::collection_owners()
    }

    #[test]
    fn only_a_login_codex_calls_ended_asks_for_a_sign_in() {
        let login = json!({"email": EMAIL, "plan": "plus"});
        let ended =
            codex_instances::read_row("work", false, &login, None, Some("needs_sign_in"), None);
        assert!(
            ended["message"]
                .as_str()
                .unwrap_or_default()
                .contains("Use Sign in again"),
            "{ended}"
        );
        let renewed =
            codex_instances::read_row("work", false, &login, None, Some("renewed-refused"), None);
        assert!(
            renewed["message"]
                .as_str()
                .unwrap_or_default()
                .contains("although Codex renewed the login"),
            "{renewed}"
        );
        let failed =
            codex_instances::read_row("work", false, &login, None, Some("renewal-failed"), None);
        assert_eq!(failed["status"], "unavailable", "{failed}");
        assert!(
            !failed["message"]
                .as_str()
                .unwrap_or_default()
                .contains("Sign in"),
            "{failed}"
        );
    }

    #[cfg(target_os = "linux")]
    fn stand_in_codex(refuse: bool, launches: &std::path::Path) -> String {
        format!(
            r#"#!/usr/bin/python3
import base64, json, os, sys

with open({launches:?}, 'a') as log:
    log.write('1\n')
home = os.environ['CODEX_HOME']
auth = os.path.join(home, 'auth.json')
with open(auth) as handle:
    current = json.load(handle)
claims = base64.urlsafe_b64encode(json.dumps({{'exp': 1893456000}}).encode()).decode().rstrip('=')
current['tokens']['access_token'] = 'e30.' + claims + '.c2ln'
current['last_refresh'] = 'renewed-by-the-stand-in'
with open(auth, 'w') as handle:
    json.dump(current, handle)
for line in sys.stdin:
    request = json.loads(line)
    if 'id' not in request:
        continue
    if request['method'] == 'getAuthStatus':
        answer = {{'authMethod': 'chatgpt', 'authToken': None if {refuse} else 'x'}}
    else:
        answer = {{}}
    print(json.dumps({{'id': request['id'], 'result': answer}}), flush=True)
"#,
            launches = launches.to_string_lossy(),
            refuse = if refuse { "True" } else { "False" },
        )
    }

    #[cfg(target_os = "linux")]
    fn agent_binary() -> std::path::PathBuf {
        if let Some(path) = std::env::var_os("AAC_AGENT_BIN") {
            return std::path::PathBuf::from(path);
        }
        let exe = std::env::current_exe().expect("test binary");
        exe.parent()
            .and_then(|deps| deps.parent())
            .map(|folder| folder.join("aac-agent"))
            .filter(|path| path.is_file())
            .expect("the built agent beside the test binary: cargo build -p aac-agent")
    }

    #[cfg(target_os = "linux")]
    fn login_at(ends: i64) -> String {
        use base64::Engine;
        let claims = |value: Value| {
            format!(
                "e30.{}.c2ln",
                base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(value.to_string())
            )
        };
        json!({
            "auth_mode": "chatgpt",
            "tokens": {
                "id_token": claims(json!({
                    "email": EMAIL,
                    "https://api.openai.com/auth": {"chatgpt_account_id": ACCOUNT}
                })),
                "access_token": claims(json!({"exp": ends / 1000})),
                "refresh_token": "SYNTHETIC-NEVER-EXPOSE-REFRESH",
                "account_id": ACCOUNT,
            },
            "last_refresh": "2026-12-01T00:00:00.000Z",
        })
        .to_string()
    }

    #[cfg(target_os = "linux")]
    fn run_agent(
        home: &std::path::Path,
        verb: &str,
        args: &Value,
        deadline_ms: u64,
    ) -> Result<Value, &'static str> {
        use std::{
            io::{BufRead, BufReader, Write},
            process::{Command, Stdio},
        };
        let mut child = Command::new(agent_binary())
            .env("HOME", home)
            .env_remove("XDG_RUNTIME_DIR")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "fixture agent")?;
        let mut stdin = child.stdin.take().ok_or("fixture agent stdin")?;
        let frame = json!({
            "protocol": 1,
            "verb": verb,
            "id": "fixture",
            "deadlineMs": deadline_ms,
            "args": args,
        })
        .to_string();
        writeln!(stdin, "{frame}").map_err(|_| "fixture agent write")?;
        stdin.flush().ok();
        let stdout = child.stdout.take().ok_or("fixture agent stdout")?;
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            let Ok(event) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            match event["type"].as_str() {
                Some("result") => {
                    let _ = child.wait();
                    return Ok(event["value"].clone());
                }
                Some("failure") => {
                    let _ = child.wait();
                    return Err("fixture agent failure");
                }
                _ => {}
            }
        }
        let _ = child.wait();
        Err("fixture agent silent")
    }

    #[cfg(target_os = "linux")]
    struct Half {
        _dir: tempfile::TempDir,
        package: tempfile::TempDir,
        root: std::path::PathBuf,
        home: std::path::PathBuf,
        auth: std::path::PathBuf,
        identity: String,
        second: std::path::PathBuf,
        second_auth: std::path::PathBuf,
        second_before: String,
        before: String,
        launches: std::path::PathBuf,
    }

    #[cfg(target_os = "linux")]
    impl Half {
        fn new(ends_at: i64, refuse: bool) -> Self {
            use std::os::unix::fs::PermissionsExt;
            let dir = tempfile::tempdir().expect("root");
            let package = tempfile::tempdir().expect("package");
            let root = dir.path().canonicalize().expect("root path");
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).expect("mode");
            let home = root.join("home");
            let second = root.join("second-home");
            let launches = dir.path().join("launches.txt");
            let script = stand_in_codex(refuse, &launches);
            let mut logins = Vec::new();
            for path in [&home, &second] {
                let folder = path.join(".codex-t3").join("work");
                let bin = path.join(".local").join("bin");
                for target in [path, &folder, &bin] {
                    std::fs::create_dir_all(target).expect("home");
                }
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
                    .expect("home mode");
                aac_test_support::write_executable(bin.join("codex"), &script, 0o755)
                    .expect("stand-in codex");
                let auth = folder.join("auth.json");
                std::fs::write(&auth, login_at(ends_at)).expect("login");
                std::fs::set_permissions(&auth, std::fs::Permissions::from_mode(0o600))
                    .expect("login mode");
                logins.push(auth);
            }
            let auth = logins[0].clone();
            let second_auth = logins[1].clone();
            let before = std::fs::read_to_string(&auth).expect("login");
            let second_before = std::fs::read_to_string(&second_auth).expect("login");
            let identity = identity();
            switch_for(&root, &identity);
            let handshake = aac_agent::handshake();
            let shim = format!(
                "#!/bin/sh\nHOME='{}'\nexport HOME\nexec '{}' \"$@\"\n",
                home.display(),
                agent_binary().display()
            );
            aac_test_support::write_executable(package.path().join("agent-shim"), &shim, 0o755)
                .expect("shim");
            std::fs::create_dir_all(package.path().join("config")).expect("config");
            std::fs::write(
                package.path().join("config/agent-artifacts.json"),
                json!({"artifacts":[{
                    "target": handshake.target,
                    "version": handshake.version,
                    "file": "agent-shim",
                    "sha256": aac_core::sha256_hex(shim.as_bytes()),
                }]})
                .to_string(),
            )
            .expect("catalog");
            Self {
                _dir: dir,
                package,
                root,
                home,
                auth,
                second,
                second_auth,
                second_before,
                identity,
                before,
                launches,
            }
        }

        fn produced(&self, agents: Agents) -> Producer {
            let mut producer = Producer::shared(
                self.root.clone(),
                owners(),
                Arc::new(agents),
                Arc::default(),
                Arc::default(),
            )
            .with_home(None);
            producer.dashboard_computer_fixture = Some(Some("ubuntu"));
            producer
        }

        fn producer(&self) -> Producer {
            self.produced(
                Agents::with_default(self.root.clone(), true)
                    .with_fixture_package(self.package.path().to_path_buf()),
            )
        }

        fn launched(&self) -> usize {
            std::fs::read_to_string(&self.launches)
                .map(|text| text.lines().count())
                .unwrap_or(0)
        }

        fn renewed(&self) -> String {
            std::fs::read_to_string(&self.auth).expect("login")
        }

        fn answers(&self, still_refused: bool, off: &[&str]) -> AskFixture {
            let primary = self.home.clone();
            let second = self.second.clone();
            let root = self.root.clone();
            let auth = self.auth.clone();
            let before = self.before.clone();
            let off: Vec<String> = off.iter().map(|id| (*id).to_owned()).collect();
            Arc::new(move |platform, alias, verb, args| {
                let alias = alias.unwrap_or("ubuntu");
                if off.iter().any(|off| off.as_str() == alias) {
                    return Err("fixture computer unavailable");
                }
                let home = if alias == "second" {
                    second.clone()
                } else {
                    primary.clone()
                };
                if verb == "failover-collect" {
                    let candidate = &args["candidate"];
                    let still = still_refused
                        || (home == primary
                            && std::fs::read_to_string(&auth).unwrap_or_default() == before);
                    if still {
                        return Ok(json!({
                            "version": 1,
                            "action": "collect",
                            "candidate": candidate,
                            "failureCode": "needs_sign_in",
                        }));
                    }
                    let inventory = run_agent(
                        &home,
                        "failover-inventory",
                        &json!({
                            "version":1,
                            "action":"inventory",
                            "provider":"codex",
                            "homeDir": home.to_string_lossy(),
                            "ccsDir": root.to_string_lossy(),
                        }),
                        15_000,
                    )?;
                    let row = inventory["candidates"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|row| row["locator"] == candidate["locator"])
                        .cloned()
                        .ok_or("fixture row")?;
                    if row["revision"] != candidate["revision"] {
                        return Ok(json!({
                            "version": 1,
                            "action": "collect",
                            "failureCode": "source_changed",
                        }));
                    }
                    return Ok(json!({
                        "version": 1,
                        "action": "collect",
                        "candidate": row,
                        "failureCode": Value::Null,
                        "sample": sample(platform),
                    }));
                }
                let mut sent = args.clone();
                if verb == "failover-inventory" {
                    sent["homeDir"] = json!(home.to_string_lossy());
                    sent["ccsDir"] = json!(root.to_string_lossy());
                }
                run_agent(&home, verb, &sent, 90_000)
            })
        }
    }

    #[cfg(target_os = "linux")]
    fn on_t3s_settings(half: &mut Half) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let shadow = aac_test_support::t3_shadow_name(&half.home, false, |bytes| {
            aac_core::sha256_hex(bytes)
        });
        let folder = half.home.join(".codex-t3").join(&shadow);
        std::fs::rename(half.home.join(".codex-t3/work"), &folder).expect("shadow home");
        half.auth = folder.join("auth.json");
        let shared = half.home.join(".codex/auth.json");
        let settings = half.home.join(".t3/userdata/settings.json");
        let login = login_at(now() + 30 * DAY_MS)
            .replace("SYNTHETIC-NEVER-EXPOSE-REFRESH", "SYNTHETIC-SHARED-REFRESH");
        let instances = aac_test_support::t3_codex_settings(&[(&shadow, EMAIL)]);
        for (file, text) in [(&shared, login), (&settings, instances)] {
            let folder = file.parent().expect("folder");
            std::fs::create_dir_all(folder).expect("folder");
            std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700))
                .expect("folder mode");
            std::fs::write(file, text).expect("fixture file");
            std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o600))
                .expect("file mode");
        }
        shared
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn on_t3s_settings_a_refused_reading_renews_the_shadow_home() {
        let mut half = Half::new(now() + 5 * DAY_MS, false);
        let shared = on_t3s_settings(&mut half);
        let shared_before = std::fs::read_to_string(&shared).expect("shared login");
        let mut producer = half.producer();
        producer.ask_fixture = Some(half.answers(false, &[]));
        let pin = pin(&half.identity);
        let listing = producer.instance_inventory("codex", "ubuntu", None).await;
        let login = codex_instances::own_login(&listing, &pin)
            .expect("the login the dashboard reads")
            .clone();
        assert_eq!(
            login["locator"],
            listing.as_ref().expect("inventory")["logins"][0]["locator"]
        );

        let renewed = producer
            .codex_login_reply(&primary(), listing.as_ref(), &login, &pin, now())
            .await;

        assert_eq!(renewed.reply.1, None, "{:?}", renewed.reply);
        assert_ne!(half.renewed(), half.before);
        assert_eq!(
            std::fs::read_to_string(&shared).expect("shared login"),
            shared_before
        );
        assert_eq!(half.launched(), 1);
    }

    #[cfg(target_os = "linux")]
    fn sample(platform: &str) -> Value {
        json!({
            "provider": "codex",
            "platform": platform,
            "status": "ok",
            "sampledAt": "2026-12-24T20:00:00.000Z",
            "fetchedAt": "2026-12-24T20:00:00.000Z",
            "windows": [{
                "key": "five_hour",
                "label": "5-hour usage",
                "usedPercent": 18.0,
                "remainingPercent": 82.0,
                "resetAt": "2026-12-24T23:00:00.000Z",
                "windowMinutes": 300
            }]
        })
    }

    #[cfg(target_os = "linux")]
    fn switch_for(ccs: &std::path::Path, identity: &str) {
        use std::os::unix::fs::PermissionsExt;
        let file = ccs.join("logins-step3.json");
        std::fs::write(
            &file,
            json!({
                "version": 1,
                "since": "2026-11-29T22:41:20Z",
                "codex": {"work": {"identity": identity, "email": EMAIL}},
                "claudeRenewalHost": "ubuntu",
            })
            .to_string(),
        )
        .expect("switch");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600))
            .expect("switch mode");
        computers(ccs, &[("ubuntu", "Ubuntu")]);
    }

    #[cfg(target_os = "linux")]
    fn computers(ccs: &std::path::Path, table: &[(&str, &str)]) {
        use std::os::unix::fs::PermissionsExt;
        let table: serde_json::Map<String, Value> = table
            .iter()
            .map(|(id, label)| {
                (
                    (*id).to_owned(),
                    json!({"label": label, "os": "linux", "sshAlias": id}),
                )
            })
            .collect();
        let file = ccs.join("computers.json");
        std::fs::write(&file, Value::Object(table).to_string()).expect("computers");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600))
            .expect("computers mode");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn the_round_renews_a_login_two_days_from_its_end_through_the_real_half() {
        let half = Half::new(now() + 2 * DAY_MS, false);
        let producer = half.producer();
        producer.codex_renewal_round(now()).await;
        let renewed = half.renewed();
        assert_ne!(renewed, half.before, "the round renewed the file");
        assert!(renewed.contains("renewed-by-the-stand-in"), "{renewed}");
        assert_eq!(half.launched(), 1, "one program, one renewal");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn the_round_starts_nothing_for_a_login_four_days_from_its_end() {
        let half = Half::new(now() + 4 * DAY_MS, false);
        let producer = half.producer();
        producer.codex_renewal_round(now()).await;
        assert_eq!(half.renewed(), half.before);
        assert_eq!(
            half.launched(),
            0,
            "nothing is started while nothing is due"
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_refused_reading_is_renewed_and_read_at_the_new_revision() {
        let half = Half::new(now() + 5 * DAY_MS, true);
        let mut producer = half.producer();
        producer.ask_fixture = Some(half.answers(false, &[]));
        let pin = pin(&half.identity);
        let inventory = producer
            .instance_inventory("codex", "ubuntu", None)
            .await
            .expect("the inventory of the real half");
        let listing = Some(inventory.clone());
        let login = codex_instances::own_login(&listing, &pin)
            .expect("the login the dashboard reads")
            .clone();
        let renewed = producer
            .codex_login_reply(&primary(), Some(&inventory), &login, &pin, now())
            .await;
        assert_eq!(
            renewed
                .renewal
                .as_ref()
                .map(|answer| answer["outcome"].clone()),
            Some(json!("renewed")),
            "{:?}",
            renewed.renewal
        );
        assert_ne!(
            renewed.login["revision"], login["revision"],
            "the reading is at the login Codex wrote"
        );
        assert!(
            renewed.reply.0.is_some(),
            "the reading after the renewal is kept"
        );
        let fresh = renewed
            .inventory
            .expect("the fresh inventory replaces the old one");
        let rows = fresh["logins"].as_array().cloned().unwrap_or_default();
        assert_eq!(rows.len(), 1, "{fresh}");
        assert_eq!(rows[0]["locator"], login["locator"], "{fresh}");
        assert_eq!(half.launched(), 1);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_login_codex_already_renewed_is_not_asked_again_for_the_same_refusal() {
        let half = Half::new(now() + 5 * DAY_MS, true);
        let mut producer = half.producer();
        producer.ask_fixture = Some(half.answers(true, &[]));
        let pin = pin(&half.identity);
        let inventory = producer
            .instance_inventory("codex", "ubuntu", None)
            .await
            .expect("the inventory of the real half");
        let listing = Some(inventory.clone());
        let login = codex_instances::own_login(&listing, &pin)
            .expect("the login the dashboard reads")
            .clone();
        let first = producer
            .codex_login_reply(&primary(), Some(&inventory), &login, &pin, now())
            .await;
        let fresh = first.inventory.clone().expect("the fresh inventory");
        let after = std::fs::read_to_string(&half.auth).expect("login");
        assert_ne!(after, half.before);
        let again = codex_instances::own_login(&Some(fresh.clone()), &pin)
            .expect("the renewed login")
            .clone();
        let second = producer
            .codex_login_reply(&primary(), Some(&fresh), &again, &pin, now())
            .await;
        assert_eq!(
            second
                .renewal
                .as_ref()
                .map(|answer| answer["reason"].clone()),
            Some(json!("renewed-before")),
            "{:?}",
            second.renewal
        );
        assert_eq!(
            half.launched(),
            1,
            "the same refusal does not spend another renewal"
        );
        assert_eq!(std::fs::read_to_string(&half.auth).expect("login"), after);
        let found = CodexFound::new(None, &second.login, second.reply)
            .after_renewal(second.renewal.as_ref());
        assert_eq!(
            found.grade,
            reading::Grade::Failed,
            "a plain failed reading"
        );
        assert_eq!(found.failure.as_deref(), Some("renewed-refused"));
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn the_round_renews_every_computer_the_first_one_included_and_skips_one_that_is_off() {
        let half = Half::new(now() + 2 * DAY_MS, false);
        computers(
            &half.root,
            &[("ubuntu", "Ubuntu"), ("second", "Second"), ("off", "Off")],
        );
        let agents = Agents::new(half.root.clone()).with_fixture_registry();
        let mut producer = half.produced(agents);
        producer.ask_fixture = Some(half.answers(false, &["off"]));
        producer.codex_renewal_round(now()).await;
        assert_ne!(half.renewed(), half.before, "the first computer is renewed");
        assert_ne!(
            std::fs::read_to_string(&half.second_auth).expect("login"),
            half.second_before,
            "the second computer is renewed too"
        );
        assert_eq!(half.launched(), 2, "{:?}", half.launched());
    }

    #[cfg(target_os = "linux")]
    async fn row_when_the_renewal_call(answer: Result<Value, &'static str>) -> Value {
        use crate::account_usage::producer::SavedCodex;
        let half = Half::new(now() + 5 * DAY_MS, true);
        let mut producer = half.producer();
        let real = half.answers(true, &[]);
        producer.ask_fixture = Some(Arc::new(move |platform, alias, verb, args| {
            if verb == "codex-renew" {
                answer.clone()
            } else {
                real(platform, alias, verb, args)
            }
        }));
        let pins = std::collections::BTreeMap::from([("work".to_owned(), pin(&half.identity))]);
        producer
            .instance_codex_rows(
                vec![SavedCodex {
                    name: "work".into(),
                    last_used: String::new(),
                    label: None,
                }],
                codex_instances::Mode::Instance(pins),
                now(),
            )
            .await
            .remove(0)
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_renewal_call_lost_on_the_way_is_not_a_sign_out() {
        for lost in ["transport", "busy", "reply", "unavailable"] {
            let row = row_when_the_renewal_call(Err(lost)).await;
            assert_ne!(row["status"], "needs_sign_in", "{lost}: {row}");
        }
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn only_a_renewal_answered_signed_out_asks_for_a_sign_in() {
        for (answer, asks) in [
            (json!({"outcome": "failed", "reason": "busy"}), false),
            (json!({"outcome": "signed-out"}), true),
        ] {
            let row = row_when_the_renewal_call(Ok(answer.clone())).await;
            assert_eq!(row["status"] == "needs_sign_in", asks, "{answer}: {row}");
        }
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_login_two_folders_hold_says_why_it_was_not_renewed() {
        let row =
            row_when_the_renewal_call(Ok(json!({"outcome": "failed", "reason": "shared"}))).await;
        let said = row["message"].as_str().unwrap_or_default();
        assert!(
            said.contains("two folders on that computer hold one login"),
            "{row}"
        );
        assert!(said.contains("Sign in again repairs it"), "{row}");
        assert_ne!(row["status"], "needs_sign_in", "{row}");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_renewal_answered_for_another_reason_does_not_blame_two_folders() {
        let row =
            row_when_the_renewal_call(Ok(json!({"outcome": "failed", "reason": "busy"}))).await;
        let said = row["message"].as_str().unwrap_or_default();
        assert!(!said.contains("two folders"), "{row}");
        assert!(!said.contains("Sign in again"), "{row}");
    }

    #[cfg(target_os = "linux")]
    fn outstanding_sample() -> Value {
        let stamp = |millis: i64| {
            chrono::DateTime::from_timestamp_millis(millis)
                .map(|at| at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
                .unwrap_or_default()
        };
        let mut answer = sample("ubuntu");
        answer["sampledAt"] = json!(stamp(now() - 1_000));
        answer["fetchedAt"] = json!(stamp(now() - 1_000));
        answer["windows"][0]["resetAt"] = json!(stamp(now() + 3_600_000));
        answer
    }

    #[cfg(target_os = "linux")]
    async fn reading_row(producer: &Producer, identity: &str) -> Value {
        use crate::account_usage::producer::SavedCodex;
        let pins = std::collections::BTreeMap::from([("work".to_owned(), pin(identity))]);
        producer
            .instance_codex_rows(
                vec![SavedCodex {
                    name: "work".into(),
                    last_used: String::new(),
                    label: None,
                }],
                codex_instances::Mode::Instance(pins),
                now(),
            )
            .await
            .remove(0)
    }

    #[cfg(target_os = "linux")]
    async fn after_a_good_reading(answer: Result<Value, &'static str>) -> (Value, Value, usize) {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        let half = Half::new(now() + 5 * DAY_MS, true);
        let mut producer = half.producer();
        let real = half.answers(true, &[]);
        let refusing = Arc::new(AtomicBool::new(false));
        let asked = Arc::new(AtomicUsize::new(0));
        let (flag, count) = (refusing.clone(), asked.clone());
        producer.ask_fixture = Some(Arc::new(move |platform, alias, verb, args| match verb {
            "codex-renew" => {
                count.fetch_add(1, Ordering::SeqCst);
                answer.clone()
            }
            "failover-collect" if !flag.load(Ordering::SeqCst) => Ok(json!({
                "version": 1,
                "action": "collect",
                "candidate": args["candidate"],
                "failureCode": Value::Null,
                "sample": outstanding_sample(),
            })),
            _ => real(platform, alias, verb, args),
        }));
        let good = reading_row(&producer, &half.identity).await;
        assert_eq!(good["status"], "ok", "the reading before: {good}");
        refusing.store(true, Ordering::SeqCst);
        let second = reading_row(&producer, &half.identity).await;
        let third = reading_row(&producer, &half.identity).await;
        (second, third, asked.load(Ordering::SeqCst))
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_kept_reading_carries_the_renewed_but_refused_sentence() {
        let (second, third, asked) =
            after_a_good_reading(Ok(json!({"outcome":"failed","reason":"renewed-before"}))).await;
        for row in [&second, &third] {
            let said = row["message"].as_str().unwrap_or_default();
            assert_eq!(row["status"], "cached", "{row}");
            assert!(
                said.contains("OpenAI refuses AAC's reading although Codex renewed the login"),
                "{row}"
            );
        }
        assert_eq!(asked, 2, "each refused pass asks again");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_kept_reading_after_a_busy_renewal_keeps_the_plain_words() {
        let (second, _, _) =
            after_a_good_reading(Ok(json!({"outcome":"failed","reason":"busy"}))).await;
        let said = second["message"].as_str().unwrap_or_default();
        assert_eq!(second["status"], "cached", "{second}");
        assert!(
            said.contains("The Codex usage read failed or was skipped"),
            "{second}"
        );
        assert!(!said.contains("Codex renewed the login"), "{second}");
    }

    #[cfg(target_os = "linux")]
    async fn renewed_then(relisting_answers: bool) -> (Value, usize) {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        let half = Half::new(now() + 5 * DAY_MS, false);
        let mut producer = half.producer();
        let real = half.answers(false, &[]);
        let renewed = Arc::new(AtomicBool::new(false));
        let reads = Arc::new(AtomicUsize::new(0));
        let (flag, count) = (renewed.clone(), reads.clone());
        producer.ask_fixture = Some(Arc::new(move |platform, alias, verb, args| {
            if verb == "failover-inventory" && flag.load(Ordering::SeqCst) && !relisting_answers {
                return Err("fixture transport");
            }
            if verb == "failover-collect" {
                count.fetch_add(1, Ordering::SeqCst);
            }
            let mut answered = (*real)(platform, alias, verb, args);
            if verb == "failover-collect"
                && let Ok(reply) = answered.as_mut()
                && reply["sample"].is_object()
            {
                reply["sample"] = outstanding_sample();
            }
            if verb == "codex-renew" {
                flag.store(true, Ordering::SeqCst);
            }
            answered
        }));
        let row = reading_row(&producer, &half.identity).await;
        assert_ne!(half.renewed(), half.before, "Codex renewed the file");
        (row, reads.load(Ordering::SeqCst))
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_renewal_whose_second_listing_is_lost_is_a_plain_failed_reading() {
        let (row, reads) = renewed_then(false).await;
        assert_eq!(reads, 1, "only the reading before the renewal was made");
        let said = row["message"].as_str().unwrap_or_default();
        assert!(!said.contains("OpenAI refuses"), "{row}");
        assert_ne!(row["status"], "needs_sign_in", "{row}");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_renewal_that_is_read_again_is_the_reading() {
        let (row, reads) = renewed_then(true).await;
        assert_eq!((row["status"].as_str(), reads), (Some("ok"), 2), "{row}");
    }

    #[cfg(target_os = "linux")]
    fn write_home_file(path: &std::path::Path, text: &str) {
        use std::os::unix::fs::PermissionsExt;
        let folder = path.parent().expect("folder");
        std::fs::create_dir_all(folder).expect("folder");
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700)).expect("mode");
        std::fs::write(path, text).expect("file");
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).expect("mode");
    }

    #[cfg(target_os = "linux")]
    async fn row_for(half: &Half) -> Value {
        let mut producer = half.producer();
        let real = half.answers(false, &[]);
        producer.ask_fixture = Some(Arc::new(move |platform, alias, verb, args| {
            if alias.is_some() {
                return Err("fixture computer unavailable");
            }
            if verb == "failover-collect" {
                return Ok(
                    json!({"version":1,"action":"collect","candidate":args["candidate"],
                    "failureCode":Value::Null,"sample":outstanding_sample()}),
                );
            }
            real(platform, alias, verb, args)
        }));
        reading_row(&producer, &half.identity).await
    }

    #[cfg(target_os = "linux")]
    async fn beside_the_good_login(file: &str, text: Option<&str>) -> Value {
        let half = Half::new(now() + 5 * DAY_MS, false);
        if let Some(text) = text {
            write_home_file(&half.home.join(file), text);
        }
        row_for(&half).await
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn damage_control_no_second_file() {
        let row = beside_the_good_login(".codex/auth.json", None).await;
        assert_eq!(row["status"], "ok", "{row}");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn damage_in_the_terminal_home_hides_no_reading() {
        let row = beside_the_good_login(".codex/auth.json", Some("{\"tokens\":")).await;
        assert_eq!(row["status"], "ok", "{row}");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn damage_in_another_t3_folder_hides_no_reading() {
        let row = beside_the_good_login(".codex-t3/broken/auth.json", Some("{\"tokens\":")).await;
        assert_eq!(row["status"], "ok", "{row}");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn an_api_key_terminal_home_hides_no_reading() {
        let row = beside_the_good_login(
            ".codex/auth.json",
            Some("{\"auth_mode\":\"apikey\",\"OPENAI_API_KEY\":\"INVENTED-KEY\"}"),
        )
        .await;
        assert_eq!(row["status"], "ok", "{row}");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn the_only_login_damaged_says_it_cannot_be_read() {
        let half = Half::new(now() + 5 * DAY_MS, false);
        write_home_file(&half.auth, "{\"tokens\":");
        let row = row_for(&half).await;

        assert!(
            row["message"]
                .as_str()
                .is_some_and(|text| text.contains("cannot be read")),
            "{row}"
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_login_damaged_after_a_good_reading_keeps_that_reading() {
        let half = Half::new(now() + 5 * DAY_MS, false);
        let first = row_for(&half).await;
        assert_eq!(first["status"], "ok", "{first}");
        write_home_file(&half.auth, "{\"tokens\":");
        let second = row_for(&half).await;
        assert_eq!(second["status"], "cached", "{second}");
    }

    #[cfg(target_os = "linux")]
    fn ended_terminal(half: &Half) {
        let login = login_at(now() - 30 * DAY_MS).replace("SYNTHETIC-NEVER-EXPOSE-REFRESH", "");
        write_home_file(&half.home.join(".codex/auth.json"), &login);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn note_control_the_row_carries_the_other_home() {
        let half = Half::new(now() + 5 * DAY_MS, false);
        ended_terminal(&half);
        let row = row_for(&half).await;
        assert_eq!(row["otherHome"]["kind"], "terminal", "{row}");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn damage_elsewhere_hides_no_note_on_the_row() {
        let half = Half::new(now() + 5 * DAY_MS, false);
        ended_terminal(&half);
        write_home_file(
            &half.home.join(".codex-t3/broken/auth.json"),
            "{\"tokens\":",
        );
        let row = row_for(&half).await;
        assert_eq!(row["otherHome"]["kind"], "terminal", "{row}");
    }

    #[cfg(target_os = "linux")]
    async fn renewed_then_listed_without(account_gone: bool) -> Value {
        use std::sync::atomic::{AtomicBool, Ordering};
        let half = Half::new(now() + 5 * DAY_MS, false);
        let mut producer = half.producer();
        let real = half.answers(false, &[]);
        let renewed = Arc::new(AtomicBool::new(false));
        let flag = renewed.clone();
        producer.ask_fixture = Some(Arc::new(move |platform, alias, verb, args| {
            if verb == "failover-inventory" && flag.load(Ordering::SeqCst) && account_gone {
                return Ok(json!({"version":1,"action":"inventory","candidates":[]}));
            }
            let mut answered = real(platform, alias, verb, args);
            if verb == "failover-collect"
                && let Ok(reply) = answered.as_mut()
                && reply["sample"].is_object()
            {
                reply["sample"] = outstanding_sample();
            }
            if verb == "codex-renew" {
                flag.store(true, Ordering::SeqCst);
            }
            answered
        }));
        reading_row(&producer, &half.identity).await
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_login_gone_from_the_second_listing_is_a_plain_failure() {
        let row = renewed_then_listed_without(true).await;
        assert!(
            !row["message"]
                .as_str()
                .unwrap_or_default()
                .contains("OpenAI refuses"),
            "{row}"
        );
        assert_ne!(row["status"], "needs_sign_in", "{row}");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn neighbour_the_second_listing_holds_it() {
        let row = renewed_then_listed_without(false).await;
        assert_eq!(row["status"], "ok", "{row}");
    }
}
