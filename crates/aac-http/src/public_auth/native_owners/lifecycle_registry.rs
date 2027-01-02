use super::{NativeOwners, lifecycle_jobs::Jobs, lifecycle_label::local_key_info};
use crate::{
    account_usage::{AccountUsageCache, Desktop, sources},
    claude_open::manifest,
    public_auth::{Method, Reply, Request, error, lifecycle, now, set_header, storage},
};
use aac_files::{codex_identity, codex_registry, read};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

pub(super) fn route(method: &Method, path: &str) -> bool {
    matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
        && path == "/api/accounts/registry"
}

pub(super) async fn handle(native: &NativeOwners, jobs: &Jobs, request: Request) -> Reply {
    if request.method() == Method::OPTIONS {
        return lifecycle::options("GET, HEAD", "9");
    }
    let secure = match lifecycle::admit(&request) {
        Ok(access) => access.secure_transport,
        Err(reply) => return reply,
    };
    if request.uri().query().is_some() {
        return lifecycle::unexpected_query();
    }
    let Some(usage) = &native.usage else {
        return unavailable();
    };
    let Some(dashboard) = dashboard(&usage.cache, secure).await else {
        return unavailable();
    };
    let root = native.agents.root().to_owned();
    let jobs = jobs.running(secure);
    let result = tokio::task::spawn_blocking(move || listing(&root, dashboard, jobs)).await;
    let Ok(Some(body)) = result else {
        return unavailable();
    };
    let bytes = aac_views::js_json::write(&body);
    let compressible = bytes.len() >= 1024;
    let mut reply = super::no_store(crate::public_auth::json_bytes(200, bytes));
    if compressible {
        set_header(&mut reply, "vary", "Accept-Encoding");
    }
    reply
}

fn unavailable() -> Reply {
    error(
        500,
        "internal_error",
        "The request could not be completed safely.",
    )
}

async fn dashboard(cache: &AccountUsageCache, secure: bool) -> Option<Value> {
    let render = || {
        let at = now();
        let bytes = cache
            .render(Desktop::Mac, secure, &storage::iso(at)?, at)
            .ok()?;
        serde_json::from_slice(&bytes).ok()
    };
    if let Some(dashboard) = render() {
        return Some(dashboard);
    }
    cache.request_refresh();
    if cache
        .await_generation(Desktop::Mac, secure, Duration::from_secs(4))
        .await
    {
        render()
    } else {
        None
    }
}

fn listing(
    root: &Path,
    dashboard: Value,
    jobs: Vec<crate::public_auth::DashboardSignInJob>,
) -> Option<Value> {
    let home = std::env::home_dir();
    let here = crate::dashboard_host::this_computer();
    listing_with_home(root, dashboard, jobs, home.as_deref(), here)
}

fn listing_with_home(
    root: &Path,
    mut dashboard: Value,
    jobs: Vec<crate::public_auth::DashboardSignInJob>,
    home: Option<&Path>,
    here: Option<&str>,
) -> Option<Value> {
    let entries = match sources::read_registry(root) {
        Ok(sources::Sources::V2(entries)) => entries,
        Ok(sources::Sources::Legacy) => {
            let (entries, valid) = sources::legacy(Some(root));
            if valid { entries } else { Vec::new() }
        }
        Err(_) => Vec::new(),
    };
    let antigravity = (!super::lifecycle_antigravity::computer_configured(here, root))
        .then_some("preflight_failed");
    let (codex_step3, switch_pins) = match aac_files::login_rollback::read_switch(root) {
        Ok(Some(switch)) if switch.codex.is_some() => {
            (super::lifecycle_codex::Step3State::Active, switch.codex)
        }
        Ok(_) => (super::lifecycle_codex::Step3State::Off, None),
        Err(_) => (super::lifecycle_codex::Step3State::Damaged, None),
    };
    let codex = super::lifecycle_codex::registry(root).ok();
    let codex_preflight = match codex_step3 {
        super::lifecycle_codex::Step3State::Active => {
            (!super::lifecycle_codex_instance::computer_configured(here, root))
                .then_some(super::lifecycle_codex_instance::COMPUTER_UNAVAILABLE)
        }
        super::lifecycle_codex::Step3State::Damaged => Some("step3_damaged"),
        super::lifecycle_codex::Step3State::Off => codex_cli().is_none().then_some("tool_missing"),
    };
    let providers = dashboard["providers"].as_array_mut()?;
    apply_preflight(providers, "codex", codex_preflight);
    if codex_step3 == super::lifecycle_codex::Step3State::Active
        && let Some(provider) = providers.iter_mut().find(|entry| entry["id"] == "codex")
    {
        let can_add = codex.as_ref().map_or_else(
            || provider["accountCount"].as_u64().is_none_or(|n| n < 16),
            |reg| reg.profiles.len() < 16,
        );
        provider["codexStep3"] = json!(true);
        provider["capabilities"]["add"] = json!(can_add);
    }
    apply_preflight(providers, "antigravity", antigravity);
    let providers = dashboard["providers"].as_array()?;
    let running = |id: &str| jobs.iter().any(|job| job.account_id.as_deref() == Some(id));
    let provider = |id: &Value| providers.iter().find(|entry| entry["id"] == *id);
    let claude_inventory = manifest::list_profiles(root).unwrap_or_default();
    let claude_pending = manifest::read_pending_profiles(root).unwrap_or_default();
    let antigravity_state = crate::antigravity_runtime::read_state(root);
    let step3_view = match (&codex_step3, switch_pins.as_ref()) {
        (super::lifecycle_codex::Step3State::Active, Some(pins)) => CodexStep3View::Active(pins),
        (super::lifecycle_codex::Step3State::Damaged, _) => CodexStep3View::Damaged,
        _ => CodexStep3View::Off,
    };

    let rows = dashboard["accounts"].as_array()?.iter().map(|row| {
        let id = row["id"].as_str().unwrap_or_default();
        let capabilities = &row["capabilities"];
        let provider = provider(&row["provider"]);
        let running = running(id);
        match row["provider"].as_str() {
            Some("codex") if capabilities["codexProfile"].is_string() => {
                let name = capabilities["codexProfile"].as_str().unwrap_or_default();
                let refusal = codex_refusal(root, home, codex.as_ref(), name, row["isActive"] == true, running, step3_view);
                let pinned = !matches!(step3_view, CodexStep3View::Active(pins) if !pins.contains_key(name));
                let available = pinned && provider.is_some_and(|p| p["signIn"]["available"] == true);
                return json!({"kind":"codex","row":row,"refusal":refusal,"available":available});
            }
            Some("claude") => {
                let name = capabilities["claudeProfileId"].as_str();
                let profile = claude_inventory.iter().find(|item| item.id.as_deref() == name && name.is_some()).map(|item| {
                    let protected = [item.mac.as_ref(),item.windows.as_ref()].into_iter().flatten().any(|host|
                        host.is_default == Some(true) || manifest::is_default_data_folder(host.profile_path.as_deref()));
                    json!({"isDefault":protected,"email":item.email})
                }).or_else(|| {
                    let pending = claude_pending.iter().find(|item| Some(item.id.as_str()) == name)?;
                    let protected = [&pending.mac,&pending.windows].into_iter().any(|host|
                        manifest::is_default_data_folder(host.profile_path.as_deref()));
                    Some(json!({"isDefault":protected,"email":null}))
                });
                let allowed = provider.is_some_and(|p| p["capabilities"]["remove"] == true);
                return json!({"kind":"claude","row":row,"claudePlatforms":capabilities["claudePlatforms"],
                    "profile":profile,"removeAllowed":allowed});
            }
            Some("antigravity") if capabilities["antigravityProfileId"].is_string() => {
                let profile = capabilities["antigravityProfileId"].as_str().unwrap_or_default();
                let refusal = if read::stat(&root.join("antigravity-profiles/.transaction-lock")).is_ok() {
                    Some("activation_running")
                } else if row["isActive"] == true || antigravity_state.as_ref().is_some_and(|state| state.active_for(profile).is_some()) {
                    Some("account_active")
                } else if running || read::stat(&root.join("antigravity-signin").join(format!("{profile}.running"))).is_ok() {
                    Some("signin_running")
                } else { None };
                let reason = provider.map(|p| p["signIn"]["unavailableReason"].clone());
                return json!({"kind":"antigravity","row":row,"refusal":refusal,
                    "reason":reason,"removeAllowed":true});
            }
            _ => {}
        }
        if let Some(source) = entries.iter().find(|source| source.id == id) {
            let key = match &source.credential {
                sources::Credential::AacKey {key_id} => local_key_info(root,source,key_id),
                _ => None,
            };
            let entry = serde_json::to_value(source).unwrap_or(Value::Null);
            let muse = provider.is_some_and(|p| p["signIn"]["available"] == true);
            return json!({"kind":"entry","row":row,"entry":entry,"credentialKind":entry["credential"]["kind"],
                "key":key,"museSignIn":muse,"running":running});
        }
        if row["provider"].as_str() == Some("opencode-go")
            && let Some(parent_id) = crate::account_usage::producer::recheck::discovered_key_id(id)
            && entries.iter().any(|source| {
                source.id == parent_id
                    && source.provider == "opencode-go"
                    && matches!(source.credential, sources::Credential::Discover)
            })
        {
            return json!({"kind":"stored-key","row":row,"running":running});
        }
        json!({"kind":"other","row":row,"running":running})
    }).collect::<Vec<_>>();
    let trash = crate::claude_account_store::list_trash(root).unwrap_or_default();
    aac_views::registry::compose(&json!({
        "providers":dashboard["providers"], "rows":rows, "jobs":jobs, "trash":trash
    }))
    .ok()
}

fn apply_preflight(providers: &mut [Value], id: &str, reason: Option<&str>) {
    if let Some(reason) = reason
        && let Some(provider) = providers.iter_mut().find(|entry| entry["id"] == id)
    {
        provider["signIn"]["unavailableReason"] = json!(reason);
        provider["signIn"]["available"] = json!(false);
        provider["capabilities"]["add"] = json!(false);
        provider["capabilities"]["signInAgain"] = json!(false);
    }
}

pub(super) fn codex_cli() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("CCS_CODEX_PATH").filter(|value| !value.is_empty()) {
        let path = PathBuf::from(path);
        let path = if let Ok(relative) = path.strip_prefix("~") {
            std::env::home_dir()?.join(relative)
        } else {
            path
        };
        return read::stat(&path).ok()?.file.then_some(path);
    }
    let finder = if cfg!(windows) { "where.exe" } else { "which" };
    let paths = crate::antigravity_probes::bounded_run(finder, &["codex"], 5000)?;
    let mut paths = paths.lines().map(PathBuf::from);
    #[cfg(windows)]
    {
        let command = paths.clone().find(|path| {
            path.extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    ["exe", "cmd", "bat", "ps1"]
                        .iter()
                        .any(|candidate| ext.eq_ignore_ascii_case(candidate))
                })
        });
        if let Some(path) = command {
            if path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("ps1"))
            {
                for extension in ["cmd", "bat", "exe"] {
                    let wrapper = path.with_extension(extension);
                    if read::stat(&wrapper).is_ok_and(|stat| stat.file) {
                        return Some(wrapper);
                    }
                }
            }
            return read::stat(&path).ok()?.file.then_some(path);
        }
    }
    let path = paths.next()?;
    read::stat(&path).ok()?.file.then_some(path)
}

#[derive(Clone, Copy)]
enum CodexStep3View<'a> {
    Off,
    Damaged,
    Active(&'a std::collections::BTreeMap<String, aac_files::login_rollback::CodexPin>),
}

fn codex_refusal(
    root: &Path,
    home: Option<&Path>,
    registry: Option<&codex_registry::Registry>,
    name: &str,
    is_active: bool,
    running: bool,
    step3: CodexStep3View<'_>,
) -> Option<&'static str> {
    if matches!(step3, CodexStep3View::Damaged) {
        return Some("unavailable");
    }
    let home = matches!(step3, CodexStep3View::Off)
        .then(|| {
            std::env::var_os("CODEX_HOME")
                .map(PathBuf::from)
                .or_else(|| home.map(|home| home.join(".codex")))
        })
        .flatten();
    if matches!(step3, CodexStep3View::Off)
        && (is_active
            || home.as_ref().is_some_and(|home| {
                codex_identity::saved_login_is_live(
                    &home.join("auth.json"),
                    &root.join("codex-instances").join(name).join("auth.json"),
                )
            }))
    {
        return Some("account_active");
    }
    let Some(registry) = registry else {
        return Some("unavailable");
    };
    if let CodexStep3View::Active(pins) = step3
        && !registry.has(name)
        && pins.contains_key(name)
    {
        return running.then_some("signin_running");
    }
    if registry.default.as_deref() == Some(name) && registry.profiles.len() > 1 {
        return Some("account_default");
    }
    if registry.profiles.len() <= 1 {
        return Some("last_account");
    }
    if home.is_some_and(|home| {
        read::stat(&home.join(".ccs-activation.lock"))
            .is_ok_and(|stat| now() as f64 - stat.mtime_ms <= 120_000.0)
    }) {
        return Some("activation_running");
    }
    running.then_some("signin_running")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account_usage::{Desktop, dashboard};
    use std::fs;

    fn set_mode(path: &Path, mode: u32) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("fixture mode");
        }
        #[cfg(not(unix))]
        let _ = (path, mode);
    }

    fn opencode_row(id: &str, label: &str) -> Value {
        json!({
            "id": id,
            "provider": "opencode-go",
            "providerLabel": "OpenCode Go",
            "label": label,
            "email": null,
            "plan": "Go",
            "platform": "ubuntu",
            "source": "Verified quota on Ubuntu",
            "status": "ok",
            "message": null,
            "fetchedAt": "2026-11-21T17:00:00.000Z",
            "sampledAt": "2026-11-21T17:00:00.000Z",
            "isActive": false,
            "windows": [{"key":"weekly","label":"Weekly","usedPercent":33.0,"remainingPercent":67.0,"resetAt":null,"windowMinutes":null,"used":null,"limit":null,"unit":null}],
            "capabilities": {"codexProfile":null,"claudeProfileId":null,"claudePlatforms":[]}
        })
    }

    #[test]
    fn native_registry_gives_unnamed_stored_key_recheck() {
        let dir = tempfile::tempdir().expect("fixture root");
        let root = fs::canonicalize(dir.path()).expect("canonical root");
        set_mode(&root, 0o700);
        let reg_file = root.join("account-usage-accounts.json");
        fs::write(
            &reg_file,
            serde_json::to_vec(&json!({
                "version": 2,
                "accounts": [
                    {
                        "id": "opencode-go:usage", "provider": "opencode-go", "platform": "ubuntu",
                        "sshHost": null, "label": null, "credential": {"kind": "discover"},
                        "createdAt": null, "createdBy": "migration"
                    },
                    {
                        "id": "opencode-go:acct:52f3251b", "provider": "opencode-go", "platform": "ubuntu",
                        "sshHost": null, "label": "Account 2",
                        "credential": {"kind": "aac-key", "keyId": "52f3251b"},
                        "createdAt": null, "createdBy": "dashboard"
                    },
                    {
                        "id": "opencode-go:acct:2e034ec2", "provider": "opencode-go", "platform": "ubuntu",
                        "sshHost": null, "label": "Account 3",
                        "credential": {"kind": "aac-key", "keyId": "2e034ec2"},
                        "createdAt": null, "createdBy": "dashboard"
                    }
                ]
            }))
            .expect("registry"),
        )
        .expect("write registry");
        set_mode(&reg_file, 0o600);

        let visibility = json!({
            "hiddenProviders": [],
            "hiddenAccountIds": [],
            "trayHiddenProviders": [],
            "trayHiddenAccountIds": []
        });
        let lifecycle = dashboard::Lifecycle {
            mounted: true,
            ..Default::default()
        };
        let sample = dashboard::build(
            Desktop::Mac,
            true,
            dashboard::Input {
                rows: vec![
                    opencode_row("opencode-go:usage:cccccccc", "Key cccccccc"),
                    opencode_row("opencode-go:acct:52f3251b", "Account 2"),
                    opencode_row("opencode-go:acct:2e034ec2", "Account 3"),
                ],
                visibility: &visibility,
                visibility_available: true,
                refresh_seconds: 60,
                lifecycle: &lifecycle,
                signins: None,
                server: None,
                logins_step3: false,
            },
        )
        .expect("dashboard sample");

        let response = listing(&root, sample.dashboard.clone(), Vec::new()).expect("listing");
        let accounts = response["accounts"].as_array().expect("accounts");
        let ids: Vec<&str> = accounts.iter().filter_map(|a| a["id"].as_str()).collect();
        assert_eq!(
            ids,
            [
                "opencode-go:usage:cccccccc",
                "opencode-go:acct:52f3251b",
                "opencode-go:acct:2e034ec2",
            ]
        );
        assert!(
            !ids.contains(&"opencode-go:usage"),
            "no bare discover parent row"
        );
        let unnamed = &accounts[0];
        assert_eq!(unnamed["credential"], json!({"kind": "stored-key"}));
        assert_eq!(
            unnamed["actions"],
            json!({
                "signInAgain": false,
                "replaceKey": true,
                "remove": true,
                "open": [],
                "recheck": true,
            })
        );
        assert_eq!(unnamed["removeRefusal"], Value::Null);
        assert_eq!(accounts[1]["credential"]["kind"], "aac-key");
        assert_eq!(accounts[1]["actions"]["replaceKey"], true);
        assert_eq!(accounts[1]["actions"]["remove"], true);

        fs::write(
            &reg_file,
            serde_json::to_vec(&json!({
                "version": 2,
                "accounts": [
                    {
                        "id": "opencode-go:acct:52f3251b", "provider": "opencode-go", "platform": "ubuntu",
                        "sshHost": null, "label": "Account 2",
                        "credential": {"kind": "aac-key", "keyId": "52f3251b"},
                        "createdAt": null, "createdBy": "dashboard"
                    }
                ]
            }))
            .expect("registry without discover"),
        )
        .expect("write registry without discover");
        set_mode(&reg_file, 0o600);
        let orphan = listing(&root, sample.dashboard, Vec::new()).expect("orphan listing");
        let orphan_row = orphan["accounts"]
            .as_array()
            .expect("accounts")
            .iter()
            .find(|a| a["id"] == "opencode-go:usage:cccccccc")
            .expect("orphan row");
        assert_eq!(orphan_row["credential"], Value::Null);
        assert_eq!(orphan_row["actions"]["recheck"], false);
    }

    #[test]
    fn step3_codex_offers_sign_in_again_on_pinned_rows_without_a_local_cli() {
        let scope = tempfile::tempdir().expect("tempdir");
        let root = scope.path().canonicalize().expect("canon").join("ccs");
        fs::create_dir_all(&root).expect("mkdir");
        set_mode(&root, 0o700);
        let mut pins = std::collections::BTreeMap::new();
        pins.insert(
            "work".to_owned(),
            aac_files::login_rollback::CodexPin {
                identity: "a".repeat(64),
                email: "work@example.test".to_owned(),
            },
        );
        let sw = aac_files::login_rollback::Switch {
            version: 1,
            since: "2026-11-29T22:41:20Z".into(),
            codex: Some(pins),
            claude_renewal_host: Some("ubuntu".into()),
        };
        let sw_path = root.join("logins-step3.json");
        fs::write(
            &sw_path,
            serde_json::to_vec_pretty(&sw).expect("encode switch"),
        )
        .expect("ok");
        set_mode(&sw_path, 0o600);
        let mut reg = codex_registry::Registry::empty();
        reg.create(
            "work",
            "2026-11-01T00:00:00Z",
            vec![(
                "email".into(),
                codex_registry::Field::Str("work@example.test".into()),
            )],
        )
        .expect("ok");
        let reg_path = root.join("codex-profiles.yaml");
        fs::write(
            &reg_path,
            codex_registry::emit(&reg).expect("emit registry"),
        )
        .expect("ok");
        set_mode(&reg_path, 0o600);

        let dash = json!({
            "providers": [{
                "id": "codex",
                "accountCount": 1,
                "capabilities": {"add": true, "signInAgain": true, "remove": true, "recheck": true},
                "signIn": {"available": true, "unavailableReason": null}
            }],
            "accounts": [{
                "id": "codex:work",
                "provider": "codex",
                "label": "work",
                "email": "work@example.test",
                "isActive": false,
                "capabilities": {"codexProfile": "work"}
            }, {
                "id": "codex:loose",
                "provider": "codex",
                "label": "loose",
                "email": "loose@example.test",
                "isActive": false,
                "capabilities": {"codexProfile": "loose"}
            }]
        });
        let listed = listing_with_home(&root, dash, Vec::new(), Some(scope.path()), Some("ubuntu"))
            .expect("listing");
        let codex = listed["providers"]
            .as_array()
            .expect("providers")
            .iter()
            .find(|p| p["id"] == "codex")
            .expect("ok");
        assert_eq!(codex["codexStep3"], true);
        assert_eq!(codex["capabilities"]["add"], true);
        assert_eq!(codex["capabilities"]["signInAgain"], true);
        assert_eq!(codex["signIn"]["available"], true);
        let row = &listed["accounts"][0];
        assert_eq!(row["actions"]["signInAgain"], true);
        assert_eq!(listed["accounts"][1]["actions"]["signInAgain"], false);
        assert_eq!(row["actions"]["remove"], true);
    }

    #[test]
    fn an_account_the_tool_lists_alone_is_offered_no_action_of_a_saved_copy() {
        let scope = tempfile::tempdir().expect("tempdir");
        let root = scope.path().canonicalize().expect("canon").join("ccs");
        fs::create_dir_all(&root).expect("mkdir");
        set_mode(&root, 0o700);
        let dash = json!({
            "providers": [{
                "id": "antigravity",
                "accountCount": 1,
                "capabilities": {"add": true, "signInAgain": true, "remove": true, "recheck": true},
                "signIn": {"available": true, "unavailableReason": null}
            }],
            "accounts": [{
                "id": "antigravity:usage:52f3251b",
                "provider": "antigravity",
                "label": "beta@example.test",
                "email": "beta@example.test",
                "platform": "ubuntu",
                "status": "ok",
                "isActive": false,
                "capabilities": {"antigravityHostIds": ["ubuntu"]}
            }]
        });
        let listed = listing_with_home(&root, dash, Vec::new(), Some(scope.path()), Some("ubuntu"))
            .expect("listing");
        let row = &listed["accounts"][0];
        assert_eq!(row["id"], "antigravity:usage:52f3251b");
        assert_eq!(
            row["credential"],
            Value::Null,
            "no saved copy stands behind it"
        );
        for action in ["remove", "signInAgain", "replaceKey", "recheck"] {
            assert_eq!(row["actions"][action], false, "{action}: {row}");
        }
        assert_eq!(row["removeRefusal"], Value::Null);
    }

    #[test]
    fn step3_codex_says_when_the_login_computer_is_not_configured() {
        let scope = tempfile::tempdir().expect("tempdir");
        let root = scope.path().canonicalize().expect("canon").join("ccs");
        fs::create_dir_all(&root).expect("mkdir");
        set_mode(&root, 0o700);
        let switch = root.join("logins-step3.json");
        fs::write(
            &switch,
            json!({"version":1,"since":"2026-11-29T22:41:20Z","codex":{}}).to_string(),
        )
        .expect("switch");
        set_mode(&switch, 0o600);
        let computers = root.join("computers.json");
        fs::write(
            &computers,
            json!({"mac":{"label":"Mac","os":"mac"}}).to_string(),
        )
        .expect("computers");
        set_mode(&computers, 0o600);
        let dash = json!({
            "providers": [{
                "id": "codex",
                "accountCount": 0,
                "capabilities": {"add": true, "signInAgain": true, "remove": true, "recheck": true},
                "signIn": {"available": true, "unavailableReason": null}
            }],
            "accounts": []
        });
        let listed = listing_with_home(&root, dash, Vec::new(), Some(scope.path()), Some("mac"))
            .expect("listing");
        let codex = &listed["providers"][0];
        assert_eq!(codex["signIn"]["available"], false);
        assert_eq!(
            codex["signIn"]["unavailableReason"],
            "codex_computer_unavailable"
        );
        assert_eq!(codex["capabilities"]["signInAgain"], false);
    }

    #[test]
    fn step3_codex_allows_removing_active_pinned_non_default_account() {
        let scope = tempfile::tempdir().expect("tempdir");
        let root = scope.path().canonicalize().expect("canon").join("ccs");
        fs::create_dir_all(&root).expect("mkdir");
        set_mode(&root, 0o700);
        let sw = aac_files::login_rollback::Switch {
            version: 1,
            since: "2026-11-29T22:41:20Z".into(),
            codex: Some(std::collections::BTreeMap::from([
                (
                    "main".into(),
                    aac_files::login_rollback::CodexPin {
                        identity: "a".repeat(64),
                        email: "main@example.test".into(),
                    },
                ),
                (
                    "work".into(),
                    aac_files::login_rollback::CodexPin {
                        identity: "b".repeat(64),
                        email: "work@example.test".into(),
                    },
                ),
            ])),
            claude_renewal_host: Some("ubuntu".into()),
        };
        let sw_path = root.join("logins-step3.json");
        fs::write(&sw_path, serde_json::to_vec_pretty(&sw).expect("encode sw")).expect("write sw");
        set_mode(&sw_path, 0o600);

        let mut reg = codex_registry::Registry::empty();
        reg.default = Some("main".into());
        reg.create(
            "main",
            "2026-11-29T22:41:20Z",
            vec![(
                "email".into(),
                codex_registry::Field::Str("main@example.test".into()),
            )],
        )
        .expect("create main");
        reg.create(
            "work",
            "2026-11-29T22:42:20Z",
            vec![(
                "email".into(),
                codex_registry::Field::Str("work@example.test".into()),
            )],
        )
        .expect("create work");
        let reg_path = root.join("codex-profiles.yaml");
        fs::write(
            &reg_path,
            codex_registry::emit(&reg).expect("emit registry"),
        )
        .expect("write registry");
        set_mode(&reg_path, 0o600);

        let dash = json!({
            "providers": [{
                "id": "codex",
                "accountCount": 2,
                "capabilities": {"add": true, "signInAgain": true, "remove": true, "recheck": true},
                "signIn": {"available": true, "unavailableReason": null}
            }],
            "accounts": [
                {
                    "id": "codex:main",
                    "provider": "codex",
                    "label": "main",
                    "email": "main@example.test",
                    "isActive": false,
                    "capabilities": {"codexProfile": "main"}
                },
                {
                    "id": "codex:work",
                    "provider": "codex",
                    "label": "work",
                    "email": "work@example.test",
                    "isActive": true,
                    "capabilities": {"codexProfile": "work"}
                }
            ]
        });
        let listed = listing_with_home(&root, dash, Vec::new(), Some(scope.path()), Some("ubuntu"))
            .expect("listing");
        let rows = listed["accounts"].as_array().expect("accounts");
        let main_row = rows
            .iter()
            .find(|r| r["id"] == "codex:main")
            .expect("main row");
        let work_row = rows
            .iter()
            .find(|r| r["id"] == "codex:work")
            .expect("work row");
        assert_eq!(main_row["removeRefusal"], "account_default");
        assert!(work_row["removeRefusal"].is_null(), "{work_row}");
        assert_eq!(work_row["actions"]["remove"], true);
    }

    #[test]
    fn step3_codex_pin_only_row_enables_remove_even_with_one_registered_profile() {
        let scope = tempfile::tempdir().expect("tempdir");
        let root = scope.path().canonicalize().expect("canon").join("ccs");
        fs::create_dir_all(&root).expect("mkdir");
        set_mode(&root, 0o700);
        let sw = aac_files::login_rollback::Switch {
            version: 1,
            since: "2026-11-29T22:41:20Z".into(),
            codex: Some(std::collections::BTreeMap::from([
                (
                    "main".into(),
                    aac_files::login_rollback::CodexPin {
                        identity: "a".repeat(64),
                        email: "main@example.test".into(),
                    },
                ),
                (
                    "team".into(),
                    aac_files::login_rollback::CodexPin {
                        identity: "b".repeat(64),
                        email: "team@example.test".into(),
                    },
                ),
            ])),
            claude_renewal_host: Some("ubuntu".into()),
        };
        let sw_path = root.join("logins-step3.json");
        fs::write(&sw_path, serde_json::to_vec_pretty(&sw).expect("encode sw")).expect("write sw");
        set_mode(&sw_path, 0o600);

        let mut reg = codex_registry::Registry::empty();
        reg.default = Some("main".into());
        reg.create(
            "main",
            "2026-11-29T22:41:20Z",
            vec![(
                "email".into(),
                codex_registry::Field::Str("main@example.test".into()),
            )],
        )
        .expect("create main");
        let reg_path = root.join("codex-profiles.yaml");
        fs::write(
            &reg_path,
            codex_registry::emit(&reg).expect("emit registry"),
        )
        .expect("write registry");
        set_mode(&reg_path, 0o600);

        let dash = json!({
            "providers": [{
                "id": "codex",
                "accountCount": 2,
                "capabilities": {"add": true, "signInAgain": true, "remove": true, "recheck": true},
                "signIn": {"available": true, "unavailableReason": null}
            }],
            "accounts": [
                {
                    "id": "codex:main",
                    "provider": "codex",
                    "label": "main",
                    "email": "main@example.test",
                    "isActive": false,
                    "capabilities": {"codexProfile": "main"}
                },
                {
                    "id": "codex:team",
                    "provider": "codex",
                    "label": "team",
                    "email": "team@example.test",
                    "isActive": false,
                    "status": "unavailable",
                    "capabilities": {"codexProfile": "team"}
                }
            ]
        });
        let listed = listing_with_home(&root, dash, Vec::new(), Some(scope.path()), Some("ubuntu"))
            .expect("listing");
        let rows = listed["accounts"].as_array().expect("accounts");
        let main_row = rows
            .iter()
            .find(|r| r["id"] == "codex:main")
            .expect("main row");
        let team_row = rows
            .iter()
            .find(|r| r["id"] == "codex:team")
            .expect("team row");
        assert_eq!(main_row["removeRefusal"], "last_account");
        assert!(team_row["removeRefusal"].is_null(), "{team_row}");
        assert_eq!(team_row["actions"]["remove"], true);
    }
}
